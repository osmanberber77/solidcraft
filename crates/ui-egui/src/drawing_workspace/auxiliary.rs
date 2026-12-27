//! The Auxiliary View tool (Drawing › Layout › Views › Auxiliary View).
//! Two clicks on the sheet:
//! 1. Pick a straight edge (or face outline) on a parent view to define the fold direction.
//! 2. Click on the side of the edge where the auxiliary view should be placed; this runs
//!    `drawing.view.auxiliary` with the picked edge (or face) and placement position.
//! Esc or Cancel leaves the tool without adding anything.

use cad_values::Vec2;
use egui::Stroke;
use serde_json::json;
use solidcraft_engine::doc::ids;
use solidcraft_theme::Tokens;

use super::edge_pick::{self, Of, Picked, Shape};
use super::panels::Tool;
use crate::SolveApp;
use crate::drawing_sheet_page::OnScreen;
use crate::ui_kit::{self, Button};

/// State kept while the Auxiliary View tool is active.
#[derive(Clone, Debug, Default)]
pub(crate) struct Draft {
    /// The sheet the picks belong to; switching sheets resets the draft.
    pub(crate) sheet: Option<u64>,
    /// The parent view and picked edge/face defining the auxiliary fold direction.
    pub(crate) picked: Option<(u64, Picked)>,
}

fn tr(id: &'static str) -> &'static str {
    solidcraft_ui_text::tr_by_id(id)
}

/// Resets the draft when the active sheet changes so picks never cross sheets.
pub(crate) fn follow_sheet(app: &mut SolveApp, sheet: u64) {
    let same = app.drawing_workspace.auxiliary.as_ref().is_some_and(|d| d.sheet == Some(sheet));
    if !same {
        app.drawing_workspace.auxiliary = Some(Draft { sheet: Some(sheet), picked: None });
    }
}

/// Builds the `drawing.view.auxiliary` JSON payload for a picked edge/face and placement point.
pub(crate) fn params(parent: u64, picked: &Picked, at: Vec2, toward: Option<Vec2>) -> serde_json::Value {
    let mut payload = json!({
        "parent": ids::encode(parent),
        "place": {"at": [at.x, at.y]},
    });
    if let Some(dir) = toward {
        payload["toward"] = json!([dir.x, dir.y]);
    }
    if matches!(picked.of, Of::Outline(_)) {
        payload["face"] = picked.edge();
    } else {
        payload["edge"] = picked.edge();
    }
    payload
}

/// Handles hover preview and clicks on the sheet while the Auxiliary View tool is active.
pub(crate) fn on_sheet(app: &mut SolveApp, painter: &egui::Painter, at: OnScreen, sheet: u64, point: Vec2, band: f64, clicked: bool) {
    follow_sheet(app, sheet);
    let current_picked = app.drawing_workspace.auxiliary.as_ref().and_then(|d| d.picked.clone());
    match current_picked {
        None => {
            if let Some((_, hovered)) = edge_pick::hovered(app, at, sheet, point, band, false) {
                edge_pick::paint_pick(painter, at, hovered.shape, &hovered.stroke);
            }
            if clicked {
                match edge_pick::pick(app, sheet, point, band, true) {
                    Ok(Some((parent, picked))) => {
                        if matches!(picked.of, Of::Flat(_)) {
                            app.set_status(tr("ui.drawing_auxiliary.step_edge").to_string(), true);
                            return;
                        }
                        app.drawing_workspace.auxiliary = Some(Draft { sheet: Some(sheet), picked: Some((parent, picked)) });
                    }
                    Ok(None) => {
                        app.set_status(tr("ui.drawing_auxiliary.step_edge").to_string(), true);
                    }
                    Err(error) => {
                        app.set_status(error, true);
                    }
                }
            }
        }
        Some((parent, picked)) => {
            let accent = Tokens::get().accent;
            edge_pick::paint_pick(painter, at, picked.shape, &picked.stroke);
            let anchor = match picked.shape {
                Shape::Straight([a, b]) => Vec2::new((a.x + b.x) * 0.5, (a.y + b.y) * 0.5),
                Shape::Round(c) => c,
                Shape::Other => point,
            };
            let s0 = at.screen(anchor);
            let s1 = at.screen(point);
            let dashed = egui::Shape::dashed_line(&[s0, s1], Stroke::new(1.5, accent), 6.0, 4.0);
            painter.add(dashed);
            painter.circle_stroke(s1, 6.0, Stroke::new(1.5, accent));

            if clicked {
                let delta = Vec2::new(point.x - anchor.x, point.y - anchor.y);
                let toward = (delta.x.hypot(delta.y) > 1e-3).then_some(delta);
                let payload = params(parent, &picked, point, toward);
                match app.run("drawing.view.auxiliary", payload) {
                    Ok(made) => {
                        super::close_panel(app);
                        if let Some(view_id) = made["view"].as_str().and_then(ids::decode) {
                            app.drawing_workspace.options = Some(Tool::Edit(Some(view_id)));
                        }
                    }
                    Err(error) => {
                        app.set_status(error, true);
                    }
                }
            }
        }
    }
}

/// Right-hand panel contents for the Auxiliary View tool.
pub(crate) fn panel(app: &mut SolveApp, ui: &mut egui::Ui) -> bool {
    let has_pick = app.drawing_workspace.auxiliary.as_ref().is_some_and(|d| d.picked.is_some());
    super::inset(ui, |ui| {
        let key = if has_pick { "ui.drawing_auxiliary.pick_side" } else { "ui.drawing_auxiliary.pick_edge" };
        ui_kit::text(ui, tr(key), ui_kit::Text::Note(key));
        ui.add_space(Tokens::get().space_8);
        ui.separator();
        ui.horizontal(|ui| {
            let clear = has_pick && ui_kit::button(ui, tr("ui.back"), Button::Normal).clicked();
            if clear
                && let Some(draft) = app.drawing_workspace.auxiliary.as_mut()
            {
                draft.picked = None;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui_kit::button(ui, tr("ui.cancel"), Button::Normal).clicked())
                .inner
        })
        .inner
    })
}
