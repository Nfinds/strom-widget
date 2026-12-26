//! Number, money, time and size formatting for the labels.

use crate::i18n;

// =============================================================================
// GERMAN NUMBER & TIME FORMATTERS (Pure Unicode Escapes)
// =============================================================================
pub(crate) fn format_de_price(v: f64) -> String {
    let v = if v.is_finite() { v } else { 0.0 };
    if (v - v.round()).abs() < 0.01 {
        format!("{:.0}", v)
    } else {
        format!("{:.2}", v).replace('.', crate::i18n::dec())
    }
}

/// Small amounts in cents ("7,0 ct" / "7.0\u{00a2}"), from one euro/dollar on as money.
pub(crate) fn fmt_money_ct(ct: f64) -> String {
    let ct = if ct.is_finite() { ct } else { 0.0 };
    let abs = ct.abs();
    if abs >= 100.0 {
        return i18n::money(ct);
    }
    let neg = ct < 0.0 && abs >= 0.005;
    let sign = if neg { "-" } else { "" };
    let num = if abs < 1.0 {
        format!("{:.2}", abs)
    } else {
        format!("{:.1}", abs)
    }
    .replace('.', crate::i18n::dec());
    if i18n::is_usd() {
        format!("{sign}{num}\u{00a2}")
    } else {
        format!("{sign}{num} ct")
    }
}

/// Money amount in the chosen currency (name kept for history: it is not euro-only).
pub(crate) fn fmt_euro(ct: f64) -> String {
    i18n::money(ct)
}

pub(crate) fn fmt_dur(secs: f64) -> String {
    let s = if secs.is_finite() && secs >= 0.0 {
        secs
    } else {
        0.0
    };
    let m = (s / 60.0).floor() as u64;
    if m < 60 {
        format!("{} min", m)
    } else {
        format!("{}:{:02} h", m / 60, m % 60)
    }
}

pub(crate) fn fmt_clock(ms: u64) -> String {
    use chrono::{Local, TimeZone};
    if let Some(dt) = i64::try_from(ms)
        .ok()
        .and_then(|m| Local.timestamp_millis_opt(m).single())
    {
        dt.format("%H:%M").to_string()
    } else {
        "--:--".to_string()
    }
}

pub(crate) fn fmt_day(ms: u64) -> String {
    use chrono::{Datelike, Local, TimeZone, Weekday};
    if let Some(dt) = i64::try_from(ms)
        .ok()
        .and_then(|m| Local.timestamp_millis_opt(m).single())
    {
        if crate::i18n::is_en() {
            return dt.format("%a %b %d").to_string();
        }
        let wd = match dt.weekday() {
            Weekday::Mon => "Mo",
            Weekday::Tue => "Di",
            Weekday::Wed => "Mi",
            Weekday::Thu => "Do",
            Weekday::Fri => "Fr",
            Weekday::Sat => "Sa",
            Weekday::Sun => "So",
        };
        format!("{} {:02}.{:02}.", wd, dt.day(), dt.month())
    } else {
        String::new()
    }
}

pub(crate) fn fmt_bytes(b: u64) -> String {
    if b >= 1_073_741_824 {
        format!("{:.1} GB", (b as f64) / 1_073_741_824.0).replace('.', crate::i18n::dec())
    } else {
        format!("{:.0} MB", (b as f64) / 1_048_576.0)
    }
}

/// A data volume: "18,4 GB" / "640 MB" / "3,2 MB" / "420 KB".
pub(crate) fn fmt_volume(b: f64) -> String {
    let b = if b.is_finite() && b >= 0.0 { b } else { 0.0 };
    let dec = crate::i18n::dec();
    if b >= 1_073_741_824.0 {
        format!("{:.1} GB", b / 1_073_741_824.0).replace('.', dec)
    } else if b >= 10_485_760.0 {
        format!("{:.0} MB", b / 1_048_576.0)
    } else if b >= 1_048_576.0 {
        format!("{:.1} MB", b / 1_048_576.0).replace('.', dec)
    } else if b > 0.0 {
        format!("{:.0} KB", (b / 1024.0).max(1.0))
    } else {
        "0 MB".to_string()
    }
}

pub(crate) fn fmt_rate(b: f64) -> String {
    let b = if b.is_finite() && b >= 0.0 { b } else { 0.0 };
    if b >= 1_048_576.0 {
        format!("{:.1} MB/s", b / 1_048_576.0).replace('.', crate::i18n::dec())
    } else {
        format!("{:.0} KB/s", b / 1024.0)
    }
}

