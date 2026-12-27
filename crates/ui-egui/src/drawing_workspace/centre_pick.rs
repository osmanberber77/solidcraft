//! Picking red dashed pitch circles (`centre_circles`), manual centre lines (`centre_lines`), and
//! centre mark crosshairs (`centre_marks`) inside the Drawing Dimension tool.
//!
//! Lets users dimension bolt-circle diameters/radii (`Ø` / `R`) and angles between centre lines
//! (such as main axis to a bolt-hole radial line) directly on the sheet.

use cad_values::{Vec2, Vec3};
use serde_json::json;
use solidcraft_engine::doc::ids;
use solidcraft_engine::drawing_view;
use solidcraft_engine::geom::{PlaneGeom, Vec2Geom, Vec3Geom};
use solidcraft_theme::Tokens;

use crate::SolveApp;
use crate::drawing_sheet_page::OnScreen;

/// A pickable centre annotation on a drawing sheet.
#[derive(Clone, Debug)]
pub(super) enum CentreHit {
    /// A bolt/pitch circle through 3+ holes.
    PitchCircle {
        view: u64,
        /// Centre in sheet paper mm.
        centre: Vec2,
        /// Radius in sheet paper mm.
        radius_paper: f64,
        /// Radius in model mm.
        radius_model: f64,
    },
    /// A straight centre-line segment (manual centre line, radial pitch-circle tick, or centre-mark arm).
    Line {
        view: u64,
        /// Segment endpoints in sheet paper mm.
        a: Vec2,
        b: Vec2,
    },
    /// A cosmetic thread's limit line (so the user can pick and dimension thread length).
    ThreadLimit {
        view: u64,
        /// Limit-line endpoints in sheet paper mm.
        a: Vec2,
        b: Vec2,
        /// Thread axis endpoints on sheet paper mm.
        span_start: Vec2,
        span_end: Vec2,
        /// Outer radius in sheet paper mm.
        radius_paper: f64,
        /// Thread length in model mm.
        length_model: f64,
    },
}

impl CentreHit {
    pub(super) fn view(&self) -> u64 {
        match self {
            CentreHit::PitchCircle { view, .. } | CentreHit::Line { view, .. } | CentreHit::ThreadLimit { view, .. } => *view,
        }
    }

    pub(super) fn same(&self, other: &CentreHit) -> bool {
        match (self, other) {
            (CentreHit::PitchCircle { view: va, centre: ca, radius_paper: ra, .. }, CentreHit::PitchCircle { view: vb, centre: cb, radius_paper: rb, .. }) => {
                va == vb && ca.dist(*cb) < 1e-2 && (ra - rb).abs() < 1e-2
            }
            (CentreHit::Line { view: va, a: a0, b: a1 }, CentreHit::Line { view: vb, a: b0, b: b1 })
            | (CentreHit::ThreadLimit { view: va, a: a0, b: a1, .. }, CentreHit::ThreadLimit { view: vb, a: b0, b: b1, .. }) => {
                va == vb && ((a0.dist(*b0) < 1e-2 && a1.dist(*b1) < 1e-2) || (a0.dist(*b1) < 1e-2 && a1.dist(*b0) < 1e-2))
            }
            _ => false,
        }
    }

    /// Paints the hovered or selected centre annotation in the accent colour.
    pub(super) fn paint(&self, painter: &egui::Painter, at: OnScreen) {
        let stroke = egui::Stroke::new(2.2, Tokens::get().accent);
        match self {
            CentreHit::PitchCircle { centre, radius_paper, .. } => {
                let c = at.screen(*centre);
                let r = (*radius_paper * super::edge_pick::at_scale(at)) as f32;
                painter.circle_stroke(c, r, stroke);
            }
            CentreHit::Line { a, b, .. } | CentreHit::ThreadLimit { a, b, .. } => {
                painter.line_segment([at.screen(*a), at.screen(*b)], stroke);
            }
        }
    }
}

