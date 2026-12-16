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

/// Localized display name for each of the 7 Nativ+ skins (normalizes legacy IDs automatically).
pub fn skin_label(id: &str) -> &'static str {
    match crate::theme::normalize_theme_id(id) {
        "instrument" => t("Obsidian Instrument (Dunkel)", "Obsidian Instrument (Dark)"),
        "instrument_light" => t("Obsidian Instrument (Hell)", "Obsidian Instrument (Light)"),
        "rail" => t("Silent Telemetry Rail (Dunkel)", "Silent Telemetry Rail (Dark)"),
        "rail_light" => t("Silent Telemetry Rail (Hell)", "Silent Telemetry Rail (Light)"),
        "cockpit" => t("Ultrawide Cockpit (Dunkel)", "Ultrawide Cockpit (Dark)"),
        "cockpit_light" => t("Ultrawide Cockpit (Hell)", "Ultrawide Cockpit (Light)"),
        "label" => t("Energielabel (EU A\u{2013}G)", "Energy label (EU A\u{2013}G)"),
        _ => t("Obsidian Instrument (Dunkel)", "Obsidian Instrument (Dark)"),
    }
}

/// Short localized layout & window-size description for the active skin.
pub fn skin_subtitle(id: &str) -> &'static str {
    match crate::theme::skin_layout(id) {
        crate::theme::SkinLayout::Instrument => t(
            "460 \u{00d7} 720 \u{00b7} Hochkant mit Karten, Balken & Mikro-Icons",
            "460 \u{00d7} 720 \u{00b7} Vertical cards, bars & micro-icons",
        ),
        crate::theme::SkinLayout::Rail => t(
            "490 \u{00d7} 650 \u{00b7} Ruhige Fl\u{00e4}che, Haarlinien & Tastatur-Dock 1\u{2013}4",
            "490 \u{00d7} 650 \u{00b7} Quiet surface, hairlines & keyboard dock 1\u{2013}4",
        ),
        crate::theme::SkinLayout::Cockpit => t(
            "730 \u{00d7} 520 \u{00b7} 2-Spalten-Ultrawide mit Live-Sparkline",
            "730 \u{00d7} 520 \u{00b7} 2-column ultrawide with live sparkline",
        ),
        crate::theme::SkinLayout::Label => t(
            "460 \u{00d7} 740 \u{00b7} Klassisches EU-Energielabel A\u{2013}G",
            "460 \u{00d7} 740 \u{00b7} Classic EU energy label A\u{2013}G",
        ),
    }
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
            assert_eq!(crate::theme::THEMES.len(), 7);
            let mut seen = std::collections::HashSet::new();
            for &id in crate::theme::THEMES {
                let lbl = crate::theme::theme_label(id);
                assert!(!lbl.trim().is_empty(), "empty theme label for {id} (en={en})");
                assert_eq!(lbl, skin_label(id));
                assert!(seen.insert(lbl), "duplicate theme label '{lbl}' (en={en})");
                assert!(
                    !skin_subtitle(id).trim().is_empty(),
                    "empty skin subtitle for {id} (en={en})"
                );
            }
            // Legacy IDs and unknown names normalize cleanly into canonical skin labels.
            assert_eq!(skin_label("brand"), skin_label("instrument"));
            assert_eq!(skin_label("brand_light"), skin_label("instrument_light"));
            assert_eq!(skin_label("label"), crate::theme::theme_label("label"));
            assert_eq!(skin_label("graphite"), skin_label("instrument"));
            assert_eq!(skin_label("paper"), skin_label("instrument"));
            assert_eq!(skin_label("unknown_theme"), skin_label("instrument"));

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
