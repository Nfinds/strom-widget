//! Number, money, time and size formatting for the labels.

use crate::i18n;

// =============================================================================
// GERMAN NUMBER & TIME FORMATTERS (Pure Unicode Escapes)
// =============================================================================
pub(crate) fn format_de_price(v: f64) -> String {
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
    let m = (secs / 60.0).floor() as u64;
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
    if b >= 1_048_576.0 {
        format!("{:.1} MB/s", b / 1_048_576.0).replace('.', crate::i18n::dec())
    } else {
        format!("{:.0} KB/s", b / 1024.0)
    }
}

pub(crate) fn fmt_rate_short(b: f64) -> String {
    if b >= 1_048_576.0 {
        format!("{:.1}M", b / 1_048_576.0).replace('.', crate::i18n::dec())
    } else {
        format!("{:.0}K", b / 1024.0)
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
        assert_eq!(fmt_rate_short(512.0 * 1024.0), "512K");
        assert_eq!(fmt_rate_short(8.0 * mib), "8,0M");

        i18n::set_en(true);
        assert_eq!(fmt_volume(10.0 * gib), "10.0 GB");
        assert_eq!(fmt_rate(8.0 * mib), "8.0 MB/s");
        assert_eq!(fmt_rate_short(8.0 * mib), "8.0M");

        i18n::set_en(prev_en);
    }
}
