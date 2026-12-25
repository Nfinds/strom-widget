//! Early-exit, strictly read-only local MCP (Model Context Protocol) JSON-RPC 2.0 stdio server.
//!
//! Invoked via `Strom-Widget.exe --mcp` before single-instance locking, GUI/OpenGL setup, or any
//! taskbar threads start:
//! - 0 ms / 0 bytes overhead on normal GUI launches.
//! - ~4-5 MB working set when running as an MCP server alongside a live GUI instance.
//! - 100% Zero-Admin, 100% read-only (never writes files, never creates `.corrupt`/`.tmp`,
//!   never probes local HTTP ports, never terminates processes).

use crate::daybook::{self, DayBook, DayStats};
use crate::disk::{DiskSample, DiskSampler};
use crate::power::{self, Settings};
use crate::procs::ProcTable;
use crate::sensors::{
    format_listener_addr, format_listener_url, friendly_process_title, get_listening_tcp_ports,
    passive_dev_hint, prefer_listener_addr, query_memory_perf_info, query_process_image_basename,
    query_ram_usage_pct, strip_exe_suffix, CpuPerfSampler, NetSampler, HIDDEN_SYSTEM_PORTS,
    HIDDEN_SYSTEM_PROCS,
};
use crate::session::{SessionFileArchive, SessionState, SessionSummary, Spike};
use crate::storage;
use crate::ui::system::{is_db_port, is_dev_port};
use chrono::{Duration as ChronoDuration, NaiveDate};
use serde_json::{json, Map, Value};
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::{self, BufRead, ErrorKind, Write};
use std::net::IpAddr;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use windows::Win32::System::SystemInformation::{GetSystemInfo, SYSTEM_INFO};

/// Hard maximum line size accepted from stdin (256 KiB) to prevent OOM on malformed input.
pub const MAX_LINE_BYTES: usize = 262_144;

const SUPPORTED_PROTOCOL_VERSIONS: &[&str] = &["2024-11-05", "2025-03-26", "2025-06-18"];
const DEFAULT_PROTOCOL_VERSION: &str = "2024-11-05";

const PROC_SAMPLE_STALE: Duration = Duration::from_secs(2);
const PROC_BASELINE_DELAY: Duration = Duration::from_millis(200);
const OVERVIEW_LIVE_DELAY: Duration = Duration::from_millis(100);

const ERR_PARSE: i64 = -32700;
const ERR_INVALID_REQUEST: i64 = -32600;
const ERR_METHOD_NOT_FOUND: i64 = -32601;
const ERR_INVALID_PARAMS: i64 = -32602;

enum LineRead {
    Eof,
    Oversized,
    InvalidUtf8,
    Line(String),
}

/// Reads a single `\n`-delimited line bounded strictly to `MAX_LINE_BYTES` (excluding trailing
/// `\r`/`\n`). If a line exceeds `MAX_LINE_BYTES`, drains and discards the rest of that line
/// through the terminating `\n` (or EOF) so the next request on the stream parses cleanly.
///
/// Correctly handles an exact `MAX_LINE_BYTES` payload terminated by `\r\n` even when `\r` lands
/// at the end of one `fill_buf()` chunk and `\n` begins the next.
fn read_bounded_line<R: BufRead>(reader: &mut R) -> io::Result<LineRead> {
    let mut buf: Vec<u8> = Vec::new();
    let mut oversized = false;
    let mut saw_any = false;
    let mut saw_newline = false;

    loop {
        let available = match reader.fill_buf() {
            Ok(b) => b,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        if available.is_empty() {
            if !saw_any {
                return Ok(LineRead::Eof);
            }
            break;
        }
        saw_any = true;

        if let Some(nl_pos) = available.iter().position(|&b| b == b'\n') {
            saw_newline = true;
            if !oversized {
                let payload = &available[..nl_pos];
                // Allow up to MAX_LINE_BYTES + 1 temporarily so a trailing `\r` (either in this
                // chunk or at the end of `buf` from the previous chunk) can be stripped cleanly.
                if buf.len().saturating_add(payload.len()) > MAX_LINE_BYTES + 1 {
                    oversized = true;
                    buf.clear();
                } else {
                    buf.extend_from_slice(payload);
                    if buf.ends_with(b"\r") {
                        buf.pop();
                    }
                    if buf.len() > MAX_LINE_BYTES {
                        oversized = true;
                        buf.clear();
                    }
                }
            }
            reader.consume(nl_pos + 1);
            break;
        }

        let len = available.len();
        if !oversized {
            let new_len = buf.len().saturating_add(len);
            if new_len <= MAX_LINE_BYTES
                || (new_len == MAX_LINE_BYTES + 1 && available.last() == Some(&b'\r'))
            {
                buf.extend_from_slice(available);
            } else {
                oversized = true;
                buf.clear();
            }
        }
        reader.consume(len);
    }

    if !oversized && !saw_newline && buf.len() > MAX_LINE_BYTES {
        oversized = true;
        buf.clear();
    }
    if oversized {
        return Ok(LineRead::Oversized);
    }
    match String::from_utf8(buf) {
        Ok(s) => Ok(LineRead::Line(s)),
        Err(_) => Ok(LineRead::InvalidUtf8),
    }
}

fn query_logical_cores() -> f64 {
    let mut si = SYSTEM_INFO::default();
    unsafe { GetSystemInfo(&mut si) };
    (si.dwNumberOfProcessors as f64).max(1.0)
}

fn is_valid_rpc_id(v: &Value) -> bool {
    matches!(v, Value::String(_) | Value::Number(_) | Value::Null)
}

fn finite_or_zero(v: f64) -> f64 {
    if v.is_finite() {
        v
    } else {
        0.0
    }
}

fn round1(v: f64) -> f64 {
    let v = finite_or_zero(v);
    (v * 10.0).round() / 10.0
}

fn round2(v: f64) -> f64 {
    let v = finite_or_zero(v);
    (v * 100.0).round() / 100.0
}

fn cmp_f64_desc(a: f64, b: f64) -> Ordering {
    let fa = if a.is_finite() { a } else { f64::NEG_INFINITY };
    let fb = if b.is_finite() { b } else { f64::NEG_INFINITY };
    fb.partial_cmp(&fa).unwrap_or(Ordering::Equal)
}

fn rpc_result(id: Value, result: Value) -> String {
    serde_json::to_string(&json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result,
    }))
    .unwrap_or_else(|_| r#"{"jsonrpc":"2.0","id":null,"error":{"code":-32603,"message":"Serialization error"}}"#.to_string())
}

fn rpc_error(id: Value, code: i64, message: &str) -> String {
    serde_json::to_string(&json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message,
        }
    }))
    .unwrap_or_else(|_| r#"{"jsonrpc":"2.0","id":null,"error":{"code":-32603,"message":"Serialization error"}}"#.to_string())
}

fn tool_ok(payload: Value) -> Value {
    let text = serde_json::to_string(&payload).unwrap_or_else(|_| "{}".to_string());
    json!({
        "content": [{ "type": "text", "text": text }],
        "isError": false,
    })
}

fn tool_err(message: impl Into<String>) -> Value {
    json!({
        "content": [{ "type": "text", "text": message.into() }],
        "isError": true,
    })
}

/// Formats an `Invalid session_id` tool error without echoing arbitrarily huge or control-char
/// untrusted input verbatim (capped to 64 visible characters).
fn invalid_session_id_err(sid: &str) -> Value {
    let mut preview: String = sid
        .chars()
        .map(|c| if c.is_control() { '?' } else { c })
        .take(64)
        .collect();
    if sid.chars().count() > 64 {
        preview.push_str("...");
    }
    tool_err(format!("Invalid session_id: {preview}"))
}

fn reject_unknown_keys(args: &Map<String, Value>, allowed: &[&str]) -> Result<(), String> {
    for key in args.keys() {
        if !allowed.iter().any(|&a| a == key) {
            return Err(format!("Unknown argument: {key}"));
        }
    }
    Ok(())
}

fn parse_optional_enum(
    args: &Map<String, Value>,
    key: &str,
    allowed: &[&'static str],
    default: &'static str,
) -> Result<&'static str, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::String(s)) => {
            for &opt in allowed {
                if s == opt {
                    return Ok(opt);
                }
            }
            Err(format!(
                "Invalid '{key}': expected one of {}",
                allowed.join(", ")
            ))
        }
        Some(_) => Err(format!("Invalid '{key}': expected string")),
    }
}

fn parse_optional_limit(
    args: &Map<String, Value>,
    key: &str,
    min: usize,
    max: usize,
    default: usize,
) -> Result<usize, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Number(n)) => {
            if n.is_f64() {
                return Err(format!("Invalid '{key}': expected integer in {min}..={max}"));
            }
            let Some(v) = n.as_u64() else {
                return Err(format!("Invalid '{key}': expected integer in {min}..={max}"));
            };
            let v = usize::try_from(v).unwrap_or(usize::MAX);
            if v < min || v > max {
                return Err(format!(
                    "Invalid '{key}': must be between {min} and {max}"
                ));
            }
            Ok(v)
        }
        Some(_) => Err(format!("Invalid '{key}': expected integer in {min}..={max}")),
    }
}

