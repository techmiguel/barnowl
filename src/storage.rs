//! Flash journal and configuration store.
//!
//! The last 64 KiB of the 4 MiB flash are reserved by `partitions.csv`:
//!
//! ```text
//! 0x3F0000  state A (4 KiB)
//! 0x3F1000  state B (4 KiB, alternate)
//! 0x3F2000  journal, 14 sectors of 4 KiB
//! 0x400000  end of the 4 MiB flash
//! ```
//!
//! The journal appends one 20-byte record per wake. A sector holds 204 records
//! (16-byte header + 204 * 20 bytes = 4096), and sectors are erased only when
//! the ring moves on: at a five minute interval that is one erase every ~17
//! hours per sector, which keeps the flash comfortably inside its endurance.
//!
//! State is written at most once per hour (or on a configuration change), not
//! on every wake.

use barnowl_core::config::{CONFIG_LEN, Config, STATS_LEN, Stats};
use barnowl_core::history::History;
use barnowl_core::sample::{RECORD_SIZE, Sample, crc16_ccitt};
use embedded_storage::nor_flash::{NorFlash, ReadNorFlash};
use esp_storage::FlashStorage;

use crate::board::STORAGE_RESERVED_BYTES;

const BASE: u32 = 0x0040_0000 - STORAGE_RESERVED_BYTES;
const STATE_A: u32 = BASE;
const STATE_B: u32 = BASE + 0x1000;
const JOURNAL_START: u32 = BASE + 0x2000;
const SECTOR_SIZE: u32 = 4096;
const JOURNAL_SECTORS: usize = 14;
const SECTOR_HEADER: usize = 16;
const RECORDS_PER_SECTOR: usize = (SECTOR_SIZE as usize - SECTOR_HEADER) / RECORD_SIZE;

const STATE_MAGIC: u32 = 0x424E_5331; // "BNS1"
const STATE_SEQ_OFFSET: usize = 4;
const STATE_CRC_OFFSET: usize = 8;
const STATE_PAYLOAD: usize = 16;
const STATE_LEN: usize = STATE_PAYLOAD + CONFIG_LEN + STATS_LEN;

const SECTOR_MAGIC: u32 = 0x424E_4A31; // "BNJ1"

fn sector_address(index: usize) -> u32 {
    JOURNAL_START + index as u32 * SECTOR_SIZE
}

fn read_u32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ])
}

