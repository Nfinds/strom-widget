// Session bookkeeping: integrates energy, keeps history, detects spikes,
// persists continuously so a hard power-off loses at most ~30 s.
// 100% compatible with the existing JSON format in %APPDATA%\Strom-Widget.

use crate::daybook::DayBook;
use crate::endsession::{self, EndKind, EndMarker};
use crate::i18n::t;
use crate::power::{ComputedReading, TopProcSample};
use crate::storage;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::{HashMap, VecDeque};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Serialized checkpoint payloads produced under `session_mgr` lock and flushed OUTSIDE the lock
/// under `io_mu`, guarded by `io_epoch` (`P1-1`) and `DayBook::persisted_gen` (`P1-2`).
pub struct PendingSessionIo {
    pub epoch: u64,
    pub days_write: Option<(PathBuf, u64, Vec<u8>)>,
    pub current_write: Option<(PathBuf, Vec<u8>)>,
}

impl PendingSessionIo {
    pub fn is_empty(&self) -> bool {
        self.days_write.is_none() && self.current_write.is_none()
    }
}

/// Flushes deferred checkpoint bytes under `io_mu` strictly if `!shutdown` AND `io_epoch` still
/// matches `pending.epoch`. Returns `Some(days_gen)` iff `days.json` was atomically written.
pub fn flush_pending_io_guarded(
    pending: PendingSessionIo,
    io_mu: &Mutex<()>,
    io_epoch: &AtomicU64,
    shutdown: &AtomicBool,
) -> Option<u64> {
    if pending.is_empty() {
        return None;
    }
    let _io_guard = io_mu.lock().unwrap_or_else(|e| e.into_inner());
    if shutdown.load(Ordering::Acquire) || io_epoch.load(Ordering::Acquire) != pending.epoch {
        return None;
    }
    let mut persisted_days_gen = None;
    if let Some((path, gen, bytes)) = pending.days_write {
        if storage::atomic_write_bytes(&path, &bytes).is_ok() {
            persisted_days_gen = Some(gen);
        }
    }
    if let Some((path, bytes)) = pending.current_write {
        let _ = storage::atomic_write_bytes(&path, &bytes);
    }
    persisted_days_gen
}

const MAX_DT: f64 = 10.0; // s; larger gaps are sleep or a stall, not energy
const LIVE_KEEP: usize = 1800; // samples (~1 h at 2 s)
const BASE_WINDOW: usize = 60; // samples for the rolling median baseline

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn median(a: &[f64]) -> f64 {
    if a.is_empty() {
        return 0.0;
    }
    let mut s = a.to_vec();
    s.sort_by(|x, y| x.partial_cmp(y).unwrap_or(std::cmp::Ordering::Equal));
    let m = s.len() / 2;
    if s.len() % 2 == 1 {
        s[m]
    } else {
        (s[m - 1] + s[m]) / 2.0
    }
}

/// Compact top-app snapshot embedded in timeline buckets and spikes (max 3 per bucket).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MomentApp {
    /// Stripped process/app name (truncated safely on UTF-8 char boundary to max 24 chars).
    pub n: String,
    /// CPU usage in % of total system CPU, rounded to 0.1.
    pub c: f32,
    /// Working set memory in MiB (integer for compact JSON).
    #[serde(default)]
    pub m: u32,
}

/// Safely truncates a process/app label to at most `max_chars` Unicode scalar values.
pub fn truncate_moment_name(name: &str, max_chars: usize) -> String {
    name.chars().take(max_chars).collect()
}

impl MomentApp {
    pub fn new(name: &str, cpu_pct: f64, mem_bytes: u64) -> Self {
        let c = if cpu_pct.is_finite() {
            ((cpu_pct.clamp(0.0, 100.0) * 10.0).round() / 10.0) as f32
        } else {
            0.0
        };
        let m = (mem_bytes / 1_048_576).min(u32::MAX as u64) as u32;
        Self {
            n: truncate_moment_name(name, 24),
            c,
            m,
        }
    }
}

/// Sanitizes and caps a list of moment apps to at most 3 entries with UTF-8 safe 24-char names.
pub fn sanitize_moment_apps(apps: &[MomentApp]) -> Vec<MomentApp> {
    apps.iter()
        .take(3)
        .map(|a| MomentApp {
            n: truncate_moment_name(&a.n, 24),
            c: if a.c.is_finite() {
                (a.c.clamp(0.0, 100.0) * 10.0).round() / 10.0
            } else {
                0.0
            },
            m: a.m,
        })
        .collect()
}

fn arc_vec_is_empty<T>(v: &Arc<Vec<T>>) -> bool {
    v.is_empty()
}

mod arc_vec_moment {
    use super::MomentApp;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use std::sync::Arc;

