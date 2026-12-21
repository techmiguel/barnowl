#!/usr/bin/env python3
"""Tests for the bench tools (barnowl_log.py, barnowl_autonomy.py, api_snapshot.py,
journal_dump.py).

The fake station answers /api/v1/now with the same JSON shape that
src/net.rs builds, and can be told to sleep (503, timeout, garbage) so the
logger's error handling is exercised without hardware.

    python3 -m unittest discover -s tools -p "test_*.py"
"""

from __future__ import annotations

import csv
import json
import os
import socket
import sys
import tempfile
import threading
import time
import unittest
from argparse import Namespace
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import api_snapshot as snapshot  # noqa: E402
import barnowl_autonomy as autonomy  # noqa: E402
import barnowl_log as logger  # noqa: E402
import journal_dump  # noqa: E402


def now_json(now: int, mv: int, percent: int, mode: str = "normal", awake_ms: int = 3100) -> str:
    """Same keys, order and null handling as net::now_json."""
    return json.dumps(
        {
            "station": "barnowl",
            "version": "0.4.0",
            "now": now,
            "time_synced": True,
            "sensor": {
                "ok": True,
                "temp_c": 21.43,
                "rh_pct": 48.2,
                "pressure_hpa": 1013.27,
                "error": {"temp_c": 0.3, "rh_pct": 2.0, "pressure_hpa": 1.0},
            },
            "battery": {"present": True, "mv": mv, "percent": percent, "days_left": 3.21, "usb": False},
            "trends": {"temp": "stable", "rh": "rising", "pressure": "falling"},
            "alerts": [
                {"id": "rain", "name": "lluvia", "active": True, "since": now - 600, "condition": "x"},
                {"id": "mold", "name": "moho", "active": False, "since": 0, "condition": "x"},
                {"id": "cold", "name": "frio", "active": False, "since": 0, "condition": "x"},
                {"id": "self", "name": "estado", "active": True, "since": now - 60, "condition": "x"},
            ],
            "power": {
                "mode": mode,
                "interval_s": 300,
                "awake_ms": awake_ms,
                "awake_ms_avg": awake_ms + 2000,
                "wakes": now // 300,
                "total_awake_s": now // 100,
                "autonomy_days": 3.21,
            },
            "network": {"state": "online", "ip": "192.168.1.50"},
        },
        separators=(",", ":"),
    )


CONFIG_JSON = json.dumps(
    {
        "interval_s": 300,
        "publish_every": 3,
        "tz_offset_min": -240,
        "power_override": 0,
        "capacity_mah": 2000,
        "sleep_current_ua": 20000,
        "awake_current_ma": 90,
        "ssid": "casa",
        "thresholds": {"rain_drop_hpa": 1.5, "mold_rh": 70, "cold_c": 3.0, "low_battery_pct": 15},
    }
)


class FakeStation:
    """Serves a script of behaviours, one per /api/v1/now request."""

    def __init__(self, script):
        self.script = list(script)
        self.requests = 0
        station = self

        class Handler(BaseHTTPRequestHandler):
            def log_message(self, *args):  # keep test output clean
                pass

            def do_GET(self):
                if self.path == "/api/v1/config":
                    return self._send(200, CONFIG_JSON)
                if self.path != "/api/v1/now":
                    return self._send(404, "not found")
                station.requests += 1
                step = station.script.pop(0) if station.script else ("503", None)
                kind, body = step
                if kind == "ok":
                    self._send(200, body)
                elif kind == "503":
                    self._send(503, "starting")
                elif kind == "garbage":
                    self._send(200, '{"station":"barnowl","now":')
                elif kind == "slow":
                    time.sleep(0.6)
                    try:
                        self._send(200, body or "{}")
                    except (BrokenPipeError, ConnectionResetError):
                        pass  # the logger gave up first, as it should
                elif kind == "drop":
                    self.connection.shutdown(socket.SHUT_RDWR)

            def _send(self, status, body):
                data = body.encode()
                self.send_response(status)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(data)))
                self.end_headers()
                self.wfile.write(data)

        self.server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.port = self.server.server_address[1]
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)

    def __enter__(self):
        self.thread.start()
        return self

    def __exit__(self, *exc):
        self.server.shutdown()
        self.server.server_close()


def free_port() -> int:
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


def read_csv(path):
    with open(path, newline="", encoding="utf-8") as handle:
        return list(csv.DictReader(handle))


class LoggerTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.out = os.path.join(self.tmp.name, "sub", "log.csv")

    def tearDown(self):
        self.tmp.cleanup()

    def test_survives_sleep_errors_and_dedupes(self):
        script = [
            ("503", None),
            ("garbage", None),
            ("slow", now_json(999, 1, 1)),
            ("drop", None),
            ("ok", now_json(1000, 4100, 95)),
            ("ok", now_json(1000, 4100, 95)),  # same reading inside one HTTP window
            ("503", None),
            ("ok", now_json(1900, 4080, 94, awake_ms=2950)),
        ]
        with FakeStation(script) as station:
            rows = logger.run(
                f"127.0.0.1:{station.port}",
                self.out,
                poll_s=0.01,
                every_s=0,
                timeout_s=0.3,
                max_rows=2,
                duration_s=10,
            )
        self.assertEqual(rows, 2)
        data = read_csv(self.out)
        self.assertEqual([row["station_now"] for row in data], ["1000", "1900"])
        first = data[0]
        self.assertEqual(first["battery_mv"], "4100")
        self.assertEqual(first["battery_percent"], "95")
        self.assertEqual(first["usb"], "false")
        self.assertEqual(first["power_mode"], "normal")
        self.assertEqual(first["interval_s"], "300")
        self.assertEqual(first["awake_ms"], "3100")
        self.assertEqual(first["autonomy_days"], "3.21")
        self.assertEqual(first["alerts_active"], "rain+self")
        self.assertEqual(first["version"], "0.4.0")
        with open(self.out + ".config.json", encoding="utf-8") as handle:
            config = json.load(handle)
        self.assertEqual(config["publish_every"], 3)
        self.assertEqual(config["sleep_current_ua"], 20000)
        self.assertNotIn("ssid", config)

    def test_unreachable_station_does_not_stop_the_logger(self):
        port = free_port()  # nothing listens here: connection refused
        rows = logger.run(f"127.0.0.1:{port}", self.out, poll_s=0.01, timeout_s=0.2, duration_s=0.3)
        self.assertEqual(rows, 0)
        self.assertEqual(read_csv(self.out), [])  # header only

    def test_every_thins_rows_and_append_keeps_one_header(self):
        script = [("ok", now_json(1000 + 5 * i, 4100, 95)) for i in range(20)]
        with FakeStation(script) as station:
            logger.run(f"127.0.0.1:{station.port}", self.out, poll_s=0.01, every_s=3600, duration_s=0.3)
        with FakeStation([("ok", now_json(5000, 4000, 90))]) as station:
            logger.run(f"127.0.0.1:{station.port}", self.out, poll_s=0.01, every_s=0, max_rows=1, duration_s=5)
        data = read_csv(self.out)
        self.assertEqual([row["station_now"] for row in data], ["1000", "5000"])

    def test_refuses_a_foreign_csv(self):
        os.makedirs(os.path.dirname(self.out))
        with open(self.out, "w", encoding="utf-8") as handle:
            handle.write("a,b\n1,2\n")
        with self.assertRaises(SystemExit):
            logger.run("127.0.0.1:1", self.out, duration_s=0)

    def test_null_fields_become_empty_cells(self):
        data = json.loads(now_json(1000, 4100, 95))
        data["battery"] = {"present": False, "mv": None, "percent": None, "days_left": None, "usb": True}
        data["power"]["autonomy_days"] = None
        row = logger.row_from_now(data, 0)
        self.assertEqual(row["battery_mv"], "")
        self.assertEqual(row["battery_percent"], "")
        self.assertEqual(row["autonomy_days"], "")
        self.assertEqual(row["usb"], "true")


def args(**overrides):
    values = dict(
        capacity_mah=None,
        publish_every=None,
        sleep_ua=None,
        awake_ma=None,
        wake_ms=None,
        quiet_ma=None,
        quiet_ms=None,
    )
    values.update(overrides)
    return Namespace(**values)


def synthetic_rows(hours: int, pct_per_hour: float, start_pct: float = 100.0, mode: str = "normal"):
    rows = []
    for hour in range(hours + 1):
        pct = start_pct - pct_per_hour * hour
        rows.append(
            autonomy.Row(
                t=1_800_000_000 + hour * 3600,
                mv=int(4200 - 10 * hour),
                percent=round(pct),
                usb=False,
                present=True,
                mode=mode,
                interval_s=300,
                awake_ms=3000,
                autonomy_days=3.0 * pct / 100.0,
            )
        )
    return rows


