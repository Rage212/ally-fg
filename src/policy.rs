//! Pure, testable presentation policy. No claim of measured hardware latency.
pub const MENU_ROWS: i32 = 8;
pub fn mode_from_multiplier(mult: i32) -> Option<i32> {
    match mult { 2 => Some(0), 3 => Some(1), 4 => Some(5), _ => None }
}

#[repr(usize)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PredictionReject { NoPair=1, StalePair=2, TooEarly=3, TooLate=4, StaticOrCut=5, InvalidSpan=6 }

/// Match the newest captured frame exactly. Allow up to 90% of one measured
/// source interval, capped at 30ms, so late-but-current flow has a useful window.
/// Never predict over a scene cut or reuse motion for a different frame.
pub fn prediction_fraction(now: f64, pair_a: f64, pair_b: f64,
                           latest: f64, scene_cut: bool, static_frame: bool) -> Result<f32,PredictionReject> {
    use PredictionReject::*;
    let span = pair_b - pair_a;
    let delta = now - pair_b;
    if scene_cut || static_frame { return Err(StaticOrCut); }
    if !span.is_finite() || !delta.is_finite() || !latest.is_finite()
        || !(0.008..=0.080).contains(&span) { return Err(InvalidSpan); }
    if (latest-pair_b).abs() > 0.0005 { return Err(StalePair); }
    if delta <= 0.001 { return Err(TooEarly); }
    if delta > (span*0.90).min(0.030) { return Err(TooLate); }
    Ok((delta/span) as f32)
}

/// Navigate a two-column, four-row grid. Horizontal movement never changes a value.
pub fn menu_move(selected:i32, dx:i32, dy:i32)->i32 {
    let row=selected.clamp(0,MENU_ROWS-1)/2;
    let col=selected.clamp(0,MENU_ROWS-1)%2;
    ((row+dy).rem_euclid(MENU_ROWS/2))*2+(col+dx).clamp(0,1)
}

/// Use block1 only if measured pipeline latency leaves headroom.
pub fn adaptive_refinement(previous: bool, model_available: bool, pipe: f64, base_interval: f64) -> bool {
    if !model_available || !pipe.is_finite() || !base_interval.is_finite() || base_interval <= 0.0 { return false; }
    pipe < base_interval * (if previous { 0.65 } else { 0.35 })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn multipliers_include_four() { assert_eq!(mode_from_multiplier(4), Some(5)); assert_eq!(mode_from_multiplier(8), None); }
    #[test] fn prediction_safety() {
        use PredictionReject::*;
        assert!(prediction_fraction(1.025,0.990,1.020,1.020,false,false).is_ok());
        assert!(prediction_fraction(1.040,0.990,1.020,1.020,false,false).is_ok());
        assert_eq!(prediction_fraction(1.050,0.990,1.020,1.020,false,false),Err(TooLate));
        assert_eq!(prediction_fraction(1.025,0.990,1.020,1.024,false,false),Err(StalePair));
        assert_eq!(prediction_fraction(1.025,0.990,1.020,1.020,true,false),Err(StaticOrCut));
        assert_eq!(prediction_fraction(1.025,0.990,1.020,1.020,false,true),Err(StaticOrCut));
        assert_eq!(prediction_fraction(1.040,0.950,1.000,1.000,false,false),Err(TooLate));
        assert_eq!(prediction_fraction(f64::NAN,0.990,1.020,1.020,false,false),Err(InvalidSpan));
    }
    #[test] fn useful_40fps_prediction_after_legacy_cutoff() {
        let a=1.0; let b=1.025;
        assert!(prediction_fraction(1.044,a,b,b,false,false).is_ok()); // 19ms after newest, previously rejected
        assert_eq!(prediction_fraction(1.048,a,b,b,false,false),Err(PredictionReject::TooLate));
    }
    #[test] fn tile_navigation() {
        assert_eq!(menu_move(0,1,0),1);
        assert_eq!(menu_move(1,1,0),1);
        assert_eq!(menu_move(1,0,1),3);
        assert_eq!(menu_move(0,0,-1),6);
        assert_eq!(menu_move(7,0,1),1);
    }
    #[test] fn quality_hysteresis() {
        assert!(adaptive_refinement(false,true,0.005,0.030));
        assert!(adaptive_refinement(true,true,0.012,0.030));
        assert!(!adaptive_refinement(false,true,0.012,0.030));
        assert!(!adaptive_refinement(true,false,0.001,0.030));
    }
}
