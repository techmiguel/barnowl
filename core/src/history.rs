//! A bounded, chronological history of samples.
//!
//! `HISTORY_CAPACITY` samples at the default five minute interval is exactly
//! 24 hours. The flash journal keeps about ten days, but the screen and the
//! decision rules only ever look at this window, which keeps the RAM cost fixed
//! and makes every rule testable with a small, explicit dataset.

use crate::sample::Sample;

/// 24 hours at one sample every five minutes.
pub const HISTORY_CAPACITY: usize = 288;

/// Ring of the newest [`HISTORY_CAPACITY`] samples, oldest first.
#[derive(Clone)]
pub struct History {
    buf: [Sample; HISTORY_CAPACITY],
    /// Index of the oldest element when `len > 0`.
    head: usize,
    len: usize,
}

impl Default for History {
    fn default() -> Self {
        Self::new()
    }
}

impl History {
    /// An empty history.
    pub const fn new() -> Self {
        Self {
            buf: [Sample::ZERO; HISTORY_CAPACITY],
            head: 0,
            len: 0,
        }
    }

    /// Remove every sample.
    pub fn clear(&mut self) {
        self.head = 0;
        self.len = 0;
    }

    /// Number of samples held.
    pub fn len(&self) -> usize {
        self.len
    }

    /// Whether no sample is held.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Whether the ring is full (the next push drops the oldest sample).
    pub fn is_full(&self) -> bool {
        self.len == HISTORY_CAPACITY
    }

    /// Most samples the ring holds.
    pub fn capacity(&self) -> usize {
        HISTORY_CAPACITY
    }

    /// Append `sample`, dropping the oldest one when full.
    pub fn push(&mut self, sample: Sample) {
        if self.len < HISTORY_CAPACITY {
            let index = (self.head + self.len) % HISTORY_CAPACITY;
            self.buf[index] = sample;
            self.len += 1;
        } else {
            self.buf[self.head] = sample;
            self.head = (self.head + 1) % HISTORY_CAPACITY;
        }
    }

    /// Replace the contents with the tail of `samples`, keeping the newest
    /// `HISTORY_CAPACITY` entries in chronological order.
    pub fn load(&mut self, samples: &[Sample]) {
        self.clear();
        let start = samples.len().saturating_sub(HISTORY_CAPACITY);
        for sample in &samples[start..] {
            self.push(*sample);
        }
    }

