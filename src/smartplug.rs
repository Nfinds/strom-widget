//! Opt-in local LAN Smart Plug wall-power hook (Shelly Gen2/Gen3 & Tasmota).
//!
//! Pure `std::net::TcpStream` HTTP/1.1 client (0 external crates) with a strict SSRF and
//! CRLF-injection firewall:
//! - Accepts ONLY RFC 1918 private LAN IPv4 addresses (`10/8`, `172.16/12`, `192.168/16`)
//!   or `.local` mDNS hostnames that resolve strictly to RFC 1918 IPv4 addresses.
//! - Rejects loopback, cloud metadata (`169.254/16`), CGNAT (`100.64/10`), public IPs,
//!   IPv6 literals, credentials, paths, whitespace, and control characters.
//! - Enforces 1000 ms connect/read/write timeouts, 16 KiB response cap, HTTP 200-only
//!   (no redirects), bounded chunked transfer decoding, and `0..=4000 W` sanity bounds.
//! - Spawns ZERO background threads when disabled or host is empty.

use crate::power::SmartPlugConfig;
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

const CONNECT_TIMEOUT: Duration = Duration::from_millis(1000);
const IO_TIMEOUT: Duration = Duration::from_millis(1000);
const MAX_RESPONSE_BYTES: usize = 16_384;
const MAX_VALID_WATTS: f64 = 4000.0;
pub const STALE_EXPIRY: Duration = Duration::from_secs(15);
const HEALTHY_POLL_SECS: u64 = 2;
const BACKOFF_SECS: [u64; 6] = [2, 4, 8, 16, 30, 60];
const SLEEP_SLICE: Duration = Duration::from_millis(50);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SmartPlugKind {
    ShellyGen2,
    Tasmota,
}

impl SmartPlugKind {
    pub fn from_str_id(s: &str) -> Self {
        if s.eq_ignore_ascii_case("tasmota") {
            Self::Tasmota
        } else {
            Self::ShellyGen2
        }
    }

    fn request_path(self) -> &'static str {
        match self {
            Self::ShellyGen2 => "/rpc/Shelly.GetStatus",
            Self::Tasmota => "/cm?cmnd=Status%208",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedPlugHost {
    pub host: String,
    pub port: u16,
    pub is_mdns: bool,
}

/// Returns `true` strictly for RFC 1918 private LAN IPv4 addresses:
/// `10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`.
/// Explicitly rejects loopback (`127/8`), link-local/metadata (`169.254/16`),
/// CGNAT (`100.64/10`), multicast/broadcast (`>= 224`), `0/8`, and all public IPs.
pub fn is_private_lan_ipv4(ip: Ipv4Addr) -> bool {
    let [a, b, _, _] = ip.octets();
    a == 10 || (a == 172 && (16..=31).contains(&b)) || (a == 192 && b == 168)
}

/// Strictly validates a user-supplied smart-plug host (optional `:port`) against SSRF
/// and HTTP CRLF/header injection.
pub fn validate_smartplug_host(raw: &str) -> Result<ValidatedPlugHost, String> {
    // Reject any ASCII control character (including \r, \n, \t, \0) before trimming.
    if raw.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return Err("Invalid control character in host".to_string());
    }
    let trimmed = raw.trim_matches(' ');
    if trimmed.is_empty() || trimmed.len() > 253 {
        return Err("Host must be between 1 and 253 characters".to_string());
    }
    // Strict ASCII allowlist blocks spaces, /, ?, #, @, %, [, ], credentials, and injection chars.
    if !trimmed
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':'))
    {
        return Err("Host contains disallowed characters".to_string());
    }

    let colon_count = trimmed.bytes().filter(|&b| b == b':').count();
    if colon_count > 1 {
        return Err("IPv6 literals and multiple colons are not allowed".to_string());
    }
    let (host_part, port) = if let Some((h, p_str)) = trimmed.split_once(':') {
        if p_str.is_empty() || !p_str.bytes().all(|b| b.is_ascii_digit()) {
            return Err("Invalid port number".to_string());
        }
        let p: u16 = p_str
            .parse()
            .map_err(|_| "Port out of range (1..=65535)".to_string())?;
        if p == 0 {
            return Err("Port must be between 1 and 65535".to_string());
        }
        (h, p)
    } else {
        (trimmed, 80u16)
    };

    if host_part.is_empty() || host_part.len() > 253 {
        return Err("Hostname is empty".to_string());
    }

    // Branch 1: IPv4 literal (strictly RFC 1918 private LAN).
    if let Ok(ip) = host_part.parse::<Ipv4Addr>() {
        if is_private_lan_ipv4(ip) {
            return Ok(ValidatedPlugHost {
                host: ip.to_string(),
                port,
                is_mdns: false,
            });
        }
        return Err("Only private LAN IPv4 addresses are allowed".to_string());
    }

    // Branch 2: `.local` mDNS hostname (valid DNS labels, no empty `..`, no leading/trailing `-`).
    let lower = host_part.to_ascii_lowercase();
    if lower.ends_with(".local") {
        let labels: Vec<&str> = lower.split('.').collect();
        if labels.len() < 2 {
            return Err("Invalid .local hostname".to_string());
        }
        for label in &labels {
            if label.is_empty() || label.len() > 63 {
                return Err("Invalid DNS label in .local hostname".to_string());
            }
            if label.starts_with('-') || label.ends_with('-') {
                return Err("DNS labels cannot start or end with '-'".to_string());
            }
            if !label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            {
                return Err("Invalid character in DNS label".to_string());
            }
        }
        return Ok(ValidatedPlugHost {
            host: lower,
            port,
            is_mdns: true,
        });
    }

    Err("Host must be a private LAN IPv4 address or .local hostname".to_string())
}

