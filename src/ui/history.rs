//! History tab: cached day / week / month / year period views, budget alert pills (80% / 100%),
//! cached 28x24 weekday-hour heatmap, RFC 4180 CSV + JSON exports, and localized session history.

use crate::daybook::{self, days_in_month, month_before, month_start, DayStats};
use crate::format::{fmt_clock, fmt_day, fmt_dec, fmt_dur, fmt_euro, fmt_short_date};
use crate::i18n::{self, t};
use crate::power::class_of;
use crate::session::{localize_reason, SessionSummary};
use crate::theme::{
    card, class_bg_color, draw_class_arrow, draw_status_badge, font_semi, font_ui, kpi,
    section_title, skin_layout, SkinLayout, StatusIcon, ThemePalette, RADIUS_CARD, RADIUS_CONTROL,
    TYPE_MD, TYPE_SM, TYPE_XS,
};
use crate::ui::bars::{bar_chart, heatmap, segmented, Bar};
use crate::ui::{flat_action_button, two_columns};
use crate::{ActiveTab, HistCacheKey, HistPeriod, StromWidgetApp};
use chrono::{Datelike, Duration as Days, Local, NaiveDate, Timelike};
use eframe::egui::{
    self, Align, Color32, CursorIcon, Layout, Pos2, Rect, RichText, Rounding, Sense, Stroke, Vec2,
};
use std::path::PathBuf;

/// Short money for chart axes: cents below one unit, whole units above.
pub(crate) fn short_money(ct: f64) -> String {
    let usd = i18n::is_usd();
    if ct < 100.0 {
        if usd {
            format!("{:.0}\u{00a2}", ct)
        } else {
            format!("{:.0} ct", ct)
        }
    } else {
        let v = ct / 100.0;
        let num = if v < 10.0 {
            fmt_dec(v, 1)
        } else {
            format!("{:.0}", v)
        };
        if usd {
            format!("${}", num)
        } else {
            format!("{} \u{20ac}", num)
        }
    }
}

pub(crate) fn fmt_kwh(wh: f64) -> String {
    format!("{} kWh", fmt_dec(wh / 1000.0, 1))
}

/// RFC 4180 CSV field escaping with spreadsheet formula-injection protection:
/// - Neutralizes leading formula triggers (`=`, `+`, `-`, `@`, `\t`, `\r`) with a leading `'`.
/// - Quotes fields containing the delimiter, quotes, CR, or LF, doubling internal quotes.
pub(crate) fn csv_escape(field: &str, delim: char) -> String {
    let safe = match field.chars().next() {
        Some('=' | '+' | '-' | '@' | '\t' | '\r') => format!("'{}", field),
        _ => field.to_string(),
    };
    if safe.contains(delim)
        || safe.contains('"')
        || safe.contains('\n')
        || safe.contains('\r')
    {
        format!("\"{}\"", safe.replace('"', "\"\""))
    } else {
        safe
    }
}

/// Builds the RFC 4180 CSV string for all recorded days (without BOM; caller prepends BOM).
pub(crate) fn build_csv_export(days: &crate::daybook::DayBook, currency: &str, en: bool) -> String {
    let delim = if en { ',' } else { ';' };
    let dec = if en { "." } else { "," };
    let num = |v: f64, p: usize| format!("{:.*}", p, v).replace('.', dec);
    let headers = if en {
        [
            "Date",
            "kWh",
            "Cost",
            "Currency",
            "Running h",
            "Average W",
            "Peak W",
            "Download GB",
            "Upload GB",
        ]
    } else {
        [
            "Datum",
            "kWh",
            "Kosten",
            "W\u{00e4}hrung",
            "Laufzeit h",
            "Durchschnitt W",
            "Spitze W",
            "Download GB",
            "Upload GB",
        ]
    };
    let sep = delim.to_string();
    let mut out = headers
        .iter()
        .map(|h| csv_escape(h, delim))
        .collect::<Vec<_>>()
        .join(&sep);
    out.push_str("\r\n");

    for (day, s) in days.all() {
        let fields = [
            day.to_string(),
            num(s.wh / 1000.0, 3),
            num(s.cost / 100.0, 2),
            currency.to_string(),
            num(s.on_s / 3600.0, 2),
            num(s.avg_w(), 0),
            num(s.peak_w, 0),
            num(s.rx / 1_073_741_824.0, 3),
            num(s.tx / 1_073_741_824.0, 3),
        ];
        let row = fields
            .iter()
            .map(|f| csv_escape(f, delim))
            .collect::<Vec<_>>()
            .join(&sep);
        out.push_str(&row);
        out.push_str("\r\n");
    }
    out
}

/// Builds the structured JSON export payload for daily totals and completed sessions.
pub(crate) fn build_json_export(
    days: &crate::daybook::DayBook,
    sessions: &[SessionSummary],
    currency: &str,
    price_ct: f64,
) -> serde_json::Value {
    let days_json: Vec<serde_json::Value> = days
        .all()
        .map(|(day, s)| {
            serde_json::json!({
                "date": day.to_string(),
                "kwh": (s.wh / 1000.0 * 1000.0).round() / 1000.0,
                "cost": (s.cost / 100.0 * 100.0).round() / 100.0,
                "runningHours": (s.on_s / 3600.0 * 100.0).round() / 100.0,
                "avgW": s.avg_w().round(),
                "peakW": s.peak_w.round(),
                "downloadBytes": s.rx.round(),
                "uploadBytes": s.tx.round(),
            })
        })
        .collect();
    serde_json::json!({
        "exportedAt": chrono::Utc::now().to_rfc3339(),
        "currency": currency,
        "priceCtPerKwh": price_ct,
        "days": days_json,
        "sessions": sessions,
    })
}

