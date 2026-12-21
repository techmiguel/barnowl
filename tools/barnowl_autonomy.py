#!/usr/bin/env python3
"""Compare the battery autonomy measured by barnowl_log.py with the model.

Three numbers are put side by side, all as "days from a full cell":

1. Firmware model: the README section 7 formula with the currents stored in
   the station's Config (`awake_current_ma`, `sleep_current_ua`) and the
   `awake_ms` that the API reported. The station itself uses a moving average
   of whole wakes (HTTP window and quiet wakes included), so its own
   `autonomy_days` is printed alongside and can differ.
2. Measured-input model: the same duty cycle with currents and wake times
   measured by hand (multimeter or INA219). Publishing wakes (radio on) and
   quiet wakes (no radio) are kept apart, because the firmware only opens the
   Wi-Fi every `publish_every`-th wake.
3. Measured from the cell: the drop in state of charge over the log, turned
   into an average current with the rated capacity.

The state of charge comes from the firmware's Li-ion curve (declared +/-10 %),
so a short log with a small drop says little; the script says so instead of
printing a confident number. Standard library only (Python 3.8+).

    python3 tools/barnowl_autonomy.py bench/barnowl-72h.csv \\
        --sleep-ua 20500 --awake-ma 95 --wake-ms 11800 --quiet-ma 45 --quiet-ms 900
"""

from __future__ import annotations

import argparse
import csv
import json
import os
import statistics
import sys
from dataclasses import dataclass
from typing import Dict, List, Optional, Sequence, Tuple

# Mirrors core/src/battery.rs: interval x1/x2/x4 and publish every 1/2/4
# times the configured `publish_every`, depending on the power mode.
MODE_FACTOR = {"normal": 1, "eco": 2, "survival": 4}

# net::serve keeps the HTTP server up for 8 s after the measurement on each
# publishing wake. The API's awake_ms is taken before that window.
HTTP_WINDOW_MS = 8000

DEFAULT_CAPACITY_MAH = 2000
DEFAULT_PUBLISH_EVERY = 3
DEFAULT_AWAKE_MA = 90.0
DEFAULT_SLEEP_UA = 20000.0

# Below this drop the Li-ion curve error dominates the measurement.
MIN_MEANINGFUL_DROP_PCT = 10.0


@dataclass
class Row:
    t: float  # host epoch, seconds
    mv: Optional[int]
    percent: Optional[float]
    usb: bool
    present: bool
    mode: str
    interval_s: Optional[int]
    awake_ms: Optional[int]
    autonomy_days: Optional[float]
    # Station counters (firmware newer than 0.3.1): wakes since the statistics
    # were created and the seconds spent awake in them, HTTP window included.
    wakes: Optional[int] = None
    total_awake_s: Optional[int] = None


@dataclass
class Settings:
    capacity_mah: float
    publish_every: int
    fw_awake_ma: float
    fw_sleep_ua: float


def _int(text: str) -> Optional[int]:
    try:
        return int(float(text)) if text not in ("", None) else None
    except ValueError:
        return None


def _float(text: str) -> Optional[float]:
    try:
        return float(text) if text not in ("", None) else None
    except ValueError:
        return None


def load_rows(path: str) -> List[Row]:
    rows: List[Row] = []
    with open(path, newline="", encoding="utf-8") as handle:
        for record in csv.DictReader(handle):
            t = _float(record.get("host_epoch", ""))
            if t is None:
                continue
            rows.append(
                Row(
                    t=t,
                    mv=_int(record.get("battery_mv", "")),
                    percent=_float(record.get("battery_percent", "")),
                    usb=record.get("usb") == "true",
                    present=record.get("battery_present") == "true",
                    mode=record.get("power_mode") or "normal",
                    interval_s=_int(record.get("interval_s", "")),
                    awake_ms=_int(record.get("awake_ms", "")),
                    autonomy_days=_float(record.get("autonomy_days", "")),
                    wakes=_int(record.get("wakes", "")),
                    total_awake_s=_int(record.get("total_awake_s", "")),
                )
            )
    rows.sort(key=lambda row: row.t)
    return rows


def battery_rows(rows: Sequence[Row]) -> List[Row]:
    """Rows measured on the cell: battery present, not on USB, with a percent."""
    return [row for row in rows if row.present and not row.usb and row.percent is not None]