fn parse_optional_bool(
    args: &Map<String, Value>,
    key: &str,
    default: bool,
) -> Result<bool, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(format!("Invalid '{key}': expected boolean")),
    }
}

fn parse_optional_string<'a>(
    args: &'a Map<String, Value>,
    key: &str,
) -> Result<Option<&'a str>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.as_str())),
        Some(_) => Err(format!("Invalid '{key}': expected string")),
    }
}

/// Deterministic English spike cause summary (independent of global UI locale atomic state).
fn spike_cause_summary(sp: &Spike) -> String {
    let mut parts = Vec::new();
    if sp.gpu_rise > 25.0 || sp.cpu_rise > 25.0 {
        if sp.gpu_rise >= sp.cpu_rise {
            parts.push(format!("Graphics card +{:.0} W", finite_or_zero(sp.gpu_rise)));
        } else {
            parts.push(format!("Processor +{:.0} W", finite_or_zero(sp.cpu_rise)));
        }
    }
    let mut who: Vec<String> = sp.procs.iter().take(2).map(|p| p.n.clone()).collect();
    if let Some(ref fg) = sp.fg {
        who.retain(|w| !w.eq_ignore_ascii_case(fg));
        who.insert(0, fg.clone());
    }
    if !who.is_empty() {
        parts.push(who.into_iter().take(2).collect::<Vec<_>>().join(", "));
    }
    if parts.is_empty() {
        "Cause unclear".to_string()
    } else {
        parts.join(" - ")
    }
}

fn format_spike_json(sp: &Spike) -> Value {
    json!({
        "start_ms": sp.start,
        "end_ms": sp.end,
        "peak_t_ms": sp.peak_t,
        "base_w": round1(sp.base),
        "peak_w": round1(sp.peak),
        "extra_wh": round2(sp.extra_wh),
        "extra_ct": round2(sp.extra_ct),
        "cpu_rise_w": round1(sp.cpu_rise),
        "gpu_rise_w": round1(sp.gpu_rise),
        "fg": sp.fg,
        "procs": sp.procs,
        "top_apps": sp.top_apps,
        "cause": spike_cause_summary(sp),
    })
}

fn format_day_json(date: NaiveDate, d: &DayStats, include_hours: bool) -> Value {
    let mut obj = json!({
        "date": date.format("%Y-%m-%d").to_string(),
        "wh": round2(d.wh),
        "cost_ct": round2(d.cost),
        "on_s": round1(d.on_s),
        "avg_w": round1(d.avg_w()),
        "peak_w": round1(d.peak_w),
        "rx_bytes": finite_or_zero(d.rx).round() as u64,
        "tx_bytes": finite_or_zero(d.tx).round() as u64,
    });
    if include_hours {
        let hours: Vec<f64> = d.hours.iter().map(|&h| round2(h)).collect();
        if let Some(map) = obj.as_object_mut() {
            map.insert("hours".to_string(), json!(hours));
        }
    }
    obj
}

fn estimate_live_watts(settings: &Settings, cpu_pct: f64) -> f64 {
    let util = finite_or_zero(cpu_pct).clamp(0.0, 100.0);
    let cpu_lo = finite_or_zero(settings.cpu_idle_w).max(0.0);
    let cpu_hi = finite_or_zero(settings.cpu_max_w).max(cpu_lo);
    let cpu_w = cpu_lo + (cpu_hi - cpu_lo) * (util / 100.0).powf(0.75);
    let gpu_w = finite_or_zero(settings.gpu_idle_w).max(0.0);
    let rest_w = finite_or_zero(settings.rest_w).max(0.0);
    let dc = cpu_w + gpu_w + rest_w;
    let eff = power::psu_efficiency_for(dc, settings.psu_w, &settings.psu_rating);
    let mons = power::effective_monitor_watts(&settings.monitors, None, 1.0);
    round1(dc / eff + mons)
}

/// Strictly read-only local MCP server instance with injectable `data_dir` for isolated testing.
pub struct McpServer {
    data_dir: PathBuf,
    proc_table: Option<ProcTable>,
    last_proc_sample_at: Option<Instant>,
    num_cores: f64,
}

impl McpServer {
    pub fn new(data_dir: PathBuf) -> Self {
        Self {
            data_dir,
            proc_table: None,
            last_proc_sample_at: None,
            num_cores: query_logical_cores(),
        }
    }

    /// Runs the newline-delimited JSON-RPC 2.0 loop over arbitrary buffered I/O streams.
    pub fn run_on_io<R: BufRead, W: Write>(
        &mut self,
        mut reader: R,
        mut writer: W,
    ) -> io::Result<()> {
        loop {
            match read_bounded_line(&mut reader)? {
                LineRead::Eof => return Ok(()),
                LineRead::Oversized => {
                    let msg = rpc_error(
                        Value::Null,
                        ERR_INVALID_REQUEST,
                        "Invalid Request: line exceeds 256 KiB",
                    );
                    if let Err(e) = write_response_line(&mut writer, &msg) {
                        if e.kind() == ErrorKind::BrokenPipe {
                            return Ok(());
                        }
                        return Err(e);
                    }
                }
                LineRead::InvalidUtf8 => {
                    let msg = rpc_error(Value::Null, ERR_PARSE, "Parse error: invalid UTF-8");
                    if let Err(e) = write_response_line(&mut writer, &msg) {
                        if e.kind() == ErrorKind::BrokenPipe {
                            return Ok(());
                        }
                        return Err(e);
                    }
                }
                LineRead::Line(line) => {
                    if let Some(resp) = self.handle_line(&line) {
                        if let Err(e) = write_response_line(&mut writer, &resp) {
                            if e.kind() == ErrorKind::BrokenPipe {
                                return Ok(());
                            }
                            return Err(e);
                        }
                    }
                }
            }
        }
    }

    /// Dispatches a single JSON-RPC 2.0 line. Returns `None` for notifications or blank lines.
    pub fn handle_line(&mut self, line: &str) -> Option<String> {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return None;
        }
        if line.len() > MAX_LINE_BYTES {
            return Some(rpc_error(
                Value::Null,
                ERR_INVALID_REQUEST,
                "Invalid Request: line exceeds 256 KiB",
            ));
        }

