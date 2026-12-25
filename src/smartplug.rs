//! Opt-in local LAN Smart Plug wall-power hook (Shelly Gen2/Gen3 & Tasmota).
//!
//! Pure `std::net::TcpStream` HTTP/1.1 client (0 external crates) with a strict SSRF and
//! CRLF-injection firewall:
//! - Accepts ONLY RFC 1918 private LAN IPv4 addresses (`10/8`, `172.16/12`, `192.168/16`)
//!   or `.local` mDNS hostnames whose resolved IPv4 addresses are ALL RFC 1918 private LAN.
//! - Rejects loopback, cloud metadata (`169.254/16`), CGNAT (`100.64/10`), public IPs,
//!   IPv6 literals, credentials, paths, whitespace, and control characters.
//! - Enforces a single total wall-clock 1000 ms read deadline (no slow-trickle hang),
//!   `Content-Length` & `Transfer-Encoding: chunked` early completion, 16 KiB hard cap,
//!   strict `HTTP/1.0|1.1` + exact `"200"` (no redirects), and `0..=4000 W` sanity bounds.
//! - Spawns ZERO background threads when disabled or host is invalid/empty, with `Drop` cleanup.

use crate::i18n::t;
use crate::power::SmartPlugConfig;
use std::io::{ErrorKind, Read, Write};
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
        return Err(t(
            "Ung\u{00fc}ltiges Steuerzeichen im Hostnamen",
            "Invalid control character in host",
        )
        .to_string());
    }
    let trimmed = raw.trim_matches(' ');
    if trimmed.is_empty() || trimmed.len() > 253 {
        return Err(t(
            "Host muss zwischen 1 und 253 Zeichen lang sein",
            "Host must be between 1 and 253 characters",
        )
        .to_string());
    }
    // Strict ASCII allowlist blocks spaces, /, ?, #, @, %, [, ], credentials, and injection chars.
    if !trimmed
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':'))
    {
        return Err(t(
            "Host enth\u{00e4}lt unzul\u{00e4}ssige Zeichen",
            "Host contains disallowed characters",
        )
        .to_string());
    }

    let colon_count = trimmed.bytes().filter(|&b| b == b':').count();
    if colon_count > 1 {
        return Err(t(
            "IPv6-Literale und mehrere Doppelpunkte sind nicht erlaubt",
            "IPv6 literals and multiple colons are not allowed",
        )
        .to_string());
    }
    let (host_part, port) = if let Some((h, p_str)) = trimmed.split_once(':') {
        if p_str.is_empty() || !p_str.bytes().all(|b| b.is_ascii_digit()) {
            return Err(t("Ung\u{00fc}ltige Portnummer", "Invalid port number").to_string());
        }
        let p: u16 = p_str.parse().map_err(|_| {
            t(
                "Port au\u{00df}erhalb des Bereichs (1..=65535)",
                "Port out of range (1..=65535)",
            )
            .to_string()
        })?;
        if p == 0 {
            return Err(t(
                "Port muss zwischen 1 und 65535 liegen",
                "Port must be between 1 and 65535",
            )
            .to_string());
        }
        (h, p)
    } else {
        (trimmed, 80u16)
    };

    if host_part.is_empty() || host_part.len() > 253 {
        return Err(t("Hostname ist leer", "Hostname is empty").to_string());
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
        return Err(t(
            "Nur private LAN-IPv4-Adressen sind erlaubt",
            "Only private LAN IPv4 addresses are allowed",
        )
        .to_string());
    }

    // Branch 2: `.local` mDNS hostname (valid DNS labels, no empty `..`, no leading/trailing `-`).
    let lower = host_part.to_ascii_lowercase();
    if lower.ends_with(".local") {
        let labels: Vec<&str> = lower.split('.').collect();
        if labels.len() < 2 {
            return Err(t("Ung\u{00fc}ltiger .local-Hostname", "Invalid .local hostname").to_string());
        }
        for label in &labels {
            if label.is_empty() || label.len() > 63 {
                return Err(t(
                    "Ung\u{00fc}ltiges DNS-Label im .local-Hostnamen",
                    "Invalid DNS label in .local hostname",
                )
                .to_string());
            }
            if label.starts_with('-') || label.ends_with('-') {
                return Err(t(
                    "DNS-Labels d\u{00fc}rfen nicht mit '-' beginnen oder enden",
                    "DNS labels cannot start or end with '-'",
                )
                .to_string());
            }
            if !label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            {
                return Err(t(
                    "Ung\u{00fc}ltiges Zeichen im DNS-Label",
                    "Invalid character in DNS label",
                )
                .to_string());
            }
        }
        return Ok(ValidatedPlugHost {
            host: lower,
            port,
            is_mdns: true,
        });
    }

    Err(t(
        "Nur private LAN-IPv4 oder .local-Hostname erlaubt",
        "Host must be a private LAN IPv4 address or .local hostname",
    )
    .to_string())
}

