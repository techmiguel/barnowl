//! DHT11 byte-level model.
//!
//! The DHT11 is a slow, low-cost temperature/humidity sensor. The hardware
//! timing (start pulse, 40 bit slots, checksum) lives in `src/dht11.rs`; this
//! module owns the checksum and the integer/tenths conversion so the decode is
//! covered by host tests.
//!
//! DHT11 frame: humidity integer, humidity decimal, temperature integer,
//! temperature decimal (bit 7 is the sign), checksum.

/// One decoded DHT11 frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reading {
    /// Temperature in degrees Celsius (1 C resolution on most parts).
    pub temp_c: f32,
    /// Relative humidity in percent.
    pub rh_pct: f32,
}

/// Validate the DHT11 checksum and convert the five bytes to physical units.
pub fn decode(bytes: &[u8; 5]) -> Option<Reading> {
    let checksum = bytes[0]
        .wrapping_add(bytes[1])
        .wrapping_add(bytes[2])
        .wrapping_add(bytes[3]);
    if checksum != bytes[4] {
        return None;
    }

    let rh_pct = bytes[0] as f32 + bytes[1] as f32 / 10.0;
    let mut temp_c = bytes[2] as f32 + (bytes[3] & 0x7f) as f32 / 10.0;
    if bytes[3] & 0x80 != 0 {
        temp_c = -temp_c;
    }

    // Keep obviously impossible frames out of the alert engine. DHT11's
    // normal range is 20-90 %RH and 0-50 C, but the sensor can report wider.
    if !(0.0..=100.0).contains(&rh_pct) || !(-20.0..=60.0).contains(&temp_c) {
        return None;
    }
    Some(Reading { temp_c, rh_pct })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integer_frame_decodes() {
        let reading = decode(&[45, 0, 23, 0, 68]).unwrap();
        assert_eq!(reading.rh_pct, 45.0);
        assert_eq!(reading.temp_c, 23.0);
    }

    #[test]
    fn tenths_frame_decodes() {
        let reading = decode(&[45, 5, 23, 7, 80]).unwrap();
        assert!((reading.rh_pct - 45.5).abs() < 0.001);
        assert!((reading.temp_c - 23.7).abs() < 0.001);
    }

    #[test]
    fn checksum_mismatch_is_rejected() {
        assert!(decode(&[45, 0, 23, 0, 69]).is_none());
    }

    #[test]
    fn out_of_range_frames_are_rejected() {
        assert!(decode(&[101, 0, 23, 0, 124]).is_none());
        assert!(decode(&[45, 0, 61, 0, 106]).is_none());
    }
}
