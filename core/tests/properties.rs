//! Property tests: invariants that must hold for every input, not only for
//! the hand-picked cases in the unit tests.
//!
//! The station reads its own flash after power cuts and parses forms typed by
//! anyone on the network, so "never panics on arbitrary bytes" matters as much
//! as "the alert rules agree with themselves". Run with
//! `cargo +stable test -p barnowl-core --target <host triple>`; set
//! `PROPTEST_CASES` to search harder.

use barnowl_core::alerts::{
    ALERT_COLD, ALERT_MOLD, ALERT_RAIN, ALERT_SELF, Alerts, Inputs, Thresholds, evaluate,
};
use barnowl_core::battery::{PowerMode, lipo_percent, power_mode, power_mode_after};
use barnowl_core::config::{Config, STATS_LEN, Stats};
use barnowl_core::history::{HISTORY_CAPACITY, History};
use barnowl_core::http::{request_complete, url_decode, write_json_str};
use barnowl_core::sample::{FLAG_BATTERY_PRESENT, FLAG_SENSOR_OK, RECORD_SIZE, Sample};
use proptest::prelude::*;

fn any_sample() -> impl Strategy<Value = Sample> {
    (
        any::<u32>(),
        any::<i16>(),
        any::<u16>(),
        any::<u32>(),
        any::<u16>(),
        any::<u16>(),
    )
        .prop_map(|(ts, t, rh, p, mv, flags)| Sample::new(ts, t, rh, p, mv, flags))
}

/// A plausible station sample at `ts`: sensor working, cell present.
fn reading(ts: u32, temp: f32, rh: f32, press: f32) -> Sample {
    Sample::new(
        ts,
        (temp * 100.0) as i16,
        (rh * 100.0) as u16,
        (press * 100.0) as u32,
        3900,
        FLAG_SENSOR_OK | FLAG_BATTERY_PRESENT,
    )
}