    pub fn serialize<S: Serializer>(v: &Arc<Vec<MomentApp>>, s: S) -> Result<S::Ok, S::Error> {
        v.as_slice().serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Arc<Vec<MomentApp>>, D::Error> {
        Vec::<MomentApp>::deserialize(d).map(Arc::new)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PeakRecord {
    pub w: f64,
    pub t: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MinuteBucket {
    pub t: u64,
    #[serde(default)]
    pub sum: f64,
    #[serde(default)]
    pub avg: Option<f64>,
    pub max: f64,
    pub cpu: f64,
    pub gpu: f64,
    #[serde(default = "default_n")]
    pub n: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub top: Vec<MomentApp>,
}

fn default_n() -> u32 {
    1
}

impl MinuteBucket {
    pub fn avg_w(&self) -> f64 {
        if let Some(a) = self.avg {
            a
        } else if self.n > 0 {
            self.sum / (self.n as f64)
        } else {
            0.0
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompactMinute {
    pub t: u64,
    pub avg: f64,
    pub max: f64,
    pub cpu: f64,
    pub gpu: f64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub top: Vec<MomentApp>,
}

pub fn compact_minute(m: &MinuteBucket) -> CompactMinute {
    let top = sanitize_moment_apps(&m.top);
    if m.n > 0 && m.avg.is_none() {
        CompactMinute {
            t: m.t,
            avg: (m.sum / (m.n as f64)).round(),
            max: m.max.round(),
            cpu: (m.cpu / (m.n as f64)).round(),
            gpu: (m.gpu / (m.n as f64)).round(),
            top,
        }
    } else {
        CompactMinute {
            t: m.t,
            avg: m.avg.unwrap_or(0.0).round(),
            max: m.max.round(),
            cpu: m.cpu.round(),
            gpu: m.gpu.round(),
            top,
        }
    }
}

/// Compacts minute buckets for session archival with smart top-app deduplication:
/// retains `top` on minute `i` when `i == 0`, `i % 5 == 0`, average power shifted by >= 10 W
/// from the last recorded minute, intra-minute spike `(max - avg) >= 25 W`, or top-1 app changed.
pub fn compact_minutes_with_dedup(minutes: &[MinuteBucket]) -> Vec<CompactMinute> {
    let mut out = Vec::with_capacity(minutes.len());
    let mut prev_recorded_avg = 0.0_f64;
    let mut prev_top1: Option<String> = None;

    for (i, m) in minutes.iter().enumerate() {
        let mut cm = compact_minute(m);
        let cur_top1 = cm.top.first().map(|a| a.n.as_str());
        let top1_changed = match (cur_top1, prev_top1.as_deref()) {
            (Some(a), Some(b)) => !a.eq_ignore_ascii_case(b),
            (Some(_), None) => true,
            _ => false,
        };
        let keep_top = !cm.top.is_empty()
            && (i == 0
                || i % 5 == 0
                || (cm.avg - prev_recorded_avg).abs() >= 10.0
                || (cm.max - cm.avg) >= 25.0
                || top1_changed);
        if keep_top {
            prev_recorded_avg = cm.avg;
            prev_top1 = cm.top.first().map(|a| a.n.clone());
        } else {
            cm.top.clear();
        }
        out.push(cm);
    }
    out
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Spike {
    pub start: u64,
    pub end: u64,
    pub base: f64,
    pub peak: f64,
    pub peak_t: u64,
    #[serde(default)]
    pub sum: f64,
    #[serde(default)]
    pub n: u32,
    pub extra_wh: f64,
    pub extra_ct: f64,
    #[serde(default)]
    pub seen: bool,
    pub cpu_rise: f64,
    pub gpu_rise: f64,
    #[serde(default)]
    pub procs: Vec<TopProcSample>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub top_apps: Vec<MomentApp>,
    pub fg: Option<String>,
    #[serde(default)]
    pub base_cpu: f64,
    #[serde(default)]
    pub base_gpu: f64,
}

impl Spike {
    pub fn cause_line(&self) -> String {
        let mut parts = Vec::new();
        if self.gpu_rise > 25.0 || self.cpu_rise > 25.0 {
            if self.gpu_rise >= self.cpu_rise {
                parts.push(tr!("Grafikkarte +{:.0} W", "Graphics card +{:.0} W", self.gpu_rise));
            } else {
                parts.push(tr!("Prozessor +{:.0} W", "Processor +{:.0} W", self.cpu_rise));
            }
        }
        let mut who: Vec<String> = self.procs.iter().take(2).map(|p| p.n.clone()).collect();
        if let Some(ref fg) = self.fg {
            who.retain(|w| !w.eq_ignore_ascii_case(fg));
            who.insert(0, fg.clone());
        }
        if !who.is_empty() {
            parts.push(who.into_iter().take(2).collect::<Vec<_>>().join(", "));
        }
        if parts.is_empty() {
            t("Ursache unklar", "Cause unclear").to_string()
        } else {
            parts.join(" \u{00b7} ")
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct MetricStats {
    pub min: Option<f64>,
    pub max: f64,
    pub sum: f64,
    pub count: u64,
}

impl MetricStats {
    pub fn record(&mut self, v: f64) {
        if !v.is_finite() || v < 0.0 {
            return;
        }
        self.min = Some(self.min.map_or(v, |m| m.min(v)));
        if self.count == 0 || v > self.max {
            self.max = v;
        }
        self.sum += v;
        self.count += 1;
    }

    pub fn avg(&self) -> f64 {
        if self.count > 0 {
            self.sum / (self.count as f64)
        } else {
            0.0
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionState {
    pub id: String,
    pub start: u64,
    pub last: u64,
    pub wh: f64,
    pub cost: f64,
    pub wh_measured: f64,
    pub wh_estimated: f64,
    pub peak: PeakRecord,
    #[serde(default)]
    pub min_w: Option<f64>,
    pub minutes: Vec<MinuteBucket>,
    pub spikes: Vec<Spike>,
    pub top_procs: HashMap<String, f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LiveSample {
    pub t: u64,
    pub w: f64,
    pub cpu: f64,
    pub gpu: f64,
    /// Network download / upload in bytes/s (0 without the system add-on).
    #[serde(default)]
    pub rx: f64,
    #[serde(default)]
    pub tx: f64,
    /// Top-3 active apps shared via `Arc` across unchanged ticks (~15 KiB for 1800 samples).
    #[serde(default, skip_serializing_if = "arc_vec_is_empty", with = "arc_vec_moment")]
    pub top: Arc<Vec<MomentApp>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TopProcShare {
    pub n: String,
    pub share: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionSummary {
    pub id: String,
    pub start: u64,
    pub end: u64,
    pub reason: String,
    pub dur_s: f64,
    pub wh: f64,
    pub cost: f64,
    pub avg_w: f64,
    pub wh_measured: f64,
    pub wh_estimated: f64,
    pub peak: PeakRecord,
    pub spikes: usize,
    #[serde(default)]
    pub top: Vec<TopProcShare>,
}

/// Normalizes and localizes historical `SessionSummary.reason` values (which may have been
/// persisted in either German or English in older session files) to the active UI language.
pub fn localize_reason(reason: &str) -> Cow<'_, str> {
    match reason.trim() {
        "Gute Nacht" | "Good night" => Cow::Borrowed(t("Gute Nacht", "Good night")),
        "Widget beendet" | "widget closed" => Cow::Borrowed(t("Widget beendet", "Widget closed")),
        "Energiesparmodus" | "sleep" | "Sleep" => Cow::Borrowed(t("Energiesparmodus", "Sleep")),
        "PC heruntergefahren oder neu gestartet" | "PC shut down or restarted" => Cow::Borrowed(t(
            "PC heruntergefahren oder neu gestartet",
            "PC shut down or restarted",
        )),
        "abgemeldet" | "signed out" | "Signed out" => Cow::Borrowed(t("Abgemeldet", "Signed out")),
        "unerwartet beendet (Strom weg oder Absturz)" | "ended unexpectedly (power loss or crash)" => {
            Cow::Borrowed(t(
                "Unerwartet beendet (Strom weg oder Absturz)",
                "Ended unexpectedly (power loss or crash)",
            ))
        }
        "l\u{00e4}uft" | "running" | "Running" => Cow::Borrowed(t("L\u{00e4}uft", "Running")),
        other => Cow::Borrowed(other),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionFileArchive {
    pub summary: SessionSummary,
    #[serde(default)]
    pub minutes: Vec<CompactMinute>,
    #[serde(default)]
    pub spikes: Vec<Spike>,
}

pub struct SessionManager {
    pub sessions_dir: PathBuf,
    pub current_file: PathBuf,
    /// Per-day totals across all sessions (`days.json`).
    pub days: DayBook,
    /// Summaries of all completed sessions, newest first (`sessions-index.json`), so the
    /// history needs no reading of the archives.
    index: Vec<SessionSummary>,
    index_file: PathBuf,
    pub recovered: Option<SessionSummary>,
    pub s: SessionState,
    /// Last ~hour of samples; a ring buffer, old samples drop off the front.
    pub live: VecDeque<LiveSample>,
    /// In-memory session min/avg/max telemetry for total, CPU, and GPU power.
    pub total_stats: MetricStats,
    pub cpu_stats: MetricStats,
    pub gpu_stats: MetricStats,
    active_spike: Option<usize>,
    calm: u32,
    above: u32,
    last_save_at: Option<Instant>,
    /// Monotonic epoch bumped on `finalize()`, `end_on_quit()`, `split_after_sleep()`, and
    /// `reset()` so preempted off-mutex checkpoint writes can never overwrite newer archives or
    /// resurrect `current.json` (`P1-1`).
    io_epoch: Arc<AtomicU64>,
    /// Shared `Arc` of the latest top-3 `MomentApp` snapshot reused across unchanged live ticks.
    last_live_top: Arc<Vec<MomentApp>>,
}

impl SessionManager {
    pub fn new(dir: PathBuf) -> Self {
        let sessions_dir = dir.join("sessions");
        let _ = fs::create_dir_all(&sessions_dir);
        let current_file = dir.join("current.json");
        let mut mgr = Self {
            days: DayBook::empty(&dir),
            index: Vec::new(),
            index_file: dir.join("sessions-index.json"),
            sessions_dir,
            current_file,
            recovered: None,
            s: Self::fresh_state(),
            live: VecDeque::with_capacity(LIVE_KEEP + 1),
            total_stats: MetricStats::default(),
            cpu_stats: MetricStats::default(),
            gpu_stats: MetricStats::default(),
            active_spike: None,
            calm: 0,
            above: 0,
            last_save_at: None,
            io_epoch: Arc::new(AtomicU64::new(0)),
            last_live_top: Arc::new(Vec::new()),
        };
        // Recover first: it writes the interrupted session's archive, which the index and the
        // one-time day book rebuild then include.
        mgr.recovered = mgr.recover_previous();
        mgr.load_index();
        mgr.days = DayBook::load(&dir, &mgr.sessions_dir);
        mgr.reset();
        mgr
    }

    fn archive_count(&self) -> usize {
        fs::read_dir(&self.sessions_dir)
            .map(|rd| {
                rd.filter_map(|e| e.ok())
                    .filter(|e| e.path().extension().and_then(|x| x.to_str()) == Some("json"))
                    .count()
            })
            .unwrap_or(0)
    }

    /// Loads the session index; rebuilds it from the archives when it is missing or does not
    /// match the number of archive files (an archive was added or deleted outside).
    fn load_index(&mut self) {
        let stored: Option<Vec<SessionSummary>> =
            storage::read_json_with_fallback(&self.index_file)
                .ok()
                .flatten();
        match stored {
            Some(idx) if idx.len() == self.archive_count() => self.index = idx,
            _ => {
                self.index = fs::read_dir(&self.sessions_dir)
                    .into_iter()
                    .flatten()
                    .filter_map(|e| e.ok().map(|x| x.path()))
                    .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("json"))
                    .filter_map(|p| {
                        let raw = fs::read_to_string(p).ok()?;
                        Some(serde_json::from_str::<SessionFileArchive>(&raw).ok()?.summary)
                    })
                    .collect();
                self.save_index();
            }
        }
        self.index.sort_by(|a, b| b.id.cmp(&a.id));
    }

    fn save_index(&self) {
        let _ = storage::atomic_write_json(&self.index_file, &self.index);
    }

    /// Number of completed sessions.
    pub fn session_count(&self) -> usize {
        self.index.len()
    }

    fn fresh_state() -> SessionState {
        let now = now_ms();
        let iso = chrono::Utc::now()
            .format("%Y-%m-%dT%H-%M-%S-%3fZ")
            .to_string();
        SessionState {
            id: iso,
            start: now,
            last: now,
            wh: 0.0,
            cost: 0.0,
            wh_measured: 0.0,
            wh_estimated: 0.0,
            peak: PeakRecord { w: 0.0, t: now },
            min_w: None,
            minutes: Vec::new(),
            spikes: Vec::new(),
            top_procs: HashMap::new(),
        }
    }

    pub fn reset(&mut self) {
        self.bump_io_epoch();
        self.s = Self::fresh_state();
        self.live.clear();
        self.total_stats = MetricStats::default();
        self.cpu_stats = MetricStats::default();
        self.gpu_stats = MetricStats::default();
        self.active_spike = None;
        self.calm = 0;
        self.above = 0;
        self.last_save_at = None;
        self.last_live_top = Arc::new(Vec::new());
    }

    /// Where the end-of-session watcher leaves its marker (see endsession.rs).
    pub fn end_marker_path(&self) -> PathBuf {
        self.current_file.with_file_name(endsession::MARKER_FILE)
    }

    fn remove_current_files(&self) {
        let _ = fs::remove_file(&self.current_file);
        let _ = fs::remove_file(storage::backup_path(&self.current_file));
    }

    /// Archives the session the previous run left in `current.json`. Its reason comes from the
    /// marker Windows' shutdown or sign-out left; without one the run really ended unexpectedly.
    fn recover_previous(&self) -> Option<SessionSummary> {
        let marker = endsession::take_marker(&self.end_marker_path());
        let s: SessionState = match storage::read_json_with_fallback(&self.current_file) {
            Ok(Some(s)) => s,
            Ok(None) | Err(_) => return None,
        };
        if s.wh <= 0.01 || s.last.saturating_sub(s.start) < 60_000 {
            self.remove_current_files();
            return None;
        }
        let reason = match marker.filter(|m| endsession::marker_matches(m, s.start, s.last)) {
            Some(EndMarker { kind: EndKind::Shutdown, .. }) => t("PC heruntergefahren oder neu gestartet", "PC shut down or restarted"),
            Some(EndMarker { kind: EndKind::SignOut, .. }) => t("abgemeldet", "signed out"),
            Some(EndMarker { kind: EndKind::Sleep, .. }) => t("Energiesparmodus", "sleep"),
            None => t("unerwartet beendet (Strom weg oder Absturz)", "ended unexpectedly (power loss or crash)"),
        };
        let (summary, wrote) = self.write_final_checked(&s, reason);
        if wrote {
            self.remove_current_files();
        }
        Some(summary)
    }

    /// Shared monotonic I/O epoch for off-mutex checkpoint race protection (`P1-1`).
    pub fn io_epoch(&self) -> Arc<AtomicU64> {
        Arc::clone(&self.io_epoch)
    }

    pub fn bump_io_epoch(&self) -> u64 {
        self.io_epoch.fetch_add(1, Ordering::AcqRel) + 1
    }

    /// Adds one reading with an explicit wall-clock timestamp `now` (ms) and monotonic `dt` (s),
    /// returning serialized `PendingSessionIo` checkpoint payloads instead of performing disk I/O
    /// while holding the `session_mgr` mutex (`F-11`, `P1-1`, `P1-2`).
    pub fn add_with_timing_deferred(
        &mut self,
        r: &ComputedReading,
        price_ct: f64,
        net: (f64, f64),
        now: u64,
        dt: f64,
    ) -> (Option<Spike>, PendingSessionIo) {
        let mut days_write = None;
        let mut current_write = None;
        if now >= self.s.last {
            self.s.last = now;
        }

        if dt.is_finite() && dt > 0.0 && dt <= MAX_DT {
            let h = dt / 3600.0;
            self.s.wh += r.watts * h;
            self.s.wh_measured += r.measured_w * h;
            self.s.wh_estimated += r.estimated_w * h;
            self.s.cost += (r.watts * h / 1000.0) * price_ct;
            for p in &r.top {
                *self.s.top_procs.entry(p.n.clone()).or_insert(0.0) += p.c * dt;
            }
            if let Some(pair) = self.days.add_deferred(now, dt, r.watts, price_ct, net.0, net.1) {
                days_write = Some(pair);
            }
        }
        if r.watts.is_finite() && r.watts > 0.0 {
            self.s.min_w = Some(self.s.min_w.map_or(r.watts, |m| m.min(r.watts)));
            if r.watts > self.s.peak.w {
                self.s.peak = PeakRecord { w: r.watts, t: now };
            }
        }
        self.total_stats.record(r.watts);
        self.cpu_stats.record(r.parts.cpu.w);
        self.gpu_stats.record(r.parts.gpu.w);

        let top_moment = sanitize_moment_apps(&r.top_moment);
        if self.last_live_top.as_slice() != top_moment.as_slice() {
            self.last_live_top = Arc::new(top_moment.clone());
        }

        self.live.push_back(LiveSample {
            t: now,
            w: r.watts,
            cpu: r.parts.cpu.w,
            gpu: r.parts.gpu.w,
            rx: net.0,
            tx: net.1,
            top: Arc::clone(&self.last_live_top),
        });
        if self.live.len() > LIVE_KEEP {
            self.live.pop_front();
        }

        let mt = (now / 60_000) * 60_000;
        let need_new = self.s.minutes.last().map(|m| m.t != mt).unwrap_or(true);
        if need_new {
            self.s.minutes.push(MinuteBucket {
                t: mt,
                sum: 0.0,
                avg: None,
                max: 0.0,
                cpu: 0.0,
                gpu: 0.0,
                n: 0,
                top: Vec::new(),
            });
        }
        if let Some(m) = self.s.minutes.last_mut() {
            let new_peak = r.watts > m.max;
            m.sum += r.watts;
            m.n += 1;
            m.max = m.max.max(r.watts);
            m.cpu += r.parts.cpu.w;
            m.gpu += r.parts.gpu.w;
            if !top_moment.is_empty() && (new_peak || m.top.is_empty()) {
                m.top = top_moment;
            }
        }

        let evt = self.detect_spike(r, now, dt, price_ct);
        if self
            .last_save_at
            .is_none_or(|t| t.elapsed() >= Duration::from_secs(30))
        {
            let save_io = self.prepare_save_bytes();
            if save_io.days_write.is_some() {
                days_write = save_io.days_write;
            }
            current_write = save_io.current_write;
        }
        let epoch = self.io_epoch.load(Ordering::Acquire);
        (
            evt,
            PendingSessionIo {
                epoch,
                days_write,
                current_write,
            },
        )
    }

    /// Adds one reading with an explicit wall-clock timestamp `now` (ms) and monotonic `dt` (s).
    #[allow(dead_code)]
    pub fn add_with_timing(
        &mut self,
        r: &ComputedReading,
        price_ct: f64,
        net: (f64, f64),
        now: u64,
        dt: f64,
    ) -> Option<Spike> {
        let (evt, pending) = self.add_with_timing_deferred(r, price_ct, net, now, dt);
        if let Some((path, gen, bytes)) = pending.days_write {
            if storage::atomic_write_bytes(&path, &bytes).is_ok() {
                self.days.mark_persisted(gen);
            }
        }
        if let Some((path, bytes)) = pending.current_write {
            let _ = storage::atomic_write_bytes(&path, &bytes);
        }
        evt
    }

    fn detect_spike(
        &mut self,
        r: &ComputedReading,
        now: u64,
        dt: f64,
        price_ct: f64,
    ) -> Option<Spike> {
        let len = self.live.len();
        if len < 16 {
            return None;
        }
        let start_idx = len.saturating_sub(BASE_WINDOW + 1);
        let hist: Vec<f64> = self.live.range(start_idx..len - 1).map(|x| x.w).collect();
        if hist.len() < 15 {
            return None;
        }

        let base = if let Some(idx) = self.active_spike {
            self.s
                .spikes
                .get(idx)
                .map(|sp| sp.base)
                .unwrap_or_else(|| median(&hist))
        } else {
            median(&hist)
        };
        let thr = base + (base * 0.35).max(60.0);

        if self.active_spike.is_none() {
            if r.watts > thr {
                self.above += 1;
            } else {
                self.above = 0;
            }
            if self.above >= 2 {
                let prev_t = self
                    .live
                    .get(len.saturating_sub(2))
                    .map(|p| p.t)
                    .unwrap_or(now);
                let end_cpu = len.saturating_sub(3).max(start_idx);
                let base_cpu = median(
                    &self.live
                        .range(start_idx..end_cpu)
                        .map(|x| x.cpu)
                        .collect::<Vec<_>>(),
                );
                let base_gpu = median(
                    &self.live
                        .range(start_idx..end_cpu)
                        .map(|x| x.gpu)
                        .collect::<Vec<_>>(),
                );

                let sp = Spike {
                    start: prev_t,
                    end: now,
                    base,
                    peak: r.watts,
                    peak_t: now,
                    sum: 0.0,
                    n: 0,
                    extra_wh: 0.0,
                    extra_ct: 0.0,
                    seen: false,
                    cpu_rise: 0.0,
                    gpu_rise: 0.0,
                    procs: r.top.clone(),
                    top_apps: sanitize_moment_apps(&r.top_moment),
                    fg: r.fg.clone(),
                    base_cpu,
                    base_gpu,
                };
                self.s.spikes.push(sp);
                let idx = self.s.spikes.len() - 1;
                self.active_spike = Some(idx);
                self.above = 0;
                self.accumulate(idx, r, now, dt, price_ct);
                return self.s.spikes.get(idx).cloned();
            }
            return None;
        }

        let idx = self.active_spike?;
        self.accumulate(idx, r, now, dt, price_ct);
        if r.watts < base + (thr - base) / 2.0 {
            self.calm += 1;
        } else {
            self.calm = 0;
        }
        if self.calm >= 3 {
            let done = self.s.spikes.get(idx).cloned();
            self.active_spike = None;
            self.calm = 0;
            return done;
        }
        None
    }

    fn accumulate(
        &mut self,
        idx: usize,
        r: &ComputedReading,
        now: u64,
        dt: f64,
        price_ct: f64,
    ) {
        if let Some(sp) = self.s.spikes.get_mut(idx) {
            sp.end = now;
            sp.sum += r.watts;
            sp.n += 1;
            if dt <= MAX_DT {
                let extra = (r.watts - sp.base).max(0.0) * dt / 3600.0;
                sp.extra_wh += extra;
                sp.extra_ct += (extra / 1000.0) * price_ct;
            }
            if r.watts >= sp.peak {
                sp.peak = r.watts;
                sp.peak_t = now;
                if !r.top.is_empty() {
                    sp.procs = r.top.clone();
                }
                if !r.top_moment.is_empty() {
                    sp.top_apps = sanitize_moment_apps(&r.top_moment);
                }
                if r.fg.is_some() {
                    sp.fg = r.fg.clone();
                }
            }
            sp.cpu_rise = sp.cpu_rise.max(r.parts.cpu.w - sp.base_cpu);
            sp.gpu_rise = sp.gpu_rise.max(r.parts.gpu.w - sp.base_gpu);
        }
    }

    pub fn mark_seen(&mut self) {
        for sp in &mut self.s.spikes {
            sp.seen = true;
        }
    }

    pub fn unseen(&self) -> usize {
        self.s.spikes.iter().filter(|x| !x.seen).count()
    }

    /// Serializes pending checkpoint files (`days.json` + `current.json`) in memory without
    /// clearing dirty state (`P1-2`) so disk I/O can execute cleanly outside the `session_mgr` mutex.
    pub fn prepare_save_bytes(&mut self) -> PendingSessionIo {
        self.last_save_at = Some(Instant::now());
        let days_write = if self.days.is_dirty() {
            self.days.prepare_flush_bytes()
        } else {
            None
        };
        let current_write = serde_json::to_vec(&self.s)
            .ok()
            .map(|bytes| (self.current_file.clone(), bytes));
        PendingSessionIo {
            epoch: self.io_epoch.load(Ordering::Acquire),
            days_write,
            current_write,
        }
    }

    pub fn save(&mut self) {
        let pending = self.prepare_save_bytes();
        if let Some((path, gen, bytes)) = pending.days_write {
            if storage::atomic_write_bytes(&path, &bytes).is_ok() {
                self.days.mark_persisted(gen);
            }
        }
        if let Some((path, bytes)) = pending.current_write {
            let _ = storage::atomic_write_bytes(&path, &bytes);
        }
    }

    pub fn summary_of(&self, s: &SessionState, reason: &str) -> SessionSummary {
        let dur_s = ((s.last.saturating_sub(s.start)) as f64 / 1000.0).max(1.0);
        let mut top_entries: Vec<(&String, &f64)> = s.top_procs.iter().collect();
        top_entries.sort_by(|a, b| b.1.partial_cmp(a.1).unwrap_or(std::cmp::Ordering::Equal));
        let top = top_entries
            .into_iter()
            .take(5)
            .map(|(n, v)| TopProcShare {
                n: n.clone(),
                share: *v / dur_s,
            })
            .collect();

        SessionSummary {
            id: s.id.clone(),
            start: s.start,
            end: s.last,
            reason: reason.to_string(),
            dur_s,
            wh: s.wh,
            cost: s.cost,
            avg_w: s.wh / (dur_s / 3600.0),
            wh_measured: s.wh_measured,
            wh_estimated: s.wh_estimated,
            peak: s.peak.clone(),
            spikes: s.spikes.len(),
            top,
        }
    }

    fn write_final_checked(&self, s: &SessionState, reason: &str) -> (SessionSummary, bool) {
        let summary = self.summary_of(s, reason);
        if !storage::is_valid_session_id(&s.id) {
            return (summary, false);
        }
        let file = self.sessions_dir.join(format!("{}.json", s.id));
        let archive = SessionFileArchive {
            summary: summary.clone(),
            minutes: compact_minutes_with_dedup(&s.minutes),
            spikes: s.spikes.clone(),
        };
        let wrote = storage::atomic_write_json(&file, &archive).is_ok();
        (summary, wrote)
    }

    pub fn finalize(&mut self, reason: &str) -> SessionSummary {
        self.bump_io_epoch();
        let (summary, wrote) = self.write_final_checked(&self.s, reason);
        if wrote {
            self.remove_current_files();
            self.index.insert(0, summary.clone());
            self.save_index();
        }
        self.days.flush();
        summary
    }

    /// "Quit" in the panel: archive the session now, with the same minimum as the recovery at
    /// the next start (shorter ones are dropped there, so saving is enough).
    pub fn end_on_quit(&mut self) {
        self.bump_io_epoch();
        if self.s.wh > 0.01 && self.dur_s() >= 60.0 {
            self.finalize(t("Widget beendet", "widget closed"));
            // A second close event must not archive the same session again.
            self.reset();
        } else {
            self.save();
        }
    }

    /// The PC slept since the last sample: archive the session as it was before sleep (its end
    /// is the last sample) and start a new one. Too short ones are dropped, as on recovery.
    pub fn split_after_sleep(&mut self) {
        self.bump_io_epoch();
        if self.s.wh > 0.01 && self.dur_s() >= 60.0 {
            self.finalize(t("Energiesparmodus", "sleep"));
        } else {
            self.remove_current_files();
        }
        self.reset();
    }

    /// Time of the current session's last sample (ms).
    pub fn last_sample(&self) -> u64 {
        self.s.last
    }

    /// Running time of the current session in seconds (cheap, for per-frame labels).
    pub fn dur_s(&self) -> f64 {
        (self.s.last.saturating_sub(self.s.start)) as f64 / 1000.0
    }

    pub fn current_summary(&self) -> SessionSummary {
        self.summary_of(&self.s, t("l\u{00e4}uft", "running"))
    }

    /// The newest `limit` completed sessions, from the index (no file reads).
    pub fn list_sessions(&self, limit: usize) -> Vec<SessionSummary> {
        self.index.iter().take(limit).cloned().collect()
    }

    pub fn load_session_detail(&self, id: &str) -> Option<SessionFileArchive> {
        if !storage::is_valid_session_id(id) {
            return None;
        }
        let file = self.sessions_dir.join(format!("{}.json", id));
        storage::read_json_with_fallback(&file).ok().flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::power::{compute, RawSensorSample, Settings};

    #[test]
    fn tracks_session_min_avg_max_and_deserializes_legacy_state() {
        let dir = std::env::temp_dir().join(format!("sw-session-stats-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut mgr = SessionManager::new(dir.clone());
        let s = Settings {
            mode: "measured".to_string(),
            rest_w: 30.0,
            monitors: Vec::new(),
            ..Default::default()
        };

        let samples = [
            (30.0, 20.0), // low
            (95.0, 180.0), // peak
            (55.0, 60.0), // mid
        ];
        let base_t = now_ms();
        for (idx, (cpu, gpu)) in samples.iter().enumerate() {
            let raw = RawSensorSample {
                cpu_w: Some(*cpu),
                gpu_w: Some(*gpu),
                util: 25.0,
                rapl_available: true,
                nv_available: true,
                ..Default::default()
            };
            let r = compute(&raw, &s, false);
            mgr.add_with_timing(&r, 35.0, (0.0, 0.0), base_t + (idx as u64) * 2000, 2.0);
        }

        assert!(mgr.s.min_w.is_some());
        let min_w = mgr.s.min_w.unwrap();
        assert!(min_w < mgr.s.peak.w);
        assert_eq!(mgr.total_stats.count, 3);
        assert_eq!(mgr.total_stats.min, Some(min_w));
        assert_eq!(mgr.total_stats.max, mgr.s.peak.w);
        assert!(mgr.total_stats.avg() > min_w && mgr.total_stats.avg() < mgr.s.peak.w);
        assert_eq!(mgr.cpu_stats.min, Some(30.0));
        assert_eq!(mgr.cpu_stats.max, 95.0);
        assert!((mgr.cpu_stats.avg() - 60.0).abs() < 1e-6);
        assert_eq!(mgr.gpu_stats.min, Some(20.0));
        assert_eq!(mgr.gpu_stats.max, 180.0);

        // Legacy current.json without "minW" deserializes cleanly with min_w = None
        let legacy_json = r#"{
            "id": "2026-01-01T00-00-00-000Z",
            "start": 1000,
            "last": 5000,
            "wh": 1.2,
            "cost": 0.04,
            "whMeasured": 1.2,
            "whEstimated": 1.1,
            "peak": {"w": 150.0, "t": 3000},
            "minutes": [],
            "spikes": [],
            "topProcs": {}
        }"#;
        let legacy: SessionState = serde_json::from_str(legacy_json).expect("legacy SessionState");
        assert_eq!(legacy.min_w, None);
        assert_eq!(legacy.peak.w, 150.0);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn session_summary_ignores_legacy_big_spikes_and_localizes_reasons() {
        let legacy_summary_json = r#"{
            "id": "2026-11-18T13-09-04-425Z",
            "start": 1000,
            "end": 61000,
            "reason": "Gute Nacht",
            "durS": 60.0,
            "wh": 3.5,
            "cost": 0.12,
            "avgW": 210.0,
            "whMeasured": 2.4,
            "whEstimated": 1.1,
            "peak": {"w": 280.0, "t": 30000},
            "spikes": 1,
            "bigSpikes": [{"start": 20000, "end": 40000, "base": 150.0, "peak": 280.0, "peakT": 30000, "extraWh": 0.5, "extraCt": 0.02, "cpuRise": 50.0, "gpuRise": 80.0}],
            "top": []
        }"#;
        let parsed: SessionSummary =
            serde_json::from_str(legacy_summary_json).expect("ignores legacy bigSpikes");
        assert_eq!(parsed.id, "2026-11-18T13-09-04-425Z");
        assert_eq!(parsed.spikes, 1);

        // Re-serializing no longer bloats sessions-index.json with bigSpikes.
        let out = serde_json::to_string(&parsed).expect("serialize");
        assert!(!out.contains("bigSpikes"));

        // Localizes both DE and EN stored reason strings cleanly.
        let _lock = crate::i18n::test_locale_lock();
        let prev_en = crate::i18n::is_en();
        crate::i18n::set_en(true);
        assert_eq!(localize_reason("Gute Nacht"), "Good night");
        assert_eq!(localize_reason("Energiesparmodus"), "Sleep");
        crate::i18n::set_en(false);
        assert_eq!(localize_reason("Good night"), "Gute Nacht");
        assert_eq!(localize_reason("widget closed"), "Widget beendet");
        crate::i18n::set_en(prev_en);
    }

    fn make_reading(watts: f64, cpu_w: f64, gpu_w: f64, fg: Option<&str>) -> ComputedReading {
        let mut r = ComputedReading::placeholder(&Settings::default());
        r.watts = watts;
        r.measured_w = watts;
        r.estimated_w = watts * 0.95;
        r.parts.cpu.w = cpu_w;
        r.parts.gpu.w = gpu_w;
        r.fg = fg.map(str::to_string);
        r.top = vec![TopProcSample {
            n: "blender".to_string(),
            c: 75.0,
        }];
        r
    }

    #[test]
    fn spike_detection_triggers_accumulates_and_closes_after_calm() {
        let dir = std::env::temp_dir().join(format!("sw-session-spike-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut mgr = SessionManager::new(dir.clone());
        let t0 = 1_700_000_000_000u64;

        // 20 calm baseline samples at 150 W (threshold = 150 + max(52.5, 60) = 210 W).
        for i in 0..20u64 {
            let r = make_reading(150.0, 30.0, 20.0, Some("Code"));
            assert!(mgr.add_with_timing(&r, 35.0, (0.0, 0.0), t0 + i * 2000, 2.0).is_none());
        }
        assert_eq!(mgr.s.spikes.len(), 0);

        // 1st high sample does NOT trigger yet (requires above >= 2).
        let hi1 = make_reading(260.0, 110.0, 50.0, Some("Blender"));
        assert!(mgr.add_with_timing(&hi1, 35.0, (0.0, 0.0), t0 + 40_000, 2.0).is_none());
        assert_eq!(mgr.s.spikes.len(), 0);

        // 2nd consecutive high sample triggers the spike!
        let hi2 = make_reading(290.0, 130.0, 60.0, Some("Blender"));
        let started = mgr.add_with_timing(&hi2, 35.0, (0.0, 0.0), t0 + 42_000, 2.0);
        assert!(started.is_some());
        assert_eq!(mgr.s.spikes.len(), 1);
        assert_eq!(mgr.unseen(), 1);

        // 3rd high sample raises peak and accumulates extra Wh/ct.
        let hi3 = make_reading(320.0, 150.0, 70.0, Some("Blender"));
        assert!(mgr.add_with_timing(&hi3, 35.0, (0.0, 0.0), t0 + 44_000, 2.0).is_none());

        // 3 calm samples close the active spike cleanly.
        let calm = make_reading(150.0, 30.0, 20.0, Some("Code"));
        assert!(mgr.add_with_timing(&calm, 35.0, (0.0, 0.0), t0 + 46_000, 2.0).is_none());
        assert!(mgr.add_with_timing(&calm, 35.0, (0.0, 0.0), t0 + 48_000, 2.0).is_none());
        let closed = mgr.add_with_timing(&calm, 35.0, (0.0, 0.0), t0 + 50_000, 2.0);
        let sp = closed.expect("spike closes on 3rd calm sample");
        assert!((sp.peak - 320.0).abs() < 1e-6);
        assert!(sp.extra_wh > 0.1);
        assert!(sp.extra_ct > 0.0);
        assert!((sp.cpu_rise - 120.0).abs() < 1e-6);
        let cause = sp.cause_line();
        assert!(cause.contains("Blender"), "cause={cause}");
        assert!(!cause.contains("blender"), "duplicate lowercase entry in cause={cause}");

        mgr.mark_seen();
        assert_eq!(mgr.unseen(), 0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn session_accumulation_ignores_gaps_over_max_dt_and_compacts_minutes() {
        let dir = std::env::temp_dir().join(format!("sw-session-accum-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut mgr = SessionManager::new(dir.clone());
        let t0 = 1_700_000_000_000u64;
        mgr.s.start = t0;
        mgr.s.last = t0;

        let r = make_reading(180.0, 40.0, 30.0, None);
        // Normal 2 s sample adds 180 * (2/3600) = 0.1 Wh, cost = 0.0001 * 40 = 0.004 ct.
        mgr.add_with_timing(&r, 40.0, (0.0, 0.0), t0 + 2_000, 2.0);
        let wh_after_one = mgr.s.wh;
        assert!((wh_after_one - 0.1).abs() < 1e-6);
        assert!((mgr.s.cost - 0.004).abs() < 1e-9);

        // Gap of 25 s (> MAX_DT = 10 s) must NOT integrate bogus energy.
        mgr.add_with_timing(&r, 40.0, (0.0, 0.0), t0 + 27_000, 25.0);
        assert!((mgr.s.wh - wh_after_one).abs() < 1e-9);

        // compact_minute averages raw sum/n buckets and preserves pre-averaged buckets.
        let raw_bucket = MinuteBucket {
            t: t0,
            sum: 400.0,
            avg: None,
            max: 120.0,
            cpu: 100.0,
            gpu: 80.0,
            n: 4,
            top: Vec::new(),
        };
        let cm = compact_minute(&raw_bucket);
        assert_eq!(cm.avg, 100.0);
        assert_eq!(cm.cpu, 25.0);
        assert_eq!(cm.gpu, 20.0);

        let pre_avg = MinuteBucket {
            t: t0,
            sum: 0.0,
            avg: Some(152.4),
            max: 160.2,
            cpu: 28.0,
            gpu: 12.0,
            n: 1,
            top: Vec::new(),
        };
        let cm2 = compact_minute(&pre_avg);
        assert_eq!(cm2.avg, 152.0);
        assert_eq!(cm2.max, 160.0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn finalize_archive_roundtrip_and_path_traversal_rejection() {
        let dir = std::env::temp_dir().join(format!("sw-session-fin-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut mgr = SessionManager::new(dir.clone());
        let t0 = 1_700_000_000_000u64;
        mgr.s.start = t0;
        mgr.s.last = t0;

        let r = make_reading(200.0, 50.0, 60.0, Some("Game"));
        for i in 1..=35u64 {
            mgr.add_with_timing(&r, 35.0, (0.0, 0.0), t0 + i * 2000, 2.0);
        }
        let summary = mgr.finalize("Good night");
        assert_eq!(mgr.session_count(), 1);
        assert!(!mgr.current_file.exists());

        let loaded = mgr
            .load_session_detail(&summary.id)
            .expect("archived session detail loads cleanly");
        assert_eq!(loaded.summary.id, summary.id);
        assert!((loaded.summary.avg_w - 200.0).abs() < 2.0);

        // Path traversal IDs must always be rejected.
        assert!(mgr.load_session_detail("../settings").is_none());
        assert!(mgr.load_session_detail(r"..\settings").is_none());
        assert!(mgr.load_session_detail("").is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn recover_previous_uses_shutdown_marker_and_archives_session() {
        let _lock = crate::i18n::test_locale_lock();
        let prev_en = crate::i18n::is_en();
        crate::i18n::set_en(true);

        let dir = std::env::temp_dir().join(format!("sw-session-recover-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::create_dir_all(&dir);

        let state = SessionState {
            id: "2026-12-15T10-00-00-000Z".to_string(),
            start: 1_000_000,
            last: 1_120_000, // 120 s >= 60 s minimum
            wh: 6.0,
            cost: 0.21,
            wh_measured: 4.0,
            wh_estimated: 2.0,
            peak: PeakRecord { w: 220.0, t: 1_060_000 },
            min_w: Some(150.0),
            minutes: Vec::new(),
            spikes: Vec::new(),
            top_procs: HashMap::new(),
        };
        storage::atomic_write_json(&dir.join("current.json"), &state).unwrap();
        let marker = EndMarker {
            kind: EndKind::Shutdown,
            t: 1_130_000,
        };
        storage::atomic_write_json(&dir.join(endsession::MARKER_FILE), &marker).unwrap();

        let mgr = SessionManager::new(dir.clone());
        let rec = mgr.recovered.as_ref().expect("previous session recovered");
        assert_eq!(rec.id, "2026-12-15T10-00-00-000Z");
        assert_eq!(rec.reason, "PC shut down or restarted");
        assert_eq!(mgr.session_count(), 1);
        assert!(!dir.join("current.json").exists());
        assert!(!dir.join(endsession::MARKER_FILE).exists());

        crate::i18n::set_en(prev_en);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn finalize_does_not_insert_ghost_index_entry_on_archive_write_failure() {
        let dir = std::env::temp_dir().join(format!("sw-session-ghost-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut mgr = SessionManager::new(dir.clone());
        let r = make_reading(180.0, 40.0, 40.0, None);
        let t0 = 2_000_000u64;
        mgr.s.start = t0;
        mgr.s.last = t0;
        mgr.add_with_timing(&r, 35.0, (0.0, 0.0), t0 + 2000, 2.0);
        mgr.save();
        assert!(mgr.current_file.exists());

        // Force `write_final_checked` to fail via an invalid session ID.
        mgr.s.id = "../bad-id".to_string();
        let _ = mgr.finalize("Good night");
        assert_eq!(mgr.session_count(), 0, "ghost entry must not be added to index");
        assert!(mgr.current_file.exists(), "current.json must remain on write failure");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn io_epoch_guard_skips_stale_deferred_write_after_finalize() {
        let dir = std::env::temp_dir().join(format!("sw-session-epoch-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut mgr = SessionManager::new(dir.clone());
        let io_mu = Mutex::new(());
        let io_epoch = mgr.io_epoch();
        let shutdown = AtomicBool::new(false);

        let r = make_reading(220.0, 60.0, 60.0, None);
        let t0 = now_ms();
        mgr.s.start = t0;
        mgr.s.last = t0;
        let start_epoch = io_epoch.load(Ordering::Acquire);
        // Sampler produces a deferred checkpoint at `start_epoch` and releases `session_mgr`.
        let (_, stale_pending) =
            mgr.add_with_timing_deferred(&r, 35.0, (0.0, 0.0), t0 + 2000, 2.0);
        assert!(!stale_pending.is_empty());
        assert_eq!(stale_pending.epoch, start_epoch);

        // Before sampler flushes, UI thread finalizes session (bumping epoch & deleting current.json).
        {
            let _g = io_mu.lock().unwrap();
            let _ = mgr.finalize("Good night");
        }
        assert!(io_epoch.load(Ordering::Acquire) > start_epoch);
        assert!(!mgr.current_file.exists(), "finalize must remove current.json");
        let days_after_finalize = fs::read(dir.join("days.json")).unwrap();

        // Resumed sampler attempts to flush stale `PendingSessionIo` -> MUST be skipped!
        let wrote_gen = flush_pending_io_guarded(stale_pending, &io_mu, &io_epoch, &shutdown);
        assert!(wrote_gen.is_none(), "stale deferred write must be skipped");
        assert!(
            !mgr.current_file.exists(),
            "stale sampler write must NEVER resurrect deleted current.json"
        );
        assert_eq!(
            fs::read(dir.join("days.json")).unwrap(),
            days_after_finalize,
            "stale sampler write must NEVER overwrite finalized days.json"
        );

        // Also verify shutdown flag skips pending writes even when epoch matches.
        let (_, shutdown_pending) =
            mgr.add_with_timing_deferred(&r, 35.0, (0.0, 0.0), t0 + 4000, 2.0);
        shutdown.store(true, Ordering::Release);
        assert!(
            flush_pending_io_guarded(shutdown_pending, &io_mu, &io_epoch, &shutdown).is_none()
        );
        assert!(!mgr.current_file.exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn v26_backward_compat_deserializes_current_and_archive_without_top_fields() {
        // 1. Legacy v2.6.0 current.json (MinuteBucket and Spike lack `top` / `topApps`)
        let v26_current = r#"{
            "id": "2026-12-01T10-00-00-000Z",
            "start": 100000,
            "last": 220000,
            "wh": 6.5,
            "cost": 0.23,
            "whMeasured": 5.0,
            "whEstimated": 1.5,
            "peak": {"w": 240.0, "t": 150000},
            "minutes": [
                {"t": 120000, "sum": 360.0, "max": 200.0, "cpu": 80.0, "gpu": 60.0, "n": 2}
            ],
            "spikes": [
                {
                    "start": 140000, "end": 160000, "base": 140.0, "peak": 240.0, "peakT": 150000,
                    "extraWh": 0.5, "extraCt": 0.02, "cpuRise": 60.0, "gpuRise": 40.0,
                    "procs": [{"n": "blender", "c": 75.0}], "fg": "Blender"
                }
            ],
            "topProcs": {}
        }"#;
        let state: SessionState =
            serde_json::from_str(v26_current).expect("v2.6.0 current.json compat");
        assert_eq!(state.minutes.len(), 1);
        assert!(state.minutes[0].top.is_empty());
        assert_eq!(state.spikes.len(), 1);
        assert!(state.spikes[0].top_apps.is_empty());
        assert_eq!(state.spikes[0].procs.len(), 1);

        // 2. Legacy v2.6.0 sessions/*.json archive (CompactMinute and Spike lack `top` / `topApps`)
        let v26_archive = r#"{
            "summary": {
                "id": "2026-12-01T10-00-00-000Z",
                "start": 100000, "end": 220000, "reason": "Good night", "durS": 120.0,
                "wh": 6.5, "cost": 0.23, "avgW": 195.0, "whMeasured": 5.0, "whEstimated": 1.5,
                "peak": {"w": 240.0, "t": 150000}, "spikes": 1, "top": []
            },
            "minutes": [
                {"t": 120000, "avg": 180.0, "max": 200.0, "cpu": 40.0, "gpu": 30.0}
            ],
            "spikes": [
                {
                    "start": 140000, "end": 160000, "base": 140.0, "peak": 240.0, "peakT": 150000,
                    "extraWh": 0.5, "extraCt": 0.02, "cpuRise": 60.0, "gpuRise": 40.0, "fg": null
                }
            ]
        }"#;
        let arch: SessionFileArchive =
            serde_json::from_str(v26_archive).expect("v2.6.0 archive compat");
        assert_eq!(arch.minutes.len(), 1);
        assert!(arch.minutes[0].top.is_empty());
        assert!(arch.spikes[0].top_apps.is_empty());

        // 3. LiveSample backward compat & JSON array serialization for Arc<Vec<MomentApp>>
        let legacy_live: LiveSample =
            serde_json::from_str(r#"{"t":1000,"w":150.0,"cpu":40.0,"gpu":30.0}"#)
                .expect("legacy LiveSample");
        assert!(legacy_live.top.is_empty());
        let ser_empty = serde_json::to_string(&legacy_live).unwrap();
        assert!(!ser_empty.contains("\"top\""));

        let populated_live = LiveSample {
            t: 2000,
            w: 220.0,
            cpu: 75.0,
            gpu: 55.0,
            rx: 0.0,
            tx: 0.0,
            top: Arc::new(vec![MomentApp {
                n: "chrome".into(),
                c: 14.2,
                m: 1840,
            }]),
        };
        let ser_pop = serde_json::to_value(&populated_live).unwrap();
        assert!(ser_pop["top"].is_array());
        assert_eq!(ser_pop["top"][0]["n"], "chrome");
        assert_eq!(ser_pop["top"][0]["m"], 1840);
        let rt: LiveSample = serde_json::from_value(ser_pop).unwrap();
        assert_eq!(*rt.top, *populated_live.top);
    }

    #[test]
    fn moment_app_utf8_truncation_arc_sharing_and_archive_dedup() {
        // UTF-8 safe truncation to max 24 chars with multi-byte umlauts and CJK chars
        let long_utf8 = "B\u{00fc}ro-\u{00dc}berwachung-\u{00d6}ko-Steuerung-Extra";
        let app = MomentApp::new(long_utf8, 12.345, 512 * 1_048_576);
        assert_eq!(app.n.chars().count(), 24);
        assert_eq!(app.n, "B\u{00fc}ro-\u{00dc}berwachung-\u{00d6}ko-Ste");
        assert!((app.c - 12.3).abs() < 1e-4);
        assert_eq!(app.m, 512);

        // Cap at <= 3 apps
        let five = vec![
            MomentApp { n: "a".into(), c: 10.0, m: 100 },
            MomentApp { n: "b".into(), c: 8.0, m: 90 },
            MomentApp { n: "c".into(), c: 6.0, m: 80 },
            MomentApp { n: "d".into(), c: 4.0, m: 70 },
            MomentApp { n: "e".into(), c: 2.0, m: 60 },
        ];
        assert_eq!(sanitize_moment_apps(&five).len(), 3);

        // Arc sharing across unchanged ticks + MinuteBucket peak tracking + reset bumps io_epoch
        let dir = std::env::temp_dir().join(format!("sw-session-moment-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut mgr = SessionManager::new(dir.clone());
        let t0 = 1_700_000_040_000u64;
        let mut r1 = make_reading(150.0, 30.0, 20.0, Some("Code"));
        r1.top_moment = vec![MomentApp { n: "code".into(), c: 5.0, m: 900 }];
        mgr.add_with_timing(&r1, 35.0, (0.0, 0.0), t0, 2.0);
        mgr.add_with_timing(&r1, 35.0, (0.0, 0.0), t0 + 2000, 2.0);
        assert!(
            Arc::ptr_eq(&mgr.live[0].top, &mgr.live[1].top),
            "unchanged ticks must share the same Arc<Vec<MomentApp>>"
        );

        let mut r_peak = make_reading(260.0, 120.0, 40.0, Some("Blender"));
        r_peak.top_moment = vec![MomentApp { n: "blender".into(), c: 65.0, m: 3200 }];
        mgr.add_with_timing(&r_peak, 35.0, (0.0, 0.0), t0 + 4000, 2.0);
        assert_eq!(mgr.s.minutes.last().unwrap().top[0].n, "blender");

        let epoch_before_reset = mgr.io_epoch().load(Ordering::Acquire);
        mgr.reset();
        assert!(mgr.io_epoch().load(Ordering::Acquire) > epoch_before_reset);

        // Smart archive dedup rules on CompactMinute
        let make_mb = |i: u64, avg: f64, max: f64, app_name: &str| MinuteBucket {
            t: t0 + i * 60_000,
            sum: 0.0,
            avg: Some(avg),
            max,
            cpu: 30.0,
            gpu: 20.0,
            n: 1,
            top: vec![
                MomentApp { n: app_name.into(), c: 12.0, m: 500 },
                MomentApp { n: "b".into(), c: 5.0, m: 200 },
                MomentApp { n: "c".into(), c: 3.0, m: 100 },
                MomentApp { n: "overflow_4th".into(), c: 1.0, m: 50 },
            ],
        };
        let minutes = vec![
            make_mb(0, 150.0, 155.0, "code"),    // i == 0 -> KEEP
            make_mb(1, 152.0, 156.0, "code"),    // steady -> DEDUP (empty)
            make_mb(2, 165.0, 170.0, "code"),    // |165 - 150| >= 10 -> KEEP
            make_mb(3, 166.0, 195.0, "code"),    // max - avg == 29 >= 25 -> KEEP
            make_mb(4, 167.0, 170.0, "blender"), // top1 changed -> KEEP
            make_mb(5, 167.0, 170.0, "blender"), // i % 5 == 0 -> KEEP
            make_mb(6, 168.0, 172.0, "blender"), // steady -> DEDUP (empty)
        ];
        let compacted = compact_minutes_with_dedup(&minutes);
        assert_eq!(compacted.len(), 7);
        assert_eq!(compacted[0].top.len(), 3);
        assert!(compacted[1].top.is_empty());
        assert_eq!(compacted[2].top.len(), 3);
        assert_eq!(compacted[3].top.len(), 3);
        assert_eq!(compacted[4].top[0].n, "blender");
        assert_eq!(compacted[5].top.len(), 3);
        assert!(compacted[6].top.is_empty());

        let _ = fs::remove_dir_all(&dir);
    }
}
