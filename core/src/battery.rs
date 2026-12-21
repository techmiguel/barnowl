//! Battery model and energy arithmetic.
//!
//! The numbers here are intentionally simple and declared: a piecewise Li-ion
//! discharge curve, a two-resistor divider, and a duty-cycle current model.
//! The station shows "days left" from this model, and the API exposes the
//! assumptions so the estimate can be argued with.

/// A battery voltage measurement, in millivolts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct BatteryReading {
    /// Battery voltage in mV; 0 when unknown.
    pub mv: u16,
}

impl BatteryReading {
    /// A reading of `mv` millivolts.
    pub const fn new(mv: u16) -> Self {
        Self { mv }
    }

    /// No reading.
    pub const fn unknown() -> Self {
        Self { mv: 0 }
    }

    /// Below 2.5 V the divider is not connected to a cell; treat it as absent.
    pub const fn present(&self) -> bool {
        self.mv >= 2500 && self.mv <= 4400
    }

    /// State of charge in percent, or `None` when no cell is connected.
    pub fn percent(&self) -> Option<u8> {
        if !self.present() {
            None
        } else {
            Some(lipo_percent(self.mv))
        }
    }
}

/// Piecewise-linear open-circuit voltage to state-of-charge curve for a single
/// Li-ion cell. Interpolation is linear between the declared points; the error
/// of this model is larger than the ADC error and is declared as +/-10 %.
pub fn lipo_percent(mv: u16) -> u8 {
    const POINTS: [(u16, u8); 8] = [
        (3300, 0),
        (3450, 5),
        (3550, 15),
        (3650, 30),
        (3750, 50),
        (3850, 70),
        (4000, 90),
        (4200, 100),
    ];

    if mv >= POINTS[POINTS.len() - 1].0 {
        return 100;
    }
    if mv <= POINTS[0].0 {
        return 0;
    }
    for pair in POINTS.windows(2) {
        let (low_mv, low_pct) = pair[0];
        let (high_mv, high_pct) = pair[1];
        if mv >= low_mv && mv <= high_mv {
            let span_mv = (high_mv - low_mv) as u32;
            let span_pct = (high_pct - low_pct) as u32;
            let offset_mv = (mv - low_mv) as u32;
            return (low_pct as u32 + offset_mv * span_pct / span_mv) as u8;
        }
    }
    0
}

/// Convert the ADC voltage at the divider midpoint back to battery voltage.
/// The board uses two 100 kOhm resistors, so the ratio is exactly 2.
pub fn battery_mv_from_adc(pin_mv: u16) -> u16 {
    if pin_mv < 100 {
        0
    } else {
        (pin_mv as u32 * 2).min(u16::MAX as u32) as u16
    }
}

/// How the station spends its energy. The mode changes how often it measures
/// and how often it opens the radio; it never changes what a reading means.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowerMode {
    /// Configured interval, publish on every `publish_every`-th wake.
    Normal = 0,
    /// Twice the interval, publish half as often.
    Eco = 1,
    /// Four times the interval, publish a quarter as often.
    Survival = 2,
}

impl PowerMode {
    /// Two-bit value stored in the sample flags.
    pub const fn as_u8(self) -> u8 {
        self as u8
    }

    /// Spanish label for the screen and the serial log.
    pub const fn label_es(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Eco => "ahorro",
            Self::Survival => "supervivencia",
        }
    }

    /// Identifier served by the API.
    pub const fn api(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Eco => "eco",
            Self::Survival => "survival",
        }
    }

    /// Inverse of [`PowerMode::as_u8`]; unknown values are normal mode.
    pub const fn from_u8(value: u8) -> Self {
        match value {
            1 => Self::Eco,
            2 => Self::Survival,
            _ => Self::Normal,
        }
    }
}