        let val: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(_) => return Some(rpc_error(Value::Null, ERR_PARSE, "Parse error")),
        };

        let Some(obj) = val.as_object() else {
            return Some(rpc_error(
                Value::Null,
                ERR_INVALID_REQUEST,
                "Invalid Request: expected JSON object",
            ));
        };

        let raw_id = obj.get("id");
        if let Some(id_val) = raw_id {
            if !is_valid_rpc_id(id_val) {
                return Some(rpc_error(
                    Value::Null,
                    ERR_INVALID_REQUEST,
                    "Invalid Request: id must be string, number, or null",
                ));
            }
        }
        let err_id = raw_id.cloned().unwrap_or(Value::Null);

        // Strictly validate `"jsonrpc": "2.0"`.
        match obj.get("jsonrpc").and_then(|v| v.as_str()) {
            Some("2.0") => {}
            _ => {
                return Some(rpc_error(
                    err_id,
                    ERR_INVALID_REQUEST,
                    "Invalid Request: jsonrpc must be \"2.0\"",
                ));
            }
        }

        let Some(method) = obj.get("method").and_then(|v| v.as_str()) else {
            return Some(rpc_error(
                err_id,
                ERR_INVALID_REQUEST,
                "Invalid Request: missing or invalid method",
            ));
        };
        if method.is_empty() {
            return Some(rpc_error(
                err_id,
                ERR_INVALID_REQUEST,
                "Invalid Request: method must not be empty",
            ));
        }

        // JSON-RPC 2.0 notifications omit `"id"` and must NEVER emit a response on stdout.
        let id = raw_id.cloned()?;

        let params = obj.get("params");
        Some(self.dispatch_request(id, method, params))
    }

    fn dispatch_request(&mut self, id: Value, method: &str, params: Option<&Value>) -> String {
        match method {
            "initialize" => self.handle_initialize(id, params),
            "ping" => {
                if let Some(p) = params {
                    if !p.is_null() && !p.is_object() {
                        return rpc_error(id, ERR_INVALID_PARAMS, "Invalid params: expected object");
                    }
                }
                rpc_result(id, json!({}))
            }
            "tools/list" => {
                if let Some(p) = params {
                    if !p.is_null() && !p.is_object() {
                        return rpc_error(id, ERR_INVALID_PARAMS, "Invalid params: expected object");
                    }
                }
                rpc_result(id, json!({ "tools": tool_definitions() }))
            }
            "tools/call" => self.handle_tools_call(id, params),
            _ => rpc_error(id, ERR_METHOD_NOT_FOUND, &format!("Method not found: {method}")),
        }
    }

    fn handle_initialize(&self, id: Value, params: Option<&Value>) -> String {
        let mut chosen_version = DEFAULT_PROTOCOL_VERSION;
        if let Some(p) = params {
            if !p.is_null() {
                let Some(obj) = p.as_object() else {
                    return rpc_error(id, ERR_INVALID_PARAMS, "Invalid params: expected object");
                };
                if let Some(pv) = obj.get("protocolVersion") {
                    let Some(s) = pv.as_str() else {
                        return rpc_error(
                            id,
                            ERR_INVALID_PARAMS,
                            "Invalid params: protocolVersion must be a string",
                        );
                    };
                    if let Some(&matched) = SUPPORTED_PROTOCOL_VERSIONS.iter().find(|&&v| v == s) {
                        chosen_version = matched;
                    }
                }
            }
        }
        rpc_result(
            id,
            json!({
                "protocolVersion": chosen_version,
                "capabilities": {
                    "tools": {}
                },
                "serverInfo": {
                    "name": "strom-widget",
                    "version": env!("CARGO_PKG_VERSION"),
                }
            }),
        )
    }

    fn handle_tools_call(&mut self, id: Value, params: Option<&Value>) -> String {
        let Some(p_obj) = params.and_then(|v| v.as_object()) else {
            return rpc_error(
                id,
                ERR_INVALID_PARAMS,
                "Invalid params: tools/call requires an object",
            );
        };
        let Some(tool_name) = p_obj.get("name").and_then(|v| v.as_str()) else {
            return rpc_error(
                id,
                ERR_INVALID_PARAMS,
                "Invalid params: missing tool name",
            );
        };
        let empty_map = Map::new();
        let args = match p_obj.get("arguments") {
            None | Some(Value::Null) => &empty_map,
            Some(Value::Object(m)) => m,
            Some(_) => {
                return rpc_error(
                    id,
                    ERR_INVALID_PARAMS,
                    "Invalid params: arguments must be an object",
                );
            }
        };

        let result = match tool_name {
            "get_overview" => self.tool_get_overview(args),
            "list_processes" => self.tool_list_processes(args),
            "list_ports" => self.tool_list_ports(args),
            "get_spikes" => self.tool_get_spikes(args),
            "get_history" => self.tool_get_history(args),
            _ => tool_err(format!("Unknown tool: {tool_name}")),
        };
        rpc_result(id, result)
    }

    fn load_days_readonly(&self) -> io::Result<BTreeMap<NaiveDate, DayStats>> {
        storage::read_json_readonly::<BTreeMap<NaiveDate, DayStats>>(&self.data_dir.join("days.json"))
            .map(Option::unwrap_or_default)
    }

    fn tool_get_overview(&self, args: &Map<String, Value>) -> Value {
        if let Err(msg) = reject_unknown_keys(args, &[]) {
            return tool_err(msg);
        }

        let mut warnings: Vec<String> = Vec::new();
        let settings = match storage::read_json_readonly::<Value>(&self.data_dir.join("settings.json")) {
            Ok(Some(mut parsed)) => Settings::from_json_value(&mut parsed),
            Ok(None) => Settings::default(),
            Err(e) => {
                warnings.push(format!("Failed to read settings.json: {e}"));
                Settings::default()
            }
        };
        let current_state: Option<SessionState> =
            match storage::read_json_readonly(&self.data_dir.join("current.json")) {
                Ok(v) => v,
                Err(e) => {
                    warnings.push(format!("Failed to read current.json: {e}"));
                    None
                }
            };
        let days_map = match self.load_days_readonly() {
            Ok(m) => m,
            Err(e) => {
                warnings.push(format!("Failed to read days.json: {e}"));
                BTreeMap::new()
            }
        };
        let book = DayBook::from_days_readonly(days_map);
        let today_date = daybook::today();
        let today_stats = book.day(today_date).cloned().unwrap_or_default();
        let month_proj_ct = round2(daybook::month_projection(&book, today_date));

        // Fast, leak-free live snapshot (< 150 ms): prime CPU, Disk PDH, and Net counters,
        // wait briefly, sample once, and drop all handles cleanly via RAII.
        let mut cpu_sampler = CpuPerfSampler::new();
        let mut disk_sampler = DiskSampler::new();
        let mut net_sampler = NetSampler::new();
        std::thread::sleep(OVERVIEW_LIVE_DELAY);

        let cpu_pct = round1(cpu_sampler.sample().unwrap_or(0.0));
        let disk: DiskSample = disk_sampler
            .as_mut()
            .map(DiskSampler::sample)
            .unwrap_or_default();
        let (net_down_bps, net_up_bps, net_if_opt, _, _) = net_sampler.sample();
        drop(disk_sampler);
        drop(net_sampler);
        drop(cpu_sampler);

        let (ram_pct, mem_used_mb, mem_total_mb, mem_avail_mb) =
            if let Some((total_b, used_b, avail_b, _commit_b)) = query_memory_perf_info() {
                let pct = if total_b > 0 {
                    round1((used_b as f64 / total_b as f64) * 100.0)
                } else {
                    0.0
                };
                (
                    pct,
                    used_b / 1_048_576,
                    total_b / 1_048_576,
                    avail_b / 1_048_576,
                )
            } else {
                (round1(query_ram_usage_pct().unwrap_or(0.0)), 0, 0, 0)
            };

        let watts_from_session = current_state.as_ref().and_then(|s| {
            let last_min_w = s
                .minutes
                .last()
                .map(|m| m.avg_w())
                .filter(|w| w.is_finite() && *w > 0.0);
            if last_min_w.is_some() {
                return last_min_w.map(round1);
            }
            let dur_s = s.last.saturating_sub(s.start) as f64 / 1000.0;
            if dur_s > 0.0 && s.wh.is_finite() && s.wh > 0.0 {
                Some(round1(s.wh / (dur_s / 3600.0)))
            } else {
                None
            }
        });
        let watts_est_or_current =
            watts_from_session.unwrap_or_else(|| estimate_live_watts(&settings, cpu_pct));
        let eu_class = power::class_of(watts_est_or_current);

        let current_session_json = current_state.as_ref().map(|s| {
            let dur_s = round1(s.last.saturating_sub(s.start) as f64 / 1000.0);
            json!({
                "id": s.id,
                "start_ms": s.start,
                "last_ms": s.last,
                "dur_s": dur_s,
                "wh": round2(s.wh),
                "cost_ct": round2(s.cost),
                "peak_w": round1(s.peak.w),
                "spikes_count": s.spikes.len(),
            })
        });

        let mut payload = json!({
            "version": env!("CARGO_PKG_VERSION"),
            "data_dir": self.data_dir.to_string_lossy(),
            "currency": settings.currency,
            "price_ct_per_kwh": round2(settings.price_ct),
            "psu_rating": settings.psu_rating,
            "psu_w": round1(settings.psu_w),
            "live": {
                "cpu_pct": cpu_pct,
                "ram_pct": ram_pct,
                "mem_used_mb": mem_used_mb,
                "mem_total_mb": mem_total_mb,
                "mem_avail_mb": mem_avail_mb,
                "disk_read_bps": round1(disk.read_bps),
                "disk_write_bps": round1(disk.write_bps),
                "disk_active_pct": round1(disk.active_pct),
                "net_down_bps": round1(net_down_bps),
                "net_up_bps": round1(net_up_bps),
                "net_if": net_if_opt.unwrap_or_default(),
                "watts_est_or_current": watts_est_or_current,
                "eu_class": eu_class,
            },
            "current_session": current_session_json,
            "today": format_day_json(today_date, &today_stats, false),
            "month_projection_ct": month_proj_ct,
        });
        if !warnings.is_empty() {
            if let Some(map) = payload.as_object_mut() {
                map.insert("warnings".to_string(), json!(warnings));
            }
        }
        tool_ok(payload)
    }

    /// Ensures `self.proc_table` has a baseline strictly in `[PROC_BASELINE_DELAY, PROC_SAMPLE_STALE)`
    /// before taking a delta sample, preventing `< 50 ms` zero-disk slices across cold calls,
    /// `list_ports -> list_processes`, and rapid back-to-back `list_processes` calls.
    fn ensure_proc_delta_window(&mut self) {
        match (self.proc_table.as_mut(), self.last_proc_sample_at) {
            (None, _) => {
                // `ProcTable::new()` takes the initial baseline immediately.
                self.proc_table = Some(ProcTable::new());
                std::thread::sleep(PROC_BASELINE_DELAY);
            }
            (Some(pt), None) => {
                let _ = pt.sample();
                std::thread::sleep(PROC_BASELINE_DELAY);
            }
            (Some(pt), Some(prev)) => {
                let elapsed = prev.elapsed();
                if elapsed >= PROC_SAMPLE_STALE {
                    let _ = pt.sample();
                    std::thread::sleep(PROC_BASELINE_DELAY);
                } else if elapsed < PROC_BASELINE_DELAY {
                    std::thread::sleep(PROC_BASELINE_DELAY - elapsed);
                }
            }
        }
    }

    fn tool_list_processes(&mut self, args: &Map<String, Value>) -> Value {
        if let Err(msg) = reject_unknown_keys(args, &["sort", "limit", "grouped", "filter"]) {
            return tool_err(msg);
        }
        let sort = match parse_optional_enum(args, "sort", &["ram", "cpu", "disk", "name"], "ram") {
            Ok(v) => v,
            Err(msg) => return tool_err(msg),
        };
        let limit = match parse_optional_limit(args, "limit", 1, 100, 20) {
            Ok(v) => v,
            Err(msg) => return tool_err(msg),
        };
        let grouped = match parse_optional_bool(args, "grouped", true) {
            Ok(v) => v,
            Err(msg) => return tool_err(msg),
        };
        let filter_q = match parse_optional_string(args, "filter") {
            Ok(v) => v.map(|s| s.trim().to_ascii_lowercase()).filter(|s| !s.is_empty()),
            Err(msg) => return tool_err(msg),
        };

        let cores = self.num_cores.max(1.0);
        self.ensure_proc_delta_window();

        #[derive(Clone)]
        struct Row {
            name: String,
            title: String,
            pid: u32,
            count: usize,
            cpu_pct: f64,
            mem_bytes: u64,
            disk_read_bps: f64,
            disk_write_bps: f64,
            rep_mem: u64,
        }

        let mut rows: Vec<Row> = {
            let raw_procs = self
                .proc_table
                .as_mut()
                .expect("proc_table initialized")
                .sample();
            if grouped {
                let mut by_key: HashMap<String, Row> = HashMap::new();
                for p in raw_procs {
                    if p.pid == 0 || p.name.is_empty() {
                        continue;
                    }
                    let clean = strip_exe_suffix(&p.name);
                    if clean.is_empty() {
                        continue;
                    }
                    let key = clean.to_ascii_lowercase();
                    let cpu_pct = (finite_or_zero(p.cpu) / cores).clamp(0.0, 100.0);
                    let r_bps = finite_or_zero(p.disk_read_bps).max(0.0);
                    let w_bps = finite_or_zero(p.disk_write_bps).max(0.0);
                    let entry = by_key.entry(key).or_insert_with(|| Row {
                        name: clean.to_string(),
                        title: friendly_process_title(clean),
                        pid: p.pid,
                        count: 0,
                        cpu_pct: 0.0,
                        mem_bytes: 0,
                        disk_read_bps: 0.0,
                        disk_write_bps: 0.0,
                        rep_mem: 0,
                    });
                    entry.count += 1;
                    entry.cpu_pct = (entry.cpu_pct + cpu_pct).clamp(0.0, 100.0);
                    entry.mem_bytes = entry.mem_bytes.saturating_add(p.mem);
                    entry.disk_read_bps += r_bps;
                    entry.disk_write_bps += w_bps;
                    if p.mem >= entry.rep_mem {
                        entry.rep_mem = p.mem;
                        entry.pid = p.pid;
                    }
                }
                by_key.into_values().collect()
            } else {
                let mut list = Vec::with_capacity(raw_procs.len());
                for p in raw_procs {
                    if p.pid == 0 || p.name.is_empty() {
                        continue;
                    }
                    let clean = strip_exe_suffix(&p.name);
                    if clean.is_empty() {
                        continue;
                    }
                    list.push(Row {
                        name: clean.to_string(),
                        title: friendly_process_title(clean),
                        pid: p.pid,
                        count: 1,
                        cpu_pct: (finite_or_zero(p.cpu) / cores).clamp(0.0, 100.0),
                        mem_bytes: p.mem,
                        disk_read_bps: finite_or_zero(p.disk_read_bps).max(0.0),
                        disk_write_bps: finite_or_zero(p.disk_write_bps).max(0.0),
                        rep_mem: p.mem,
                    });
                }
                list
            }
        };
        // Record timestamp strictly AFTER `ProcTable::sample()` so subsequent calls know the exact
        // baseline age and never hit the `< 50 ms` zero-disk floor.
        self.last_proc_sample_at = Some(Instant::now());

        if let Some(ref q) = filter_q {
            rows.retain(|r| {
                r.name.to_ascii_lowercase().contains(q)
                    || r.title.to_ascii_lowercase().contains(q)
                    || r.pid.to_string().contains(q)
            });
        }

        rows.sort_by(|a, b| match sort {
            "cpu" => cmp_f64_desc(a.cpu_pct, b.cpu_pct)
                .then_with(|| b.mem_bytes.cmp(&a.mem_bytes))
                .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase())),
            "disk" => cmp_f64_desc(
                a.disk_read_bps + a.disk_write_bps,
                b.disk_read_bps + b.disk_write_bps,
            )
            .then_with(|| b.mem_bytes.cmp(&a.mem_bytes))
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase())),
            "name" => a
                .title
                .to_ascii_lowercase()
                .cmp(&b.title.to_ascii_lowercase())
                .then_with(|| b.mem_bytes.cmp(&a.mem_bytes)),
            _ => b
                .mem_bytes
                .cmp(&a.mem_bytes)
                .then_with(|| cmp_f64_desc(a.cpu_pct, b.cpu_pct))
                .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase())),
        });
        rows.truncate(limit);

        let procs_json: Vec<Value> = rows
            .into_iter()
            .map(|r| {
                json!({
                    "name": r.name,
                    "title": r.title,
                    "pid": r.pid,
                    "count": r.count,
                    "cpu_pct": round1(r.cpu_pct),
                    "mem_bytes": r.mem_bytes,
                    "disk_read_bps": round1(r.disk_read_bps),
                    "disk_write_bps": round1(r.disk_write_bps),
                })
            })
            .collect();

        tool_ok(json!({
            "grouped": grouped,
            "sort": sort,
            "count": procs_json.len(),
            "processes": procs_json,
        }))
    }

    fn tool_list_ports(&mut self, args: &Map<String, Value>) -> Value {
        if let Err(msg) = reject_unknown_keys(args, &["filter"]) {
            return tool_err(msg);
        }
        let filter = match parse_optional_enum(args, "filter", &["all", "web", "dev", "db"], "all") {
            Ok(v) => v,
            Err(msg) => return tool_err(msg),
        };

        // Strictly passive IPv4 + IPv6 TCP listener enumeration (zero network packets, OAuth-safe).
        let raw_listeners = get_listening_tcp_ports();
        let my_pid = std::process::id();

        let mut dedup: HashMap<(u32, u16), IpAddr> = HashMap::new();
        for (addr, port, pid) in raw_listeners {
            if pid <= 4 || pid == my_pid || HIDDEN_SYSTEM_PORTS.contains(&port) {
                continue;
            }
            let replace = match dedup.get(&(pid, port)) {
                None => true,
                Some(&prev) => prefer_listener_addr(addr, prev),
            };
            if replace {
                dedup.insert((pid, port), addr);
            }
        }

        // Resolve PID -> image basename without requiring elevation.
        let mut pid_names: HashMap<u32, String> = HashMap::new();
        let mut unresolved_pids = false;
        for &(pid, _) in dedup.keys() {
            if pid_names.contains_key(&pid) {
                continue;
            }
            if let Some(base) = query_process_image_basename(pid) {
                pid_names.insert(pid, base);
            } else {
                unresolved_pids = true;
            }
        }
        if unresolved_pids {
            let pt = self.proc_table.get_or_insert_with(ProcTable::new);
            for p in pt.sample() {
                if p.pid > 4 && !p.name.is_empty() && !pid_names.contains_key(&p.pid) {
                    let clean = strip_exe_suffix(&p.name);
                    if !clean.is_empty() {
                        pid_names.insert(p.pid, clean.to_string());
                    }
                }
            }
            self.last_proc_sample_at = Some(Instant::now());
        }

        let mut items: Vec<(u16, u32, Value)> = Vec::new();
        for ((pid, port), addr) in dedup {
            let name = pid_names
                .get(&pid)
                .cloned()
                .unwrap_or_else(|| format!("PID {pid}"));
            if HIDDEN_SYSTEM_PROCS
                .iter()
                .any(|s| name.eq_ignore_ascii_case(s))
            {
                continue;
            }

            let hint = passive_dev_hint(&name, port);
            let is_db = is_db_port(&name, port);
            let is_web = hint.is_some();
            let is_dev = !is_db && is_dev_port(&name, port);

            let matches = match filter {
                "web" => is_web,
                "dev" => is_dev,
                "db" => is_db,
                _ => true,
            };
            if !matches {
                continue;
            }

            let category = if is_db {
                "db"
            } else if is_web {
                "web"
            } else if is_dev {
                "dev"
            } else {
                "other"
            };
            let url = if is_web || is_dev {
                Some(format_listener_url(addr, port))
            } else {
                None
            };

            items.push((
                port,
                pid,
                json!({
                    "port": port,
                    "pid": pid,
                    "name": name,
                    "addr": format_listener_addr(addr),
                    "category": category,
                    "hint": hint,
                    "url": url,
                }),
            ));
        }

        items.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        let ports: Vec<Value> = items.into_iter().map(|(_, _, v)| v).collect();

        tool_ok(json!({
            "count": ports.len(),
            "oauth_safe": true,
            "ports": ports,
        }))
    }

    fn tool_get_spikes(&self, args: &Map<String, Value>) -> Value {
        if let Err(msg) = reject_unknown_keys(args, &["session_id", "limit"]) {
            return tool_err(msg);
        }
        let limit = match parse_optional_limit(args, "limit", 1, 100, 20) {
            Ok(v) => v,
            Err(msg) => return tool_err(msg),
        };
        let session_id = match parse_optional_string(args, "session_id") {
            Ok(v) => v,
            Err(msg) => return tool_err(msg),
        };

        let (source, mut spikes) = if let Some(sid) = session_id {
            if !storage::is_valid_session_id(sid) {
                return invalid_session_id_err(sid);
            }
            let path = self.data_dir.join("sessions").join(format!("{sid}.json"));
            match storage::read_json_readonly::<SessionFileArchive>(&path) {
                Ok(Some(arch)) => (format!("session:{sid}"), arch.spikes),
                Ok(None) => return tool_err(format!("Session not found: {sid}")),
                Err(e) => return tool_err(format!("Failed to read session '{sid}': {e}")),
            }
        } else {
            let path = self.data_dir.join("current.json");
            match storage::read_json_readonly::<SessionState>(&path) {
                Ok(Some(state)) => ("current".to_string(), state.spikes),
                Ok(None) => ("current".to_string(), Vec::new()),
                Err(e) => return tool_err(format!("Failed to read current session: {e}")),
            }
        };

        // Most recent spikes first, capped to `limit`.
        spikes.sort_by_key(|sp| std::cmp::Reverse(sp.start));
        spikes.truncate(limit);
        let spikes_json: Vec<Value> = spikes.iter().map(format_spike_json).collect();

        tool_ok(json!({
            "source": source,
            "count": spikes_json.len(),
            "spikes": spikes_json,
        }))
    }

    fn tool_get_history(&self, args: &Map<String, Value>) -> Value {
        if let Err(msg) = reject_unknown_keys(args, &["period", "limit", "session_id"]) {
            return tool_err(msg);
        }
        let period = match parse_optional_enum(
            args,
            "period",
            &["day", "week", "month", "year", "sessions"],
            "week",
        ) {
            Ok(v) => v,
            Err(msg) => return tool_err(msg),
        };
        let limit = match parse_optional_limit(args, "limit", 1, 100, 30) {
            Ok(v) => v,
            Err(msg) => return tool_err(msg),
        };
        let session_id = match parse_optional_string(args, "session_id") {
            Ok(v) => v,
            Err(msg) => return tool_err(msg),
        };

        if let Some(sid) = session_id {
            if !storage::is_valid_session_id(sid) {
                return invalid_session_id_err(sid);
            }
            let path = self.data_dir.join("sessions").join(format!("{sid}.json"));
            return match storage::read_json_readonly::<SessionFileArchive>(&path) {
                Ok(Some(arch)) => {
                    let spikes_json: Vec<Value> =
                        arch.spikes.iter().map(format_spike_json).collect();
                    tool_ok(json!({
                        "mode": "session",
                        "session_id": sid,
                        "summary": arch.summary,
                        "minutes_count": arch.minutes.len(),
                        "minutes": arch.minutes,
                        "spikes_count": spikes_json.len(),
                        "spikes": spikes_json,
                    }))
                }
                Ok(None) => tool_err(format!("Session not found: {sid}")),
                Err(e) => tool_err(format!("Failed to read session '{sid}': {e}")),
            };
        }

        if period == "sessions" {
            let mut summaries: Vec<SessionSummary> =
                match storage::read_json_readonly::<Vec<SessionSummary>>(
                    &self.data_dir.join("sessions-index.json"),
                ) {
                    Ok(Some(list)) => list,
                    Ok(None) => self.scan_sessions_readonly(),
                    Err(e) => {
                        return tool_err(format!("Failed to read sessions-index.json: {e}"));
                    }
                };
            summaries.sort_by(|a, b| b.id.cmp(&a.id));
            summaries.truncate(limit);

            let mut total_wh = 0.0_f64;
            let mut total_cost_ct = 0.0_f64;
            let mut total_dur_s = 0.0_f64;
            for s in &summaries {
                total_wh += finite_or_zero(s.wh);
                total_cost_ct += finite_or_zero(s.cost);
                total_dur_s += finite_or_zero(s.dur_s);
            }
            let avg_w = if total_dur_s > 0.0 {
                total_wh / (total_dur_s / 3600.0)
            } else {
                0.0
            };

            return tool_ok(json!({
                "mode": "sessions",
                "period": "sessions",
                "count": summaries.len(),
                "totals": {
                    "wh": round2(total_wh),
                    "cost_ct": round2(total_cost_ct),
                    "dur_s": round1(total_dur_s),
                    "avg_w": round1(avg_w),
                },
                "sessions": summaries,
            }));
        }

        let days_map = match self.load_days_readonly() {
            Ok(m) => m,
            Err(e) => return tool_err(format!("Failed to read days.json: {e}")),
        };
        let book = DayBook::from_days_readonly(days_map);
        let today = daybook::today();
        let span_days: i64 = match period {
            "day" => 0,
            "month" => 29,
            "year" => 364,
            _ => 6, // "week"
        };
        let from = today - ChronoDuration::days(span_days);
        let to = today;
        let totals = book.total(from, to);
        let include_hours = period == "day";

        let matching_days: Vec<(&NaiveDate, &DayStats)> = book.range(from, to).collect();
        let skip = matching_days.len().saturating_sub(limit);
        let days_entries: Vec<Value> = matching_days
            .into_iter()
            .skip(skip)
            .map(|(date, stats)| format_day_json(*date, stats, include_hours))
            .collect();

        tool_ok(json!({
            "mode": "days",
            "period": period,
            "from": from.format("%Y-%m-%d").to_string(),
            "to": to.format("%Y-%m-%d").to_string(),
            "totals": {
                "wh": round2(totals.wh),
                "cost_ct": round2(totals.cost),
                "on_s": round1(totals.on_s),
                "avg_w": round1(totals.avg_w()),
                "peak_w": round1(totals.peak_w),
                "rx_bytes": finite_or_zero(totals.rx).round() as u64,
                "tx_bytes": finite_or_zero(totals.tx).round() as u64,
            },
            "month_projection_ct": round2(daybook::month_projection(&book, today)),
            "count": days_entries.len(),
            "days": days_entries,
        }))
    }

    fn scan_sessions_readonly(&self) -> Vec<SessionSummary> {
        let dir = self.data_dir.join("sessions");
        let Ok(entries) = fs::read_dir(&dir) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for entry in entries.filter_map(|e| e.ok()) {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if !storage::is_valid_session_id(stem) {
                continue;
            }
            if let Ok(Some(arch)) = storage::read_json_readonly::<SessionFileArchive>(&path) {
                out.push(arch.summary);
            }
        }
        out
    }
}

