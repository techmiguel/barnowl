//! AHT20 temperature and humidity sensor model.
//!
//! The Barnowl prototype uses a common AHT20 + BMP280 breakout: the AHT20
//! supplies temperature and relative humidity, the BMP280 supplies barometric
//! pressure. This module owns the AHT20 20-bit packing and CRC so the byte
//! handling can be tested without the hardware.
//!
//! Declared error (AHT20 datasheet): +/-0.3 C and +/-2 %RH.

/// Fixed 7-bit I2C address of the AHT20.
pub const ADDRESS: u8 = 0x38;
/// Status register read command.
pub const CMD_STATUS: u8 = 0x71;
/// Soft reset command.
pub const CMD_SOFT_RESET: u8 = 0xBA;
/// Initialization (calibration load) command with its parameters.
pub const CMD_INIT: [u8; 3] = [0xBE, 0x08, 0x00];
/// Measurement trigger command with its parameters.
pub const CMD_TRIGGER: [u8; 3] = [0xAC, 0x33, 0x00];

/// Status bit: a measurement is in progress.
pub const STATUS_BUSY: u8 = 0x80;
/// Status bit: the calibration coefficients are loaded.
pub const STATUS_CALIBRATED: u8 = 0x08;

/// One decoded AHT20 measurement.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reading {
    /// Temperature in degrees Celsius.
    pub temp_c: f32,
    /// Relative humidity in percent.
    pub rh_pct: f32,
}

/// CRC-8 used by the AHT20: poly 0x31, init 0xFF, no reflection, no xorout.
pub fn crc8(data: &[u8]) -> u8 {
    let mut crc: u8 = 0xFF;
    for byte in data {
        crc ^= *byte;
        for _ in 0..8 {
            crc = if crc & 0x80 != 0 {
                (crc << 1) ^ 0x31
            } else {
                crc << 1
            };
        }
    }
    crc
}

/// Decode the seven bytes returned by a measurement command:
/// `status, hum[19:12], hum[11:4], hum[3:0]<<4 | temp[19:16], temp[15:8],
/// temp[7:0], crc`.
pub fn decode(bytes: &[u8; 7]) -> Option<Reading> {
    if bytes[0] & STATUS_BUSY != 0 {
        return None;
    }
    if crc8(&bytes[..6]) != bytes[6] {
        return None;
    }
    let humidity_raw =
        ((bytes[1] as u32) << 12) | ((bytes[2] as u32) << 4) | ((bytes[3] as u32) >> 4);
    let temperature_raw =
        (((bytes[3] as u32) & 0x0F) << 16) | ((bytes[4] as u32) << 8) | (bytes[5] as u32);
    Some(Reading {
        temp_c: temperature_raw as f32 * 200.0 / 1_048_576.0 - 50.0,
        rh_pct: humidity_raw as f32 * 100.0 / 1_048_576.0,
    })
}

/// From this humidity (%) up, a backup sensor is preferred to the AHT20.
pub const RH_SUSPECT: f32 = 99.0;
/// The humidity channel at full scale (`0xFFFFF`), as a broken AHT20 reports it.
pub const RH_FULL_SCALE: f32 = 99.99;

/// Choose the humidity to report from the AHT20 and an optional backup (DHT11).
///
/// The AHT20 wins while it is healthy because it is more accurate. At full
/// scale with no backup the humidity is unknown (`None`): the first prototype's
/// AHT20 is stuck there, and a false 100 % would raise the mold alert.
pub fn pick_humidity(aht20: Option<f32>, backup: Option<f32>) -> Option<f32> {
    match aht20 {
        Some(rh) if rh < RH_SUSPECT => Some(rh),
        Some(rh) => backup.or((rh < RH_FULL_SCALE).then_some(rh)),
        None => backup,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode(temp_raw: u32, humidity_raw: u32) -> [u8; 7] {
        let mut bytes = [0u8; 7];
        bytes[0] = 0x18; // calibrated, not busy
        bytes[1] = (humidity_raw >> 12) as u8;
        bytes[2] = (humidity_raw >> 4) as u8;
        bytes[3] = ((humidity_raw & 0x0F) << 4) as u8 | ((temp_raw >> 16) as u8 & 0x0F);
        bytes[4] = (temp_raw >> 8) as u8;
        bytes[5] = temp_raw as u8;
        bytes[6] = crc8(&bytes[..6]);
        bytes
    }

    #[test]
    fn fifty_percent_and_twenty_five_degrees() {
        let reading = decode(&encode(393_216, 524_288)).unwrap();
        assert!((reading.temp_c - 25.0).abs() < 0.001);
        assert!((reading.rh_pct - 50.0).abs() < 0.001);
    }

    #[test]
    fn extremes_are_inside_the_declared_range() {
        let cold = decode(&encode(0, 0)).unwrap();
        assert!((cold.temp_c + 50.0).abs() < 0.001);
        assert!(cold.rh_pct.abs() < 0.001);

        let hot = decode(&encode(1_048_575, 1_048_575)).unwrap();
        assert!((hot.temp_c - 150.0).abs() < 0.01);
        assert!((hot.rh_pct - 100.0).abs() < 0.01);
    }

    #[test]
    fn crc_catches_a_corrupted_byte() {
        let mut bytes = encode(400_000, 500_000);
        bytes[2] ^= 0x01;
        assert_eq!(decode(&bytes), None);
    }

    #[test]
    fn busy_status_is_rejected() {
        let mut bytes = encode(400_000, 500_000);
        bytes[0] |= STATUS_BUSY;
        assert_eq!(decode(&bytes), None);
    }

    #[test]
    fn a_stuck_humidity_channel_is_never_reported() {
        assert_eq!(pick_humidity(Some(55.0), Some(60.0)), Some(55.0));
        assert_eq!(pick_humidity(Some(55.0), None), Some(55.0));
        assert_eq!(pick_humidity(None, Some(60.0)), Some(60.0));
        assert_eq!(pick_humidity(None, None), None);
        // Fog: high, but not full scale.
        assert_eq!(pick_humidity(Some(99.5), None), Some(99.5));
        let stuck = decode(&encode(408_843, 1_048_575)).unwrap().rh_pct;
        assert_eq!(pick_humidity(Some(stuck), Some(66.8)), Some(66.8));
        assert_eq!(pick_humidity(Some(stuck), None), None);
    }

    #[test]
    fn saturated_humidity_is_a_valid_full_scale_frame() {
        // Exactly the frame the AHT20 returned on the bench: calibrated,
        // humidity 0xFFFFF, temperature ~27.99 C, valid CRC.
        let bytes = encode(408_843, 1_048_575);
        assert_eq!(bytes[1..3], [0xFF, 0xFF]);
        let reading = decode(&bytes).unwrap();
        assert!(reading.rh_pct > 99.99);
        assert!((reading.temp_c - 27.99).abs() < 0.01);
    }
}