/// Filters DNS resolution results strictly for private LAN IPv4 addresses:
/// - Ignores IPv6 AAAA records (common with mDNS).
/// - Rejects the ENTIRE resolution if ANY resolved IPv4 address lies outside RFC 1918.
/// - Rejects if zero private IPv4 addresses remain.
pub(crate) fn filter_resolved_lan_addrs(
    addrs: impl IntoIterator<Item = SocketAddr>,
) -> Result<Vec<SocketAddr>, String> {
    let mut v4_addrs = Vec::new();
    for sa in addrs {
        if let IpAddr::V4(v4) = sa.ip() {
            if !is_private_lan_ipv4(v4) {
                return Err(t(
                    "Host l\u{00f6}st au\u{00df}erhalb des privaten LAN auf",
                    "Host resolved outside private LAN",
                )
                .to_string());
            }
            v4_addrs.push(sa);
        }
    }
    if v4_addrs.is_empty() {
        return Err(t(
            "Host l\u{00f6}st au\u{00df}erhalb des privaten LAN auf",
            "Host resolved outside private LAN",
        )
        .to_string());
    }
    Ok(v4_addrs)
}

fn validate_watts(w: f64) -> Result<f64, String> {
    if w.is_finite() && (0.0..=MAX_VALID_WATTS).contains(&w) {
        Ok(w)
    } else {
        Err(tr!(
            "Leistungswert au\u{00df}erhalb des Bereichs (0..={:.0} W)",
            "Power reading out of range (0..={:.0} W)",
            MAX_VALID_WATTS
        ))
    }
}

/// Extracts active wattage from a Shelly Gen2/Gen3 `/rpc/Shelly.GetStatus` JSON payload.
/// Tries `switch:0.apower` -> `pm1:0.apower` -> `em1:0.act_power` -> `em:0.total_act_power`.
pub fn parse_shelly_gen2_watts(json_body: &str) -> Result<f64, String> {
    let root: serde_json::Value = serde_json::from_str(json_body).map_err(|_| {
        t("Ung\u{00fc}ltige Shelly-JSON-Antwort", "Invalid Shelly JSON response").to_string()
    })?;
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
        .ok_or_else(|| {
            t(
                "Kein Shelly-Leistungsfeld im JSON gefunden",
                "No Shelly power field found in JSON",
            )
            .to_string()
        })?;
    validate_watts(val)
}

