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
const MAX_CACHE_US: u64 = 15 * 60 * 1_000_000;

pub struct Dht11 {
    pin: Flex<'static>,
    last_attempt: Option<Instant>,
    last_success: Option<Instant>,
    last_reading: Option<Reading>,
}

impl Dht11 {
    pub fn new(mut pin: Flex<'static>) -> Self {
        pin.set_as_input(Pull::Up);
        Self {
            pin,
            last_attempt: None,
            last_success: None,
            last_reading: None,
        }
    }

    /// Wait for the sensor's power-on stabilization and try one conversion.
    /// `false` when nothing answers with a valid checksum. One lost read is not
    /// proof that the sensor is absent, so `read()` keeps trying afterwards.
    pub fn probe(&mut self) -> bool {
        Delay::new().delay_millis(1000);
        let reading = self.read_once();
        self.last_attempt = Some(now());
        match reading {
            Some(value) => {
                println!(
                    "dht11: ready temp={:.1} rh={:.1}",
                    value.temp_c, value.rh_pct
                );
                self.last_success = Some(now());
                self.last_reading = Some(value);
                true
            }
            None => {
                println!("dht11: not found on GPIO4");
                false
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
            self.last_success = Some(now());
            return value;
        }

        // A single-wire read can be lost when Wi-Fi interrupts arrive at the
        // wrong microsecond. Keep the last good DHT11 value for a few minutes
        // instead of immediately falling back to a known-saturated AHT20
        // humidity channel; a disconnected sensor is eventually dropped.
        if let (Some(last), Some(cached)) = (self.last_success, self.last_reading) {
            let fresh = now()
                .checked_duration_since(last)
                .map(|elapsed| elapsed.ticks() < MAX_CACHE_US)
                .unwrap_or(false);
            if fresh {
                return Some(cached);
            }
        }
        None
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
        let delay = Delay::new();
        for bit in 0..40usize {
            // Every slot starts with a 50 us low, then the high pulse encodes
            // the bit. Sample 35 us into the high pulse: a 0 already ended
            // (26-28 us), a 1 is still high (70 us). This is more tolerant of
            // the microsecond timer's call overhead than measuring both edges.
            wait_level(&self.pin, true, 150)?;
            delay.delay_micros(35);
            if self.pin.is_high() {
                bytes[bit / 8] |= 1 << (7 - (bit % 8));
                wait_level(&self.pin, false, 200)?;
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
