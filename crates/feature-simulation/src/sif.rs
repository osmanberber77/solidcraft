//! Elmer FEM Solver Input File (`.sif`) writer.

use std::fmt::Write as _;

use crate::{AnalysisKind, Boundary, Study, StudyError};

/// Writes an Elmer `.sif` file for a linear static structural study.
///
/// The generated file runs Elmer's built-in `StressSolve` solver with stress output enabled and
/// writes results to `<results_dir>/result.vtu` via `ResultOutputSolve`.
///
/// # Errors
/// Returns [`StudyError::Invalid`] if the study fails validation or uses another analysis kind.
pub fn write_linear_static(study: &Study) -> Result<String, StudyError> {
    if study.analysis != AnalysisKind::LinearStatic {
        return Err(StudyError::Invalid("write_linear_static only supports AnalysisKind::LinearStatic".into()));
    }
    study.validate()?;

    let mut out = String::new();
    let _ = writeln!(out, "Header");
    let _ = writeln!(out, "  CHECK KEYWORDS Warn");
    let _ = writeln!(out, "  Mesh DB \".\" \"{}\"", study.mesh_dir);
    let _ = writeln!(out, "  Include Path \"\"");
    let _ = writeln!(out, "  Results Directory \"{}\"", study.results_dir);
    let _ = writeln!(out, "End");
    let _ = writeln!(out);

    let _ = writeln!(out, "Simulation");
    let _ = writeln!(out, "  Max Output Level = 5");
    let _ = writeln!(out, "  Coordinate System = Cartesian");
    let _ = writeln!(out, "  Coordinate Mapping(3) = 1 2 3");
    let _ = writeln!(out, "  Simulation Type = Steady state");
    let _ = writeln!(out, "  Steady State Max Iterations = 1");
    let _ = writeln!(out, "  Output Intervals(1) = 1");
    let _ = writeln!(out, "  Solver Input File = case.sif");
    let _ = writeln!(out, "End");
    let _ = writeln!(out);

    let _ = writeln!(out, "Constants");
    let _ = writeln!(out, "  Gravity(4) = 0 -1 0 9.82");
    let _ = writeln!(out, "End");
    let _ = writeln!(out);

    let _ = writeln!(out, "Body 1");
    let _ = writeln!(out, "  Target Bodies(1) = 1");
    let _ = writeln!(out, "  Name = \"{}\"", sanitize_name(&study.name));
    let _ = writeln!(out, "  Equation = 1");
    let _ = writeln!(out, "  Material = 1");
    if study.gravity_m_s2.is_some() {
        let _ = writeln!(out, "  Body Force = 1");
    }
    let _ = writeln!(out, "End");
    let _ = writeln!(out);

    let _ = writeln!(out, "Solver 1");
    let _ = writeln!(out, "  Equation = Linear Elasticity");
    let _ = writeln!(out, "  Procedure = \"StressSolve\" \"StressSolver\"");
    let _ = writeln!(out, "  Variable = -dofs 3 Displacement");
    let _ = writeln!(out, "  Exec Solver = Always");
    let _ = writeln!(out, "  Stabilize = True");
    let _ = writeln!(out, "  Optimize Bandwidth = True");
    let _ = writeln!(out, "  Steady State Convergence Tolerance = 1.0e-5");
    let _ = writeln!(out, "  Nonlinear System Convergence Tolerance = 1.0e-7");
    let _ = writeln!(out, "  Nonlinear System Max Iterations = 1");
    let _ = writeln!(out, "  Linear System Solver = Direct");
    let _ = writeln!(out, "  Linear System Direct Method = UMFPACK");
    let _ = writeln!(out, "  Calculate Stresses = True");
    let _ = writeln!(out, "End");
    let _ = writeln!(out);

    let _ = writeln!(out, "Solver 2");
    let _ = writeln!(out, "  Exec Solver = after timestep");
    let _ = writeln!(out, "  Equation = ResultOutput");
    let _ = writeln!(out, "  Procedure = \"ResultOutputSolve\" \"ResultOutputSolver\"");
    let _ = writeln!(out, "  Output File Name = result");
    let _ = writeln!(out, "  Output Format = Vtu");
    let _ = writeln!(out, "  Vtu Format = Ascii");
    let _ = writeln!(out, "  Save Geometry Ids = True");
    let _ = writeln!(out, "End");
    let _ = writeln!(out);

    let _ = writeln!(out, "Equation 1");
    let _ = writeln!(out, "  Name = \"Linear Elasticity\"");
    let _ = writeln!(out, "  Active Solvers(2) = 1 2");
    let _ = writeln!(out, "End");
    let _ = writeln!(out);

    let _ = writeln!(out, "Material 1");
    let _ = writeln!(out, "  Name = \"{}\"", sanitize_name(&study.material.name));
    let _ = writeln!(out, "  Youngs modulus = {:.6e}", study.material.young_modulus_pa);
    let _ = writeln!(out, "  Poisson ratio = {:.6}", study.material.poisson_ratio);
    let _ = writeln!(out, "  Density = {:.6}", study.material.density_kg_m3);
    let _ = writeln!(out, "End");
    let _ = writeln!(out);

    if let Some([gx, gy, gz]) = study.gravity_m_s2 {
        let _ = writeln!(out, "Body Force 1");
        let _ = writeln!(out, "  Name = \"Gravity\"");
        let _ = writeln!(out, "  Stress Bodyforce 1 = Real {}", study.material.density_kg_m3 * gx);
        let _ = writeln!(out, "  Stress Bodyforce 2 = Real {}", study.material.density_kg_m3 * gy);
        let _ = writeln!(out, "  Stress Bodyforce 3 = Real {}", study.material.density_kg_m3 * gz);
        let _ = writeln!(out, "End");
        let _ = writeln!(out);
    }

    for (idx, boundary) in study.boundaries.iter().enumerate() {
        let bc = idx + 1;
        let _ = writeln!(out, "Boundary Condition {bc}");
        match boundary {
            Boundary::Fixed { name, target_id } => {
                let _ = writeln!(out, "  Target Boundaries(1) = {target_id}");
                let _ = writeln!(out, "  Name = \"{}\"", sanitize_name(name));
                let _ = writeln!(out, "  Displacement 1 = 0");
                let _ = writeln!(out, "  Displacement 2 = 0");
                let _ = writeln!(out, "  Displacement 3 = 0");
            }
            Boundary::Force { name, target_id, traction_pa } => {
                let _ = writeln!(out, "  Target Boundaries(1) = {target_id}");
                let _ = writeln!(out, "  Name = \"{}\"", sanitize_name(name));
                let _ = writeln!(out, "  Force 1 = {:.6e}", traction_pa[0]);
                let _ = writeln!(out, "  Force 2 = {:.6e}", traction_pa[1]);
                let _ = writeln!(out, "  Force 3 = {:.6e}", traction_pa[2]);
            }
            Boundary::Pressure { name, target_id, pressure_pa } => {
                let _ = writeln!(out, "  Target Boundaries(1) = {target_id}");
                let _ = writeln!(out, "  Name = \"{}\"", sanitize_name(name));
                let _ = writeln!(out, "  Normal Force = {:.6e}", -pressure_pa);
            }
        }
        let _ = writeln!(out, "End");
        let _ = writeln!(out);
    }

    Ok(out)
}

