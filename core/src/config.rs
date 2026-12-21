//! Persisted station configuration and rolling statistics.
//!
//! The layout is versioned, CRC-protected and fixed-size so that a torn write
//! is rejected instead of silently changing the station's behaviour. Strings
//! are stored as length-prefixed bytes rather than `String` to stay `no_std`
//! and allocation-free at the storage boundary.

use crate::alerts::Thresholds;
use crate::sample::crc16_ccitt;

/// Marks a configuration image.
pub const CONFIG_MAGIC: u32 = 0x424E_5731; // "BNW1"
/// Layout version of the configuration image.
pub const CONFIG_VERSION: u8 = 1;
/// Size of an encoded configuration, bytes.
pub const CONFIG_LEN: usize = 160;
/// Statistics layout written from 0.4.0 on: adds the sub-second remainder of
/// the awake total. Version 1 images ("STA1") are still read.
pub const STATS_MAGIC: u32 = 0x5354_4132; // "STA2"
/// Statistics layout up to 0.3.1, without the awake remainder.
pub const STATS_MAGIC_V1: u32 = 0x5354_4131; // "STA1"
/// Size of encoded statistics, bytes.
pub const STATS_LEN: usize = 32;
/// Statistics plus the time of the last flash save, carried across deep sleep.
pub const STATS_CARRY_LEN: usize = STATS_LEN + 4 + 2;
/// Statistics are written to flash at most this often.
pub const STATS_SAVE_INTERVAL_S: u32 = 3600;

/// Longest SSID, bytes (802.11 limit).
pub const SSID_MAX: usize = 32;
/// Longest Wi-Fi password, bytes (WPA2 limit).
pub const PASS_MAX: usize = 64;

/// 0 = automatic (USB bench stays awake, battery duty-cycles),
/// 1 = force always-awake bench mode, 2 = force duty-cycle battery mode.
pub const POWER_AUTO: u8 = 0;
/// Force bench mode: always awake, HTTP all the time.
pub const POWER_USB: u8 = 1;
/// Force battery mode: measure, publish and deep sleep.
pub const POWER_BATTERY: u8 = 2;

/// Station configuration, stored in flash and edited over HTTP.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Config {
    /// Seconds between measurements in normal mode.
    pub interval_s: u16,
    /// Join the Wi-Fi on every N-th wake (battery mode).
    pub publish_every: u8,
    /// One of `POWER_AUTO`, [`POWER_USB`], [`POWER_BATTERY`].
    pub power_override: u8,
    /// Local time offset from UTC, minutes, for the screen.
    pub tz_offset_min: i16,
    /// Station altitude, metres. Stored, not used yet.
    pub altitude_m: i16,
    /// Rated cell capacity for the autonomy estimate, mAh.
    pub capacity_mah: u16,
    /// Declared deep-sleep current of the board, uA.
    pub sleep_current_ua: u32,
    /// Declared current while awake, radio included, mA.
    pub awake_current_ma: u8,
    /// Seconds to keep the display on. Stored, not used yet.
    pub display_secs: u8,
    /// Length of `ssid` in bytes.
    pub ssid_len: u8,
    /// Length of `pass` in bytes.
    pub pass_len: u8,
    /// Wi-Fi network name, UTF-8, `ssid_len` bytes used.
    pub ssid: [u8; SSID_MAX],
    /// Wi-Fi password, UTF-8, `pass_len` bytes used.
    pub pass: [u8; PASS_MAX],
    /// Rain threshold in tenths of a hPa.
    pub rain_drop_x10: u16,
    /// Mold threshold, percent relative humidity.
    pub mold_rh: u8,
    /// Low-battery threshold for the station-health alert, percent.
    pub low_batt_pct: u8,
    /// Cold threshold in tenths of a degree Celsius.
    pub cold_c_x10: i16,
}

