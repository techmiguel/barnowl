#!/usr/bin/env python3
"""Save what a barnowl station serves on its local API, for bench reports.

Python 3.8+, standard library only. Read-only: it never POSTs to the station.

One snapshot (now, history and config, plus a CSV of the history):

    python3 tools/api_snapshot.py 192.168.1.50 --out docs/tests/data/2027-01-10

Wait for a battery-mode publish window (the API is up for a few seconds every
few wakes) and take the snapshot as soon as the station answers:

    python3 tools/api_snapshot.py 192.168.1.50 --wait 1200

Poll /api/v1/now every 10 s and keep one JSON line per answer, printing a
short summary (version, readings, battery, power mode, wake counters and the
active alerts with their onset):

    python3 tools/api_snapshot.py 192.168.1.50 --watch 10 --out captures/cold

The Wi-Fi network name in /api/v1/config is replaced with "<redacted>" unless
--keep-ssid is given, so the files can go into the repository as they are.
"""

import argparse
import csv
import datetime as dt
import json
import pathlib
import sys
import time
import urllib.error
import urllib.request

# Bit order of the alert mask in /api/v1/history and in the serial log
# (core/src/alerts.rs): rain = 1, mold = 2, cold = 4, self = 8.
ALERT_BITS = (("rain", 1), ("mold", 2), ("cold", 4), ("self", 8))

# The station lives on the LAN: never route its requests through a proxy taken
# from HTTP_PROXY or the system settings.
OPENER = urllib.request.build_opener(urllib.request.ProxyHandler({}))


def fetch(base, path, timeout):
    with OPENER.open(base + path, timeout=timeout) as response:
        return json.loads(response.read().decode("utf-8"))


def stamp():
    return dt.datetime.now().strftime("%Y%m%d-%H%M%S")


def alert_names(mask):
    return "+".join(name for name, bit in ALERT_BITS if mask & bit) or "-"


def active_alerts(now):
    """Active alert ids with their onset, e.g. "cold@1797182738+self@1797190000"."""
    return "+".join(f"{a['id']}@{a.get('since')}" for a in now.get("alerts", []) if a.get("active")) or "-"


def summary(now):
    sensor = now.get("sensor", {})
    battery = now.get("battery", {})
    power = now.get("power", {})
    # wakes and total_awake_s exist from firmware 0.4.0 on; older firmware prints None.
    return (
        f"v={now.get('version')} t={now.get('now')} synced={now.get('time_synced')} "
        f"ok={sensor.get('ok')} temp={sensor.get('temp_c')} rh={sensor.get('rh_pct')} "
        f"p={sensor.get('pressure_hpa')} batt_mv={battery.get('mv')} pct={battery.get('percent')} "
        f"usb={battery.get('usb')} mode={power.get('mode')} awake_ms={power.get('awake_ms')} "
        f"wakes={power.get('wakes')} total_awake_s={power.get('total_awake_s')} "
        f"alerts={active_alerts(now)}"
    )


def write_json(path, data):
    path.write_text(json.dumps(data, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")


def write_history_csv(path, history):
    fields = ["ts", "iso", "temp_c", "rh_pct", "pressure_hpa", "battery_mv", "alerts", "alert_names", "stale"]
    with path.open("w", newline="", encoding="utf-8") as handle:
        writer = csv.DictWriter(handle, fieldnames=fields)
        writer.writeheader()
        for sample in history.get("samples", []):
            row = {key: sample.get(key) for key in fields}
            row["alert_names"] = alert_names(int(sample.get("alerts") or 0))
            writer.writerow(row)


def snapshot(base, out, hours, timeout, keep_ssid):
    prefix = stamp()
    now = fetch(base, "/api/v1/now", timeout)
    history = fetch(base, f"/api/v1/history?hours={hours}", timeout)
    config = fetch(base, "/api/v1/config", timeout)
    if not keep_ssid and "ssid" in config:
        config["ssid"] = "<redacted>"
    write_json(out / f"{prefix}-now.json", now)
    write_json(out / f"{prefix}-history.json", history)
    write_json(out / f"{prefix}-config.json", config)
    write_history_csv(out / f"{prefix}-history.csv", history)
    samples = history.get("samples", [])
    stale = sum(1 for sample in samples if sample.get("stale"))
    print(summary(now))
    print(f"history: {len(samples)} samples in {hours} h, {stale} stale")
    print(f"saved {prefix}-now.json, -history.json, -history.csv, -config.json in {out}")


def wait_until_up(base, seconds, timeout):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        try:
            with OPENER.open(base + "/healthz", timeout=timeout) as response:
                if response.read().strip() == b"ok":
                    return True
        except (urllib.error.URLError, OSError):
            pass
        time.sleep(1)
    return False


def watch(base, out, period, count, timeout):
    path = out / f"{stamp()}-now.jsonl"
    taken = 0
    print(f"writing {path}; Ctrl+C to stop")
    try:
        while count == 0 or taken < count:
            started = time.monotonic()
            try:
                now = fetch(base, "/api/v1/now", timeout)
            except (urllib.error.URLError, OSError, ValueError) as error:
                print(f"{dt.datetime.now():%H:%M:%S} no answer ({error})")
            else:
                record = {"host_time": dt.datetime.now().isoformat(timespec="seconds"), "now": now}
                with path.open("a", encoding="utf-8") as handle:
                    handle.write(json.dumps(record, ensure_ascii=False) + "\n")
                print(f"{dt.datetime.now():%H:%M:%S} {summary(now)}")
                taken += 1
            time.sleep(max(0.0, period - (time.monotonic() - started)))
    except KeyboardInterrupt:
        pass
    print(f"{taken} answers saved in {path}")


def main():
    parser = argparse.ArgumentParser(description="Save a barnowl station's local API for bench reports.")
    parser.add_argument("host", nargs="?", default="192.168.4.1", help="station IP (default: provisioning AP 192.168.4.1)")
    parser.add_argument("--out", default=None, help="output folder (default: captures/<date>)")
    parser.add_argument("--hours", type=int, default=24, help="history window, 1-24 h (default 24)")
    parser.add_argument("--wait", type=int, default=0, metavar="S", help="retry /healthz for up to S seconds first")
    parser.add_argument("--watch", type=float, default=0, metavar="S", help="poll /api/v1/now every S seconds instead")
    parser.add_argument("--count", type=int, default=0, help="with --watch: stop after N answers (0 = until Ctrl+C)")
    parser.add_argument("--timeout", type=float, default=4.0, help="HTTP timeout in seconds (default 4)")
    parser.add_argument("--keep-ssid", action="store_true", help="do not redact the Wi-Fi name in config")
    args = parser.parse_args()

    host = args.host[len("http://"):] if args.host.startswith("http://") else args.host
    base = "http://" + host.rstrip("/")
    out = pathlib.Path(args.out or f"captures/{dt.date.today().isoformat()}")
    out.mkdir(parents=True, exist_ok=True)

    if args.wait and not wait_until_up(base, args.wait, args.timeout):
        print(f"{base} did not answer within {args.wait} s", file=sys.stderr)
        return 1
    if args.watch:
        watch(base, out, args.watch, args.count, args.timeout)
        return 0
    try:
        snapshot(base, out, max(1, min(24, args.hours)), args.timeout, args.keep_ssid)
    except (urllib.error.URLError, OSError, ValueError) as error:
        print(f"{base}: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
