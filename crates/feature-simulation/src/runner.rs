//! Silent background runner for `gmsh`, `ElmerGrid`, and `ElmerSolver`.
//!
//! No external GUI windows are ever opened: each subprocess runs headless inside a working
//! directory (on Windows with `CREATE_NO_WINDOW`).

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::sif::write_linear_static;
use crate::vtu::{SimResult, read_ascii_vtu};
use crate::{Study, StudyError};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Locations of the external meshing and solving executables on the user's machine.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ToolPaths {
    pub gmsh: Option<PathBuf>,
    pub elmer_grid: Option<PathBuf>,
    pub elmer_solver: Option<PathBuf>,
}

impl ToolPaths {
    /// Searches `PATH` for `gmsh`, `ElmerGrid`, and `ElmerSolver`.
    #[must_use]
    pub fn discover() -> Self {
        Self { gmsh: find_on_path("gmsh"), elmer_grid: find_on_path("ElmerGrid"), elmer_solver: find_on_path("ElmerSolver") }
    }

    /// Returns a list of missing executable names, empty when all three tools are available.
    #[must_use]
    pub fn missing(&self) -> Vec<&'static str> {
        let mut out = Vec::new();
        if self.gmsh.is_none() {
            out.push("gmsh");
        }
        if self.elmer_grid.is_none() {
            out.push("ElmerGrid");
        }
        if self.elmer_solver.is_none() {
            out.push("ElmerSolver");
        }
        out
    }
}

/// Runs `gmsh` → `ElmerGrid` → `ElmerSolver` headlessly on `step_path` inside `work_dir` and
/// parses the resulting ASCII `.vtu` file.
///
/// # Errors
/// Returns [`StudyError::Invalid`] if the study is invalid or required tools are missing, and
/// [`StudyError::Vtu`] / [`StudyError::Invalid`] if a solver step fails or no `.vtu` output is
/// produced.
pub fn run_linear_static(study: &Study, step_path: &Path, work_dir: &Path, tools: &ToolPaths) -> Result<SimResult, StudyError> {
    let sif_text = write_linear_static(study)?;
    let missing = tools.missing();
    if !missing.is_empty() {
        return Err(StudyError::Invalid(format!("missing external simulation tools: {}", missing.join(", "))));
    }
    let (Some(gmsh), Some(elmer_grid), Some(elmer_solver)) = (&tools.gmsh, &tools.elmer_grid, &tools.elmer_solver) else {
        return Err(StudyError::Invalid("missing external simulation tools".into()));
    };

    std::fs::create_dir_all(work_dir).map_err(|e| StudyError::Invalid(format!("could not create work dir: {e}")))?;
    let results_path = work_dir.join(&study.results_dir);
    std::fs::create_dir_all(&results_path).map_err(|e| StudyError::Invalid(format!("could not create results dir: {e}")))?;

    let sif_path = work_dir.join("case.sif");
    std::fs::write(&sif_path, sif_text).map_err(|e| StudyError::Invalid(format!("could not write case.sif: {e}")))?;

    let msh_path = work_dir.join("case.msh");
    let clmax = format!("{:.6}", study.mesh_size_m);
    let step_str = step_path.to_str().ok_or_else(|| StudyError::Invalid("STEP path is not valid UTF-8".into()))?;
    let msh_str = msh_path.to_str().ok_or_else(|| StudyError::Invalid("mesh path is not valid UTF-8".into()))?;

    run_silent(gmsh, &["-3", "-format", "msh2", "-clmax", &clmax, step_str, "-o", msh_str], work_dir, "gmsh")?;
    run_silent(elmer_grid, &["14", "2", "case.msh", "-out", &study.mesh_dir], work_dir, "ElmerGrid")?;
    run_silent(elmer_solver, &["case.sif"], work_dir, "ElmerSolver")?;

    let vtu_path = find_vtu_output(&results_path)
        .ok_or_else(|| StudyError::Vtu(format!("ElmerSolver produced no .vtu file in {}", results_path.display())))?;
    let xml = std::fs::read_to_string(&vtu_path).map_err(|e| StudyError::Vtu(format!("could not read {}: {e}", vtu_path.display())))?;
    read_ascii_vtu(&xml)
}

fn find_vtu_output(results_dir: &Path) -> Option<PathBuf> {
    let direct = results_dir.join("result.vtu");
    if direct.is_file() {
        return Some(direct);
    }
    let first_step = results_dir.join("result_t0001.vtu");
    if first_step.is_file() {
        return Some(first_step);
    }
    std::fs::read_dir(results_dir)
        .ok()?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .find(|p| p.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("vtu")))
}

fn run_silent(program: &Path, args: &[&str], work_dir: &Path, label: &str) -> Result<(), StudyError> {
    let mut cmd = Command::new(program);
    cmd.args(args).current_dir(work_dir).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let output = cmd.output().map_err(|e| StudyError::Invalid(format!("failed to start {label}: {e}")))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let tail: String = stderr.lines().rev().take(6).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join(" | ");
        return Err(StudyError::Invalid(format!("{label} exited with {}: {tail}", output.status)));
    }
    Ok(())
}

fn find_on_path(name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    let candidates: Vec<String> = if cfg!(windows) { vec![format!("{name}.exe"), name.to_string()] } else { vec![name.to_string()] };
    for dir in std::env::split_paths(&path_var) {
        for candidate in &candidates {
            let full = dir.join(candidate);
            if full.is_file() {
                return Some(full);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_reports_all_absent_tools() {
        let tools = ToolPaths::default();
        assert_eq!(tools.missing(), ["gmsh", "ElmerGrid", "ElmerSolver"]);
    }

    #[test]
    fn find_vtu_output_prefers_result_vtu_and_falls_back() {
        let dir = std::env::temp_dir().join(format!("solidcraft-sim-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::create_dir_all(&dir);
        assert_eq!(find_vtu_output(&dir), None);
        let step_file = dir.join("result_t0001.vtu");
        let _ = std::fs::write(&step_file, "<VTKFile/>");
        assert_eq!(find_vtu_output(&dir), Some(step_file));
        let direct = dir.join("result.vtu");
        let _ = std::fs::write(&direct, "<VTKFile/>");
        assert_eq!(find_vtu_output(&dir), Some(direct));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
