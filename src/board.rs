#![allow(dead_code)]

//! Board wiring for the Barnowl v1 prototype.
//!
//! These are the only pin numbers in the firmware. Change them here, not in the
//! drivers. The full table, including the optional battery divider and button,
//! is in `PINOUT.md`.

/// SSD1306 OLED, 128x64, on the shared I2C bus.
pub const OLED_ADDRESS: u8 = 0x3C;
pub const OLED_WIDTH: u32 = 128;
pub const OLED_HEIGHT: u32 = 64;

/// BME280 is 0x76 when SDO is tied to GND and 0x77 when tied to VDD.
pub const SENSOR_ADDRESSES: [u8; 2] = [0x76, 0x77];

/// I2C bus speed. 400 kHz keeps a full display flush near 3 ms.
pub const I2C_KHZ: u32 = 400;

/// Battery sense divider: two equal resistors, so firmware doubles the ADC
/// voltage. 100 kOhm each keeps the divider's idle drain at ~21 uA at 4.2 V.
pub const BATTERY_DIVIDER_RATIO: u16 = 2;
/// ADC pin measures the midpoint of the divider; the cell is 0..4.2 V.
pub const BATTERY_ADC_ATTENUATION_MV: u16 = 3100;

/// User button, active low, optional external 10 kOhm pull-up. GPIO33 is an
/// RTC GPIO and can wake the chip from deep sleep without the strapping-pin
/// hazard of GPIO0.
pub const BUTTON_WAKE_LEVEL_LOW: bool = true;

/// On-board LED on most ESP32 devkits. Active high.
pub const STATUS_LED_ACTIVE_HIGH: bool = true;

/// barnowl-lp board: GPIO25 drives the P-MOSFET of the switched 3V3 rail
/// (OLED, I2C pull-ups, DHT11), active low. Time for the rail and the OLED
/// module to come up before the first I2C transaction.
pub const PERIPH_POWER_UP_MS: u32 = 20;

/// Firmware reserves the last 64 KiB of flash for its journal and state.
pub const STORAGE_RESERVED_BYTES: u32 = 64 * 1024;