/// Finds the nearest pitch circle or centre line on `sheet` within `band_mm` of `point`.
pub(super) fn pick(app: &SolveApp, sheet: u64, point: Vec2, band_mm: f64, only_view: Option<u64>) -> Option<CentreHit> {
    let drawing = app.session.drawing("drawing.inspect").ok()?;
    let mut best: Option<(f64, CentreHit)> = None;
    let mut consider = |dist: f64, hit: CentreHit| {
        if dist <= band_mm && best.as_ref().is_none_or(|(d, _)| dist < *d) {
            best = Some((dist, hit));
        }
    };

    for view in drawing.views.iter().filter(|v| v.sheet == sheet && only_view.is_none_or(|only| v.id == only)) {
        let Ok(resolved) = drawing.resolve_view(view.id) else { continue };
        let Ok(centre) = drawing.view_centre(view.id) else { continue };
        let Ok(on) = drawing_view::on_sheet(&app.session, drawing, view.id, "drawing.inspect") else { continue };
        let Ok(frame) = drawing_view::view_frame(&resolved, &on.extents.model, centre, "drawing.inspect") else { continue };
        let scale = resolved.scale.value.factor();

        // 1. Pitch circles and their radial hole centre lines.
        let cc_ids: Vec<u64> = drawing.centre_circles.iter().filter(|c| c.view == view.id).map(|c| c.id).collect();
        if !cc_ids.is_empty()
            && let Ok(circles) = app.session.doc.resolve_centre_circles(&app.session.model, drawing, &cc_ids)
        {
            for (record, res) in drawing.centre_circles.iter().filter(|c| c.view == view.id).zip(circles) {
                let Some(circle) = res.circle else { continue };
                let c_paper = frame.to_paper(circle.centre);
                let r_paper = circle.radius_mm * scale;
                let dist_ring = (point.dist(c_paper) - r_paper).abs();
                consider(
                    dist_ring,
                    CentreHit::PitchCircle { view: view.id, centre: c_paper, radius_paper: r_paper, radius_model: circle.radius_mm },
                );
                // Radial tick lines through each hole on the bolt circle.
                for (hole_c, hole_r) in &circle.holes {
                    let h_paper = frame.to_paper(*hole_c);
                    let dir = (h_paper - c_paper).normalized().unwrap_or(Vec2::new(1.0, 0.0));
                    let ext = hole_r * scale + record.overshoot_mm;
                    let a = h_paper - dir * ext;
                    let b = h_paper + dir * ext;
                    let dist = seg_dist(a, b, point);
                    consider(dist, CentreHit::Line { view: view.id, a, b });
                }
            }
        }

        // 2. Manual centre lines.
        let cl_ids: Vec<u64> = drawing.centre_lines.iter().filter(|l| l.view == view.id).map(|l| l.id).collect();
        if !cl_ids.is_empty()
            && let Ok(lines) = app.session.doc.resolve_centre_lines(&app.session.model, drawing, &cl_ids)
        {
            for (record, res) in drawing.centre_lines.iter().filter(|l| l.view == view.id).zip(lines) {
                let Some([pa, pb]) = res.points else { continue };
                let a = frame.to_paper(pa);
                let b = frame.to_paper(pb);
                let dir = (b - a).normalized().unwrap_or(Vec2::new(1.0, 0.0));
                let [ea, eb] = record.ends();
                let a_ext = a - dir * ea;
                let b_ext = b + dir * eb;
                consider(seg_dist(a_ext, b_ext, point), CentreHit::Line { view: view.id, a: a_ext, b: b_ext });
            }
        }

        // 3. Centre mark crosshairs (horizontal & vertical arms).
        let cm_ids: Vec<u64> = drawing.centre_marks.iter().filter(|m| m.view == view.id).map(|m| m.id).collect();
        if !cm_ids.is_empty()
            && let Ok(marks) = app.session.doc.resolve_centre_marks(&app.session.model, drawing, &cm_ids)
        {
            for (record, res) in drawing.centre_marks.iter().filter(|m| m.view == view.id).zip(marks) {
                let (Some(mc), Some(mr)) = (res.centre, res.radius_mm) else { continue };
                let c_paper = frame.to_paper(mc);
                let [epx, epy, enx, eny] = record.ends();
                let r_paper = mr * scale;
                let hx_a = Vec2::new(c_paper.x - r_paper - enx, c_paper.y);
                let hx_b = Vec2::new(c_paper.x + r_paper + epx, c_paper.y);
                let hy_a = Vec2::new(c_paper.x, c_paper.y - r_paper - eny);
                let hy_b = Vec2::new(c_paper.x, c_paper.y + r_paper + epy);
                consider(seg_dist(hx_a, hx_b, point), CentreHit::Line { view: view.id, a: hx_a, b: hx_b });
                consider(seg_dist(hy_a, hy_b, point), CentreHit::Line { view: view.id, a: hy_a, b: hy_b });
            }
        }

        // 4. Cosmetic thread limit lines (for side-on thread length dimensioning).
        let state = app.session.model.state();
        let view_normal = resolved.basis.normal();
        for info in &state.threads {
            let Some(axis) = info.axis.vec().normalized() else { continue };
            if axis.dot(view_normal).abs() > 0.1 {
                continue;
            }
            let p_start = frame.to_paper(info.axis_point + axis * info.start);
            let p_end = frame.to_paper(info.axis_point + axis * info.end);
            let seg = p_end - p_start;
            let seg_len = seg.len();
            if seg_len < 1e-4 {
                continue;
            }
            let u = seg * (1.0 / seg_len);
            let perp = Vec2::new(-u.y, u.x);
            let r_paper = info.radius.max(info.major_diameter * 0.5) * scale;
            let length_model = (info.end - info.start).abs();
            for p_lim in [p_start, p_end] {
                let a = p_lim - perp * r_paper;
                let b = p_lim + perp * r_paper;
                consider(
                    seg_dist(a, b, point),
                    CentreHit::ThreadLimit {
                        view: view.id,
                        a,
                        b,
                        span_start: p_start,
                        span_end: p_end,
                        radius_paper: r_paper,
                        length_model,
                    },
                );
            }
        }
    }

    best.map(|(_, hit)| hit)
}

