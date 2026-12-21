//! Barnowl firmware.
//!
//! One wake is one measurement: sensor and battery, alert rules, flash journal,
//! screen, local network, sleep. No operating system, no cloud, no forecast
//! service. Every decision is made on the chip.

#![no_std]
#![no_main]
#![deny(
    clippy::mem_forget,
    reason = "mem::forget is generally not safe to do with esp_hal types"
)]
#![deny(clippy::large_stack_frames)]

extern crate alloc;

mod board;
mod dht11;
mod display;
mod net;
mod pending;
mod sensor;
mod storage;
mod timebase;

use barnowl_core::alerts::{Alerts, Inputs, evaluate};
use barnowl_core::battery::{
    BatteryReading, PowerMode, autonomy_days, average_current_ma, battery_mv_from_adc,
    effective_interval_s, power_mode_after, publish_divisor,
};
use barnowl_core::config::Stats;
use barnowl_core::history::History;
use barnowl_core::sample::{
    FLAG_BATTERY_PRESENT, FLAG_SENSOR_OK, FLAG_TIME_SYNCED, FLAG_USB_POWERED, Sample,
};
use barnowl_core::trend;
use embassy_executor::Spawner;
use embassy_net::Stack;
use embassy_time::{Duration as EmbassyDuration, Instant as EmbassyInstant, Timer, with_timeout};
use esp_backtrace as _;
use esp_hal::analog::adc::{Adc, AdcConfig, Attenuation};
use esp_hal::clock::CpuClock;
use esp_hal::delay::Delay;
use esp_hal::gpio::{Flex, Level, Output};
use esp_hal::i2c::master::{Config as I2cConfig, I2c};
use esp_hal::rng::Rng;
use esp_hal::rtc_cntl::{Rtc, sleep::TimerWakeupSource};
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;
use esp_wifi::EspWifiController;
use esp_wifi::wifi::{WifiApDevice, WifiStaDevice};
use fugit::RateExtU32;
use heapless::String as HString;

use dht11::Dht11;
use display::{Display, FrameBuffer, NetState, UiData};
use net::AppState;
use sensor::{Sensor, SensorState};
use storage::Storage;

/// How long the setup access point stays open after a failed join before the
/// station tries the saved network again.
const AP_FALLBACK_MS: u32 = 10 * 60 * 1000;

/// Battery voltage in mV from the GPIO34 divider, averaged over 16 ADC reads.
/// A single read moved by tens of millivolts, a few percent of charge near the
/// mode thresholds.
macro_rules! read_battery_mv {
    ($adc:expr, $pin:expr) => {{
        let mut sum = 0u32;
        for _ in 0..16 {
            sum += nb::block!($adc.read_oneshot(&mut $pin)).unwrap_or(0) as u32;
        }
        battery_mv_from_adc(((sum / 16) * 3300 / 4095) as u16)
    }};
}

macro_rules! mk_static {
    ($t:ty, $value:expr) => {{
        static CELL: static_cell::StaticCell<$t> = static_cell::StaticCell::new();
        CELL.uninit().write($value)
    }};
}