/// Extracts active wattage from a Tasmota `/cm?cmnd=Status%208` JSON payload.
/// Supports scalar `StatusSNS.ENERGY.Power` or summing a multi-channel numeric array.
pub fn parse_tasmota_watts(json_body: &str) -> Result<f64, String> {
    let root: serde_json::Value = serde_json::from_str(json_body).map_err(|_| {
        t("Ung\u{00fc}ltige Tasmota-JSON-Antwort", "Invalid Tasmota JSON response").to_string()
    })?;
    let power = root
        .get("StatusSNS")
        .and_then(|v| v.get("ENERGY"))
        .and_then(|v| v.get("Power"))
        .ok_or_else(|| {
            t(
                "Feld StatusSNS.ENERGY.Power fehlt im JSON",
                "Missing StatusSNS.ENERGY.Power in JSON",
            )
            .to_string()
        })?;

    let w = match power {
        serde_json::Value::Number(n) => n.as_f64().ok_or_else(|| {
            t(
                "Ung\u{00fc}ltiger Tasmota-Leistungswert",
                "Non-finite Tasmota power number",
            )
            .to_string()
        })?,
        serde_json::Value::Array(arr) => {
            if arr.is_empty() {
                return Err(t(
                    "Leeres Tasmota-Power-Array",
                    "Empty Tasmota Power array",
                )
                .to_string());
            }
            let mut sum = 0.0_f64;
            for item in arr {
                let v = item.as_f64().ok_or_else(|| {
                    t(
                        "Nicht-numerischer Wert im Tasmota-Power-Array",
                        "Non-numeric element in Tasmota Power array",
                    )
                    .to_string()
                })?;
                if !v.is_finite() || v < 0.0 {
                    return Err(t(
                        "Ung\u{00fc}ltiger negativer Tasmota-Kanalwert",
                        "Invalid negative or non-finite Tasmota channel power",
                    )
                    .to_string());
                }
                sum += v;
            }
            sum
        }
        _ => {
            return Err(t(
                "Nicht unterst\u{00fc}tzter JSON-Typ f\u{00fc}r Tasmota Power",
                "Unsupported Tasmota Power JSON type",
            )
            .to_string());
        }
    };
    validate_watts(w)
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

#[derive(Debug, PartialEq, Eq)]
enum ChunkScanState {
    Complete(Vec<u8>),
    Incomplete,
}

/// Pure bounded HTTP/1.1 `Transfer-Encoding: chunked` scanner/decoder (strict 16 KiB output cap).
/// Requires a complete terminating zero-chunk (`0\r\n\r\n`, or `0\r\n<trailers>\r\n\r\n`).
fn scan_chunked_body(raw: &[u8], max_out: usize) -> Result<ChunkScanState, String> {
    let mut out = Vec::new();
    let mut pos = 0usize;

    loop {
        let Some(rem) = raw.get(pos..) else {
            return Ok(ChunkScanState::Incomplete);
        };
        let Some(line_end) = find_subslice(rem, b"\r\n") else {
            return Ok(ChunkScanState::Incomplete);
        };
        let line_str = std::str::from_utf8(&rem[..line_end]).map_err(|_| {
            t(
                "Ung\u{00fc}ltige Chunk-Gr\u{00f6}\u{00df}enzeile",
                "Non-UTF-8 chunk size line",
            )
            .to_string()
        })?;
        let size_hex = line_str
            .split(';')
            .next()
            .unwrap_or("")
            .trim_matches(|c: char| c == ' ' || c == '\t');
        if size_hex.is_empty()
            || size_hex.len() > 8
            || !size_hex.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(t(
                "Ung\u{00fc}ltige Hex-Chunk-Gr\u{00f6}\u{00df}e",
                "Invalid hex chunk size",
            )
            .to_string());
        }
        let chunk_len = usize::from_str_radix(size_hex, 16).map_err(|_| {
            t("Chunk-Gr\u{00f6}\u{00df}en\u{00fc}berlauf", "Overflow parsing chunk size").to_string()
        })?;
        pos = pos.checked_add(line_end + 2).ok_or_else(|| {
            t("Chunk-Offset-\u{00dc}berlauf", "Chunk offset overflow").to_string()
        })?;

        if chunk_len == 0 {
            let tail = raw.get(pos..).unwrap_or(&[]);
            // RFC 9112: empty trailer ends immediately with `\r\n`, non-empty trailers end with `\r\n\r\n`.
            if tail.starts_with(b"\r\n") || find_subslice(tail, b"\r\n\r\n").is_some() {
                return Ok(ChunkScanState::Complete(out));
            }
            return Ok(ChunkScanState::Incomplete);
        }

        let new_len = out.len().checked_add(chunk_len).ok_or_else(|| {
            t("Chunk-Gr\u{00f6}\u{00df}en\u{00fc}berlauf", "Chunked body size overflow").to_string()
        })?;
        if new_len > max_out {
            return Err(t(
                "Chunked-Antwort \u{00fc}berschreitet 16-KiB-Limit",
                "Chunked response exceeded 16 KiB limit",
            )
            .to_string());
        }

        let data_end = pos.checked_add(chunk_len).ok_or_else(|| {
            t("Chunk-Bereichs\u{00fc}berlauf", "Chunk bounds overflow").to_string()
        })?;
        if data_end + 2 > raw.len() {
            return Ok(ChunkScanState::Incomplete);
        }
        if &raw[data_end..data_end + 2] != b"\r\n" {
            return Err(t(
                "Fehlendes CRLF nach Chunk-Daten",
                "Missing CRLF after chunk payload",
            )
            .to_string());
        }
        out.extend_from_slice(&raw[pos..data_end]);
        pos = data_end + 2;
    }
}

