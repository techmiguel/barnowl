#!/usr/bin/env python3
"""Log /api/v1/now from a barnowl station to a CSV file.

The station is only reachable while it is awake. In battery mode it joins the
Wi-Fi on every `publish_every`-th wake (3 by default, so every 15 min at the
300 s default interval) and answers HTTP for about 8 s before going back to
deep sleep. Polling once an hour would almost always land on a sleeping
station, so this script polls every few seconds and writes one row each time
the station publishes a new reading. `--every` thins the rows (for example
`--every 3600` keeps at most one row per hour); in bench mode the station is
always up and refreshes every 5 s, so `--every` is what keeps the file small.

The script never stops on network errors: a sleeping station, a dropped
Wi-Fi, a timeout or a malformed answer are counted and logged to stderr, and
polling goes on. Each row is flushed to disk as it is written, so the CSV is
usable if the laptop or the script dies mid-test.

Standard library only (Python 3.8+).

    python3 tools/barnowl_log.py 192.168.1.50 --out bench/barnowl-72h.csv
"""

from __future__ import annotations

import argparse
import csv
import json
import os
import socket
import sys
import time
import urllib.error
import urllib.request
from datetime import datetime, timezone
from typing import Any, Callable, Dict, List, Optional

FIELDS: List[str] = [
    "host_utc",
    "host_epoch",
    "station_now",
    "time_synced",
    "version",
    "battery_present",
    "battery_mv",
    "battery_percent",
    "battery_days_left",
    "usb",
    "power_mode",
    "interval_s",
    "awake_ms",
    "awake_ms_avg",
    "wakes",
    "total_awake_s",
    "autonomy_days",
    "sensor_ok",
    "temp_c",
    "rh_pct",
    "pressure_hpa",
    "alerts_active",
    "network_state",
    "ip",
]

CONFIG_FIELDS = (
    "interval_s",
    "publish_every",
    "power_override",
    "capacity_mah",
    "sleep_current_ua",
    "awake_current_ma",
)


class FetchError(Exception):
    """The station did not answer with usable JSON. Never fatal."""


def base_url(host: str) -> str:
    host = host.strip().rstrip("/")
    if not host.startswith(("http://", "https://")):
        host = "http://" + host
    return host


def fetch_json(url: str, timeout: float) -> Dict[str, Any]:
    request = urllib.request.Request(url, headers={"Connection": "close"})
    try:
        with urllib.request.urlopen(request, timeout=timeout) as response:
            body = response.read()
    except urllib.error.HTTPError as error:
        # 503 "starting" is what the firmware answers before its first state.
        raise FetchError(f"HTTP {error.code}") from error
    except (urllib.error.URLError, socket.timeout, TimeoutError, OSError) as error:
        reason = getattr(error, "reason", error)
        raise FetchError(f"unreachable ({reason})") from error
    try:
        data = json.loads(body.decode("utf-8"))
    except (UnicodeDecodeError, json.JSONDecodeError) as error:
        raise FetchError(f"bad JSON ({error})") from error
    if not isinstance(data, dict):
        raise FetchError("bad JSON (not an object)")
    return data


def _get(data: Dict[str, Any], *path: str) -> Any:
    node: Any = data
    for key in path:
        if not isinstance(node, dict):
            return None
        node = node.get(key)
    return node


def _cell(value: Any) -> str:
    if value is None:
        return ""
    if isinstance(value, bool):
        return "true" if value else "false"
    return str(value)


def row_from_now(data: Dict[str, Any], host_epoch: float) -> Dict[str, str]:
    """Flatten one /api/v1/now answer into a CSV row (empty cell = null)."""
    alerts = data.get("alerts")
    active = []
    if isinstance(alerts, list):
        active = [
            str(alert.get("id"))
            for alert in alerts
            if isinstance(alert, dict) and alert.get("active") is True
        ]
    host_utc = datetime.fromtimestamp(host_epoch, tz=timezone.utc)
    values = {
        "host_utc": host_utc.strftime("%Y-%m-%dT%H:%M:%SZ"),
        "host_epoch": int(host_epoch),
        "station_now": data.get("now"),
        "time_synced": data.get("time_synced"),
        "version": data.get("version"),
        "battery_present": _get(data, "battery", "present"),
        "battery_mv": _get(data, "battery", "mv"),
        "battery_percent": _get(data, "battery", "percent"),
        "battery_days_left": _get(data, "battery", "days_left"),
        "usb": _get(data, "battery", "usb"),
        "power_mode": _get(data, "power", "mode"),
        "interval_s": _get(data, "power", "interval_s"),
        "awake_ms": _get(data, "power", "awake_ms"),
        # Firmware newer than 0.3.1; empty cells on older firmware.
        "awake_ms_avg": _get(data, "power", "awake_ms_avg"),
        "wakes": _get(data, "power", "wakes"),
        "total_awake_s": _get(data, "power", "total_awake_s"),
        "autonomy_days": _get(data, "power", "autonomy_days"),
        "sensor_ok": _get(data, "sensor", "ok"),
        "temp_c": _get(data, "sensor", "temp_c"),
        "rh_pct": _get(data, "sensor", "rh_pct"),
        "pressure_hpa": _get(data, "sensor", "pressure_hpa"),
        "alerts_active": "+".join(active),
        "network_state": _get(data, "network", "state"),
        "ip": _get(data, "network", "ip"),
    }
    return {key: _cell(values[key]) for key in FIELDS}