#[allow(
    clippy::large_stack_frames,
    reason = "the frame buffer and display buffers live in main"
)]
#[esp_hal_embassy::main]
async fn main(spawner: Spawner) -> ! {
    esp_println::logger::init_logger_from_env();

    let config = esp_hal::Config::default().with_cpu_clock(CpuClock::max());
    let peripherals = esp_hal::init(config);

    esp_alloc::heap_allocator!(72 * 1024);

    let timg0 = TimerGroup::new(peripherals.TIMG0);
    let timg1 = TimerGroup::new(peripherals.TIMG1);
    esp_hal_embassy::init(timg1.timer0);

    let mut rtc = Rtc::new(peripherals.LPWR);
    let boot_us = rtc.time_since_boot().to_micros();

    // ---- persistence -----------------------------------------------------
    let mut storage = Storage::new().expect("flash storage");
    let (mut station_config, flash_stats) = storage.load_state();
    // In battery mode every wake is a fresh boot: the statistics of the wakes
    // since the last hourly flash save are carried in RTC slow memory.
    let (mut stats, mut stats_saved_at) = Stats::pick(flash_stats, pending::carried_stats());
    let mut history = History::new();
    storage.load_history(&mut history);
    stats.boot_count = stats.boot_count.wrapping_add(1);
    pending::store_stats(&stats, stats_saved_at);

    // A provisioning/config change is staged in RTC slow memory across the
    // software reset, then written to flash here, before the radio exists.
    let mut pending_epoch_applied = false;
    if let Some((pending_config, pending_epoch)) = pending::take() {
        station_config = pending_config;
        if let Some(epoch) = pending_epoch {
            timebase::set(&rtc, epoch);
            pending::mark_synced(epoch);
            pending_epoch_applied = true;
        }
        let _ = storage.save_state(&station_config, &stats);
    }

    // Temporary bench override used to exercise the battery path on USB.
    let test_battery = option_env!("BARNOWL_TEST_BATTERY").is_some();
    if test_battery {
        station_config.interval_s = 10;
        station_config.power_override = barnowl_core::config::POWER_BATTERY;
    }

    // ---- wall clock ------------------------------------------------------
    let mut now = timebase::now(&rtc);
    let mut time_synced = pending_epoch_applied
        || pending::time_was_synced()
        || history
            .latest()
            .map(|sample| sample.time_synced())
            .unwrap_or(false);
    if !timebase::is_plausible(now) {
        let restored = history
            .latest()
            .filter(|sample| sample.ts != 0)
            .map(|sample| sample.ts + station_config.interval_s as u32)
            .filter(|epoch| timebase::is_plausible(*epoch))
            .unwrap_or(timebase::BUILD_EPOCH);
        timebase::set(&rtc, restored);
        now = timebase::now(&rtc);
        // A guess, however good the clock was before the power loss.
        time_synced = false;
        pending::clear_synced();
    }
    if storage.state_seq() == 0 {
        storage.save_state(&station_config, &stats);
    }

    println!(
        "\nbarnowl {}  reset={:?}  wake={:?}  boot={}us  now={}  synced={}  boot_count={}  history={}",
        barnowl_core::VERSION,
        esp_hal::rtc_cntl::reset_reason(esp_hal::Cpu::ProCpu),
        esp_hal::rtc_cntl::wakeup_cause(),
        boot_us,
        now,
        time_synced,
        stats.boot_count,
        history.len()
    );

    // ---- switched peripheral rail ---------------------------------------
    // barnowl-lp board: GPIO25 low powers the OLED, the I2C pull-ups and the
    // DHT11; in deep sleep the pin floats and a pull-up turns the rail off.
    // Unconnected on the Ideaspark devkit.
    let _periph_en = Output::new(peripherals.GPIO25, Level::Low);
    Delay::new().delay_millis(board::PERIPH_POWER_UP_MS);

    // ---- I2C bus ---------------------------------------------------------
    let mut i2c = I2c::new(
        peripherals.I2C0,
        I2cConfig::default().with_frequency(board::I2C_KHZ.kHz()),
    )
    .expect("I2C0 init")
    .with_sda(peripherals.GPIO21)
    .with_scl(peripherals.GPIO22);

    for address in 0x08u8..=0x77 {
        if i2c.write(address, &[]).is_ok() {
            println!("i2c: device at 0x{address:02X}");
        }
    }

    let mut display = Display::new();
    match display.init(&mut i2c) {
        Ok(()) => println!("display: SSD1306 at 0x3C ready"),
        Err(_) => println!("display: no SSD1306 at 0x3C"),
    }

    let dht11 = Dht11::new(Flex::new(peripherals.GPIO4));
    let (mut sensor, sensor_missing) = match Sensor::probe(&mut i2c, dht11) {
        SensorState::Ready(sensor) => {
            println!("sensor: ready");
            (Some(sensor), sensor::Missing::None)
        }
        SensorState::Partial(sensor, missing) => {
            println!("sensor: partial, missing {}", missing.label());
            (Some(sensor), missing)
        }
        SensorState::Missing => {
            println!("sensor: no AHT20, BMP280/BME280 or DHT11");
            (None, sensor::Missing::HumidityAndPressure)
        }
    };

    let mut adc_config = AdcConfig::new();
    let mut battery_pin = adc_config.enable_pin(peripherals.GPIO34, Attenuation::_11dB);
    let mut adc = Adc::new(peripherals.ADC1, adc_config);

    // The previous boot could not join the saved network: open the setup access
    // point this time, without forgetting the network.
    let ap_fallback = pending::take_ap_request();

    // ---- early battery estimate decides bench vs battery mode -------------
    let initial_battery = BatteryReading::new(read_battery_mv!(adc, battery_pin));
    let bench = if test_battery {
        false
    } else {
        station_config.bench_mode(initial_battery.present())
            || !station_config.has_wifi()
            || ap_fallback
    };
    // The mode of the last wake on battery, so the thresholds have hysteresis
    // across deep sleep.
    let mut last_mode = history
        .latest()
        .filter(|sample| sample.battery_present())
        .map(|sample| PowerMode::from_u8(sample.mode()))
        .unwrap_or(PowerMode::Normal);
    let initial_mode = power_mode_after(last_mode, initial_battery.percent());
    let publish_every = (station_config.publish_every as u32)
        .saturating_mul(publish_divisor(initial_mode))
        .max(1);
    let publish_now = storage.record_index() % publish_every == 0;

    // Persist this wake before the radio exists. Flash writes while Wi-Fi is
    // active are silently lost on this dual-core ESP32, so the journal write
    // happens here and nowhere else.
    // The previous wake's alerts, with their real onsets, from the journal.
    let mut previous_alerts = Alerts::restore(&history, &station_config.thresholds());
    // This measurement is also the first one the loop below shows and serves,
    // so a battery wake reads the sensor once and records one sample.
    let mut first_measurement;
    {
        let reading = sensor
            .as_mut()
            .map(|sensor| sensor.read(&mut i2c))
            .unwrap_or_default();
        let sensor_ok = reading.is_complete();
        let measured_mv = read_battery_mv!(adc, battery_pin);
        let battery = BatteryReading::new(measured_mv);
        let battery_present = battery.present();
        let battery_pct = battery.percent();
        let usb_powered = !battery_present;
        let battery_mv = if battery_present { measured_mv } else { 0 };
        let time_known = timebase::is_plausible(now);
        let alerts = evaluate(&Inputs {
            history: &history,
            now: if time_known { now } else { 0 },
            sensor_ok,
            battery_percent: battery_pct,
            previous: previous_alerts,
            thresholds: station_config.thresholds(),
        });
        previous_alerts = alerts;
        let mode = power_mode_after(last_mode, battery_pct);
        last_mode = mode;
        let mut flags = 0u16;
        if sensor_ok {
            flags |= FLAG_SENSOR_OK;
        }
        if battery_present {
            flags |= FLAG_BATTERY_PRESENT;
        }
        if usb_powered {
            flags |= FLAG_USB_POWERED;
        }
        if time_synced {
            flags |= FLAG_TIME_SYNCED;
        }
        let sample = Sample::new(
            if time_known { now } else { 0 },
            reading
                .temp_c
                .map(|value| barnowl_core::round_i32(value * 100.0) as i16)
                .unwrap_or(0),
            reading
                .rh_pct
                .map(|value| barnowl_core::round_i32(value * 100.0).clamp(0, 10_000) as u16)
                .unwrap_or(0),
            reading
                .pressure_hpa
                .map(|value| barnowl_core::round_i32(value * 100.0).max(0) as u32)
                .unwrap_or(0),
            battery_mv,
            flags,
        )
        .with_alerts(alerts.bits())
        .with_mode(mode.as_u8());
        history.push(sample);
        first_measurement = Some((reading, measured_mv, sample));
        let _ = storage.append(&sample);
        if storage.state_seq() == 0 {
            let _ = storage.save_state(&station_config, &stats);
        }
        // The hourly statistics save also happens here, before the radio.
        if Stats::save_due(now, stats_saved_at) && storage.save_state(&station_config, &stats) {
            stats_saved_at = now;
            pending::store_stats(&stats, stats_saved_at);
        }
    }

    // ---- Wi-Fi -----------------------------------------------------------
    let mut rng = Rng::new(peripherals.RNG);
    let mut wifi_stack: Option<Stack<'static>> = None;
    let mut net_state = NetState::Off;
    let mut ip = None;

    let wifi_needed = bench || (station_config.has_wifi() && publish_now);
    if wifi_needed {
        let controller = mk_static!(
            EspWifiController<'static>,
            esp_wifi::init(timg0.timer0, rng.clone(), peripherals.RADIO_CLK)
                .expect("esp-wifi init")
        );
        let seed = (rng.random() as u64) << 32 | rng.random() as u64;

        if bench && (!station_config.has_wifi() || ap_fallback) {
            let (interface, wifi_controller) =
                esp_wifi::wifi::new_with_mode(controller, peripherals.WIFI, WifiApDevice)
                    .expect("wifi ap");
            let (stack, runner) = embassy_net::new(
                interface,
                net::access_point_net_config(),
                net::stack_resources(),
                seed,
            );
            let ap_ssid = HString::<32>::try_from("barnowl-setup").unwrap_or_default();
            spawner
                .spawn(net::connection_ap(wifi_controller, ap_ssid))
                .ok();
            spawner.spawn(net::net_task_ap(runner)).ok();
            if spawner.spawn(net::dhcp_task(stack)).is_err() {
                println!("spawn: dhcp failed");
            }
            if spawner.spawn(net::http_task(stack)).is_err() {
                println!("spawn: http failed");
            }
            println!("wifi: provisioning AP 'barnowl-setup' at http://192.168.4.1/");
            net_state = NetState::AccessPoint;
            ip = Some(net::AP_IP);
            wifi_stack = Some(stack);
        } else {
            let (interface, wifi_controller) =
                esp_wifi::wifi::new_with_mode(controller, peripherals.WIFI, WifiStaDevice)
                    .expect("wifi sta");
            let (stack, runner) = embassy_net::new(
                interface,
                net::station_net_config(),
                net::stack_resources(),
                seed,
            );
            let ssid = HString::<32>::try_from(station_config.ssid_str()).unwrap_or_default();
            let password =
                HString::<64>::try_from(station_config.password_str()).unwrap_or_default();
            spawner
                .spawn(net::connection_sta(wifi_controller, ssid, password))
                .ok();
            spawner.spawn(net::net_task_sta(runner)).ok();
            net_state = NetState::Connecting;
            println!("wifi: connecting to '{}'", station_config.ssid_str());

            let up = with_timeout(EmbassyDuration::from_secs(20), stack.wait_config_up())
                .await
                .is_ok();
            if up {
                ip = stack.config_v4().map(|config| config.address.address());
                net_state = NetState::Online;
                if net::sync_time(stack, &rtc).await {
                    time_synced = true;
                    let synced_epoch = timebase::now(&rtc);
                    stats.last_sync_ts = synced_epoch;
                    pending::mark_synced(synced_epoch);
                    println!("sntp: clock synced");
                }
                stats.wifi_fail_streak = 0;
                pending::reset_wifi_failures();
                if bench {
                    spawner.spawn(net::http_task(stack)).ok();
                }
                wifi_stack = Some(stack);
                if let Some(address) = ip {
                    println!("wifi: http://{address}/");
                }
            } else {
                println!("wifi: no IP after 20 s");
                net_state = NetState::Off;
                if bench {
                    // Wrong credentials must not leave the station unreachable.
                    println!("wifi: falling back to provisioning AP");
                    pending::request_ap();
                    Timer::after(EmbassyDuration::from_secs(2)).await;
                    esp_hal::reset::software_reset();
                } else {
                    let failures = pending::wifi_failure();
                    println!("wifi: failure {failures}/6, will retry next publish");
                    if failures >= 6 {
                        println!("wifi: six failures, returning to provisioning AP");
                        // Start a new count, or every later failure would open
                        // the access point and drain the cell.
                        pending::reset_wifi_failures();
                        pending::request_ap();
                        Timer::after(EmbassyDuration::from_secs(1)).await;
                        esp_hal::reset::software_reset();
                    }
                }
            }
        }
    }

    // ---- one wake --------------------------------------------------------
    let mut fb = FrameBuffer::new();
    let delay = Delay::new();

    loop {
        now = timebase::now(&rtc);
        let time_known = timebase::is_plausible(now);

        // The first pass reuses the measurement that went to the journal; later
        // passes (bench mode only) measure again.
        let (reading, measured_mv, journal_sample) = match first_measurement.take() {
            Some((reading, measured_mv, sample)) => (reading, measured_mv, Some(sample)),
            None => {
                let reading = sensor
                    .as_mut()
                    .map(|sensor| sensor.read(&mut i2c))
                    .unwrap_or_default();
                (reading, read_battery_mv!(adc, battery_pin), None)
            }
        };
        let sensor_ok = reading.is_complete();
        let temp_c = reading.temp_c;
        let rh = reading.rh_pct;
        let pressure = reading.pressure_hpa;

        let battery = BatteryReading::new(measured_mv);
        let battery_present = battery.present();
        let battery_pct = battery.percent();
        let usb_powered = !battery_present;
        let battery_mv = if battery_present { measured_mv } else { 0 };

        // The journal sample was evaluated before the radio started.
        let alerts = if journal_sample.is_some() {
            previous_alerts
        } else {
            evaluate(&Inputs {
                history: &history,
                now: if time_known { now } else { 0 },
                sensor_ok,
                battery_percent: battery_pct,
                previous: previous_alerts,
                thresholds: station_config.thresholds(),
            })
        };
        previous_alerts = alerts;

        let mode = if journal_sample.is_some() {
            last_mode
        } else {
            power_mode_after(last_mode, battery_pct)
        };
        last_mode = mode;
        let interval_s = effective_interval_s(station_config.interval_s as u32, mode);

        let mut flags = 0u16;
        if sensor_ok {
            flags |= FLAG_SENSOR_OK;
        }
        if battery_present {
            flags |= FLAG_BATTERY_PRESENT;
        }
        if usb_powered {
            flags |= FLAG_USB_POWERED;
        }
        if time_synced {
            flags |= FLAG_TIME_SYNCED;
        }
        let sample = match journal_sample {
            // Already in the history and in the journal.
            Some(sample) => sample,
            None => {
                let sample = Sample::new(
                    if time_known { now } else { 0 },
                    temp_c
                        .map(|value| barnowl_core::round_i32(value * 100.0) as i16)
                        .unwrap_or(0),
                    rh.map(|value| barnowl_core::round_i32(value * 100.0).clamp(0, 10_000) as u16)
                        .unwrap_or(0),
                    pressure
                        .map(|value| barnowl_core::round_i32(value * 100.0).max(0) as u32)
                        .unwrap_or(0),
                    battery_mv,
                    flags,
                )
                .with_alerts(alerts.bits())
                .with_mode(mode.as_u8());
                // Bench mode measures every 5 s; keeping history entries one
                // interval apart lets the 3 h and 6 h windows fit in the RAM
                // ring there too.
                history.record(sample, interval_s);
                sample
            }
        };

        let awake_ms = ((rtc.time_since_boot().to_micros().saturating_sub(boot_us)) / 1000) as u32;
        let avg_ma = average_current_ma(
            interval_s,
            stats.awake_ms_ema.max(awake_ms).max(200),
            station_config.awake_current_ma as f32,
            station_config.sleep_current_ua as f32 / 1000.0,
        );
        let days = autonomy_days(station_config.capacity_mah, battery_pct, avg_ma);

        let ui = UiData {
            now,
            time_known,
            time_synced,
            tz_offset_min: station_config.tz_offset_min,
            temp_c,
            rh_pct: rh,
            pressure_hpa: pressure,
            temp_trend: trend::temperature(&history, now),
            rh_trend: trend::humidity(&history, now),
            pressure_trend: trend::pressure(&history, now),
            battery_pct,
            battery_days: days,
            usb_powered,
            alerts,
            mode,
            net: net_state,
            ip,
        };
        display::render(&mut fb, &ui, &history);
        let _ = display.flush(&mut i2c, &fb);

        net::publish_state(AppState {
            config: station_config,
            history: history.iter().copied().collect(),
            latest: Some(sample),
            alerts,
            temp_trend: ui.temp_trend,
            rh_trend: ui.rh_trend,
            pressure_trend: ui.pressure_trend,
            battery_pct,
            battery_days: days,
            usb_powered,
            mode,
            net: net_state,
            ip,
            awake_ms,
            awake_ms_avg: stats.awake_ms_ema,
            wakes: stats.boot_count,
            total_awake_s: stats.total_awake_s,
            interval_s,
            now,
            time_synced,
        });

        println!(
            "t={} temp={:?} rh={:?} p={:?} batt={}mV pct={:?} usb={} sensor={} alerts={:04b} mode={} interval={}s awake={}ms net={:?} missing={}",
            now,
            temp_c.map(|v| (v * 10.0) as i32 as f32 / 10.0),
            rh.map(|v| (v * 10.0) as i32 as f32 / 10.0),
            pressure.map(|v| (v * 10.0) as i32 as f32 / 10.0),
            battery_mv,
            battery_pct,
            usb_powered,
            sensor_ok,
            alerts.bits(),
            mode.label_es(),
            interval_s,
            awake_ms,
            net_state,
            sensor_missing.label(),
        );

        if bench {
            // The chip never sleeps in bench mode, so there is no per-wake
            // awake time to average; only the counters are carried.
            pending::store_stats(&stats, stats_saved_at);
            if let Some(update) = net::poll_setup() {
                // The radio is running; stage the change in RTC slow memory and
                // reset. The next boot writes flash before Wi-Fi starts.
                pending::store(&update.config, update.epoch);
                println!(
                    "config: staged for reset (setup={})",
                    update.epoch.is_some()
                );
                Timer::after(EmbassyDuration::from_secs(1)).await;
                esp_hal::reset::software_reset();
                Timer::after(EmbassyDuration::from_secs(1)).await;
            }
            // The router may be back: leave the fallback access point and try
            // the saved network again.
            if ap_fallback && station_config.has_wifi() && awake_ms >= AP_FALLBACK_MS {
                println!("wifi: retrying the saved network");
                Timer::after(EmbassyDuration::from_secs(1)).await;
                esp_hal::reset::software_reset();
            }
            Timer::after(EmbassyDuration::from_secs(5)).await;
        } else {
            if let Some(stack) = wifi_stack {
                if !time_synced && net::sync_time(stack, &rtc).await {
                    time_synced = true;
                    stats.last_sync_ts = timebase::now(&rtc);
                }
                let deadline = EmbassyInstant::now() + EmbassyDuration::from_secs(8);
                net::serve(stack, Some(deadline)).await;
            }

            // The whole wake, HTTP window included, feeds the autonomy model.
            let wake_ms =
                ((rtc.time_since_boot().to_micros().saturating_sub(boot_us)) / 1000) as u32;
            stats.note_awake(wake_ms);
            pending::store_stats(&stats, stats_saved_at);

            // A configuration posted during the HTTP window: stage it and
            // reset, so the next boot writes it to flash before the radio.
            if let Some(update) = net::poll_setup() {
                pending::store(&update.config, update.epoch);
                println!(
                    "config: staged for reset (setup={})",
                    update.epoch.is_some()
                );
                Timer::after(EmbassyDuration::from_secs(1)).await;
                esp_hal::reset::software_reset();
            }

            let _ = display.power(&mut i2c, false);
            println!("sleep {}s", interval_s);
            delay.delay_millis(20);
            rtc.sleep_deep(&[&TimerWakeupSource::new(core::time::Duration::from_secs(
                interval_s as u64,
            ))]);
        }
    }
}
