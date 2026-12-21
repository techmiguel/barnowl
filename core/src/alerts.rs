//! The four alerts, their exact conditions, and the hysteresis around them.
//!
//! Every alert is decided on-chip from samples the station already measured.
//! Each one has a written condition (served by the API and printed in the
//! README), a message for the screen, and an onset time. There is no cloud,
//! no forecast and no hidden smoothing: the same inputs always produce the
//! same answer.

use crate::battery::lipo_percent;
use crate::history::History;

/// Rain likely: the pressure fell over the rain window. Bit 0 in the journal.
pub const ALERT_RAIN: u8 = 0;
/// Mold risk: the mean humidity stayed high over the mold window. Bit 1.
pub const ALERT_MOLD: u8 = 1;
/// Extreme cold, with a release threshold above the trigger. Bit 2.
pub const ALERT_COLD: u8 = 2;
/// Check the station: the sensor does not answer or the battery is low. Bit 3.
pub const ALERT_SELF: u8 = 3;
/// Number of alerts.
pub const ALERT_COUNT: usize = 4;
/// Mask with every alert bit set.
pub const ALERT_ALL: u8 = 0x0F;

/// Static description of one alert. These strings are part of the contract:
/// they are shown on the screen and in `/api/v1/now`.
#[derive(Clone, Copy)]
pub struct AlertInfo {
    /// One of the `ALERT_*` ids.
    pub id: u8,
    /// Spanish name served by the API (`"lluvia"`, `"moho"`...).
    pub name: &'static str,
    /// Short ASCII message that fits on the 128x64 OLED.
    pub message: &'static str,
    /// The condition, written so it can be argued with.
    pub condition: &'static str,
    /// Stable identifier for automations.
    pub api: &'static str,
}

/// Description of every alert, indexed by id.
pub const ALERT_INFOS: [AlertInfo; ALERT_COUNT] = [
    AlertInfo {
        id: ALERT_RAIN,
        name: "lluvia",
        message: "LLUVIA PROBABLE",
        condition: "presion cae >= 1.5 hPa en 3 h (ventana movil)",
        api: "rain",
    },
    AlertInfo {
        id: ALERT_MOLD,
        name: "moho",
        message: "RIESGO DE MOHO",
        condition: "humedad media >= 70 % durante 6 h",
        api: "mold",
    },
    AlertInfo {
        id: ALERT_COLD,
        name: "frio",
        message: "FRIO EXTREMO",
        condition: "temperatura <= 3.0 C; se retira a > 5.0 C",
        api: "cold",
    },
    AlertInfo {
        id: ALERT_SELF,
        name: "estado",
        message: "REVISAR ESTACION",
        condition: "sensor sin respuesta o bateria <= 15 %",
        api: "self",
    },
];

/// Description of the alert `id` (taken modulo [`ALERT_COUNT`]).
pub fn info(id: u8) -> &'static AlertInfo {
    &ALERT_INFOS[id as usize % ALERT_COUNT]
}

/// Active alerts plus the time each one started.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Alerts {
    bits: u8,
    since: [u32; ALERT_COUNT],
}

impl Alerts {
    /// No alert active.
    pub const fn none() -> Self {
        Self {
            bits: 0,
            since: [0; ALERT_COUNT],
        }
    }

    /// Build a state from its bit mask and onsets (Unix seconds, by id).
    pub const fn from_parts(bits: u8, since: [u32; ALERT_COUNT]) -> Self {
        Self { bits, since }
    }

    /// Bit mask of the active alerts, as stored in the journal.
    pub const fn bits(&self) -> u8 {
        self.bits
    }

    /// Onset of alert `id` in Unix seconds; meaningless when it is not active.
    pub const fn since(&self, id: u8) -> u32 {
        self.since[id as usize % ALERT_COUNT]
    }

    /// Whether alert `id` is active.
    pub const fn is_active(&self, id: u8) -> bool {
        self.bits & (1 << (id as usize % ALERT_COUNT)) != 0
    }

    /// Whether any alert is active.
    pub const fn any(&self) -> bool {
        self.bits != 0
    }

    /// Number of active alerts.
    pub const fn count(&self) -> u32 {
        self.bits.count_ones()
    }

    /// Mark alert `id` active since `since`.
    pub fn set(&mut self, id: u8, since: u32) {
        let index = id as usize % ALERT_COUNT;
        self.bits |= 1 << index;
        self.since[index] = since;
    }

