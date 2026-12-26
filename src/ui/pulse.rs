//! Pulse (Bento Control Center, `596 x 536`) skeleton for Wave 2 (`STROM-102`).
//! Shared building blocks live in `src/ui/overview.rs`.

use crate::theme::ThemePalette;
use crate::ui::overview::{
    collect_top_consumers, render_compact_alert_strip, render_compact_sparkline_15m,
    render_energy_flow_bar,
};
use crate::StromWidgetApp;
use eframe::egui;

impl StromWidgetApp {
    /// Minimal compile-verified Pulse overview entry point wired in Wave 2 (`STROM-102`).
    #[allow(dead_code)] // Wired from flyout.rs in Wave 2 (STROM-102)
    pub(crate) fn render_pulse_overview(
        &mut self,
        ui: &mut egui::Ui,
        _ctx: &egui::Context,
        pal: &ThemePalette,
    ) {
        let _ = render_compact_alert_strip(self, ui, pal);
        let _ = render_energy_flow_bar(self, ui, pal, 8.0);
        render_compact_sparkline_15m(self, ui, pal, 72.0);
        let _ = collect_top_consumers(self, 4);
    }
}
