//! Placement and editing of plain-text sheet notes.
use cad_values::Vec2;
use serde_json::json;
use solidcraft_engine::{
    doc::{
        drawing::note::{Note, WRAP_MM},
        ids,
    },
    geom::cell::{HAlign, MAX_TEXT_BYTES, Part},
};
use solidcraft_theme::Tokens;
use std::sync::Arc;

use super::close_panel;
use crate::{
    SolveApp,
    ui_kit::{self, Button},
};

/// The choices of the alignment control, in the order it lists them: where the note's text stands
/// from its place.
/// with the word the commands take for each.
const ALIGNS: [(HAlign, &str, &str, &str); 3] = [
    (HAlign::Left, "left", "ui.drawing_note.align_left", "drawing:note:align:left"),
    (HAlign::Centre, "centre", "ui.drawing_note.align_centre", "drawing:note:align:centre"),
    (HAlign::Right, "right", "ui.drawing_note.align_right", "drawing:note:align:right"),
];

/// The word `drawing.note.add` and `.edit` take for `align`.
fn word(align: HAlign) -> &'static str {
    ALIGNS.iter().find(|(one, ..)| *one == align).map_or("centre", |(_, word, ..)| word)
}

#[derive(Default)]
pub(super) struct Draft {
    text: String,
    /// Which end of the text sits at its place: left for a note about to be placed, as the command
    /// has it, and the note's own when one is edited. None for an edited note saved before alignments,
    /// which stays as it is unless the choice is touched (the control has its own entry for it).
    align: Option<HAlign>,
    /// The note being edited was saved before alignments: the control has a fourth entry for its layout
    /// (the block centred, its lines starting at the block's left edge), selected while `align` is None.
    legacy: bool,
    /// The note being edited has linked fields: its text isn't edited here, its alignment is.
    fields: bool,
    /// The width its lines wrap to, in millimetres, as typed: empty for lines as long as the text (#25829).
    wrap: String,
    /// Last record displayed, so only locally edited fields are written when the card closes.
    saved: Option<Arc<Note>>,
    /// The preview last drawn: for this text, with the pointer here, on this sheet, aligned so, wrapped
    /// to this width. Drawn again only when one of them changes.
    shown: Option<(String, Vec2, u64, Option<HAlign>, Option<f64>, Option<crate::drawing_sheet_page::Marks>)>,
    /// True when opened from Leader Note (`drawing.leader`): first click attaches the arrow to an edge.
    leader_mode: bool,
    /// Anchor view and edge picked for a leader note.
    leader_anchor: Option<(u64, super::edge_pick::Picked)>,
    /// Full Dimension/Tolerance editor state when editing a pitch-circle, centre-line angle, or thread-length dim.
    centre_dim: Option<CentreDimDraft>,
}

#[derive(Clone, Debug)]
struct CentreDimDraft {
    is_angle: bool,
    is_pitch_circle: bool,
    diameter: bool,
    base_value: f64,
    decimals: usize,
    /// 0 = Normal, 1 = Auxiliary/Reference `(...)`
    role: usize,
    /// 0 = None, 1 = Symmetric `±`, 2 = Deviation `+/-`, 3 = Limits, 4 = Fit (`H7`)
    tol_kind: usize,
    tol_a: String,
    tol_b: String,
    fit_preset: usize,
    show_fit_values: bool,
    /// false = deviations `(-0.036/-0.071)`, true = absolute limits `(119.314/119.279)`.
    fit_as_limits: bool,
    template: String,
}