fn seg_dist(a: Vec2, b: Vec2, p: Vec2) -> f64 {
    let ab = b - a;
    let len2 = ab.x * ab.x + ab.y * ab.y;
    if len2 < 1e-12 {
        return p.dist(a);
    }
    let t = (((p.x - a.x) * ab.x + (p.y - a.y) * ab.y) / len2).clamp(0.0, 1.0);
    p.dist(Vec2::new(a.x + ab.x * t, a.y + ab.y * t))
}

/// Computes the smaller angle (in degrees) between two intersecting centre lines, and their vertex.
pub(super) fn angle_between(a: &CentreHit, b: &CentreHit) -> Option<(Vec2, f64, Vec2, Vec2)> {
    let (CentreHit::Line { a: a0, b: a1, .. }, CentreHit::Line { a: b0, b: b1, .. }) = (a, b) else { return None };
    let da = (*a1 - *a0).normalized()?;
    let db = (*b1 - *b0).normalized()?;
    let denom = da.x * db.y - da.y * db.x;
    if denom.abs() < 1e-6 {
        return None;
    }
    let ab = *b0 - *a0;
    let t = (ab.x * db.y - ab.y * db.x) / denom;
    let vertex = *a0 + da * t;
    let dot = (da.x * db.x + da.y * db.y).clamp(-1.0, 1.0);
    let deg = dot.abs().acos().to_degrees();
    Some((vertex, deg, da, db))
}

/// Paper-space dimensioning constants matching `drawing_dimension_paper.rs` (ISO 129-1).
const ARROW_LEN_MM: f64 = 3.0;
const ARROW_HALF_ANGLE_RAD: f64 = std::f64::consts::PI / 18.0; // full angle = PI / 9
const GAP_MM: f64 = 1.0;
const OVERSHOOT_MM: f64 = 2.0;
const TEXT_MM: f64 = 3.5;
const LINE_WIDTH_MM: f64 = 0.25;
const SHOULDER_MM: f64 = 14.0;

fn arrow_half_width_mm() -> f64 {
    ARROW_LEN_MM * ARROW_HALF_ANGLE_RAD.tan()
}

fn dim_stroke(at_screen: OnScreen, color: egui::Color32) -> egui::Stroke {
    let width = (LINE_WIDTH_MM * super::edge_pick::at_scale(at_screen)).max(1.0) as f32;
    egui::Stroke::new(width, color)
}

fn preview_font(at_screen: OnScreen) -> egui::FontId {
    let size = (TEXT_MM * super::edge_pick::at_scale(at_screen)).clamp(6.0, 200.0) as f32;
    egui::FontId::proportional(size)
}

