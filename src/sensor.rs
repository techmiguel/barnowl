//! Sensor transport for the AHT20 + BMP280 breakout, with BME280 fallback.
//!
//! The prototype's sensor is a four-pin board: VDD, GND, SDA, SCL. It carries
//! two independent chips on the same bus:
//!
//! * AHT20 at 0x38: temperature and relative humidity
//! * BMP280 at 0x76 or 0x77: barometric pressure (and a second thermometer)
//!
//! A BME280 at 0x76/0x77 is also accepted if that is what is plugged in, in
//! which case its humidity channel is used instead. Missing channels are
//! reported, never invented.

use barnowl_core::aht20::{self, Reading as AhtReading};
use barnowl_core::bme280::{
    ADDRESS_PRIMARY, ADDRESS_SECONDARY, CHIP_ID_BME280, CHIP_ID_BMP280, Calibration, Measurement,
    REG_CALIB_00, REG_CHIP_ID, REG_CONFIG, REG_CTRL_HUM, REG_CTRL_MEAS, REG_DATA, RawSample,
    compensate,
};
use embedded_hal::i2c::I2c;

use crate::dht11::Dht11;

const AHT20_ADDRESS: u8 = aht20::ADDRESS;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Missing {
    None,
    Humidity,
    Pressure,
    HumidityAndPressure,
}

impl Missing {
    pub const fn label(self) -> &'static str {
        match self {
            Self::None => "ninguno",
            Self::Humidity => "humedad",
            Self::Pressure => "presion",
            Self::HumidityAndPressure => "humedad y presion",
        }
    }
}

/// One reading from whichever chips responded. A missing channel is `None`.
#[derive(Clone, Copy, Debug, Default)]
pub struct Reading {
    pub temp_c: Option<f32>,
    pub rh_pct: Option<f32>,
    pub pressure_hpa: Option<f32>,
}

impl Reading {
    pub fn is_complete(&self) -> bool {
        self.temp_c.is_some() && self.rh_pct.is_some() && self.pressure_hpa.is_some()
    }
}

pub enum SensorState {
    /// All three quantities are available.
    Ready(Sensor),
    /// Some channels responded; the rest are reported as missing.
    Partial(Sensor, Missing),
    Missing,
}

struct Bme280 {
    address: u8,
    calibration: Calibration,
}

struct Bmp280 {
    address: u8,
    calibration: Calibration,
}

struct Aht20 {
    address: u8,
}

pub struct Sensor {
    bme280: Option<Bme280>,
    bmp280: Option<Bmp280>,
    aht20: Option<Aht20>,
    dht11: Option<Dht11>,
}

impl Sensor {
    pub fn probe<I: I2c>(i2c: &mut I, dht11_pin: Dht11) -> SensorState {
        // Prefer a single BME280 if present: it is one fewer device and one
        // fewer bus transaction.
        if let Some(bme280) = Bme280::probe(i2c) {
            return SensorState::Ready(Sensor {
                bme280: Some(bme280),
                bmp280: None,
                aht20: None,
                dht11: None,
            });
        }

        let bmp280 = Bmp280::probe(i2c);
        let aht20 = Aht20::probe(i2c).ok();
        let dht11 = dht11_pin.probe();
        let sensor = Sensor {
            bme280: None,
            bmp280,
            aht20,
            dht11,
        };
        match sensor.missing() {
            Missing::None => SensorState::Ready(sensor),
            Missing::HumidityAndPressure => SensorState::Missing,
            other => SensorState::Partial(sensor, other),
        }
    }

    pub fn missing(&self) -> Missing {
        if self.bme280.is_some() {
            return Missing::None;
        }
        let humidity = self.aht20.is_some() || self.dht11.is_some();
        let pressure = self.bmp280.is_some();
        match (humidity, pressure) {
            (true, true) => Missing::None,
            (true, false) => Missing::Pressure,
            (false, true) => Missing::Humidity,
            (false, false) => Missing::HumidityAndPressure,
        }
    }

    pub fn read<I: I2c>(&mut self, i2c: &mut I) -> Reading {
        if let Some(bme280) = self.bme280.as_mut() {
            return match bme280.read(i2c) {
                Some(measurement) => Reading {
                    temp_c: Some(measurement.temp_c),
                    rh_pct: Some(measurement.humidity_pct),
                    pressure_hpa: Some(measurement.pressure_hpa),
                },
                None => Reading::default(),
            };
        }

        let mut reading = Reading::default();
        let mut aht_humidity = None;
        if let Some(aht20) = self.aht20.as_mut() {
            if let Some(value) = aht20.read(i2c) {
                reading.temp_c = Some(value.temp_c);
                aht_humidity = Some(value.rh_pct);
            }
        }

        // A DHT11, when fitted, is the humidity backup: it takes over when the
        // AHT20 is absent or its humidity channel is saturated, and it is a
        // temperature fallback when the AHT20 is missing. A healthy AHT20
        // remains the primary humidity sensor because it is more accurate.
        let mut dht_humidity = None;
        let mut dht_temperature = None;
        if let Some(dht11) = self.dht11.as_mut() {
            if let Some(value) = dht11.read() {
                dht_temperature = Some(value.temp_c);
                dht_humidity = Some(value.rh_pct);
            }
        }
        reading.rh_pct = match (aht_humidity, dht_humidity) {
            (Some(aht), Some(dht)) if aht >= 99.0 => Some(dht),
            (Some(aht), _) => Some(aht),
            (None, Some(dht)) => Some(dht),
            (None, None) => None,
        };
        if reading.temp_c.is_none() {
            reading.temp_c = dht_temperature;
        }

        if let Some(bmp280) = self.bmp280.as_mut() {
            if let Some((temperature, pressure)) = bmp280.read(i2c) {
                reading.pressure_hpa = Some(pressure);
                if reading.temp_c.is_none() {
                    reading.temp_c = Some(temperature);
                }
            }
        }
        reading
    }
}