def load_settings(config_path: Optional[str], args: argparse.Namespace) -> Settings:
    config: Dict[str, float] = {}
    if config_path and os.path.exists(config_path):
        with open(config_path, encoding="utf-8") as handle:
            config = json.load(handle)

    def pick(cli, key, default):
        if cli is not None:
            return cli
        value = config.get(key)
        return value if value is not None else default

    return Settings(
        capacity_mah=float(pick(args.capacity_mah, "capacity_mah", DEFAULT_CAPACITY_MAH)),
        publish_every=int(pick(args.publish_every, "publish_every", DEFAULT_PUBLISH_EVERY)),
        fw_awake_ma=float(pick(None, "awake_current_ma", DEFAULT_AWAKE_MA)),
        fw_sleep_ua=float(pick(None, "sleep_current_ua", DEFAULT_SLEEP_UA)),
    )


def firmware_current_ma(interval_s: float, awake_ms: float, awake_ma: float, sleep_ua: float) -> float:
    """README section 7, as core::battery::average_current_ma computes it."""
    if interval_s <= 0:
        return awake_ma
    fraction = min(max(awake_ms / (interval_s * 1000.0), 0.0), 1.0)
    return fraction * awake_ma + (1.0 - fraction) * sleep_ua / 1000.0


def cycle_current_ma(
    interval_s: float,
    publish_every: int,
    sleep_ua: float,
    wake_ma: float,
    wake_ms: float,
    quiet_ma: float,
    quiet_ms: float,
) -> float:
    """Average current over one publish cycle: one radio wake + quiet wakes."""
    publish_every = max(1, publish_every)
    cycle_ms = publish_every * interval_s * 1000.0
    awake_total_ms = wake_ms + (publish_every - 1) * quiet_ms
    asleep_ms = max(cycle_ms - awake_total_ms, 0.0)
    charge = (
        wake_ma * wake_ms
        + (publish_every - 1) * quiet_ma * quiet_ms
        + sleep_ua / 1000.0 * asleep_ms
    )
    return charge / max(cycle_ms, awake_total_ms)


def days_from_full(capacity_mah: float, current_ma: float) -> Optional[float]:
    if current_ma <= 0:
        return None
    return capacity_mah / current_ma / 24.0


def linear_fit(xs: Sequence[float], ys: Sequence[float]) -> Optional[Tuple[float, float]]:
    """Least-squares slope and intercept, or None with fewer than 2 distinct x."""
    if len(xs) < 2:
        return None
    mean_x = statistics.fmean(xs)
    mean_y = statistics.fmean(ys)
    sxx = sum((x - mean_x) ** 2 for x in xs)
    if sxx == 0:
        return None
    slope = sum((x - mean_x) * (y - mean_y) for x, y in zip(xs, ys)) / sxx
    return slope, mean_y - slope * mean_x


def time_weighted(rows: Sequence[Row], current_for_row) -> Optional[float]:
    """Average of a per-row model current, weighted by the time to the next row."""
    total = 0.0
    weight = 0.0
    for row, nxt in zip(rows, rows[1:]):
        dt = nxt.t - row.t
        current = current_for_row(row)
        if dt <= 0 or current is None:
            continue
        total += current * dt
        weight += dt
    return total / weight if weight > 0 else None


def station_counters(cell: Sequence[Row], result: Dict[str, object], notes: List[str]) -> Optional[float]:
    """Mean wake length and duty cycle from the station's own counters.

    `wakes` and `total_awake_s` grow with every wake on the cell, so their
    change between the first and the last row is what the station really spent
    awake, quiet wakes included. Returns the mean wake in ms, or None when the
    log has no counters (firmware 0.3.1 and older) or they went backwards (power
    loss: the counters fall back to the last hourly flash copy).
    """
    counted = [row for row in cell if row.wakes is not None and row.total_awake_s is not None]
    if len(counted) < 2:
        return None
    first, last = counted[0], counted[-1]
    wakes = last.wakes - first.wakes  # type: ignore[operator]
    awake_s = last.total_awake_s - first.total_awake_s  # type: ignore[operator]
    span_s = last.t - first.t
    if wakes <= 0 or awake_s < 0 or span_s <= 0:
        notes.append("station counters did not grow (power loss or reflash?): duty cycle skipped")
        return None
    mean_ms = awake_s * 1000.0 / wakes
    result.update(
        station_wakes=wakes,
        station_mean_wake_ms=mean_ms,
        station_duty_pct=awake_s * 100.0 / span_s,
    )
    return mean_ms


def _fmt(value: Optional[float], digits: int = 1) -> str:
    return "n/a" if value is None else f"{value:.{digits}f}"