class AutonomyTests(unittest.TestCase):
    settings = autonomy.Settings(capacity_mah=2000, publish_every=3, fw_awake_ma=90, fw_sleep_ua=20000)

    def test_firmware_formula_matches_core(self):
        # Same case as core::battery::duty_cycle_current_is_between_the_two_extremes.
        current = autonomy.firmware_current_ma(300, 3000, 90.0, 50.0)
        self.assertAlmostEqual(current, 0.9495, places=3)
        # 2000 mAh at 10 mA = 200 h = 8.33 days.
        self.assertAlmostEqual(autonomy.days_from_full(2000, 10.0), 8.333, places=2)

    def test_cycle_model_splits_radio_and_quiet_wakes(self):
        # One 11 s radio wake at 100 mA + two 1 s quiet wakes at 40 mA per 900 s,
        # 20 mA asleep the rest.
        current = autonomy.cycle_current_ma(300, 3, 20000, 100, 11000, 40, 1000)
        expected = (100 * 11000 + 2 * 40 * 1000 + 20 * (900000 - 13000)) / 900000
        self.assertAlmostEqual(current, expected, places=6)

    def test_devkit_drain_is_recovered_from_the_cell(self):
        # 20 mA from 2000 mAh is 1 %/h: 72 h drop 72 %, about 4.2 days from full.
        rows = synthetic_rows(72, 1.0)
        result = autonomy.analyse(rows, self.settings, args(sleep_ua=20000, awake_ma=90))
        self.assertAlmostEqual(result["pct_per_hour"], 1.0, places=2)
        self.assertAlmostEqual(result["cell_ma"], 20.0, places=1)
        self.assertAlmostEqual(result["cell_days"], 4.17, places=1)
        self.assertAlmostEqual(result["station_days"], 3.0, places=2)
        fw = autonomy.firmware_current_ma(300, 3000, 90, 20000)
        self.assertAlmostEqual(result["firmware_ma"], fw, places=6)
        self.assertIsNotNone(result["measured_model_ma"])
        self.assertTrue(any("8000 ms HTTP window" in note for note in result["notes"]))
        self.assertFalse(any("not meaningful" in note for note in result["notes"]))

    def test_small_drop_is_flagged(self):
        rows = synthetic_rows(72, 0.05)  # low-power board: 3.6 % in 72 h
        result = autonomy.analyse(rows, self.settings, args())
        self.assertTrue(any("not meaningful" in note for note in result["notes"]))
        self.assertTrue(any("currents not measured" in note for note in result["notes"]))

    def test_usb_rows_are_ignored_and_short_logs_flagged(self):
        rows = synthetic_rows(3, 1.0)
        rows.append(autonomy.Row(rows[-1].t + 60, None, None, True, False, "normal", 300, 3000, None))
        result = autonomy.analyse(rows, self.settings, args())
        self.assertEqual(result["cell_rows"], 4)
        self.assertTrue(any("USB" in note for note in result["notes"]))
        self.assertTrue(any("72 h" in note for note in result["notes"]))

    def test_station_counters_give_the_real_duty_cycle(self):
        rows = synthetic_rows(72, 1.0)
        # 12 wakes an hour; 18 s awake an hour (1.5 s per wake on average).
        for hour, row in enumerate(rows):
            row.wakes = 500 + 12 * hour
            row.total_awake_s = 9000 + 18 * hour
        result = autonomy.analyse(rows, self.settings, args(sleep_ua=20000, awake_ma=90))
        self.assertEqual(result["station_wakes"], 12 * 72)
        self.assertAlmostEqual(result["station_mean_wake_ms"], 1500.0, places=3)
        self.assertAlmostEqual(result["station_duty_pct"], 0.5, places=3)
        # The measured-input model uses that mean wake for every wake.
        expected = autonomy.cycle_current_ma(300, 3, 20000, 90, 1500, 90, 1500)
        self.assertAlmostEqual(result["measured_model_ma"], expected, places=6)
        self.assertFalse(any("8000 ms HTTP window" in note for note in result["notes"]))
        text = autonomy.report(result, self.settings)
        self.assertIn("station counters: 864 wakes", text)

    def test_counters_that_go_backwards_are_ignored(self):
        rows = synthetic_rows(4, 1.0)
        for hour, row in enumerate(rows):
            row.wakes = 100 - hour
            row.total_awake_s = 50
        result = autonomy.analyse(rows, self.settings, args())
        self.assertNotIn("station_wakes", result)
        self.assertTrue(any("did not grow" in note for note in result["notes"]))

    def test_end_to_end_from_logger_csv(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = os.path.join(tmp, "log.csv")
            script = [("ok", now_json(1000 + 900 * i, 4100 - 5 * i, 95 - i)) for i in range(4)]
            with FakeStation(script) as station:
                logger.run(f"127.0.0.1:{station.port}", out, poll_s=0.01, every_s=0, max_rows=4, duration_s=5)
            rows = autonomy.load_rows(out)
            self.assertEqual(len(rows), 4)
            self.assertEqual(rows[-1].wakes, (1000 + 900 * 3) // 300)
            self.assertEqual(rows[-1].total_awake_s, (1000 + 900 * 3) // 100)
            settings = autonomy.load_settings(out + ".config.json", args())
            self.assertEqual(settings.publish_every, 3)
            self.assertEqual(settings.fw_sleep_ua, 20000)
            # Host timestamps are milliseconds apart here, so only check it runs.
            text = autonomy.report(autonomy.analyse(rows, settings, args()), settings)
            self.assertIn("firmware model", text)


class SnapshotSummaryTests(unittest.TestCase):
    def test_summary_shows_version_counters_and_onsets(self):
        line = snapshot.summary(json.loads(now_json(10_000, 3900, 80)))
        self.assertIn("v=0.4.0", line)
        self.assertIn(f"wakes={10_000 // 300} total_awake_s={10_000 // 100}", line)
        self.assertIn(f"alerts=rain@{10_000 - 600}+self@{10_000 - 60}", line)

    def test_summary_of_older_firmware_without_counters(self):
        now = json.loads(now_json(10_000, 3900, 80))
        for key in ("wakes", "total_awake_s", "awake_ms_avg"):
            del now["power"][key]
        for alert in now["alerts"]:
            alert["active"] = False
        line = snapshot.summary(now)
        self.assertIn("wakes=None total_awake_s=None", line)
        self.assertTrue(line.endswith("alerts=-"))


class JournalDumpTests(unittest.TestCase):
    """A storage image built the way src/storage.rs writes it."""

    @staticmethod
    def record(ts, mv, flags):
        import struct
        raw = struct.pack("<IhHIHHH", ts, 2143, 4820, 101327, mv, flags, 0)
        return raw + struct.pack("<H", journal_dump.crc16_ccitt(raw))

    def image(self):
        import struct
        crc = journal_dump.crc16_ccitt
        storage = bytearray(b"\xff" * journal_dump.STORAGE_SIZE)

        def sector(index, seq, recs):
            base = journal_dump.JOURNAL_OFFSET + index * journal_dump.SECTOR_SIZE
            header = struct.pack("<II4x", journal_dump.SECTOR_MAGIC, seq)
            storage[base:base + 14] = header + struct.pack("<H", crc(header))
            for slot, raw in enumerate(recs):
                start = base + journal_dump.SECTOR_HEADER + slot * journal_dump.RECORD_SIZE
                storage[start:start + journal_dump.RECORD_SIZE] = raw

        # The newer sector sits first in flash; a torn record ends the older one.
        sector(0, 8, [self.record(3000, 3950, 0x1003 | 0x10 | 0x800)])
        sector(5, 7, [self.record(1000, 4100, 0x0007), self.record(2000, 4000, 0x0002), b"\x00" * 20,
                      self.record(9999, 1, 1)])
        stats = struct.pack("<IIIIIIBxH", 0x53544132, 42, 3500, 120, 2900, 0, 0, 0)
        stats += struct.pack("<H", crc(stats)) + bytes(2)
        for base, seq, boots in ((0, 4, 40), (journal_dump.SECTOR_SIZE, 5, 42)):
            payload = bytes(journal_dump.CONFIG_LEN) + stats.replace(struct.pack("<I", 42), struct.pack("<I", boots), 1)
            head = struct.pack("<II", journal_dump.STATE_MAGIC, seq) + struct.pack("<H", crc(payload)) + bytes(6)
            storage[base:base + len(head + payload)] = head + payload
        return bytes(storage)

    def test_records_follow_the_sector_sequence_and_stop_at_a_torn_write(self):
        rows = [journal_dump.row(r) for r in journal_dump.records(self.image())]
        self.assertEqual([r["ts"] for r in rows], [1000, 2000, 3000])
        self.assertEqual(rows[0]["temp_c"], "21.43")
        self.assertEqual(rows[1]["temp_c"], "")  # sensor flag clear
        self.assertEqual(rows[2]["mode"], "eco")
        self.assertEqual(rows[2]["alerts"], "self")
        self.assertEqual(rows[2]["published"], 1)
        self.assertEqual(rows[0]["time_synced"], 1)

    def test_newest_state_copy_and_full_flash_dump(self):
        stats = journal_dump.statistics(self.image())
        self.assertEqual(stats["wakes"], 42)
        self.assertEqual(stats["total_awake_s"], 120)
        full = bytes(0x400000 - journal_dump.STORAGE_SIZE) + self.image()
        self.assertEqual(journal_dump.storage_of(full), self.image())
        with self.assertRaises(ValueError):
            journal_dump.storage_of(b"short")


if __name__ == "__main__":
    unittest.main()