    /// Oldest to newest.
    pub fn iter(&self) -> impl Iterator<Item = &Sample> + '_ {
        (0..self.len).map(move |offset| &self.buf[(self.head + offset) % HISTORY_CAPACITY])
    }

    /// Newest to oldest.
    pub fn iter_rev(&self) -> impl Iterator<Item = &Sample> + '_ {
        (0..self.len)
            .rev()
            .map(move |offset| &self.buf[(self.head + offset) % HISTORY_CAPACITY])
    }

    /// Sample `index`, counted from the oldest.
    pub fn get(&self, index: usize) -> Option<&Sample> {
        if index >= self.len {
            None
        } else {
            Some(&self.buf[(self.head + index) % HISTORY_CAPACITY])
        }
    }

    /// Oldest sample held.
    pub fn oldest(&self) -> Option<&Sample> {
        self.get(0)
    }

    /// Newest sample held.
    pub fn latest(&self) -> Option<&Sample> {
        self.get(self.len.saturating_sub(1))
    }

    /// Latest sample at or before `ts` (used to compare "one hour ago").
    pub fn at_or_before(&self, ts: u32) -> Option<&Sample> {
        self.iter_rev()
            .find(|sample| sample.ts != 0 && sample.ts <= ts)
    }

    /// The first sample at or after `ts`.
    pub fn at_or_after(&self, ts: u32) -> Option<&Sample> {
        self.iter().find(|sample| sample.ts != 0 && sample.ts >= ts)
    }

    /// Drop samples older than `now - window_s` and return coverage in seconds.
    pub fn coverage_s(&self, now: u32, window_s: u32) -> u32 {
        let cutoff = now.saturating_sub(window_s);
        let mut first = None;
        let mut last = None;
        for sample in self.iter() {
            if sample.ts != 0 && sample.ts >= cutoff && sample.ts <= now {
                first.get_or_insert(sample.ts);
                last = Some(sample.ts);
            }
        }
        match (first, last) {
            (Some(first), Some(last)) => last.saturating_sub(first),
            _ => 0,
        }
    }

    /// Add a sample while keeping consecutive entries at least `min_spacing_s`
    /// apart.
    ///
    /// The newest entry is replaced, instead of a new one being added, while it
    /// is less than `min_spacing_s` newer than the entry before it. The newest
    /// entry is therefore always the latest reading, and a caller that measures
    /// every few seconds (bench mode) still keeps a history whose windows span
    /// hours, as in battery mode. Samples without a wall-clock time, or a clock
    /// that moved backwards, are always added.
    pub fn record(&mut self, sample: Sample, min_spacing_s: u32) {
        if self.len >= 2 && sample.ts != 0 {
            let latest = self.buf[(self.head + self.len - 1) % HISTORY_CAPACITY];
            let before = self.buf[(self.head + self.len - 2) % HISTORY_CAPACITY];
            if latest.ts != 0
                && before.ts != 0
                && sample.ts >= latest.ts
                && latest.ts >= before.ts
                && latest.ts - before.ts < min_spacing_s
            {
                self.buf[(self.head + self.len - 1) % HISTORY_CAPACITY] = sample;
                return;
            }
        }
        self.push(sample);
    }

    /// Mean relative humidity over the last `window_s` seconds.
    ///
    /// Returns `None` unless there are at least four valid samples spanning
    /// 70 % of the window, the same coverage rule as the pressure drop.
    pub fn mean_rh(&self, now: u32, window_s: u32) -> Option<f32> {
        let cutoff = now.saturating_sub(window_s);
        let mut sum = 0.0f32;
        let mut count = 0u32;
        let mut first_ts = None;
        let mut last_ts = 0u32;
        for sample in self.iter() {
            if sample.ts != 0 && sample.ts >= cutoff && sample.ts <= now && sample.sensor_ok() {
                sum += sample.rh_pct();
                count += 1;
                first_ts.get_or_insert(sample.ts);
                last_ts = sample.ts;
            }
        }
        if count < 4 {
            return None;
        }
        let span = last_ts.saturating_sub(first_ts?);
        if span < window_s.saturating_mul(7) / 10 {
            return None;
        }
        Some(sum / count as f32)
    }

    /// Pressure drop in hPa over `window_s`: positive means falling pressure.
    ///
    /// Returns `None` unless the window is at least 70 % covered, so a station
    /// that just rebooted cannot invent a rain warning from two samples.
    pub fn pressure_drop(&self, now: u32, window_s: u32) -> Option<f32> {
        let cutoff = now.saturating_sub(window_s);
        let mut first: Option<&Sample> = None;
        let mut last: Option<&Sample> = None;
        let mut count = 0u32;
        for sample in self.iter() {
            if sample.ts != 0 && sample.ts >= cutoff && sample.ts <= now && sample.sensor_ok() {
                if first.is_none() {
                    first = Some(sample);
                }
                last = Some(sample);
                count += 1;
            }
        }
        let (first, last) = (first?, last?);
        if count < 4 {
            return None;
        }
        let span = last.ts.saturating_sub(first.ts);
        if span < window_s.saturating_mul(7) / 10 {
            return None;
        }
        Some(first.press_hpa() - last.press_hpa())
    }

    /// Linear pressure slope in hPa per hour over the last `window_s` seconds.
    /// Needs four points and a 70 % covered window.
    pub fn pressure_slope(&self, now: u32, window_s: u32) -> Option<f32> {
        let cutoff = now.saturating_sub(window_s);
        let mut n = 0.0f32;
        let mut sum_x = 0.0f32;
        let mut sum_y = 0.0f32;
        let mut sum_xy = 0.0f32;
        let mut sum_xx = 0.0f32;
        let mut first_ts = None;
        let mut last_ts = 0u32;
        for sample in self.iter() {
            if sample.ts != 0 && sample.ts >= cutoff && sample.ts <= now && sample.sensor_ok() {
                let x = sample.ts.saturating_sub(cutoff) as f32 / 3600.0;
                let y = sample.press_hpa();
                n += 1.0;
                sum_x += x;
                sum_y += y;
                sum_xy += x * y;
                sum_xx += x * x;
                first_ts.get_or_insert(sample.ts);
                last_ts = sample.ts;
            }
        }
        if n < 4.0 {
            return None;
        }
        let span = last_ts.saturating_sub(first_ts?);
        if span < window_s.saturating_mul(7) / 10 {
            return None;
        }
        let denominator = n * sum_xx - sum_x * sum_x;
        if denominator.abs() < f32::EPSILON {
            return None;
        }
        Some((n * sum_xy - sum_x * sum_y) / denominator)
    }

    /// Timestamp of the earliest sample in the contiguous run ending at the
    /// newest sample that satisfies `predicate`. This is how "since when" is
    /// reconstructed after a reboot without storing a second state machine.
    pub fn run_start_while(&self, predicate: impl Fn(&Sample) -> bool) -> Option<u32> {
        let mut onset = None;
        for sample in self.iter_rev() {
            if sample.ts == 0 {
                break;
            }
            if predicate(sample) {
                onset = Some(sample.ts);
            } else {
                break;
            }
        }
        onset
    }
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
    fn ring_keeps_the_newest_samples_in_order() {
        let mut history = History::new();
        for i in 0..(HISTORY_CAPACITY + 10) {
            history.push(sample(1000 + i as u32, 20.0, 50.0, 1013.0));
        }
        assert_eq!(history.len(), HISTORY_CAPACITY);
        assert_eq!(
            history.latest().unwrap().ts,
            1000 + HISTORY_CAPACITY as u32 + 9
        );
        assert_eq!(history.oldest().unwrap().ts, 1000 + 10);
        let timestamps: [u32; 3] = [
            history.get(0).unwrap().ts,
            history.get(1).unwrap().ts,
            history.get(2).unwrap().ts,
        ];
        assert_eq!(timestamps, [1010, 1011, 1012]);
    }

    #[test]
    fn pressure_drop_needs_coverage() {
        let mut history = History::new();
        for i in 0..13 {
            history.push(sample(
                1_000_000 + i * 900,
                20.0,
                50.0,
                1013.0 - i as f32 * 0.2,
            ));
        }
        let drop = history
            .pressure_drop(1_000_000 + 12 * 900, 3 * 3600)
            .unwrap();
        assert!((drop - 2.4).abs() < 0.01);
    }

    #[test]
    fn a_short_history_cannot_claim_three_hours() {
        let mut history = History::new();
        for i in 0..3 {
            history.push(sample(1_000_000 + i * 60, 20.0, 50.0, 1013.0 - i as f32));
        }
        assert_eq!(history.pressure_drop(1_000_000 + 120, 3 * 3600), None);
    }

    #[test]
    fn mean_humidity_uses_only_the_window() {
        let mut history = History::new();
        for i in 0..12 {
            history.push(sample(
                1_000_000 + i * 1800,
                20.0,
                if i < 6 { 50.0 } else { 80.0 },
                1013.0,
            ));
        }
        let mean = history.mean_rh(1_000_000 + 11 * 1800, 6 * 3600).unwrap();
        assert!((mean - 65.0).abs() < 0.01);
    }

    #[test]
    fn mean_humidity_needs_coverage() {
        // Four humid samples five minutes apart after a reboot cover 15 min of
        // a 6 h window: not enough to have an opinion.
        let mut history = History::new();
        for i in 0..4 {
            history.push(sample(1_000_000 + i * 300, 20.0, 85.0, 1013.0));
        }
        assert_eq!(history.mean_rh(1_000_000 + 900, 6 * 3600), None);
    }

    #[test]
    fn record_keeps_entries_spaced_and_the_latest_current() {
        let mut history = History::new();
        for i in 0..=120u32 {
            history.record(sample(1_000_000 + i * 5, 20.0, 50.0, 1013.0), 300);
        }
        // 600 s of 5 s readings keep one entry every 300 s, the newest last.
        let timestamps: std::vec::Vec<u32> = history.iter().map(|s| s.ts).collect();
        assert_eq!(timestamps, std::vec![1_000_000, 1_000_300, 1_000_600]);
        assert_eq!(history.latest().unwrap().ts, 1_000_600);
    }

    #[test]
    fn record_without_wall_clock_always_appends() {
        let mut history = History::new();
        for _ in 0..5 {
            history.record(sample(0, 20.0, 50.0, 1013.0), 300);
        }
        assert_eq!(history.len(), 5);
    }

    #[test]
    fn slope_is_negative_when_pressure_falls() {
        let mut history = History::new();
        for i in 0..13 {
            history.push(sample(
                1_000_000 + i * 900,
                20.0,
                50.0,
                1013.0 - i as f32 * 0.2,
            ));
        }
        let slope = history
            .pressure_slope(1_000_000 + 12 * 900, 3 * 3600)
            .unwrap();
        assert!(slope < -0.5, "slope was {slope}");
    }

    #[test]
    fn run_start_stops_at_the_first_break() {
        let mut history = History::new();
        let temps = [20.0, 10.0, 2.0, 1.0, 0.0, 4.0, 2.0];
        for (i, temp) in temps.iter().enumerate() {
            history.push(sample(1000 + i as u32, *temp, 50.0, 1013.0));
        }
        let onset = history.run_start_while(|s| s.temp_c() <= 3.0).unwrap();
        assert_eq!(onset, 1006);
    }

    #[test]
    fn load_keeps_only_the_tail() {
        let samples: [Sample; 5] = [
            sample(1, 1.0, 1.0, 1000.0),
            sample(2, 2.0, 2.0, 1001.0),
            sample(3, 3.0, 3.0, 1002.0),
            sample(4, 4.0, 4.0, 1003.0),
            sample(5, 5.0, 5.0, 1004.0),
        ];
        let mut history = History::new();
        history.load(&samples);
        assert_eq!(history.len(), 5);
        assert_eq!(history.latest().unwrap().ts, 5);
    }
}