/// Ultra-compact taskbar rate split into `(number, unit)` for calm mixed-weight typography:
/// `0 K`, `185 K`, `5,2 M`, `42 M`, `1,4 G`.
pub(crate) fn fmt_rate_brief(bytes_per_s: f64) -> (String, &'static str) {
    let b = if bytes_per_s.is_finite() && bytes_per_s >= 0.0 {
        bytes_per_s
    } else {
        0.0
    };
    let dec = crate::i18n::dec();
    if b < 512.0 {
        ("0".to_string(), "K")
    } else if b < 1_048_576.0 {
        (format!("{:.0}", (b / 1024.0).max(1.0)), "K")
    } else if b < 10_485_760.0 {
        (format!("{:.1}", b / 1_048_576.0).replace('.', dec), "M")
    } else if b < 1_073_741_824.0 {
        (format!("{:.0}", b / 1_048_576.0), "M")
    } else {
        (format!("{:.1}", b / 1_073_741_824.0).replace('.', dec), "G")
    }
}

/// Bare rounded integer percentage (`0..=100`) without trailing `%` symbol for quiet capsule strips.
pub(crate) fn fmt_pct_bare(pct: f64) -> String {
    let v = if pct.is_finite() {
        pct.clamp(0.0, 100.0)
    } else {
        0.0
    };
    format!("{:.0}", v)
}

/// Compact cost-per-hour split into `(value, unit)` so the number stands crisp and unit stays muted.
pub(crate) fn fmt_ct_h_brief(ct_h: f64) -> (String, &'static str) {
    let v = if ct_h.is_finite() { ct_h.max(0.0) } else { 0.0 };
    let dec = crate::i18n::dec();
    let usd = i18n::is_usd();
    if v >= 100.0 {
        let num = format!("{:.2}", v / 100.0).replace('.', dec);
        (num, if usd { "$/h" } else { "\u{20ac}/h" })
    } else {
        let num = format!("{:.1}", v).replace('.', dec);
        (num, if usd { "\u{00a2}/h" } else { "ct/h" })
    }
}

/// Locale-aware short calendar date: "08.12." in German, "Dec 08" in English.
pub(crate) fn fmt_short_date(d: chrono::NaiveDate) -> String {
    use chrono::Datelike;
    if crate::i18n::is_en() {
        d.format("%b %d").to_string()
    } else {
        format!("{:02}.{:02}.", d.day(), d.month())
    }
}