impl CentreDimDraft {
    fn from_note(meta: super::centre_pick::CentreDimMeta, current_text: &str) -> Self {
        let stripped = current_text.trim().trim_start_matches('(').trim_end_matches(')').trim();
        let diameter = !stripped.starts_with('R');
        let num_str: String = stripped
            .chars()
            .skip_while(|c| !c.is_ascii_digit() && *c != '.')
            .take_while(|c| c.is_ascii_digit() || *c == '.')
            .collect();
        let decimals = num_str.split('.').nth(1).map_or(if meta.is_angle { 1 } else { 2 }, |frac| frac.len().min(4));
        let base_value = num_str.parse::<f64>().ok().filter(|v| v.is_finite()).unwrap_or(meta.value_model);
        let role = usize::from(current_text.trim().starts_with('(') && current_text.trim().ends_with(')'));
        Self {
            is_angle: meta.is_angle,
            is_pitch_circle: meta.is_pitch_circle,
            diameter,
            base_value,
            decimals,
            role,
            tol_kind: 0,
            tol_a: if meta.is_angle { "0.5".into() } else { "0.1".into() },
            tol_b: "0".into(),
            fit_preset: 1, // H7
            show_fit_values: true,
            fit_as_limits: false,
            template: "{value}".into(),
        }
    }

    fn formatted(&self) -> String {
        let unit = if self.is_angle { "°" } else { "" };
        let prefix = if self.is_pitch_circle {
            if self.diameter { "Ø" } else { "R" }
        } else {
            ""
        };
        let dec = self.decimals.min(4);
        let mut core = match self.tol_kind {
            1 => {
                let sym = ui_kit::parse_number(self.tol_a.trim()).unwrap_or(0.0).abs();
                format!("{prefix}{:.dec$}{unit} ±{sym:.dec$}{unit}", self.base_value)
            }
            2 => {
                let up = ui_kit::parse_number(self.tol_a.trim()).unwrap_or(0.0);
                let lo = ui_kit::parse_number(self.tol_b.trim()).unwrap_or(0.0);
                format!("{prefix}{:.dec$}{unit} {up:+.dec$}/{lo:+.dec$}{unit}", self.base_value)
            }
            3 => {
                let hi = self.base_value + ui_kit::parse_number(self.tol_a.trim()).unwrap_or(0.0);
                let lo = self.base_value + ui_kit::parse_number(self.tol_b.trim()).unwrap_or(0.0);
                format!("{prefix}{hi:.dec$}{unit} / {lo:.dec$}{unit}")
            }
            4 => {
                let fit = self.tol_a.trim();
                if fit.is_empty() {
                    format!("{prefix}{:.dec$}{unit}", self.base_value)
                } else if self.show_fit_values
                    && !self.is_angle
                    && let Some(label) = if self.fit_as_limits {
                        super::iso_fits::label_with_limits(fit, self.base_value)
                    } else {
                        super::iso_fits::label_with_values(fit, self.base_value)
                    }
                {
                    format!("{prefix}{:.dec$}{unit} {label}", self.base_value)
                } else {
                    format!("{prefix}{:.dec$}{unit} {fit}", self.base_value)
                }
            }
            _ => format!("{prefix}{:.dec$}{unit}", self.base_value),
        };
        if self.role == 1 {
            core = format!("({core})");
        }
        let tpl = self.template.trim();
        if tpl.is_empty() || tpl == "{value}" {
            core
        } else if tpl.contains("{value}") {
            tpl.replace("{value}", &core)
        } else {
            tpl.to_string()
        }
    }
}

/// Opens the Note tool in Leader Note mode (pick an edge first, then place the note text).
pub(super) fn start_leader(app: &mut SolveApp) {
    app.drawing_workspace.note = Some(Draft { align: Some(HAlign::Left), leader_mode: true, ..Draft::default() });
}

/// The wrap width typed in the Wrap width field: None when it is empty (lines as long as the text),
/// else a number of millimetres, with or without its unit, in [`WRAP_MM`]; Err for anything else,
/// the unit alone (`mm`) or twice (`10mmmm`) among it: only an empty field takes the width away.
fn wrap_mm(typed: &str) -> Result<Option<f64>, ()> {
    let typed = typed.trim();
    if typed.is_empty() {
        return Ok(None);
    }
    let number = typed.strip_suffix("mm").unwrap_or(typed).trim();
    crate::ui_kit::parse_number(number).filter(|width| WRAP_MM.contains(width)).map(Some).ok_or(())
}