/// Eco below 25 %, survival below 12 %. On USB the battery percentage is
/// normally absent and the mode stays normal.
pub fn power_mode(percent: Option<u8>) -> PowerMode {
    match percent {
        Some(pct) if pct <= 12 => PowerMode::Survival,
        Some(pct) if pct <= 25 => PowerMode::Eco,
        _ => PowerMode::Normal,
    }
}

/// Charge at or below which eco mode starts, percent.
pub const ECO_ENTER_PCT: u8 = 25;
/// Charge at or below which survival mode starts, percent.
pub const SURVIVAL_ENTER_PCT: u8 = 12;
/// A station in eco mode returns to normal only at this charge or above.
pub const ECO_LEAVE_PCT: u8 = 30;
/// A station in survival mode returns to eco only at this charge or above.
pub const SURVIVAL_LEAVE_PCT: u8 = 17;

/// Power mode with hysteresis around the thresholds of [`power_mode`].
///
/// The battery reading moves a few percent from wake to wake (ADC noise and
/// the voltage sag under radio load), and near 25 % that was enough to switch
/// between normal and eco on alternate wakes, changing the interval and the
/// publication cadence each time. A mode is entered at the same thresholds as
/// before and left only five points higher. On USB (no percentage) the
/// station is always in normal mode.
pub fn power_mode_after(previous: PowerMode, percent: Option<u8>) -> PowerMode {
    let Some(pct) = percent else {
        return PowerMode::Normal;
    };
    let entered = power_mode(Some(pct));
    match previous {
        PowerMode::Survival if pct < SURVIVAL_LEAVE_PCT => PowerMode::Survival,
        PowerMode::Survival | PowerMode::Eco if pct < ECO_LEAVE_PCT => match entered {
            PowerMode::Survival => PowerMode::Survival,
            _ => PowerMode::Eco,
        },
        _ => entered,
    }
}

/// Measurement interval for a mode: 1x, 2x or 4x the configured interval.
pub fn effective_interval_s(base_interval_s: u32, mode: PowerMode) -> u32 {
    let factor = match mode {
        PowerMode::Normal => 1,
        PowerMode::Eco => 2,
        PowerMode::Survival => 4,
    };
    base_interval_s.saturating_mul(factor).clamp(60, 86_400)
}

/// Publish every N-th wake in a mode: 1, 2 or 4.
pub fn publish_divisor(mode: PowerMode) -> u32 {
    match mode {
        PowerMode::Normal => 1,
        PowerMode::Eco => 2,
        PowerMode::Survival => 4,
    }
}

/// Average current of a duty-cycled station, in mA.
///
/// `awake_ms` is measured by the firmware from the RTC timer, `i_awake_ma` is
/// the current while awake (radio included), `i_sleep_ma` is the board's sleep
/// current. Both currents are declared in the README and exposed by the API.
pub fn average_current_ma(interval_s: u32, awake_ms: u32, i_awake_ma: f32, i_sleep_ma: f32) -> f32 {
    if interval_s == 0 {
        return i_awake_ma;
    }
    let fraction = (awake_ms as f32 / (interval_s as f32 * 1000.0)).clamp(0.0, 1.0);
    fraction * i_awake_ma + (1.0 - fraction) * i_sleep_ma
}

/// Charge drawn per day at `average_ma`, in mAh.
pub fn daily_charge_mah(average_ma: f32) -> f32 {
    average_ma * 24.0
}

