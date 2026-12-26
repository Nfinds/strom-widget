//! Horizon (Flat Panorama Dock, `804 x 316` overview / `804 x 520` drill-down) skeleton for
//! Wave 2 (`STROM-103`). Shared building blocks live in `src/ui/overview.rs`.

use crate::theme::ThemePalette;
use crate::ui::overview::{render_drilldown_topbar, render_layout_switch_pill, HorizonRightTab};
use crate::StromWidgetApp;
use eframe::egui::{self, Pos2, Rect, Vec2};

impl StromWidgetApp {
    /// Minimal compile-verified Horizon overview entry point wired in Wave 2 (`STROM-103`).
    #[allow(dead_code)] // Wired from flyout.rs in Wave 2 (STROM-103)
    pub(crate) fn render_horizon_overview(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        pal: &ThemePalette,
    ) {
        let _ = HorizonRightTab::default();
        render_drilldown_topbar(self, ui, ctx, pal);
        render_layout_switch_pill(
            self,
            ui,
            ctx,
            pal,
            Rect::from_min_size(Pos2::ZERO, Vec2::splat(26.0)),
            "horizon_stub_switch",
        );
    }
}