fn validate_watts(w: f64) -> Result<f64, String> {
    if w.is_finite() && (0.0..=MAX_VALID_WATTS).contains(&w) {
        Ok(w)
    } else {
        Err(format!("Power reading out of range (0..={MAX_VALID_WATTS:.0} W)"))
    }
}

/// Extracts active wattage from a Shelly Gen2/Gen3 `/rpc/Shelly.GetStatus` JSON payload.
/// Tries `switch:0.apower` -> `pm1:0.apower` -> `em1:0.act_power` -> `em:0.total_act_power`.
pub fn parse_shelly_gen2_watts(json_body: &str) -> Result<f64, String> {
    let root: serde_json::Value =
        serde_json::from_str(json_body).map_err(|_| "Invalid Shelly JSON response".to_string())?;
    let val = root
        .get("switch:0")
        .and_then(|v| v.get("apower"))
        .and_then(|v| v.as_f64())
        .or_else(|| {
            root.get("pm1:0")
                .and_then(|v| v.get("apower"))
                .and_then(|v| v.as_f64())
        })
        .or_else(|| {
            root.get("em1:0")
                .and_then(|v| v.get("act_power"))
                .and_then(|v| v.as_f64())
        })
        .or_else(|| {
            root.get("em:0")
                .and_then(|v| v.get("total_act_power"))
                .and_then(|v| v.as_f64())
        })
        .ok_or_else(|| "No Shelly power field found in JSON".to_string())?;
    validate_watts(val)
}

