//! One measurement, exactly as it is stored in flash and served over HTTP.
//!
//! The on-flash record is 20 bytes. It is deliberately small: at a five minute
//! interval, a full day is 288 records (5.6 KiB), and a 56 KiB journal holds
//! about ten days of history without wearing the flash.

/// Size of one packed record on flash and on the API wire.
pub const RECORD_SIZE: usize = 20;

// Flag bits. These are part of the persisted format: never renumber them.
/// Temperature, humidity and pressure were all read.
pub const FLAG_SENSOR_OK: u16 = 1 << 0;
/// A cell was detected on the divider.
pub const FLAG_BATTERY_PRESENT: u16 = 1 << 1;
/// The clock had been set by SNTP or by the setup form.
pub const FLAG_TIME_SYNCED: u16 = 1 << 2;
/// No cell: powered from USB.
pub const FLAG_USB_POWERED: u16 = 1 << 3;
/// Position of the two power-mode bits.
pub const FLAG_MODE_SHIFT: u16 = 4;
/// Power-mode bits ([`crate::battery::PowerMode::as_u8`]).
pub const FLAG_MODE_MASK: u16 = 0b11 << FLAG_MODE_SHIFT;
/// Position of the four alert bits.
pub const FLAG_ALERT_SHIFT: u16 = 8;
/// Alert bits, one per [`crate::alerts`] id.
pub const FLAG_ALERT_MASK: u16 = 0b1111 << FLAG_ALERT_SHIFT;
/// The sample was served on the network. Reserved; not set yet.
pub const FLAG_PUBLISHED: u16 = 1 << 12;

/// A single station measurement.
///
/// Fixed-point units are used everywhere so that history survives a firmware
/// update without a schema migration:
///
/// * temperature: hundredths of a degree Celsius (`2143` = 21.43 C)
/// * relative humidity: hundredths of a percent (`4820` = 48.20 %)
/// * pressure: hundredths of a hectopascal (`101320` = 1013.20 hPa)
/// * battery: millivolts (`3980` = 3.98 V)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sample {
    /// Unix time in seconds. `0` means "time was not known when measured".
    pub ts: u32,
    /// Temperature in 0.01 C.
    pub temp_c_x100: i16,
    /// Relative humidity in 0.01 %.
    pub rh_x100: u16,
    /// Absolute pressure in 0.01 hPa.
    pub press_hpa_x100: u32,
    /// Battery voltage in mV. `0` when no battery was detected.
    pub battery_mv: u16,
    /// Bit flags described by the `FLAG_*` constants.
    pub flags: u16,
}

impl Sample {
    /// An all-zero sample (no time, no reading).
    pub const ZERO: Self = Self {
        ts: 0,
        temp_c_x100: 0,
        rh_x100: 0,
        press_hpa_x100: 0,
        battery_mv: 0,
        flags: 0,
    };

    /// A sample from its fixed-point fields.
    pub const fn new(
        ts: u32,
        temp_c_x100: i16,
        rh_x100: u16,
        press_hpa_x100: u32,
        battery_mv: u16,
        flags: u16,
    ) -> Self {
        Self {
            ts,
            temp_c_x100,
            rh_x100,
            press_hpa_x100,
            battery_mv,
            flags,
        }
    }

    /// Whether the reading was complete ([`FLAG_SENSOR_OK`]).
    pub const fn sensor_ok(&self) -> bool {
        self.flags & FLAG_SENSOR_OK != 0
    }

    /// Whether a cell was present ([`FLAG_BATTERY_PRESENT`]).
    pub const fn battery_present(&self) -> bool {
        self.flags & FLAG_BATTERY_PRESENT != 0
    }

    /// Whether the clock was synchronized ([`FLAG_TIME_SYNCED`]).
    pub const fn time_synced(&self) -> bool {
        self.flags & FLAG_TIME_SYNCED != 0
    }

    /// Whether the station ran from USB ([`FLAG_USB_POWERED`]).
    pub const fn usb_powered(&self) -> bool {
        self.flags & FLAG_USB_POWERED != 0
    }

    /// Stored power mode ([`crate::battery::PowerMode::from_u8`]).
    pub const fn mode(&self) -> u8 {
        ((self.flags & FLAG_MODE_MASK) >> FLAG_MODE_SHIFT) as u8
    }

    /// Alert bits that were active after this sample.
    pub const fn alerts(&self) -> u8 {
        ((self.flags & FLAG_ALERT_MASK) >> FLAG_ALERT_SHIFT) as u8
    }

    /// Whether [`FLAG_PUBLISHED`] is set.
    pub const fn published(&self) -> bool {
        self.flags & FLAG_PUBLISHED != 0
    }

    /// The same sample with its alert bits replaced.
    pub const fn with_alerts(mut self, alerts: u8) -> Self {
        self.flags =
            (self.flags & !FLAG_ALERT_MASK) | (((alerts & 0x0F) as u16) << FLAG_ALERT_SHIFT);
        self
    }

    /// The same sample with its power mode replaced.
    pub const fn with_mode(mut self, mode: u8) -> Self {
        self.flags = (self.flags & !FLAG_MODE_MASK) | (((mode & 0x03) as u16) << FLAG_MODE_SHIFT);
        self
    }

    /// The same sample with [`FLAG_PUBLISHED`] set or cleared.
    pub const fn with_published(mut self, published: bool) -> Self {
        if published {
            self.flags |= FLAG_PUBLISHED;
        } else {
            self.flags &= !FLAG_PUBLISHED;
        }
        self
    }

