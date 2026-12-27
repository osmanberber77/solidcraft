//! The Weld Symbol tool (Drawing › Annotate › Symbols › Weld).
//! Two clicks on the sheet:
//! 1. Pick an edge or curved face outline on a view where the weld symbol points.
//! 2. Click where the symbol's elbow sits; this runs `drawing.manual_weld.add` with the chosen
//!    ISO 2553 / AWS A2.4 weld definition.
//! Esc or Cancel leaves the tool without adding anything.

use cad_values::Vec2;
use egui::Stroke;
use serde_json::{Value, json};
use solidcraft_engine::doc::ids;
use solidcraft_theme::Tokens;

use super::edge_pick::{self, Of, Picked, Shape};
use crate::SolveApp;
use crate::drawing_sheet_page::OnScreen;
use crate::ui_kit::{self, Button};

const KINDS: &[(&str, &str)] = &[
    ("fillet", "Fillet"),
    ("square_butt", "Square butt"),
    ("single_v_butt", "Single-V butt"),
    ("single_bevel_butt", "Single bevel"),
    ("single_u_butt", "Single-U"),
    ("single_j_butt", "Single-J"),
    ("edge", "Edge"),
    ("plug", "Plug"),
    ("spot", "Spot"),
];

const SIDES: &[&str] = &["Arrow", "Other", "Both"];

/// State kept while the Weld Symbol tool is active.
#[derive(Clone, Debug)]
pub(crate) struct Draft {
    pub(crate) sheet: Option<u64>,
    pub(crate) picked: Option<(u64, Picked)>,
    pub(crate) kind_index: usize,
    pub(crate) side_index: usize,
    pub(crate) size: String,
    pub(crate) all_round: bool,
    pub(crate) field: bool,
    pub(crate) tail: String,
    pub(crate) system_b: bool,
}

impl Default for Draft {
    fn default() -> Self {
        Self {
            sheet: None,
            picked: None,
            kind_index: 0,
            side_index: 0,
            size: "5".into(),
            all_round: false,
            field: false,
            tail: String::new(),
            system_b: false,
        }
    }
}

