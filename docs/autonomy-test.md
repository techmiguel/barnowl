# Measuring consumption and autonomy

How to measure what the station really draws and how long a cell lasts, and
how to compare that with the duty-cycle model in README section 5. Nothing in
this file has been measured yet: every result below is **not yet measured**.

**Firmware under test: the v0.4.1 release image**, flashed and checked as in
[the bench protocol, section 5.2](tests/sensor-battery-protocol.md#52-flash-and-boot-log).
Run this test after BO-T1 (the protocol's section 0 gives the order), with the
defaults restored (protocol section 6: `interval_s` 300, `publish_every` 3,
`power_override` 0). How long it takes: about an hour for the currents in
step 1, a full charge of the cell, then 72 h of logging. Eco mode and the
low-battery alert appear only near the end of the discharge, which on the
devkit may come after 72 h: keep the logger running past 72 h to see them.

Lithium cells: use a protected cell and a charger with protection, never leave
a charging cell unattended, and do not short the cell through the meter (start
on the 10 A / mA range before moving to µA).

## What the station can and cannot tell you

- `/api/v1/now` gives `battery.mv`, `battery.percent`, `power.mode`,
  `power.interval_s`, `power.awake_ms` and `power.autonomy_days`. From
  firmware 0.4.0 on it also gives the station's own counters: `power.wakes`
  (boots, one per wake on battery), `power.total_awake_s` (seconds awake
  across those wakes, HTTP window and quiet wakes included, counted on battery
  only) and `power.awake_ms_avg` (the moving average behind `autonomy_days`).
  Their change over the log is the real duty cycle, measured by the chip.
- In battery mode the station is reachable only while awake. It joins the
  Wi-Fi on every `publish_every`-th wake (3 by default: every 15 min at
  300 s) and answers HTTP for about 8 s after measuring. On the other wakes the
  radio stays off. In eco mode (≤ 25 %) both the interval and the number of
  wakes between publications double, so the station answers once an hour; in
  survival (≤ 12 %) once every 4 h.
- `awake_ms` is taken from boot to the end of the measurement, on the wake that
  published. It includes the Wi-Fi association, DHCP and SNTP of that wake, but
  **not** the 8 s HTTP window that follows, nor the ROM and second-stage
  bootloader before `main`. A publishing wake therefore lasts about
  `awake_ms + 8000` ms, and the wakes without radio are much shorter.
- The station's own `autonomy_days` uses a moving average of whole wakes,
  from `main` to deep sleep: publishing wakes with their HTTP window and
  quiet wakes alike. It is still one average length and one
  `awake_current_ma` for every wake, so it is only a first approximation; the
  measured-input model below separates the two kinds of wake.
- `battery.percent` comes from a piecewise Li-ion curve declared at ±10 %. A
  drop of a few percent says almost nothing; the devkit at ~20 mA drains about
  1 %/h of a 2000 mAh cell, which is plenty over 72 h.

## 1. Currents by hand

With the multimeter in series with the cell (positive lead of the cell to the
meter, meter to the board's battery input):

| Quantity | How | Argument |
|---|---|---|
| Deep-sleep current | µA or mA range, read after the screen goes dark | `--sleep-ua` |
| Current during a publishing wake | INA219 at ≥100 Hz, or a logging multimeter; mean over the wake | `--awake-ma` |
| Length of a publishing wake | from the INA219 trace, rise to fall | `--wake-ms` |
| Current during a wake without radio | same trace, the wakes between publications | `--quiet-ma` |
| Length of a wake without radio | same trace | `--quiet-ms` |

A plain multimeter is too slow for the wakes: it gives the sleep current
reliably and only a rough idea of the wake. Without an INA219, pass only
`--sleep-ua` and `--awake-ma`. With firmware 0.4.0 or later the script then
takes the mean wake from the station's counters (every wake, quiet ones
included). With older firmware it estimates the publishing wake as
`awake_ms + 8000` and counts every wake as a publishing wake, which is
pessimistic. It says which one it used.

## 2. The 72 h log

1. Charge the cell fully, connect it, unplug USB and leave the interval at the
   default 300 s (`/api/v1/config`).
2. On a computer on the same network, with Python 3.8 or newer and no extra
   packages:

   ```bash
   python3 tools/barnowl_log.py 192.168.1.50 --out bench/barnowl-72h.csv
   ```

   It polls every 2 s, writes one row each time the station publishes a new
   reading (about every 15 min), and saves `/api/v1/config` next to the CSV
   as `barnowl-72h.csv.config.json`. `--every 3600` keeps one row per hour
   instead. It keeps going through sleep, timeouts, Wi-Fi cuts and bad
   answers, warns on stderr after 30 min without an answer, and appends to an
   existing CSV, so it can be restarted. Stop it with Ctrl+C.
3. Leave it 72 h. The computer must not sleep (on Windows: Power settings,
   "never" on battery and plugged in).

On Windows (cmd), from the clone: `python tools\barnowl_log.py 192.168.1.50
--out bench\barnowl-72h.csv` (or `py` instead of `python`).

What the log should show with 0.4.0, row by row (the check list of the
protocol's section 3.6):

- `version` is `0.4.1` on every row.
- `wakes` grows by `publish_every` between consecutive rows (3 in normal
  mode, 6 in eco), because every wake on the cell is a boot and only every third one
  publishes. A jump back means the station lost power and restarted from its
  last hourly copy.
- `total_awake_s` grows on every row, quiet wakes included; its growth divided
  by the growth of `wakes` is the mean wake.
- `battery_mv` moves by less from row to row than it did with v0.3.1 (16 ADC reads
  instead of one).
- Towards the end, `power_mode` changes to `eco` once, at or below 25 %, and does
  not go back to `normal` on the next rows (it would need 30 %). Rows then
  come once an hour, and the logger may warn about 30 min without an answer.
- At 15 % or less the `self` alert is active (`alerts_active` column).

Columns: host time (UTC and epoch), station `now`, `time_synced`, firmware
version, battery (`present`, `mv`, `percent`, `days_left`, `usb`), power
(`mode`, `interval_s`, `awake_ms`, `awake_ms_avg`, `wakes`, `total_awake_s`,
`autonomy_days`), sensor (`ok`, `temp_c`,
`rh_pct`, `pressure_hpa`), active alert ids joined by `+`, network state and
IP. An empty cell is a `null` from the API.

### Without a computer on the network: the journal over USB

The station writes one 20-byte record to flash on every wake: time, readings,
battery millivolts, power mode, alerts and whether it published. The ring
holds 2856 records, about nine days at 300 s, so a 72 h run fits with room to
spare. Nothing has to listen during the run:

1. Charge the cell, connect it, unplug USB and note the time.
2. After 72 h (or when the station stops), plug USB in and read the storage
   partition at once. espflash puts the chip in its bootloader, so the reading
   is taken before the firmware runs on USB power:

   ```bash
   espflash read-flash --chip esp32 --port COM4 0x3F0000 0x10000 storage.bin
   python3 tools/journal_dump.py storage.bin --out bench/journal-72h.csv
   ```

3. The CSV has one row per wake: `ts`, readings, `battery_mv`, `mode`,
   `alerts` and `published`. Its last line on screen gives the station's
   counters from the hourly copy (`wakes`, `total_awake_s`).

What the journal does not have: `awake_ms` of each wake and `autonomy_days`.
The mean wake comes from the growth of `total_awake_s` divided by the growth
of `wakes`, which needs the counters at the start too: take a snapshot of
`/api/v1/now` before unplugging USB. Reading the flash never writes to it; the Wi-Fi
name and password stored there are not printed.

## 3. The comparison

```bash
python3 tools/barnowl_autonomy.py bench/barnowl-72h.csv \
    --sleep-ua 20500 --awake-ma 95 --wake-ms 11800 --quiet-ma 45 --quiet-ms 900
```

(The numbers above are placeholders for the command line, not measurements.)

It prints, as average current and days from a full cell:

- **firmware model**: README section 5 with the currents stored in `Config`
  and the logged `awake_ms`. The station's own figure uses a moving average
  of whole wakes instead (next line), so the two can differ;
- **station autonomy_days / percent**: the station's own estimate scaled to a
  full cell;
- **measured-input model**: the duty cycle with the currents and wake lengths
  measured in step 1, one publishing wake plus `publish_every - 1` quiet
  wakes per cycle, time-weighted if the mode changed to eco or survival;
- **measured from the cell**: the fitted drop in state of charge over the log,
  turned into an average current with the rated capacity (`--capacity-mah`,
  2000 by default or the value in `Config`).

It warns when the log is shorter than 24 h, when the drop is under 10 %, when
rows were on USB, and when the quiet wakes were not measured. `--json` prints
the same results for a script.

The cell figure uses the rated capacity, not the real one: an old or
optimistic cell makes the station look hungrier than it is. If the measured
currents and the cell disagree by more than the curve error, trust the
currents and say so.

## 4. Results

| Quantity | Value |
|---|---|
| Deep-sleep current | not yet measured |
| Publishing wake: length and mean current | not yet measured |
| Wake without radio: length and mean current | not yet measured |
| Average current, measured-input model | not yet measured |
| Autonomy from the 72 h log (2000 mAh, days from full) | not yet measured |
| Firmware model with the shipped `Config` | not yet measured |
| Battery percent at which `eco` started; any return to `normal` before 30 % | not yet measured |
| `self` alert at 15 % or less | not yet measured |

Once these are filled in, README section 5 gets the same numbers, ugly or not,
and the `Config` defaults (`sleep_current_ua`, `awake_current_ma`) are adjusted
only if the measurement justifies it.

## Tests for the scripts

The scripts have no hardware dependency. Their tests run a fake station that
answers with the JSON shape of `src/net.rs`, sleeps (503, timeouts, dropped
connections, broken JSON) and drains a synthetic cell:

```bash
python3 -m unittest discover -s tools -p "test_*.py"
```

`journal_dump.py` is tested on a storage image built the way `src/storage.rs`
writes it: sectors out of order, a torn record and two state copies.
