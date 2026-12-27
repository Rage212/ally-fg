//! Pure, testable presentation policy. No claim of measured hardware latency.
pub const MENU_ROWS: i32 = 8;
pub fn mode_from_multiplier(mult: i32) -> Option<i32> {
    match mult { 2 => Some(0), 3 => Some(1), 4 => Some(5), _ => None }
}

/// Extrapolate only the most recent completed pair, for at most half a
/// source interval. Never apply stale vectors to an unrelated real frame.
pub fn prediction_fraction(now: f64, pair_a: f64, pair_b: f64,
                           latest: f64, scene_cut: bool, static_frame: bool) -> Option<f32> {
    let span = pair_b - pair_a;
    let delta = now - pair_b;
    if scene_cut || static_frame || !span.is_finite() || !delta.is_finite()
        || !(0.008..=0.080).contains(&span) || (latest-pair_b).abs() > 0.0005
        || delta <= 0.001 || delta > span * 0.5 { return None; }
    Some((delta/span) as f32)
}

/// Use block1 only if measured pipeline latency leaves headroom. Hysteresis
/// prevents switches every frame. A missing runtime model always disables it.
pub fn adaptive_refinement(previous: bool, model_available: bool, pipe: f64, base_interval: f64) -> bool {
    if !model_available || !pipe.is_finite() || !base_interval.is_finite() || base_interval <= 0.0 {
        return false;
    }
    pipe < base_interval * (if previous { 0.65 } else { 0.35 })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn multipliers_include_four() { assert_eq!(mode_from_multiplier(4), Some(5)); assert_eq!(mode_from_multiplier(8), None); }
    #[test] fn prediction_safety() {
        assert!(prediction_fraction(1.025,0.990,1.020,1.020,false,false).is_some());
        assert!(prediction_fraction(1.040,0.990,1.020,1.020,false,false).is_none());
        assert!(prediction_fraction(1.025,0.990,1.020,1.024,false,false).is_none());
        assert!(prediction_fraction(1.025,0.990,1.020,1.020,true,false).is_none());
        assert!(prediction_fraction(1.025,0.990,1.020,1.020,false,true).is_none());
    }
    #[test] fn quality_hysteresis() {
        assert!(adaptive_refinement(false,true,0.005,0.030));
        assert!(adaptive_refinement(true,true,0.012,0.030));
        assert!(!adaptive_refinement(false,true,0.012,0.030));
        assert!(!adaptive_refinement(true,false,0.001,0.030));
    }
}
