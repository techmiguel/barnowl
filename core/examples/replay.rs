//! A day at the station, on your computer.
//!
//! Replays 24 hours of synthetic weather through the same decision code the
//! ESP32 runs, one battery wake every five minutes. Like the firmware, each
//! wake starts from nothing but the journal (`Alerts::restore`), measures,
//! evaluates the four alerts and records the sample. The output is the
//! timeline the OLED banner and `/api/v1/now` would have shown.
//!
//! ```text
//! cargo +stable run -p barnowl-core --example replay --target x86_64-unknown-linux-gnu
//! ```
//!
//! The weather is made up to exercise every rule once: a cold front drops the
//! pressure 2.4 hPa in three hours, the night is humid, the early morning is
//! cold, and the sensor stops answering for a quarter of an hour.

use barnowl_core::alerts::{ALERT_INFOS, Alerts, Inputs, Thresholds, evaluate};
use barnowl_core::battery::{BatteryReading, PowerMode, power_mode_after};
use barnowl_core::history::History;
use barnowl_core::sample::{FLAG_BATTERY_PRESENT, FLAG_SENSOR_OK, Sample};
use barnowl_core::trend;

/// 2026-12-01 06:00 UTC.
const START: u32 = 1_796_104_800;
const INTERVAL_S: u32 = 300;

/// The weather at `minute` minutes after the start: (temp C, RH %, hPa).
fn weather(minute: u32) -> (f32, f32, f32) {
    let hour = minute as f32 / 60.0;
    // Pressure: flat, a front from 10:00 to 13:00, then a slow recovery.
    let press = if hour < 4.0 {
        1016.0
    } else if hour < 7.0 {
        1016.0 - 0.8 * (hour - 4.0)
    } else {
        (1013.6 + 0.15 * (hour - 7.0)).min(1016.0)
    };
    // Humidity: dry day, humid from 18:00 to 04:00.
    let rh = if (12.0..22.0).contains(&hour) {
        78.0
    } else {
        55.0
    };
    // Temperature: mild, cold between 03:00 and 05:00 the next morning.
    let temp = if (21.0..23.0).contains(&hour) {
        2.2
    } else {
        9.0 + 3.0 * ((hour - 8.0) / 24.0 * core::f32::consts::TAU).sin()
    };
    (temp, rh, press)
}

fn clock(ts: u32) -> String {
    let minutes = (ts % 86_400) / 60;
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

fn main() {
    let thresholds = Thresholds::default();
    let mut journal = History::new();
    let mut shown = Alerts::none();
    println!("barnowl replay: 24 h, one wake every {INTERVAL_S} s, battery mode\n");
    println!("time   event");

    for wake in 0..(24 * 3600 / INTERVAL_S) {
        let now = START + wake * INTERVAL_S;
        let minute = wake * INTERVAL_S / 60;
        // A fresh boot: everything comes from the journal.
        let previous = Alerts::restore(&journal, &thresholds);
        let last_mode = journal
            .latest()
            .map(|s| PowerMode::from_u8(s.mode()))
            .unwrap_or(PowerMode::Normal);

        let (temp, rh, press) = weather(minute);
        // The sensor misses three wakes in the afternoon.
        let sensor_ok = !(540..555).contains(&minute);
        // A 2000 mAh cell on the devkit, drawing about 1 % an hour.
        let battery = BatteryReading::new(4150u16.saturating_sub((wake / 2) as u16));
        let battery_pct = battery.percent();

        let mut flags = FLAG_BATTERY_PRESENT;
        if sensor_ok {
            flags |= FLAG_SENSOR_OK;
        }
        let measured = if sensor_ok {
            Sample::new(
                now,
                (temp * 100.0) as i16,
                (rh * 100.0) as u16,
                (press * 100.0) as u32,
                battery.mv,
                flags,
            )
        } else {
            Sample::new(now, 0, 0, 0, battery.mv, flags)
        };
        journal.push(measured);
        let alerts = evaluate(&Inputs {
            history: &journal,
            now,
            sensor_ok,
            battery_percent: battery_pct,
            previous,
            thresholds,
        });
        let mode = power_mode_after(last_mode, battery_pct);
        let stored = measured.with_alerts(alerts.bits()).with_mode(mode.as_u8());
        let mut samples: Vec<Sample> = journal.iter().copied().collect();
        samples.pop();
        samples.push(stored);
        journal.load(&samples);

        for info in ALERT_INFOS.iter() {
            let (was, is) = (shown.is_active(info.id), alerts.is_active(info.id));
            if is && !was {
                println!(
                    "{}  + {:<17} since {}  ({})",
                    clock(now),
                    info.message,
                    clock(alerts.since(info.id)),
                    info.condition
                );
            } else if was && !is {
                println!("{}  - {}", clock(now), info.message);
            }
        }
        if wake % 36 == 0 && sensor_ok {
            println!(
                "{}    {:>5.1} C {}  {:>4.0} % {}  {:>6.1} hPa {}  battery {:>3} %",
                clock(now),
                temp,
                trend::temperature(&journal, now).arrow(),
                rh,
                trend::humidity(&journal, now).arrow(),
                press,
                trend::pressure(&journal, now).arrow(),
                battery_pct.unwrap_or(0),
            );
        }
        shown = alerts;
    }
    println!(
        "\nbanner at the end: {}",
        shown.primary().map_or("none", |info| info.message)
    );
}