/// How finely a preview's letters are flattened, on paper.
const PREVIEW_TOLERANCE_MM: f64 = 0.01;

fn ready(text: &str) -> bool {
    !text.trim().is_empty() && text.len() <= MAX_TEXT_BYTES
}

fn plain_text(note: &Note) -> Option<String> {
    note.content
        .0
        .iter()
        .map(|part| match part {
            Part::Text(text) => Some(text.as_str()),
            Part::Field { .. } => None,
        })
        .collect()
}

impl Draft {
    /// An untouched control follows each new record. A local edit stays until OK or Cancel.
    fn read(&mut self, note: &Arc<Note>) {
        if self.saved.as_ref().is_some_and(|last| Arc::ptr_eq(last, note)) {
            return;
        }
        let last = self.saved.as_deref().filter(|last| last.id == note.id);
        if last.is_none_or(|last| wrap_mm(&self.wrap) == Ok(last.wrap_mm)) {
            self.wrap = note.wrap_mm.map(|width| format!("{width} mm")).unwrap_or_default();
        }
        if last.is_none_or(|last| self.align == last.align) {
            self.align = note.align;
        }
        self.legacy = note.align.is_none();
        if last.is_none_or(|last| last.content != note.content) {
            let text = plain_text(note);
            self.fields = text.is_none();
            // The editor can change plain text. A linked field always belongs to the saved record.
            if self.fields || last.and_then(plain_text).is_none_or(|previous| previous == self.text) {
                self.text = text.unwrap_or_default();
            }
        }
        self.saved = Some(Arc::clone(note));
    }
}