/// Days until empty from the current state of charge and average current.
/// Returns `None` for an absent battery or a nonsensical current.
pub fn autonomy_days(capacity_mah: u16, percent: Option<u8>, average_ma: f32) -> Option<f32> {
    let percent = percent?;
    if capacity_mah == 0 || average_ma <= 0.0 {
        return None;
    }
    let remaining_mah = capacity_mah as f32 * percent as f32 / 100.0;
    Some(remaining_mah / average_ma / 24.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curve_hits_declared_points() {
        assert_eq!(lipo_percent(4200), 100);
        assert_eq!(lipo_percent(4000), 90);
        assert_eq!(lipo_percent(3750), 50);
        assert_eq!(lipo_percent(3450), 5);
        assert_eq!(lipo_percent(3300), 0);
        assert_eq!(lipo_percent(3200), 0);
        assert_eq!(lipo_percent(4300), 100);
    }

    #[test]
    fn curve_interpolates_between_points() {
        let pct = lipo_percent(3700);
        assert!((38..=42).contains(&pct), "3700 mV gave {pct}");
    }

    #[test]
    fn absent_battery_is_not_zero_percent() {
        let absent = BatteryReading::new(300);
        assert!(!absent.present());
        assert_eq!(absent.percent(), None);
        let present = BatteryReading::new(3800);
        assert!(present.present());
        assert!(present.percent().unwrap() > 50);
    }

    #[test]
    fn divider_doubles_the_pin_voltage() {
        assert_eq!(battery_mv_from_adc(1990), 3980);
        assert_eq!(battery_mv_from_adc(0), 0);
    }

    #[test]
    fn modes_enter_at_the_declared_thresholds() {
        assert_eq!(power_mode(None), PowerMode::Normal);
        assert_eq!(power_mode(Some(30)), PowerMode::Normal);
        assert_eq!(power_mode(Some(25)), PowerMode::Eco);
        assert_eq!(power_mode(Some(12)), PowerMode::Survival);
        assert_eq!(effective_interval_s(300, PowerMode::Eco), 600);
        assert_eq!(effective_interval_s(300, PowerMode::Survival), 1200);
        assert_eq!(publish_divisor(PowerMode::Survival), 4);
    }

    #[test]
    fn duty_cycle_current_is_between_the_two_extremes() {
        let current = average_current_ma(300, 3000, 90.0, 0.05);
        assert!(current > 0.05 && current < 90.0);
        assert!((current - 0.95).abs() < 0.05, "current was {current}");
    }

    #[test]
    fn autonomy_matches_a_hand_calculation() {
        // 2000 mAh at 50 % is 1000 mAh; at 10 mA that is 100 hours = 4.16 days.
        let days = autonomy_days(2000, Some(50), 10.0).unwrap();
        assert!((days - 4.166).abs() < 0.01);
        assert_eq!(autonomy_days(2000, None, 10.0), None);
    }

    #[test]
    fn modes_are_left_five_points_above_where_they_are_entered() {
        use PowerMode::*;
        // Entering is unchanged.
        assert_eq!(power_mode_after(Normal, Some(26)), Normal);
        assert_eq!(power_mode_after(Normal, Some(25)), Eco);
        assert_eq!(power_mode_after(Normal, Some(12)), Survival);
        assert_eq!(power_mode_after(Eco, Some(12)), Survival);
        // Noise around 25 % no longer flips the mode back.
        assert_eq!(power_mode_after(Eco, Some(26)), Eco);
        assert_eq!(power_mode_after(Eco, Some(29)), Eco);
        assert_eq!(power_mode_after(Eco, Some(30)), Normal);
        // Survival is left for eco at 17 %, and straight to normal at 30 %.
        assert_eq!(power_mode_after(Survival, Some(13)), Survival);
        assert_eq!(power_mode_after(Survival, Some(16)), Survival);
        assert_eq!(power_mode_after(Survival, Some(17)), Eco);
        assert_eq!(power_mode_after(Survival, Some(30)), Normal);
        // USB, or a cell that disappeared, is normal mode.
        assert_eq!(power_mode_after(Survival, None), Normal);
    }

    #[test]
    fn a_noisy_reading_near_the_threshold_settles_in_one_mode() {
        let readings = [27u8, 25, 27, 24, 26, 25, 28, 26];
        let mut mode = PowerMode::Normal;
        let mut switches = 0;
        for pct in readings {
            let next = power_mode_after(mode, Some(pct));
            if next != mode {
                switches += 1;
            }
            mode = next;
        }
        assert_eq!(mode, PowerMode::Eco);
        assert_eq!(switches, 1);
    }
}
