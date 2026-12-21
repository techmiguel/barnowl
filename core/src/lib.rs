//! Barnowl core: everything the station decides, without any hardware.
//!
//! This crate is `no_std` and dependency-free so that the exact code that runs
//! on the ESP32 can also be exercised by host tests. The firmware adds I2C,
//! Wi-Fi, flash and the display; this crate owns the numbers, the four alerts,
//! the battery model, the persistence record format and the time formatting.
//!
//! Design rule: every threshold below is written down and covered by a test.
//! If a rule is wrong, it is wrong in exactly one place.

#![no_std]
#![forbid(unsafe_code)]
#![warn(missing_docs)]

#[cfg(test)]
extern crate std;

pub mod aht20;
pub mod alerts;
pub mod battery;
pub mod bme280;
pub mod config;
pub mod dht11;
pub mod fmt;
pub mod history;
pub mod http;
pub mod sample;
pub mod trend;

/// Firmware version reported by the API and shown in the boot banner.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Convert a `f32` to a rounded integer without pulling in `std` float helpers.
pub fn round_i32(value: f32) -> i32 {
    if value >= 0.0 {
        (value + 0.5) as i32
    } else {
        (value - 0.5) as i32
    }
}

/// Two-value hysteresis helper used by the alert rules.
pub fn hysteresis(previous: bool, value: f32, activate: f32, clear: f32) -> bool {
    if previous {
        value > clear
    } else {
        value >= activate
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounding_is_symmetric() {
        assert_eq!(round_i32(1.4), 1);
        assert_eq!(round_i32(1.5), 2);
        assert_eq!(round_i32(-1.4), -1);
        assert_eq!(round_i32(-1.5), -2);
    }

    #[test]
    fn hysteresis_needs_the_clear_threshold() {
        assert!(hysteresis(false, 3.0, 3.0, 5.0));
        assert!(hysteresis(true, 5.1, 3.0, 5.0));
        assert!(!hysteresis(true, 4.9, 3.0, 5.0));
    }
}