pub(super) fn editor(app: &mut SolveApp, ui: &mut egui::Ui, selected: Option<u64>) {
    if let Some(id) = selected {
        let saved = app.session.drawing("drawing.inspect").ok().and_then(|drawing| drawing.notes.get(drawing.notes.index_of(id)?));
        if let Some(note) = saved {
            let meta = super::centre_pick::centre_dim_meta(app, id);
            let draft = app.drawing_workspace.note.get_or_insert_with(Draft::default);
            draft.read(note);
            if let Some(meta) = meta
                && draft.centre_dim.is_none()
            {
                draft.centre_dim = Some(CentreDimDraft::from_note(meta, &draft.text));
            }
        }
    } else {
        app.drawing_workspace.note.get_or_insert_with(|| Draft { align: Some(HAlign::Left), ..Draft::default() });
    }
    if let Some(id) = selected
        && app.drawing_workspace.note.as_ref().is_some_and(|d| d.centre_dim.is_some())
    {
        let (cancel, save, formatted) = super::inset(ui, |ui| {
            let Some(cd) = app.drawing_workspace.note.as_mut().and_then(|d| d.centre_dim.as_mut()) else {
                return (false, false, String::new());
            };
            if cd.is_pitch_circle {
                let mut disp = usize::from(!cd.diameter);
                ui_kit::choice_row(ui, "Display", "drawing:centre_dim:display", &mut disp, &["Diameter (Ø)", "Radius (R)"]);
                cd.diameter = disp == 0;
            }
            ui_kit::choice_row(ui, "Decimals", "drawing:centre_dim:decimals", &mut cd.decimals, &["0", "1", "2", "3", "4"]);
            ui_kit::text_row(ui, "Text", &mut cd.template, "{value}");
            ui.add_space(Tokens::get().space_4);
            ui_kit::choice_row(ui, "Role", "drawing:centre_dim:role", &mut cd.role, &["Normal", "Auxiliary (Reference)"]);
            ui_kit::choice_row(
                ui,
                "Tolerance",
                "drawing:centre_dim:tolerance",
                &mut cd.tol_kind,
                &["None", "Symmetric (±)", "Deviation (+/-)", "Limits", "Fit"],
            );
            match cd.tol_kind {
                1 => {
                    ui_kit::text_row(ui, "± Value", &mut cd.tol_a, if cd.is_angle { "0.5" } else { "0.1" });
                }
                2 | 3 => {
                    ui_kit::text_row(ui, "Upper", &mut cd.tol_a, "0.1");
                    ui_kit::text_row(ui, "Lower", &mut cd.tol_b, "-0.1");
                }
                4 => {
                    if !cd.is_angle {
                        let before = cd.fit_preset;
                        ui_kit::choice_row(
                            ui,
                            "ISO 286",
                            "drawing:centre_dim:fit_preset",
                            &mut cd.fit_preset,
                            super::iso_fits::COMMON_FITS,
                        );
                        if cd.fit_preset != before
                            && let Some(code) = super::iso_fits::COMMON_FITS.get(cd.fit_preset)
                        {
                            cd.tol_a = (*code).to_string();
                        }
                        if cd.tol_a.trim().is_empty() {
                            cd.tol_a = "H7".into();
                        }
                        ui_kit::text_row(ui, "Fit", &mut cd.tol_a, "H7");
                        ui.checkbox(&mut cd.show_fit_values, "Show deviation values");
                        if cd.show_fit_values {
                            let mut mode = usize::from(cd.fit_as_limits);
                            ui_kit::choice_row(
                                ui,
                                "Fit display",
                                "drawing:centre_dim:fit_format",
                                &mut mode,
                                &["Fit + deviations", "Fit + limits"],
                            );
                            cd.fit_as_limits = mode == 1;
                        }
                        if let Some((up, lo)) = super::iso_fits::deviations_mm(&cd.tol_a, cd.base_value) {
                            let dev_pair = super::iso_fits::format_pair(up, lo);
                            let lim_pair = super::iso_fits::format_limits(cd.base_value, up, lo);
                            let tol_mm = (up - lo).abs();
                            ui.label(egui::RichText::new(format!("Δ {dev_pair} · Limits {lim_pair} · IT {tol_mm:.3} mm")).small());
                        }
                    } else {
                        ui_kit::text_row(ui, "Fit", &mut cd.tol_a, "H7");
                    }
                }
                _ => {}
            }
            let preview = cd.formatted();
            ui.add_space(Tokens::get().space_4);
            ui.label(egui::RichText::new(&preview).strong());
            ui.separator();
            let (cancel, save) = ui
                .horizontal(|ui| {
                    let cancel = ui_kit::button(ui, tr!("ui.cancel"), Button::Normal).clicked();
                    let save = ui_kit::button(ui, tr!("ui.heading_ok"), Button::Normal).clicked();
                    (cancel, save)
                })
                .inner;
            (cancel, save, preview)
        });
        if cancel {
            close_panel(app);
        } else if save {
            match app.run("drawing.note.edit", json!({"note": ids::encode(id), "set": {"content": formatted}})) {
                Ok(_) => {
                    close_panel(app);
                }
                Err(error) => app.set_status(error, true),
            }
        }
        return;
    }
    let (cancel, save) = super::inset(ui, |ui| {
        let mut valid = false;
        if let Some(draft) = app.drawing_workspace.note.as_mut() {
            if draft.fields {
                ui_kit::text(ui, tr!("ui.drawing_note.fields"), ui_kit::Text::Note("drawing_note_fields"));
                valid = true;
            } else {
                let field = ui_kit::multiline_text_field(ui, tr!("ui.drawing_panel.text"), ui.scope_id().with("note_text"), &mut draft.text);
                crate::scenario::publish_rect("drawing:note:text", field.rect);
                valid = ready(&draft.text);
            }
            let mut labels = ALIGNS.map(|(_, _, key, _)| solidcraft_ui_text::tr_by_id(key)).to_vec();
            let mut targets = ALIGNS.map(|(.., target)| target).to_vec();
            if draft.legacy {
                labels.push(tr!("ui.drawing_note.align_saved"));
                targets.push("drawing:note:align:saved");
            }
            // The entry for the layout a note was saved with is selected until another is chosen; choosing
            // Centre then is per-line centring, a different layout.
            let saved = ALIGNS.len();
            let shown = draft.align.and_then(|shown| ALIGNS.iter().position(|(align, ..)| *align == shown)).unwrap_or(saved);
            let mut index = shown;
            ui_kit::row(ui, tr!("ui.drawing_note.align"), |ui| {
                ui_kit::segmented(ui, &mut index, &labels, ui_kit::Segments { targets: &targets, ..Default::default() })
            });
            if index != shown {
                draft.align = ALIGNS.get(index).map(|(align, ..)| *align);
            }
            // Empty: each line is as long as its text. A width wraps its lines between words, as
            // the preview shows while it is placed.
            ui_kit::text_row(ui, tr!("ui.drawing_note.wrap"), &mut draft.wrap, tr!("ui.drawing_note.wrap_none"));
            let wrap = wrap_mm(&draft.wrap);
            if wrap.is_err() {
                ui_kit::text(ui, tr!("ui.drawing_note.wrap_range"), ui_kit::Text::Error("drawing_note_wrap_range"));
            }
            valid &= wrap.is_ok();
            if selected.is_none() {
                let key = if draft.leader_mode {
                    if draft.leader_anchor.is_none() { "ui.drawing_leader.pick_anchor" } else { "ui.drawing_leader.place_text" }
                } else {
                    "ui.drawing_note.place"
                };
                ui_kit::text(ui, solidcraft_ui_text::tr_by_id(key), ui_kit::Text::Note(key));
            }
        }
        ui.separator();
        ui.horizontal(|ui| {
            let cancel = ui_kit::button(ui, tr!("ui.cancel"), Button::Normal).clicked();
            let save = selected.is_some() && ui.add_enabled_ui(valid, |ui| ui_kit::button(ui, tr!("ui.heading_ok"), Button::Normal)).inner.clicked();
            (cancel, save)
        })
        .inner
    });
    if cancel {
        close_panel(app);
    } else if save
        && let Some(id) = selected
        && let Some(draft) = app.drawing_workspace.note.as_ref()
    {
        let Some(saved) = draft.saved.as_deref() else { return };
        let mut set = json!({});
        if !draft.fields && plain_text(saved).as_deref() != Some(draft.text.as_str()) {
            set["content"] = json!(draft.text);
        }
        if let Some(align) = draft.align.filter(|align| Some(*align) != saved.align) {
            set["align"] = json!(word(align));
        }
        if let Ok(width) = wrap_mm(&draft.wrap)
            && width != saved.wrap_mm
        {
            set["wrap_mm"] = json!(width);
        }
        let params = json!({"note": ids::encode(id), "set": set});
        match app.run("drawing.note.edit", params) {
            Ok(_) => {
                close_panel(app);
            }
            Err(error) => app.set_status(error, true),
        }
    }
}

