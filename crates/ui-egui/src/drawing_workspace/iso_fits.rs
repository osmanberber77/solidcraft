//! Clean-room ISO 286-1 / 286-2 tolerance class lookup and deviation calculator (diameters 0..=500 mm).
//! Used by the Drawing dimension editors to offer standard hole/shaft fit presets (H7, g6, k6, ...)
//! and display the computed upper/lower deviations in millimetres right next to the dimension.

/// Common ISO 286 hole and shaft tolerance classes offered in the picker dropdown.
pub(super) const COMMON_FITS: &[&str] = &[
    "H6", "H7", "H8", "H9", "H11", "G6", "G7", "F7", "F8", "JS6", "JS7", "K6", "K7", "M6", "M7", "N6", "N7", "P6", "P7", "h5", "h6", "h7", "h8", "h9",
    "h11", "g5", "g6", "f6", "f7", "f8", "e8", "d9", "js5", "js6", "js7", "k5", "k6", "m5", "m6", "n6", "p6", "r6", "s6",
];

/// ISO 286-1 standard diameter steps (exclusive upper bounds in mm) and their geometric mean `D`.
const DIAMETER_STEPS: &[(f64, f64)] = &[
    (3.0, 1.732),
    (6.0, 4.243),
    (10.0, 7.746),
    (18.0, 13.416),
    (30.0, 23.238),
    (50.0, 38.730),
    (80.0, 63.246),
    (120.0, 97.980),
    (180.0, 146.969),
    (250.0, 212.132),
    (315.0, 280.624),
    (400.0, 354.965),
    (500.0, 447.214),
];

/// Returns the step index (0..13) for a nominal diameter `d` in mm (up to 500 mm).
fn step_index(nominal_mm: f64) -> Option<usize> {
    if !nominal_mm.is_finite() || nominal_mm <= 0.0 || nominal_mm > 500.0 {
        return None;
    }
    DIAMETER_STEPS.iter().position(|(hi, _)| nominal_mm <= *hi)
}

/// Computes the standard tolerance value IT (in mm) for step `idx` and grade `it` (5..=11)
/// using the ISO 286-1 formula `i = 0.45 * D^(1/3) + 0.001 * D` (µm), rounded to whole µm.
fn it_mm(idx: usize, grade: u8) -> Option<f64> {
    let d_mean = DIAMETER_STEPS.get(idx)?.1;
    let i_um = 0.45 * d_mean.cbrt() + 0.001 * d_mean;
    let mult = match grade {
        5 => 7.0,
        6 => 10.0,
        7 => 16.0,
        8 => 25.0,
        9 => 40.0,
        10 => 64.0,
        11 => 100.0,
        _ => return None,
    };
    Some((i_um * mult).round() / 1000.0)
}

/// Returns the shaft fundamental deviation (upper `es` for d..h, or lower `ei` for k..s) in µm
/// for diameter step index `idx` (ISO 286-1 formulae / tables).
fn shaft_fd_um(letter: &str, idx: usize) -> Option<(bool, f64)> {
    let d = DIAMETER_STEPS.get(idx)?.1;
    match letter {
        // Upper deviation `es` (negative or zero): (true, es_um)
        "h" => Some((true, 0.0)),
        "g" => Some((true, -(2.5 * d.powf(0.34)).round())),
        "f" => Some((true, -(5.5 * d.powf(0.41)).round())),
        "e" => Some((true, -(11.0 * d.powf(0.41)).round())),
        "d" => Some((true, -(16.0 * d.powf(0.44)).round())),
        // Lower deviation `ei` (positive): (false, ei_um)
        "k" => Some((false, (0.6 * d.cbrt()).round())),
        "m" => {
            let it7 = it_mm(idx, 7)? * 1000.0;
            let it6 = it_mm(idx, 6)? * 1000.0;
            Some((false, (it7 - it6).round()))
        }
        "n" => Some((false, (5.0 * d.powf(0.34)).round())),
        "p" => {
            let it7 = it_mm(idx, 7)? * 1000.0;
            Some((false, (it7 + 2.0).round()))
        }
        "r" => {
            let it7 = it_mm(idx, 7)? * 1000.0;
            Some((false, (it7 + 0.4 * d).round()))
        }
        "s" => {
            let it8 = it_mm(idx, 8)? * 1000.0;
            let ei = if d <= 50.0 { it8 + 1.0 + 0.4 * d } else { it8 + 0.4 * d };
            Some((false, ei.round()))
        }
        _ => None,
    }
}