impl Bme280 {
    fn probe<I: I2c>(i2c: &mut I) -> Option<Self> {
        for address in [ADDRESS_PRIMARY, ADDRESS_SECONDARY] {
            let mut id = [0u8; 1];
            if i2c.write_read(address, &[REG_CHIP_ID], &mut id).is_err() {
                continue;
            }
            if id[0] != CHIP_ID_BME280 {
                continue;
            }
            let mut calib = [0u8; 26];
            if i2c
                .write_read(address, &[REG_CALIB_00], &mut calib)
                .is_err()
            {
                return None;
            }
            let mut calib_h = [0u8; 7];
            if i2c.write_read(address, &[0xE1], &mut calib_h).is_err() {
                return None;
            }
            let calibration = Calibration::from_bytes(&calib, &calib_h);
            if !calibration.is_valid() {
                return None;
            }
            let _ = i2c.write(address, &[REG_CONFIG, 0x00]);
            let _ = i2c.write(address, &[REG_CTRL_HUM, 0x01]);
            return Some(Self {
                address,
                calibration,
            });
        }
        None
    }

    fn read<I: I2c>(&mut self, i2c: &mut I) -> Option<Measurement> {
        let mut data = [0u8; 8];
        i2c.write(self.address, &[REG_CTRL_HUM, 0x01]).ok()?;
        i2c.write(self.address, &[REG_CTRL_MEAS, 0x25]).ok()?;
        esp_hal::delay::Delay::new().delay_millis(10);
        i2c.write_read(self.address, &[REG_DATA], &mut data).ok()?;
        let measurement = compensate(&RawSample::from_bytes(&data), &self.calibration);
        if measurement.temp_c.is_finite()
            && measurement.pressure_hpa.is_finite()
            && measurement.temp_c.abs() < 100.0
        {
            Some(measurement)
        } else {
            None
        }
    }
}

impl Bmp280 {
    fn probe<I: I2c>(i2c: &mut I) -> Option<Self> {
        for address in [ADDRESS_PRIMARY, ADDRESS_SECONDARY] {
            let mut id = [0u8; 1];
            if i2c.write_read(address, &[REG_CHIP_ID], &mut id).is_err() {
                continue;
            }
            if id[0] != CHIP_ID_BMP280 {
                continue;
            }
            let mut calib = [0u8; 26];
            if i2c
                .write_read(address, &[REG_CALIB_00], &mut calib)
                .is_err()
            {
                return None;
            }
            let calibration = Calibration::from_bytes(&calib, &[0u8; 7]);
            if !calibration.is_valid() {
                return None;
            }
            let _ = i2c.write(address, &[REG_CONFIG, 0x00]);
            return Some(Self {
                address,
                calibration,
            });
        }
        None
    }

    fn read<I: I2c>(&mut self, i2c: &mut I) -> Option<(f32, f32)> {
        i2c.write(self.address, &[REG_CTRL_MEAS, 0x25]).ok()?;
        esp_hal::delay::Delay::new().delay_millis(10);
        let mut data = [0u8; 6];
        i2c.write_read(self.address, &[REG_DATA], &mut data).ok()?;
        let measurement = compensate(&RawSample::from_bmp280_bytes(&data), &self.calibration);
        if measurement.pressure_hpa.is_finite() && measurement.temp_c.abs() < 100.0 {
            Some((measurement.temp_c, measurement.pressure_hpa))
        } else {
            None
        }
    }
}

impl Aht20 {
    fn probe<I: I2c>(i2c: &mut I) -> Result<Self, ()> {
        // AHT20 datasheet 5.4: wait 40 ms after power-on, check status bit 3,
        // and only initialize when that calibration bit is clear. Do not send
        // DHT20 register commands and do not re-initialize on every read.
        esp_hal::delay::Delay::new().delay_millis(40);
        let mut status = [0u8; 1];
        i2c.write_read(AHT20_ADDRESS, &[aht20::CMD_STATUS], &mut status)
            .map_err(|_| ())?;
        if status[0] & aht20::STATUS_CALIBRATED == 0 {
            let _ = i2c.write(AHT20_ADDRESS, &[aht20::CMD_SOFT_RESET]);
            esp_hal::delay::Delay::new().delay_millis(20);
            i2c.write(AHT20_ADDRESS, &aht20::CMD_INIT).map_err(|_| ())?;
            esp_hal::delay::Delay::new().delay_millis(10);
            i2c.write_read(AHT20_ADDRESS, &[aht20::CMD_STATUS], &mut status)
                .map_err(|_| ())?;
            if status[0] & aht20::STATUS_CALIBRATED == 0 {
                return Err(());
            }
        }
        Ok(Self {
            address: AHT20_ADDRESS,
        })
    }

    fn read<I: I2c>(&mut self, i2c: &mut I) -> Option<AhtReading> {
        // 0xAC 0x33 0x00, wait up to 80 ms, read status + 20-bit humidity +
        // 20-bit temperature + CRC. A retry handles a busy or corrupt frame;
        // a valid saturated frame is reported as-is (100 %RH is a real value).
        for attempt in 0..3 {
            i2c.write(self.address, &aht20::CMD_TRIGGER).ok()?;
            esp_hal::delay::Delay::new().delay_millis(80 + attempt * 20);
            let mut bytes = [0u8; 7];
            i2c.read(self.address, &mut bytes).ok()?;
            if let Some(reading) = aht20::decode(&bytes) {
                return Some(reading);
            }
        }
        None
    }
}

impl Sensor {}
