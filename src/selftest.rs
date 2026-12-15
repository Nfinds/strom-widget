//! The screenshot self-test (`--self-test-screenshots <dir>`) and the example data for it
//! (`--demo-data`).

use crate::{sensors, ActiveTab, StromWidgetApp};
use eframe::egui::{self, ViewportCommand};
use std::sync::Arc;
use std::time::{Duration, Instant};

impl StromWidgetApp {
    pub(crate) fn handle_self_test(&mut self, ctx: &egui::Context) {
        let Some(out_dir) = self.self_test_dir.clone() else {
            return;
        };
        const SHOTS: [&str; 9] = [
            "compact",
            "live",
            "spikes",
            "history",
            "history-bottom",
            "network",
            "settings",
            "settings-bottom",
            "system",
        ];

        // A screenshot event arrived this frame: save it and move to the next view.
        let mut captured_img: Option<Arc<egui::ColorImage>> = None;
        ctx.input(|i| {
            for ev in &i.events {
                if let egui::Event::Screenshot { image, .. } = ev {
                    captured_img = Some(Arc::clone(image));
                }
            }
        });

        if let Some(img) = captured_img {
            let name = SHOTS.get(self.self_test_step as usize).copied().unwrap_or("extra");
            let full_path = std::path::Path::new(&out_dir).join(format!("{}.png", name));
            let raw_rgba: Vec<u8> = img
                .pixels
                .iter()
                .flat_map(|c| [c.r(), c.g(), c.b(), c.a()])
                .collect();
            let _ = image::save_buffer(
                &full_path,
                &raw_rgba,
                img.width() as u32,
                img.height() as u32,
                image::ColorType::Rgba8,
            );
            self.self_test_step += 1;
            self.self_test_timer = Instant::now();
            self.self_test_waiting = false;
            match self.self_test_step {
                1 => {
                    self.active_tab = ActiveTab::Live;
                    self.toggle_expand(ctx, Some(true));
                }
                2 => self.active_tab = ActiveTab::Spikes,
                3 => self.active_tab = ActiveTab::Sessions,
                4 => self.self_test_scroll = Some(420.0),
                5 => {
                    self.self_test_scroll = Some(0.0);
                    self.active_tab = ActiveTab::Net;
                }
                6 => self.active_tab = ActiveTab::Settings,
                7 => self.self_test_scroll = Some(260.0),
                8 => {
                    self.self_test_scroll = Some(0.0);
                    self.active_tab = ActiveTab::System;
                }
                _ => {}
            }
        }

        if self.self_test_step as usize >= SHOTS.len() {
            std::process::exit(0);
        }
        // Telemetry and the port scanner need a moment before the first shot.
        let wait = if self.self_test_step == 0 { 2600 } else { 800 };
        if !self.self_test_waiting && self.self_test_timer.elapsed() >= Duration::from_millis(wait) {
            self.self_test_waiting = true;
            ctx.send_viewport_cmd(ViewportCommand::Screenshot);
        }
        ctx.request_repaint();
    }
}

/// Example system data for screenshots that must not show the real machine's ports and programs.
pub(crate) fn apply_demo_system_data(v: &mut sensors::SysMonView) {
    use sensors::{ListeningPortEntry, RamGroup, WebServiceInfo};
    let web = [
        (3000u16, 4120u32, "node", "Next.js App", "http://localhost:3000/"),
        (5173, 4388, "node", "Vite + React", "http://localhost:5173/"),
        (8000, 5210, "python", "Directory listing for /", "http://localhost:8000/"),
    ];
    v.web = Arc::new(
        web.iter()
            .map(|&(port, pid, name, title, url)| WebServiceInfo {
                port,
                pid,
                name: name.to_string(),
                title: title.to_string(),
                url: url.to_string(),
                lan: false,
            })
            .collect(),
    );
    let mut ports: Vec<ListeningPortEntry> = web
        .iter()
        .map(|&(port, pid, name, title, url)| ListeningPortEntry {
            port,
            pid,
            name: name.to_string(),
            addr: "127.0.0.1".to_string(),
            is_web: true,
            web_title: Some(title.to_string()),
            web_url: Some(url.to_string()),
        })
        .collect();
    for (port, pid, name) in [(5432u16, 3016u32, "postgres"), (6379, 2984, "redis-server"), (27017, 3340, "mongod")] {
        ports.push(ListeningPortEntry {
            port,
            pid,
            name: name.to_string(),
            addr: "127.0.0.1".to_string(),
            is_web: false,
            web_title: None,
            web_url: None,
        });
    }
    ports.sort_by_key(|p| p.port);
    v.all_ports = Arc::new(ports);
    v.top = Arc::new(
        [
            ("chrome", "Google Chrome", 24usize, 2_254_000_000u64, 6.5f64),
            ("code", "VS Code", 9, 1_380_000_000, 3.1),
            ("discord", "Discord", 6, 640_000_000, 0.8),
            ("steam", "Steam", 5, 455_000_000, 0.4),
        ]
        .iter()
        .map(|&(n, title, count, mem, cpu)| RamGroup {
            n: n.to_string(),
            title: title.to_string(),
            count,
            mem,
            cpu,
        })
        .collect(),
    );
}

