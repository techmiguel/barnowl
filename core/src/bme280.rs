//! BME280 register-level model and compensation.
//!
//! The driver in the firmware is a thin I2C layer around this module: the
//! Bosch integer/f32 reference equations, the little-endian calibration
//! layout, and the raw 20-bit sample packing live here so they can be tested
//! against the datasheet's worked example on a host.
//!
//! Declared measurement error (BME280 datasheet, forced mode, x1 oversampling):
//! * temperature: +/-0.5 C
//! * relative humidity: +/-3 %RH
//! * pressure: +/-1.0 hPa
//!
//! These are the numbers the station shows and serves; it does not pretend to
//! resolve tenths.

/// I2C address with SDO to GND.
pub const ADDRESS_PRIMARY: u8 = 0x76;
/// I2C address with SDO to VDDIO.
pub const ADDRESS_SECONDARY: u8 = 0x77;
/// Chip id of a BME280 (temperature, pressure and humidity).
pub const CHIP_ID_BME280: u8 = 0x60;
/// Chip id of a BMP280 (temperature and pressure only).
pub const CHIP_ID_BMP280: u8 = 0x58;

/// First block of calibration registers (0x88..0xA1).
pub const REG_CALIB_00: u8 = 0x88;
/// Humidity calibration registers (0xE1..0xE7, BME280 only).
pub const REG_CALIB_26: u8 = 0xE1;
/// Chip id register.
pub const REG_CHIP_ID: u8 = 0xD0;
/// Soft reset register.
pub const REG_RESET: u8 = 0xE0;
/// Humidity oversampling register.
pub const REG_CTRL_HUM: u8 = 0xF2;
/// Status register.
pub const REG_STATUS: u8 = 0xF3;
/// Temperature/pressure oversampling and mode register.
pub const REG_CTRL_MEAS: u8 = 0xF4;
/// Standby and filter register.
pub const REG_CONFIG: u8 = 0xF5;
/// First data register (pressure MSB).
pub const REG_DATA: u8 = 0xF7;

/// Value written to [`REG_RESET`] to reset the chip.
pub const RESET_MAGIC: u8 = 0xB6;

/// Calibration coefficients as stored in the sensor's NVM.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Calibration {
    /// dig_T1.
    pub t1: u16,
    /// dig_T2.
    pub t2: i16,
    /// dig_T3.
    pub t3: i16,
    /// dig_P1.
    pub p1: u16,
    /// dig_P2.
    pub p2: i16,
    /// dig_P3.
    pub p3: i16,
    /// dig_P4.
    pub p4: i16,
    /// dig_P5.
    pub p5: i16,
    /// dig_P6.
    pub p6: i16,
    /// dig_P7.
    pub p7: i16,
    /// dig_P8.
    pub p8: i16,
    /// dig_P9.
    pub p9: i16,
    /// dig_H1.
    pub h1: u8,
    /// dig_H2.
    pub h2: u16,
    /// dig_H3.
    pub h3: u8,
    /// dig_H4.
    pub h4: i16,
    /// dig_H5.
    pub h5: i16,
    /// dig_H6.
    pub h6: i8,
}

fn le_u16(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}

fn le_i16(bytes: &[u8], offset: usize) -> i16 {
    i16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}

impl Calibration {
    /// `calib` is the 26-byte block from 0x88, `calib_h` the 7-byte block from
    /// 0xE1.
    pub fn from_bytes(calib: &[u8; 26], calib_h: &[u8; 7]) -> Self {
        Self {
            t1: le_u16(calib, 0),
            t2: le_i16(calib, 2),
            t3: le_i16(calib, 4),
            p1: le_u16(calib, 6),
            p2: le_i16(calib, 8),
            p3: le_i16(calib, 10),
            p4: le_i16(calib, 12),
            p5: le_i16(calib, 14),
            p6: le_i16(calib, 16),
            p7: le_i16(calib, 18),
            p8: le_i16(calib, 20),
            p9: le_i16(calib, 22),
            h1: calib[24],
            h2: le_u16(calib_h, 0),
            h3: calib_h[2],
            h4: ((calib_h[3] as i16) << 4) | ((calib_h[4] & 0x0F) as i16),
            h5: ((calib_h[5] as i16) << 4) | ((calib_h[4] >> 4) as i16),
            h6: calib_h[6] as i8,
        }
    }

