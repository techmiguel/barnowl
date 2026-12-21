//! Trend classification: rising, falling, stable, or not enough data.
//!
//! Trends compare the latest sample with a reference sample from a fixed
//! window ago. A deadband absorbs sensor noise so the screen does not flicker
//! between arrows.

use crate::history::History;

/// Direction of a quantity over its trend window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trend {
    /// Not enough history, or no valid reading.
    Unknown,
    /// Fell by at least the deadband.
    Falling,
    /// Within the deadband.
    Stable,
    /// Rose by at least the deadband.
    Rising,
}

impl Trend {
    /// ASCII arrow, because the OLED font is ASCII-only.
    pub const fn arrow(self) -> &'static str {
        match self {
            Self::Unknown => "?",
            Self::Falling => "v",
            Self::Stable => "=",
            Self::Rising => "^",
        }
    }

    /// Spanish label for the dashboard.
    pub const fn label_es(self) -> &'static str {
        match self {
            Self::Unknown => "sin datos",
            Self::Falling => "bajando",
            Self::Stable => "estable",
            Self::Rising => "subiendo",
        }
    }

    /// Identifier served by the API.
    pub const fn api(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::Falling => "falling",
            Self::Stable => "stable",
            Self::Rising => "rising",
        }
    }
}

/// Classify the change from `reference` to `current` with a symmetric deadband.
pub fn classify(current: f32, reference: f32, deadband: f32) -> Trend {
    let delta = current - reference;
    if delta >= deadband {
        Trend::Rising
    } else if delta <= -deadband {
        Trend::Falling
    } else {
        Trend::Stable
    }
}

/// Compare `now` with a sample at least `window_s` old. If the history does not
/// reach back half the window, the trend is unknown rather than invented.
/// Samples older than twice the window are ignored: after days switched off, the
/// journal still holds them, and they say nothing about the last hours.
///
/// Only samples with a working sensor count: a failed read is stored with
/// zeros, and comparing with it would draw an arrow from 0 C to the room.
fn trend_for(
    history: &History,
    now: u32,
    window_s: u32,
    deadband: f32,
    value: impl Fn(&crate::sample::Sample) -> f32,
) -> Trend {
    let Some(latest) = history.latest() else {
        return Trend::Unknown;
    };
    if latest.ts == 0 || !latest.sensor_ok() {
        return Trend::Unknown;
    }
    let oldest_ts = now.saturating_sub(window_s.saturating_mul(2));
    let valid = |sample: &&crate::sample::Sample| {
        sample.ts != 0 && sample.ts >= oldest_ts && sample.sensor_ok()
    };
    let reference_ts = now.saturating_sub(window_s);
    let reference = history
        .iter_rev()
        .filter(valid)
        .find(|sample| sample.ts <= reference_ts)
        .or_else(|| {
            history
                .iter()
                .find(valid)
                .filter(|s| s.ts <= now.saturating_sub(window_s / 2))
        });
    let Some(reference) = reference else {
        return Trend::Unknown;
    };
    if reference.ts == latest.ts {
        return Trend::Unknown;
    }
    classify(value(latest), value(reference), deadband)
}

/// Temperature trend over one hour, deadband 0.3 C.
pub fn temperature(history: &History, now: u32) -> Trend {
    trend_for(history, now, 3600, 0.3, |s| s.temp_c())
}

/// Humidity trend over one hour, deadband 2 %RH.
pub fn humidity(history: &History, now: u32) -> Trend {
    trend_for(history, now, 3600, 2.0, |s| s.rh_pct())
}

/// Pressure trend over three hours, deadband 0.3 hPa.
pub fn pressure(history: &History, now: u32) -> Trend {
    trend_for(history, now, 3 * 3600, 0.3, |s| s.press_hpa())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample::{FLAG_SENSOR_OK, Sample};

    fn sample(ts: u32, temp: f32, rh: f32, press: f32) -> Sample {
        Sample::new(
            ts,
            (temp * 100.0) as i16,
            (rh * 100.0) as u16,
            (press * 100.0) as u32,
            4000,
            FLAG_SENSOR_OK,
        )
    }

    #[test]
    fn deadband_absorbs_noise() {
        assert_eq!(classify(20.2, 20.0, 0.3), Trend::Stable);
        assert_eq!(classify(20.31, 20.0, 0.3), Trend::Rising);
        assert_eq!(classify(19.69, 20.0, 0.3), Trend::Falling);
    }

    fn history_with(points: &[(u32, f32, f32, f32)]) -> History {
        let mut history = History::new();
        for (ts, t, rh, p) in points {
            history.push(sample(*ts, *t, *rh, *p));
        }
        history
    }

    #[test]
    fn temperature_trend_compares_with_one_hour_ago() {
        let history = history_with(&[
            (1_000_000, 20.0, 50.0, 1013.0),
            (1_001_800, 20.1, 50.0, 1013.0),
            (1_003_600, 21.0, 50.0, 1013.0),
        ]);
        assert_eq!(temperature(&history, 1_003_600), Trend::Rising);
    }

    #[test]
    fn pressure_trend_needs_three_hours_of_history() {
        let history = history_with(&[
            (1_000_000, 20.0, 50.0, 1013.0),
            (1_000_900, 20.0, 50.0, 1012.0),
            (1_001_800, 20.0, 50.0, 1011.0),
        ]);
        assert_eq!(pressure(&history, 1_003_600), Trend::Unknown);
    }

    #[test]
    fn falling_pressure_is_detected() {
        let mut history = History::new();
        for i in 0..13 {
            history.push(sample(
                1_000_000 + i * 900,
                20.0,
                50.0,
                1013.0 - i as f32 * 0.2,
            ));
        }
        assert_eq!(pressure(&history, 1_000_000 + 12 * 900), Trend::Falling);
    }

    #[test]
    fn samples_from_before_a_long_outage_are_never_a_reference() {
        // Bench case: a week switched off, then 20 minutes of new samples.
        let mut history = history_with(&[
            (1_000_000, 27.0, 75.0, 1010.0),
            (1_600_000, 25.9, 66.2, 1014.0),
            (1_601_200, 25.9, 65.8, 1013.9),
        ]);
        let now = 1_601_200;
        assert_eq!(temperature(&history, now), Trend::Unknown);
        assert_eq!(humidity(&history, now), Trend::Unknown);
        assert_eq!(pressure(&history, now), Trend::Unknown);
        // Half a window of new samples is enough again.
        history.push(sample(1_601_800, 26.5, 66.0, 1013.9));
        assert_eq!(temperature(&history, 1_601_800), Trend::Rising);
        assert_eq!(pressure(&history, 1_601_800), Trend::Unknown);
    }

    #[test]
    fn a_failed_read_is_never_a_reference() {
        use crate::sample::Sample;
        let mut history = History::new();
        // One hour ago the sensor did not answer: the record holds zeros.
        history.push(Sample::new(1_000_000, 0, 0, 0, 4000, 0));
        history.push(sample(1_001_800, 20.0, 50.0, 1013.0));
        history.push(sample(1_003_600, 20.1, 50.0, 1013.0));
        // Without the filter this was "rising" (0 C to 20 C).
        assert_eq!(temperature(&history, 1_003_600), Trend::Stable);
        // A failed latest read has no trend at all.
        history.push(Sample::new(1_003_900, 0, 0, 0, 4000, 0));
        assert_eq!(temperature(&history, 1_003_900), Trend::Unknown);
    }
}
