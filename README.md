# barnowl

**A battery-powered environmental station that warns before it matters.**

[![CI](https://github.com/techmiguel/barnowl/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/techmiguel/barnowl/actions/workflows/ci.yml)
[![hw-verify](https://github.com/techmiguel/barnowl/actions/workflows/hw-verify.yml/badge.svg?branch=main)](https://github.com/techmiguel/barnowl/actions/workflows/hw-verify.yml)
[![Release](https://img.shields.io/github/v/release/techmiguel/barnowl)](https://github.com/techmiguel/barnowl/releases/latest)
[![no_std](https://img.shields.io/badge/rust-no__std%20bare--metal-orange)](core/src/lib.rs)
[![License](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue)](#license)

Bare-metal Rust (`no_std`, no operating system) firmware for a classic ESP32
with a 0.96" OLED. It measures temperature, humidity and pressure, decides
four alerts on the chip (rain likely, mold risk, extreme cold, check the
station), shows them on the display, serves them on the local network, and
keeps measuring when the network is gone. No cloud, no phone, no external
forecast.

<!-- BO-D1: photo of the station on the shelf, and of the OLED showing an alert banner. -->

| | |
|---|---|
| **Firmware** | [v0.4.1](https://github.com/techmiguel/barnowl/releases/latest): merged image, ELF and SHA-256 sums, built by CI from the tag ([changes](CHANGELOG.md)) |
| **Decision logic** | `barnowl-core`: `no_std`, no dependencies, no `unsafe`; 82 unit tests, 18 property tests and a replayed day on the host, on every push |
| **Tested on the board** | Boot, OLED, provisioning AP and DHCP, API, persisted configuration, deep sleep, flash journal (devkit, without sensor or cell) |
| **Not yet tested on the board** | Real AHT20/BMP280, the cell and its divider, SNTP, autonomy, and every change in 0.4.0 and 0.4.1: bench test in progress, started on the v0.4.0 image and continued on v0.4.1 ([protocol](docs/tests/sensor-battery-protocol.md)) |
| **Low-power board** | [barnowl-lp](hardware/README.md): KiCad 10 design, kicad-verify fab gate PASS, ~15–17 µA asleep **estimated**. Not fabricated |

Contents: [quick start](#1-quick-start) · [how it works](#2-how-it-works) ·
[hardware](#3-hardware) · [alerts](#4-alerts-and-rules) ·
[energy](#5-energy-and-autonomy) · [bench results](#6-bench-results) ·
[API](#7-local-api) · [build](#8-build-and-flash-from-source) ·
[tests](#9-tests) · [layout](#10-layout) · [limits](#11-honest-limits)

---

## 1. Quick start

You need the board (section 3), a USB cable and
[espflash 3.3](https://github.com/esp-rs/espflash/releases/tag/v3.3.0)
(not 4.x: its bootloader needs ESP32 rev 3).

```sh
# from the latest release: barnowl-v0.4.1.bin and SHA256SUMS
sha256sum -c SHA256SUMS --ignore-missing
espflash write-bin --chip esp32 --port /dev/ttyUSB0 0x0 barnowl-v0.4.1.bin
espflash monitor --chip esp32 --port /dev/ttyUSB0
```

On Windows the port is `COM4` or similar, and `certutil -hashfile
barnowl-v0.4.1.bin SHA256` prints the hash to compare with the line in
`SHA256SUMS`. The image holds bootloader, partition table
and application and goes at `0x0`; it stops before the `storage` partition,
so the journal and the configuration survive an update.

1. With no network configured the station opens the access point
   **`barnowl-setup`**. Join it and open `http://192.168.4.1/`.
2. Enter the network name, password and time zone; the form also sends your
   browser's clock. The station restarts and joins your network.
3. Its address appears in the serial log and on the OLED header. Open it in a
   browser for the dashboard, or `curl http://<ip>/api/v1/now`.

On USB without a cell the station stays awake (bench mode). With a cell on
the divider it measures, publishes every third wake and deep-sleeps.

## 2. How it works

```mermaid
flowchart LR
    A[RTC wake] --> B[load journal:<br/>config, stats,<br/>last 288 samples]
    B --> C[measure:<br/>AHT20 + BMP280,<br/>cell voltage]
    C --> D[decide:<br/>4 alerts, trends,<br/>power mode]
    D --> E[append to the<br/>flash journal]
    E --> F{publish<br/>wake?}
    F -- yes --> G[Wi-Fi, SNTP,<br/>HTTP for 8 s]
    F -- no --> H[OLED off,<br/>deep sleep]
    G --> H
    H --> A
```

Every wake is a fresh boot. The flash journal (20-byte records with a CRC,
about ten days) is the station's memory: the history, the alert onsets and
the power mode are rebuilt from it each time. Flash is written only before
the radio starts, because on this dual-core ESP32 a flash write with Wi-Fi
active is lost silently.

All decisions live in `core/`, a `no_std` crate with no dependencies that
runs on the host; the firmware in `src/` moves bytes between it and the
hardware. The reasoning behind each choice (esp-hal 0.23, the record format,
how an alert onset is defined, hysteresis, HTTP without a cloud) is in
**[docs/design.md](docs/design.md)**.

To watch the rules work without a board, replay a synthetic day (a cold
front, a humid night, a cold dawn, a sensor that drops out) through the same
code:

```sh
cargo +stable run -p barnowl-core --example replay --target x86_64-unknown-linux-gnu
```

---

## 3. Hardware

| Part | Model / note |
|---|---|
| Board | Ideaspark ESP32-D0WD **rev 1.0** (classic), 4 MiB flash, USB-CH340, integrated 0.96" OLED |
| Display | SSD1306 128x64, I2C `0x3C` |
| Sensor | AHT20 + BMP280 4-pin breakout: AHT20 `0x38` (±0.3 °C, ±2 %RH), BMP280 `0x76`/`0x77` (±1 hPa) |
| DHT11 (optional) | Humidity backup on GPIO4 (±5 %RH, ±2 °C), used when the AHT20 humidity is missing or saturated |
| Power | 3.7 V Li-ion/LiPo cell with protection + TP4056 charger; divider 100 kΩ/100 kΩ + 100 nF to GPIO34. The on-board battery connector varies by board revision (see [PINOUT.md](PINOUT.md#ideaspark-on-board-battery-connector-revision-dependent)) |
| Button | GPIO33, reserved (not used by the firmware yet) |
| Serial | UART0, 115200 baud |

Full wiring: **[PINOUT.md](PINOUT.md)**.

**Why esp-hal 0.23.** esp-hal 1.x and the espflash 4.x bootloader require
ESP32 rev 3.0; this devkit is rev 1.0. The firmware uses esp-hal 0.23.1, the
last line that runs on it, and the release image is built with espflash 3.3.
The same image runs on rev 3 silicon.

**barnowl-lp.** A low-power board for the station (ESP32-WROOM-32E rev 3,
USB-C with LiPo charging, 2 µA regulator, sensors on a slotted corner away
from the module's heat, peripheral rail switched off in deep sleep by
GPIO25). The firmware drives GPIO25 at boot; on the devkit the pin is
unconnected, so nothing changes there. It is a demonstration design, not
fabricated and not tested: see [hardware/README.md](hardware/README.md).

---

## 4. Alerts and rules

Each alert has a written condition, served verbatim by the API, a banner for
the OLED and an onset time.

| Alert | Fires when | Clears when |
|---|---|---|
| **Rain likely** (`rain`) | pressure falls ≥ 1.5 hPa over a moving 3 h window | the drop is < 0.8 hPa |
| **Mold risk** (`mold`) | mean humidity ≥ 70 % over 6 h | the mean is < 65 % |
| **Extreme cold** (`cold`) | temperature ≤ 3.0 °C | temperature > 5.0 °C |
| **Check the station** (`self`) | sensor not responding, or battery ≤ 15 % | sensor back and battery > 15 % |

- **Coverage.** A window needs samples spanning 70 % of it before it may have
  an opinion, so a reboot cannot invent rain from two samples.
- **Onset.** `since` is where the evidence starts: the start of the window for
  rain and mold, the first matching sample for cold and station health.
- **Banner priority.** Station health > cold > rain > mold. The banner goes
  in the bottom strip, inverted, before any number.
- **Trends.** Latest reading against one hour ago (three hours for pressure),
  deadbands ±0.3 °C, ±2 %RH, ±0.3 hPa. A failed reading is never a reference,
  nor is one older than twice that time.
- **Pressure** is absolute station pressure, shown in whole hPa: the declared
  error (±1 hPa) does not justify tenths. The API gives hundredths.
- **Time.** SNTP (`pool.ntp.org`) when there is a network. Without it the last
  known time is restored and the screen marks it `~`; the devkit has no
  32 kHz crystal and its RC clock drifts.

**Power modes.**

| Mode | When | What changes |
|---|---|---|
| normal | battery > 25 % | configured interval (300 s), publish every 3rd wake |
| eco | battery ≤ 25 %, until it is back to 30 % | interval ×2, Wi-Fi every 6th wake (once an hour by default), `ECO` on screen |
| survival | battery ≤ 12 %, until it is back to 17 % | interval ×4, Wi-Fi every 12th wake (every 4 h by default), `SOS` on screen |
| bench | USB without a cell, or no Wi-Fi configured | never sleeps, HTTP all the time, measures every 5 s, one history entry per interval |
| provisioning | no credentials, or the saved network failed (10 min, then it is tried again) | open AP `barnowl-setup`, DHCP and setup form |

---

## 5. Energy and autonomy

The station estimates its own autonomy from a declared duty-cycle model:

```
awake_fraction = awake_ms / (interval_s * 1000)
I_avg = awake_fraction * I_awake + (1 - awake_fraction) * I_sleep
days  = capacity_mAh * battery_% / 100 / I_avg / 24
```

`awake_ms` is the firmware's own moving average of whole wakes, HTTP window
included. The currents are configuration values (`awake_ma`, `sleep_ua`), so
the estimate is only as good as what is declared; the API exposes them.

| | Devkit (Ideaspark) | barnowl-lp |
|---|---|---|
| Sleep current | ~20 mA **estimated** (AMS1117 + CH340 always on); measured: _not yet measured (BO-T2)_ | ~15–17 µA **estimated** from datasheets ([DESIGN.md](hardware/DESIGN.md)); not fabricated |
| Awake current (radio on) | 90 mA **declared** default; measured: _not yet measured (BO-T2)_ | not built |
| Publishing wake | _not yet measured (BO-T2)_ | not built |
| Quiet wake (no radio) | _not yet measured (BO-T2)_ | not built |
| Mean wake, from `power.total_awake_s` | _not yet measured (BO-T2)_ | not built |
| Autonomy, 2000 mAh, 300 s | ~4 days **modelled**; measured over 72 h: _not yet measured (BO-T2)_ | ~3 months **estimated** ([DESIGN.md](hardware/DESIGN.md)); not built |

With the devkit the sleep current alone empties a 2000 mAh cell in about four
days: **three weeks cannot be promised on that board**, and the firmware says
so instead of pretending. The barnowl-lp board is the answer on paper; its
figures stay estimates until it is built and measured.

The procedure for the measurements, a logger that survives the station's sleep
and network cuts, and a script that compares the measured drain with the
model are in [docs/autonomy-test.md](docs/autonomy-test.md) and `tools/`.

---

## 6. Bench results

<!-- BO-T1 / BO-T2: replace each "pending" with the value and link the report in docs/tests/. -->

| Check | Result |
|---|---|
| Temperature against a reference thermohygrometer, 1 h | _pending (BO-T1)_ |
| Humidity against the reference, 1 h | _pending (BO-T1)_ |
| Pressure against the nearest weather station, corrected to altitude | _pending (BO-T1)_ |
| Cold alert raised and released (≤ 3 °C, > 5 °C) | _pending (BO-T1)_ |
| Mold alert raised and released | _pending (BO-T1)_ |
| Station-health alert with the sensor unplugged | _pending (BO-T1)_ |
| Keeps measuring through a Wi-Fi outage; backlog served as `stale` | _pending (BO-T1)_ |
| Deep-sleep current, publishing wake, quiet wake | _pending (BO-T2)_ |
| 72 h on the cell: measured drain against the model | _pending (BO-T2)_ |

The protocol, with what the code says should happen at each step, is
[docs/tests/sensor-battery-protocol.md](docs/tests/sensor-battery-protocol.md);
reports go next to it, from the
[template](docs/tests/YYYY-MM-DD-sensor-bateria.md).

---

## 7. Local API

HTTP/1.1 on the home network, unauthenticated (see
[SECURITY.md](SECURITY.md)). In battery mode it answers only during the 8 s
publish window.

| Method | Path | Returns |
|---|---|---|
| GET | `/` | Dashboard, refreshed every 30 s |
| GET | `/api/v1/now` | Current state: readings, battery, trends, alerts with onsets, power and network |
| GET | `/api/v1/history?hours=6` | Samples of the last 1–24 h, each flagged `stale` when old |
| GET, POST | `/api/v1/config` | Effective configuration; form to change it (the station restarts) |
| GET, POST | `/setup` | Provisioning form |
| GET | `/healthz` | `ok` |

```bash
curl http://192.168.1.50/api/v1/now
```

Every field, the error codes and the configuration ranges are in
**[docs/api.md](docs/api.md)**. Messages are Spanish because the station
lives in a Spanish-speaking home; identifiers are English.

---

## 8. Build and flash from source

```powershell
# once
rustup toolchain install stable
espup install --targets esp32

cargo build --release
espflash flash --chip esp32 --port COM4 --baud 460800 -T partitions.csv `
  target/xtensa-esp32-none-elf/release/barnowl
espflash monitor --chip esp32 --port COM4 --baud 115200
```

`rust-toolchain.toml` pins the `esp` toolchain. On Windows without Visual
Studio, host build scripts need a linker plus the MSVC CRT and Windows SDK
(this checkout was developed with `lld-link` and libraries fetched by `xwin`;
that setup is machine-local). With Visual Studio Build Tools the normal MSVC
linker is enough.

`partitions.csv` keeps the last 64 KiB for the station:

```
factory  0x010000  0x3E0000   (3.8 MiB application)
storage  0x3F0000  0x010000   (A/B state + 14-sector journal)
```

Use espflash 3.3. The 4.x bootloader is built for rev 3.0 and this board will
not boot with it (`chip revision check failed`).

If the Wi-Fi credentials are wrong, the station returns to the provisioning
access point after 20 s in bench mode, or after six failed publish wakes on
battery. The saved network is kept: the station tries it again after 10 minutes
or on a reset. There is no mDNS: find the address in the serial log, on the OLED
or in the router.

---

## 9. Tests

| Suite | Where | What |
|---|---|---|
| Unit tests (82) | `core/src/*.rs` | CRC and record packing, the ring and its windows, trends, Li-ion curve, modes and hysteresis, autonomy, all four alerts with their hysteresis and onsets, BME280 compensation against the datasheet example, AHT20 and DHT11 decoding, dates, configuration and statistics formats, HTTP framing and forms |
| Property tests (18) | `core/tests/properties.rs` | Formats roundtrip and reject any single flipped bit, decoders never panic on arbitrary bytes, the ring keeps order, rising pressure never means rain, and restoring alerts from the journal on every wake matches a station that never sleeps |
| Replay | `core/examples/replay.rs` | 24 synthetic hours through the rules, printed as the alert timeline |
| Bench tools (17) | `tools/test_tools.py` | Logger, autonomy comparison and snapshot summary against a fake station; journal decoding from a storage image |
| Firmware build | CI | `cargo build --release` for `xtensa-esp32-none-elf`, image size in the summary |
| Board design | CI (`hw-verify`) | kicad-verify fab gate on `hardware/` |

```bash
cargo +stable test -p barnowl-core --target x86_64-unknown-linux-gnu
python3 -m unittest discover -s tools -p "test_*.py"
```

Checked on the devkit (without sensor or cell): boot, I2C scan,
OLED; missing sensor raises the `self` alert without crashing; access point
and DHCP (a Windows laptop got `192.168.4.50`); the dashboard and every API
endpoint; a configuration change applied, rebooted and persisted; timer deep
sleep with the clock advancing and the history recovered from the journal.

---

## 10. Layout

```
core/                     barnowl-core: pure logic, no hardware
  src/alerts.rs           rules, hysteresis, priority, onsets
  src/history.rs          288-sample ring, windows and coverage
  src/trend.rs            rising / falling / stable
  src/battery.rs          Li-ion curve, power modes, autonomy model
  src/sample.rs           20-byte record + CRC
  src/config.rs           CRC-protected configuration and statistics
  src/aht20.rs bme280.rs dht11.rs   sensor byte decoding
  src/http.rs             request framing, form decoding, JSON escaping
  src/fmt.rs              numbers and dates without alloc
  tests/properties.rs     property tests
  examples/replay.rs      a synthetic day through the rules
src/                      firmware
  main.rs                 one wake: measure, decide, persist, show, publish, sleep
  sensor.rs dht11.rs      I2C and single-wire drivers
  storage.rs              flash journal and state
  net.rs                  Wi-Fi, SNTP, HTTP, DHCP, provisioning
  display.rs              SSD1306 and the 128x64 layout
  pending.rs timebase.rs  RTC slow memory across resets; wall clock
tools/                    bench logger, autonomy comparison, API snapshots, journal dump
docs/                     design, API, autonomy test, bench protocol and reports
hardware/barnowl-lp/      KiCad 10 low-power board (design only)
```

---

## 11. Honest limits

- It is not a weather forecast: the rain alert comes from the physics of its
  own pressure, with hours of margin, not from an external model.
- It is not a laboratory instrument: it declares ±0.3 °C, ±2 %RH and ±1 hPa;
  the battery ADC is approximate (±0.15 V) and the Li-ion curve ±10 %.
- Three weeks of autonomy are **not** achievable on the devkit; the firmware
  declares its cost and keeps the sleep current configurable.
- When one quantity is missing, the API reports all three as `null` (one
  validity flag per record).
- The provisioning AP is open and the API is unauthenticated: it is a station
  for a trusted home network ([SECURITY.md](SECURITY.md)).
- No OTA: flash over USB.

---

## License

MIT OR Apache-2.0, at your option. See [LICENSE-MIT](LICENSE-MIT) and
[LICENSE-APACHE](LICENSE-APACHE). Contributions: [CONTRIBUTING.md](CONTRIBUTING.md).
