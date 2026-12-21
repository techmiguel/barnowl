//! Configuration staging across a software reset.
//!
//! Flash must not be written while the radio is running: on this dual-core
//! ESP32 that produced silently lost writes. The provisioning form therefore
//! stages the new configuration in RTC slow memory, resets, and the next boot
//! writes it to flash **before** Wi-Fi is initialized.
//!
//! RTC slow memory survives a software reset and deep sleep; it does not
//! survive removing power. That is the right trade-off for a setup action done
//! with the station on USB.

use core::cell::UnsafeCell;

use barnowl_core::config::{CONFIG_LEN, Config, STATS_CARRY_LEN, Stats};
use barnowl_core::sample::crc16_ccitt;

const MAGIC: u32 = 0x424E_5031; // "BNP1"
const TOTAL: usize = 4 + CONFIG_LEN + 4 + 2; // magic + config + epoch + crc

#[repr(C, align(4))]
struct PendingCell(UnsafeCell<[u8; TOTAL]>);

// The firmware is single-threaded at the points that touch this cell, and the
// critical sections below make that explicit.
unsafe impl Sync for PendingCell {}

#[unsafe(link_section = ".rtc_slow.persistent")]
static PENDING: PendingCell = PendingCell(UnsafeCell::new([0; TOTAL]));

pub fn store(config: &Config, epoch: Option<u32>) {
    let encoded = config.encode();
    let epoch = epoch.unwrap_or(0);
    critical_section::with(|_| unsafe {
        let data = &mut *PENDING.0.get();
        data.fill(0);
        data[0..4].copy_from_slice(&MAGIC.to_le_bytes());
        data[4..4 + CONFIG_LEN].copy_from_slice(&encoded);
        data[4 + CONFIG_LEN..8 + CONFIG_LEN].copy_from_slice(&epoch.to_le_bytes());
        let crc = crc16_ccitt(&data[..8 + CONFIG_LEN]);
        data[8 + CONFIG_LEN..].copy_from_slice(&crc.to_le_bytes());
    });
}

pub fn take() -> Option<(Config, Option<u32>)> {
    critical_section::with(|_| unsafe {
        let data = &mut *PENDING.0.get();
        if u32::from_le_bytes([data[0], data[1], data[2], data[3]]) != MAGIC {
            return None;
        }
        let stored_crc = u16::from_le_bytes([data[TOTAL - 2], data[TOTAL - 1]]);
        if crc16_ccitt(&data[..8 + CONFIG_LEN]) != stored_crc {
            return None;
        }
        let config = Config::decode(&data[4..4 + CONFIG_LEN]);
        let epoch = u32::from_le_bytes([
            data[4 + CONFIG_LEN],
            data[5 + CONFIG_LEN],
            data[6 + CONFIG_LEN],
            data[7 + CONFIG_LEN],
        ]);
        // Consume the staging slot so a later reset cannot resurrect it.
        data.fill(0);
        config.map(|config| (config, (epoch > 1_700_000_000).then_some(epoch)))
    })
}

// A tiny retry counter that survives deep sleep. Six failed publication
// attempts (about half an hour at the default interval) is enough evidence
// that the credentials, not the router, are wrong.
const FAILURE_MAGIC: u32 = 0x424E_4631; // "BNF1"

#[repr(C, align(4))]
struct FailureCell(UnsafeCell<[u8; 8]>);

unsafe impl Sync for FailureCell {}

#[unsafe(link_section = ".rtc_slow.persistent")]
static FAILURES: FailureCell = FailureCell(UnsafeCell::new([0; 8]));

pub fn wifi_failure() -> u8 {
    critical_section::with(|_| unsafe {
        let data = &mut *FAILURES.0.get();
        if u32::from_le_bytes([data[0], data[1], data[2], data[3]]) != FAILURE_MAGIC {
            data[0..4].copy_from_slice(&FAILURE_MAGIC.to_le_bytes());
            data[4] = 1;
        } else {
            data[4] = data[4].saturating_add(1);
        }
        data[4]
    })
}

pub fn reset_wifi_failures() {
    critical_section::with(|_| unsafe {
        (*FAILURES.0.get()).fill(0);
    });
}