/// "+8 %" / "−5 %" of `now` against `before`, using theme-verified semantic colors.
fn delta(now: f64, before: f64, pal: &ThemePalette) -> Option<(String, Color32)> {
    if before <= 0.0 {
        return None;
    }
    let pct = (now - before) / before * 100.0;
    let sign = if pct >= 0.0 { "+" } else { "\u{2212}" };
    let col = if pct > 3.0 { pal.warn } else { pal.ok };
    Some((format!("{}{:.0} %", sign, pct.abs()), col))
}

fn weekday_short(d: NaiveDate) -> &'static str {
    const DE: [&str; 7] = ["Mo", "Di", "Mi", "Do", "Fr", "Sa", "So"];
    const EN: [&str; 7] = ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"];
    let i = d.weekday().num_days_from_monday() as usize;
    if i18n::is_en() { EN[i] } else { DE[i] }
}

fn month_name(m: u32) -> &'static str {
    const DE: [&str; 12] = [
        "Januar",
        "Februar",
        "M\u{00e4}rz",
        "April",
        "Mai",
        "Juni",
        "Juli",
        "August",
        "September",
        "Oktober",
        "November",
        "Dezember",
    ];
    const EN: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    let i = (m.clamp(1, 12) - 1) as usize;
    if i18n::is_en() { EN[i] } else { DE[i] }
}

fn month_short(m: u32) -> &'static str {
    const DE: [&str; 12] = [
        "Jan", "Feb", "M\u{00e4}r", "Apr", "Mai", "Jun", "Jul", "Aug", "Sep", "Okt", "Nov", "Dez",
    ];
    const EN: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let i = (m.clamp(1, 12) - 1) as usize;
    if i18n::is_en() { EN[i] } else { DE[i] }
}

fn day_tip(d: NaiveDate, s: &DayStats) -> String {
    format!(
        "{} {} \u{00b7} {} \u{00b7} {}",
        weekday_short(d),
        fmt_short_date(d),
        fmt_kwh(s.wh),
        fmt_euro(s.cost)
    )
}

/// Cached period view for the History tab (rebuilt only when period, daybook generation,
/// locale, theme, or date/hour changes).
pub(crate) struct PeriodView {
    label: String,
    kpis: [(String, String, String, Option<Color32>); 3],
    bars: Vec<Bar>,
    avg: Option<f64>,
}