fn tr(id: &'static str) -> &'static str {
    solidcraft_ui_text::tr_by_id(id)
}

/// Resets the picked edge when the active sheet changes so picks never cross sheets.
pub(crate) fn follow_sheet(app: &mut SolveApp, sheet: u64) {
    let same = app.drawing_workspace.weld.as_ref().is_some_and(|d| d.sheet == Some(sheet));
    if !same {
        let mut next = app.drawing_workspace.weld.clone().unwrap_or_default();
        next.sheet = Some(sheet);
        next.picked = None;
        app.drawing_workspace.weld = Some(next);
    }
}

fn side_json(kind: &str, size_text: &str) -> Value {
    let mut obj = json!({
        "kind": kind,
        "size": Value::Null,
        "length_mm": Value::Null,
        "intermittent": Value::Null,
        "contour": Value::Null,
    });
    if let Some(mm) = ui_kit::parse_number(size_text.trim()).filter(|v| v.is_finite() && *v > 0.0) {
        let size_kind = if kind == "fillet" { "leg" } else { "nominal" };
        obj["size"] = json!({"kind": size_kind, "mm": mm});
    }
    obj
}

fn build_params(app: &SolveApp, draft: &Draft, view: u64, picked: &Picked, at: Vec2) -> Value {
    let centre = app.session.drawing("drawing.inspect").ok().and_then(|d| d.view_centre(view).ok()).unwrap_or(Vec2::ZERO);
    let rel_at = [at.x - centre.x, at.y - centre.y];
    let kind = KINDS.get(draft.kind_index).map_or("fillet", |(id, _)| *id);
    let side = side_json(kind, &draft.size);
    let (arrow_side, other_side) = match draft.side_index {
        1 => (Value::Null, side),
        2 => (side.clone(), side),
        _ => (side, Value::Null),
    };
    let tail = draft.tail.trim();
    let controls = if matches!(picked.of, Of::Outline(_)) {
        let end = match picked.shape {
            Shape::Straight([a, b]) => [(a.x + b.x) * 0.5 - centre.x, (a.y + b.y) * 0.5 - centre.y],
            Shape::Round(c) => [c.x - centre.x, c.y - centre.y],
            Shape::Other => rel_at,
        };
        json!({"face": {"face": picked.edge(), "end": end}})
    } else {
        json!({"edge": picked.edge()})
    };
    let mut payload = json!({
        "view": ids::encode(view),
        "controls": controls,
        "at": rel_at,
        "weld": {
            "arrow_side": arrow_side,
            "other_side": other_side,
            "all_round": draft.all_round,
            "field": draft.field,
            "tail": if tail.is_empty() { Value::Null } else { json!(tail) },
        },
    });
    if draft.system_b {
        payload["system_b"] = json!(true);
    }
    payload
}

/// Handles hover preview and clicks on the sheet while the Weld Symbol tool is active.
pub(crate) fn on_sheet(app: &mut SolveApp, painter: &egui::Painter, at: OnScreen, sheet: u64, point: Vec2, band: f64, clicked: bool) {
    follow_sheet(app, sheet);
    let current = app.drawing_workspace.weld.as_ref().and_then(|d| d.picked.clone());
    match current {
        None => {
            if let Some((_, hovered)) = edge_pick::hovered(app, at, sheet, point, band, false) {
                edge_pick::paint_pick(painter, at, hovered.shape, &hovered.stroke);
            }
            if clicked {
                match edge_pick::pick(app, sheet, point, band, true) {
                    Ok(Some((view, picked))) if !matches!(picked.of, Of::Flat(_)) => {
                        if let Some(draft) = app.drawing_workspace.weld.as_mut() {
                            draft.picked = Some((view, picked));
                        }
                    }
                    Ok(_) => app.set_status(tr("ui.drawing_weld.pick_edge").to_string(), true),
                    Err(error) => app.set_status(error, true),
                }
            }
        }
        Some((view, picked)) => {
            let accent = Tokens::get().accent;
            edge_pick::paint_pick(painter, at, picked.shape, &picked.stroke);
            let anchor = match picked.shape {
                Shape::Straight([a, b]) => Vec2::new((a.x + b.x) * 0.5, (a.y + b.y) * 0.5),
                Shape::Round(c) => c,
                Shape::Other => point,
            };
            let s0 = at.screen(anchor);
            let s1 = at.screen(point);
            let s2 = egui::pos2(s1.x + 28.0, s1.y);
            painter.line_segment([s0, s1], Stroke::new(1.5, accent));
            painter.line_segment([s1, s2], Stroke::new(1.5, accent));

            if clicked {
                let Some(draft) = app.drawing_workspace.weld.clone() else { return };
                let payload = build_params(app, &draft, view, &picked, point);
                match app.run("drawing.manual_weld.add", payload) {
                    Ok(_) => {
                        if let Some(d) = app.drawing_workspace.weld.as_mut() {
                            d.picked = None;
                        }
                    }
                    Err(error) => app.set_status(error, true),
                }
            }
        }
    }
}

/// Right-hand panel contents for the Weld Symbol tool.
pub(crate) fn panel(app: &mut SolveApp, ui: &mut egui::Ui) -> bool {
    let draft = app.drawing_workspace.weld.get_or_insert_with(Draft::default);
    let has_pick = draft.picked.is_some();
    super::inset(ui, |ui| {
        let key = if has_pick { "ui.drawing_weld.place_elbow" } else { "ui.drawing_weld.pick_edge" };
        ui_kit::text(ui, tr(key), ui_kit::Text::Note(key));
        ui.add_space(Tokens::get().space_8);

        let kind_labels: Vec<&str> = KINDS.iter().map(|(_, label)| *label).collect();
        ui_kit::choice_row(ui, "Type", "drawing:weld:kind", &mut draft.kind_index, &kind_labels);
        ui_kit::row(ui, "Side", |ui| {
            ui_kit::segmented(ui, &mut draft.side_index, SIDES, ui_kit::Segments::default());
        });
        ui_kit::text_row(ui, "Size (mm)", &mut draft.size, "optional");
        ui.checkbox(&mut draft.all_round, "All around");
        ui.checkbox(&mut draft.field, "Field weld");
        ui.checkbox(&mut draft.system_b, "ISO 2553 system B");
        ui_kit::text_row(ui, "Tail", &mut draft.tail, "optional note");

        ui.add_space(Tokens::get().space_8);
        ui.separator();
        ui.horizontal(|ui| {
            if has_pick && ui_kit::button(ui, tr("ui.back"), Button::Normal).clicked() {
                draft.picked = None;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui_kit::button(ui, tr("ui.cancel"), Button::Normal).clicked())
                .inner
        })
        .inner
    })
}
