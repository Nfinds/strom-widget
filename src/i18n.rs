//! Tiny runtime language switch (German / English) without external crates.

use std::sync::atomic::{AtomicBool, Ordering};

static EN: AtomicBool = AtomicBool::new(false);
static USD: AtomicBool = AtomicBool::new(false);

pub fn set_en(en: bool) {
    EN.store(en, Ordering::Relaxed);
}

pub fn is_en() -> bool {
    EN.load(Ordering::Relaxed)
}

/// Pick the German or the English text for a fixed string.
pub fn t(de: &'static str, en: &'static str) -> &'static str {
    if is_en() {
        en
    } else {
        de
    }
}

/// Decimal separator for the current language.
pub fn dec() -> &'static str {
    if is_en() {
        "."
    } else {
        ","
    }
}

/// Like `format!`, with a German and an English template (same arguments, same order).
macro_rules! tr {
    ($de:literal, $en:literal $(, $arg:expr)* $(,)?) => {
        if $crate::i18n::is_en() {
            format!($en $(, $arg)*)
        } else {
            format!($de $(, $arg)*)
        }
    };
}

/// Default language: German if the Windows display language is German, otherwise English.
pub fn system_default_lang() -> &'static str {
    use windows::Win32::Globalization::GetUserDefaultUILanguage;
    // Primary language id 0x07 = German (de-DE, de-AT, de-CH, ...).
    let langid = unsafe { GetUserDefaultUILanguage() };
    if langid & 0x3ff == 0x07 {
        "de"
    } else {
        "en"
    }
}

pub fn set_usd(usd: bool) {
    USD.store(usd, Ordering::Relaxed);
}

pub fn is_usd() -> bool {
    USD.load(Ordering::Relaxed)
}

/// Cent unit of the current currency: "ct" (euro) or "\u{00a2}" (dollar).
pub fn cent_unit() -> &'static str {
    if is_usd() {
        "\u{00a2}"
    } else {
        "ct"
    }
}

/// A money amount given in cents, e.g. "1,23 \u{20ac}", "-1,23 \u{20ac}", "$1.23", or "-$1.23".
pub fn money(ct: f64) -> String {
    let ct = if ct.is_finite() { ct } else { 0.0 };
    let neg = ct < 0.0 && (ct / 100.0).abs() >= 0.005;
    let sign = if neg { "-" } else { "" };
    let v = format!("{:.2}", ct.abs() / 100.0).replace('.', dec());
    if is_usd() {
        format!("{sign}${v}")
    } else {
        format!("{sign}{v} \u{20ac}")
    }
}

/// Default currency: US dollar if the Windows region is the United States, otherwise euro.
pub fn system_default_currency() -> &'static str {
    use windows::Win32::Globalization::GetUserDefaultLocaleName;
    let mut buf = [0u16; 85];
    let n = unsafe { GetUserDefaultLocaleName(&mut buf) };
    if n > 0 {
        let len = (n.max(0) as usize).min(buf.len()).saturating_sub(1);
        let name = String::from_utf16_lossy(&buf[..len]).to_uppercase();
        if name.ends_with("-US") {
            return "USD";
        }
    }
    "EUR"
}

#[cfg(test)]
static LOCALE_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Serializes unit tests that mutate global `EN`/`USD` flags so parallel `cargo test` runs never race.
#[cfg(test)]
pub(crate) fn test_locale_lock() -> std::sync::MutexGuard<'static, ()> {
    LOCALE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn t_dec_cent_unit_and_money_switch_cleanly_between_locales() {
        let _lock = test_locale_lock();
        let prev_en = is_en();
        let prev_usd = is_usd();

        set_en(false);
        set_usd(false);
        assert_eq!(t("Jetzt", "Now"), "Jetzt");
        assert_eq!(tr!("{} W", "{} W", 120), "120 W");
        assert_eq!(dec(), ",");
        assert_eq!(cent_unit(), "ct");
        assert_eq!(money(123.0), "1,23 \u{20ac}");
        assert_eq!(money(-123.0), "-1,23 \u{20ac}");

        set_en(true);
        set_usd(true);
        assert_eq!(t("Jetzt", "Now"), "Now");
        assert_eq!(dec(), ".");
        assert_eq!(cent_unit(), "\u{00a2}");
        assert_eq!(money(123.0), "$1.23");
        assert_eq!(money(-123.0), "-$1.23");

        set_en(true);
        set_usd(false);
        assert_eq!(money(123.0), "1.23 \u{20ac}");

        set_en(prev_en);
        set_usd(prev_usd);
    }

    #[test]
    fn all_themes_and_session_reasons_have_non_empty_de_and_en_translations() {
        let _lock = test_locale_lock();
        let prev_en = is_en();

        let reasons = [
            "Gute Nacht",
            "Good night",
            "Widget beendet",
            "widget closed",
            "Energiesparmodus",
            "sleep",
            "PC heruntergefahren oder neu gestartet",
            "PC shut down or restarted",
            "abgemeldet",
            "signed out",
            "unerwartet beendet (Strom weg oder Absturz)",
            "ended unexpectedly (power loss or crash)",
            "l\u{00e4}uft",
            "running",
        ];

        for en in [false, true] {
            set_en(en);
            for &id in crate::theme::THEMES {
                let lbl = crate::theme::theme_label(id);
                assert!(!lbl.trim().is_empty(), "empty theme label for {id} (en={en})");
            }
            assert!(!crate::theme::theme_label("unknown_theme").is_empty());

            for r in reasons {
                let loc = crate::session::localize_reason(r);
                assert!(!loc.trim().is_empty(), "empty localized reason for {r} (en={en})");
            }
            assert_eq!(crate::session::localize_reason("Custom reason"), "Custom reason");
        }

        set_en(prev_en);
    }

    #[test]
    fn system_default_helpers_return_supported_codes() {
        let lang = system_default_lang();
        assert!(lang == "de" || lang == "en", "unexpected lang: {lang}");
        let cur = system_default_currency();
        assert!(cur == "EUR" || cur == "USD", "unexpected currency: {cur}");
    }
}