    /// A blank or unread NVM block is not a valid calibration.
    pub fn is_valid(&self) -> bool {
        self.t1 != 0 && self.t1 != u16::MAX && self.p1 != 0 && self.p1 != u16::MAX
    }
}

/// Raw 20-bit ADC counts as read from 0xF7..0xFE.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RawSample {
    /// Raw temperature counts.
    pub adc_t: i32,
    /// Raw pressure counts.
    pub adc_p: i32,
    /// Raw humidity counts (16 bits; 0x8000 on a BMP280).
    pub adc_h: i32,
}

impl RawSample {
    /// Unpack the eight data registers (pressure, temperature, humidity).
    pub fn from_bytes(bytes: &[u8; 8]) -> Self {
        let adc_p = ((bytes[0] as i32) << 12) | ((bytes[1] as i32) << 4) | ((bytes[2] as i32) >> 4);
        let adc_t = ((bytes[3] as i32) << 12) | ((bytes[4] as i32) << 4) | ((bytes[5] as i32) >> 4);
        let adc_h = ((bytes[6] as i32) << 8) | (bytes[7] as i32);
        Self {
            adc_t,
            adc_p,
            adc_h,
        }
    }

    /// BMP280 returns only pressure and temperature (6 bytes from 0xF7).
    /// Humidity is left at zero and must be ignored by the caller.
    pub fn from_bmp280_bytes(bytes: &[u8; 6]) -> Self {
        let adc_p = ((bytes[0] as i32) << 12) | ((bytes[1] as i32) << 4) | ((bytes[2] as i32) >> 4);
        let adc_t = ((bytes[3] as i32) << 12) | ((bytes[4] as i32) << 4) | ((bytes[5] as i32) >> 4);
        Self {
            adc_t,
            adc_p,
            adc_h: 0,
        }
    }
}

/// Compensated measurement in physical units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Measurement {
    /// Temperature in degrees Celsius.
    pub temp_c: f32,
    /// Absolute (station) pressure in hPa.
    pub pressure_hpa: f32,
    /// Relative humidity in percent (0 on a BMP280).
    pub humidity_pct: f32,
}

impl Measurement {
    /// Temperature in hundredths of a degree, as stored in a [`crate::sample::Sample`].
    pub fn temp_c_x100(&self) -> i16 {
        crate::round_i32(self.temp_c * 100.0) as i16
    }

    /// Humidity in hundredths of a percent, as stored in a sample.
    pub fn rh_x100(&self) -> u16 {
        crate::round_i32(self.humidity_pct * 100.0).clamp(0, 10000) as u16
    }

    /// Pressure in hundredths of a hPa, as stored in a sample.
    pub fn pressure_hpa_x100(&self) -> u32 {
        crate::round_i32(self.pressure_hpa * 100.0).max(0) as u32
    }
}