/// A running example session for the screenshots: 72 minutes of a calm base load with one
/// render spike, so the Now tab shows a filled chart, session totals and a spike instead of
/// a session that has just started. Only used with `--self-test-screenshots --demo-data`.
pub(crate) fn seed_demo_session(mgr: &mut crate::session::SessionManager, price_ct: f64) {
    use crate::session::{now_ms, LiveSample, MinuteBucket, PeakRecord, Spike};

    let now = now_ms();
    let minutes: u64 = 72;
    let start = now - minutes * 60_000;
    let spike_at = now - 29 * 60_000;
    // Watts at time `t`: a gently moving base load plus the spike, 2 minutes long.
    let watts = |t: u64| -> f64 {
        let m = (now - t) as f64 / 60_000.0;
        let base = 152.0 + 9.0 * (m / 7.0).sin() + 4.0 * (m * 1.7).sin();
        if (27.5..29.5).contains(&m) {
            base + 60.0
        } else {
            base
        }
    };
    let in_spike = |t: u64| (spike_at - 30_000..spike_at + 90_000).contains(&t);

    let buckets: Vec<MinuteBucket> = (0..minutes)
        .map(|i| {
            let t = start + i * 60_000;
            let w = watts(t + 30_000);
            MinuteBucket {
                t,
                sum: 0.0,
                avg: Some(w.round()),
                max: (w + 6.0).round(),
                cpu: if in_spike(t + 30_000) { 82.0 } else { 28.0 },
                gpu: 12.0,
                n: 1,
            }
        })
        .collect();
    let wh: f64 = buckets.iter().map(|b| b.avg_w() / 60.0).sum();

    let spike = Spike {
        start: spike_at - 60_000,
        end: spike_at + 60_000,
        base: 153.0,
        peak: 214.0,
        peak_t: spike_at,
        sum: 0.0,
        n: 0,
        extra_wh: 2.0,
        extra_ct: 0.7,
        seen: true,
        cpu_rise: 54.0,
        gpu_rise: 4.0,
        procs: Vec::new(),
        fg: Some("Blender".to_string()),
        base_cpu: 28.0,
        base_gpu: 12.0,
    };

    mgr.live = (0..1800u64)
        .map(|i| {
            let t = now - (1800 - i) * 2_000;
            let wobble = ((i as f64) * 0.9).sin() * 3.0;
            LiveSample {
                t,
                w: watts(t) + wobble,
                cpu: if in_spike(t) { 82.0 } else { 28.0 + wobble },
                gpu: 12.0,
                rx: 1_100_000.0 + 350_000.0 * ((i as f64) / 45.0).sin(),
                tx: 84_000.0 + 20_000.0 * ((i as f64) / 30.0).cos(),
            }
        })
        .collect();
    let s = &mut mgr.s;
    s.start = start;
    s.last = now;
    s.wh = wh;
    s.cost = wh / 1000.0 * price_ct;
    s.wh_measured = wh * 0.68;
    s.wh_estimated = wh * 0.32;
    s.peak = PeakRecord { w: 214.0, t: spike_at };
    s.minutes = buckets;
    s.spikes = vec![spike];
}