    /// Highest-priority active alert: station health, cold, rain, mold.
    pub fn primary(&self) -> Option<&'static AlertInfo> {
        [ALERT_SELF, ALERT_COLD, ALERT_RAIN, ALERT_MOLD]
            .into_iter()
            .find(|id| self.is_active(*id))
            .map(info)
    }

    /// Rebuild the alert state that the newest sample in `history` recorded,
    /// with the onset each alert had when it fired.
    ///
    /// In battery mode every wake is a fresh boot, so the previous state comes
    /// from the journal. Each sample stores which alerts were active, but not
    /// since when: the onset is reconstructed from the run of consecutive
    /// samples that carry the alert, exactly as [`evaluate`] computed it when
    /// the alert fired. Rain and mold start where their window started (never
    /// before the oldest sample); cold and station health start at the first
    /// flagged sample.
    pub fn restore(history: &History, thresholds: &Thresholds) -> Self {
        let Some(latest) = history.latest() else {
            return Self::none();
        };
        let mut restored = Self::none();
        let oldest_ts = history
            .iter()
            .find(|sample| sample.ts != 0)
            .map(|sample| sample.ts)
            .unwrap_or(0);
        for id in [ALERT_RAIN, ALERT_MOLD, ALERT_COLD, ALERT_SELF] {
            let mask = 1u8 << id;
            if latest.alerts() & mask == 0 {
                continue;
            }
            let fired = history
                .run_start_while(|sample| sample.alerts() & mask != 0)
                .unwrap_or(latest.ts);
            let since = match id {
                ALERT_RAIN => fired
                    .saturating_sub(thresholds.rain_window_s)
                    .max(oldest_ts),
                ALERT_MOLD => fired
                    .saturating_sub(thresholds.mold_window_s)
                    .max(oldest_ts),
                _ => fired,
            }
            .min(fired);
            restored.set(id, since);
        }
        restored
    }

    /// All active alerts in priority order.
    pub fn active(&self) -> impl Iterator<Item = &'static AlertInfo> + '_ {
        [ALERT_SELF, ALERT_COLD, ALERT_RAIN, ALERT_MOLD]
            .into_iter()
            .filter(move |id| self.is_active(*id))
            .map(info)
    }
}

/// Thresholds, in the units the station actually compares.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Thresholds {
    /// Pressure drop over the window that raises rain, hPa.
    pub rain_drop_hpa: f32,
    /// Drop below which an active rain alert clears, hPa.
    pub rain_clear_drop_hpa: f32,
    /// Rain window, seconds (3 h).
    pub rain_window_s: u32,
    /// Mean relative humidity that raises mold, percent.
    pub mold_rh: f32,
    /// Mean humidity below which an active mold alert clears, percent.
    pub mold_clear_rh: f32,
    /// Mold window, seconds (6 h).
    pub mold_window_s: u32,
    /// Temperature at or below which cold is raised, degrees Celsius.
    pub cold_c: f32,
    /// Temperature above which an active cold alert clears, degrees Celsius.
    pub cold_clear_c: f32,
    /// Charge at or below which the station-health alert is raised, percent.
    pub low_battery_pct: u8,
}

impl Default for Thresholds {
    fn default() -> Self {
        Self {
            rain_drop_hpa: 1.5,
            rain_clear_drop_hpa: 0.8,
            rain_window_s: 3 * 3600,
            mold_rh: 70.0,
            mold_clear_rh: 65.0,
            mold_window_s: 6 * 3600,
            cold_c: 3.0,
            cold_clear_c: 5.0,
            low_battery_pct: 15,
        }
    }
}

/// Everything [`evaluate`] looks at.
pub struct Inputs<'a> {
    /// Measured samples, oldest first, including the current one.
    pub history: &'a History,
    /// Current Unix time, or 0 when the clock is unknown.
    pub now: u32,
    /// Whether the current reading is complete.
    pub sensor_ok: bool,
    /// State of charge, or `None` without a cell.
    pub battery_percent: Option<u8>,
    /// Previous alert state, used only for hysteresis and onset retention.
    pub previous: Alerts,
    /// Thresholds from the configuration.
    pub thresholds: Thresholds,
}