def analyse(rows: List[Row], settings: Settings, args: argparse.Namespace) -> Dict[str, object]:
    cell = battery_rows(rows)
    result: Dict[str, object] = {"rows": len(rows), "cell_rows": len(cell), "notes": []}
    notes: List[str] = result["notes"]  # type: ignore[assignment]
    if len(cell) < 2:
        notes.append("fewer than two rows on the cell: nothing to measure yet")
        return result

    hours = (cell[-1].t - cell[0].t) / 3600.0
    awake = [row.awake_ms for row in cell if row.awake_ms is not None]
    gaps = [(b.t - a.t) / 60.0 for a, b in zip(cell, cell[1:])]
    modes: Dict[str, int] = {}
    for row in cell:
        modes[row.mode] = modes.get(row.mode, 0) + 1
    awake_median = statistics.median(awake) if awake else None
    result.update(
        hours=hours,
        modes=modes,
        awake_ms_median=awake_median,
        awake_ms_max=max(awake) if awake else None,
        max_gap_min=max(gaps),
        first=(cell[0].mv, cell[0].percent),
        last=(cell[-1].mv, cell[-1].percent),
    )
    station_wake_ms = station_counters(cell, result, notes)
    if any(row.usb for row in rows):
        notes.append("some rows were on USB (no cell or charging); they were left out")
    if len(modes) > 1:
        notes.append("the power mode changed during the log; models are time-weighted per mode")

    def interval_of(row: Row) -> Optional[float]:
        return float(row.interval_s) if row.interval_s else None

    # 1. Firmware model: the station's formula with the logged awake_ms.
    def fw_current(row: Row) -> Optional[float]:
        interval = interval_of(row)
        if interval is None or row.awake_ms is None:
            return None
        return firmware_current_ma(
            interval, max(row.awake_ms, 200), settings.fw_awake_ma, settings.fw_sleep_ua
        )

    fw_ma = time_weighted(cell, fw_current)
    result["firmware_ma"] = fw_ma
    result["firmware_days"] = days_from_full(settings.capacity_mah, fw_ma) if fw_ma else None
    implied = [
        row.autonomy_days * 100.0 / row.percent
        for row in cell
        if row.autonomy_days is not None and row.percent
    ]
    result["station_days"] = statistics.median(implied) if implied else None

    # 2. Duty cycle with currents and wake times measured by hand.
    if args.sleep_ua is not None and args.awake_ma is not None:
        wake_ms = args.wake_ms
        quiet_from_station = False
        if wake_ms is None and station_wake_ms is not None:
            wake_ms = station_wake_ms
            quiet_from_station = True
            notes.append(
                f"--wake-ms not given: using the station's own mean wake ({station_wake_ms:.0f} ms, "
                "every wake, publishing or quiet)"
            )
        if wake_ms is None:
            if awake_median is None:
                notes.append("no awake_ms in the log and no --wake-ms: measured model skipped")
            else:
                wake_ms = awake_median + HTTP_WINDOW_MS
                notes.append(
                    f"--wake-ms not given: estimated as API awake_ms ({awake_median:.0f} ms) "
                    f"+ {HTTP_WINDOW_MS} ms HTTP window; measure it for a real number"
                )
        quiet_ma = args.quiet_ma if args.quiet_ma is not None else args.awake_ma
        quiet_ms = args.quiet_ms if args.quiet_ms is not None else wake_ms
        if wake_ms is not None and not quiet_from_station and (args.quiet_ma is None or args.quiet_ms is None):
            notes.append(
                "quiet wakes (no radio) not measured: counted as publishing wakes, "
                "so the measured-input model is pessimistic"
            )

        def measured_current(row: Row) -> Optional[float]:
            interval = interval_of(row)
            if interval is None or wake_ms is None:
                return None
            factor = MODE_FACTOR.get(row.mode, 1)
            return cycle_current_ma(
                interval,
                settings.publish_every * factor,
                args.sleep_ua,
                args.awake_ma,
                wake_ms,
                quiet_ma,
                quiet_ms,
            )

        measured_ma = time_weighted(cell, measured_current)
        result["measured_model_ma"] = measured_ma
        result["measured_model_days"] = (
            days_from_full(settings.capacity_mah, measured_ma) if measured_ma else None
        )
    else:
        notes.append("currents not measured yet: pass --sleep-ua and --awake-ma for the measured-input model")

    # 3. From the cell: fitted drop in state of charge over the log.
    xs = [(row.t - cell[0].t) / 3600.0 for row in cell]
    pct_fit = linear_fit(xs, [row.percent for row in cell])  # type: ignore[misc]
    mv_rows = [(x, row.mv) for x, row in zip(xs, cell) if row.mv]
    mv_fit = linear_fit([x for x, _ in mv_rows], [mv for _, mv in mv_rows]) if mv_rows else None
    result["mv_per_hour"] = mv_fit[0] if mv_fit else None
    if pct_fit:
        pct_per_hour = -pct_fit[0]
        drop = pct_per_hour * hours
        result["pct_per_hour"] = pct_per_hour
        result["drop_pct"] = drop
        if pct_per_hour <= 0:
            notes.append("state of charge did not fall: the cell may have been charging")
        else:
            cell_ma = settings.capacity_mah * pct_per_hour / 100.0
            result["cell_ma"] = cell_ma
            result["cell_days"] = days_from_full(settings.capacity_mah, cell_ma)
            if drop < MIN_MEANINGFUL_DROP_PCT:
                notes.append(
                    f"the charge fell only {drop:.1f} % over the log; the Li-ion curve is +/-10 %, "
                    "so the cell figure is not meaningful yet"
                )
    if hours < 24:
        notes.append(f"the log covers {hours:.1f} h; BO-T2 asks for 72 h")
    return result