impl Default for Config {
    fn default() -> Self {
        let mut config = Self {
            interval_s: 300,
            publish_every: 3,
            power_override: POWER_AUTO,
            // America/La_Paz has no DST. The API exposes the offset so this is
            // a declared choice, not a hidden assumption.
            tz_offset_min: -240,
            altitude_m: 0,
            capacity_mah: 2000,
            // Conservative default for a devkit with an AMS1117 and a CH340:
            // the board, not the ESP32, dominates sleep current. Set this to
            // ~50 uA on a low-quiescent-current build.
            sleep_current_ua: 20_000,
            awake_current_ma: 90,
            display_secs: 45,
            ssid_len: 0,
            pass_len: 0,
            ssid: [0; SSID_MAX],
            pass: [0; PASS_MAX],
            rain_drop_x10: 15,
            mold_rh: 70,
            low_batt_pct: 15,
            cold_c_x10: 30,
        };
        config.sanitize();
        config
    }
}

impl Config {
    /// The SSID as text (empty if the stored bytes are not UTF-8).
    pub fn ssid_str(&self) -> &str {
        core::str::from_utf8(&self.ssid[..(self.ssid_len as usize).min(SSID_MAX)]).unwrap_or("")
    }

    /// The password as text (empty if the stored bytes are not UTF-8).
    pub fn password_str(&self) -> &str {
        core::str::from_utf8(&self.pass[..(self.pass_len as usize).min(PASS_MAX)]).unwrap_or("")
    }

    /// Whether a network is configured.
    pub fn has_wifi(&self) -> bool {
        self.ssid_len > 0
    }

    /// Store `ssid`; `false` (and no change) if it is longer than [`SSID_MAX`].
    pub fn set_ssid(&mut self, ssid: &str) -> bool {
        let bytes = ssid.as_bytes();
        if bytes.len() > SSID_MAX {
            return false;
        }
        self.ssid = [0; SSID_MAX];
        self.ssid[..bytes.len()].copy_from_slice(bytes);
        self.ssid_len = bytes.len() as u8;
        true
    }

    /// Store `password`; `false` (and no change) if it is longer than [`PASS_MAX`].
    pub fn set_password(&mut self, password: &str) -> bool {
        let bytes = password.as_bytes();
        if bytes.len() > PASS_MAX {
            return false;
        }
        self.pass = [0; PASS_MAX];
        self.pass[..bytes.len()].copy_from_slice(bytes);
        self.pass_len = bytes.len() as u8;
        true
    }

    /// Clamp every field into a range the rest of the firmware can rely on.
    pub fn sanitize(&mut self) {
        self.interval_s = self.interval_s.clamp(10, 3600);
        self.publish_every = self.publish_every.clamp(1, 12);
        if self.power_override > POWER_BATTERY {
            self.power_override = POWER_AUTO;
        }
        self.tz_offset_min = self.tz_offset_min.clamp(-720, 840);
        self.altitude_m = self.altitude_m.clamp(-500, 9000);
        self.capacity_mah = self.capacity_mah.clamp(100, 20_000);
        self.sleep_current_ua = self.sleep_current_ua.clamp(10, 200_000);
        self.awake_current_ma = self.awake_current_ma.clamp(1, 250);
        self.display_secs = self.display_secs.min(120);
        self.ssid_len = self.ssid_len.min(SSID_MAX as u8);
        self.pass_len = self.pass_len.min(PASS_MAX as u8);
        self.rain_drop_x10 = self.rain_drop_x10.clamp(3, 100);
        self.mold_rh = self.mold_rh.clamp(50, 95);
        self.low_batt_pct = self.low_batt_pct.clamp(5, 40);
        self.cold_c_x10 = self.cold_c_x10.clamp(-400, 150);
    }

    /// Alert thresholds with the configured values; windows and releases are fixed.
    pub fn thresholds(&self) -> Thresholds {
        Thresholds {
            rain_drop_hpa: self.rain_drop_x10 as f32 / 10.0,
            mold_rh: self.mold_rh as f32,
            cold_c: self.cold_c_x10 as f32 / 10.0,
            low_battery_pct: self.low_batt_pct,
            ..Thresholds::default()
        }
    }

    /// True when the station should remain awake and serve HTTP continuously.
    pub fn bench_mode(&self, battery_present: bool) -> bool {
        match self.power_override {
            POWER_USB => true,
            POWER_BATTERY => false,
            _ => !battery_present,
        }
    }