fn sanitize_name(raw: &str) -> String {
    raw.chars().filter(|c| *c != '"' && !c.is_control()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Material;

    fn sample_study() -> Study {
        Study {
            name: "Bracket".into(),
            analysis: AnalysisKind::LinearStatic,
            material: Material::steel(),
            mesh_dir: "mesh".into(),
            results_dir: "results".into(),
            mesh_size_m: 0.005,
            gravity_m_s2: Some([0.0, 0.0, -9.81]),
            boundaries: vec![
                Boundary::Fixed { name: "Mount".into(), target_id: 1 },
                Boundary::Force { name: "Tip".into(), target_id: 2, traction_pa: [0.0, 0.0, -1000.0] },
                Boundary::Pressure { name: "Top".into(), target_id: 3, pressure_pa: 5000.0 },
            ],
        }
    }

    #[test]
    fn writes_valid_linear_static_sif() {
        let sif = write_linear_static(&sample_study()).unwrap_or_default();
        assert!(sif.contains("Procedure = \"StressSolve\" \"StressSolver\""));
        assert!(sif.contains("Calculate Stresses = True"));
        assert!(sif.contains("Output Format = Vtu"));
        assert!(sif.contains("Vtu Format = Ascii"));
        assert!(sif.contains("Youngs modulus = 2.100000e11"));
        assert!(sif.contains("Boundary Condition 1"));
        assert!(sif.contains("Displacement 1 = 0"));
        assert!(sif.contains("Force 3 = -1.000000e3"));
        assert!(sif.contains("Normal Force = -5.000000e3"));
        assert!(sif.contains("Body Force 1"));
    }

    #[test]
    fn refuses_study_without_fixed_support() {
        let mut study = sample_study();
        study.boundaries.retain(|b| !matches!(b, Boundary::Fixed { .. }));
        assert!(write_linear_static(&study).is_err());
    }

    #[test]
    fn refuses_non_linear_static_analysis() {
        let mut study = sample_study();
        study.analysis = AnalysisKind::Thermal;
        assert!(write_linear_static(&study).is_err());
    }
}