    /// The same sample with `flag` set or cleared.
    pub const fn with_flag(mut self, flag: u16, set: bool) -> Self {
        if set {
            self.flags |= flag;
        } else {
            self.flags &= !flag;
        }
        self
    }

    /// Temperature in degrees Celsius.
    pub fn temp_c(&self) -> f32 {
        self.temp_c_x100 as f32 / 100.0
    }

    /// Relative humidity in percent.
    pub fn rh_pct(&self) -> f32 {
        self.rh_x100 as f32 / 100.0
    }

    /// Absolute pressure in hPa.
    pub fn press_hpa(&self) -> f32 {
        self.press_hpa_x100 as f32 / 100.0
    }

    /// Battery voltage in mV, or `None` without a cell.
    pub fn battery_mv(&self) -> Option<u16> {
        if self.battery_present() && self.battery_mv > 0 {
            Some(self.battery_mv)
        } else {
            None
        }
    }

    /// A sample is stale when it is older than two expected intervals plus a
    /// minute. The station marks backlog explicitly instead of pretending that
    /// a reading taken during a network outage is fresh.
    pub fn is_stale(&self, now_ts: u32, interval_s: u32) -> bool {
        if self.ts == 0 || now_ts == 0 {
            return false;
        }
        now_ts.saturating_sub(self.ts) > interval_s.saturating_mul(2).saturating_add(60)
    }

    /// Pack to the 20-byte persisted representation (CRC-16/CCITT-FALSE).
    pub fn pack(&self) -> [u8; RECORD_SIZE] {
        let mut out = [0u8; RECORD_SIZE];
        out[0..4].copy_from_slice(&self.ts.to_le_bytes());
        out[4..6].copy_from_slice(&self.temp_c_x100.to_le_bytes());
        out[6..8].copy_from_slice(&self.rh_x100.to_le_bytes());
        out[8..12].copy_from_slice(&self.press_hpa_x100.to_le_bytes());
        out[12..14].copy_from_slice(&self.battery_mv.to_le_bytes());
        out[14..16].copy_from_slice(&self.flags.to_le_bytes());
        // 16..18 is reserved and stays zero for future format growth.
        let crc = crc16_ccitt(&out[..18]);
        out[18..20].copy_from_slice(&crc.to_le_bytes());
        out
    }

    /// Unpack a record, returning `None` if the CRC does not match. This is how
    /// a torn write from a power cut is rejected.
    pub fn unpack(bytes: &[u8; RECORD_SIZE]) -> Option<Self> {
        let crc = u16::from_le_bytes([bytes[18], bytes[19]]);
        if crc16_ccitt(&bytes[..18]) != crc {
            return None;
        }
        Some(Self {
            ts: u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
            temp_c_x100: i16::from_le_bytes([bytes[4], bytes[5]]),
            rh_x100: u16::from_le_bytes([bytes[6], bytes[7]]),
            press_hpa_x100: u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]),
            battery_mv: u16::from_le_bytes([bytes[12], bytes[13]]),
            flags: u16::from_le_bytes([bytes[14], bytes[15]]),
        })
    }
}

/// CRC-16/CCITT-FALSE: poly 0x1021, init 0xFFFF, no reflection, no xorout.
pub fn crc16_ccitt(data: &[u8]) -> u16 {
    let mut crc: u16 = 0xFFFF;
    for byte in data {
        crc ^= (*byte as u16) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 {
                (crc << 1) ^ 0x1021
            } else {
                crc << 1
            };
        }
    }
    crc
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Sample {
        Sample::new(
            1_797_000_000,
            -1250,
            8234,
            101_325,
            3987,
            FLAG_SENSOR_OK | FLAG_BATTERY_PRESENT | FLAG_USB_POWERED,
        )
        .with_alerts(0b0101)
        .with_mode(2)
        .with_published(true)
    }

    #[test]
    fn record_is_twenty_bytes_and_roundtrips() {
        let original = sample();
        let packed = original.pack();
        assert_eq!(packed.len(), RECORD_SIZE);
        assert_eq!(Sample::unpack(&packed), Some(original));
        assert_eq!(packed[16], 0);
        assert_eq!(packed[17], 0);
    }

    #[test]
    fn corrupting_any_payload_byte_is_detected() {
        let packed = sample().pack();
        for index in 0..18 {
            let mut broken = packed;
            broken[index] ^= 0x01;
            assert_eq!(Sample::unpack(&broken), None, "byte {index} not covered");
        }
    }

    #[test]
    fn flags_keep_their_meanings() {
        let s = sample();
        assert!(s.sensor_ok());
        assert!(s.battery_present());
        assert!(!s.time_synced());
        assert!(s.usb_powered());
        assert_eq!(s.mode(), 2);
        assert_eq!(s.alerts(), 0b0101);
        assert!(s.published());
        assert_eq!(s.temp_c(), -12.5);
        assert_eq!(s.rh_pct(), 82.34);
        assert_eq!(s.press_hpa(), 1013.25);
        assert_eq!(s.battery_mv(), Some(3987));
    }

    #[test]
    fn staleness_is_explicit() {
        let s = sample();
        assert!(!s.is_stale(s.ts + 300, 300));
        assert!(!s.is_stale(s.ts + 600, 300));
        assert!(s.is_stale(s.ts + 700, 300));
        assert!(!Sample::ZERO.is_stale(1000, 300));
    }

    #[test]
    fn crc16_known_vector() {
        // CRC-16/CCITT-FALSE check value for "123456789".
        assert_eq!(crc16_ccitt(b"123456789"), 0x29B1);
    }
}
