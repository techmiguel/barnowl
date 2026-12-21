#!/usr/bin/env python3
"""Decode the station's flash journal from a dump taken over USB.

The station appends one 20-byte record per wake to the `storage` partition
(src/storage.rs), about ten days at the default interval. This reads a copy of
that partition, so a battery run needs no computer on the station's network:

    espflash read-flash 0x3F0000 0x10000 storage.bin
    python3 tools/journal_dump.py storage.bin --out journal.csv

Python 3.8+, standard library only. Records with a bad CRC (a write torn by a
power cut) end their sector, exactly as the firmware reads them. A full 4 MiB
flash dump is accepted too. The Wi-Fi name and password stored next to the
statistics are never printed or written.
"""

import argparse
import csv
import datetime as dt
import struct
import sys

STORAGE_SIZE = 0x10000
SECTOR_SIZE = 4096
JOURNAL_OFFSET = 0x2000  # after state A and state B
JOURNAL_SECTORS = 14
SECTOR_HEADER = 16
RECORD_SIZE = 20
RECORDS_PER_SECTOR = (SECTOR_SIZE - SECTOR_HEADER) // RECORD_SIZE
SECTOR_MAGIC = 0x424E4A31  # "BNJ1"
STATE_MAGIC = 0x424E5331  # "BNS1"
STATE_PAYLOAD = 16
CONFIG_LEN = 160
STATS_MAGICS = (0x53544132, 0x53544131)  # "STA2", "STA1"

# core/src/sample.rs
FLAG_SENSOR_OK, FLAG_BATTERY, FLAG_SYNCED, FLAG_USB, FLAG_PUBLISHED = 1, 2, 4, 8, 1 << 12
MODES = ("normal", "eco", "survival")
ALERTS = (("rain", 1), ("mold", 2), ("cold", 4), ("self", 8))

FIELDS = [
    "ts", "iso", "temp_c", "rh_pct", "pressure_hpa", "battery_mv", "sensor_ok", "battery_present",
    "usb", "time_synced", "mode", "alerts", "published",
]


def crc16_ccitt(data):
    crc = 0xFFFF
    for byte in data:
        crc ^= byte << 8
        for _ in range(8):
            crc = ((crc << 1) ^ 0x1021) & 0xFFFF if crc & 0x8000 else (crc << 1) & 0xFFFF
    return crc


def storage_of(dump):
    if len(dump) == 0x400000:
        return dump[-STORAGE_SIZE:]
    if len(dump) != STORAGE_SIZE:
        raise ValueError(f"expected a 64 KiB storage dump (or 4 MiB flash), got {len(dump)} bytes")
    return dump


def records(storage):
    """Records oldest first, ordered by sector sequence as load_history does."""
    sectors = []
    for index in range(JOURNAL_SECTORS):
        base = JOURNAL_OFFSET + index * SECTOR_SIZE
        header = storage[base:base + SECTOR_HEADER]
        magic, seq = struct.unpack_from("<II", header)
        if magic != SECTOR_MAGIC or struct.unpack_from("<H", header, 12)[0] != crc16_ccitt(header[:12]):
            continue
        sectors.append((seq, base))
    for _, base in sorted(sectors):
        for slot in range(RECORDS_PER_SECTOR):
            raw = storage[base + SECTOR_HEADER + slot * RECORD_SIZE:][:RECORD_SIZE]
            if struct.unpack_from("<H", raw, 18)[0] != crc16_ccitt(raw[:18]):
                break
            yield struct.unpack_from("<IhHIHH", raw)


def row(record):
    ts, temp, rh, press, mv, flags = record
    ok = bool(flags & FLAG_SENSOR_OK)
    mode = (flags >> 4) & 3
    alerts = (flags >> 8) & 0xF
    return {
        "ts": ts,
        "iso": dt.datetime.fromtimestamp(ts, dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ") if ts else "",
        "temp_c": f"{temp / 100:.2f}" if ok else "",
        "rh_pct": f"{rh / 100:.2f}" if ok else "",
        "pressure_hpa": f"{press / 100:.2f}" if ok else "",
        "battery_mv": mv,
        "sensor_ok": int(ok),
        "battery_present": int(bool(flags & FLAG_BATTERY)),
        "usb": int(bool(flags & FLAG_USB)),
        "time_synced": int(bool(flags & FLAG_SYNCED)),
        "mode": MODES[mode] if mode < len(MODES) else mode,
        "alerts": "+".join(name for name, bit in ALERTS if alerts & bit) or "-",
        "published": int(bool(flags & FLAG_PUBLISHED)),
    }


def statistics(storage):
    """Counters of the newest valid state copy, or None."""
    best = None
    for base in (0, SECTOR_SIZE):
        image = storage[base:base + STATE_PAYLOAD + CONFIG_LEN + 32]
        magic, seq = struct.unpack_from("<II", image)
        if magic != STATE_MAGIC or struct.unpack_from("<H", image, 8)[0] != crc16_ccitt(image[STATE_PAYLOAD:]):
            continue
        stats = image[STATE_PAYLOAD + CONFIG_LEN:]
        if struct.unpack_from("<I", stats)[0] not in STATS_MAGICS:
            continue
        boot_count, awake_ms_ema, total_awake_s, last_sync_ts = struct.unpack_from("<IIII", stats, 4)
        if best is None or seq > best[0]:
            best = (seq, {"wakes": boot_count, "awake_ms_avg": awake_ms_ema,
                          "total_awake_s": total_awake_s, "last_sync_ts": last_sync_ts})
    return best and best[1]


def main(argv=None):
    parser = argparse.ArgumentParser(description="Decode a barnowl storage dump into a CSV, one row per wake.")
    parser.add_argument("dump", help="file written by: espflash read-flash 0x3F0000 0x10000 <file>")
    parser.add_argument("--out", default="journal.csv", help="CSV file (overwritten)")
    args = parser.parse_args(argv)
    with open(args.dump, "rb") as handle:
        storage = storage_of(handle.read())
    rows = [row(record) for record in records(storage)]
    with open(args.out, "w", newline="", encoding="utf-8") as handle:
        writer = csv.DictWriter(handle, fieldnames=FIELDS)
        writer.writeheader()
        writer.writerows(rows)
    dated = [r for r in rows if r["ts"]]
    span = f"{dated[0]['iso']} to {dated[-1]['iso']}" if dated else "no timed records"
    print(f"{len(rows)} records, {span}; saved {args.out}")
    stats = statistics(storage)
    print("statistics (hourly copy): " + (", ".join(f"{k}={v}" for k, v in stats.items()) if stats else "none"))
    return 0


if __name__ == "__main__":
    sys.exit(main())