proptest! {
    // ---- flash formats --------------------------------------------------

    #[test]
    fn a_record_roundtrips_through_flash(sample in any_sample()) {
        prop_assert_eq!(Sample::unpack(&sample.pack()), Some(sample));
    }

    #[test]
    fn a_single_flipped_bit_is_always_rejected(sample in any_sample(), bit in 0usize..(RECORD_SIZE * 8)) {
        let mut bytes = sample.pack();
        bytes[bit / 8] ^= 1 << (bit % 8);
        // CRC-16 catches every single-bit error.
        prop_assert_eq!(Sample::unpack(&bytes), None);
    }

    #[test]
    fn arbitrary_bytes_never_panic_the_decoders(bytes in proptest::collection::vec(any::<u8>(), 0..256)) {
        let _ = Config::decode(&bytes);
        let _ = Stats::decode(&bytes);
        let _ = Stats::decode_carry(&bytes);
        if bytes.len() >= RECORD_SIZE {
            let mut record = [0u8; RECORD_SIZE];
            record.copy_from_slice(&bytes[..RECORD_SIZE]);
            let _ = Sample::unpack(&record);
        }
    }

    #[test]
    fn a_decoded_config_is_always_sanitized(bytes in proptest::collection::vec(any::<u8>(), 160..161)) {
        if let Some(config) = Config::decode(&bytes) {
            let mut clamped = config;
            clamped.sanitize();
            prop_assert_eq!(clamped, config);
        }
    }

    #[test]
    fn config_roundtrips_with_any_credentials(
        ssid in "\\PC{0,8}",
        pass in "\\PC{0,16}",
        interval in any::<u16>(),
        publish in any::<u8>(),
    ) {
        let mut config = Config::default();
        prop_assume!(config.set_ssid(&ssid) && config.set_password(&pass));
        config.interval_s = interval;
        config.publish_every = publish;
        config.sanitize();
        let decoded = Config::decode(&config.encode()).unwrap();
        prop_assert_eq!(decoded, config);
        prop_assert_eq!(decoded.ssid_str(), ssid.as_str());
        prop_assert_eq!(decoded.password_str(), pass.as_str());
    }

    #[test]
    fn stats_roundtrip_and_total_awake_is_exact(wakes in proptest::collection::vec(0u32..120_000, 0..200)) {
        let mut stats = Stats::default();
        for ms in &wakes {
            stats.note_awake(*ms);
        }
        let total_ms: u64 = wakes.iter().map(|ms| *ms as u64).sum();
        prop_assert_eq!(
            stats.total_awake_s as u64 * 1000 + stats.awake_ms_remainder as u64,
            total_ms
        );
        let encoded = stats.encode();
        prop_assert_eq!(encoded.len(), STATS_LEN);
        prop_assert_eq!(Stats::decode(&encoded), Some(stats));
        prop_assert_eq!(Stats::decode_carry(&stats.encode_carry(7)), Some((stats, 7)));
    }

    // ---- history ring ---------------------------------------------------

    #[test]
    fn the_ring_keeps_the_newest_samples_in_order(count in 0usize..(3 * HISTORY_CAPACITY)) {
        let mut history = History::new();
        for i in 0..count {
            history.push(reading(1_000 + i as u32, 20.0, 50.0, 1013.0));
        }
        prop_assert_eq!(history.len(), count.min(HISTORY_CAPACITY));
        let kept: Vec<u32> = history.iter().map(|s| s.ts).collect();
        let expected: Vec<u32> = (count.saturating_sub(HISTORY_CAPACITY)..count)
            .map(|i| 1_000 + i as u32)
            .collect();
        prop_assert_eq!(kept, expected);
        let reversed: Vec<u32> = history.iter_rev().map(|s| s.ts).collect();
        prop_assert!(reversed.windows(2).all(|w| w[0] > w[1]));
    }

    #[test]
    fn record_keeps_entries_one_interval_apart(
        steps in proptest::collection::vec(1u32..120, 2..400),
        spacing in 60u32..900,
    ) {
        let mut history = History::new();
        let mut ts = 1_700_000_000u32;
        for step in steps {
            ts += step;
            history.record(reading(ts, 20.0, 50.0, 1013.0), spacing);
        }
        // Every entry but the newest is at least `spacing` after the one
        // before it; the newest is always the latest reading.
        let all: Vec<u32> = history.iter().map(|s| s.ts).collect();
        prop_assert_eq!(*all.last().unwrap(), ts);
        if all.len() > 2 {
            for pair in all[..all.len() - 1].windows(2) {
                prop_assert!(pair[1] - pair[0] >= spacing, "{:?}", pair);
            }
        }
    }

    // ---- alert rules ----------------------------------------------------

    #[test]
    fn rising_or_flat_pressure_never_means_rain(
        rises in proptest::collection::vec(0.0f32..0.5, 10..72),
    ) {
        let mut history = History::new();
        let mut press = 1000.0;
        let mut previous = Alerts::none();
        for (i, rise) in rises.iter().enumerate() {
            press += rise;
            let ts = 1_000_000 + i as u32 * 300;
            history.push(reading(ts, 20.0, 50.0, press));
            previous = evaluate(&Inputs {
                history: &history,
                now: ts,
                sensor_ok: true,
                battery_percent: Some(80),
                previous,
                thresholds: Thresholds::default(),
            });
            prop_assert!(!previous.is_active(ALERT_RAIN));
        }
    }

    #[test]
    fn cold_holds_until_it_is_warmer_than_the_release(
        temps in proptest::collection::vec(-5.0f32..10.0, 2..60),
    ) {
        let th = Thresholds::default();
        let mut history = History::new();
        let mut previous = Alerts::none();
        for (i, temp) in temps.iter().enumerate() {
            let ts = 1_000_000 + i as u32 * 300;
            history.push(reading(ts, *temp, 50.0, 1013.0));
            let was = previous.is_active(ALERT_COLD);
            previous = evaluate(&Inputs {
                history: &history,
                now: ts,
                sensor_ok: true,
                battery_percent: Some(80),
                previous,
                thresholds: th,
            });
            let stored = history.latest().unwrap().temp_c();
            let expected = if was { stored <= th.cold_clear_c } else { stored <= th.cold_c };
            prop_assert_eq!(previous.is_active(ALERT_COLD), expected);
        }
    }

    /// The journal is the only memory a battery wake has. Restoring the alert
    /// state from it must give the same alerts and onsets as a station that
    /// never slept.
    #[test]
    fn restoring_from_the_journal_matches_a_station_that_never_slept(
        steps in proptest::collection::vec((-0.3f32..0.3, -3.0f32..3.0, -1.5f32..1.5, any::<bool>()), 1..150),
    ) {
        let th = Thresholds::default();
        let (mut bench, mut battery) = (History::new(), History::new());
        let mut kept = Alerts::none();
        let (mut press, mut rh, mut temp) = (1010.0f32, 60.0f32, 6.0f32);
        for (i, (dp, drh, dt, sensor_ok)) in steps.iter().enumerate() {
            press += dp;
            rh = (rh + drh).clamp(20.0, 99.0);
            temp = (temp + dt).clamp(-10.0, 30.0);
            let ts = 1_000_000 + i as u32 * 300;
            let mut sample = reading(ts, temp, rh, press);
            if !sensor_ok {
                sample = Sample::new(ts, 0, 0, 0, 3900, FLAG_BATTERY_PRESENT);
            }
            let restored = Alerts::restore(&battery, &th);
            for (history, previous) in [(&mut bench, kept), (&mut battery, restored)] {
                history.push(sample);
                let alerts = evaluate(&Inputs {
                    history,
                    now: ts,
                    sensor_ok: *sensor_ok,
                    battery_percent: Some(80),
                    previous,
                    thresholds: th,
                });
                let latest = *history.latest().unwrap();
                let mut rebuilt: Vec<Sample> = history.iter().copied().collect();
                rebuilt.pop();
                rebuilt.push(latest.with_alerts(alerts.bits()));
                history.load(&rebuilt);
            }
            kept = evaluate(&Inputs {
                history: &bench,
                now: ts,
                sensor_ok: *sensor_ok,
                battery_percent: Some(80),
                previous: kept,
                thresholds: th,
            });
            let journal = Alerts::restore(&battery, &th);
            prop_assert_eq!(journal.bits(), kept.bits(), "wake {}", i);
            for id in [ALERT_RAIN, ALERT_MOLD, ALERT_COLD, ALERT_SELF] {
                if kept.is_active(id) {
                    prop_assert_eq!(journal.since(id), kept.since(id), "onset of {} at wake {}", id, i);
                }
            }
        }
    }

    // ---- battery --------------------------------------------------------

    #[test]
    fn the_lipo_curve_is_monotonic_and_bounded(a in any::<u16>(), b in any::<u16>()) {
        let (low, high) = if a <= b { (a, b) } else { (b, a) };
        prop_assert!(lipo_percent(low) <= lipo_percent(high));
        prop_assert!(lipo_percent(high) <= 100);
    }

    #[test]
    fn hysteresis_only_ever_delays_leaving_a_mode(previous in 0u8..3, pct in 0u8..=100) {
        let previous = PowerMode::from_u8(previous);
        let stateless = power_mode(Some(pct));
        let held = power_mode_after(previous, Some(pct));
        // Never a more relaxed mode than the stateless rule picks...
        prop_assert!(held.as_u8() >= stateless.as_u8());
        // ...and never a stricter one than where the station already was.
        prop_assert!(held.as_u8() <= previous.as_u8().max(stateless.as_u8()));
    }

    // ---- HTTP helpers ---------------------------------------------------

    #[test]
    fn percent_encoding_roundtrips_any_text(text in "\\PC{0,40}") {
        let mut encoded = String::new();
        for byte in text.bytes() {
            if byte.is_ascii_alphanumeric() {
                encoded.push(byte as char);
            } else if byte == b' ' {
                encoded.push('+');
            } else {
                encoded.push_str(&format!("%{byte:02X}"));
            }
        }
        let mut buffer = vec![0u8; encoded.len()];
        prop_assert_eq!(url_decode(&encoded, &mut buffer), Ok(text.as_str()));
    }

    #[test]
    fn url_decode_never_panics(text in "\\PC{0,64}") {
        let mut buffer = vec![0u8; text.len()];
        let _ = url_decode(&text, &mut buffer);
    }

    #[test]
    fn a_request_is_complete_only_with_its_whole_body(body in "[a-z=&]{0,64}", cut in 0usize..64) {
        let request = format!("POST /setup HTTP/1.1\r\nContent-Length: {}\r\n\r\n{}", body.len(), body);
        prop_assert!(request_complete(request.as_bytes()));
        let cut = cut.min(body.len());
        if cut > 0 {
            prop_assert!(!request_complete(&request.as_bytes()[..request.len() - cut]));
        }
    }

    #[test]
    fn escaped_text_is_a_valid_json_string_body(text in "\\PC{0,40}") {
        let mut out = String::new();
        write_json_str(&mut out, &text).unwrap();
        // No raw quote, no raw control character, and every backslash starts
        // a complete escape.
        let mut chars = out.chars().peekable();
        while let Some(c) = chars.next() {
            prop_assert!(c != '"' && (c as u32) >= 0x20, "raw {:?} in {:?}", c, out);
            if c == '\\' {
                let next = chars.next();
                prop_assert!(matches!(next, Some('"' | '\\' | 'n' | 'r' | 't' | 'u')), "{:?}", out);
            }
        }
    }
}

#[test]
fn mold_and_cold_ids_are_distinct_bits() {
    // The journal stores alerts as four bits; restore relies on one per id.
    let ids = [ALERT_RAIN, ALERT_MOLD, ALERT_COLD, ALERT_SELF];
    let mask = ids.iter().fold(0u8, |acc, id| acc | (1 << id));
    assert_eq!(mask, 0x0F);
}
