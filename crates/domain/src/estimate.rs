//! "About how long will this take?", the optional effort estimate.
//!
//! Port of the web's `lib/estimate.ts`. Whole minutes, 1 to 1440. Anything
//! else isn't a smaller estimate, it's no estimate.

pub const MAX_ESTIMATE_MINUTES: u16 = 1440;
/// The task form's quick picks.
pub const ESTIMATE_PRESETS: [u16; 6] = [15, 30, 45, 60, 90, 120];

/// A typed or stored number of minutes, rounded, or `None` if it can't be one.
pub fn normalize_estimate(value: f64) -> Option<u16> {
    if !value.is_finite() {
        return None;
    }
    let mins = value.round();
    (1.0..=f64::from(MAX_ESTIMATE_MINUTES))
        .contains(&mins)
        .then_some(mins as u16)
}

/// "~45 min", "~1 h", "~1 h 30".
pub fn format_estimate(mins: u16) -> Option<String> {
    let mins = normalize_estimate(f64::from(mins))?;
    if mins < 60 {
        return Some(format!("~{mins} min"));
    }
    let (h, m) = (mins / 60, mins % 60);
    Some(if m == 0 {
        format!("~{h} h")
    } else {
        format!("~{h} h {m:02}")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // lib/estimate.test.ts
    #[test]
    fn normalises_to_whole_minutes_in_range() {
        assert_eq!(normalize_estimate(45.0), Some(45));
        assert_eq!(normalize_estimate(44.6), Some(45));
        assert_eq!(normalize_estimate(1440.0), Some(1440));
        for bad in [0.0, -5.0, 1441.0, 10_080.0, f64::NAN, f64::INFINITY] {
            assert_eq!(normalize_estimate(bad), None);
        }
    }

    #[test]
    fn formats_like_the_web() {
        assert_eq!(format_estimate(45).as_deref(), Some("~45 min"));
        assert_eq!(format_estimate(60).as_deref(), Some("~1 h"));
        assert_eq!(format_estimate(90).as_deref(), Some("~1 h 30"));
        assert_eq!(format_estimate(65).as_deref(), Some("~1 h 05"));
        assert_eq!(format_estimate(0), None);
    }
}