// One-boot request to open the provisioning access point while the saved
// network stays in flash. A power cut drops it, so the station tries the saved
// network again.
const AP_MAGIC: u32 = 0x424E_4131; // "BNA1"

#[repr(C, align(4))]
struct ApCell(UnsafeCell<[u8; 4]>);

unsafe impl Sync for ApCell {}

#[unsafe(link_section = ".rtc_slow.persistent")]
static AP_REQUEST: ApCell = ApCell(UnsafeCell::new([0; 4]));

/// Make the next boot open the provisioning access point.
pub fn request_ap() {
    critical_section::with(|_| unsafe {
        *AP_REQUEST.0.get() = AP_MAGIC.to_le_bytes();
    });
}

/// Consume the request, so only one boot sees it.
pub fn take_ap_request() -> bool {
    critical_section::with(|_| unsafe {
        let data = &mut *AP_REQUEST.0.get();
        let requested = u32::from_le_bytes(*data) == AP_MAGIC;
        data.fill(0);
        requested
    })
}

// Whether the wall clock has ever been set from a real time source. This lives
// in the RTC domain so a deep sleep does not make the station claim its clock
// is unverified after a successful SNTP sync.
const SYNC_MAGIC: u32 = 0x424E_5431; // "BNT1"

#[repr(C, align(4))]
struct SyncCell(UnsafeCell<[u8; 8]>);

unsafe impl Sync for SyncCell {}

#[unsafe(link_section = ".rtc_slow.persistent")]
static SYNCED: SyncCell = SyncCell(UnsafeCell::new([0; 8]));

pub fn mark_synced(epoch: u32) {
    critical_section::with(|_| unsafe {
        let data = &mut *SYNCED.0.get();
        data[0..4].copy_from_slice(&SYNC_MAGIC.to_le_bytes());
        data[4..8].copy_from_slice(&epoch.to_le_bytes());
    });
}

/// Forget the sync. RTC memory can outlive the clock in a short power cut, and
/// the next deep-sleep wake must not trust a guessed time.
pub fn clear_synced() {
    critical_section::with(|_| unsafe {
        (*SYNCED.0.get()).fill(0);
    });
}

pub fn time_was_synced() -> bool {
    critical_section::with(|_| unsafe {
        let data = &*SYNCED.0.get();
        u32::from_le_bytes([data[0], data[1], data[2], data[3]]) == SYNC_MAGIC
    })
}

// Statistics carried across deep sleep. In battery mode every wake is a fresh
// boot, and the flash state is written at most once per hour and only before
// the radio starts, so the counters and the awake-time average of the wakes in
// between live here. A power loss falls back to the last flash copy.
const STATS_CARRY_MAGIC: u32 = 0x424E_4331; // "BNC1"
const STATS_CARRY_TOTAL: usize = 4 + STATS_CARRY_LEN;

#[repr(C, align(4))]
struct StatsCell(UnsafeCell<[u8; STATS_CARRY_TOTAL]>);

unsafe impl Sync for StatsCell {}

#[unsafe(link_section = ".rtc_slow.persistent")]
static STATS: StatsCell = StatsCell(UnsafeCell::new([0; STATS_CARRY_TOTAL]));

/// Keep `stats` and the time of the last flash save until the next boot.
pub fn store_stats(stats: &Stats, last_saved: u32) {
    let encoded = stats.encode_carry(last_saved);
    critical_section::with(|_| unsafe {
        let data = &mut *STATS.0.get();
        data[0..4].copy_from_slice(&STATS_CARRY_MAGIC.to_le_bytes());
        data[4..].copy_from_slice(&encoded);
    });
}

/// The statistics carried from the previous boot, if RTC memory still holds a
/// valid copy.
pub fn carried_stats() -> Option<(Stats, u32)> {
    critical_section::with(|_| unsafe {
        let data = &*STATS.0.get();
        if u32::from_le_bytes([data[0], data[1], data[2], data[3]]) != STATS_CARRY_MAGIC {
            return None;
        }
        Stats::decode_carry(&data[4..])
    })
}