fn write_u32(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

/// A 256-byte state image, aligned for the flash write primitive.
#[repr(C, align(4))]
struct StateImage([u8; STATE_LEN]);

/// A 20-byte journal record, aligned for the flash write primitive.
#[repr(C, align(4))]
struct RecordImage([u8; RECORD_SIZE]);

/// A sector header, aligned for the flash write primitive.
#[repr(C, align(4))]
struct SectorHeader([u8; SECTOR_HEADER]);

pub struct Storage {
    flash: FlashStorage,
    active_sector: usize,
    active_seq: u32,
    active_count: usize,
    /// Highest state sequence number seen at boot.
    state_seq: u32,
}

impl Storage {
    pub fn new() -> Option<Self> {
        if !STORAGE_RESERVED_BYTES.is_multiple_of(SECTOR_SIZE) {
            return None;
        }
        let flash = FlashStorage::new();
        let mut storage = Self {
            flash,
            active_sector: 0,
            active_seq: 0,
            active_count: 0,
            state_seq: 0,
        };
        storage.scan_journal();
        Some(storage)
    }

    fn read(&mut self, address: u32, bytes: &mut [u8]) -> bool {
        self.flash.read(address, bytes).is_ok()
    }

    fn write(&mut self, address: u32, bytes: &[u8]) -> bool {
        self.flash.write(address, bytes).is_ok()
    }

    fn erase(&mut self, address: u32) -> bool {
        self.flash.erase(address, address + SECTOR_SIZE).is_ok()
    }

    // ---- state -----------------------------------------------------------

    /// Load the newest valid state. Returns defaults when the flash is blank
    /// or both copies are corrupt.
    pub fn load_state(&mut self) -> (Config, Stats) {
        let mut best: Option<(u32, Config, Stats)> = None;
        for address in [STATE_A, STATE_B] {
            let mut image = StateImage([0u8; STATE_LEN]);
            if !self.read(address, &mut image.0) {
                continue;
            }
            if read_u32(&image.0, 0) != STATE_MAGIC {
                continue;
            }
            let seq = read_u32(&image.0, STATE_SEQ_OFFSET);
            let stored_crc =
                u16::from_le_bytes([image.0[STATE_CRC_OFFSET], image.0[STATE_CRC_OFFSET + 1]]);
            if crc16_ccitt(&image.0[STATE_PAYLOAD..]) != stored_crc {
                continue;
            }
            let config = match Config::decode(&image.0[STATE_PAYLOAD..STATE_PAYLOAD + CONFIG_LEN]) {
                Some(config) => config,
                None => continue,
            };
            let stats = Stats::decode(
                &image.0[STATE_PAYLOAD + CONFIG_LEN..STATE_PAYLOAD + CONFIG_LEN + STATS_LEN],
            )
            .unwrap_or_default();
            if best.as_ref().is_none_or(|(best_seq, _, _)| seq > *best_seq) {
                best = Some((seq, config, stats));
            }
        }
        match best {
            Some((seq, config, stats)) => {
                self.state_seq = seq;
                (config, stats)
            }
            None => (Config::default(), Stats::default()),
        }
    }

    /// Persist configuration and statistics. Alternates between the two state
    /// sectors so a power cut during the write always leaves one valid copy.
    pub fn save_state(&mut self, config: &Config, stats: &Stats) -> bool {
        let seq = self.state_seq.wrapping_add(1);
        let target = if seq & 1 == 0 { STATE_A } else { STATE_B };
        let mut image = StateImage([0u8; STATE_LEN]);
        write_u32(&mut image.0, 0, STATE_MAGIC);
        write_u32(&mut image.0, STATE_SEQ_OFFSET, seq);
        let config_bytes = config.encode();
        image.0[STATE_PAYLOAD..STATE_PAYLOAD + CONFIG_LEN].copy_from_slice(&config_bytes);
        let stats_bytes = stats.encode();
        image.0[STATE_PAYLOAD + CONFIG_LEN..STATE_PAYLOAD + CONFIG_LEN + STATS_LEN]
            .copy_from_slice(&stats_bytes);
        let crc = crc16_ccitt(&image.0[STATE_PAYLOAD..]);
        image.0[STATE_CRC_OFFSET..STATE_CRC_OFFSET + 2].copy_from_slice(&crc.to_le_bytes());
        if !self.erase(target) {
            return false;
        }
        if !self.write(target, &image.0) {
            return false;
        }
        self.state_seq = seq;
        true
    }

    // ---- journal ---------------------------------------------------------

    fn scan_journal(&mut self) {
        let mut best_seq = 0u32;
        let mut best_sector = 0usize;
        let mut best_count = 0usize;
        let mut found = false;

        for index in 0..JOURNAL_SECTORS {
            let mut header = SectorHeader([0u8; SECTOR_HEADER]);
            if !self.read(sector_address(index), &mut header.0) {
                continue;
            }
            if read_u32(&header.0, 0) != SECTOR_MAGIC {
                continue;
            }
            let seq = read_u32(&header.0, 4);
            let crc = u16::from_le_bytes([header.0[12], header.0[13]]);
            if crc16_ccitt(&header.0[..12]) != crc {
                continue;
            }
            let count = self.count_records(index);
            if !found || seq > best_seq {
                found = true;
                best_seq = seq;
                best_sector = index;
                best_count = count;
            }
        }

        if found {
            self.active_sector = best_sector;
            self.active_seq = best_seq;
            self.active_count = best_count;
        } else {
            self.active_sector = 0;
            self.active_seq = 0;
            self.active_count = RECORDS_PER_SECTOR;
        }
    }

    fn count_records(&mut self, sector: usize) -> usize {
        let base = sector_address(sector) + SECTOR_HEADER as u32;
        let mut count = 0;
        while count < RECORDS_PER_SECTOR {
            let mut record = RecordImage([0u8; RECORD_SIZE]);
            if !self.read(base + (count * RECORD_SIZE) as u32, &mut record.0) {
                break;
            }
            if Sample::unpack(&record.0).is_none() {
                break;
            }
            count += 1;
        }
        count
    }

    /// Reconstruct the RAM history from the journal, oldest first.
    pub fn load_history(&mut self, history: &mut History) {
        let mut order: [(u32, usize); JOURNAL_SECTORS] = [(0, 0); JOURNAL_SECTORS];
        let mut count = 0;
        for index in 0..JOURNAL_SECTORS {
            let mut header = SectorHeader([0u8; SECTOR_HEADER]);
            if !self.read(sector_address(index), &mut header.0) {
                continue;
            }
            if read_u32(&header.0, 0) != SECTOR_MAGIC {
                continue;
            }
            let seq = read_u32(&header.0, 4);
            let crc = u16::from_le_bytes([header.0[12], header.0[13]]);
            if crc16_ccitt(&header.0[..12]) != crc {
                continue;
            }
            order[count] = (seq, index);
            count += 1;
        }
        // Insertion sort by sequence; at most 14 elements.
        for i in 1..count {
            let mut j = i;
            while j > 0 && order[j - 1].0 > order[j].0 {
                order.swap(j - 1, j);
                j -= 1;
            }
        }
        for (_, sector) in order[..count].iter() {
            let base = sector_address(*sector) + SECTOR_HEADER as u32;
            for index in 0..RECORDS_PER_SECTOR {
                let mut record = RecordImage([0u8; RECORD_SIZE]);
                if !self.read(base + (index * RECORD_SIZE) as u32, &mut record.0) {
                    break;
                }
                match Sample::unpack(&record.0) {
                    Some(sample) => history.push(sample),
                    None => break,
                }
            }
        }
    }

    fn write_sector_header(&mut self, sector: usize, seq: u32) -> bool {
        let mut header = SectorHeader([0u8; SECTOR_HEADER]);
        write_u32(&mut header.0, 0, SECTOR_MAGIC);
        write_u32(&mut header.0, 4, seq);
        let crc = crc16_ccitt(&header.0[..12]);
        header.0[12..14].copy_from_slice(&crc.to_le_bytes());
        self.write(sector_address(sector), &header.0)
    }

    /// Append one record. Returns false only if the flash itself reports an
    /// error; a full sector simply advances the ring.
    pub fn append(&mut self, sample: &Sample) -> bool {
        if self.active_seq == 0 {
            if !self.erase(sector_address(0)) || !self.write_sector_header(0, 1) {
                return false;
            }
            self.active_sector = 0;
            self.active_seq = 1;
            self.active_count = 0;
        }

        if self.active_count >= RECORDS_PER_SECTOR {
            let next = (self.active_sector + 1) % JOURNAL_SECTORS;
            let next_seq = self.active_seq.wrapping_add(1);
            if !self.erase(sector_address(next)) {
                return false;
            }
            if !self.write_sector_header(next, next_seq) {
                return false;
            }
            self.active_sector = next;
            self.active_seq = next_seq;
            self.active_count = 0;
        }

        let address = sector_address(self.active_sector)
            + SECTOR_HEADER as u32
            + (self.active_count * RECORD_SIZE) as u32;
        let record = RecordImage(sample.pack());
        if self.write(address, &record.0) {
            self.active_count += 1;
            true
        } else {
            false
        }
    }

    /// Zero means no valid state image was found at boot.
    pub fn state_seq(&self) -> u32 {
        self.state_seq
    }

    /// Monotonic count of appended records. Used to decide when a battery wake
    /// should open the radio without writing anything extra to flash.
    pub fn record_index(&self) -> u32 {
        self.active_seq
            .wrapping_mul(RECORDS_PER_SECTOR as u32)
            .wrapping_add(self.active_count as u32)
    }
}