pub(crate) fn on_sheet(
    app: &mut SolveApp,
    painter: &egui::Painter,
    at: crate::drawing_sheet_page::OnScreen,
    point: Vec2,
    sheet: u64,
    band: f64,
    clicked: bool,
) {
    let leader_step = app.drawing_workspace.note.as_ref().is_some_and(|d| d.leader_mode && d.leader_anchor.is_none());
    if leader_step {
        if let Some((_, hovered)) = super::edge_pick::hovered(app, at, sheet, point, band, false) {
            super::edge_pick::paint_pick(painter, at, hovered.shape, &hovered.stroke);
        }
        if clicked {
            match super::edge_pick::pick(app, sheet, point, band, true) {
                Ok(Some((view, picked))) => {
                    if let Some(draft) = app.drawing_workspace.note.as_mut() {
                        draft.leader_anchor = Some((view, picked));
                    }
                }
                Ok(None) => app.set_status(solidcraft_ui_text::tr_by_id("ui.drawing_leader.pick_anchor").to_string(), true),
                Err(error) => app.set_status(error, true),
            }
        }
        return;
    }
    if !app.drawing_workspace.note.as_ref().is_some_and(|draft| ready(&draft.text) && wrap_mm(&draft.wrap).is_ok()) {
        return;
    }
    let Some(mut draft) = app.drawing_workspace.note.take() else { return };
    if let Some((view, ref picked)) = draft.leader_anchor {
        let accent = Tokens::get().accent;
        super::edge_pick::paint_pick(painter, at, picked.shape, &picked.stroke);
        let tip = match picked.shape {
            super::edge_pick::Shape::Straight([a, b]) => Vec2::new((a.x + b.x) * 0.5, (a.y + b.y) * 0.5),
            super::edge_pick::Shape::Round(c) => c,
            super::edge_pick::Shape::Other => point,
        };
        painter.line_segment([at.screen(tip), at.screen(point)], egui::Stroke::new(1.5, accent));
        let wrap = wrap_mm(&draft.wrap).ok().flatten();
        let centre = app.session.drawing("drawing.inspect").ok().and_then(|d| d.view_centre(view).ok()).unwrap_or(Vec2::ZERO);
        let mut params = json!({
            "anchor": {"edge": {"view": ids::encode(view), "edge": picked.edge()}},
            "at": [point.x - centre.x, point.y - centre.y],
            "content": draft.text,
            "align": draft.align.map(word),
        });
        if let Some(width) = wrap {
            params["wrap_mm"] = json!(width);
        }
        app.drawing_workspace.note = Some(draft);
        if clicked {
            match app.run("drawing.note.add", params) {
                Ok(_) => {
                    close_panel(app);
                }
                Err(error) => app.set_status(error, true),
            }
        }
        return;
    }
    let wrap = wrap_mm(&draft.wrap).ok().flatten();
    let mut params = json!({"anchor":{"sheet":ids::encode(sheet)}, "at":[point.x, point.y], "content":draft.text, "align": draft.align.map(word)});
    if let Some(width) = wrap {
        params["wrap_mm"] = json!(width);
    }
    // The note as the sheet will draw it once placed: its own group, in the drawing's lettering, at
    // its paper size, in the accent colour as every preview on the sheet is.
    let fresh = draft.shown.as_ref().is_some_and(|(text, at, on, align, width, _)| {
        *text == draft.text && *at == point && *on == sheet && *align == draft.align && *width == wrap
    });
    if !fresh {
        let marks = solidcraft_engine::drawing_scene::note_preview_scene(&app.session, &params)
            .ok()
            .map(|scene| crate::drawing_sheet_page::Marks::of(&scene, 0, PREVIEW_TOLERANCE_MM));
        draft.shown = Some((draft.text.clone(), point, sheet, draft.align, wrap, marks));
    }
    if let Some((.., Some(marks))) = &draft.shown {
        at.paint_preview(painter, marks, Vec2::ZERO, Tokens::get().accent);
    }
    app.drawing_workspace.note = Some(draft);
    if clicked {
        match app.run("drawing.note.add", params) {
            Ok(_) => {
                close_panel(app);
            }
            Err(error) => app.set_status(error, true),
        }
    }
}

#[cfg(test)]
mod wrap_tests {
    use super::wrap_mm;

    #[test]
    fn a_wrap_width_is_a_number_with_or_without_its_unit_and_only_an_empty_field_clears_it() {
        assert_eq!(wrap_mm(""), Ok(None));
        assert_eq!(wrap_mm("   "), Ok(None));
        assert_eq!(wrap_mm("90"), Ok(Some(90.0)));
        assert_eq!(wrap_mm(" 90 mm "), Ok(Some(90.0)));
        assert_eq!(wrap_mm("90mm"), Ok(Some(90.0)));
        assert_eq!(wrap_mm("62,5 mm"), Ok(Some(62.5)));
        // The unit alone, or twice, is a mistake, not a request to take the width away.
        assert_eq!(wrap_mm("mm"), Err(()));
        assert_eq!(wrap_mm(" mm "), Err(()));
        assert_eq!(wrap_mm("10mmmm"), Err(()));
        assert_eq!(wrap_mm("ten"), Err(()));
        assert_eq!(wrap_mm("0"), Err(()));
    }
}