/// Persistent graphic lines drawn for placed pitch-circle, centre-line angle, and thread-length
/// callouts so they show real leaders, arcs, extension lines, and arrowheads on the sheet.
/// Anchored to `(drawing, sheet, view, note_id)` with view-relative offset tracking so moving a
/// view moves the lines, switching drawings never shows ghost lines, and undoing or deleting the
/// note hides its lines immediately.
#[derive(Clone, Debug)]
pub(crate) struct PlacedCentreDim {
    drawing: u64,
    sheet: u64,
    view: u64,
    note_id: Option<u64>,
    /// The view's paper centre when this callout was placed; deltas move all geometry with the view.
    placed_view_centre: Vec2,
    kind: PlacedKind,
}

#[derive(Clone, Debug)]
enum PlacedKind {
    PitchCircle { centre: Vec2, radius_paper: f64, pointer: Vec2 },
    Angle { vertex: Vec2, da: Vec2, db: Vec2, seg_a: [Vec2; 2], seg_b: [Vec2; 2], pointer: Vec2 },
    ThreadLength { span_start: Vec2, span_end: Vec2, radius_paper: f64, pointer: Vec2 },
}

/// Colour used for placed dimension lines (matches SolidCraft's sheet dimension lines).
fn placed_color() -> egui::Color32 {
    egui::Color32::from_rgb(0, 128, 64)
}

/// Metadata stored on a placed centre-pick dimension so editing it opens a Dimension/Tolerance editor
/// instead of a plain Note box.
#[derive(Clone, Copy, Debug)]
pub(super) struct CentreDimMeta {
    pub(super) is_angle: bool,
    pub(super) is_pitch_circle: bool,
    pub(super) value_model: f64,
}

/// Returns the centre-dimension metadata for `note_id`, if this note belongs to a pitch-circle,
/// centre-line angle, or thread-length dimension.
pub(super) fn centre_dim_meta(app: &SolveApp, note_id: u64) -> Option<CentreDimMeta> {
    let found = app.drawing_workspace.placed_centre_dims.iter().find(|d| d.note_id == Some(note_id))?;
    Some(match found.kind {
        PlacedKind::PitchCircle { .. } => CentreDimMeta { is_angle: false, is_pitch_circle: true, value_model: 0.0 },
        PlacedKind::Angle { .. } => CentreDimMeta { is_angle: true, is_pitch_circle: false, value_model: 0.0 },
        PlacedKind::ThreadLength { .. } => CentreDimMeta { is_angle: false, is_pitch_circle: false, value_model: 0.0 },
    })
}

/// Decodes the created note id from a `drawing.note.add` command reply, if present.
fn reply_note_id(reply: &serde_json::Value) -> Option<u64> {
    reply.get("note").and_then(serde_json::Value::as_str).and_then(ids::decode)
}

/// Paints all placed centre-pick dimension lines (leaders, arcs, extension lines, arrowheads) on `sheet`.
pub(crate) fn paint_placed(app: &SolveApp, painter: &egui::Painter, at_screen: OnScreen, sheet: u64) {
    let Ok(drawing) = app.session.drawing("drawing.inspect") else { return };
    let color = placed_color();
    for item in app.drawing_workspace.placed_centre_dims.iter().filter(|d| d.drawing == drawing.id && d.sheet == sheet) {
        if let Some(note_id) = item.note_id
            && drawing.notes.index_of(note_id).is_none()
        {
            continue;
        }
        let Ok(current_centre) = drawing.view_centre(item.view) else { continue };
        let delta = current_centre - item.placed_view_centre;
        match &item.kind {
            PlacedKind::PitchCircle { centre, radius_paper, pointer } => {
                paint_pitch_circle_geometry(painter, at_screen, *centre + delta, *radius_paper, *pointer + delta, color, None);
            }
            PlacedKind::Angle { vertex, da, db, seg_a, seg_b, pointer } => {
                let sa = [seg_a[0] + delta, seg_a[1] + delta];
                let sb = [seg_b[0] + delta, seg_b[1] + delta];
                paint_angle_geometry(painter, at_screen, *vertex + delta, *da, *db, sa, sb, *pointer + delta, color, None);
            }
            PlacedKind::ThreadLength { span_start, span_end, radius_paper, pointer } => {
                paint_thread_length_geometry(painter, at_screen, *span_start + delta, *span_end + delta, *radius_paper, *pointer + delta, color, None);
            }
        }
    }
}