/// Parses an ISO 286 tolerance class such as `"H7"`, `"g6"`, `"JS7"`, or `"h11"` into `(letter, grade)`.
fn parse_class(code: &str) -> Option<(String, u8)> {
    let trimmed = code.trim();
    if trimmed.len() < 2 || trimmed.len() > 5 {
        return None;
    }
    let split = trimmed.find(|c: char| c.is_ascii_digit())?;
    let (letter, grade_str) = trimmed.split_at(split);
    if letter.is_empty() || !letter.chars().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    let grade = grade_str.parse::<u8>().ok()?;
    Some((letter.to_string(), grade))
}

/// Computes `(upper_mm, lower_mm)` deviations for an ISO 286 tolerance class (e.g. `"H7"`, `"g6"`)
/// at the given nominal diameter in millimetres. Returns `None` for unsupported classes or diameters.
pub(super) fn deviations_mm(code: &str, nominal_mm: f64) -> Option<(f64, f64)> {
    let (letter, grade) = parse_class(code)?;
    let idx = step_index(nominal_mm)?;
    let it = it_mm(idx, grade)?;
    let is_hole = letter.chars().all(|c| c.is_ascii_uppercase());
    let lower_letter = letter.to_ascii_lowercase();

    if lower_letter == "js" {
        let half = (it * 500.0).round() / 1000.0;
        return Some((half, -half));
    }

    if is_hole {
        if lower_letter == "h" {
            return Some((it, 0.0));
        }
        let (is_upper_on_shaft, shaft_fd) = shaft_fd_um(&lower_letter, idx)?;
        let shaft_fd_mm = shaft_fd / 1000.0;
        if is_upper_on_shaft {
            // Hole EI = -es_shaft; ES = EI + IT
            let ei = -shaft_fd_mm;
            Some((ei + it, ei))
        } else {
            // Hole ES = -ei_shaft; EI = ES - IT (general rule, sufficient for display preview)
            let es = -shaft_fd_mm;
            Some((es, es - it))
        }
    } else {
        let (is_upper, fd) = shaft_fd_um(&lower_letter, idx)?;
        let fd_mm = fd / 1000.0;
        if is_upper { Some((fd_mm, fd_mm - it)) } else { Some((fd_mm + it, fd_mm)) }
    }
}

/// Formats `(upper_mm, lower_mm)` cleanly as `"(+0.030/0.000)"` or `"(-0.006/-0.017)"`.
pub(super) fn format_pair(upper_mm: f64, lower_mm: f64) -> String {
    let fmt = |v: f64| {
        if v.abs() < 1e-9 { "0.000".to_string() } else { format!("{v:+.3}") }
    };
    format!("({}/{})", fmt(upper_mm), fmt(lower_mm))
}

/// Formats the absolute limit dimensions as `"(119.314/119.279)"`.
pub(super) fn format_limits(nominal_mm: f64, upper_mm: f64, lower_mm: f64) -> String {
    format!("({:.3}/{:.3})", nominal_mm + upper_mm, nominal_mm + lower_mm)
}

/// Returns a short display string like `"H7 (+0.030/0.000)"` for an ISO 286 fit code at `nominal_mm`,
/// or `None` if the code or diameter is outside the built-in table.
pub(super) fn label_with_values(code: &str, nominal_mm: f64) -> Option<String> {
    let (up, lo) = deviations_mm(code, nominal_mm)?;
    Some(format!("{} {}", code.trim(), format_pair(up, lo)))
}

/// Returns a short display string with absolute limit sizes like `"f7 (119.314/119.279)"`.
pub(super) fn label_with_limits(code: &str, nominal_mm: f64) -> Option<String> {
    let (up, lo) = deviations_mm(code, nominal_mm)?;
    Some(format!("{} {}", code.trim(), format_limits(nominal_mm, up, lo)))
}