/// Resolves the export folder (`%USERPROFILE%\Downloads` if available, else `%APPDATA%\Strom-Widget\exports`).
fn export_directory() -> Result<PathBuf, String> {
    if let Ok(profile) = std::env::var("USERPROFILE") {
        let dl = PathBuf::from(profile).join("Downloads");
        if dl.is_dir() {
            return Ok(dl);
        }
    }
    let dir = crate::power::Settings::app_data_dir().join("exports");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

/// Renders a calm Direct2D card in Instrument/Cockpit/Label, or a borderless
/// hairline-separated section in `Rail`.
fn history_section(
    ui: &mut egui::Ui,
    pal: &ThemePalette,
    rail: bool,
    top_rule: bool,
    pad: Vec2,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    if rail {
        if top_rule {
            let (hr, _) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
            ui.painter().line_segment(
                [hr.left_center(), hr.right_center()],
                Stroke::new(1.0_f32, pal.rule),
            );
            ui.add_space(10.0);
        }
        add_contents(ui);
    } else {
        card(ui, pal, RADIUS_CARD, pad, add_contents);
    }
}

impl StromWidgetApp {
    pub(crate) fn render_tab_sessions(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) {
        let now = Local::now();
        let today = now.date_naive();
        let now_h = now.hour();
        let layout = skin_layout(&self.settings.theme);
        let wide = layout == SkinLayout::Horizon;
        let rail = false;

        // Ensure cached PeriodView is up-to-date before rendering either layout.
        self.ensure_period_cache(today, now_h, pal);

        if wide {
            // Cockpit 2-column History: Left = Period summary + chart + 4-week heatmap,
            // Right = Monthly budget + Sessions list with CSV/JSON exports.
            two_columns(ui, 0.54, 12.0, |left, right| {
                self.render_period_card(left, pal, false, today, now_h, 96.0);
                left.add_space(10.0);
                self.render_heatmap_card(left, pal, false, today);
                self.render_budget_card(right, pal, false, today);
                right.add_space(10.0);
                self.render_sessions_card(right, pal, false);
            });
        } else {
            self.render_period_card(ui, pal, rail, today, now_h, 114.0);
            ui.add_space(12.0);
            self.render_budget_card(ui, pal, rail, today);
            ui.add_space(12.0);
            self.render_heatmap_card(ui, pal, rail, today);
            ui.add_space(12.0);
            self.render_sessions_card(ui, pal, rail);
        }
    }

    fn ensure_period_cache(&mut self, today: NaiveDate, now_h: u32, pal: &ThemePalette) {
        let daybook_gen = {
            let mgr = self.session_mgr.lock().unwrap_or_else(|e| e.into_inner());
            mgr.days.generation()
        };
        let cache_key = HistCacheKey {
            period: self.hist_period,
            daybook_gen,
            lang: self.settings.lang.clone(),
            currency: self.settings.currency.clone(),
            price_ct_x100: (self.settings.price_ct * 100.0).round() as i64,
            theme: self.settings.theme.clone(),
            today,
            hour: if self.hist_period == HistPeriod::Day {
                now_h
            } else {
                0
            },
        };
        if self.hist_cache_key.as_ref() != Some(&cache_key) || self.hist_period_cache.is_none() {
            self.hist_period_cache = Some(self.build_period_view(today, now_h as usize, pal));
            self.hist_cache_key = Some(cache_key);
        }
    }

    fn render_period_card(
        &mut self,
        ui: &mut egui::Ui,
        pal: &ThemePalette,
        rail: bool,
        today: NaiveDate,
        now_h: u32,
        bar_h: f32,
    ) {
        let mut switched_period: Option<HistPeriod> = None;
        history_section(ui, pal, rail, false, Vec2::new(12.0, 10.0), |ui| {
            let (row, _) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), 24.0), Sense::hover());
            let periods = [
                HistPeriod::Day,
                HistPeriod::Week,
                HistPeriod::Month,
                HistPeriod::Year,
            ];
            let sel = periods
                .iter()
                .position(|p| *p == self.hist_period)
                .unwrap_or(2);
            if let Some(i) = segmented(
                ui,
                pal,
                row,
                "hist_period",
                &[
                    t("Tag", "Day"),
                    t("Woche", "Week"),
                    t("Monat", "Month"),
                    t("Jahr", "Year"),
                ],
                sel,
            ) {
                switched_period = Some(periods[i]);
            }

            if let Some(ref view) = self.hist_period_cache {
                let period_labels = [
                    t("Tag", "Day"),
                    t("Woche", "Week"),
                    t("Monat", "Month"),
                    t("Jahr", "Year"),
                ];
                let seg_est_w: f32 = period_labels
                    .iter()
                    .map(|l| {
                        ui.painter()
                            .layout_no_wrap((*l).to_string(), font_semi(TYPE_SM), pal.ink)
                            .size()
                            .x
                            + 16.0
                    })
                    .sum::<f32>()
                    + 12.0;
                let title_clip = Rect::from_min_max(
                    row.min,
                    Pos2::new((row.right() - seg_est_w - 8.0).max(row.left() + 60.0), row.bottom()),
                );
                ui.painter().with_clip_rect(title_clip).text(
                    Pos2::new(row.left(), row.center().y),
                    egui::Align2::LEFT_CENTER,
                    &view.label,
                    font_semi(TYPE_MD),
                    pal.ink,
                );
                ui.add_space(10.0);

                ui.columns(3, |cols| {
                    for (i, (l, v, s, c)) in view.kpis.iter().enumerate() {
                        kpi(&mut cols[i], pal, l, v, s, *c);
                    }
                });
                ui.add_space(10.0);
                bar_chart(ui, pal, &view.bars, view.avg, bar_h, pal.action, &short_money);
            }
        });
        if let Some(next_p) = switched_period {
            self.hist_period = next_p;
            self.ensure_period_cache(today, now_h, pal);
        }
    }

    fn render_budget_card(
        &mut self,
        ui: &mut egui::Ui,
        pal: &ThemePalette,
        rail: bool,
        today: NaiveDate,
    ) {
        history_section(ui, pal, rail, true, Vec2::new(12.0, 10.0), |ui| {
            self.render_budget(ui, pal, today);
        });
    }

    fn render_heatmap_card(
        &mut self,
        ui: &mut egui::Ui,
        pal: &ThemePalette,
        rail: bool,
        today: NaiveDate,
    ) {
        history_section(ui, pal, rail, true, Vec2::new(12.0, 10.0), |ui| {
            self.render_heatmap(ui, pal, today);
        });
    }

    fn render_sessions_card(&mut self, ui: &mut egui::Ui, pal: &ThemePalette, rail: bool) {
        history_section(ui, pal, rail, true, Vec2::new(12.0, 10.0), |ui| {
            self.render_session_list(ui, pal);
        });
    }

    fn build_period_view(&self, today: NaiveDate, now_h: usize, pal: &ThemePalette) -> PeriodView {
        let mgr = self.session_mgr.lock().unwrap_or_else(|e| e.into_inner());
        let book = &mgr.days;
        let empty = DayStats::default();
        match self.hist_period {
            HistPeriod::Day => {
                let d = book.day(today).unwrap_or(&empty);
                let ct_per_wh = if d.wh > 0.0 {
                    d.cost / d.wh
                } else {
                    self.settings.price_ct / 1000.0
                };
                let bars = (0..24)
                    .map(|h| Bar {
                        value: d.hours[h] * ct_per_wh,
                        label: if h.is_multiple_of(6) {
                            format!("{:02}", h)
                        } else {
                            String::new()
                        },
                        tip: format!(
                            "{:02}:00 \u{00b7} {:.0} Wh \u{00b7} {}",
                            h,
                            d.hours[h],
                            fmt_euro(d.hours[h] * ct_per_wh)
                        ),
                        current: h == now_h,
                        future: h > now_h,
                    })
                    .collect();
                let y = book.day(today - Days::days(1)).unwrap_or(&empty);
                PeriodView {
                    label: tr!(
                        "Heute, {}",
                        "Today, {}",
                        fmt_day(Local::now().timestamp_millis() as u64)
                    ),
                    kpis: [
                        (t("Heute", "Today").into(), fmt_euro(d.cost), fmt_kwh(d.wh), None),
                        (
                            t("Laufzeit", "Running").into(),
                            fmt_dur(d.on_s),
                            tr!("\u{00d8} {:.0} W", "avg {:.0} W", d.avg_w()),
                            None,
                        ),
                        (t("Gestern", "Yesterday").into(), fmt_euro(y.cost), fmt_kwh(y.wh), None),
                    ],
                    bars,
                    avg: Some(d.cost / (now_h + 1) as f64),
                }
            }
            HistPeriod::Week => {
                let from = today - Days::days(6);
                let bars: Vec<Bar> = (0..7)
                    .map(|i| {
                        let day = from + Days::days(i);
                        let s = book.day(day).unwrap_or(&empty);
                        Bar {
                            value: s.cost,
                            label: weekday_short(day).into(),
                            tip: day_tip(day, s),
                            current: day == today,
                            future: false,
                        }
                    })
                    .collect();
                let week = book.total(from, today);
                let prev = book.total(from - Days::days(7), from - Days::days(1));
                let (d_txt, d_col) = delta(week.cost, prev.cost, pal)
                    .map(|(s, c)| (s, Some(c)))
                    .unwrap_or_default();
                PeriodView {
                    label: format!(
                        "{} \u{2013} {}",
                        fmt_short_date(from),
                        fmt_short_date(today)
                    ),
                    kpis: [
                        (t("7 Tage", "7 days").into(), fmt_euro(week.cost), fmt_kwh(week.wh), None),
                        (
                            t("\u{00d8} pro Tag", "Avg per day").into(),
                            fmt_euro(week.cost / 7.0),
                            tr!("\u{00d8} {:.0} W", "avg {:.0} W", week.avg_w()),
                            None,
                        ),
                        (
                            t("Vorwoche", "Week before").into(),
                            fmt_euro(prev.cost),
                            d_txt,
                            d_col,
                        ),
                    ],
                    bars,
                    avg: Some(week.cost / 7.0),
                }
            }
            HistPeriod::Month => {
                let first = month_start(today);
                let dim = days_in_month(today);
                let bars: Vec<Bar> = (1..=dim)
                    .filter_map(|n| first.with_day(n))
                    .map(|day| {
                        let s = book.day(day).unwrap_or(&empty);
                        Bar {
                            value: s.cost,
                            label: if day.day() == 1 || day.day().is_multiple_of(5) {
                                day.day().to_string()
                            } else {
                                String::new()
                            },
                            tip: day_tip(day, s),
                            current: day == today,
                            future: day > today,
                        }
                    })
                    .collect();
                let so_far = book.total(first, today);
                let elapsed = today.day() as f64;
                let prev_first = month_start(month_before(today));
                let prev = book.total(prev_first, first - Days::days(1));
                let projection = daybook::month_projection(book, today);
                let vs = match delta(projection, prev.cost, pal) {
                    Some((d, c)) => (
                        tr!(
                            "{}: {} \u{00b7} {}",
                            "{}: {} \u{00b7} {}",
                            t("Vormonat", "Last month"),
                            fmt_euro(prev.cost),
                            d
                        ),
                        Some(c),
                    ),
                    None => (t("bis Monatsende", "by month end").to_string(), None),
                };
                PeriodView {
                    label: format!("{} {}", month_name(today.month()), today.year()),
                    kpis: [
                        (
                            t("\u{00d8} pro Tag", "Avg per day").into(),
                            fmt_euro(so_far.cost / elapsed),
                            tr!(
                                "{} \u{00b7} \u{00d8} {:.0} W",
                                "{} \u{00b7} avg {:.0} W",
                                fmt_kwh(so_far.wh / elapsed),
                                so_far.avg_w()
                            ),
                            None,
                        ),
                        (
                            t("Monat bisher", "Month so far").into(),
                            fmt_euro(so_far.cost),
                            fmt_kwh(so_far.wh),
                            None,
                        ),
                        (
                            t("Hochrechnung", "Projection").into(),
                            fmt_euro(projection),
                            vs.0,
                            vs.1,
                        ),
                    ],
                    bars,
                    avg: Some(so_far.cost / elapsed),
                }
            }
            HistPeriod::Year => {
                let year = today.year();
                let bars: Vec<Bar> = (1..=12u32)
                    .filter_map(|m| NaiveDate::from_ymd_opt(year, m, 1))
                    .map(|first| {
                        let last = first + Days::days(days_in_month(first) as i64 - 1);
                        let s = book.total(first, last);
                        Bar {
                            value: s.cost,
                            label: month_short(first.month()).to_string(),
                            tip: format!(
                                "{} \u{00b7} {} \u{00b7} {}",
                                month_name(first.month()),
                                fmt_kwh(s.wh),
                                fmt_euro(s.cost)
                            ),
                            current: first.month() == today.month(),
                            future: first.month() > today.month(),
                        }
                    })
                    .collect();
                let jan1 = NaiveDate::from_ymd_opt(year, 1, 1).unwrap_or(today);
                let so_far = book.total(jan1, today);
                let start = book.first_day(jan1, today).unwrap_or(today);
                let months = ((today - start).num_days() + 1) as f64 / 30.44;
                let per_month = so_far.cost / months.max(0.03);
                let dec31 = NaiveDate::from_ymd_opt(year, 12, 31).unwrap_or(today);
                let year_projection =
                    so_far.cost + per_month * (dec31 - today).num_days() as f64 / 30.44;
                let prev_year = NaiveDate::from_ymd_opt(year - 1, 1, 1)
                    .zip(NaiveDate::from_ymd_opt(year - 1, 12, 31))
                    .map(|(a, b)| book.total(a, b).cost)
                    .unwrap_or(0.0);
                let vs = match delta(year_projection, prev_year, pal) {
                    Some((d, c)) => (
                        tr!("{}: {} \u{00b7} {}", "{}: {} \u{00b7} {}", year - 1, fmt_euro(prev_year), d),
                        Some(c),
                    ),
                    None => (t("bis Jahresende", "by year end").to_string(), None),
                };
                PeriodView {
                    label: year.to_string(),
                    kpis: [
                        (
                            t("Jahr bisher", "Year so far").into(),
                            fmt_euro(so_far.cost),
                            fmt_kwh(so_far.wh),
                            None,
                        ),
                        (
                            t("\u{00d8} pro Monat", "Avg per month").into(),
                            fmt_euro(per_month),
                            fmt_kwh(so_far.wh / months.max(0.03)),
                            None,
                        ),
                        (
                            t("Hochrechnung", "Projection").into(),
                            fmt_euro(year_projection),
                            vs.0,
                            vs.1,
                        ),
                    ],
                    bars,
                    avg: Some(per_month),
                }
            }
        }
    }

    /// Budget bar with proactive alert pill (amber >= 80%, red >= 100% actual or projected).
    fn render_budget(&mut self, ui: &mut egui::Ui, pal: &ThemePalette, today: NaiveDate) {
        if self.settings.monthly_budget <= 0.0 {
            let link = section_title(
                ui,
                pal,
                t("Monatsbudget", "Monthly budget"),
                t("festlegen", "set one"),
            );
            if link.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                self.switch_tab(ActiveTab::Settings);
            }
            return;
        }
        let budget_ct = self.settings.monthly_budget * 100.0;
        let (spent, projection) = {
            let mgr = self.session_mgr.lock().unwrap_or_else(|e| e.into_inner());
            (
                mgr.days.total(month_start(today), today).cost,
                daybook::month_projection(&mgr.days, today),
            )
        };
        let share = (spent / budget_ct) as f32;
        let proj_share = (projection / budget_ct) as f32;
        let peak_share = share.max(proj_share);

        let (badge_col, badge_ic) = if peak_share >= 1.0 {
            (pal.danger, StatusIcon::WarnTriangle)
        } else if peak_share >= 0.80 {
            (pal.warn, StatusIcon::WarnTriangle)
        } else {
            (pal.ok, StatusIcon::Check)
        };
        let soft = if pal.is_light { 0.11 } else { 0.14 };
        let line = if pal.is_light { 0.30 } else { 0.34 };

        ui.horizontal(|ui| {
            ui.label(
                RichText::new(tr!(
                    "Monatsbudget \u{00b7} {}",
                    "Monthly budget \u{00b7} {}",
                    fmt_euro(budget_ct)
                ))
                .font(font_semi(TYPE_MD))
                .color(pal.ink),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                draw_status_badge(
                    ui,
                    badge_ic,
                    &format!("{} \u{00b7} {:.0} %", fmt_euro(spent), share * 100.0),
                    badge_col,
                    badge_col.gamma_multiply(soft),
                    badge_col.gamma_multiply(line),
                );
            });
        });
        ui.add_space(7.0);

        let col = if peak_share >= 1.0 {
            pal.danger
        } else if peak_share >= 0.80 {
            pal.warn
        } else {
            pal.action_solid
        };
        let (bar, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 4.0), Sense::hover());
        crate::ui::draw_meter_bar(ui.painter(), bar, share.min(1.0), col, pal.input_ground);
        ui.add_space(5.0);
        let msg = if spent >= budget_ct {
            tr!(
                "Budget um {} \u{00fc}berschritten.",
                "Budget exceeded by {}.",
                fmt_euro(spent - budget_ct)
            )
        } else if projection >= budget_ct {
            tr!(
                "Bei diesem Tempo landest du bei {}, {} \u{00fc}ber dem Budget.",
                "At this pace you end at {}, {} over budget.",
                fmt_euro(projection),
                fmt_euro(projection - budget_ct)
            )
        } else if peak_share >= 0.80 {
            tr!(
                "Bei diesem Tempo landest du bei {} ({:.0} % des Budgets).",
                "At this pace you end at {} ({:.0}% of budget).",
                fmt_euro(projection),
                proj_share * 100.0
            )
        } else {
            tr!(
                "Bei diesem Tempo landest du bei {}, unter dem Budget.",
                "At this pace you end at {}, under budget.",
                fmt_euro(projection)
            )
        };
        ui.label(
            RichText::new(msg)
                .font(font_ui(TYPE_SM))
                .color(pal.ink_muted),
        );
    }

    /// Cached 28x24 weekday-hour heatmap (recomputed only when DayBook generation or date changes).
    fn render_heatmap(&mut self, ui: &mut egui::Ui, pal: &ThemePalette, today: NaiveDate) {
        let mgr_arc = std::sync::Arc::clone(&self.session_mgr);
        let daybook_gen = mgr_arc
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .days
            .generation();
        let key = (daybook_gen, today);
        if self.heatmap_cache_key != Some(key) || self.heatmap_cache.is_none() {
            let mut sums = [[0.0_f64; 24]; 7];
            let mut counts = [0u32; 7];
            {
                let mgr = mgr_arc.lock().unwrap_or_else(|e| e.into_inner());
                for (day, s) in mgr.days.range(today - Days::days(27), today) {
                    if s.on_s <= 0.0 {
                        continue;
                    }
                    let wd = day.weekday().num_days_from_monday() as usize;
                    counts[wd] += 1;
                    for (sum, wh) in sums[wd].iter_mut().zip(s.hours.iter()) {
                        *sum += wh;
                    }
                }
            }
            if counts.iter().all(|c| *c == 0) {
                self.heatmap_cache_key = Some(key);
                self.heatmap_cache = None;
                return;
            }
            let mut cells = [[0.0_f64; 24]; 7];
            for ((cell_row, sum_row), n) in cells.iter_mut().zip(sums.iter()).zip(counts) {
                if n > 0 {
                    for (c, s) in cell_row.iter_mut().zip(sum_row) {
                        *c = s / n as f64;
                    }
                }
            }
            self.heatmap_cache_key = Some(key);
            self.heatmap_cache = Some(cells);
        }

        let Some(cells) = self.heatmap_cache else {
            return;
        };
        section_title(
            ui,
            pal,
            t("Wann der PC Strom zieht", "When the PC draws power"),
            t("\u{00d8} W je Stunde, 4 Wochen", "avg W per hour, 4 weeks"),
        );
        let names = if i18n::is_en() {
            ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"]
        } else {
            ["Mo", "Di", "Mi", "Do", "Fr", "Sa", "So"]
        };
        heatmap(ui, pal, &cells, &names, pal.action);
    }

    fn render_session_list(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) {
        let total = {
            let mgr = self.session_mgr.lock().unwrap_or_else(|e| e.into_inner());
            mgr.session_count()
        };
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(tr!("Sessions ({})", "Sessions ({})", total))
                    .font(font_semi(TYPE_MD))
                    .color(pal.ink_muted),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                if flat_action_button(ui, t("JSON", "JSON"), pal, false)
                    .on_hover_text(t(
                        "Tages- und Session-Verlauf als JSON exportieren",
                        "Export daily and session history as JSON",
                    ))
                    .clicked()
                {
                    match self.export_json() {
                        Ok(path) => {
                            self.last_export_dir = path.parent().map(|p| p.to_path_buf());
                            let fname = path
                                .file_name()
                                .map(|n| n.to_string_lossy().to_string())
                                .unwrap_or_else(|| path.display().to_string());
                            self.export_note =
                                Some((tr!("Gespeichert: {}", "Saved: {}", fname), false));
                        }
                        Err(e) => {
                            self.last_export_dir = None;
                            self.export_note = Some((
                                tr!("Export fehlgeschlagen: {}", "Export failed: {}", e),
                                true,
                            ));
                        }
                    }
                }

                if flat_action_button(ui, t("CSV", "CSV"), pal, false)
                    .on_hover_text(t(
                        "Tagesverlauf als RFC-4180-CSV exportieren",
                        "Export daily history as RFC 4180 CSV",
                    ))
                    .clicked()
                {
                    match self.export_csv() {
                        Ok(path) => {
                            self.last_export_dir = path.parent().map(|p| p.to_path_buf());
                            let fname = path
                                .file_name()
                                .map(|n| n.to_string_lossy().to_string())
                                .unwrap_or_else(|| path.display().to_string());
                            self.export_note =
                                Some((tr!("Gespeichert: {}", "Saved: {}", fname), false));
                        }
                        Err(e) => {
                            self.last_export_dir = None;
                            self.export_note = Some((
                                tr!("Export fehlgeschlagen: {}", "Export failed: {}", e),
                                true,
                            ));
                        }
                    }
                }
            });
        });
        ui.add_space(4.0);

        if let Some((note, is_err)) = &self.export_note {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(note)
                        .font(font_ui(TYPE_SM))
                        .color(if *is_err { pal.danger } else { pal.ok }),
                );
                if let Some(ref dir) = self.last_export_dir {
                    let open_dir = ui
                        .add(
                            egui::Label::new(
                                RichText::new(t("Ordner \u{00f6}ffnen", "Open folder"))
                                    .font(font_ui(TYPE_SM))
                                    .underline()
                                    .color(pal.action),
                            )
                            .sense(Sense::click()),
                        )
                        .on_hover_cursor(CursorIcon::PointingHand);
                    if open_dir.clicked() {
                        crate::elevation::open_url_unelevated(&dir.to_string_lossy());
                    }
                }
            });
            ui.add_space(6.0);
        }

        if self.sessions_cache.is_empty() {
            ui.label(
                RichText::new(t(
                    "Noch keine abgeschlossene Session. Die erste entsteht mit \"Gute Nacht\" oder beim Herunterfahren.",
                    "No completed session yet. The first one is created with \"Good night\" or when Windows shuts down.",
                ))
                .font(font_ui(TYPE_SM))
                .color(pal.ink_muted),
            );
            return;
        }

        let mut clicked_summary: Option<SessionSummary> = None;
        for (idx, s) in self.sessions_cache.iter().enumerate() {
            if idx > 0 {
                let (hr, _) =
                    ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
                ui.painter().line_segment(
                    [
                        Pos2::new(hr.left() + 4.0, hr.center().y),
                        Pos2::new(hr.right() - 4.0, hr.center().y),
                    ],
                    Stroke::new(1.0_f32, pal.rule),
                );
            }

            let row_w = ui.available_width();
            let row_h = 44.0;
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(row_w, row_h), Sense::click());
            let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
            if resp.hovered() || resp.is_pointer_button_down_on() {
                ui.painter()
                    .rect_filled(rect, Rounding::same(RADIUS_CONTROL), pal.hover);
            }

            let pad_x = 6.0;
            let top_y = rect.top() + 13.0;
            let bot_y = rect.top() + 31.0;

            let cls = class_of(s.avg_w);
            let badge_rect =
                Rect::from_min_size(Pos2::new(rect.left() + pad_x, top_y - 7.5), Vec2::new(22.0, 15.0));
            draw_class_arrow(
                ui.painter(),
                badge_rect,
                5.5,
                class_bg_color(cls),
                cls,
                pal,
                TYPE_XS,
            );

            let price_g = ui
                .painter()
                .layout_no_wrap(fmt_euro(s.cost), font_semi(TYPE_MD), pal.ink);
            let price_w = price_g.size().x;
            let text_left = badge_rect.right() + 8.0;
            let top_clip = Rect::from_min_max(
                Pos2::new(text_left, rect.top()),
                Pos2::new((rect.right() - pad_x - price_w - 8.0).max(text_left + 40.0), rect.top() + 24.0),
            );
            let date_txt = fmt_day(s.start);
            let date_g = ui
                .painter()
                .layout_no_wrap(date_txt, font_semi(TYPE_SM), pal.ink);
            let date_w = date_g.size().x;
            ui.painter().with_clip_rect(top_clip).galley(
                Pos2::new(text_left, top_y - date_g.size().y * 0.5),
                date_g,
                pal.ink,
            );
            let span_txt = format!(
                "{}\u{2013}{} \u{00b7} {}",
                fmt_clock(s.start),
                fmt_clock(s.end),
                fmt_dur(s.dur_s)
            );
            let span_g = ui
                .painter()
                .layout_no_wrap(span_txt, font_ui(TYPE_XS), pal.ink_muted);
            ui.painter().with_clip_rect(top_clip).galley(
                Pos2::new(text_left + date_w + 7.0, top_y - span_g.size().y * 0.5),
                span_g,
                pal.ink_muted,
            );
            ui.painter().galley(
                Pos2::new(rect.right() - pad_x - price_w, top_y - price_g.size().y * 0.5),
                price_g,
                pal.ink,
            );

            let reason_loc = localize_reason(&s.reason);
            let meta_txt = tr!(
                "{} \u{00b7} \u{00d8} {:.0} W \u{00b7} {} {}",
                "{} \u{00b7} avg {:.0} W \u{00b7} {} {}",
                reason_loc,
                s.avg_w,
                s.spikes,
                if s.spikes == 1 {
                    "Spike"
                } else if i18n::is_en() {
                    "spikes"
                } else {
                    "Spikes"
                }
            );
            let meta_clip = Rect::from_min_max(
                Pos2::new(rect.left() + pad_x, rect.top() + 22.0),
                Pos2::new(rect.right() - pad_x, rect.bottom()),
            );
            ui.painter().with_clip_rect(meta_clip).text(
                Pos2::new(rect.left() + pad_x, bot_y),
                egui::Align2::LEFT_CENTER,
                meta_txt,
                font_ui(TYPE_XS),
                pal.ink_muted,
            );

            if resp.clicked() {
                clicked_summary = Some(s.clone());
            }
        }

        if total > self.sessions_cache.len() {
            ui.add_space(6.0);
            let more_lbl = tr!(
                "{} weitere anzeigen",
                "Show {} more",
                (total - self.sessions_cache.len()).min(20)
            );
            if flat_action_button(ui, &more_lbl, pal, false).clicked() {
                self.sessions_shown += 20;
                let mgr = self.session_mgr.lock().unwrap_or_else(|e| e.into_inner());
                self.sessions_cache = mgr.list_sessions(self.sessions_shown);
            }
        }

        if let Some(sum) = clicked_summary {
            self.open_summary_view(Some(sum), "Session", false);
        }
    }

    /// Exports all recorded days as RFC 4180 CSV (semicolon in DE, comma in EN, UTF-8 BOM).
    fn export_csv(&self) -> Result<PathBuf, String> {
        let out = {
            let mgr = self.session_mgr.lock().unwrap_or_else(|e| e.into_inner());
            build_csv_export(&mgr.days, self.settings.currency.as_str(), i18n::is_en())
        };
        let dir = export_directory()?;
        let stamp = daybook::today().format("%Y-%m-%d");
        let path = dir.join(format!("strom-widget-history-{}.csv", stamp));
        // UTF-8 BOM ensures Excel decodes German umlauts cleanly.
        let bytes = format!("\u{feff}{}", out);
        crate::storage::atomic_write_bytes_no_backup(&path, bytes.as_bytes())
            .map_err(|e| e.to_string())?;
        Ok(path)
    }

    /// Exports daily history and completed sessions as formatted JSON.
    fn export_json(&self) -> Result<PathBuf, String> {
        let payload = {
            let mgr = self.session_mgr.lock().unwrap_or_else(|e| e.into_inner());
            let sessions = mgr.list_sessions(usize::MAX);
            build_json_export(
                &mgr.days,
                &sessions,
                &self.settings.currency,
                self.settings.price_ct,
            )
        };
        let dir = export_directory()?;
        let stamp = daybook::today().format("%Y-%m-%d");
        let path = dir.join(format!("strom-widget-history-{}.json", stamp));
        crate::storage::atomic_write_json_pretty_no_backup(&path, &payload)
            .map_err(|e| e.to_string())?;
        Ok(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::daybook::DayBook;
    use crate::session::PeakRecord;
    use chrono::TimeZone;

    #[test]
    fn csv_escape_handles_rfc4180_and_formula_injection_safety() {
        assert_eq!(csv_escape("plain", ','), "plain");
        assert_eq!(csv_escape("1,23", ','), "\"1,23\"");
        assert_eq!(csv_escape("1,23", ';'), "1,23");
        assert_eq!(csv_escape("a;b", ';'), "\"a;b\"");
        assert_eq!(csv_escape("say \"hi\"", ','), "\"say \"\"hi\"\"\"");
        assert_eq!(csv_escape("line1\nline2", ','), "\"line1\nline2\"");

        // Spreadsheet formula injection prefixes are neutralized with a leading apostrophe.
        assert_eq!(csv_escape("=CMD|' /C calc'!A0", ','), "'=CMD|' /C calc'!A0");
        assert_eq!(csv_escape("+SUM(A1:A2)", ','), "'+SUM(A1:A2)");
        assert_eq!(csv_escape("-2+3", ','), "'-2+3");
        assert_eq!(csv_escape("@SUM(1,2)", ','), "\"'@SUM(1,2)\"");
        assert_eq!(csv_escape("\t=1+1", ','), "'\t=1+1");
    }

    #[test]
    fn csv_and_json_export_builders_match_locale_and_schema() {
        let mut book = DayBook::empty(&std::env::temp_dir());
        let ts = Local
            .with_ymd_and_hms(2026, 12, 15, 12, 0, 0)
            .single()
            .unwrap()
            .timestamp_millis() as u64;
        book.add(ts, 3600.0, 200.0, 35.0, 1_048_576.0, 262_144.0);

        let csv_en = build_csv_export(&book, "USD", true);
        let lines_en: Vec<&str> = csv_en.lines().collect();
        assert_eq!(
            lines_en[0],
            "Date,kWh,Cost,Currency,Running h,Average W,Peak W,Download GB,Upload GB"
        );
        assert!(lines_en[1].starts_with("2026-12-15,0.200,0.07,USD,1.00,200,200,"));

        let csv_de = build_csv_export(&book, "EUR", false);
        let lines_de: Vec<&str> = csv_de.lines().collect();
        assert_eq!(
            lines_de[0],
            "Datum;kWh;Kosten;W\u{00e4}hrung;Laufzeit h;Durchschnitt W;Spitze W;Download GB;Upload GB"
        );
        assert!(lines_de[1].starts_with("2026-12-15;0,200;0,07;EUR;1,00;200;200;"));

        let sessions = vec![SessionSummary {
            id: "2026-12-15T12-00-00-000Z".to_string(),
            start: ts,
            end: ts + 3_600_000,
            reason: "Good night".to_string(),
            dur_s: 3600.0,
            wh: 200.0,
            cost: 7.0,
            avg_w: 200.0,
            wh_measured: 150.0,
            wh_estimated: 50.0,
            peak: PeakRecord { w: 260.0, t: ts + 1000 },
            spikes: 1,
            top: Vec::new(),
        }];
        let json = build_json_export(&book, &sessions, "EUR", 35.0);
        assert!(json.get("exportedAt").and_then(|v| v.as_str()).is_some());
        assert_eq!(json["currency"], "EUR");
        assert_eq!(json["priceCtPerKwh"], 35.0);
        assert_eq!(json["days"].as_array().unwrap().len(), 1);
        assert_eq!(json["days"][0]["date"], "2026-12-15");
        assert_eq!(json["days"][0]["avgW"], 200.0);
        assert_eq!(json["sessions"].as_array().unwrap().len(), 1);
        assert_eq!(json["sessions"][0]["id"], "2026-12-15T12-00-00-000Z");
    }
}