/// Bosch reference compensation, evaluated in `f32`. The ESP32 has a hardware
/// FPU, and the declared sensor error is far larger than the rounding error of
/// single precision here.
pub fn compensate(raw: &RawSample, cal: &Calibration) -> Measurement {
    let adc_t = raw.adc_t as f32;
    let var1 = (adc_t / 16384.0 - cal.t1 as f32 / 1024.0) * cal.t2 as f32;
    let t_scaled = adc_t / 131072.0 - cal.t1 as f32 / 8192.0;
    let var2 = t_scaled * t_scaled * cal.t3 as f32;
    let t_fine = var1 + var2;
    let temp_c = t_fine / 5120.0;

    // Pressure.
    let mut p_var1 = t_fine / 2.0 - 64000.0;
    let mut p_var2 = p_var1 * p_var1 * cal.p6 as f32 / 32768.0;
    p_var2 += p_var1 * cal.p5 as f32 * 2.0;
    p_var2 = p_var2 / 4.0 + cal.p4 as f32 * 65536.0;
    p_var1 = (cal.p3 as f32 * p_var1 * p_var1 / 524288.0 + cal.p2 as f32 * p_var1) / 524288.0;
    p_var1 = (1.0 + p_var1 / 32768.0) * cal.p1 as f32;

    let pressure_hpa = if p_var1 == 0.0 {
        0.0
    } else {
        let mut pressure = 1048576.0 - raw.adc_p as f32;
        pressure = (pressure - p_var2 / 4096.0) * 6250.0 / p_var1;
        let p_var1b = cal.p9 as f32 * pressure * pressure / 2147483648.0;
        let p_var2b = pressure * cal.p8 as f32 / 32768.0;
        pressure += (p_var1b + p_var2b + cal.p7 as f32) / 16.0;
        pressure / 100.0
    };

    // Humidity.
    let mut humidity = t_fine - 76800.0;
    humidity = (raw.adc_h as f32 - (cal.h4 as f32 * 64.0 + cal.h5 as f32 / 16384.0 * humidity))
        * (cal.h2 as f32 / 65536.0
            * (1.0
                + cal.h6 as f32 / 67108864.0
                    * humidity
                    * (1.0 + cal.h3 as f32 / 67108864.0 * humidity)));
    humidity *= 1.0 - cal.h1 as f32 * humidity / 524288.0;
    let humidity_pct = humidity.clamp(0.0, 100.0);

    Measurement {
        temp_c,
        pressure_hpa,
        humidity_pct,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Calibration and ADC values from the BME280 datasheet's worked example.
    fn datasheet() -> (Calibration, RawSample) {
        let cal = Calibration {
            t1: 27504,
            t2: 26435,
            t3: -1000,
            p1: 36477,
            p2: -10685,
            p3: 3024,
            p4: 2855,
            p5: 140,
            p6: -7,
            p7: 15500,
            p8: -14600,
            p9: 6000,
            h1: 75,
            h2: 362,
            h3: 0,
            h4: 313,
            h5: 50,
            h6: 30,
        };
        let raw = RawSample {
            adc_t: 519888,
            adc_p: 415148,
            adc_h: 36256,
        };
        (cal, raw)
    }

    #[test]
    fn datasheet_example_matches_the_reference() {
        let (cal, raw) = datasheet();
        let measurement = compensate(&raw, &cal);
        assert!(
            (measurement.temp_c - 25.082_478).abs() < 0.001,
            "temperature was {}",
            measurement.temp_c
        );
        assert!(
            (measurement.pressure_hpa - 1_006.532_7).abs() < 0.01,
            "pressure was {}",
            measurement.pressure_hpa
        );
        assert!(
            (measurement.humidity_pct - 89.614_76).abs() < 0.01,
            "humidity was {}",
            measurement.humidity_pct
        );
    }

    #[test]
    fn fixed_point_conversion_rounds_predictably() {
        let (cal, raw) = datasheet();
        let measurement = compensate(&raw, &cal);
        assert_eq!(measurement.temp_c_x100(), 2508);
        assert_eq!(measurement.rh_x100(), 8961);
        assert_eq!(measurement.pressure_hpa_x100(), 100_653);
    }

    #[test]
    fn raw_registers_are_unpacked_correctly() {
        let bytes = [0x65, 0x53, 0x8C, 0x7E, 0xF0, 0x00, 0x8D, 0x92];
        let raw = RawSample::from_bytes(&bytes);
        assert_eq!(raw.adc_p, 0x65538);
        assert_eq!(raw.adc_t, 0x7EF00);
        assert_eq!(raw.adc_h, 0x8D92);
    }

    #[test]
    fn calibration_bytes_follow_the_datasheet_layout() {
        let mut calib = [0u8; 26];
        calib[0..2].copy_from_slice(&27504u16.to_le_bytes());
        calib[2..4].copy_from_slice(&26435i16.to_le_bytes());
        calib[6..8].copy_from_slice(&36477u16.to_le_bytes());
        calib[24] = 75;
        let mut calib_h = [0u8; 7];
        calib_h[0..2].copy_from_slice(&362u16.to_le_bytes());
        calib_h[2] = 1;
        calib_h[3] = 19; // H4 high nibble
        calib_h[4] = 0xA5; // H4 low nibble = 5, H5 low nibble = 10
        calib_h[5] = 3; // H5 high nibble
        calib_h[6] = 30;
        let cal = Calibration::from_bytes(&calib, &calib_h);
        assert_eq!(cal.t1, 27504);
        assert_eq!(cal.t2, 26435);
        assert_eq!(cal.h1, 75);
        assert_eq!(cal.h2, 362);
        assert_eq!(cal.h3, 1);
        assert_eq!(cal.h4, 309);
        assert_eq!(cal.h5, 58);
        assert_eq!(cal.h6, 30);
        assert!(cal.is_valid());
    }

    #[test]
    fn blank_calibration_is_rejected() {
        let cal = Calibration::default();
        assert!(!cal.is_valid());
    }
}
