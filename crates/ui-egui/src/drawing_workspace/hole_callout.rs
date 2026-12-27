//! The Hole Callout tool (Drawing › Annotate › Measure › Hole Callout).
//! Lists Hole features from the model, resolves their ISO/ASME formatted callout text via
//! `drawing.hole_callout`, and lets the user attach a real leader line and arrow to the hole:
//! 1. Click a hole edge on a view.
//! 2. Move the cursor to place the callout text (live leader + arrow preview) and click.

use cad_values::Vec2;
use egui::Stroke;
use serde_json::json;
use solidcraft_engine::doc::{FeatureKind, ids};
use solidcraft_theme::Tokens;

use super::edge_pick::{self, Of, Picked, Shape};
use crate::SolveApp;
use crate::drawing_sheet_page::OnScreen;
use crate::ui_kit::{self, Button};

#[derive(Clone, Debug, Default)]
pub(crate) struct Draft {
    pub(crate) sheet: Option<u64>,
    pub(crate) selected: usize,
    pub(crate) resolved_text: Option<String>,
    pub(crate) feature_id: Option<u64>,
    /// The view and hole edge the leader arrow attaches to.
    pub(crate) anchor: Option<(u64, Picked)>,
}

fn tr(id: &'static str) -> &'static str {
    solidcraft_ui_text::tr_by_id(id)
}

fn hole_features(app: &SolveApp) -> Vec<(u64, String)> {
    app.session
        .doc
        .features
        .iter()
        .filter(|f| matches!(f.kind, FeatureKind::Hole { .. }))
        .map(|f| (f.id, f.name.clone()))
        .collect()
}

fn refresh(app: &mut SolveApp, draft: &mut Draft, holes: &[(u64, String)]) {
    if holes.is_empty() {
        draft.feature_id = None;
        draft.resolved_text = None;
        return;
    }
    let idx = draft.selected.min(holes.len() - 1);
    draft.selected = idx;
    let fid = holes[idx].0;
    if draft.feature_id == Some(fid) {
        return;
    }
    draft.feature_id = Some(fid);
    draft.resolved_text = app
        .session
        .execute("drawing.hole_callout", &json!({"feature": fid}))
        .ok()
        .and_then(|res| res["text"].as_str().map(str::to_owned));
}

pub(crate) fn follow_sheet(app: &mut SolveApp, sheet: u64) {
    if let Some(draft) = app.drawing_workspace.hole_callout.as_mut()
        && draft.sheet != Some(sheet)
    {
        draft.sheet = Some(sheet);
        draft.anchor = None;
    }
}

pub(crate) fn on_sheet(app: &mut SolveApp, painter: &egui::Painter, at: OnScreen, sheet: u64, point: Vec2, band: f64, clicked: bool) {
    follow_sheet(app, sheet);
    let (has_text, text, anchor) = match app.drawing_workspace.hole_callout.as_ref() {
        Some(d) => (d.resolved_text.as_ref().is_some_and(|t| !t.trim().is_empty()), d.resolved_text.clone(), d.anchor.clone()),
        None => return,
    };
    if !has_text {
        return;
    }
    let Some(text) = text else { return };
    let accent = Tokens::get().accent;

    match anchor {
        None => {
            if let Some((_, hovered)) = edge_pick::hovered(app, at, sheet, point, band, false) {
                edge_pick::paint_pick(painter, at, hovered.shape, &hovered.stroke);
            }
            if clicked {
                match edge_pick::pick(app, sheet, point, band, true) {
                    Ok(Some((view, picked))) if !matches!(picked.of, Of::Flat(_)) => {
                        if let Some(draft) = app.drawing_workspace.hole_callout.as_mut() {
                            draft.sheet = Some(sheet);
                            draft.anchor = Some((view, picked));
                        }
                    }
                    Ok(_) => app.set_status(tr("ui.drawing_hole_callout.pick_edge").to_string(), true),
                    Err(error) => app.set_status(error, true),
                }
            }
        }
        Some((view, picked)) => {
            edge_pick::paint_pick(painter, at, picked.shape, &picked.stroke);
            let tip = match picked.shape {
                Shape::Straight([a, b]) => Vec2::new((a.x + b.x) * 0.5, (a.y + b.y) * 0.5),
                Shape::Round(c) => c,
                Shape::Other => point,
            };
            let s0 = at.screen(tip);
            let s1 = at.screen(point);
            let shoulder_dir = if point.x >= tip.x { 1.0 } else { -1.0 };
            let s2 = egui::pos2(s1.x + shoulder_dir * 24.0, s1.y);
            painter.line_segment([s0, s1], Stroke::new(1.5, accent));
            painter.line_segment([s1, s2], Stroke::new(1.5, accent));
            let align = if shoulder_dir > 0.0 { egui::Align2::LEFT_BOTTOM } else { egui::Align2::RIGHT_BOTTOM };
            painter.text(s2, align, &text, egui::FontId::proportional(13.0), accent);

            if clicked {
                let centre = app.session.drawing("drawing.inspect").ok().and_then(|d| d.view_centre(view).ok()).unwrap_or(Vec2::ZERO);
                let params = json!({
                    "anchor": {"edge": {"view": ids::encode(view), "edge": picked.edge()}},
                    "at": [point.x - centre.x, point.y - centre.y],
                    "content": text,
                    "align": if shoulder_dir > 0.0 { "left" } else { "right" },
                });
                match app.run("drawing.note.add", params) {
                    Ok(_) => {
                        super::close_panel(app);
                    }
                    Err(error) => app.set_status(error, true),
                }
            }
        }
    }
}

pub(crate) fn panel(app: &mut SolveApp, ui: &mut egui::Ui) -> bool {
    let holes = hole_features(app);
    let mut draft = app.drawing_workspace.hole_callout.take().unwrap_or_default();
    refresh(app, &mut draft, &holes);
    let has_anchor = draft.anchor.is_some();
    let close = super::inset(ui, |ui| {
        if holes.is_empty() {
            ui_kit::text(ui, tr("ui.drawing_hole_callout.none"), ui_kit::Text::Note("ui.drawing_hole_callout.none"));
        } else {
            let labels: Vec<&str> = holes.iter().map(|(_, name)| name.as_str()).collect();
            let before = draft.selected;
            ui_kit::choice_row(ui, "Hole", "drawing:hole_callout:feature", &mut draft.selected, &labels);
            if draft.selected != before {
                draft.feature_id = None;
                refresh(app, &mut draft, &holes);
            }
            if let Some(text) = &draft.resolved_text {
                ui.add_space(Tokens::get().space_4);
                ui.label(egui::RichText::new(text).strong());
                ui.add_space(Tokens::get().space_4);
                let key = if has_anchor { "ui.drawing_hole_callout.place" } else { "ui.drawing_hole_callout.pick_edge" };
                ui_kit::text(ui, tr(key), ui_kit::Text::Note(key));
            } else {
                ui_kit::text(ui, tr("ui.drawing_hole_callout.unresolved"), ui_kit::Text::Note("ui.drawing_hole_callout.unresolved"));
            }
        }
        ui.add_space(Tokens::get().space_8);
        ui.separator();
        ui.horizontal(|ui| {
            if has_anchor && ui_kit::button(ui, tr("ui.back"), Button::Normal).clicked() {
                draft.anchor = None;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui_kit::button(ui, tr("ui.cancel"), Button::Normal).clicked())
                .inner
        })
        .inner
    });
    if !close {
        app.drawing_workspace.hole_callout = Some(draft);
    }
    close
}
