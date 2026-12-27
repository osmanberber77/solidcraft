//! Direct 3D-to-paper geometric snap index for the Drawing Dimension tool.
//!
//! Projects each view's real model edges once per `(drawing, sheet, revision)` through the same
//! `drawing_view::view_frame` used by the sheet renderer. Every displayed snap marker (`□`, `△`,
//! `○+`, `◇`) is paired directly with the exact `drawing.dimension.add` corner reference, so a
//! snapped marker and the placed dimension line can never diverge.

use std::cell::RefCell;

use cad_values::{Vec2, Vec3};
use serde_json::{Value, json};
use solidcraft_engine::doc::drawing::Drawing;
use solidcraft_engine::drawing_view;
use solidcraft_engine::geom::{Vec2Geom, Vec3Geom};
use solidcraft_theme::Tokens;

use crate::SolveApp;
use crate::drawing_sheet_page::OnScreen;

/// Cardinal extreme point on a circle or arc, in the view's own axes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum QuadrantSide {
    Left,
    Right,
    Bottom,
    Top,
}

impl QuadrantSide {
    fn side_str(self) -> &'static str {
        match self {
            QuadrantSide::Left | QuadrantSide::Bottom => "low",
            QuadrantSide::Right | QuadrantSide::Top => "high",
        }
    }

    fn dir(self) -> Vec2 {
        match self {
            QuadrantSide::Left => Vec2::new(-1.0, 0.0),
            QuadrantSide::Right => Vec2::new(1.0, 0.0),
            QuadrantSide::Bottom => Vec2::new(0.0, -1.0),
            QuadrantSide::Top => Vec2::new(0.0, 1.0),
        }
    }
}

/// Geometric snap kind and its selection priority (lower wins).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SnapKind {
    Endpoint,
    Midpoint,
    Center,
    Quadrant(QuadrantSide),
}

impl SnapKind {
    pub(crate) fn priority(self) -> u8 {
        match self {
            SnapKind::Endpoint => 0,
            SnapKind::Midpoint => 1,
            SnapKind::Center => 2,
            SnapKind::Quadrant(_) => 3,
        }
    }
}

/// A projected geometric snap point paired with its exact `drawing.dimension.add` corner JSON.
#[derive(Clone, Debug)]
pub(crate) struct SnapPoint {
    pub(crate) kind: SnapKind,
    /// Position in sheet paper millimetres.
    pub(crate) at: Vec2,
    /// Owning drawing view id.
    pub(crate) view: u64,
    /// Exact JSON accepted by `drawing.dimension.add` for `linear.a` / `linear.b`.
    pub(crate) corner: Value,
}

struct CachedIndex {
    key: (u64, u64, u64, usize),
    points: Vec<SnapPoint>,
}

thread_local! {
    static SNAP_CACHE: RefCell<Option<CachedIndex>> = const { RefCell::new(None) };
}

/// Nearest geometric snap on `sheet` within `radius_mm` of `paper_point`, optionally restricted to
/// `only_view`. Priority order: Endpoint > Midpoint > Center > Quadrant.
pub(crate) fn nearest(app: &SolveApp, sheet: u64, paper_point: Vec2, radius_mm: f64, only_view: Option<u64>) -> Option<SnapPoint> {
    let drawing = app.session.drawing("drawing.dimension.add").ok()?;
    let key = (drawing.id, sheet, app.session.revision, drawing.views.len());
    SNAP_CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        if cache.as_ref().is_none_or(|c| c.key != key) {
            *cache = Some(CachedIndex { key, points: build_sheet_index(app, drawing, sheet) });
        }
        let points = &cache.as_ref()?.points;
        points
            .iter()
            .filter(|p| only_view.is_none_or(|v| p.view == v))
            .map(|p| (p, p.at.dist(paper_point)))
            .filter(|(_, dist)| *dist <= radius_mm)
            .min_by(|(pa, da), (pb, db)| pa.kind.priority().cmp(&pb.kind.priority()).then_with(|| da.total_cmp(db)))
            .map(|(p, _)| p.clone())
    })
}