def open_csv(path: str):
    """Open the CSV for appending; write the header only for a new file.

    An existing file with a different header is refused rather than mixed.
    """
    directory = os.path.dirname(os.path.abspath(path))
    os.makedirs(directory, exist_ok=True)
    exists = os.path.exists(path) and os.path.getsize(path) > 0
    if exists:
        with open(path, newline="", encoding="utf-8") as handle:
            header = next(csv.reader(handle), [])
        if header != FIELDS:
            raise SystemExit(
                f"{path} has a different header; use another --out file"
            )
    handle = open(path, "a", newline="", encoding="utf-8")
    writer = csv.DictWriter(handle, fieldnames=FIELDS)
    if not exists:
        writer.writeheader()
        handle.flush()
    return handle, writer


def save_config(url: str, out_path: str, timeout: float) -> bool:
    """Save /api/v1/config next to the CSV (`<out>.config.json`)."""
    try:
        config = fetch_json(url + "/api/v1/config", timeout)
    except FetchError:
        return False
    kept = {key: config.get(key) for key in CONFIG_FIELDS if key in config}
    kept["saved_utc"] = datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    with open(out_path + ".config.json", "w", encoding="utf-8") as handle:
        json.dump(kept, handle, indent=2)
        handle.write("\n")
    return True


def log(message: str) -> None:
    stamp = datetime.now(timezone.utc).strftime("%Y-%m-%d %H:%M:%SZ")
    print(f"[{stamp}] {message}", file=sys.stderr, flush=True)


def run(
    host: str,
    out: str,
    poll_s: float = 2.0,
    every_s: float = 60.0,
    timeout_s: float = 2.0,
    duration_s: Optional[float] = None,
    max_rows: Optional[int] = None,
    quiet_after_s: float = 1800.0,
    clock: Callable[[], float] = time.time,
    sleep: Callable[[float], None] = time.sleep,
) -> int:
    """Poll until interrupted, `duration_s` elapses or `max_rows` are written.

    Returns the number of rows written in this run.
    """
    url = base_url(host)
    handle, writer = open_csv(out)
    started = clock()
    last_contact = started
    last_station_now: Optional[Any] = None
    last_row_at: Optional[float] = None
    rows = 0
    misses = 0
    warned_quiet = False
    config_saved = False
    log(f"polling {url}/api/v1/now every {poll_s:g} s, writing {out}")
    try:
        while True:
            now = clock()
            if duration_s is not None and now - started >= duration_s:
                break
            if max_rows is not None and rows >= max_rows:
                break
            try:
                data = fetch_json(url + "/api/v1/now", timeout_s)
            except FetchError as error:
                misses += 1
                if misses == 1 or misses % 300 == 0:
                    log(f"no answer ({error}); {misses} misses so far, still polling")
                silent = now - last_contact
                if silent >= quiet_after_s and not warned_quiet:
                    log(f"no answer for {silent / 60:.0f} min: check the station and the Wi-Fi")
                    warned_quiet = True
            else:
                last_contact = now
                warned_quiet = False
                station_now = data.get("now")
                fresh = station_now != last_station_now
                due = last_row_at is None or now - last_row_at >= every_s
                if fresh and due:
                    row = row_from_now(data, now)
                    writer.writerow(row)
                    handle.flush()
                    os.fsync(handle.fileno())
                    rows += 1
                    last_row_at = now
                    last_station_now = station_now
                    log(
                        "row {}: {} mV, {} %, mode {}, awake {} ms".format(
                            rows,
                            row["battery_mv"] or "-",
                            row["battery_percent"] or "-",
                            row["power_mode"] or "-",
                            row["awake_ms"] or "-",
                        )
                    )
                    if not config_saved:
                        config_saved = save_config(url, out, timeout_s)
            # Keep the poll period steady even when a poll itself timed out.
            sleep(max(0.0, poll_s - (clock() - now)))
    except KeyboardInterrupt:
        log("stopped by user")
    finally:
        handle.close()
    log(f"{rows} rows written, {misses} polls without answer")
    return rows


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Log a barnowl station's /api/v1/now to CSV, surviving sleep and network cuts.",
    )
    parser.add_argument("host", help="station address, e.g. 192.168.1.50")
    parser.add_argument("--out", default="barnowl-log.csv", help="CSV file (appended if it exists)")
    parser.add_argument(
        "--poll",
        type=float,
        default=2.0,
        help="seconds between polls (default 2; the station answers ~8 s per publishing wake)",
    )
    parser.add_argument(
        "--every",
        type=float,
        default=60.0,
        help="minimum seconds between rows (default 60; 3600 for one row per hour)",
    )
    parser.add_argument("--timeout", type=float, default=2.0, help="HTTP timeout in seconds")
    parser.add_argument("--duration", type=float, help="stop after this many seconds")
    parser.add_argument("--max-rows", type=int, help="stop after this many rows")
    args = parser.parse_args(argv)
    if args.poll <= 0 or args.timeout <= 0 or args.every < 0:
        parser.error("--poll and --timeout must be > 0, --every >= 0")
    run(
        args.host,
        args.out,
        poll_s=args.poll,
        every_s=args.every,
        timeout_s=args.timeout,
        duration_s=args.duration,
        max_rows=args.max_rows,
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
