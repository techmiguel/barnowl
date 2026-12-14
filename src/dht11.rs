//! DHT11 single-wire driver on GPIO4.
//!
//! The DHT11 is slow and timing-sensitive: after a >=18 ms low start pulse the
//! sensor answers with 80 us low, 80 us high, then 40 bit slots (50 us low +
//! 26-28 us high for 0, 70 us high for 1). The response window is a few
//! milliseconds, so it is read inside a critical section. The sensor needs at
//! least one second between conversions; `read()` returns the cached value
//! inside that interval.

use barnowl_core::dht11 as core_dht11;
use barnowl_core::dht11::Reading;
use esp_hal::delay::Delay;
use esp_hal::gpio::{Flex, Pull};
use esp_hal::time::{Instant, now};
use esp_println::println;

const MIN_INTERVAL_US: u64 = 1_000_000;

pub struct Dht11 {
    pin: Flex<'static>,
    last_attempt: Option<Instant>,
    last_reading: Option<Reading>,
}

impl Dht11 {
    pub fn new(mut pin: Flex<'static>) -> Self {
        pin.set_as_input(Pull::Up);
        Self {
            pin,
            last_attempt: None,
            last_reading: None,
        }
    }

    /// Wait for the sensor's power-on stabilization and try one conversion.
    /// Returns `None` when nothing answers with a valid checksum, in which case
    /// the caller treats the DHT11 as absent.
    pub fn probe(mut self) -> Option<Self> {
        Delay::new().delay_millis(1000);
        let reading = self.read_once();
        match reading {
            Some(value) => {
                println!(
                    "dht11: ready temp={:.1} rh={:.1}",
                    value.temp_c, value.rh_pct
                );
                self.last_attempt = Some(now());
                self.last_reading = Some(value);
                Some(self)
            }
            None => {
                println!("dht11: not found on GPIO4");
                None
            }
        }
    }

    /// Read the DHT11, respecting its one-second minimum interval.
    pub fn read(&mut self) -> Option<Reading> {
        if let Some(last) = self.last_attempt {
            if now()
                .checked_duration_since(last)
                .map(|elapsed| elapsed.ticks() < MIN_INTERVAL_US)
                .unwrap_or(false)
            {
                return self.last_reading;
            }
        }
        self.last_attempt = Some(now());
        let value = self.read_once();
        if value.is_some() {
            self.last_reading = value;
        }
        value
    }

    fn read_once(&mut self) -> Option<Reading> {
        let delay = Delay::new();

        // Start signal: hold the bus low for at least 18 ms, then release it.
        self.pin.set_as_output();
        self.pin.set_low();
        delay.delay_millis(20);
        self.pin.set_as_input(Pull::Up);

        let reading = critical_section::with(|_| self.read_response());
        self.pin.set_as_input(Pull::Up);
        reading
    }

    fn read_response(&mut self) -> Option<Reading> {
        // After the host releases the bus it returns high through the pull-up,
        // then the sensor pulls low for 80 us and high for another 80 us.
        wait_level(&self.pin, true, 100)?;
        wait_level(&self.pin, false, 200)?;
        wait_level(&self.pin, true, 200)?;
        wait_level(&self.pin, false, 200)?;

        let mut bytes = [0u8; 5];
        for bit in 0..40usize {
            // Every slot starts with a 50 us low, then the high pulse encodes
            // the bit. Measure the high pulse; 26-28 us is 0, 70 us is 1.
            wait_level(&self.pin, true, 150)?;
            let rising = now();
            wait_level(&self.pin, false, 200)?;
            let high_us = now()
                .checked_duration_since(rising)
                .map(|elapsed| elapsed.ticks())
                .unwrap_or(0);
            if high_us > 50 {
                bytes[bit / 8] |= 1 << (7 - (bit % 8));
            }
        }
        core_dht11::decode(&bytes)
    }
}

fn wait_level(pin: &Flex<'static>, high: bool, timeout_us: u32) -> Option<()> {
    let start = now();
    while pin.is_high() != high {
        let elapsed = now()
            .checked_duration_since(start)
            .map(|elapsed| elapsed.ticks())
            .unwrap_or(u64::MAX);
        if elapsed > timeout_us as u64 {
            return None;
        }
    }
    Some(())
}
