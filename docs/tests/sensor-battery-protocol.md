# Bench protocol: real sensor, battery and alerts (BO-T1)

This is the step-by-step procedure for the first test of barnowl with a real
AHT20 + BMP280, a Li-ion cell and its divider. Each step names what to do,
what the firmware should do according to its source code, and what to keep
for the report. The report itself is a copy of
[`YYYY-MM-DD-sensor-bateria.md`](YYYY-MM-DD-sensor-bateria.md).

**Status: in progress.** It was written from the firmware source on `main`
at `0e1ad92` (21 Dec 2026), updated for the firmware fixes of BO-F1
(configuration in battery mode, awake-time statistics, mold coverage and the
bench-mode history) and for releases 0.4.0 and 0.4.1 (section 3.6). **The
firmware under test is the v0.4.1 release image**; the first session (steps
5.2 to 5.7, 21 Dec 2026) ran on v0.4.0. Every "expected" value below is what
the code says should happen; the test is there to find out whether it does.

Contents:

0. [Plan: checklist, order and duration](#0-plan-checklist-order-and-duration)
1. [Safety](#1-safety)
2. [Material](#2-material)
3. [What the firmware does, from the code](#3-what-the-firmware-does-from-the-code)
4. [Differences between the code and the documentation](#4-differences-between-the-code-and-the-documentation)
5. [Procedure](#5-procedure)
6. [Restore the defaults](#6-restore-the-defaults)
7. [What goes into the report](#7-what-goes-into-the-report)

---

## 0. Plan: checklist, order and duration

### 0.1 Before the first day

- [ ] The v0.4.1 release files downloaded and checked (section 5.2, step 1):
      `barnowl-v0.4.1.bin` and `SHA256SUMS`.
- [ ] `espflash --version` prints 3.3.x (4.x does not boot this board).
- [ ] Python 3.8 or newer: `python tools/api_snapshot.py --help` answers from
      the clone (`py` instead of `python` on some Windows installs).
- [ ] `curl` available (`curl.exe` is built into Windows 10 and 11; in
      Windows PowerShell 5 type `curl.exe`, because `curl` is another command
      there).
- [ ] Everything in section 2, including the reference thermohygrometer and
      the weather station you will compare with, and the sensor altitude.
- [ ] Gel packs frozen the day before (section 5.5).
- [ ] Humid box ready (section 5.6).
- [ ] Optional, for the UTF-8 check: a phone hotspot that can be renamed to a
      name with `ñ` or an accent, for example `Cañón` (section 5.3).
- [ ] Cell charged, with its protection board; charger and divider parts at
      hand; section 1 read (sections 5.9 and 5.10, owner only).
- [ ] The computer does not sleep: the mold test runs overnight and BO-T2
      for three days.
- [ ] Report copied from the template and `docs/tests/data/<date>/` created
      (section 7). Serial monitor output saved for every step.

### 0.2 Order and duration

The order matters for one reason: the mold test (5.6) needs 6 h of history
without a reset, and in bench mode a reset keeps only one history entry per
boot. Everything that may need a reset comes before it, and the Wi-Fi outage
(5.8), which must not reset, runs inside its dry period. The durations come
from the procedure; the mold figures come from the host simulation of
section 3.3, and the rest are planning estimates.

| Day | Step | Duration |
|---|---|---|
| 1 | 5.1 Wiring, 5.2 Flash and boot log | 30 min |
| 1 | 5.3 Provisioning and clock, plus the optional `ñ` network | 15–30 min |
| 1 | 5.4 Comparison with the reference | 15 min to settle + 60 min |
| 1 | 5.5 Cold alert | until the sensor is at ≤ 3 °C and back above 5 °C; depends on the cold source |
| 1 | 5.7 Station-health alert, ending with a reset (EN) | 15 min |
| 1 | 5.6 Mold: dry period of 6 h counted from that reset, with 5.8 inside it | 6 h |
| 1 | 5.8 Wi-Fi outage, during the dry period | 15 min outage + 10 min |
| 1–2 | 5.6 Mold: humid box until the onset, then out of the box until it clears | about 4 h + 4 h 30 min (overnight, with the watch running) |
| 2 | 5.9 Battery divider and reading, including the split POST check | 30 min |
| 2 | 5.10 Battery mode, including the onset across deep sleep | about 30 min |
| 2 | Section 6 Restore the defaults | 5 min |
| 2+ | 5.11 Rain (optional) | at least 3 h at one height, then the step |
| 2–5 | BO-T2 ([autonomy-test.md](../autonomy-test.md)): currents, full charge, 72 h log | at least 3 days |

The end of the BO-T2 discharge is where `ECO`, `SOS` and the low-battery part
of `self` show up, including the eco/survival hysteresis of 0.4.0.

## 1. Safety

Read this before touching the cell. Everything that involves the lithium cell
(sections 5.9 and 5.10 in battery mode) is done by the owner of the bench, not
delegated.

- **Cell:** a single 3.7 V Li-ion/LiPo cell **with its own protection board**
  (over-discharge, over-current, short circuit). No bare cells.
- **Charger:** a TP4056 module **with protection** (DW01 + 8205 MOSFET; the
  module usually has "OUT+/OUT−" pads besides "B+/B−"). The load goes on
  OUT+/OUT−, never directly on B+/B−.
- **Ideaspark battery connector:** the on-board connector differs between
  revisions (see [PINOUT.md](../../PINOUT.md#ideaspark-on-board-battery-connector-revision-dependent)).
  Do the four checks listed there before plugging a cell into it. Never feed
  the cell straight into the 3V3 rail.
- **Polarity:** check the JST polarity against the PCB silkscreen with a
  multimeter, not by wire colour.
- **Sensor supply:** the AHT20 + BMP280 breakout goes to **3V3 only, never to
  5 V**. The same applies to the optional DHT11 (5 V would pull its DATA line
  above the ESP32's 3.3 V limit).
- **Cold test:** the cell, the charger and the board stay **out** of the cold
  box. Only the sensor goes in. Never charge a lithium cell below 0 °C.
- **Charging:** on a non-flammable surface, attended, and stopped if the cell
  gets warm or swells.

## 2. Material

| Item | Note |
|---|---|
| Ideaspark ESP32 devkit with OLED | ESP32-D0WD rev 1.0, CH340 |
| AHT20 + BMP280 4-pin breakout | AHT20 at `0x38`, BMP280 at `0x76` or `0x77` |
| Dupont wires, 10–20 cm | Long enough to keep the sensor away from the board |
| Reference thermohygrometer | Write down its make, model and declared accuracy |
| Weather station data | Nearest station that publishes sea-level pressure (QNH), and the station's altitude |
| Li-ion/LiPo cell with protection, 3.7 V | See section 1 |
| TP4056 charger with protection | Only if the board revision has no charger |
| 2 × 100 kΩ, 1 × 100 nF | Battery divider to GPIO34 |
| Multimeter | DC volts for the cell; current comes in BO-T2 |
| Cold box | Insulated container plus frozen gel packs (or the freezer compartment) |
| Humid box | Small closed container with a damp cloth that does not touch the sensor |
| Zip bag | Keeps condensation off the sensor in the cold box |
| Optional DHT11 | Humidity backup on GPIO4 |
| A computer on the same Wi-Fi | For the API and [`tools/api_snapshot.py`](../../tools/api_snapshot.py) (Python 3.8+, no packages) |

## 3. What the firmware does, from the code

### 3.1 Bench mode and battery mode

The station decides its mode **once per boot** (`src/main.rs`):

| Condition at boot | Mode | Measures | API reachable |
|---|---|---|---|
| No Wi-Fi configured | bench + provisioning AP | every 5 s | always, at `192.168.4.1` |
| Wi-Fi configured, no cell on GPIO34 (divider reads < 2.5 V) | bench | every 5 s | always |
| Wi-Fi configured, cell present, `power_override` 0 | battery (deep sleep) | one wake per interval (300 s) | only on publish wakes: every 3rd wake by default (15 min), for about 8 s after Wi-Fi connects |
| `power_override` 1 | bench, even with a cell | every 5 s | always |
| `power_override` 2 | battery, even without a cell | one wake per interval | only on publish wakes |

Consequences for the test:

- **Do the sensor, cold, mold, health and Wi-Fi tests in bench mode** (USB, no
  cell), where the API answers all the time.
- **Prefer changing the configuration in bench mode**, where the API answers
  all the time. In battery mode a `POST /api/v1/config` is applied too, but
  only if it arrives during a publish window: at the end of the ~8 s HTTP
  window the station stages the change and reboots, and the next boot writes
  it to flash before the radio starts.
- **Avoid `power=2`.** In forced battery mode removing the cell does not
  return to bench mode; the way back is a `POST power=0` (or `power=1`) caught
  during a publish window (every 3rd wake by default). If no window can be
  caught, the last resort is erasing the `storage` partition (section 6),
  which also erases the journal and the Wi-Fi credentials.
- The interval in battery mode is never shorter than **60 s**:
  `effective_interval_s()` clamps to 60 s even if `interval` is set to 10.

### 3.2 Alerts

From `core/src/alerts.rs`, `core/src/history.rs` and `core/src/config.rs`,
with the default configuration:

| Alert (`id`) | Fires when | Clears when | Banner on the OLED | Bit in `alerts` |
|---|---|---|---|---|
| `rain` (lluvia) | pressure drop ≥ 1.5 hPa between the first and last valid samples of the last 3 h, **only if** there are ≥ 4 samples spanning ≥ 2.1 h (70 % of the window) | drop < 0.8 hPa | `! LLUVIA PROBABLE` | 1 |
| `mold` (moho) | mean humidity of the valid samples in the last 6 h ≥ 70 %, **only if** there are ≥ 4 samples spanning ≥ 4.2 h (70 % of the window) | mean < 65 % | `! RIESGO DE MOHO` | 2 |
| `cold` (frio) | latest valid temperature ≤ 3.0 °C | temperature > 5.0 °C | `! FRIO EXTREMO` | 4 |
| `self` (estado) | the reading is incomplete (temperature, humidity or pressure missing) **or** battery ≤ 15 % | sensor complete and battery > 15 % | `! REVISAR ESTACION` | 8 |

- Banner priority: `self` > `cold` > `rain` > `mold`. With more than one alert
  the banner adds `+1`, `+2`… at the right.
- `since` in `/api/v1/now` is the Unix time when the evidence for the alert
  starts (the start of the window for rain and mold, the first matching sample
  for cold and health), rebuilt from the journal on every wake.
- The alert decision in the bench loop uses the history **before** the
  current reading is added, so an alert appears one cycle (5 s) after the
  reading that crosses the threshold.
- Only `rain_drop_hpa`, `mold_rh`, `cold_c` and `low_battery_pct` are stored in
  the configuration; the windows (3 h, 6 h) and the clear thresholds (0.8 hPa,
  65 %, 5.0 °C) are fixed in `Thresholds::default()`. None of the four can be
  changed through the API (the POST form does not accept them).
- In the serial log the mask is printed as four binary digits,
  `alerts={:04b}`, so the leftmost digit is `self` and the rightmost is
  `rain`: `alerts=0100` is cold, `alerts=1000` is the station-health alert.

### 3.3 The RAM history in bench mode

The history ring holds the newest **288 samples**: 24 h at 300 s. In bench
mode the loop measures every 5 s, but it keeps history entries one interval
apart (`History::record`): the newest entry is replaced by each new reading
until it is one interval newer than the entry before it, and only then is a
new entry added. The ring therefore covers 24 h in bench mode too, the
newest entry is always the latest reading, and the alerts use the same
windows as in battery mode:

- **Rain can fire in bench mode**, after the same 2.1 h of coverage as in
  battery mode.
- **Mold uses the real 6 h window**, with 70 % coverage. A host simulation of
  the bench loop (5 s readings, 300 s spacing, default thresholds) gives:
  7 h at 50 % then 80 % → mold fires after **about 3 h 55 min**; then 60 % →
  it clears after about **4 h 25 min**. Booting straight into an 80 % box
  fires it after about **4 h 10 min** (the window needs 4.2 h of samples).
  At 90 % after the dry period it fires after about **2 h 55 min**.

The mold test is therefore a test of several hours in bench mode. Do not
shorten `mold_window_s` for it; the defaults must not change for this test.

### 3.4 Stale samples

`stale` in `/api/v1/history` is purely age-based (`Sample::is_stale`): a
sample is stale when it is older than `2 × interval_s + 60` seconds, where
`interval_s` is the one reported in `power.interval_s` (300 s by default; in
bench mode history entries are also one interval apart, section 3.3). With the defaults, **any sample
older than 660 s is stale**, whether or not the network was down when it was
measured. The test checks that the station keeps measuring during an outage
(no gap in `ts`) and that old samples are flagged; it cannot tell "measured
offline" from "old".

### 3.5 What the station prints and shows

Boot log (115200 baud), in this order:

```
barnowl <version>  reset=...  wake=...  boot=...us  now=...  synced=...  boot_count=...  history=...
i2c: device at 0x38            AHT20
i2c: device at 0x3C            OLED
i2c: device at 0x76 (or 0x77)  BMP280
display: SSD1306 at 0x3C ready
sensor: ready                  (or "sensor: partial, missing presion|humedad")
wifi: connecting to '<ssid>'
sntp: clock synced
wifi: http://<ip>/
t=... temp=Some(21.4) rh=Some(48.2) p=Some(1013.2) batt=0mV pct=None usb=true sensor=true alerts=0000 mode=normal interval=300s awake=...ms net=Online missing=ninguno
```

The OLED shows: the IP (or `BARNOWL` and the network state) in the header,
`~` before the clock when the time is not SNTP-synced, the temperature as
`21.4C`, pressure in whole hPa, `HR 48%`, the battery as `BAT 87%`, `USB` or
`SIN BAT`, days left, and the banner in the bottom strip. Missing values are
`--.-C`, `----` and `HR --%`. `ECO` and `SOS` appear in the header at ≤ 25 %
and ≤ 12 % battery, and stay until 30 % and 17 %.

### 3.6 What changed in 0.4.0 and where to check it

Release 0.4.0 changed the firmware in ways that only host tests and the CI
build have seen. Flash the v0.4.1 release image (section 5.2), not v0.3.1,
and check these during the steps below:

| Change | What to look for | Step |
|---|---|---|
| Version | Boot line `barnowl 0.4.1`; `"version":"0.4.1"` in `/api/v1/now` | 5.2 |
| Upgrade keeps the storage | Flashed over 0.3.1 without erasing: the Wi-Fi, the configuration and the history are still there, and `power.wakes` continues from the old count | 5.2 |
| Form bodies and UTF-8 | The setup form works from a phone browser; a network name with `ñ` or an accent is joined | 5.3 |
| History size | After 24 h of history, `GET /api/v1/history?hours=24` answers in full and the station keeps running (the JSON is about 40 KiB on a 72 KiB heap shared with Wi-Fi) | 5.6 (end) |
| Trends ignore failed reads | After reconnecting the sensor, no arrow drawn from a 0 °C reference: trends stay `unknown` or `stable` until an hour of valid readings exists | 5.7 |
| POST body in a later TCP segment | `curl -H "Expect: 100-continue"` holds the body back about a second; the change is still applied | 5.9 |
| One sensor read per wake | In battery mode the serial log shows one `t=...` line per wake, and `/api/v1/history` gains one entry per wake, not two a second apart | 5.10 |
| Alert onsets survive deep sleep | In battery mode, with the sensor unplugged, `since` of `self` is the time of the first wake without it and stays the same in later publish windows (it used to move forward every wake) | 5.10 |
| Station counters | `power.wakes` grows by one per battery wake; `power.total_awake_s` grows by about the wake length | 5.10, BO-T2 |
| 16 ADC reads | `battery.mv` moves less from wake to wake than on v0.3.1 | 5.9, 5.10, BO-T2 |
| Eco/survival hysteresis | `power.mode` turns to `eco` at 25 % or less and does not go back to `normal` below 30 %; no alternation on consecutive wakes | end of BO-T2 |

Release 0.4.1 fixed what the first session on v0.4.0 showed:

| Change | What to look for | Step |
|---|---|---|
| Upgrade from 0.4.0 | The Wi-Fi, the configuration and the history are still there; `power.wakes` continues | 5.2 |
| Wi-Fi kept after a failed join | A reset during an outage opens `barnowl-setup` without forgetting the network; after 10 min, or on a reset, the station joins it again | 5.8 |
| Trends after a long outage | After more than 2 h switched off (6 h for pressure), no arrow until half a window of new samples exists (30 min; 90 min for pressure) | 5.2 |
| Clock after a power loss | After EN or a power cut, `~` and `time_synced: false` until SNTP answers; with the network up this lasts a few seconds | 5.3, 5.8 |
| DHT11 retried | If the boot log says `dht11: not found on GPIO4` with the DHT11 fitted, the humidity still appears in the API within a minute, without a reset | 5.2 |
| Stuck AHT20 | Humidity is never 100 % because of a stuck AHT20: with the DHT11 unplugged, the API reports `null` and `self` is active | 5.7 (optional) |

`tools/api_snapshot.py` prints the version, `wakes`, `total_awake_s` and each
active alert with its onset (`self@1797193538`) on every line, which is enough
for most of these checks.

## 4. Differences between the code and the documentation

Found while reading the code for this protocol. Points 1 to 3 are fixed in
the firmware by BO-F1 (host tests only, not yet checked on a board); the rest
are for the owner to decide.

1. **Fixed by BO-F1: configuration changes were lost in battery mode.**
   `POST /api/v1/config` returned `saved: true` but only the bench loop
   applied queued changes. Battery mode now stages the change at the end of
   the HTTP window and reboots, as the README says.
2. **Fixed by BO-F1: mold had no coverage check.** It fired after 4 humid
   samples if the rest of the 6 h window was empty. It now needs 70 %
   coverage, like rain.
3. **Fixed by BO-F1: bench mode compressed the windows** to the 24 min held
   in RAM. The bench history now keeps one entry per interval (section 3.3).
4. **`stale` is age only** (section 3.4); the README's wording ("measured while
   the network was gone") reads as more than the code checks.
5. **The network state is set once per boot.** After the Wi-Fi drops, the
   OLED header and `network.state` keep showing the old IP and `online`.
6. **Version:** firmware before v0.3.1 reports `"version": "0.1.0"` whatever
   its tag; from v0.3.1 on, the API reports the real version.
7. **Roadmap vs code, minimum interval:** in battery mode the interval is at
   least 60 s, whatever `interval` says (`effective_interval_s`).
8. **Wi-Fi failures erase the credentials.** In bench mode, a boot that gets
   no IP in 20 s erases them at once; in battery mode, 6 failed publish
   attempts in a row do (90 min with the defaults). Relevant to section 5.8.
   Fixed in 0.4.1 (not yet checked on a board): the network is kept and
   tried again after 10 min or on a reset.
9. **Partial sensor and the API:** when one channel is missing, the OLED still
   shows the channels that work, but `/api/v1/now` reports all three as `null`
   (it filters on the complete-reading flag).
10. **Roadmap, cold test:** a household fridge usually sits at 4–5 °C and may
    never reach 3.0 °C; use gel packs or the freezer (section 5.5).
11. `altitude_m` and `display_secs` exist in the configuration but the
    firmware does not use them. Pressure is always absolute station pressure.
12. **A stuck AHT20 can show 100 %RH.** In 0.4.0 the DHT11 backup is probed
    once per boot; if that read is lost, an AHT20 with a saturated humidity
    channel is reported as 100 % and would raise `mold`. Before section 5.6,
    check that the humidity is not 100 %. Fixed in 0.4.1 (not yet checked on
    a board).

## 5. Procedure

Use the helper on a computer on the same network:

```sh
python3 tools/api_snapshot.py <ip> --out docs/tests/data/<date>/<step>          # one snapshot
python3 tools/api_snapshot.py <ip> --watch 10 --out docs/tests/data/<date>/<step> # poll every 10 s
python3 tools/api_snapshot.py <ip> --wait 1200 --out ...                          # wait for a battery-mode window
```

A snapshot saves `now`, `history` (24 h), `config` (with the Wi-Fi name
redacted) and a CSV of the history. A watch appends one line per answer to a
`.jsonl` file and prints a summary with the active alerts. Keep the serial
monitor open in another window during every step and save its output
(`espflash monitor ... | tee serial-<step>.log`, or the terminal's log).

### 5.1 Wiring (USB only, no cell)

1. USB unplugged. Wire the breakout per [PINOUT.md](../../PINOUT.md):
   VDD → 3V3, GND → GND, SDA → GPIO21, SCL → GPIO22.
2. Check with the multimeter, before powering: VDD of the breakout to 3V3
   (continuity), and **no continuity** from VDD to 5V/VIN.
3. Keep the breakout 10–20 cm from the board: in bench mode the ESP32 stays
   awake with Wi-Fi on and warms up the air around it.
4. Optional DHT11: VCC → 3V3, DATA → GPIO4, GND → GND, pull-up if the module
   has none.
5. No divider and no cell yet.

Keep: a photo of the wiring.

### 5.2 Flash and boot log

1. Download `barnowl-v0.4.1.bin` and `SHA256SUMS` from the
   [v0.4.1 release](https://github.com/techmiguel/barnowl/releases/tag/v0.4.1)
   and check the image before flashing it.

   Linux or macOS:

   ```sh
   sha256sum -c SHA256SUMS --ignore-missing     # must print "barnowl-v0.4.1.bin: OK"
   ```

   Windows (cmd), in the download folder:

   ```bat
   certutil -hashfile barnowl-v0.4.1.bin SHA256
   findstr barnowl-v0.4.1.bin SHA256SUMS
   ```

   The two hashes must be the same (`certutil` may print it in groups or in
   capitals; compare the digits). Do not flash an image that does not match.
2. Flash it at `0x0` with espflash **3.3** (4.x does not boot this rev 1.0
   board):

   ```sh
   espflash write-bin --chip esp32 --port <port> 0x0 barnowl-v0.4.1.bin
   ```

   `<port>` is `COM4` or similar on Windows, `/dev/ttyUSB0` on Linux. The
   image stops before the `storage` partition, so a station that ran 0.3.1
   keeps its Wi-Fi, configuration and journal.
3. For a clean start (optional; erases journal, configuration and Wi-Fi):

   ```sh
   espflash erase-parts --chip esp32 --port <port> --partition-table partitions.csv storage
   ```

4. Open the monitor at 115200 and reset the board:
   `espflash monitor --chip esp32 --port <port>`.

Expected (section 3.5): the first line starts with `barnowl 0.4.1`; `i2c: device at 0x38`, `0x3C`, and `0x76` or `0x77`;
`display: SSD1306 at 0x3C ready`; `sensor: ready`; with no Wi-Fi configured,
`wifi: provisioning AP 'barnowl-setup' at http://192.168.4.1/`. The loop line
should show `sensor=true alerts=0000`.

Keep: the boot log, which addresses answered, the `version` reported by
`/api/v1/now` (it must be `0.4.1`), the SHA-256 check and, if the storage was
not erased, whether the configuration and history from 0.3.1 were still there.

### 5.3 Provisioning and clock

1. Join `barnowl-setup` and open `http://192.168.4.1/`.
2. Enter SSID, password and the time-zone offset in minutes (the form's
   default is `-240`; there is no daylight saving time, so enter the offset in
   force on the test days). The page fills in the browser's clock as `epoch`.
3. The station reboots, joins the network and prints `wifi: http://<ip>/`;
   the IP appears in the OLED header.
4. With Internet access it prints `sntp: clock synced`, and `/api/v1/now`
   reports `"time_synced": true`. The `~` before the clock disappears.

5. Optional, UTF-8 network names (0.4.0): rename a phone hotspot to a name
   with `ñ` or an accent (for example `Cañón`), open `http://<ip>/setup` from
   a device on the station's network, and enter the hotspot's name and
   password. Expected: the station reboots, joins the hotspot and shows its
   new IP; a phone browser on the hotspot opens the dashboard. Then open
   `/setup` again from the hotspot and put the home network back. If the
   station cannot join a network it returns to `barnowl-setup` after 20 s in
   bench mode, so a failure here is recoverable from step 1.

Keep: a snapshot (`api_snapshot.py <ip>`), whether SNTP synced and how long it
took, and whether the `ñ` network was joined.

### 5.4 Comparison with the reference (1 h)

1. Put the breakout and the reference thermohygrometer side by side, in still
   air, out of the sun, away from the board and from people. Wait 15 min for
   both to settle.
2. Start a watch every 60 s for 60 min:
   `api_snapshot.py <ip> --watch 60 --count 60 --out .../reference`.
3. Every 10 min, write down the reference reading and the time in the report
   table.
4. Pressure: look up the nearest weather station's sea-level pressure (QNH)
   for the same hour, and the sensor's altitude in metres (include the floor
   height). The station reports **absolute** pressure, so convert:

   ```
   p_station = p_sea_level × (1 − 2.25577e-5 × h)^5.25588
   ```

   Near sea level this is about −0.12 hPa per metre. An error of 5 m in the
   altitude is 0.6 hPa.

Pass criteria from the roadmap: |Δtemperature| ≤ 0.3 °C + the reference's
error; |Δhumidity| ≤ 2 %RH + the reference's error; |Δpressure| ≤ 1 hPa + the
reference's error + the altitude uncertainty. A steady offset of several
tenths of a degree in bench mode can be self-heating: note the distance to the
board and, if it matters, repeat with a longer cable.

Keep: the `.jsonl`, the filled table, and a photo of the OLED next to the
reference.

### 5.5 Cold alert

Bench mode (USB, no cell). Only the sensor goes into the cold.

1. Put the breakout in a zip bag with the wires coming out, and the bag in the
   cold box with frozen gel packs (or in the freezer compartment). A fridge at
   4–5 °C may never reach 3.0 °C.
2. Start a watch every 10 s.
3. Expected: within one cycle (≈ 5 s) after `temp_c` ≤ 3.00, the banner
   `! FRIO EXTREMO`, `alerts=0100` in the log, and in `/api/v1/now`
   `"id":"cold"` with `"active":true` and `since` equal to the first sample at
   or below 3.0 °C.
4. Take the bag out (keep it closed so water does not condense on the sensor).
   Expected: the alert **stays** between 3.0 and 5.0 °C and clears one cycle
   after the temperature goes above 5.0 °C.
5. If the reading fails with the sensor on longer wires (`sensor=false`,
   `REVISAR ESTACION`), the I2C bus runs at 400 kHz and is sensitive to cable
   length: shorten or twist the wires and repeat.

Keep: the `.jsonl`, the time and temperature at onset and at clear, and photos
of the OLED with the banner and after it clears.

### 5.6 Mold alert

Bench mode, with the real 6 h window (section 3.3). Plan for most of a day:
about 6 h of dry air, about 4 h in the humid box and about 4–5 h for the
alert to clear. Do not reset the board during the test, because a reset
leaves only one history entry per boot from before it.

1. Let the sensor dry after the cold test and leave the station in room air
   for 6 h so the window is full of dry samples. Note the mean humidity.
2. Put the breakout in the humid box with the damp cloth, not touching it.
   Aim for 75–90 %RH; above 99 % the AHT20 is treated as saturated and, if a
   DHT11 is fitted, the DHT11 takes over humidity.
3. Watch every 5 min (`--every 300` is enough). Expected: `! RIESGO DE MOHO`
   when the mean of the last 6 h reaches 70 % (about 3 h 55 min from 50 % to
   80 % in the host simulation, about 2 h 55 min at 90 %), `alerts=0010`,
   `"id":"mold"` active. It must not fire in the first 4.2 h after a reboot,
   whatever the humidity.
4. Take the sensor out. Expected: the alert clears when the mean falls below
   65 % (about 4 h 25 min from 80 % to 60 % in the host simulation).
5. History size (section 3.6): once the station has run 24 h without a
   reset, which is usually the morning of day 2, before 5.9 reboots it, take
   one more snapshot (snapshots ask for 24 h by default). Expected: the full
   answer, about 288 samples, and the station still answering afterwards.

Keep: the `.jsonl`, onset and clear times with the humidity at each, and a
photo of the banner.

### 5.7 Station-health alert

Bench mode, sensor at room temperature.

1. Start a watch every 5 s.
2. Unplug the breakout (all four wires) with the board running.
3. Expected: on the next loop line (within 5 s; this alert uses the current
   reading, not the history), `! REVISAR ESTACION`, `--.-C`, `----` and
   `HR --%` on the OLED, `sensor=false alerts=1000` in the log,
   `"sensor":{"ok":false,...}` with `null` values and `"id":"self"` active in
   the API.
4. Plug it back in. In bench mode the drivers are not probed again, so the
   readings may or may not come back on their own. Write down which, and
   whether the trends stay `unknown` or `stable` (no arrow drawn from the
   zeros of the failed reads). Then reset the board (EN) whether or not they
   came back, and check that the alert clears after boot. This reset also
   starts the 6 h dry period of the mold test (section 0.2): no more resets
   until mold has cleared.
5. Optional: boot with only the DHT11 or with the breakout unplugged and note
   `sensor: partial, missing ...` or `sensor: no AHT20, BMP280/BME280 or
   DHT11`.

Keep: the log around the unplug and the replug, the `.jsonl`, and a photo of
the banner.

### 5.8 Wi-Fi outage and stale samples

Bench mode.

1. Take a snapshot. Note the newest `ts`.
2. Switch off the router's Wi-Fi (or the access point the station uses) for
   **15 min**. Do not reset the board during this outage; step 6 does.
3. During the outage the serial log keeps printing a line every 5 s and the
   OLED keeps updating; the header still shows the IP (section 4, point 5).
4. Switch the Wi-Fi back on. The station reconnects on its own (the Wi-Fi
   task retries every 5 s). Note how long it takes for `/healthz` to answer.
5. Take a snapshot with `--hours 1`. Expected: samples continue through the
   outage without a gap in `ts` (one every 300 s, the newest one refreshed
   every 5 s), and
   every sample older than 660 s has `"stale": true`, including those measured
   before the outage (section 3.4).
6. Wi-Fi kept (0.4.1): switch the Wi-Fi off again and press EN. Expected:
   after 20 s `wifi: falling back to provisioning AP`, the OLED shows the
   setup AP, and the clock shows `~`. Switch the Wi-Fi back on. Expected:
   about 10 min after the boot, `wifi: retrying the saved network`, and the
   station joins the network with no new setup. A reset joins it at once.

Keep: the two snapshots, the outage start and end times, the reconnection
time, and for step 6 the time the station took to join again.

### 5.9 Battery divider and reading (owner only)

Read section 1 again. USB connected throughout.

1. Build the divider: 100 kΩ from the cell's + (through the charger's OUT+)
   to GPIO34, 100 kΩ from GPIO34 to GND, 100 nF from GPIO34 to GND. Common
   ground with the board.
2. Before connecting the cell, in bench mode, force bench mode so the API
   stays up with the cell connected:

   ```sh
   curl -H "Expect: 100-continue" -d "power=1" http://<ip>/api/v1/config
   ```

   The `Expect` header makes curl send the headers, wait about a second and
   then send the body in a later TCP segment, the way some browsers do: this
   is the split-POST check of 0.4.0 (section 3.6). Expected answer
   `{"saved":true,"restart":true}`. The station reboots, and
   `/api/v1/config` should show `"power_override":1`. If it still shows `0`,
   the body was lost: repeat without the header to carry on and write it down
   as a failure.
3. Connect the cell through the charger as section 1 and PINOUT.md describe.
   Measure the cell voltage with the multimeter at the cell terminals.
4. Expected in `/api/v1/now`: `"battery":{"present":true,"mv":...,"percent":...,"usb":false}`
   and `BAT nn%` on the OLED. Compare `battery.mv` with the multimeter (the
   README declares ±0.15 V for the ADC) and `percent` with the curve in
   `core/src/battery.rs` (3.30 V = 0 %, 3.55 V = 15 %, 3.65 V = 30 %, 3.75 V = 50 %,
   3.85 V = 70 %, 4.00 V = 90 %, 4.20 V = 100 %; ±10 %).
5. Repeat the comparison at two or three cell voltages if the cell is at
   different charge levels during the day. While the charger is charging,
   the cell reads higher than at rest: read the multimeter and the API at the
   same moment, and note whether it was charging.

The low-battery part of `self` (≤ 15 %) and the `ECO`/`SOS` modes are not
forced here; they show up at the end of the BO-T2 discharge.

Keep: a table of multimeter voltage, `battery.mv`, `percent` and the curve's
expected percent.

### 5.10 Battery mode (owner only)

1. With the cell still connected and the station in forced bench mode, set a
   short cycle so the API can be reached, and go back to automatic mode:

   ```sh
   curl -d "interval=60&publish=1&power=0" http://<ip>/api/v1/config
   ```

   The station reboots, sees the cell and enters battery mode: it measures,
   connects, serves the API for about 8 s, turns the OLED off and sleeps 60 s.
2. The log should end every wake with `sleep 60s`, and the next boot line
   should show `wake=Timer`.
3. Start the logger for the whole step, which keeps one row per wake and
   survives the sleep between windows:
   `python tools/barnowl_log.py <ip> --out docs/tests/data/<date>/battery.csv`.
   Over at least 10 wakes, record `awake_ms`, `power_mode`, `battery_days_left`
   and `autonomy_days`. Checks for 0.4.0 (section 3.6): `version` is `0.4.1`;
   `wakes` grows by one per row (every wake publishes with `publish=1`);
   `total_awake_s` grows by about the length of a wake; one `t=...` line per
   wake in the serial log.
4. One history entry per wake: in a window, take
   `api_snapshot.py <ip> --wait 120 --hours 1 --out ...` and count the samples
   since the battery mode started. Expected: one per wake, an interval plus
   the length of a wake apart, never two a second apart.
5. Onset across deep sleep: unplug the sensor breakout (its four wires; the
   cell stays as it is) and leave it out for at least three wakes. Every wake
   is a fresh boot, so the log shows `sensor: no AHT20, BMP280/BME280 or
   DHT11` (or `partial` with a DHT11 fitted) and the `self` alert. Take a
   snapshot in two different windows (`--wait 120`). Expected: `self` active
   in both, with the same `since`, equal to the `ts` of the first wake without
   the sensor (it used to move forward every wake). The snapshot line shows it
   as `alerts=self@<since>`.
6. Plug the sensor back. Expected: the next wake probes it (`sensor: ready`)
   and `self` clears on that wake.
7. To leave battery mode: disconnect the cell from the divider. Every wake is
   a fresh boot, so the next wake (or a reset) finds no cell and starts in
   bench mode, with the API up all the time. A configuration change posted
   during a publish window is applied after that window, with a reboot
   (section 3.1).

Keep: the logger CSV, the snapshots of steps 4 and 5, the log of two or
three wakes (one with the sensor unplugged), and a photo of the OLED during a
wake.

### 5.11 Rain alert (optional)

Rain needs 2.1 h of history in the 3 h window, in bench mode as in battery
mode (section 3.3). Two ways to see it:

- **Weather:** in bench or battery mode with the default 300 s interval for a
  day, hoping for a front. Note the weather station's pressure trend
  alongside.
- **Altitude step:** leave the station at one height for at least 3 h, then
  carry it up about 18 m (5–6 floors, ≈ 2.1 hPa less) and leave it there. In
  bench mode this needs USB power that moves with it (a power bank). The
  alert should fire right after the step (within about 10 s in bench
  mode, on the first wake in battery mode). Bringing it back down clears it.
  Weather changes during the test add to or subtract from the step: note the
  weather station's pressure.

The rule itself is covered by host tests in `core` (`rain_needs_a_sustained_three_hour_drop`,
`stable_pressure_does_not_trigger_rain`, `rain_hysteresis_keeps_the_banner_after_the_drop_slows`,
`rain_can_fire_in_bench_mode`, `pressure_drop_needs_coverage`).

## 6. Restore the defaults

In bench mode (no cell connected, or `power=1`):

```sh
curl -d "interval=300&publish=3&power=0" http://<ip>/api/v1/config
```

If the station is stuck in battery mode with a configuration it cannot leave,
erase the storage partition (section 5.2, step 3) and provision it again.

These are the settings BO-T2 runs with ([autonomy-test.md](../autonomy-test.md)).

## 7. What goes into the report

Copy [`YYYY-MM-DD-sensor-bateria.md`](YYYY-MM-DD-sensor-bateria.md) to
`docs/tests/<date>-sensor-bateria.md`, put the captures and photos in
`docs/tests/data/<date>/`, and fill in every table. A step that was not done
stays in the report as "not done" with the reason. Numbers that were not
measured are not written.