fn write_response_line<W: Write>(writer: &mut W, json_line: &str) -> io::Result<()> {
    writer.write_all(json_line.as_bytes())?;
    writer.write_all(b"\n")?;
    writer.flush()
}

fn tool_definitions() -> Vec<Value> {
    vec![
        json!({
            "name": "get_overview",
            "description": "Read-only system & power overview: live CPU/RAM/Disk/Net, estimated or active session watts, EU class, current session, today's totals, and monthly cost projection.",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        }),
        json!({
            "name": "list_processes",
            "description": "Read-only snapshot of running Windows processes (grouped or per-PID) with CPU %, RAM bytes, and Disk I/O Read/Write B/s.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "sort": {
                        "type": "string",
                        "enum": ["ram", "cpu", "disk", "name"],
                        "default": "ram"
                    },
                    "limit": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": 100,
                        "default": 20
                    },
                    "grouped": {
                        "type": "boolean",
                        "default": true
                    },
                    "filter": {
                        "type": "string"
                    }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "list_ports",
            "description": "Strictly passive, OAuth-safe IPv4 + IPv6 TCP listening port enumeration (zero network packets sent).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "filter": {
                        "type": "string",
                        "enum": ["all", "web", "dev", "db"],
                        "default": "all"
                    }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "get_spikes",
            "description": "Read-only list of recorded power spikes (with extra Wh, extra cost, CPU/GPU rise, foreground app, and top apps) from the current session or an archived session_id.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "session_id": {
                        "type": "string"
                    },
                    "limit": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": 100,
                        "default": 20
                    }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "get_history",
            "description": "Read-only energy, cost, and network history by period (day, week, month, year, sessions) or detailed minute-by-minute timeline with top apps for a specific archived session_id.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "period": {
                        "type": "string",
                        "enum": ["day", "week", "month", "year", "sessions"],
                        "default": "week"
                    },
                    "limit": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": 100,
                        "default": 30
                    },
                    "session_id": {
                        "type": "string"
                    }
                },
                "additionalProperties": false
            }
        }),
    ]
}