fn decode_chunked_body(raw: &[u8], max_out: usize) -> Result<Vec<u8>, String> {
    match scan_chunked_body(raw, max_out)? {
        ChunkScanState::Complete(bytes) => Ok(bytes),
        ChunkScanState::Incomplete => Err(t(
            "Unvollst\u{00e4}ndige Chunked-Antwort",
            "Incomplete chunked response",
        )
        .to_string()),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ParsedHeaderFraming {
    Chunked,
    ContentLength(usize),
    CloseDelimited,
}

struct ParsedHeaders {
    status: u16,
    framing: ParsedHeaderFraming,
    header_end: usize,
}

fn find_header_end(raw: &[u8]) -> Option<(usize, usize)> {
    find_subslice(raw, b"\r\n\r\n")
        .map(|idx| (idx, idx + 4))
        .or_else(|| find_subslice(raw, b"\n\n").map(|idx| (idx, idx + 2)))
}

fn parse_http_headers(raw: &[u8]) -> Result<Option<ParsedHeaders>, String> {
    let Some((hdr_end_idx, body_start)) = find_header_end(raw) else {
        return Ok(None);
    };
    let hdr_bytes = &raw[..hdr_end_idx];
    let hdr_str = std::str::from_utf8(hdr_bytes).map_err(|_| {
        t("HTTP-Header sind kein g\u{00fc}ltiges UTF-8", "Non-UTF-8 HTTP headers").to_string()
    })?;
    let mut lines = hdr_str.lines();
    let status_line = lines.next().ok_or_else(|| {
        t("HTTP-Statuszeile fehlt", "Missing HTTP status line").to_string()
    })?;
    let mut parts = status_line.split_whitespace();
    let version = parts.next().unwrap_or("");
    if !matches!(version, "HTTP/1.0" | "HTTP/1.1") {
        return Err(t("Nicht unterst\u{00fc}tzte HTTP-Version", "Unsupported HTTP version").to_string());
    }
    let status_token = parts.next().unwrap_or("");
    if status_token.len() != 3
        || status_token.starts_with('0')
        || !status_token.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(t("Ung\u{00fc}ltiger HTTP-Statuscode", "Invalid HTTP status code").to_string());
    }
    let status: u16 = status_token.parse().map_err(|_| {
        t("Ung\u{00fc}ltiger HTTP-Statuscode", "Invalid HTTP status code").to_string()
    })?;

    let mut is_chunked = false;
    let mut content_len: Option<usize> = None;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim();
            if key.eq_ignore_ascii_case("transfer-encoding") {
                if v.to_ascii_lowercase().contains("chunked") {
                    is_chunked = true;
                }
            } else if key.eq_ignore_ascii_case("content-length") {
                for tok in v.split(',') {
                    let s = tok.trim();
                    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
                        return Err(t(
                            "Ung\u{00fc}ltiger Content-Length-Header",
                            "Invalid Content-Length header",
                        )
                        .to_string());
                    }
                    let parsed: usize = s.parse().map_err(|_| {
                        t(
                            "Ung\u{00fc}ltiger Content-Length-Header",
                            "Invalid Content-Length header",
                        )
                        .to_string()
                    })?;
                    if let Some(prev) = content_len {
                        if prev != parsed {
                            return Err(t(
                                "Widerspr\u{00fc}chliche Content-Length-Header",
                                "Conflicting Content-Length headers",
                            )
                            .to_string());
                        }
                    } else {
                        content_len = Some(parsed);
                    }
                }
            }
        }
    }

    let framing = if is_chunked {
        ParsedHeaderFraming::Chunked
    } else if let Some(cl) = content_len {
        let total = body_start.checked_add(cl).ok_or_else(|| {
            t(
                "Antwort \u{00fc}berschreitet 16-KiB-Limit",
                "HTTP response exceeded 16 KiB limit",
            )
            .to_string()
        })?;
        if total > MAX_RESPONSE_BYTES {
            return Err(t(
                "Antwort \u{00fc}berschreitet 16-KiB-Limit",
                "HTTP response exceeded 16 KiB limit",
            )
            .to_string());
        }
        ParsedHeaderFraming::ContentLength(cl)
    } else {
        ParsedHeaderFraming::CloseDelimited
    };

    Ok(Some(ParsedHeaders {
        status,
        framing,
        header_end: body_start,
    }))
}