/// Formats a floating-point number with `places` decimals using the active locale separator.
pub(crate) fn fmt_dec(v: f64, places: usize) -> String {
    let v = if v.is_finite() { v } else { 0.0 };
    format!("{:.*}", places, v).replace('.', crate::i18n::dec())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Local, NaiveDate, TimeZone};

    #[test]
    fn german_and_english_price_and_currency_formatting() {
        let _lock = i18n::test_locale_lock();
        let prev_en = i18n::is_en();
        let prev_usd = i18n::is_usd();

        i18n::set_en(false);
        i18n::set_usd(false);
        assert_eq!(format_de_price(35.0), "35");
        assert_eq!(format_de_price(32.5), "32,50");
        assert_eq!(fmt_money_ct(0.45), "0,45 ct");
        assert_eq!(fmt_money_ct(7.3), "7,3 ct");
        assert_eq!(fmt_money_ct(150.0), "1,50 \u{20ac}");
        assert_eq!(fmt_money_ct(-150.0), "-1,50 \u{20ac}");
        assert_eq!(fmt_money_ct(-7.3), "-7,3 ct");
        assert_eq!(fmt_euro(245.0), "2,45 \u{20ac}");
        assert_eq!(fmt_dec(12.34, 1), "12,3");

        i18n::set_en(true);
        i18n::set_usd(true);
        assert_eq!(format_de_price(32.5), "32.50");
        assert_eq!(fmt_money_ct(0.45), "0.45\u{00a2}");
        assert_eq!(fmt_money_ct(7.3), "7.3\u{00a2}");
        assert_eq!(fmt_money_ct(150.0), "$1.50");
        assert_eq!(fmt_money_ct(-150.0), "-$1.50");
        assert_eq!(fmt_money_ct(-7.3), "-7.3\u{00a2}");
        assert_eq!(fmt_euro(245.0), "$2.45");
        assert_eq!(fmt_dec(12.34, 2), "12.34");

        i18n::set_en(prev_en);
        i18n::set_usd(prev_usd);
    }

    #[test]
    fn duration_clock_and_date_formatting_respects_locale() {
        let _lock = i18n::test_locale_lock();
        let prev_en = i18n::is_en();

        assert_eq!(fmt_dur(0.0), "0 min");
        assert_eq!(fmt_dur(59.0), "0 min");
        assert_eq!(fmt_dur(60.0), "1 min");
        assert_eq!(fmt_dur(3600.0), "1:00 h");
        assert_eq!(fmt_dur(7500.0), "2:05 h");

        let d = NaiveDate::from_ymd_opt(2026, 12, 8).unwrap();
        let ts = Local
            .with_ymd_and_hms(2026, 12, 8, 9, 5, 0)
            .single()
            .unwrap()
            .timestamp_millis() as u64;
        assert_eq!(fmt_clock(ts), "09:05");
        assert_eq!(fmt_clock(u64::MAX), "--:--");

        i18n::set_en(false);
        assert_eq!(fmt_short_date(d), "08.12.");
        assert_eq!(fmt_day(ts), "Di 08.12.");

        i18n::set_en(true);
        assert_eq!(fmt_short_date(d), "Dec 08");
        assert_eq!(fmt_day(ts), "Tue Dec 08");

        i18n::set_en(prev_en);
    }

    #[test]
    fn binary_byte_volume_and_rate_formatting() {
        let _lock = i18n::test_locale_lock();
        let prev_en = i18n::is_en();

        let mib = 1_048_576.0;
        let gib = 1_073_741_824.0;

        i18n::set_en(false);
        assert_eq!(fmt_bytes(512 * 1024 * 1024), "512 MB");
        assert_eq!(fmt_bytes((2.5 * gib) as u64), "2,5 GB");
        assert_eq!(fmt_volume(0.0), "0 MB");
        assert_eq!(fmt_volume(512.0), "1 KB");
        assert_eq!(fmt_volume(2.5 * mib), "2,5 MB");
        assert_eq!(fmt_volume(25.0 * mib), "25 MB");
        assert_eq!(fmt_volume(10.0 * gib), "10,0 GB");
        assert_eq!(fmt_rate(512.0 * 1024.0), "512 KB/s");
        assert_eq!(fmt_rate(8.0 * mib), "8,0 MB/s");

        i18n::set_en(true);
        assert_eq!(fmt_volume(10.0 * gib), "10.0 GB");
        assert_eq!(fmt_rate(8.0 * mib), "8.0 MB/s");

        i18n::set_en(prev_en);
    }

    #[test]
    fn compact_taskbar_formatters_handle_boundaries_and_locales() {
        let _lock = i18n::test_locale_lock();
        let prev_en = i18n::is_en();
        let prev_usd = i18n::is_usd();

        i18n::set_en(false);
        i18n::set_usd(false);
        assert_eq!(fmt_rate_brief(0.0), ("0".into(), "K"));
        assert_eq!(fmt_rate_brief(511.0), ("0".into(), "K"));
        assert_eq!(fmt_rate_brief(512.0), ("1".into(), "K"));
        assert_eq!(fmt_rate_brief(185.0 * 1024.0), ("185".into(), "K"));
        assert_eq!(fmt_rate_brief(5.2 * 1_048_576.0), ("5,2".into(), "M"));
        assert_eq!(fmt_rate_brief(42.3 * 1_048_576.0), ("42".into(), "M"));
        assert_eq!(fmt_rate_brief(1.4 * 1_073_741_824.0), ("1,4".into(), "G"));
        assert_eq!(fmt_rate_brief(f64::NAN), ("0".into(), "K"));
        assert_eq!(fmt_rate_brief(-500.0), ("0".into(), "K"));

        assert_eq!(fmt_pct_bare(-5.0), "0");
        assert_eq!(fmt_pct_bare(28.6), "29");
        assert_eq!(fmt_pct_bare(140.0), "100");
        assert_eq!(fmt_pct_bare(f64::NAN), "0");

        assert_eq!(fmt_ct_h_brief(9.0), ("9,0".into(), "ct/h"));
        assert_eq!(fmt_ct_h_brief(125.0), ("1,25".into(), "\u{20ac}/h"));

        i18n::set_en(true);
        i18n::set_usd(true);
        assert_eq!(fmt_rate_brief(5.2 * 1_048_576.0), ("5.2".into(), "M"));
        assert_eq!(fmt_ct_h_brief(9.0), ("9.0".into(), "\u{00a2}/h"));
        assert_eq!(fmt_ct_h_brief(125.0), ("1.25".into(), "$/h"));

        i18n::set_en(prev_en);
        i18n::set_usd(prev_usd);
    }

    #[test]
    fn non_finite_inputs_never_emit_nan_or_inf() {
        let _lock = i18n::test_locale_lock();
        let prev_en = i18n::is_en();
        i18n::set_en(true);

        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -12.0] {
            let d = fmt_dur(bad);
            assert_eq!(d, "0 min", "fmt_dur({bad}) = {d}");
            let r = fmt_rate(bad);
            assert_eq!(r, "0 KB/s", "fmt_rate({bad}) = {r}");
            let vol = fmt_volume(bad);
            assert_eq!(vol, "0 MB", "fmt_volume({bad}) = {vol}");
        }
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let p = format_de_price(bad);
            assert_eq!(p, "0", "format_de_price({bad}) = {p}");
            let v = fmt_dec(bad, 1);
            assert_eq!(v, "0.0", "fmt_dec({bad}) = {v}");
            assert!(!v.contains("NaN") && !v.contains("inf"));
        }

        i18n::set_en(prev_en);
    }
}