/// Extracts active wattage from a Tasmota `/cm?cmnd=Status%208` JSON payload.
/// Supports scalar `StatusSNS.ENERGY.Power` or summing a multi-channel numeric array.
pub fn parse_tasmota_watts(json_body: &str) -> Result<f64, String> {
    let root: serde_json::Value =
        serde_json::from_str(json_body).map_err(|_| "Invalid Tasmota JSON response".to_string())?;
    let power = root
        .get("StatusSNS")
        .and_then(|v| v.get("ENERGY"))
        .and_then(|v| v.get("Power"))
        .ok_or_else(|| "Missing StatusSNS.ENERGY.Power in JSON".to_string())?;

    let w = match power {
        serde_json::Value::Number(n) => n
            .as_f64()
            .ok_or_else(|| "Non-finite Tasmota power number".to_string())?,
        serde_json::Value::Array(arr) => {
            if arr.is_empty() {
                return Err("Empty Tasmota Power array".to_string());
            }
            let mut sum = 0.0_f64;
            for item in arr {
                let v = item
                    .as_f64()
                    .ok_or_else(|| "Non-numeric element in Tasmota Power array".to_string())?;
                if !v.is_finite() || v < 0.0 {
                    return Err("Invalid negative or non-finite Tasmota channel power".to_string());
                }
                sum += v;
            }
            sum
        }
        _ => return Err("Unsupported Tasmota Power JSON type".to_string()),
    };
    validate_watts(w)
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// Pure bounded HTTP/1.1 `Transfer-Encoding: chunked` decoder (strict 16 KiB output cap).
fn decode_chunked_body(raw: &[u8], max_out: usize) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut pos = 0usize;

    loop {
        let rem = raw
            .get(pos..)
            .ok_or_else(|| "Unexpected end of chunked stream".to_string())?;
        let line_end = find_subslice(rem, b"\r\n")
            .ok_or_else(|| "Malformed chunk size line".to_string())?;
        let line_str = std::str::from_utf8(&rem[..line_end])
            .map_err(|_| "Non-UTF-8 chunk size line".to_string())?;
        let size_hex = line_str
            .split(';')
            .next()
            .unwrap_or("")
            .trim_matches(|c: char| c == ' ' || c == '\t');
        if size_hex.is_empty() || size_hex.len() > 8 || !size_hex.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err("Invalid hex chunk size".to_string());
        }
        let chunk_len = usize::from_str_radix(size_hex, 16)
            .map_err(|_| "Overflow parsing chunk size".to_string())?;
        pos = pos
            .checked_add(line_end + 2)
            .ok_or_else(|| "Chunk offset overflow".to_string())?;

        if chunk_len == 0 {
            return Ok(out);
        }

        let new_len = out
            .len()
            .checked_add(chunk_len)
            .ok_or_else(|| "Chunked body size overflow".to_string())?;
        if new_len > max_out {
            return Err("Chunked response exceeded 16 KiB limit".to_string());
        }

        let data_end = pos
            .checked_add(chunk_len)
            .ok_or_else(|| "Chunk bounds overflow".to_string())?;
        if data_end + 2 > raw.len() {
            return Err("Truncated chunk payload".to_string());
        }
        if &raw[data_end..data_end + 2] != b"\r\n" {
            return Err("Missing CRLF after chunk payload".to_string());
        }
        out.extend_from_slice(&raw[pos..data_end]);
        pos = data_end + 2;
    }
}

/// Parses an HTTP/1.x response buffer into `(status_code, utf8_body)`, decoding
/// `Transfer-Encoding: chunked` when present and enforcing the 16 KiB size cap.
pub fn decode_http_response_body(raw: &[u8]) -> Result<(u16, String), String> {
    if raw.is_empty() {
        return Err("Empty HTTP response".to_string());
    }
    if raw.len() > MAX_RESPONSE_BYTES {
        return Err("HTTP response exceeded 16 KiB limit".to_string());
    }

    let (hdr_bytes, body_bytes) = if let Some(idx) = find_subslice(raw, b"\r\n\r\n") {
        (&raw[..idx], &raw[idx + 4..])
    } else if let Some(idx) = find_subslice(raw, b"\n\n") {
        (&raw[..idx], &raw[idx + 2..])
    } else {
        return Err("Incomplete HTTP headers".to_string());
    };

    let hdr_str = std::str::from_utf8(hdr_bytes)
        .map_err(|_| "Non-UTF-8 HTTP headers".to_string())?;
    let mut lines = hdr_str.lines();
    let status_line = lines
        .next()
        .ok_or_else(|| "Missing HTTP status line".to_string())?;
    let mut parts = status_line.split_whitespace();
    let version = parts.next().unwrap_or("");
    if !version.starts_with("HTTP/1.") {
        return Err("Unsupported HTTP version".to_string());
    }
    let status: u16 = parts
        .next()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| "Invalid HTTP status code".to_string())?;

    let mut is_chunked = false;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("transfer-encoding")
                && v.to_ascii_lowercase().contains("chunked")
            {
                is_chunked = true;
            }
        }
    }

    let decoded_body = if is_chunked {
        decode_chunked_body(body_bytes, MAX_RESPONSE_BYTES)?
    } else {
        body_bytes.to_vec()
    };

    let body_str = String::from_utf8(decoded_body)
        .map_err(|_| "HTTP body is not valid UTF-8".to_string())?;
    Ok((status, body_str))
}