/// Formats a pitch-circle callout (`Ø...` or `R...`) and places it as a note on the view,
/// recording its leader line and arrowhead for rendering on the sheet.
pub(super) fn place_pitch_circle_note(app: &mut SolveApp, sheet: u64, hit: &CentreHit, at: Vec2, diameter: bool) -> bool {
    let CentreHit::PitchCircle { view, centre, radius_paper, radius_model } = hit else { return false };
    let Some((drawing_id, view_centre)) =
        app.session.drawing("drawing.note.add").ok().and_then(|d| Some((d.id, d.view_centre(*view).ok()?)))
    else {
        return false;
    };
    let label = if diameter {
        format!("Ø{:.2}", radius_model * 2.0)
    } else {
        format!("R{:.2}", radius_model)
    };
    let shoulder_dir = if at.x >= centre.x { 1.0 } else { -1.0 };
    // `drawing.note.add` places `at.y` at the text's vertical centre (`box_centre`), so lift by
    // `GAP_MM + TEXT_MM * 0.5` so the bottom of the glyphs clears the horizontal shoulder cleanly.
    let text_anchor = Vec2::new(at.x + shoulder_dir * (SHOULDER_MM * 0.5), at.y + GAP_MM + TEXT_MM * 0.5);
    let rel = text_anchor - view_centre;
    let params = json!({
        "anchor": {"view": ids::encode(*view)},
        "at": [rel.x, rel.y],
        "content": label,
        "align": "centre",
    });
    match app.run("drawing.note.add", params) {
        Ok(reply) => {
            app.drawing_workspace.placed_centre_dims.push(PlacedCentreDim {
                drawing: drawing_id,
                sheet,
                view: *view,
                note_id: reply_note_id(&reply),
                placed_view_centre: view_centre,
                kind: PlacedKind::PitchCircle { centre: *centre, radius_paper: *radius_paper, pointer: at },
            });
            true
        }
        Err(error) => {
            app.set_status(error, true);
            false
        }
    }
}

/// Computes the angular sweep `(ra, ang_a, sweep)` for an angle dimension facing `pointer`.
fn angle_arc_params(vertex: Vec2, da: Vec2, db: Vec2, pointer: Vec2) -> Option<(f64, Vec2, Vec2, f64, f64)> {
    let vp = pointer - vertex;
    let radius = vp.len();
    if radius < 1e-3 {
        return None;
    }
    let v_unit = vp * (1.0 / radius);
    let ra = if da.x * v_unit.x + da.y * v_unit.y >= 0.0 { da } else { Vec2::new(-da.x, -da.y) };
    let rb = if db.x * v_unit.x + db.y * v_unit.y >= 0.0 { db } else { Vec2::new(-db.x, -db.y) };
    let ang_a = ra.y.atan2(ra.x);
    let ang_b = rb.y.atan2(rb.x);
    let mut sweep = ang_b - ang_a;
    while sweep > std::f64::consts::PI {
        sweep -= std::f64::consts::TAU;
    }
    while sweep < -std::f64::consts::PI {
        sweep += std::f64::consts::TAU;
    }
    Some((radius, ra, rb, ang_a, sweep))
}

/// Places an angular callout note between two intersecting centre lines on the view,
/// recording its arc, extension lines, and arrowheads for rendering on the sheet.
pub(super) fn place_angle_note(app: &mut SolveApp, sheet: u64, a: &CentreHit, b: &CentreHit, at: Vec2) -> bool {
    let (CentreHit::Line { a: a0, b: a1, .. }, CentreHit::Line { a: b0, b: b1, .. }) = (a, b) else { return false };
    let Some((vertex, deg, da, db)) = angle_between(a, b) else { return false };
    let view = a.view();
    let Some((drawing_id, view_centre)) =
        app.session.drawing("drawing.note.add").ok().and_then(|d| Some((d.id, d.view_centre(view).ok()?)))
    else {
        return false;
    };
    let label = format!("{deg:.1}°");
    let text_pos = if let Some((radius, _, _, ang_a, sweep)) = angle_arc_params(vertex, da, db, at) {
        let mid_ang = ang_a + sweep * 0.5;
        let dir = Vec2::new(mid_ang.cos(), mid_ang.sin());
        // Add half-width clearance along X for horizontal note text so the arc never clips its bottom.
        let half_w = label.chars().count() as f64 * TEXT_MM * 0.32;
        let half_h = TEXT_MM * 0.5;
        let clear = (dir.x.abs() * half_w + dir.y.abs() * half_h) + GAP_MM;
        vertex + dir * (radius + clear)
    } else {
        at
    };
    let rel = text_pos - view_centre;
    let params = json!({
        "anchor": {"view": ids::encode(view)},
        "at": [rel.x, rel.y],
        "content": label,
        "align": "centre",
    });
    match app.run("drawing.note.add", params) {
        Ok(reply) => {
            app.drawing_workspace.placed_centre_dims.push(PlacedCentreDim {
                drawing: drawing_id,
                sheet,
                view,
                note_id: reply_note_id(&reply),
                placed_view_centre: view_centre,
                kind: PlacedKind::Angle { vertex, da, db, seg_a: [*a0, *a1], seg_b: [*b0, *b1], pointer: at },
            });
            true
        }
        Err(error) => {
            app.set_status(error, true);
            false
        }
    }
}