/// Entry point for `Strom-Widget.exe --mcp`: runs the JSON-RPC 2.0 server over stdio and returns
/// the process exit code (`0` on clean EOF / client disconnect, `1` on fatal I/O error).
pub fn run_stdio_server() -> i32 {
    let mut server = McpServer::new(Settings::app_data_dir());
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = io::BufReader::new(stdin.lock());
    let mut writer = stdout.lock();

    match server.run_on_io(&mut reader, &mut writer) {
        Ok(()) => 0,
        Err(e) => {
            let _ = writeln!(io::stderr(), "strom-widget --mcp fatal I/O error: {e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::power::TopProcSample;
    use crate::session::{CompactMinute, MinuteBucket, MomentApp, PeakRecord};
    use std::io::Cursor;
    use std::path::Path;
    use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};

    static TEST_SEQ: AtomicU64 = AtomicU64::new(1);

    fn temp_data_dir(tag: &str) -> PathBuf {
        let seq = TEST_SEQ.fetch_add(1, AtomicOrdering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "strom-widget-mcp-{}-{}-{}",
            tag,
            std::process::id(),
            seq
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("sessions")).expect("create temp data dir");
        dir
    }

    fn seed_fixture_dir(dir: &Path) {
        // settings.json
        let settings = json!({
            "priceCt": 32.5,
            "currency": "EUR",
            "psuRating": "platinum",
            "psuW": 850.0,
            "mode": "measured"
        });
        fs::write(dir.join("settings.json"), settings.to_string()).unwrap();

        // current.json with 1 minute bucket + 1 spike
        let current = SessionState {
            id: "2026-12-25T10-00-00-000Z".to_string(),
            start: 1_798_192_800_000,
            last: 1_798_196_400_000,
            wh: 185.0,
            cost: 6.01,
            wh_measured: 150.0,
            wh_estimated: 180.0,
            peak: PeakRecord {
                w: 342.0,
                t: 1_798_194_000_000,
            },
            min_w: Some(92.0),
            minutes: vec![MinuteBucket {
                t: 1_798_196_340_000,
                sum: 420.0,
                avg: None,
                max: 240.0,
                cpu: 120.0,
                gpu: 180.0,
                n: 2,
                top: vec![MomentApp {
                    n: "blender".into(),
                    c: 62.5,
                    m: 2048,
                }],
            }],
            spikes: vec![Spike {
                start: 1_798_194_000_000,
                end: 1_798_194_045_000,
                base: 140.0,
                peak: 342.0,
                peak_t: 1_798_194_020_000,
                sum: 0.0,
                n: 10,
                extra_wh: 2.15,
                extra_ct: 0.07,
                seen: true,
                cpu_rise: 35.0,
                gpu_rise: 145.0,
                procs: vec![TopProcSample {
                    n: "blender".into(),
                    c: 65.0,
                }],
                top_apps: vec![MomentApp {
                    n: "blender".into(),
                    c: 65.0,
                    m: 3100,
                }],
                fg: Some("blender".into()),
                base_cpu: 25.0,
                base_gpu: 15.0,
            }],
            top_procs: HashMap::new(),
        };
        storage::atomic_write_json(&dir.join("current.json"), &current).unwrap();

        // days.json with today and yesterday
        let today = daybook::today();
        let yesterday = today - ChronoDuration::days(1);
        let mut days_map = BTreeMap::new();
        days_map.insert(
            yesterday,
            DayStats {
                wh: 1200.0,
                cost: 39.0,
                on_s: 21_600.0,
                rx: 5_000_000_000.0,
                tx: 500_000_000.0,
                peak_w: 390.0,
                peak_rx: 25_000_000.0,
                peak_rx_t: 1_798_100_000_000,
                hours: [50.0; 24],
            },
        );
        days_map.insert(
            today,
            DayStats {
                wh: 420.0,
                cost: 13.65,
                on_s: 7_200.0,
                rx: 1_234_567.0,
                tx: 345_678.0,
                peak_w: 342.0,
                peak_rx: 12_000_000.0,
                peak_rx_t: 1_798_195_000_000,
                hours: [17.5; 24],
            },
        );
        storage::atomic_write_json(&dir.join("days.json"), &days_map).unwrap();

        // Archived session + sessions-index.json
        let sid = "2026-12-24T18-00-00-000Z";
        let summary = SessionSummary {
            id: sid.to_string(),
            start: 1_798_135_200_000,
            end: 1_798_142_400_000,
            reason: "Good night".to_string(),
            dur_s: 7200.0,
            wh: 440.0,
            cost: 14.3,
            avg_w: 220.0,
            wh_measured: 440.0,
            wh_estimated: 420.0,
            peak: PeakRecord {
                w: 380.0,
                t: 1_798_138_000_000,
            },
            spikes: 1,
            top: Vec::new(),
        };
        let archive = SessionFileArchive {
            summary: summary.clone(),
            minutes: vec![CompactMinute {
                t: 1_798_135_200_000,
                avg: 220.0,
                max: 295.0,
                cpu: 68.0,
                gpu: 112.0,
                top: vec![
                    MomentApp {
                        n: "cyberpunk".into(),
                        c: 48.2,
                        m: 6144,
                    },
                    MomentApp {
                        n: "discord".into(),
                        c: 4.1,
                        m: 512,
                    },
                ],
            }],
            spikes: vec![Spike {
                start: 1_798_138_000_000,
                end: 1_798_138_030_000,
                base: 190.0,
                peak: 380.0,
                peak_t: 1_798_138_015_000,
                sum: 0.0,
                n: 6,
                extra_wh: 1.5,
                extra_ct: 0.05,
                seen: true,
                cpu_rise: 80.0,
                gpu_rise: 20.0,
                procs: vec![TopProcSample {
                    n: "rustc".into(),
                    c: 92.0,
                }],
                top_apps: vec![MomentApp {
                    n: "rustc".into(),
                    c: 92.0,
                    m: 1500,
                }],
                fg: Some("code".into()),
                base_cpu: 20.0,
                base_gpu: 10.0,
            }],
        };
        storage::atomic_write_json(&dir.join("sessions").join(format!("{sid}.json")), &archive)
            .unwrap();
        storage::atomic_write_json(&dir.join("sessions-index.json"), &vec![summary]).unwrap();
    }

    fn parse_tool_payload(resp_line: &str) -> (bool, Value) {
        let root: Value = serde_json::from_str(resp_line).expect("valid JSON-RPC response");
        let res = root.get("result").expect("result present");
        let is_err = res
            .get("isError")
            .and_then(|v| v.as_bool())
            .expect("isError bool");
        let text = res["content"][0]["text"]
            .as_str()
            .expect("content[0].text string");
        if is_err {
            (true, Value::String(text.to_string()))
        } else {
            (false, serde_json::from_str(text).expect("valid tool JSON"))
        }
    }

    #[test]
    fn initialize_negotiates_versions_and_notifications_emit_nothing() {
        let dir = temp_data_dir("init");
        let mut srv = McpServer::new(dir.clone());

        for ver in ["2024-11-05", "2025-03-26", "2025-06-18"] {
            let req = json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": { "protocolVersion": ver }
            })
            .to_string();
            let resp: Value =
                serde_json::from_str(&srv.handle_line(&req).expect("response")).unwrap();
            assert_eq!(resp["result"]["protocolVersion"], ver);
            assert_eq!(resp["result"]["serverInfo"]["name"], "strom-widget");
            assert_eq!(
                resp["result"]["serverInfo"]["version"],
                env!("CARGO_PKG_VERSION")
            );
            assert!(resp["result"]["capabilities"]["tools"].is_object());
        }

        // Unsupported version falls back to 2024-11-05.
        let req = json!({
            "jsonrpc": "2.0",
            "id": "init-fallback",
            "method": "initialize",
            "params": { "protocolVersion": "1999-01-01" }
        })
        .to_string();
        let resp: Value = serde_json::from_str(&srv.handle_line(&req).unwrap()).unwrap();
        assert_eq!(resp["id"], "init-fallback");
        assert_eq!(resp["result"]["protocolVersion"], "2024-11-05");

        // Notifications (no "id") MUST return None (zero stdout bytes).
        assert!(srv
            .handle_line(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#)
            .is_none());
        assert!(srv
            .handle_line(r#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":1}}"#)
            .is_none());

        // Ping returns empty object.
        let ping: Value = serde_json::from_str(
            &srv.handle_line(r#"{"jsonrpc":"2.0","id":2,"method":"ping"}"#)
                .unwrap(),
        )
        .unwrap();
        assert_eq!(ping["result"], json!({}));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn tools_list_returns_exact_five_strict_schemas() {
        let dir = temp_data_dir("tools_list");
        let mut srv = McpServer::new(dir.clone());
        let resp: Value = serde_json::from_str(
            &srv.handle_line(r#"{"jsonrpc":"2.0","id":10,"method":"tools/list"}"#)
                .unwrap(),
        )
        .unwrap();
        let tools = resp["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 5);
        let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert_eq!(
            names,
            vec![
                "get_overview",
                "list_processes",
                "list_ports",
                "get_spikes",
                "get_history"
            ]
        );
        for t in tools {
            assert_eq!(t["inputSchema"]["type"], "object");
            assert_eq!(t["inputSchema"]["additionalProperties"], false);
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn jsonrpc_error_codes_and_strict_argument_rejection() {
        let dir = temp_data_dir("errors");
        let mut srv = McpServer::new(dir.clone());

        // -32700 Parse error
        let r: Value = serde_json::from_str(&srv.handle_line("{bad json").unwrap()).unwrap();
        assert_eq!(r["error"]["code"], ERR_PARSE);
        assert_eq!(r["id"], Value::Null);

        // -32600 wrong/missing jsonrpc
        let r: Value = serde_json::from_str(
            &srv.handle_line(r#"{"jsonrpc":"1.0","id":3,"method":"ping"}"#)
                .unwrap(),
        )
        .unwrap();
        assert_eq!(r["error"]["code"], ERR_INVALID_REQUEST);
        assert_eq!(r["id"], 3);

        let r: Value = serde_json::from_str(
            &srv.handle_line(r#"{"id":4,"method":"ping"}"#).unwrap(),
        )
        .unwrap();
        assert_eq!(r["error"]["code"], ERR_INVALID_REQUEST);

        // -32601 unknown method
        let r: Value = serde_json::from_str(
            &srv.handle_line(r#"{"jsonrpc":"2.0","id":5,"method":"resources/list"}"#)
                .unwrap(),
        )
        .unwrap();
        assert_eq!(r["error"]["code"], ERR_METHOD_NOT_FOUND);

        // -32602 invalid params on tools/call
        let r: Value = serde_json::from_str(
            &srv.handle_line(r#"{"jsonrpc":"2.0","id":6,"method":"tools/call","params":"nope"}"#)
                .unwrap(),
        )
        .unwrap();
        assert_eq!(r["error"]["code"], ERR_INVALID_PARAMS);

        // Unknown tool -> isError: true
        let resp = srv
            .handle_line(
                r#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"kill_process","arguments":{}}}"#,
            )
            .unwrap();
        let (is_err, msg) = parse_tool_payload(&resp);
        assert!(is_err, "unknown tool must set isError: true");
        assert!(msg.as_str().unwrap().contains("Unknown tool"));

        // Unknown argument -> additionalProperties: false -> isError: true
        let resp = srv
            .handle_line(
                r#"{"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"get_overview","arguments":{"extra":1}}}"#,
            )
            .unwrap();
        let (is_err, _) = parse_tool_payload(&resp);
        assert!(is_err, "unknown argument must be rejected");

        // Out-of-range limit -> isError: true
        let resp = srv
            .handle_line(
                r#"{"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"list_processes","arguments":{"limit":101}}}"#,
            )
            .unwrap();
        let (is_err, _) = parse_tool_payload(&resp);
        assert!(is_err, "limit > 100 must be rejected");

        // Float limit -> isError: true
        let resp = srv
            .handle_line(
                r#"{"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"get_spikes","arguments":{"limit":5.5}}}"#,
            )
            .unwrap();
        let (is_err, _) = parse_tool_payload(&resp);
        assert!(is_err, "float limit must be rejected");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn path_traversal_session_ids_strictly_rejected_on_spikes_and_history() {
        let dir = temp_data_dir("traversal");
        seed_fixture_dir(&dir);
        let mut srv = McpServer::new(dir.clone());

        let oversized_id = "a".repeat(65);
        let huge_id = "x".repeat(500);
        for bad_sid in [
            "../settings",
            r"..\settings",
            "a/b",
            r"a\b",
            "",
            "..",
            "2026-12-24.json",
            "foo\0bar",
            "CON",
            "nul",
            "COM1",
            "lpt9",
            oversized_id.as_str(),
            huge_id.as_str(),
        ] {
            for tool in ["get_spikes", "get_history"] {
                let req = json!({
                    "jsonrpc": "2.0",
                    "id": 99,
                    "method": "tools/call",
                    "params": {
                        "name": tool,
                        "arguments": { "session_id": bad_sid }
                    }
                })
                .to_string();
                let resp = srv.handle_line(&req).unwrap();
                let (is_err, msg) = parse_tool_payload(&resp);
                assert!(
                    is_err,
                    "{tool} must reject traversal/invalid session_id '{bad_sid}'"
                );
                let msg_s = msg.as_str().unwrap();
                assert!(
                    msg_s.contains("Invalid session_id"),
                    "unexpected error message for {tool} '{bad_sid}': {msg_s}"
                );
                assert!(
                    msg_s.len() <= 120,
                    "error message must not echo arbitrarily huge session_id verbatim: len={}",
                    msg_s.len()
                );
            }
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_store_without_bak_surfaces_warning_in_overview_and_error_in_history() {
        let dir = temp_data_dir("corrupt_store");
        fs::write(dir.join("days.json"), b"{broken-days").unwrap();
        fs::write(dir.join("sessions-index.json"), b"{broken-index").unwrap();
        let mut srv = McpServer::new(dir.clone());

        // get_overview stays usable for live telemetry while reporting warnings.
        let resp = srv
            .handle_line(
                r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"get_overview","arguments":{}}}"#,
            )
            .unwrap();
        let (is_err, ov) = parse_tool_payload(&resp);
        assert!(!is_err, "get_overview must keep live telemetry working: {ov}");
        assert!(ov["live"]["ram_pct"].is_number());
        let warnings = ov["warnings"]
            .as_array()
            .expect("corrupt days.json must emit warnings array");
        assert!(
            warnings
                .iter()
                .any(|w| w.as_str().is_some_and(|s| s.contains("days.json"))),
            "expected days.json warning, got {warnings:?}"
        );

        // get_history (days) returns isError: true rather than fake 0 Wh.
        let resp = srv
            .handle_line(
                r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"get_history","arguments":{"period":"week"}}}"#,
            )
            .unwrap();
        let (is_err, msg) = parse_tool_payload(&resp);
        assert!(is_err, "corrupt days.json must fail get_history");
        assert!(msg.as_str().unwrap().contains("days.json"));

        // get_history (sessions) returns isError: true on corrupt sessions-index.json.
        let resp = srv
            .handle_line(
                r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"get_history","arguments":{"period":"sessions"}}}"#,
            )
            .unwrap();
        let (is_err, msg) = parse_tool_payload(&resp);
        assert!(is_err, "corrupt sessions-index.json must fail get_history");
        assert!(msg.as_str().unwrap().contains("sessions-index.json"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn back_to_back_list_processes_enforces_200ms_delta_window() {
        let dir = temp_data_dir("proc_delta");
        let mut srv = McpServer::new(dir.clone());

        let req = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"list_processes","arguments":{"limit":5}}}"#;
        let resp1 = srv.handle_line(req).unwrap();
        let (is_err1, _) = parse_tool_payload(&resp1);
        assert!(!is_err1);

        // Immediate second call MUST wait to satisfy the >= 200 ms delta window instead of
        // hitting the `< 50 ms` zero-disk floor in `procs.rs`.
        let t0 = Instant::now();
        let resp2 = srv.handle_line(req).unwrap();
        let dt = t0.elapsed();
        let (is_err2, _) = parse_tool_payload(&resp2);
        assert!(!is_err2);
        assert!(
            dt >= Duration::from_millis(180),
            "back-to-back list_processes returned too fast ({dt:?}); expected >= 200 ms delta window"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn exact_max_line_bytes_crlf_split_across_buf_chunks_succeeds_and_plus_one_fails() {
        let dir = temp_data_dir("exact_crlf");
        let mut srv = McpServer::new(dir.clone());

        // Construct a valid JSON-RPC ping whose UTF-8 payload is EXACTLY MAX_LINE_BYTES (262_144)
        // followed by `\r\n`. Use a tiny BufReader capacity (128 bytes) so `\r` sits at the end
        // of one chunk (262_144 % 128 == 0 -> `\r` is byte 0 of next chunk) AND also test cap =
        // 262_145 so `\r` is literally the final byte of chunk 1 and `\n` is byte 0 of chunk 2!
        let prefix = r#"{"jsonrpc":"2.0","id":42,"method":"ping","params":{"pad":""#;
        let suffix = r#""}}"#;
        let pad_len = MAX_LINE_BYTES - prefix.len() - suffix.len();
        let exact_line = format!("{prefix}{}{suffix}", "x".repeat(pad_len));
        assert_eq!(exact_line.len(), MAX_LINE_BYTES);

        let mut stream_exact = Vec::with_capacity(MAX_LINE_BYTES + 2);
        stream_exact.extend_from_slice(exact_line.as_bytes());
        stream_exact.extend_from_slice(b"\r\n");

        // BufReader capacity == MAX_LINE_BYTES + 1 puts `\r` as the exact last byte of chunk 1
        // and `\n` as the first byte of chunk 2!
        let reader = io::BufReader::with_capacity(MAX_LINE_BYTES + 1, Cursor::new(stream_exact));
        let mut out = Vec::new();
        srv.run_on_io(reader, &mut out).expect("exact CRLF succeeds");
        let out_str = String::from_utf8(out).unwrap();
        let lines: Vec<&str> = out_str.lines().collect();
        assert_eq!(lines.len(), 1);
        let resp: Value = serde_json::from_str(lines[0]).unwrap();
        assert_eq!(resp["id"], 42);
        assert_eq!(resp["result"], json!({}));

        // MAX_LINE_BYTES + 1 payload + `\r\n` MUST return -32600, and following valid ping passes.
        let over_line = format!("{prefix}{}{suffix}", "x".repeat(pad_len + 1));
        assert_eq!(over_line.len(), MAX_LINE_BYTES + 1);
        let mut stream_over = Vec::with_capacity(MAX_LINE_BYTES + 64);
        stream_over.extend_from_slice(over_line.as_bytes());
        stream_over.extend_from_slice(b"\r\n");
        stream_over.extend_from_slice(br#"{"jsonrpc":"2.0","id":43,"method":"ping"}"#);
        stream_over.push(b'\n');

        let reader2 = io::BufReader::with_capacity(128, Cursor::new(stream_over));
        let mut out2 = Vec::new();
        srv.run_on_io(reader2, &mut out2).expect("oversized recovers");
        let out2_str = String::from_utf8(out2).unwrap();
        let lines2: Vec<&str> = out2_str.lines().collect();
        assert_eq!(lines2.len(), 2);
        let err_resp: Value = serde_json::from_str(lines2[0]).unwrap();
        assert_eq!(err_resp["error"]["code"], ERR_INVALID_REQUEST);
        let ok_resp: Value = serde_json::from_str(lines2[1]).unwrap();
        assert_eq!(ok_resp["id"], 43);
        assert_eq!(ok_resp["result"], json!({}));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn all_five_tools_succeed_against_isolated_temp_data_dir() {
        let dir = temp_data_dir("all_tools");
        seed_fixture_dir(&dir);
        let mut srv = McpServer::new(dir.clone());

        // 1. get_overview
        let resp = srv
            .handle_line(
                r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"get_overview","arguments":{}}}"#,
            )
            .unwrap();
        let (is_err, ov) = parse_tool_payload(&resp);
        assert!(!is_err, "get_overview failed: {ov}");
        assert_eq!(ov["version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(ov["currency"], "EUR");
        assert_eq!(ov["price_ct_per_kwh"], 32.5);
        assert_eq!(ov["psu_rating"], "platinum");
        assert_eq!(ov["psu_w"], 850.0);
        assert_eq!(ov["current_session"]["id"], "2026-12-25T10-00-00-000Z");
        assert_eq!(ov["current_session"]["spikes_count"], 1);
        assert_eq!(ov["live"]["watts_est_or_current"], 210.0);
        assert_eq!(ov["live"]["eu_class"], "B");
        assert!(ov["today"]["wh"].as_f64().unwrap() > 400.0);
        assert!(ov["month_projection_ct"].as_f64().unwrap() > 0.0);

        // 2. list_processes (grouped & flat, multiple sort modes + filter)
        for (sort_mode, grouped_flag) in [
            ("ram", true),
            ("cpu", false),
            ("disk", true),
            ("name", false),
        ] {
            let req = json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": {
                    "name": "list_processes",
                    "arguments": { "sort": sort_mode, "limit": 5, "grouped": grouped_flag }
                }
            })
            .to_string();
            let resp = srv.handle_line(&req).unwrap();
            let (is_err, lp) = parse_tool_payload(&resp);
            assert!(!is_err, "list_processes ({sort_mode}, grouped={grouped_flag}) failed: {lp}");
            assert_eq!(lp["grouped"], grouped_flag);
            assert_eq!(lp["sort"], sort_mode);
            assert!(lp["count"].as_u64().unwrap() >= 1);
            assert!(lp["processes"].as_array().unwrap().len() <= 5);
        }

        // 3. list_ports (passive, oauth_safe: true across all filters)
        for pf in ["all", "web", "dev", "db"] {
            let req = json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/call",
                "params": {
                    "name": "list_ports",
                    "arguments": { "filter": pf }
                }
            })
            .to_string();
            let resp = srv.handle_line(&req).unwrap();
            let (is_err, ports) = parse_tool_payload(&resp);
            assert!(!is_err, "list_ports ({pf}) failed: {ports}");
            assert_eq!(ports["oauth_safe"], true);
            assert!(ports["ports"].is_array());
        }

        // 4a. get_spikes on current session
        let resp = srv
            .handle_line(
                r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"get_spikes","arguments":{}}}"#,
            )
            .unwrap();
        let (is_err, sp) = parse_tool_payload(&resp);
        assert!(!is_err, "get_spikes current failed: {sp}");
        assert_eq!(sp["source"], "current");
        assert_eq!(sp["count"], 1);
        assert_eq!(sp["spikes"][0]["peak_w"], 342.0);
        assert_eq!(sp["spikes"][0]["top_apps"][0]["n"], "blender");

        // 4b. get_spikes on archived session
        let resp = srv
            .handle_line(
                r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"get_spikes","arguments":{"session_id":"2026-12-24T18-00-00-000Z"}}}"#,
            )
            .unwrap();
        let (is_err, sp_arch) = parse_tool_payload(&resp);
        assert!(!is_err, "get_spikes archived failed: {sp_arch}");
        assert_eq!(sp_arch["source"], "session:2026-12-24T18-00-00-000Z");
        assert_eq!(sp_arch["count"], 1);
        assert_eq!(sp_arch["spikes"][0]["peak_w"], 380.0);

        // 5a. get_history with session_id -> returns minutes with `top` apps + spikes
        let resp = srv
            .handle_line(
                r#"{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"get_history","arguments":{"session_id":"2026-12-24T18-00-00-000Z"}}}"#,
            )
            .unwrap();
        let (is_err, hs) = parse_tool_payload(&resp);
        assert!(!is_err, "get_history session failed: {hs}");
        assert_eq!(hs["mode"], "session");
        assert_eq!(hs["summary"]["id"], "2026-12-24T18-00-00-000Z");
        assert_eq!(hs["minutes"][0]["top"][0]["n"], "cyberpunk");
        assert_eq!(hs["minutes"][0]["top"][0]["m"], 6144);
        assert_eq!(hs["spikes_count"], 1);

        // 5b. get_history period = "week"
        let resp = srv
            .handle_line(
                r#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"get_history","arguments":{"period":"week","limit":10}}}"#,
            )
            .unwrap();
        let (is_err, hw) = parse_tool_payload(&resp);
        assert!(!is_err, "get_history week failed: {hw}");
        assert_eq!(hw["mode"], "days");
        assert_eq!(hw["count"], 2);
        assert!(hw["totals"]["wh"].as_f64().unwrap() > 1600.0);

        // 5c. get_history period = "sessions"
        let resp = srv
            .handle_line(
                r#"{"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"get_history","arguments":{"period":"sessions","limit":5}}}"#,
            )
            .unwrap();
        let (is_err, hss) = parse_tool_payload(&resp);
        assert!(!is_err, "get_history sessions failed: {hss}");
        assert_eq!(hss["mode"], "sessions");
        assert_eq!(hss["count"], 1);
        assert_eq!(hss["sessions"][0]["id"], "2026-12-24T18-00-00-000Z");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn run_on_io_piped_roundtrip_and_oversized_line_recovery() {
        let dir = temp_data_dir("piped");
        let mut srv = McpServer::new(dir.clone());

        let mut input = Vec::new();
        // 1. Valid initialize
        input.extend_from_slice(
            br#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26"}}"#,
        );
        input.push(b'\n');
        // 2. Notification (must emit zero bytes)
        input.extend_from_slice(br#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#);
        input.push(b'\n');
        // 3. Oversized line (> 256 KiB): 300 KiB single line without newline until the end
        input.extend_from_slice(b"{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"ping\",\"pad\":\"");
        input.resize(input.len() + MAX_LINE_BYTES + 40_000, b'A');
        input.extend_from_slice(b"\"}\n");
        // 4. Next valid request MUST succeed cleanly on the same stream!
        input.extend_from_slice(br#"{"jsonrpc":"2.0","id":3,"method":"ping"}"#);
        input.push(b'\n');

        let mut output = Vec::new();
        srv.run_on_io(Cursor::new(input), &mut output)
            .expect("piped run_on_io succeeds");

        let out_str = String::from_utf8(output).expect("valid utf-8 stdout");
        let lines: Vec<&str> = out_str.lines().collect();
        assert_eq!(
            lines.len(),
            3,
            "expected exactly 3 responses (init, oversized -32600, ping); got: {lines:?}"
        );

        let r1: Value = serde_json::from_str(lines[0]).unwrap();
        assert_eq!(r1["id"], 1);
        assert_eq!(r1["result"]["protocolVersion"], "2025-03-26");

        let r2: Value = serde_json::from_str(lines[1]).unwrap();
        assert_eq!(r2["id"], Value::Null);
        assert_eq!(r2["error"]["code"], ERR_INVALID_REQUEST);
        assert!(r2["error"]["message"]
            .as_str()
            .unwrap()
            .contains("256 KiB"));

        let r3: Value = serde_json::from_str(lines[2]).unwrap();
        assert_eq!(r3["id"], 3);
        assert_eq!(r3["result"], json!({}));

        let _ = fs::remove_dir_all(&dir);
    }
}
