//! Minimal ASCII VTK XML UnstructuredGrid (`.vtu`) reader for Elmer FEM nodal results.

use crate::StudyError;

/// Summary and nodal values parsed from an Elmer ASCII `.vtu` file.
#[derive(Clone, Debug, PartialEq)]
pub struct SimResult {
    /// Nodal coordinates `[x, y, z]` in the solver's units (metres for SI studies).
    pub points: Vec<[f64; 3]>,
    /// Nodal displacement vectors `[dx, dy, dz]` if present.
    pub displacements: Vec<[f64; 3]>,
    /// Nodal von Mises stress values (Pa) if present.
    pub von_mises_pa: Vec<f64>,
}

impl SimResult {
    /// Maximum displacement magnitude across all nodes.
    #[must_use]
    pub fn max_displacement(&self) -> f64 {
        self.displacements.iter().map(|d| (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()).fold(0.0, f64::max)
    }

    /// Minimum and maximum von Mises stress (Pa), if present.
    #[must_use]
    pub fn von_mises_range_pa(&self) -> Option<(f64, f64)> {
        let first = *self.von_mises_pa.first()?;
        let (mut lo, mut hi) = (first, first);
        for &v in &self.von_mises_pa[1..] {
            lo = lo.min(v);
            hi = hi.max(v);
        }
        Some((lo, hi))
    }

    /// Minimum factor of safety for a material with `yield_strength_pa`.
    #[must_use]
    pub fn min_safety_factor(&self, yield_strength_pa: f64) -> Option<f64> {
        let (_, max_stress) = self.von_mises_range_pa()?;
        (yield_strength_pa.is_finite() && yield_strength_pa > 0.0 && max_stress > 0.0).then_some(yield_strength_pa / max_stress)
    }
}

/// Parses nodal points, `displacement` vectors, and `vonmises` scalars from an ASCII `.vtu` XML
/// document written by Elmer's `ResultOutputSolver`.
///
/// # Errors
/// Returns [`StudyError::Vtu`] when numeric data is malformed or a vector array does not hold a
/// multiple of 3 components.
pub fn read_ascii_vtu(xml: &str) -> Result<SimResult, StudyError> {
    let mut points = Vec::new();
    let mut displacements = Vec::new();
    let mut von_mises_pa = Vec::new();

    for (attrs, body) in data_arrays(xml) {
        let lower_name = attr_value(attrs, "Name").unwrap_or_default().to_ascii_lowercase();
        let format = attr_value(attrs, "format").unwrap_or("ascii");
        if !format.eq_ignore_ascii_case("ascii") {
            continue;
        }
        if lower_name == "points" || (lower_name.is_empty() && points.is_empty() && attr_value(attrs, "NumberOfComponents") == Some("3")) {
            points = parse_vec3(body, "Points")?;
        } else if lower_name.contains("displacement") {
            displacements = parse_vec3(body, "Displacement")?;
        } else if lower_name.contains("vonmises") || lower_name.contains("von_mises") || lower_name.contains("von mises") {
            von_mises_pa = parse_scalars(body, "VonMises")?;
        }
    }

    if points.is_empty() {
        return Err(StudyError::Vtu("no ASCII Points array found".into()));
    }
    Ok(SimResult { points, displacements, von_mises_pa })
}

/// Iterates over `<DataArray ...>body</DataArray>` elements without a heavy XML dependency.
fn data_arrays(xml: &str) -> Vec<(&str, &str)> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find("<DataArray") {
        let after_tag = &rest[start + "<DataArray".len()..];
        let Some(open_end) = after_tag.find('>') else { break };
        let attrs = &after_tag[..open_end];
        if attrs.trim_end().ends_with('/') {
            rest = &after_tag[open_end + 1..];
            continue;
        }
        let body_start = &after_tag[open_end + 1..];
        let Some(close) = body_start.find("</DataArray>") else { break };
        out.push((attrs, body_start[..close].trim()));
        rest = &body_start[close + "</DataArray>".len()..];
    }
    out
}

fn attr_value<'a>(attrs: &'a str, key: &str) -> Option<&'a str> {
    let needle = format!("{key}=\"");
    let idx = attrs.find(&needle)?;
    let val = &attrs[idx + needle.len()..];
    let end = val.find('"')?;
    Some(&val[..end])
}

fn parse_scalars(body: &str, label: &str) -> Result<Vec<f64>, StudyError> {
    body.split_whitespace()
        .map(|tok| tok.parse::<f64>().ok().filter(|v| v.is_finite()).ok_or_else(|| StudyError::Vtu(format!("invalid float `{tok}` in {label}"))))
        .collect()
}

fn parse_vec3(body: &str, label: &str) -> Result<Vec<[f64; 3]>, StudyError> {
    let values = parse_scalars(body, label)?;
    let (chunks, remainder) = values.as_chunks::<3>();
    if !remainder.is_empty() {
        return Err(StudyError::Vtu(format!("{label} value count is not a multiple of 3")));
    }
    Ok(chunks.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ascii_vtu_points_displacement_and_von_mises() {
        let xml = r#"
<VTKFile type="UnstructuredGrid" version="0.1" byte_order="LittleEndian">
  <UnstructuredGrid>
    <Piece NumberOfPoints="2" NumberOfCells="0">
      <Points>
        <DataArray type="Float64" NumberOfComponents="3" format="ascii">
          0.0 0.0 0.0
          0.1 0.0 0.0
        </DataArray>
      </Points>
      <PointData>
        <DataArray type="Float64" Name="Displacement" NumberOfComponents="3" format="ascii">
          0.0 0.0 0.0
          0.0 0.0 -0.003
        </DataArray>
        <DataArray type="Float64" Name="VonMises" format="ascii">
          1.0e6 1.25e8
        </DataArray>
      </PointData>
    </Piece>
  </UnstructuredGrid>
</VTKFile>
"#;
        let res = read_ascii_vtu(xml).ok();
        assert!(res.is_some());
        if let Some(r) = res {
            assert_eq!(r.points.len(), 2);
            assert!((r.max_displacement() - 0.003).abs() < 1e-12);
            assert_eq!(r.von_mises_range_pa(), Some((1.0e6, 1.25e8)));
            assert_eq!(r.min_safety_factor(2.5e8), Some(2.0));
        }
    }

    #[test]
    fn rejects_vtu_without_points() {
        let xml = r#"<VTKFile><UnstructuredGrid><Piece></Piece></UnstructuredGrid></VTKFile>"#;
        assert!(read_ascii_vtu(xml).is_err());
    }
}