/// Parses an HTTP/1.0 or HTTP/1.1 response buffer into `(status_code, utf8_body)`, decoding
/// `Transfer-Encoding: chunked`, validating `Content-Length`, and enforcing the 16 KiB cap.
pub fn decode_http_response_body(raw: &[u8]) -> Result<(u16, String), String> {
    if raw.is_empty() {
        return Err(t("Leere HTTP-Antwort", "Empty HTTP response").to_string());
    }
    if raw.len() > MAX_RESPONSE_BYTES {
        return Err(t(
            "Antwort \u{00fc}berschreitet 16-KiB-Limit",
            "HTTP response exceeded 16 KiB limit",
        )
        .to_string());
    }

    let parsed = parse_http_headers(raw)?.ok_or_else(|| {
        t("Unvollst\u{00e4}ndige HTTP-Header", "Incomplete HTTP headers").to_string()
    })?;
    let body_bytes = &raw[parsed.header_end..];

    let decoded_body = match parsed.framing {
        ParsedHeaderFraming::Chunked => decode_chunked_body(body_bytes, MAX_RESPONSE_BYTES)?,
        ParsedHeaderFraming::ContentLength(cl) => {
            if body_bytes.len() < cl {
                return Err(t("Abgeschnittene HTTP-Antwort", "Truncated HTTP response").to_string());
            }
            body_bytes[..cl].to_vec()
        }
        ParsedHeaderFraming::CloseDelimited => body_bytes.to_vec(),
    };

    let body_str = String::from_utf8(decoded_body).map_err(|_| {
        t("HTTP-Antwort ist kein g\u{00fc}ltiges UTF-8", "HTTP body is not valid UTF-8").to_string()
    })?;
    Ok((parsed.status, body_str))
}

/// Internal socket transport used by production (`fetch_smartplug_watts`) after SSRF
/// validation + post-DNS re-validation, and directly by unit tests against local mocks.
pub(crate) fn fetch_from_socket_addr(
    kind: SmartPlugKind,
    addr: SocketAddr,
    host_hdr: &str,
) -> Result<f64, String> {
    fetch_from_socket_addr_with_timeout(kind, addr, host_hdr, IO_TIMEOUT)
}

fn fetch_from_socket_addr_with_timeout(
    kind: SmartPlugKind,
    addr: SocketAddr,
    host_hdr: &str,
    io_timeout: Duration,
) -> Result<f64, String> {
    let mut stream = TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT).map_err(|e| {
        tr!("Verbindung fehlgeschlagen: {}", "Connection failed: {}", e)
    })?;
    let _ = stream.set_write_timeout(Some(io_timeout));

    let req = format!(
        "GET {} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nAccept: application/json\r\n\r\n",
        kind.request_path(),
        host_hdr
    );
    stream
        .write_all(req.as_bytes())
        .map_err(|e| tr!("Senden fehlgeschlagen: {}", "Write failed: {}", e))?;
    let _ = stream.flush();

    let deadline = Instant::now() + io_timeout;
    let mut buf = Vec::with_capacity(2048);
    let mut scratch = [0u8; 2048];
    let mut parsed_headers: Option<ParsedHeaders> = None;

    loop {
        let Some(rem) = deadline.checked_duration_since(Instant::now()) else {
            return Err(t(
                "Zeit\u{00fc}berschreitung beim Lesen vom Smart Plug",
                "Timed out reading from Smart Plug",
            )
            .to_string());
        };
        if rem.is_zero() {
            return Err(t(
                "Zeit\u{00fc}berschreitung beim Lesen vom Smart Plug",
                "Timed out reading from Smart Plug",
            )
            .to_string());
        }
        let _ = stream.set_read_timeout(Some(rem));

        match stream.read(&mut scratch) {
            Ok(0) => break,
            Ok(n) => {
                if buf.len().saturating_add(n) > MAX_RESPONSE_BYTES {
                    return Err(t(
                        "Antwort \u{00fc}berschreitet 16-KiB-Limit",
                        "Response exceeded 16 KiB cap",
                    )
                    .to_string());
                }
                buf.extend_from_slice(&scratch[..n]);

                if parsed_headers.is_none() {
                    parsed_headers = parse_http_headers(&buf)?;
                }
                if let Some(ref hdrs) = parsed_headers {
                    match hdrs.framing {
                        ParsedHeaderFraming::ContentLength(cl) => {
                            if buf.len() >= hdrs.header_end + cl {
                                break;
                            }
                        }
                        ParsedHeaderFraming::Chunked => {
                            if let ChunkScanState::Complete(_) =
                                scan_chunked_body(&buf[hdrs.header_end..], MAX_RESPONSE_BYTES)?
                            {
                                break;
                            }
                        }
                        ParsedHeaderFraming::CloseDelimited => {}
                    }
                }
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) if matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock) => {
                return Err(t(
                    "Zeit\u{00fc}berschreitung beim Lesen vom Smart Plug",
                    "Timed out reading from Smart Plug",
                )
                .to_string());
            }
            Err(e) => {
                return Err(tr!("Lesefehler: {}", "Read failed: {}", e));
            }
        }
    }

    let (status, body) = decode_http_response_body(&buf)?;
    if status != 200 {
        return Err(tr!("HTTP-Fehler {}", "HTTP {}", status));
    }

    match kind {
        SmartPlugKind::ShellyGen2 => parse_shelly_gen2_watts(&body),
        SmartPlugKind::Tasmota => parse_tasmota_watts(&body),
    }
}