/// Paints a filled ISO arrowhead in paper millimetres (tip at `tip`, pointing along unit `dir`).
fn paint_arrowhead_paper(painter: &egui::Painter, at_screen: OnScreen, tip: Vec2, dir: Vec2, color: egui::Color32) {
    let perp = Vec2::new(-dir.y, dir.x);
    let base = tip - dir * ARROW_LEN_MM;
    let half_w = arrow_half_width_mm();
    let pts = vec![
        at_screen.screen(tip),
        at_screen.screen(base + perp * half_w),
        at_screen.screen(base - perp * half_w),
    ];
    painter.add(egui::Shape::convex_polygon(pts, color, egui::Stroke::NONE));
}

/// Paints a live preview of a pitch-circle diameter/radius callout while moving the pointer.
pub(super) fn paint_pitch_circle_preview(painter: &egui::Painter, at_screen: OnScreen, hit: &CentreHit, pointer: Vec2, diameter: bool) {
    let CentreHit::PitchCircle { centre, radius_paper, radius_model, .. } = hit else { return };
    let label = if diameter { format!("Ø{:.2}", radius_model * 2.0) } else { format!("R{:.2}", radius_model) };
    paint_pitch_circle_geometry(painter, at_screen, *centre, *radius_paper, pointer, Tokens::get().accent, Some(&label));
}

fn paint_pitch_circle_geometry(
    painter: &egui::Painter,
    at_screen: OnScreen,
    centre: Vec2,
    radius_paper: f64,
    pointer: Vec2,
    color: egui::Color32,
    label: Option<&str>,
) {
    let dir = (pointer - centre).normalized().unwrap_or(Vec2::new(1.0, 0.0));
    let anchor = centre + dir * radius_paper;
    let shoulder_dir = if pointer.x >= centre.x { 1.0 } else { -1.0 };
    let end = Vec2::new(pointer.x + shoulder_dir * SHOULDER_MM, pointer.y);
    let stroke = dim_stroke(at_screen, color);

    let arrow_vec = anchor - pointer;
    let arrow_len = arrow_vec.len();
    if arrow_len > 1e-4 {
        let arrow_dir = arrow_vec * (1.0 / arrow_len);
        let line_start = if arrow_len > ARROW_LEN_MM { anchor - arrow_dir * ARROW_LEN_MM } else { anchor };
        painter.line_segment([at_screen.screen(line_start), at_screen.screen(pointer)], stroke);
        paint_arrowhead_paper(painter, at_screen, anchor, arrow_dir, color);
    }
    painter.line_segment([at_screen.screen(pointer), at_screen.screen(end)], stroke);
    if let Some(label) = label {
        let text_pos = at_screen.screen(Vec2::new((pointer.x + end.x) * 0.5, pointer.y + GAP_MM + TEXT_MM * 0.5));
        painter.text(text_pos, egui::Align2::CENTER_CENTER, label, preview_font(at_screen), color);
    }
}

/// Paints a live preview of the angle between two centre lines while moving the pointer.
pub(super) fn paint_angle_preview(painter: &egui::Painter, at_screen: OnScreen, a: &CentreHit, b: &CentreHit, pointer: Vec2) {
    let (CentreHit::Line { a: a0, b: a1, .. }, CentreHit::Line { a: b0, b: b1, .. }) = (a, b) else { return };
    let Some((vertex, deg, da, db)) = angle_between(a, b) else { return };
    let label = format!("{deg:.1}°");
    paint_angle_geometry(painter, at_screen, vertex, da, db, [*a0, *a1], [*b0, *b1], pointer, Tokens::get().accent, Some(&label));
}