/// Evaluate all four alerts from history plus the current sensor/battery state.
pub fn evaluate(input: &Inputs<'_>) -> Alerts {
    let mut result = Alerts::none();
    let th = &input.thresholds;
    let history = input.history;

    // Rain: the pressure drop over a moving three hour window.
    if let Some(drop) = history.pressure_drop(input.now, th.rain_window_s) {
        let threshold = if input.previous.is_active(ALERT_RAIN) {
            th.rain_clear_drop_hpa
        } else {
            th.rain_drop_hpa
        };
        if drop >= threshold {
            let since = if input.previous.is_active(ALERT_RAIN) {
                input.previous.since(ALERT_RAIN)
            } else {
                clamp_since(history, input.now, th.rain_window_s)
            };
            result.set(ALERT_RAIN, since);
        }
    }

    // Mold: mean humidity over six hours, with a lower clear threshold.
    if let Some(mean_rh) = history.mean_rh(input.now, th.mold_window_s) {
        let threshold = if input.previous.is_active(ALERT_MOLD) {
            th.mold_clear_rh
        } else {
            th.mold_rh
        };
        if mean_rh >= threshold {
            let since = if input.previous.is_active(ALERT_MOLD) {
                input.previous.since(ALERT_MOLD)
            } else {
                clamp_since(history, input.now, th.mold_window_s)
            };
            result.set(ALERT_MOLD, since);
        }
    }

    // Cold: current temperature, with a five degree release so the banner does
    // not chatter around three degrees.
    if input.sensor_ok
        && let Some(latest) = history.latest()
    {
        let temp = latest.temp_c();
        let active = if input.previous.is_active(ALERT_COLD) {
            temp <= th.cold_clear_c
        } else {
            temp <= th.cold_c
        };
        if active {
            let since = if input.previous.is_active(ALERT_COLD) {
                input.previous.since(ALERT_COLD)
            } else {
                history
                    .run_start_while(|sample| sample.sensor_ok() && sample.temp_c() <= th.cold_c)
                    .unwrap_or(input.now)
            };
            result.set(ALERT_COLD, since);
        }
    }

    // The station's own health: a dead sensor or a battery in its last stretch.
    let low_battery = input
        .battery_percent
        .is_some_and(|pct| pct <= th.low_battery_pct);
    if !input.sensor_ok || low_battery {
        let onset = if input.previous.is_active(ALERT_SELF) {
            input.previous.since(ALERT_SELF)
        } else if !input.sensor_ok {
            history
                .run_start_while(|sample| !sample.sensor_ok())
                .unwrap_or(input.now)
        } else {
            history
                .run_start_while(|sample| {
                    sample.battery_present()
                        && lipo_percent(sample.battery_mv) <= th.low_battery_pct
                })
                .unwrap_or(input.now)
        };
        result.set(ALERT_SELF, onset);
    }

    result
}

fn clamp_since(history: &History, now: u32, window_s: u32) -> u32 {
    let cutoff = now.saturating_sub(window_s);
    history
        .oldest()
        .map(|sample| sample.ts.max(cutoff))
        .filter(|ts| *ts != 0)
        .unwrap_or(now)
}

#[cfg(test)]
mod tests {
    use std::vec::Vec;

    use super::*;
    use crate::sample::{FLAG_BATTERY_PRESENT, FLAG_SENSOR_OK, Sample};

    fn sample(ts: u32, temp: f32, rh: f32, press: f32, mv: u16) -> Sample {
        Sample::new(
            ts,
            (temp * 100.0) as i16,
            (rh * 100.0) as u16,
            (press * 100.0) as u32,
            mv,
            FLAG_SENSOR_OK | FLAG_BATTERY_PRESENT,
        )
    }

    fn history(points: &[(u32, f32, f32, f32, u16)]) -> History {
        let mut h = History::new();
        for (ts, t, rh, p, mv) in points {
            h.push(sample(*ts, *t, *rh, *p, *mv));
        }
        h
    }