/// Internal socket transport used by production (`fetch_smartplug_watts`) after SSRF
/// validation + post-DNS re-validation, and directly by unit tests against local mocks.
pub(crate) fn fetch_from_socket_addr(
    kind: SmartPlugKind,
    addr: SocketAddr,
    host_hdr: &str,
) -> Result<f64, String> {
    let mut stream = TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT)
        .map_err(|e| format!("Connection failed: {e}"))?;
    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));

    let req = format!(
        "GET {} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nAccept: application/json\r\n\r\n",
        kind.request_path(),
        host_hdr
    );
    stream
        .write_all(req.as_bytes())
        .map_err(|e| format!("Write failed: {e}"))?;
    let _ = stream.flush();

    let mut buf = Vec::with_capacity(2048);
    stream
        .take((MAX_RESPONSE_BYTES + 1) as u64)
        .read_to_end(&mut buf)
        .map_err(|e| format!("Read failed: {e}"))?;
    if buf.len() > MAX_RESPONSE_BYTES {
        return Err("Response exceeded 16 KiB cap".to_string());
    }

    let (status, body) = decode_http_response_body(&buf)?;
    if status != 200 {
        return Err(format!("HTTP {status}"));
    }

    match kind {
        SmartPlugKind::ShellyGen2 => parse_shelly_gen2_watts(&body),
        SmartPlugKind::Tasmota => parse_tasmota_watts(&body),
    }
}

/// Validates host, re-validates resolved IPv4 addresses against RFC 1918 (post-DNS
/// rebinding defense), and fetches active wall watts over plain HTTP/1.1.
pub fn fetch_smartplug_watts(kind: SmartPlugKind, raw_host: &str) -> Result<f64, String> {
    let validated = validate_smartplug_host(raw_host)?;
    let addrs: Vec<SocketAddr> = if !validated.is_mdns {
        let ip: Ipv4Addr = validated
            .host
            .parse()
            .map_err(|_| "Invalid IPv4 host".to_string())?;
        if !is_private_lan_ipv4(ip) {
            return Err("Host resolved outside private LAN".to_string());
        }
        vec![SocketAddr::new(IpAddr::V4(ip), validated.port)]
    } else {
        let resolved = (validated.host.as_str(), validated.port)
            .to_socket_addrs()
            .map_err(|e| format!("DNS resolve failed: {e}"))?;
        let filtered: Vec<SocketAddr> = resolved
            .filter(|sa| matches!(sa.ip(), IpAddr::V4(v4) if is_private_lan_ipv4(v4)))
            .collect();
        if filtered.is_empty() {
            return Err("Host resolved outside private LAN".to_string());
        }
        filtered
    };

    let host_hdr = if validated.port == 80 {
        validated.host.clone()
    } else {
        format!("{}:{}", validated.host, validated.port)
    };

    let mut last_err = "Connection failed".to_string();
    for addr in addrs {
        match fetch_from_socket_addr(kind, addr, &host_hdr) {
            Ok(w) => return Ok(w),
            Err(e) => last_err = e,
        }
    }
    Err(last_err)
}

struct PollerShared {
    enabled: bool,
    kind: SmartPlugKind,
    host: String,
    config_gen: u64,
    thread_active: bool,
    latest: Option<(f64, Instant, u64)>,
}

/// Manages the opt-in background `smartplug-poller` thread.
/// Guarantees ZERO spawned threads when disabled or when `host` is empty.
pub struct SmartPlugPoller {
    shared: Arc<Mutex<PollerShared>>,
    wake: Arc<Condvar>,
    shutdown: Arc<AtomicBool>,
}