#[allow(clippy::too_many_arguments)]
fn paint_angle_geometry(
    painter: &egui::Painter,
    at_screen: OnScreen,
    vertex: Vec2,
    da: Vec2,
    db: Vec2,
    seg_a: [Vec2; 2],
    seg_b: [Vec2; 2],
    pointer: Vec2,
    color: egui::Color32,
    label: Option<&str>,
) {
    let Some((radius, ra, rb, ang_a, sweep)) = angle_arc_params(vertex, da, db, pointer) else { return };
    let stroke = dim_stroke(at_screen, color);

    // Draw thin extension lines from each picked centre-line segment out past the arc
    // (ISO 129-1: gap past segment end, overshoot past the dimension arc).
    for (ray, seg) in [(ra, seg_a), (rb, seg_b)] {
        let max_t = seg.iter().map(|p| (*p - vertex).dot(ray)).fold(0.0_f64, f64::max);
        if radius > max_t - 0.1 {
            let ext_start = vertex + ray * (max_t + GAP_MM).min(radius);
            let ext_end = vertex + ray * (radius + OVERSHOOT_MM);
            painter.line_segment([at_screen.screen(ext_start), at_screen.screen(ext_end)], stroke);
        } else {
            let ext_start = vertex + ray * radius;
            let ext_end = vertex + ray * (radius + OVERSHOOT_MM);
            painter.line_segment([at_screen.screen(ext_start), at_screen.screen(ext_end)], stroke);
        }
    }

    // Trim arc ends back to arrowhead bases so strokes never poke inside filled triangles.
    let arrow_sweep = (ARROW_LEN_MM / radius).min(sweep.abs() * 0.45) * sweep.signum();
    let trim_a = ang_a + arrow_sweep;
    let trim_b = ang_a + sweep - arrow_sweep;
    let steps = 32;
    let arc_pts: Vec<egui::Pos2> = (0..=steps)
        .map(|i| {
            let t = i as f64 / steps as f64;
            let ang = trim_a + (trim_b - trim_a) * t;
            at_screen.screen(vertex + Vec2::new(ang.cos(), ang.sin()) * radius)
        })
        .collect();
    painter.add(egui::Shape::line(arc_pts, stroke));

    let sign = if sweep >= 0.0 { 1.0 } else { -1.0 };
    let tip_a = vertex + Vec2::new(ang_a.cos(), ang_a.sin()) * radius;
    let dir_a = Vec2::new(ang_a.sin() * sign, -ang_a.cos() * sign);
    paint_arrowhead_paper(painter, at_screen, tip_a, dir_a, color);

    let ang_b = ang_a + sweep;
    let tip_b = vertex + Vec2::new(ang_b.cos(), ang_b.sin()) * radius;
    let dir_b = Vec2::new(-ang_b.sin() * sign, ang_b.cos() * sign);
    paint_arrowhead_paper(painter, at_screen, tip_b, dir_b, color);

    if let Some(label) = label {
        let mid_ang = ang_a + sweep * 0.5;
        let text_at = at_screen.screen(vertex + Vec2::new(mid_ang.cos(), mid_ang.sin()) * (radius + GAP_MM + TEXT_MM * 0.5));
        painter.text(text_at, egui::Align2::CENTER_CENTER, label, preview_font(at_screen), color);
    }
}

