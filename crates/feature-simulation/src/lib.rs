//! Pure data model, Elmer FEM `.sif` input writer, and `.vtu` result reader for SolidCraft
//! simulation studies.
//!
//! No subprocesses or UI live here: higher layers export a mesh, run `ElmerGrid` / `ElmerSolver`
//! externally, and feed the resulting `.vtu` file back into [`vtu::read_ascii_vtu`].

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};

pub mod sif;
pub mod vtu;

/// Errors returned while validating a study, writing a `.sif` file, or reading a `.vtu` result.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum StudyError {
    #[error("invalid study: {0}")]
    Invalid(String),
    #[error("invalid VTU result: {0}")]
    Vtu(String),
}

/// Which physical problem the study solves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnalysisKind {
    #[default]
    LinearStatic,
    Modal,
    Thermal,
}

/// Isotropic linear material properties in SI units (Pa, kg/m³).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Material {
    pub name: String,
    /// Young's modulus (Pa).
    pub young_modulus_pa: f64,
    /// Poisson's ratio (-1.0 < ν < 0.5, typically 0.0..0.5).
    pub poisson_ratio: f64,
    /// Density (kg/m³).
    pub density_kg_m3: f64,
    /// Optional yield strength (Pa) for computing a minimum safety factor.
    pub yield_strength_pa: Option<f64>,
}

impl Material {
    /// Typical structural steel in SI units.
    #[must_use]
    pub fn steel() -> Self {
        Self {
            name: "Steel".into(),
            young_modulus_pa: 210e9,
            poisson_ratio: 0.30,
            density_kg_m3: 7850.0,
            yield_strength_pa: Some(250e6),
        }
    }

    /// Checks that all material constants are finite and physically valid.
    ///
    /// # Errors
    /// Returns [`StudyError::Invalid`] if any value is out of range.
    pub fn validate(&self) -> Result<(), StudyError> {
        if !(self.young_modulus_pa.is_finite() && self.young_modulus_pa > 0.0) {
            return Err(StudyError::Invalid("Young's modulus must be positive and finite".into()));
        }
        if !(self.poisson_ratio.is_finite() && self.poisson_ratio > -1.0 && self.poisson_ratio < 0.5) {
            return Err(StudyError::Invalid("Poisson's ratio must lie between -1 and 0.5".into()));
        }
        if !(self.density_kg_m3.is_finite() && self.density_kg_m3 > 0.0) {
            return Err(StudyError::Invalid("density must be positive and finite".into()));
        }
        if let Some(y) = self.yield_strength_pa
            && !(y.is_finite() && y > 0.0)
        {
            return Err(StudyError::Invalid("yield strength must be positive and finite".into()));
        }
        Ok(())
    }
}

/// A boundary condition applied to a named physical surface group in the mesh.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Boundary {
    /// All three translational displacements fixed to zero.
    Fixed { name: String, target_id: u32 },
    /// Uniform traction / force vector (N/m²) on the boundary surface.
    Force { name: String, target_id: u32, traction_pa: [f64; 3] },
    /// Normal pressure (Pa; positive pushes inward along the surface normal).
    Pressure { name: String, target_id: u32, pressure_pa: f64 },
}

impl Boundary {
    /// Checks that boundary identifiers and load values are finite and valid.
    ///
    /// # Errors
    /// Returns [`StudyError::Invalid`] if the target id is zero or a load value is non-finite.
    pub fn validate(&self) -> Result<(), StudyError> {
        match *self {
            Self::Fixed { target_id, .. } => {
                if target_id == 0 {
                    return Err(StudyError::Invalid("fixed support target_id must be at least 1".into()));
                }
            }
            Self::Force { target_id, traction_pa, .. } => {
                if target_id == 0 {
                    return Err(StudyError::Invalid("force load target_id must be at least 1".into()));
                }
                if !traction_pa.iter().all(|v| v.is_finite()) {
                    return Err(StudyError::Invalid("force traction components must be finite".into()));
                }
            }
            Self::Pressure { target_id, pressure_pa, .. } => {
                if target_id == 0 {
                    return Err(StudyError::Invalid("pressure load target_id must be at least 1".into()));
                }
                if !pressure_pa.is_finite() {
                    return Err(StudyError::Invalid("pressure must be finite".into()));
                }
            }
        }
        Ok(())
    }
}

/// Definition of a simulation study ready to export as an Elmer `.sif` file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Study {
    pub name: String,
    pub analysis: AnalysisKind,
    pub material: Material,
    /// Mesh directory name created by `ElmerGrid` (default: `"mesh"`).
    pub mesh_dir: String,
    /// Output directory for `.vtu` result files (default: `"results"`).
    pub results_dir: String,
    /// Target maximum element size in metres (for `gmsh`).
    pub mesh_size_m: f64,
    /// Optional gravity acceleration vector (m/s²), e.g. `[0.0, 0.0, -9.81]`.
    pub gravity_m_s2: Option<[f64; 3]>,
    pub boundaries: Vec<Boundary>,
}

impl Study {
    /// Checks that the study is complete and valid for solving.
    ///
    /// # Errors
    /// Returns [`StudyError::Invalid`] if material, mesh size, gravity, or boundaries are invalid.
    pub fn validate(&self) -> Result<(), StudyError> {
        if self.name.trim().is_empty() {
            return Err(StudyError::Invalid("study name must not be empty".into()));
        }
        if self.mesh_dir.trim().is_empty() || self.results_dir.trim().is_empty() {
            return Err(StudyError::Invalid("mesh_dir and results_dir must not be empty".into()));
        }
        if !(self.mesh_size_m.is_finite() && self.mesh_size_m > 0.0) {
            return Err(StudyError::Invalid("mesh size must be positive and finite".into()));
        }
        if let Some(g) = self.gravity_m_s2
            && !g.iter().all(|v| v.is_finite())
        {
            return Err(StudyError::Invalid("gravity components must be finite".into()));
        }
        self.material.validate()?;
        for boundary in &self.boundaries {
            boundary.validate()?;
        }
        if !self.boundaries.iter().any(|b| matches!(b, Boundary::Fixed { .. })) {
            return Err(StudyError::Invalid("at least one fixed support is required".into()));
        }
        Ok(())
    }
}