/// Builds the complete snap list for every view on `sheet` directly from 3D model edges.
fn build_sheet_index(app: &SolveApp, drawing: &Drawing, sheet: u64) -> Vec<SnapPoint> {
    let mut out = Vec::new();
    let state = app.session.model.state();
    let bodies = app.session.doc.body_frames(&state);

    for view in drawing.views.iter().filter(|v| v.sheet == sheet) {
        let Ok(resolved) = drawing.resolve_view(view.id) else { continue };
        let Ok(centre) = drawing.view_centre(view.id) else { continue };
        let Ok(on) = drawing_view::on_sheet(&app.session, drawing, view.id, "drawing.dimension.add") else { continue };
        let Ok(frame) = drawing_view::view_frame(&resolved, &on.extents.model, centre, "drawing.dimension.add") else { continue };
        let mut view_endpoints: Vec<Vec2> = Vec::new();

        for (body_name, _, path, _) in &bodies {
            let Some(body) = state.body(body_name) else { continue };
            let mesh = body.mesh();
            for (edge_idx, line) in mesh.edges.iter().enumerate() {
                if line.len() < 2 {
                    continue;
                }
                let (Some(&first), Some(&last)) = (line.first(), line.last()) else { continue };
                let paper_pts: Vec<Vec2> = line.iter().map(|&p| frame.to_paper(p)).collect();
                let (Some(&p0), Some(&p1)) = (paper_pts.first(), paper_pts.last()) else { continue };

                if is_straight_3d(line, first, last) {
                    if p0.dist(p1) < 1e-4 {
                        continue;
                    }
                    push_unique_endpoint(&mut out, &mut view_endpoints, view.id, first, p0, path);
                    push_unique_endpoint(&mut out, &mut view_endpoints, view.id, last, p1, path);

                    let mid3 = Vec3::new((first.x + last.x) * 0.5, (first.y + last.y) * 0.5, (first.z + last.z) * 0.5);
                    let mid_p = frame.to_paper(mid3);
                    out.push(SnapPoint {
                        kind: SnapKind::Midpoint,
                        at: mid_p,
                        view: view.id,
                        corner: json!({"midpoint": {"body": body_name, "index": edge_idx}, "path": path}),
                    });
                } else if line.len() >= 3 {
                    let closed = first.dist(last) < 1e-4;
                    if !closed {
                        push_unique_endpoint(&mut out, &mut view_endpoints, view.id, first, p0, path);
                        push_unique_endpoint(&mut out, &mut view_endpoints, view.id, last, p1, path);
                    }
                    let (q0, q1, q2) = if closed {
                        (paper_pts[0], paper_pts[paper_pts.len() / 3], paper_pts[2 * paper_pts.len() / 3])
                    } else {
                        (p0, paper_pts[paper_pts.len() / 2], p1)
                    };
                    if let Some(c) = solidcraft_kernel::planar::circumcentre(q0.into(), q1.into(), q2.into()) {
                        let centre_p = Vec2::new(c[0], c[1]);
                        let radius = centre_p.dist(q0);
                        if radius > 1e-3 && paper_pts.iter().all(|pt| (pt.dist(centre_p) - radius).abs() <= radius * 0.03 + 0.05) {
                            out.push(SnapPoint {
                                kind: SnapKind::Center,
                                at: centre_p,
                                view: view.id,
                                corner: json!({"centre": {"body": body_name, "index": edge_idx}, "path": path}),
                            });
                            for side in [QuadrantSide::Left, QuadrantSide::Right, QuadrantSide::Bottom, QuadrantSide::Top] {
                                let d = side.dir();
                                let q = Vec2::new(centre_p.x + d.x * radius, centre_p.y + d.y * radius);
                                if paper_pts.iter().any(|pt| pt.dist(q) <= radius * 0.25 + 0.05) {
                                    out.push(SnapPoint {
                                        kind: SnapKind::Quadrant(side),
                                        at: q,
                                        view: view.id,
                                        corner: json!({"extreme": {"body": body_name, "index": edge_idx}, "side": side.side_str(), "path": path}),
                                    });
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    out
}

fn push_unique_endpoint(out: &mut Vec<SnapPoint>, seen: &mut Vec<Vec2>, view: u64, p3: Vec3, paper: Vec2, path: &[u64]) {
    if seen.iter().any(|s| s.dist(paper) < 0.02) {
        return;
    }
    seen.push(paper);
    out.push(SnapPoint { kind: SnapKind::Endpoint, at: paper, view, corner: json!({"point": [p3.x, p3.y, p3.z], "path": path}) });
}

fn is_straight_3d(line: &[Vec3], first: Vec3, last: Vec3) -> bool {
    let span = last - first;
    let len = span.len();
    if len < 1e-6 {
        return false;
    }
    let dir = span * (1.0 / len);
    let tol = 1e-4 * len.max(1.0);
    line.iter().all(|&p| {
        let rel = p - first;
        let along = rel.dot(dir);
        let proj = first + dir * along;
        p.dist(proj) <= tol
    })
}

/// Paints a CAD-style snap marker: `□` Endpoint, `△` Midpoint, `○+` Center, `◇` Quadrant.
pub(crate) fn paint_snap(painter: &egui::Painter, at: OnScreen, snap: &SnapPoint) {
    let center = at.screen(snap.at);
    let r = 5.0_f32;
    let stroke = egui::Stroke::new(1.8, Tokens::get().accent);
    match snap.kind {
        SnapKind::Endpoint => {
            let rect = egui::Rect::from_center_size(center, egui::vec2(r * 2.0, r * 2.0));
            painter.rect_stroke(rect, 0.0, stroke, egui::StrokeKind::Middle);
        }
        SnapKind::Midpoint => {
            let pts = vec![
                egui::pos2(center.x, center.y - r * 1.15),
                egui::pos2(center.x - r * 1.1, center.y + r * 0.85),
                egui::pos2(center.x + r * 1.1, center.y + r * 0.85),
            ];
            painter.add(egui::Shape::closed_line(pts, stroke));
        }
        SnapKind::Center => {
            painter.circle_stroke(center, r, stroke);
            painter.line_segment([egui::pos2(center.x - r * 0.55, center.y), egui::pos2(center.x + r * 0.55, center.y)], stroke);
            painter.line_segment([egui::pos2(center.x, center.y - r * 0.55), egui::pos2(center.x, center.y + r * 0.55)], stroke);
        }
        SnapKind::Quadrant(_) => {
            let pts = vec![
                egui::pos2(center.x, center.y - r * 1.15),
                egui::pos2(center.x + r * 1.15, center.y),
                egui::pos2(center.x, center.y + r * 1.15),
                egui::pos2(center.x - r * 1.15, center.y),
            ];
            painter.add(egui::Shape::closed_line(pts, stroke));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoint_priority_beats_midpoint_and_quadrant() {
        assert!(SnapKind::Endpoint.priority() < SnapKind::Midpoint.priority());
        assert!(SnapKind::Midpoint.priority() < SnapKind::Center.priority());
        assert!(SnapKind::Center.priority() < SnapKind::Quadrant(QuadrantSide::Left).priority());
    }
}