def report(result: Dict[str, object], settings: Settings) -> str:
    lines = [
        f"rows: {result['rows']} logged, {result['cell_rows']} on the cell",
        f"capacity assumed: {settings.capacity_mah:.0f} mAh (rated, not measured)",
    ]
    if "hours" in result:
        first_mv, first_pct = result["first"]  # type: ignore[misc]
        last_mv, last_pct = result["last"]  # type: ignore[misc]
        lines += [
            f"span: {result['hours']:.1f} h, longest gap between rows {result['max_gap_min']:.0f} min",
            f"modes: {', '.join(f'{k} {v}' for k, v in result['modes'].items())}",  # type: ignore[union-attr]
            f"cell: {first_mv} mV / {first_pct:.0f} % -> {last_mv} mV / {last_pct:.0f} %, "
            f"{_fmt(result.get('mv_per_hour'), 2)} mV/h",
            f"API awake_ms: median {_fmt(result['awake_ms_median'], 0)}, max {_fmt(result['awake_ms_max'], 0)} "
            "(publishing wakes only; excludes the 8 s HTTP window)",
        ]
        if "station_wakes" in result:
            lines.append(
                f"station counters: {result['station_wakes']} wakes, mean wake "
                f"{_fmt(result['station_mean_wake_ms'], 0)} ms, awake "  # type: ignore[arg-type]
                f"{_fmt(result['station_duty_pct'], 2)} % of the time"  # type: ignore[arg-type]
            )
        lines += [
            "",
            f"{'source':<34}{'I_avg (mA)':>12}{'days from full':>16}",
            f"{'firmware model (Config, README 7)':<34}{_fmt(result.get('firmware_ma'), 2):>12}"
            f"{_fmt(result.get('firmware_days')):>16}",
            f"{'station autonomy_days / percent':<34}{'':>12}{_fmt(result.get('station_days')):>16}",
            f"{'measured-input model':<34}{_fmt(result.get('measured_model_ma'), 2):>12}"
            f"{_fmt(result.get('measured_model_days')):>16}",
            f"{'measured from the cell':<34}{_fmt(result.get('cell_ma'), 2):>12}"
            f"{_fmt(result.get('cell_days')):>16}",
        ]
        cell_days = result.get("cell_days")
        fw_days = result.get("firmware_days")
        if cell_days and fw_days:
            lines.append(f"cell / firmware model: {cell_days / fw_days:.2f}x")  # type: ignore[operator]
    notes = result["notes"]
    if notes:
        lines.append("")
        lines += [f"note: {note}" for note in notes]  # type: ignore[union-attr]
    return "\n".join(lines)


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Compare measured barnowl autonomy with the README duty-cycle model.",
    )
    parser.add_argument("csv", help="CSV written by barnowl_log.py")
    parser.add_argument("--config", help="config JSON (default: <csv>.config.json if present)")
    parser.add_argument("--capacity-mah", type=float, help="rated cell capacity (default: Config, else 2000)")
    parser.add_argument("--publish-every", type=int, help="Config publish_every (default: config JSON, else 3)")
    parser.add_argument("--sleep-ua", type=float, help="measured deep-sleep current, uA")
    parser.add_argument("--awake-ma", type=float, help="measured mean current during a publishing wake, mA")
    parser.add_argument(
        "--wake-ms",
        type=float,
        help="measured length of a publishing wake, ms "
        "(default: the station's mean wake if logged, else API awake_ms + 8000)",
    )
    parser.add_argument("--quiet-ma", type=float, help="measured mean current during a wake without radio, mA")
    parser.add_argument("--quiet-ms", type=float, help="measured length of a wake without radio, ms")
    parser.add_argument("--json", action="store_true", help="print the results as JSON")
    args = parser.parse_args(argv)

    config_path = args.config or (args.csv + ".config.json")
    settings = load_settings(config_path, args)
    rows = load_rows(args.csv)
    result = analyse(rows, settings, args)
    if args.json:
        print(json.dumps(result, indent=2, default=str))
    else:
        print(report(result, settings))
    return 0


if __name__ == "__main__":
    sys.exit(main())