    /// Encode for flash, with magic, version and CRC.
    pub fn encode(&self) -> [u8; CONFIG_LEN] {
        let mut out = [0u8; CONFIG_LEN];
        out[0..4].copy_from_slice(&CONFIG_MAGIC.to_le_bytes());
        out[4] = CONFIG_VERSION;
        out[5..7].copy_from_slice(&self.interval_s.to_le_bytes());
        out[7] = self.publish_every;
        out[8] = self.power_override;
        out[9..11].copy_from_slice(&self.tz_offset_min.to_le_bytes());
        out[11..13].copy_from_slice(&self.altitude_m.to_le_bytes());
        out[13..15].copy_from_slice(&self.capacity_mah.to_le_bytes());
        out[15..19].copy_from_slice(&self.sleep_current_ua.to_le_bytes());
        out[19] = self.awake_current_ma;
        out[20] = self.display_secs;
        out[21] = self.ssid_len;
        out[22] = self.pass_len;
        out[23..23 + SSID_MAX].copy_from_slice(&self.ssid);
        out[23 + SSID_MAX..23 + SSID_MAX + PASS_MAX].copy_from_slice(&self.pass);
        let base = 23 + SSID_MAX + PASS_MAX;
        out[base..base + 2].copy_from_slice(&self.rain_drop_x10.to_le_bytes());
        out[base + 2] = self.mold_rh;
        out[base + 3] = self.low_batt_pct;
        out[base + 4..base + 6].copy_from_slice(&self.cold_c_x10.to_le_bytes());
        let crc = crc16_ccitt(&out[..128]);
        out[128..130].copy_from_slice(&crc.to_le_bytes());
        out
    }

    /// Decode a flash image in either layout; `None` if it is not valid.
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        if bytes.len() < 130 {
            return None;
        }
        if u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) != CONFIG_MAGIC {
            return None;
        }
        if bytes[4] != CONFIG_VERSION {
            return None;
        }
        let crc = u16::from_le_bytes([bytes[128], bytes[129]]);
        if crc16_ccitt(&bytes[..128]) != crc {
            return None;
        }
        let mut config = Self {
            interval_s: u16::from_le_bytes([bytes[5], bytes[6]]),
            publish_every: bytes[7],
            power_override: bytes[8],
            tz_offset_min: i16::from_le_bytes([bytes[9], bytes[10]]),
            altitude_m: i16::from_le_bytes([bytes[11], bytes[12]]),
            capacity_mah: u16::from_le_bytes([bytes[13], bytes[14]]),
            sleep_current_ua: u32::from_le_bytes([bytes[15], bytes[16], bytes[17], bytes[18]]),
            awake_current_ma: bytes[19],
            display_secs: bytes[20],
            ssid_len: bytes[21],
            pass_len: bytes[22],
            ssid: [0; SSID_MAX],
            pass: [0; PASS_MAX],
            rain_drop_x10: u16::from_le_bytes([bytes[119], bytes[120]]),
            mold_rh: bytes[121],
            low_batt_pct: bytes[122],
            cold_c_x10: i16::from_le_bytes([bytes[123], bytes[124]]),
        };
        config.ssid.copy_from_slice(&bytes[23..23 + SSID_MAX]);
        config.pass.copy_from_slice(&bytes[55..55 + PASS_MAX]);
        if config.ssid_len as usize > SSID_MAX || config.pass_len as usize > PASS_MAX {
            return None;
        }
        config.sanitize();
        Some(config)
    }
}

/// Rolling counters that survive reboots. They are advisory: losing them never
/// changes what a measurement means.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    /// Boots so far; on battery, one per wake.
    pub boot_count: u32,
    /// Moving average of the wake length, ms (weight 1/8 per wake).
    pub awake_ms_ema: u32,
    /// Whole seconds awake across all battery wakes.
    pub total_awake_s: u32,
    /// Unix time of the last SNTP synchronization, or 0.
    pub last_sync_ts: u32,
    /// Reserved; not incremented yet.
    pub publish_count: u32,
    /// Consecutive failed Wi-Fi joins.
    pub wifi_fail_streak: u8,
    /// Milliseconds of awake time not yet counted in `total_awake_s`, so
    /// wakes shorter than a second still add up.
    pub awake_ms_remainder: u16,
}