impl SmartPlugPoller {
    pub fn new() -> Self {
        Self {
            shared: Arc::new(Mutex::new(PollerShared {
                enabled: false,
                kind: SmartPlugKind::ShellyGen2,
                host: String::new(),
                config_gen: 0,
                thread_active: false,
                latest: None,
            })),
            wake: Arc::new(Condvar::new()),
            shutdown: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Synchronizes poller state with `SmartPlugConfig`, spawning the dedicated thread ONLY
    /// when `cfg.enabled && !cfg.host.trim().is_empty()`.
    pub fn sync_config(&self, cfg: &SmartPlugConfig) {
        let trimmed_host = cfg.host.trim().to_string();
        let want_active = cfg.enabled && !trimmed_host.is_empty() && !self.shutdown.load(Ordering::Acquire);
        let next_kind = SmartPlugKind::from_str_id(&cfg.kind);

        let should_spawn = {
            let mut g = self.shared.lock().unwrap_or_else(|e| e.into_inner());
            let changed = g.enabled != want_active || g.kind != next_kind || g.host != trimmed_host;
            if changed {
                g.enabled = want_active;
                g.kind = next_kind;
                g.host = trimmed_host;
                g.config_gen = g.config_gen.wrapping_add(1);
                g.latest = None;
                self.wake.notify_all();
            }
            if want_active && !g.thread_active {
                g.thread_active = true;
                true
            } else {
                false
            }
        };

        if should_spawn {
            let shared_bg = Arc::clone(&self.shared);
            let wake_bg = Arc::clone(&self.wake);
            let shutdown_bg = Arc::clone(&self.shutdown);
            let spawn_res = std::thread::Builder::new()
                .name("smartplug-poller".into())
                .spawn(move || {
                    run_poller_loop(shared_bg, wake_bg, shutdown_bg);
                });
            if spawn_res.is_err() {
                let mut g = self.shared.lock().unwrap_or_else(|e| e.into_inner());
                g.thread_active = false;
            }
        }
    }

    /// Returns the most recent fresh wall-power reading (strictly <= 15 s old), or `None`.
    pub fn latest_fresh_watts(&self) -> Option<f64> {
        let g = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        if !g.enabled {
            return None;
        }
        let (w, ts, gen) = g.latest?;
        if gen == g.config_gen && ts.elapsed() <= STALE_EXPIRY {
            Some(w)
        } else {
            None
        }
    }

    /// Signals the poller thread (if running) to exit cleanly on app shutdown.
    pub fn shutdown(&self) {
        self.shutdown.store(true, Ordering::Release);
        {
            let mut g = self.shared.lock().unwrap_or_else(|e| e.into_inner());
            g.enabled = false;
            g.config_gen = g.config_gen.wrapping_add(1);
            g.latest = None;
        }
        self.wake.notify_all();
    }
}

fn run_poller_loop(
    shared: Arc<Mutex<PollerShared>>,
    wake: Arc<Condvar>,
    shutdown: Arc<AtomicBool>,
) {
    let mut fail_idx: usize = 0;

    loop {
        if shutdown.load(Ordering::Acquire) {
            break;
        }
        let (kind, host, gen) = {
            let mut g = shared.lock().unwrap_or_else(|e| e.into_inner());
            if !g.enabled || g.host.is_empty() {
                g.thread_active = false;
                return;
            }
            (g.kind, g.host.clone(), g.config_gen)
        };

        let wait_secs = match fetch_smartplug_watts(kind, &host) {
            Ok(w) => {
                fail_idx = 0;
                let mut g = shared.lock().unwrap_or_else(|e| e.into_inner());
                if g.config_gen == gen && g.enabled {
                    g.latest = Some((w, Instant::now(), gen));
                }
                HEALTHY_POLL_SECS
            }
            Err(_) => {
                let s = BACKOFF_SECS[fail_idx.min(BACKOFF_SECS.len() - 1)];
                fail_idx = (fail_idx + 1).min(BACKOFF_SECS.len() - 1);
                s
            }
        };

        // Interruptible sleep in 50 ms slices so config changes or app exit wake immediately.
        let deadline = Instant::now() + Duration::from_secs(wait_secs);
        let mut g = shared.lock().unwrap_or_else(|e| e.into_inner());
        while Instant::now() < deadline {
            if shutdown.load(Ordering::Acquire) {
                g.thread_active = false;
                return;
            }
            if !g.enabled || g.host.is_empty() {
                g.thread_active = false;
                return;
            }
            if g.config_gen != gen {
                // Config changed: reset backoff and poll the new host immediately.
                fail_idx = 0;
                break;
            }
            let rem = deadline.saturating_duration_since(Instant::now());
            let slice = rem.min(SLEEP_SLICE);
            let (next_g, _) = wake
                .wait_timeout(g, slice)
                .unwrap_or_else(|e| e.into_inner());
            g = next_g;
        }
    }

    let mut g = shared.lock().unwrap_or_else(|e| e.into_inner());
    g.thread_active = false;
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    fn spawn_mock_http(response: Vec<u8>) -> SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback mock");
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
                let mut req_buf = [0u8; 1024];
                let _ = stream.read(&mut req_buf);
                let _ = stream.write_all(&response);
                let _ = stream.flush();
            }
        });
        addr
    }

    #[test]
    fn ssrf_and_crlf_firewall_rejects_all_disallowed_hosts_and_accepts_private_lan() {
        let rejected = [
            "",
            "   ",
            "8.8.8.8",
            "1.1.1.1",
            "127.0.0.1",
            "127.0.0.1:8080",
            "169.254.169.254",
            "100.64.0.1",
            "100.127.255.254",
            "0.0.0.0",
            "224.0.0.1",
            "255.255.255.255",
            "[::1]",
            "::1",
            "192.168.1.1/evil",
            "192.168.1.1?foo=bar",
            "192.168.1.1#frag",
            "user@192.168.1.1",
            "192.168.1.1\r\nX-Injected: 1",
            "192.168.1.1\r\n",
            "192.168.1.1\nEvil: 1",
            "192.168.1.1\0",
            "evil.com",
            "192.168.1.50:0",
            "192.168.1.50:99999",
            "192.168.1.50:80:80",
            "foo..local",
            ".local",
            "-bad.local",
            "bad-.local",
            "172.15.0.1",
            "172.32.0.1",
            "192.167.1.1",
        ];
        for bad in rejected {
            assert!(
                validate_smartplug_host(bad).is_err(),
                "host '{bad:?}' MUST be rejected"
            );
        }

        let p1 = validate_smartplug_host("192.168.1.50").expect("192.168.1.50");
        assert_eq!(p1, ValidatedPlugHost { host: "192.168.1.50".into(), port: 80, is_mdns: false });

        let p2 = validate_smartplug_host("10.0.0.12:8080").expect("10.0.0.12:8080");
        assert_eq!(p2, ValidatedPlugHost { host: "10.0.0.12".into(), port: 8080, is_mdns: false });

        let p3 = validate_smartplug_host("172.16.5.9").expect("172.16.5.9");
        assert_eq!(p3, ValidatedPlugHost { host: "172.16.5.9".into(), port: 80, is_mdns: false });

        let p4 = validate_smartplug_host("172.31.255.1").expect("172.31.255.1");
        assert_eq!(p4.port, 80);

        let p5 = validate_smartplug_host("ShellyPlug-S.LOCAL:80").expect("shellyplug-s.local");
        assert_eq!(
            p5,
            ValidatedPlugHost {
                host: "shellyplug-s.local".into(),
                port: 80,
                is_mdns: true
            }
        );
    }

    #[test]
    fn mock_tcp_shelly_variants_chunked_and_tasmota_scalar_array() {
        // 1. Shelly switch:0.apower
        let addr = spawn_mock_http(
            b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n{\"switch:0\":{\"apower\":184.2}}".to_vec(),
        );
        let w = fetch_from_socket_addr(SmartPlugKind::ShellyGen2, addr, "192.168.1.50").unwrap();
        assert!((w - 184.2).abs() < 1e-6);

        // 2. Shelly pm1:0.apower
        let addr = spawn_mock_http(
            b"HTTP/1.1 200 OK\r\n\r\n{\"pm1:0\":{\"apower\":92.5}}".to_vec(),
        );
        let w = fetch_from_socket_addr(SmartPlugKind::ShellyGen2, addr, "192.168.1.50").unwrap();
        assert!((w - 92.5).abs() < 1e-6);

        // 3. Shelly em1:0.act_power
        let addr = spawn_mock_http(
            b"HTTP/1.1 200 OK\r\n\r\n{\"em1:0\":{\"act_power\":312.7}}".to_vec(),
        );
        let w = fetch_from_socket_addr(SmartPlugKind::ShellyGen2, addr, "192.168.1.50").unwrap();
        assert!((w - 312.7).abs() < 1e-6);

        // 4. Shelly em:0.total_act_power with Transfer-Encoding: chunked
        let part1 = b"{\"em:0\":{\"total_act_power\":";
        let part2 = b"415.8}}";
        let chunked = format!(
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n{}\r\n{:x}\r\n{}\r\n0\r\n\r\n",
            part1.len(),
            std::str::from_utf8(part1).unwrap(),
            part2.len(),
            std::str::from_utf8(part2).unwrap(),
        );
        let addr = spawn_mock_http(chunked.into_bytes());
        let w = fetch_from_socket_addr(SmartPlugKind::ShellyGen2, addr, "shelly.local").unwrap();
        assert!((w - 415.8).abs() < 1e-6);

        // 5. Tasmota scalar Power
        let addr = spawn_mock_http(
            b"HTTP/1.1 200 OK\r\n\r\n{\"StatusSNS\":{\"ENERGY\":{\"Power\":143.5}}}".to_vec(),
        );
        let w = fetch_from_socket_addr(SmartPlugKind::Tasmota, addr, "192.168.1.60").unwrap();
        assert!((w - 143.5).abs() < 1e-6);

        // 6. Tasmota multi-channel array sum
        let addr = spawn_mock_http(
            b"HTTP/1.1 200 OK\r\n\r\n{\"StatusSNS\":{\"ENERGY\":{\"Power\":[110.5, 42.0, 17.5]}}}".to_vec(),
        );
        let w = fetch_from_socket_addr(SmartPlugKind::Tasmota, addr, "192.168.1.60").unwrap();
        assert!((w - 170.0).abs() < 1e-6);
    }

    #[test]
    fn mock_tcp_rejects_oversized_response_non_200_and_out_of_range_watts() {
        // 1. > 16 KiB response rejected cleanly without OOM
        let mut huge = b"HTTP/1.1 200 OK\r\n\r\n{\"switch:0\":{\"apower\":100.0,\"pad\":\"".to_vec();
        huge.resize(20_000, b'A');
        huge.extend_from_slice(b"\"}}");
        let addr = spawn_mock_http(huge);
        assert!(fetch_from_socket_addr(SmartPlugKind::ShellyGen2, addr, "192.168.1.50").is_err());

        // 2. HTTP 500 rejected
        let addr = spawn_mock_http(b"HTTP/1.1 500 Internal Server Error\r\n\r\n{}".to_vec());
        assert!(fetch_from_socket_addr(SmartPlugKind::ShellyGen2, addr, "192.168.1.50").is_err());

        // 3. HTTP 302 redirect rejected (never follows redirects!)
        let addr = spawn_mock_http(
            b"HTTP/1.1 302 Found\r\nLocation: http://169.254.169.254/latest/meta-data/\r\n\r\n".to_vec(),
        );
        assert!(fetch_from_socket_addr(SmartPlugKind::ShellyGen2, addr, "192.168.1.50").is_err());

        // 4. Out-of-range > 4000 W rejected
        assert!(parse_shelly_gen2_watts(r#"{"switch:0":{"apower":4000.1}}"#).is_err());
        assert!(parse_shelly_gen2_watts(r#"{"switch:0":{"apower":-1.0}}"#).is_err());
        assert!(parse_tasmota_watts(r#"{"StatusSNS":{"ENERGY":{"Power":5000}}}"#).is_err());
        assert!(parse_tasmota_watts(r#"{"StatusSNS":{"ENERGY":{"Power":[2500, 2000]}}}"#).is_err());
        assert!(parse_tasmota_watts(r#"{"StatusSNS":{"ENERGY":{"Power":[-5, 100]}}}"#).is_err());

        // 5. Malformed chunked size overflow rejected
        assert!(decode_http_response_body(
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nffffffffffffffff\r\nabc\r\n0\r\n\r\n"
        )
        .is_err());

        // 6. Production fetch_smartplug_watts blocks loopback and public IPs end-to-end
        assert!(fetch_smartplug_watts(SmartPlugKind::ShellyGen2, "127.0.0.1:80").is_err());
        assert!(fetch_smartplug_watts(SmartPlugKind::Tasmota, "8.8.8.8").is_err());
        assert!(fetch_smartplug_watts(SmartPlugKind::ShellyGen2, "169.254.169.254").is_err());
        assert!(parse_shelly_gen2_watts("not-json").is_err());
        assert!(parse_tasmota_watts(r#"{"StatusSNS":{"ENERGY":{"Power":[]}}}"#).is_err());
    }

    #[test]
    fn poller_spawns_zero_threads_when_disabled() {
        let poller = SmartPlugPoller::new();
        let cfg = SmartPlugConfig::default();
        poller.sync_config(&cfg);
        assert!(!poller.shared.lock().unwrap().thread_active);
        assert!(poller.latest_fresh_watts().is_none());

        // Enabled with empty host still spawns zero threads.
        let empty_host = SmartPlugConfig {
            enabled: true,
            host: "   ".into(),
            ..Default::default()
        };
        poller.sync_config(&empty_host);
        assert!(!poller.shared.lock().unwrap().thread_active);
        poller.shutdown();
    }
}