/// Validates host, re-validates ALL resolved IPv4 addresses against RFC 1918 (post-DNS
/// rebinding defense), and fetches active wall watts over plain HTTP/1.1.
pub fn fetch_smartplug_watts(kind: SmartPlugKind, raw_host: &str) -> Result<f64, String> {
    let validated = validate_smartplug_host(raw_host)?;
    let addrs: Vec<SocketAddr> = if !validated.is_mdns {
        let ip: Ipv4Addr = validated
            .host
            .parse()
            .map_err(|_| t("Ung\u{00fc}ltige IPv4-Adresse", "Invalid IPv4 host").to_string())?;
        if !is_private_lan_ipv4(ip) {
            return Err(t(
                "Host l\u{00f6}st au\u{00df}erhalb des privaten LAN auf",
                "Host resolved outside private LAN",
            )
            .to_string());
        }
        vec![SocketAddr::new(IpAddr::V4(ip), validated.port)]
    } else {
        let resolved = (validated.host.as_str(), validated.port)
            .to_socket_addrs()
            .map_err(|e| {
                tr!(
                    "DNS-Aufl\u{00f6}sung fehlgeschlagen: {}",
                    "DNS resolve failed: {}",
                    e
                )
            })?;
        filter_resolved_lan_addrs(resolved)?
    };

    let host_hdr = if validated.port == 80 {
        validated.host.clone()
    } else {
        format!("{}:{}", validated.host, validated.port)
    };

    let mut last_err = t("Verbindung fehlgeschlagen", "Connection failed").to_string();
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
/// Guarantees ZERO spawned threads when disabled or when `host` is invalid/empty,
/// and cleanly shuts down its thread on `Drop`.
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
    /// when `cfg.enabled && validate_smartplug_host(cfg.host.trim()).is_ok()`.
    /// Zero allocations on the disabled fast path.
    pub fn sync_config(&self, cfg: &SmartPlugConfig) {
        if !cfg.enabled || self.shutdown.load(Ordering::Acquire) {
            let mut g = self.shared.lock().unwrap_or_else(|e| e.into_inner());
            if g.enabled || g.latest.is_some() {
                g.enabled = false;
                g.config_gen = g.config_gen.wrapping_add(1);
                g.latest = None;
                self.wake.notify_all();
            }
            return;
        }

        let trimmed_host = cfg.host.trim();
        let want_active = validate_smartplug_host(trimmed_host).is_ok();
        let next_kind = SmartPlugKind::from_str_id(&cfg.kind);

        let should_spawn = {
            let mut g = self.shared.lock().unwrap_or_else(|e| e.into_inner());
            let changed = g.enabled != want_active
                || g.kind != next_kind
                || (want_active && g.host != trimmed_host);
            if changed {
                g.enabled = want_active;
                g.kind = next_kind;
                if want_active {
                    g.host.clear();
                    g.host.push_str(trimmed_host);
                } else {
                    g.host.clear();
                }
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

impl Drop for SmartPlugPoller {
    fn drop(&mut self) {
        self.shutdown();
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
    use std::net::{Ipv6Addr, TcpListener};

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
        assert_eq!(
            p1,
            ValidatedPlugHost {
                host: "192.168.1.50".into(),
                port: 80,
                is_mdns: false
            }
        );

        let p2 = validate_smartplug_host("10.0.0.12:8080").expect("10.0.0.12:8080");
        assert_eq!(
            p2,
            ValidatedPlugHost {
                host: "10.0.0.12".into(),
                port: 8080,
                is_mdns: false
            }
        );

        let p3 = validate_smartplug_host("172.16.5.9").expect("172.16.5.9");
        assert_eq!(
            p3,
            ValidatedPlugHost {
                host: "172.16.5.9".into(),
                port: 80,
                is_mdns: false
            }
        );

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
    fn smartplug_errors_are_localized_in_german_and_english() {
        let _lock = crate::i18n::test_locale_lock();
        let prev_en = crate::i18n::is_en();

        crate::i18n::set_en(false);
        let de_host = validate_smartplug_host("8.8.8.8").unwrap_err();
        assert!(de_host.contains("private LAN"), "de_host={de_host}");
        let de_range = parse_shelly_gen2_watts(r#"{"switch:0":{"apower":5000}}"#).unwrap_err();
        assert!(de_range.contains("Leistungswert"), "de_range={de_range}");

        crate::i18n::set_en(true);
        let en_host = validate_smartplug_host("8.8.8.8").unwrap_err();
        assert!(en_host.contains("Only private LAN"), "en_host={en_host}");
        let en_range = parse_shelly_gen2_watts(r#"{"switch:0":{"apower":5000}}"#).unwrap_err();
        assert!(en_range.contains("Power reading"), "en_range={en_range}");

        crate::i18n::set_en(prev_en);
    }

    #[test]
    fn strict_multi_a_record_filter_rejects_mixed_public_or_loopback_ipv4() {
        let lan = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 50)), 80);
        let pub_ip = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(8, 8, 8, 8)), 80);
        let lo_ip = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), 80);
        let v6_ll = SocketAddr::new(IpAddr::V6(Ipv6Addr::new(0xfe80, 0, 0, 0, 0, 0, 0, 1)), 80);

        // Private IPv4 alongside mDNS IPv6 AAAA succeeds (IPv6 ignored).
        let ok = filter_resolved_lan_addrs([v6_ll, lan]).expect("private IPv4 + AAAA allowed");
        assert_eq!(ok, vec![lan]);

        // Mixed RFC 1918 + public IPv4 MUST reject entire resolution.
        assert!(filter_resolved_lan_addrs([lan, pub_ip]).is_err());

        // Mixed RFC 1918 + loopback IPv4 MUST reject entire resolution.
        assert!(filter_resolved_lan_addrs([lan, lo_ip]).is_err());

        // IPv6-only resolution with zero IPv4 MUST reject.
        assert!(filter_resolved_lan_addrs([v6_ll]).is_err());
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
    fn mock_tcp_keepalive_content_length_returns_fast_and_rejects_truncated_and_trickle() {
        // (a) Keep-alive server with Content-Length that does NOT close the socket for 2 s:
        // client MUST stop reading as soon as header_end + content_len bytes arrive (< 400 ms)!
        let body = r#"{"switch:0":{"apower":211.4}}"#;
        let resp = format!(
            "HTTP/1.1 200 OK\r\nConnection: keep-alive\r\nContent-Length: {}\r\n\r\n{}",
            body.len(),
            body
        );
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind keepalive mock");
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut req_buf = [0u8; 1024];
                let _ = stream.read(&mut req_buf);
                let _ = stream.write_all(resp.as_bytes());
                let _ = stream.flush();
                // Deliberately keep socket open past IO_TIMEOUT.
                std::thread::sleep(Duration::from_millis(2000));
            }
        });
        let t0 = Instant::now();
        let w = fetch_from_socket_addr(SmartPlugKind::ShellyGen2, addr, "192.168.1.50")
            .expect("keepalive Content-Length must succeed immediately");
        assert!((w - 211.4).abs() < 1e-6);
        assert!(
            t0.elapsed() < Duration::from_millis(500),
            "keep-alive response took too long: {:?}",
            t0.elapsed()
        );

        // (b) Truncated Content-Length body (claims 60 bytes, closes after 15 bytes) MUST error.
        let trunc_addr = spawn_mock_http(
            b"HTTP/1.1 200 OK\r\nContent-Length: 60\r\n\r\n{\"switch:0\":{}".to_vec(),
        );
        assert!(fetch_from_socket_addr(SmartPlugKind::ShellyGen2, trunc_addr, "192.168.1.50").is_err());

        // (c) Slow-trickling socket sending 1 byte every 60 ms MUST abort within total wall-clock deadline!
        let trickle_listener = TcpListener::bind("127.0.0.1:0").expect("bind trickle mock");
        let trickle_addr = trickle_listener.local_addr().unwrap();
        std::thread::spawn(move || {
            if let Ok((mut stream, _)) = trickle_listener.accept() {
                let mut req_buf = [0u8; 1024];
                let _ = stream.read(&mut req_buf);
                let payload = b"HTTP/1.1 200 OK\r\n\r\n{\"switch:0\":{\"apower\":123.4}}";
                for &b in payload {
                    if stream.write_all(&[b]).is_err() {
                        break;
                    }
                    let _ = stream.flush();
                    std::thread::sleep(Duration::from_millis(60));
                }
            }
        });
        let t_tr = Instant::now();
        let tr_res = fetch_from_socket_addr_with_timeout(
            SmartPlugKind::ShellyGen2,
            trickle_addr,
            "192.168.1.50",
            Duration::from_millis(250),
        );
        assert!(tr_res.is_err(), "trickling socket must time out");
        assert!(
            t_tr.elapsed() < Duration::from_millis(750),
            "trickling socket exceeded bounded wall-clock timeout: {:?}",
            t_tr.elapsed()
        );
    }

    #[test]
    fn mock_tcp_rejects_oversized_non_200_bad_http_version_truncated_chunk_and_out_of_range() {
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

        // 4. Strict HTTP/1.0|1.1 version & exact 3-digit status token checks
        assert!(decode_http_response_body(b"HTTP/1.999 200 OK\r\n\r\n{}").is_err());
        assert!(decode_http_response_body(b"HTTP/1.1 0200 OK\r\n\r\n{}").is_err());
        assert!(decode_http_response_body(b"HTTP/1.0 200 OK\r\n\r\n{}").is_ok());

        // 5. Truncated chunk terminator (`0\r\n` without final `\r\n`) rejected
        assert!(decode_http_response_body(
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\n{}\r\n0\r\n"
        )
        .is_err());
        // Valid chunked trailer terminated by `\r\n\r\n` accepted
        let (st, body) = decode_http_response_body(
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\n{}\r\n0\r\nX-Check: 1\r\n\r\n",
        )
        .expect("chunked with trailer");
        assert_eq!(st, 200);
        assert_eq!(body, "{}");

        // 6. Conflicting Content-Length headers rejected
        assert!(decode_http_response_body(
            b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nContent-Length: 4\r\n\r\n{}"
        )
        .is_err());

        // 7. Out-of-range > 4000 W / negative rejected
        assert!(parse_shelly_gen2_watts(r#"{"switch:0":{"apower":4000.1}}"#).is_err());
        assert!(parse_shelly_gen2_watts(r#"{"switch:0":{"apower":-1.0}}"#).is_err());
        assert!(parse_tasmota_watts(r#"{"StatusSNS":{"ENERGY":{"Power":5000}}}"#).is_err());
        assert!(parse_tasmota_watts(r#"{"StatusSNS":{"ENERGY":{"Power":[2500, 2000]}}}"#).is_err());
        assert!(parse_tasmota_watts(r#"{"StatusSNS":{"ENERGY":{"Power":[-5, 100]}}}"#).is_err());

        // 8. Malformed chunked size overflow rejected
        assert!(decode_http_response_body(
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nffffffffffffffff\r\nabc\r\n0\r\n\r\n"
        )
        .is_err());

        // 9. Production fetch_smartplug_watts blocks loopback and public IPs end-to-end
        assert!(fetch_smartplug_watts(SmartPlugKind::ShellyGen2, "127.0.0.1:80").is_err());
        assert!(fetch_smartplug_watts(SmartPlugKind::Tasmota, "8.8.8.8").is_err());
        assert!(fetch_smartplug_watts(SmartPlugKind::ShellyGen2, "169.254.169.254").is_err());
        assert!(parse_shelly_gen2_watts("not-json").is_err());
        assert!(parse_tasmota_watts(r#"{"StatusSNS":{"ENERGY":{"Power":[]}}}"#).is_err());
    }

    #[test]
    fn poller_spawns_zero_threads_when_disabled_empty_or_invalid_host() {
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

        // Enabled with invalid/public/partial host MUST NOT spawn a thread.
        for bad in ["1", "192.168.1", "8.8.8.8", "127.0.0.1", "evil.com"] {
            let bad_cfg = SmartPlugConfig {
                enabled: true,
                host: bad.into(),
                ..Default::default()
            };
            poller.sync_config(&bad_cfg);
            assert!(
                !poller.shared.lock().unwrap().thread_active,
                "invalid host '{bad}' must never spawn poller thread"
            );
        }
        // Drop triggers clean shutdown automatically.
    }
}
