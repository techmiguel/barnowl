//! Wall-clock handling on top of the RTC timer.
//!
//! `esp-hal`'s `Rtc` keeps a boot-time offset in the RTC domain, so the clock
//! survives deep sleep (which is exactly what this station needs). It is not a
//! crystal-backed RTC: without a network sync it drifts with the internal RC
//! oscillator. The API therefore reports whether the clock was ever synced.

use chrono::DateTime;
use esp_hal::rtc_cntl::Rtc;

/// Anything after September 2020 is treated as a real wall clock; anything
/// before it is the chip's power-on default and must be restored.
pub const PLAUSIBLE_EPOCH: u32 = 1_600_000_000;

/// Build-time epoch used only when there is no history and no network yet.
pub const BUILD_EPOCH: u32 = match u32::from_str_radix(env!("BARNOWL_BUILD_EPOCH"), 10) {
    Ok(value) => value,
    Err(_) => 0,
};

pub fn now(rtc: &Rtc<'_>) -> u32 {
    let timestamp = rtc.current_time().and_utc().timestamp();
    if timestamp <= 0 { 0 } else { timestamp as u32 }
}

pub fn is_plausible(epoch: u32) -> bool {
    epoch >= PLAUSIBLE_EPOCH
}

/// Set the RTC wall clock. Panics only for negative timestamps, which callers
/// never pass.
pub fn set(rtc: &Rtc<'_>, epoch: u32) {
    if let Some(datetime) = DateTime::from_timestamp(epoch as i64, 0) {
        rtc.set_current_time(datetime.naive_utc());
    }
}