    fn inputs<'a>(history: &'a History, now: u32, previous: Alerts) -> Inputs<'a> {
        Inputs {
            history,
            now,
            sensor_ok: true,
            battery_percent: Some(80),
            previous,
            thresholds: Thresholds::default(),
        }
    }

    #[test]
    fn rain_needs_a_sustained_three_hour_drop() {
        let mut points = Vec::new();
        for i in 0..13 {
            points.push((
                1_000_000 + i * 900,
                20.0,
                50.0,
                1013.0 - i as f32 * 0.2,
                4000,
            ));
        }
        let h = history(&points);
        let alerts = evaluate(&inputs(&h, 1_000_000 + 12 * 900, Alerts::none()));
        assert!(alerts.is_active(ALERT_RAIN));
        assert_eq!(alerts.since(ALERT_RAIN), 1_000_000);
    }

    #[test]
    fn stable_pressure_does_not_trigger_rain() {
        let mut points = Vec::new();
        for i in 0..13 {
            points.push((
                1_000_000 + i * 900,
                20.0,
                50.0,
                1013.0 + (i % 2) as f32 * 0.05,
                4000,
            ));
        }
        let h = history(&points);
        let alerts = evaluate(&inputs(&h, 1_000_000 + 12 * 900, Alerts::none()));
        assert!(!alerts.is_active(ALERT_RAIN));
    }

    #[test]
    fn rain_hysteresis_keeps_the_banner_after_the_drop_slows() {
        let mut previous = Alerts::none();
        previous.set(ALERT_RAIN, 900);
        let mut points = Vec::new();
        for i in 0..13 {
            points.push((
                1_000_000 + i * 900,
                20.0,
                50.0,
                1013.0 - i as f32 * 0.07,
                4000,
            ));
        }
        let h = history(&points);
        // Drop is 0.84 hPa: above the 0.8 clear threshold, below activation.
        let alerts = evaluate(&inputs(&h, 1_000_000 + 12 * 900, previous));
        assert!(alerts.is_active(ALERT_RAIN));
        assert_eq!(alerts.since(ALERT_RAIN), 900);
    }

    #[test]
    fn mold_needs_six_hours_of_high_humidity() {
        let mut points = Vec::new();
        for i in 0..13 {
            points.push((1_000_000 + i * 1800, 20.0, 75.0, 1013.0, 4000));
        }
        let h = history(&points);
        let alerts = evaluate(&inputs(&h, 1_000_000 + 12 * 1800, Alerts::none()));
        assert!(alerts.is_active(ALERT_MOLD));
    }

    #[test]
    fn dry_air_does_not_trigger_mold() {
        let mut points = Vec::new();
        for i in 0..13 {
            points.push((1_000_000 + i * 1800, 20.0, 55.0, 1013.0, 4000));
        }
        let h = history(&points);
        let alerts = evaluate(&inputs(&h, 1_000_000 + 12 * 1800, Alerts::none()));
        assert!(!alerts.is_active(ALERT_MOLD));
    }

    #[test]
    fn mold_does_not_fire_from_four_humid_samples_after_a_reboot() {
        let mut points = Vec::new();
        for i in 0..4 {
            points.push((1_000_000 + i * 300, 20.0, 85.0, 1013.0, 4000));
        }
        let h = history(&points);
        let alerts = evaluate(&inputs(&h, 1_000_000 + 3 * 300, Alerts::none()));
        assert!(!alerts.is_active(ALERT_MOLD));
    }

    /// The bench loop measures every 5 s. Recorded with the station interval
    /// as spacing, the RAM history still spans hours, so rain can fire there.
    #[test]
    fn rain_can_fire_in_bench_mode() {
        let mut h = History::new();
        let mut previous = Alerts::none();
        let start = 1_800_000_000u32;
        let mut fired_at = None;
        for step in 0..(4 * 3600 / 5) {
            let now = start + step * 5;
            // Pressure falls 0.6 hPa per hour.
            let press = 1013.0 - (step * 5) as f32 / 3600.0 * 0.6;
            let alerts = evaluate(&inputs(&h, now, previous));
            if alerts.is_active(ALERT_RAIN) && fired_at.is_none() {
                fired_at = Some(now - start);
            }
            previous = alerts;
            h.record(sample(now, 20.0, 50.0, press, 4000), 300);
        }
        let fired_at = fired_at.expect("rain never fired");
        assert!(
            (2 * 3600..4 * 3600).contains(&fired_at),
            "fired after {fired_at} s"
        );
    }

    #[test]
    fn cold_uses_a_five_degree_release() {
        let h = history(&[(1_000_000, 2.0, 50.0, 1013.0, 4000)]);
        let active = evaluate(&inputs(&h, 1_000_000, Alerts::none()));
        assert!(active.is_active(ALERT_COLD));

        let mut previous = Alerts::none();
        previous.set(ALERT_COLD, 999);
        let h = history(&[(1_000_000, 4.5, 50.0, 1013.0, 4000)]);
        let held = evaluate(&inputs(&h, 1_000_000, previous));
        assert!(held.is_active(ALERT_COLD));

        let h = history(&[(1_000_000, 6.0, 50.0, 1013.0, 4000)]);
        let cleared = evaluate(&inputs(&h, 1_000_000, previous));
        assert!(!cleared.is_active(ALERT_COLD));
    }

    #[test]
    fn dead_sensor_is_a_self_alert() {
        let h = history(&[(1_000_000, 20.0, 50.0, 1013.0, 4000)]);
        let mut input = inputs(&h, 1_000_000, Alerts::none());
        input.sensor_ok = false;
        let alerts = evaluate(&input);
        assert!(alerts.is_active(ALERT_SELF));
    }

    #[test]
    fn low_battery_is_a_self_alert() {
        let h = history(&[(1_000_000, 20.0, 50.0, 1013.0, 3450)]);
        let mut input = inputs(&h, 1_000_000, Alerts::none());
        input.battery_percent = Some(5);
        let alerts = evaluate(&input);
        assert!(alerts.is_active(ALERT_SELF));
    }

    /// Run `points` wake by wake, as battery mode does, and return the alert
    /// state after each wake. With `from_journal`, every wake starts from the
    /// state restored from history (a fresh boot after deep sleep); otherwise
    /// the previous state is kept in memory (bench mode).
    fn run_wakes(points: &[(u32, f32, f32, f32, u16)], from_journal: bool) -> Vec<Alerts> {
        let mut h = History::new();
        let mut kept = Alerts::none();
        let mut out = Vec::new();
        for (ts, t, rh, p, mv) in points {
            let previous = if from_journal {
                Alerts::restore(&h, &Thresholds::default())
            } else {
                kept
            };
            h.push(sample(*ts, *t, *rh, *p, *mv));
            let alerts = evaluate(&inputs(&h, *ts, previous));
            let latest = *h.latest().unwrap();
            h.load(&h.iter().copied().collect::<Vec<_>>()[..h.len() - 1]);
            h.push(latest.with_alerts(alerts.bits()));
            kept = alerts;
            out.push(alerts);
        }
        out
    }

    #[test]
    fn onset_survives_deep_sleep_like_it_does_on_the_bench() {
        // 6 h at 5 min: pressure falls 0.1 hPa per sample for four hours, the
        // air turns humid, and it gets cold for the last hour.
        let mut points = Vec::new();
        for i in 0..72u32 {
            let ts = 1_000_000 + i * 300;
            let press = 1013.0 - 0.1 * i.min(48) as f32;
            let temp = if i >= 60 { 2.0 } else { 12.0 };
            points.push((ts, temp, 80.0, press, 4000));
        }
        let bench = run_wakes(&points, false);
        let battery = run_wakes(&points, true);
        for (index, (b, j)) in bench.iter().zip(battery.iter()).enumerate() {
            assert_eq!(b.bits(), j.bits(), "bits differ at wake {index}");
            for id in [ALERT_RAIN, ALERT_MOLD, ALERT_COLD, ALERT_SELF] {
                assert_eq!(
                    b.since(id),
                    j.since(id),
                    "onset of {id} differs at wake {index}"
                );
            }
        }
        let last = battery.last().unwrap();
        assert!(last.is_active(ALERT_RAIN) && last.is_active(ALERT_COLD));
        assert_eq!(last.since(ALERT_COLD), 1_000_000 + 60 * 300);
        // The onset does not move with every wake.
        let rain_onsets: Vec<u32> = battery
            .iter()
            .filter(|a| a.is_active(ALERT_RAIN))
            .map(|a| a.since(ALERT_RAIN))
            .collect();
        assert!(rain_onsets.windows(2).all(|w| w[0] == w[1]));
    }

    #[test]
    fn restore_of_an_empty_history_is_no_alert() {
        assert_eq!(
            Alerts::restore(&History::new(), &Thresholds::default()),
            Alerts::none()
        );
    }

    #[test]
    fn priority_puts_station_health_first() {
        let mut alerts = Alerts::none();
        alerts.set(ALERT_MOLD, 1);
        alerts.set(ALERT_RAIN, 2);
        alerts.set(ALERT_SELF, 3);
        assert_eq!(alerts.primary().unwrap().id, ALERT_SELF);
        let order: Vec<u8> = alerts.active().map(|a| a.id).collect();
        assert_eq!(order, std::vec![ALERT_SELF, ALERT_RAIN, ALERT_MOLD]);
    }
}