/// Places a thread-length callout note for a picked cosmetic thread limit line,
/// recording its extension lines, dimension line, and arrowheads for rendering on the sheet.
pub(super) fn place_thread_length_note(app: &mut SolveApp, sheet: u64, hit: &CentreHit, at: Vec2) -> bool {
    let CentreHit::ThreadLimit { view, span_start, span_end, radius_paper, length_model, .. } = hit else { return false };
    let Some((drawing_id, view_centre)) =
        app.session.drawing("drawing.note.add").ok().and_then(|d| Some((d.id, d.view_centre(*view).ok()?)))
    else {
        return false;
    };
    let seg = *span_end - *span_start;
    let seg_len = seg.len();
    let label_str = format!("{length_model:.2}");
    let text_pos = if seg_len >= 1e-4 {
        let u = seg * (1.0 / seg_len);
        let perp = Vec2::new(-u.y, u.x);
        let off = (at - *span_start).dot(perp);
        let side = if off >= 0.0 { 1.0 } else { -1.0 };
        let dim_mid = (*span_start + *span_end) * 0.5 + perp * off;
        // Notes are always horizontal, so offset by the text's projected half-extent along `perp`
        // (half-width beside a vertical dimension line, half-height above a horizontal one).
        let half_w = label_str.chars().count() as f64 * TEXT_MM * 0.36;
        let half_h = TEXT_MM * 0.5;
        let clear = (perp.x.abs() * half_w + perp.y.abs() * half_h) + GAP_MM;
        dim_mid + perp * (side * clear)
    } else {
        at
    };
    let rel = text_pos - view_centre;
    let params = json!({
        "anchor": {"view": ids::encode(*view)},
        "at": [rel.x, rel.y],
        "content": label_str,
        "align": "centre",
    });
    match app.run("drawing.note.add", params) {
        Ok(reply) => {
            app.drawing_workspace.placed_centre_dims.push(PlacedCentreDim {
                drawing: drawing_id,
                sheet,
                view: *view,
                note_id: reply_note_id(&reply),
                placed_view_centre: view_centre,
                kind: PlacedKind::ThreadLength { span_start: *span_start, span_end: *span_end, radius_paper: *radius_paper, pointer: at },
            });
            true
        }
        Err(error) => {
            app.set_status(error, true);
            false
        }
    }
}

/// Paints a live preview of a cosmetic thread length dimension.
pub(super) fn paint_thread_length_preview(painter: &egui::Painter, at_screen: OnScreen, hit: &CentreHit, pointer: Vec2) {
    let CentreHit::ThreadLimit { span_start, span_end, radius_paper, length_model, .. } = hit else { return };
    let label = format!("{length_model:.2}");
    paint_thread_length_geometry(painter, at_screen, *span_start, *span_end, *radius_paper, pointer, Tokens::get().accent, Some(&label));
}

#[allow(clippy::too_many_arguments)]
fn paint_thread_length_geometry(
    painter: &egui::Painter,
    at_screen: OnScreen,
    span_start: Vec2,
    span_end: Vec2,
    radius_paper: f64,
    pointer: Vec2,
    color: egui::Color32,
    label: Option<&str>,
) {
    let seg = span_end - span_start;
    let seg_len = seg.len();
    if seg_len < 1e-4 {
        return;
    }
    let u = seg * (1.0 / seg_len);
    let perp = Vec2::new(-u.y, u.x);
    let off = (pointer - span_start).dot(perp);
    let side = if off >= 0.0 { 1.0 } else { -1.0 };
    let ext_start = span_start + perp * (side * (radius_paper + GAP_MM));
    let ext_end = span_end + perp * (side * (radius_paper + GAP_MM));
    let dim_start = span_start + perp * off;
    let dim_end = span_end + perp * off;
    let overshoot = side * OVERSHOOT_MM;
    let stroke = dim_stroke(at_screen, color);

    painter.line_segment([at_screen.screen(ext_start), at_screen.screen(dim_start + perp * overshoot)], stroke);
    painter.line_segment([at_screen.screen(ext_end), at_screen.screen(dim_end + perp * overshoot)], stroke);

    // Trim dimension line between arrowhead bases.
    if seg_len > ARROW_LEN_MM * 2.0 {
        let trim_start = dim_start + u * ARROW_LEN_MM;
        let trim_end = dim_end - u * ARROW_LEN_MM;
        painter.line_segment([at_screen.screen(trim_start), at_screen.screen(trim_end)], stroke);
    } else {
        painter.line_segment([at_screen.screen(dim_start), at_screen.screen(dim_end)], stroke);
    }
    paint_arrowhead_paper(painter, at_screen, dim_start, -u, color);
    paint_arrowhead_paper(painter, at_screen, dim_end, u, color);

    if let Some(label) = label {
        let half_w = label.chars().count() as f64 * TEXT_MM * 0.36;
        let half_h = TEXT_MM * 0.5;
        let clear = (perp.x.abs() * half_w + perp.y.abs() * half_h) + GAP_MM;
        let text_pos = at_screen.screen((dim_start + dim_end) * 0.5 + perp * (side * clear));
        painter.text(text_pos, egui::Align2::CENTER_CENTER, label, preview_font(at_screen), color);
    }
}

/// Unused helper guard so `Vec3` stays available for future 3D centre-line picking.
#[allow(dead_code)]
fn _keep(_: Vec3) {}