impl Stats {
    /// Encode for flash ([`STATS_MAGIC`] layout, with CRC).
    pub fn encode(&self) -> [u8; STATS_LEN] {
        let mut out = [0u8; STATS_LEN];
        out[0..4].copy_from_slice(&STATS_MAGIC.to_le_bytes());
        out[4..8].copy_from_slice(&self.boot_count.to_le_bytes());
        out[8..12].copy_from_slice(&self.awake_ms_ema.to_le_bytes());
        out[12..16].copy_from_slice(&self.total_awake_s.to_le_bytes());
        out[16..20].copy_from_slice(&self.last_sync_ts.to_le_bytes());
        out[20..24].copy_from_slice(&self.publish_count.to_le_bytes());
        out[24] = self.wifi_fail_streak;
        out[26..28].copy_from_slice(&self.awake_ms_remainder.to_le_bytes());
        let crc = crc16_ccitt(&out[..28]);
        out[28..30].copy_from_slice(&crc.to_le_bytes());
        out
    }

    /// Decode a flash image in either layout; `None` if it is not valid.
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        if bytes.len() < 28 {
            return None;
        }
        let magic = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
        let remainder = if magic == STATS_MAGIC {
            if bytes.len() < 30 {
                return None;
            }
            let crc = u16::from_le_bytes([bytes[28], bytes[29]]);
            if crc16_ccitt(&bytes[..28]) != crc {
                return None;
            }
            u16::from_le_bytes([bytes[26], bytes[27]]).min(999)
        } else if magic == STATS_MAGIC_V1 {
            let crc = u16::from_le_bytes([bytes[26], bytes[27]]);
            if crc16_ccitt(&bytes[..26]) != crc {
                return None;
            }
            0
        } else {
            return None;
        };
        Some(Self {
            boot_count: u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]),
            awake_ms_ema: u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]),
            total_awake_s: u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]),
            last_sync_ts: u32::from_le_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]),
            publish_count: u32::from_le_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]),
            wifi_fail_streak: bytes[24],
            awake_ms_remainder: remainder,
        })
    }

    /// Exponential moving average of awake time, in milliseconds.
    pub fn note_awake(&mut self, awake_ms: u32) {
        if self.awake_ms_ema == 0 {
            self.awake_ms_ema = awake_ms;
        } else {
            self.awake_ms_ema = (self.awake_ms_ema * 7 + awake_ms) / 8;
        }
        let total_ms = self.awake_ms_remainder as u32 + awake_ms;
        self.total_awake_s = self.total_awake_s.saturating_add(total_ms / 1000);
        self.awake_ms_remainder = (total_ms % 1000) as u16;
    }

    /// Whether the statistics are due to be written to flash.
    ///
    /// `last_saved` is the wall-clock time of the last flash write, or 0 if it
    /// is unknown (first boot after power-up). A clock that moved backwards
    /// also counts as due, so a time correction cannot postpone the save.
    pub fn save_due(now: u32, last_saved: u32) -> bool {
        last_saved == 0 || now < last_saved || now - last_saved >= STATS_SAVE_INTERVAL_S
    }

    /// Encode the statistics and the time of the last flash save for RTC slow
    /// memory, which survives deep sleep but not a power loss.
    pub fn encode_carry(&self, last_saved: u32) -> [u8; STATS_CARRY_LEN] {
        let mut out = [0u8; STATS_CARRY_LEN];
        out[..STATS_LEN].copy_from_slice(&self.encode());
        out[STATS_LEN..STATS_LEN + 4].copy_from_slice(&last_saved.to_le_bytes());
        let crc = crc16_ccitt(&out[..STATS_LEN + 4]);
        out[STATS_LEN + 4..].copy_from_slice(&crc.to_le_bytes());
        out
    }

    /// Inverse of [`Stats::encode_carry`]: the statistics and the time of the last flash save.
    pub fn decode_carry(bytes: &[u8]) -> Option<(Self, u32)> {
        if bytes.len() < STATS_CARRY_LEN {
            return None;
        }
        let crc = u16::from_le_bytes([bytes[STATS_LEN + 4], bytes[STATS_LEN + 5]]);
        if crc16_ccitt(&bytes[..STATS_LEN + 4]) != crc {
            return None;
        }
        let stats = Self::decode(&bytes[..STATS_LEN])?;
        let last_saved = u32::from_le_bytes([
            bytes[STATS_LEN],
            bytes[STATS_LEN + 1],
            bytes[STATS_LEN + 2],
            bytes[STATS_LEN + 3],
        ]);
        Some((stats, last_saved))
    }

    /// Choose between the statistics in flash and the copy carried in RTC
    /// memory. The carried copy is newer unless the flash one has seen more
    /// boots. Without a usable carried copy the last save time is unknown.
    pub fn pick(flash: Self, carried: Option<(Self, u32)>) -> (Self, u32) {
        match carried {
            Some((stats, last_saved)) if stats.boot_count >= flash.boot_count => {
                (stats, last_saved)
            }
            _ => (flash, 0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_sane() {
        let config = Config::default();
        assert_eq!(config.interval_s, 300);
        assert!(!config.has_wifi());
        assert_eq!(config.thresholds().rain_drop_hpa, 1.5);
        assert_eq!(config.thresholds().cold_c, 3.0);
    }

    #[test]
    fn config_roundtrips_with_credentials() {
        let mut config = Config::default();
        assert!(config.set_ssid("Casa Barnowl"));
        assert!(config.set_password("correct horse battery staple"));
        config.tz_offset_min = -180;
        let encoded = config.encode();
        let decoded = Config::decode(&encoded).unwrap();
        assert_eq!(decoded.ssid_str(), "Casa Barnowl");
        assert_eq!(decoded.password_str(), "correct horse battery staple");
        assert_eq!(decoded.tz_offset_min, -180);
        assert_eq!(decoded, config);
    }

    #[test]
    fn a_corrupt_config_is_rejected() {
        let config = Config::default();
        let mut encoded = config.encode();
        encoded[9] ^= 0x40;
        assert_eq!(Config::decode(&encoded), None);
        encoded = config.encode();
        encoded[4] = 99;
        assert_eq!(Config::decode(&encoded), None);
    }

    #[test]
    fn strings_are_bounded() {
        let mut config = Config::default();
        assert!(!config.set_ssid(&"x".repeat(SSID_MAX + 1)));
        assert!(!config.set_password(&"y".repeat(PASS_MAX + 1)));
        assert!(config.set_ssid("ok"));
        assert!(config.set_password(""));
        assert_eq!(config.ssid_str(), "ok");
    }

    #[test]
    fn sanitize_clamps_dangerous_values() {
        let mut config = Config {
            interval_s: 0,
            publish_every: 0,
            tz_offset_min: -2000,
            sleep_current_ua: 0,
            ..Default::default()
        };
        config.sanitize();
        assert_eq!(config.interval_s, 10);
        assert_eq!(config.publish_every, 1);
        assert_eq!(config.tz_offset_min, -720);
        assert_eq!(config.sleep_current_ua, 10);
    }

    #[test]
    fn stats_roundtrip_and_average() {
        let mut stats = Stats {
            boot_count: 7,
            ..Stats::default()
        };
        stats.note_awake(2000);
        stats.note_awake(3000);
        let encoded = stats.encode();
        let decoded = Stats::decode(&encoded).unwrap();
        assert_eq!(decoded.boot_count, 7);
        assert_eq!(decoded.awake_ms_ema, 2125);
        assert_eq!(decoded.total_awake_s, 5);
    }

    #[test]
    fn short_wakes_add_up_to_whole_seconds() {
        let mut stats = Stats::default();
        // 400 ms wakes used to round to 0 s each.
        for _ in 0..10 {
            stats.note_awake(400);
        }
        assert_eq!(stats.total_awake_s, 4);
        assert_eq!(stats.awake_ms_remainder, 0);
        stats.note_awake(1750);
        assert_eq!(stats.total_awake_s, 5);
        assert_eq!(stats.awake_ms_remainder, 750);
        let decoded = Stats::decode(&stats.encode()).unwrap();
        assert_eq!(decoded, stats);
    }

    #[test]
    fn version_1_statistics_are_still_read() {
        // An image written by firmware 0.3.1 and earlier ("STA1").
        let mut old = [0u8; STATS_LEN];
        old[0..4].copy_from_slice(&STATS_MAGIC_V1.to_le_bytes());
        old[4..8].copy_from_slice(&12u32.to_le_bytes());
        old[8..12].copy_from_slice(&3400u32.to_le_bytes());
        old[12..16].copy_from_slice(&95u32.to_le_bytes());
        let crc = crc16_ccitt(&old[..26]);
        old[26..28].copy_from_slice(&crc.to_le_bytes());
        let stats = Stats::decode(&old).unwrap();
        assert_eq!(stats.boot_count, 12);
        assert_eq!(stats.awake_ms_ema, 3400);
        assert_eq!(stats.total_awake_s, 95);
        assert_eq!(stats.awake_ms_remainder, 0);
        // A corrupt version 1 image is still rejected.
        old[5] ^= 0xFF;
        assert_eq!(Stats::decode(&old), None);
    }

    #[test]
    fn stats_carry_roundtrips_and_rejects_corruption() {
        let stats = Stats {
            boot_count: 41,
            awake_ms_ema: 3900,
            ..Stats::default()
        };
        let mut carry = stats.encode_carry(1_800_000_000);
        assert_eq!(Stats::decode_carry(&carry), Some((stats, 1_800_000_000)));
        carry[STATS_LEN] ^= 1;
        assert_eq!(Stats::decode_carry(&carry), None);
        assert_eq!(Stats::decode_carry(&[0u8; STATS_CARRY_LEN]), None);
    }

    #[test]
    fn carried_stats_win_unless_flash_has_seen_more_boots() {
        let flash = Stats {
            boot_count: 10,
            ..Stats::default()
        };
        let carried = Stats {
            boot_count: 12,
            ..Stats::default()
        };
        assert_eq!(Stats::pick(flash, Some((carried, 5))), (carried, 5));
        assert_eq!(Stats::pick(carried, Some((flash, 5))), (carried, 0));
        assert_eq!(Stats::pick(flash, None), (flash, 0));
    }

    /// A station in battery mode reboots on every wake. The statistics must
    /// still accumulate across wakes and reach flash about once per hour.
    #[test]
    fn deep_sleep_wakes_accumulate_and_save_hourly() {
        let interval = 300u32;
        let mut flash = Stats::default();
        let mut rtc: Option<[u8; STATS_CARRY_LEN]> = None;
        let mut flash_writes = 0;
        let start = 1_800_000_000u32;
        for wake in 0..36u32 {
            let now = start + wake * interval;
            let carried = rtc.as_ref().and_then(|bytes| Stats::decode_carry(bytes));
            let (mut stats, mut last_saved) = Stats::pick(flash, carried);
            stats.boot_count += 1;
            if Stats::save_due(now, last_saved) {
                flash = stats;
                last_saved = now;
                flash_writes += 1;
            }
            // Every third wake publishes and stays up about 11 s.
            stats.note_awake(if wake % 3 == 0 { 11_000 } else { 400 });
            rtc = Some(stats.encode_carry(last_saved));
        }
        let (stats, _) = Stats::pick(flash, rtc.as_ref().and_then(|b| Stats::decode_carry(b)));
        assert_eq!(stats.boot_count, 36);
        assert_eq!(flash_writes, 3);
        assert_eq!(flash.boot_count, 25);
        // The average sits between a quiet wake and a publishing wake.
        assert!(
            (2000..6000).contains(&stats.awake_ms_ema),
            "ema was {}",
            stats.awake_ms_ema
        );
    }

    #[test]
    fn save_is_due_hourly_and_after_a_clock_step_back() {
        assert!(Stats::save_due(1_800_000_000, 0));
        assert!(!Stats::save_due(1_800_003_599, 1_800_000_000));
        assert!(Stats::save_due(1_800_003_600, 1_800_000_000));
        assert!(Stats::save_due(1_799_999_000, 1_800_000_000));
    }
}
