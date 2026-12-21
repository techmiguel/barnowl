# barnowl

A battery-powered environmental station that warns before it matters.

Bare-metal Rust (`no_std`, no operating system) firmware for a classic ESP32
with an integrated 0.96" SSD1306 OLED. It measures temperature, humidity and
pressure, decides four alerts on the chip, shows them on the display, publishes
them on the local network, and keeps measuring when the network is gone. No
cloud, no phone, no external forecast.

This repository contains the firmware, the pinout, the partition table and the
host tests for the pure decision logic.

---

## 1. Hardware

| Part | Model / note |
|---|---|
| Board | ESP32-D0WD rev1.0 (classic), 4 MiB flash, USB-CH340, integrated 0.96" OLED |
| Display | SSD1306 128x64, I2C, address `0x3C` |
| Sensor | AHT20 + BMP280 4-pin breakout (VDD, GND, SDA, SCL) |
| AHT20 | `0x38`, temperature ±0.3 °C, relative humidity ±2 %RH |
| BMP280 | `0x76` (SDO to GND) or `0x77` (SDO to VDD), pressure ±1 hPa |
| DHT11 (optional) | Humidity backup on GPIO4, 3.3 V logic, ±5 %RH / ±2 °C; used when the AHT20 humidity is missing or saturated |
| Power | 3.7 V Li-ion/LiPo cell + TP4056 charger; the on-board Ideaspark battery connector varies by revision — newer manuals include USB charging, older boards need an external charger and regulator (see [PINOUT.md](PINOUT.md#ideaspark-on-board-battery-connector-revision-dependent)) |
| Button | Optional on GPIO33 (not used by firmware 0.3) |
| Serial | UART0, 115200 baud, GPIO1 TX / GPIO3 RX |

The board is an **ESP32 rev1.0**, not a rev3.0. That matters: `esp-hal` 1.x
dropped support for revisions below v3.0. This firmware therefore uses
**esp-hal 0.23.1**, the last line that runs on this silicon. The bootloader
shipped by `espflash` 4.x also requires rev3.0; flash with **espflash 3.3** (or
supply a bootloader built for rev1). See section 3.

**ESP32 rev 3 (barnowl-lp board, ESP32-WROOM-32E).** The same build and the
same espflash 3.3 image also target rev 3 silicon: esp-hal 0.23 and its
bootloader support every revision, so one image serves both boards. On rev 3
alone, espflash 4.x and esp-hal 1.x become possible; that migration is not done,
because it would drop the rev 1 devkit. The barnowl-lp board adds one pin:
GPIO25, driven low at boot, powers the OLED, the I2C pull-ups and the DHT11
(see [hardware/DESIGN.md](hardware/DESIGN.md)). On the devkit GPIO25 is
unconnected, so the devkit with its perfboard and battery, the setup the
station is built on, behaves as before. The barnowl-lp board is a
demonstration design and has not been built, so this is not tested on rev 3
hardware.

Full pinout: **[PINOUT.md](PINOUT.md)**.

---

## 2. What it does

- Wakes on a timer, measures, and goes back to sleep. The interval is
  configurable (300 s by default) and the cost of each wake is declared.
- Shows the three values, their trend (rising/falling/stable), the battery state
  with estimated days left, and a pressure sparkline for the last few hours.
- Optional DHT11 humidity backup on GPIO4: if the AHT20 humidity is absent or
  saturated, the DHT11 supplies humidity (and temperature when the AHT20 is
  missing). A healthy AHT20 remains the primary sensor.
- Once associated, the OLED header shows the station's IPv4 address in place of
  the identity block (in AP mode it shows `AP 192.168.4.1`), so the station can
  be found on the LAN without a serial console.
- When something is happening, the bottom strip of the display becomes an
  inverted banner with the alert **before** any number.
- Four alerts, each with an explicit, auditable condition:
  1. **Rain likely**: pressure falls ≥1.5 hPa over a moving 3 h window.
  2. **Mold risk**: mean humidity ≥70 % for 6 h.
  3. **Extreme cold**: temperature ≤3.0 °C; released above 5.0 °C.
  4. **Check the station**: sensor not responding, or battery ≤15 %.
- Publishes on the local network over HTTP: `/api/v1/now`,
  `/api/v1/history`, `/api/v1/config`, `/` (dashboard) and `/setup`
  (provisioning).
- Writes every measurement to a CRC-protected flash journal; on boot it
  recovers history, configuration and wall-clock state.
- If the network disappears it keeps measuring. When it returns, backlog older
  than two intervals is served with `"stale": true`.
- If the battery gets low it enters `eco` mode (≤25 %) or `survival` mode
  (≤12 %): fewer measurements, fewer publications, announced on screen and in
  the API.

---

## 3. Build and flash

### Toolchain

```powershell
# once
rustup toolchain install stable
espup install --targets esp32
```

The project pins `rust-toolchain.toml` to `esp`. On Windows without Visual
Studio, host build scripts need a linker plus the MSVC CRT and Windows SDK;
this checkout was developed with `lld-link` and libraries fetched by `xwin`.
That setup is machine-local and is not committed. On a machine with Visual
Studio Build Tools, the normal MSVC linker is enough.

```powershell
cargo build --release
```

The binary lands at
`target/xtensa-esp32-none-elf/release/barnowl`.

### Flash (important: espflash 3.3)

```powershell
espflash flash --chip esp32 --port COM4 --baud 460800 `
  -T partitions.csv `
  target/xtensa-esp32-none-elf/release/barnowl
```

`partitions.csv` reserves the last 64 KiB for the journal and the state store:

```
factory  0x010000  0x3E0000   (3.8 MiB application)
storage  0x3F0000  0x010000   (A/B state + 14-sector journal)
```

Do not use `espflash` 4.x with its default bootloader: it is built for ESP32
rev3.0 and this board will not boot (`chip revision check failed`). Either use
3.3 or provide a rev1-compatible bootloader.

Monitor:

```powershell
espflash monitor --chip esp32 --port COM4 --baud 115200
```

---

## 4. First boot and provisioning

With no Wi-Fi credentials the station **stays awake** and raises an open access
point:

```
SSID: barnowl-setup
http://192.168.4.1/
```

The ESP32 runs its own DHCP server (leases in `192.168.4.50–200`). Open the
form, enter SSID, password and time zone; the clock is set from the browser
epoch and the station reboots to join the home network.

If the credentials are wrong it returns to the provisioning AP after 20 s in
bench mode, or after six publication attempts in battery mode.

Once the station is on the network, its IP appears in the serial log and in the
API. There is no mDNS in this version: check the log or the router.

---

## 5. Local API

All endpoints are HTTP/1.1, unauthenticated, intended for the home LAN.

| Method | Path | Returns |
|---|---|---|
| GET | `/` | HTML dashboard, refreshed every 30 s |
| GET | `/api/v1/now` | Current state as JSON |
| GET | `/api/v1/history?hours=6` | Samples (1–24 h), with `stale` |
| GET | `/api/v1/config` | Effective configuration, no password |
| POST | `/api/v1/config` | Form `interval`, `publish`, `tz`, `capacity`, `sleep_ua`, `awake_ma`, `power`; reboots |
| GET | `/setup` | Provisioning form |
| POST | `/setup` | `ssid`, `pass`, `tz`, `epoch` |
| GET | `/healthz` | `ok` |

Example:

```bash
curl http://192.168.4.1/api/v1/now
```

```json
{
  "station": "barnowl",
  "version": "0.3.1",
  "now": 1797193538,
  "time_synced": false,
  "sensor": {
    "ok": false,
    "temp_c": null,
    "rh_pct": null,
    "pressure_hpa": null,
    "error": { "temp_c": 0.3, "rh_pct": 2.0, "pressure_hpa": 1.0 }
  },
  "battery": { "present": false, "mv": null, "percent": null, "days_left": null, "usb": true },
  "trends": { "temp": "stable", "rh": "stable", "pressure": "stable" },
  "alerts": [
    { "id": "rain", "name": "lluvia", "active": false, "since": 0, "condition": "presion cae >= 1.5 hPa en 3 h (ventana movil)" },
    { "id": "mold", "name": "moho", "active": false, "since": 0, "condition": "humedad media >= 70 % durante 6 h" },
    { "id": "cold", "name": "frio", "active": false, "since": 0, "condition": "temperatura <= 3.0 C; se retira a > 5.0 C" },
    { "id": "self", "name": "estado", "active": true, "since": 1797193174, "condition": "sensor sin respuesta o bateria <= 15 %" }
  ],
  "power": { "mode": "normal", "interval_s": 300, "awake_ms": 64835, "autonomy_days": null },
  "network": { "state": "ap", "ip": "192.168.4.1" }
}
```

`history` returns an array of compact objects:

```json
{"ts":1797193523,"iso":"2026-12-13T20:25:23Z","temp_c":21.4,"rh_pct":48.2,
 "pressure_hpa":1013.2,"battery_mv":3980,"alerts":0,"stale":false}
```

`stale` is true when the sample is older than two intervals + 1 minute. It is
the explicit way of saying "this was measured while the network was gone"
instead of pretending it is fresh.

The on-device and API message strings are Spanish because the station lives in
a Spanish-speaking home; code, documentation and API identifiers are English.

---

## 6. Rules and decisions

- **Windows**: rain 3 h; mold 6 h; trends 1 h (pressure 3 h). A window needs at
  least 70 % coverage before it is allowed to have an opinion, so a reboot
  cannot invent an alert from two samples.
- **Hysteresis**: rain clears below 0.8 hPa of drop; mold clears below 65 %
  mean humidity; cold clears above 5 °C. The station-health alert clears when
  the sensor returns and the battery is above 15 %.
- **Banner priority**: station health > cold > rain > mold.
- **Trends**: temperature ±0.3 °C, humidity ±2 %, pressure ±0.3 hPa.
- **Pressure**: displayed as absolute station pressure in whole hPa. The
  declared error (±1 hPa) does not justify tenths; the API exposes hundredths.
- **Time**: the ESP32 RTC is set by SNTP (`pool.ntp.org`) when there is a
  network. Without a network the last known time is restored and the screen
  marks it with `~`; the API reports `time_synced: false`. This board has no
  32 kHz crystal: RC-oscillator drift is real and declared.
- **Data**: the journal stores 20 bytes per sample (CRC-16/CCITT). 14 sectors of
  4 KiB give 2,856 records, about 10 days at 5 min. RAM keeps the newest 288
  samples (24 h at 5 min) for the screen and API.
- **State**: config + statistics in two alternating CRC-protected sectors. It is
  written at most once per hour or on a configuration change, not on every
  wake.
- **Flash safety**: flash is written only **before** the radio is initialized.
  On this dual-core ESP32, writing flash while Wi-Fi is active silently loses
  writes. Configuration changes are staged in RTC slow memory, the station
  reboots, and the next boot writes them to flash before Wi-Fi starts.

---

## 7. Energy and autonomy

Declared duty-cycle model (not yet measured with a cell):

```
awake_fraction = awake_ms / (interval_s * 1000)
I_avg = awake_fraction * I_awake + (1 - awake_fraction) * I_sleep
days = capacity_mAh * battery_% / 100 / I_avg / 24
```

Defaults in `Config`:

- capacity: 2000 mAh
- `awake_current_ma`: 90 mA (including the radio when publishing)
- `sleep_current_ua`: **20,000 µA** (20 mA) for the devkit with AMS1117 + CH340
- interval: 300 s

As shipped, the devkit's 20 mA sleep current eats the cell in about 4 days:
**three weeks cannot be promised with this board**. To approach the target, use
a bare ESP32-WROOM module or a low-quiescent-current regulator (HT7333 ≈ 4 µA,
or a DC/DC with enable), turn the OLED off during sleep (the firmware does), and
set `sleep_current_ua` to ~50. With 50 µA and the same work the model gives tens
of days; the final number must be measured with a multimeter and declared,
ugly or not.

The firmware measures how long every wake lasts, from `main` to deep sleep
(HTTP window included), and the displayed autonomy uses a moving average of
that time over all wakes, publishing and quiet. The average lives in RTC
memory across deep sleep and reaches flash at most once per hour, before the
radio starts. `/api/v1/now` exposes `awake_ms` for the current wake up to the
end of its measurement. In bench mode (USB, no cell) `awake_ms` is time since
boot, not a single wake, and it does not feed the average.

Measured currents, wake lengths and autonomy: **not yet measured**. The
procedure, a logger for `/api/v1/now` that survives the station's sleep and
network cuts, and a script that compares the measured drain with this model are
in [docs/autonomy-test.md](docs/autonomy-test.md) and `tools/`. Note that the
API's `awake_ms` stops before the 8 s HTTP window of a publishing wake; the
comparison script accounts for it.

---

## 8. Modes

| Mode | When | What changes |
|---|---|---|
| normal | battery > 25 % | configured interval |
| eco | battery ≤ 25 % | interval ×2, publish every 2nd wake, banner `ECO` |
| survival | battery ≤ 12 % | interval ×4, publish every 4th wake, banner `SOS` |
| bench | USB without a cell, or no Wi-Fi configured | never sleeps; continuous HTTP; measures every 5 s, keeps one history entry per interval |
| provisioning | no credentials | open AP `barnowl-setup`, DHCP and setup form |

In battery mode the display is turned off before sleeping and reinitialized on
wake. In bench mode it stays on.

The journal is written **before** the radio is initialized. In battery mode that
means one persisted sample per wake. In bench mode, with the radio on all the
time, only the first measurement of each boot is persisted; the rest lives in
RAM for the screen and API. This is deliberate: on this dual-core ESP32,
writing flash with Wi-Fi active silently loses writes.

Configuration changes are staged in RTC slow memory, the station resets, and the
next boot writes them to flash before starting the radio. That is why
`POST /api/v1/config` returns `restart: true`. In battery mode the API only
answers during a publish window; a change posted then is staged and applied
when that window closes.

---

## 9. Tests

Pure logic (host, no hardware):

```powershell
cargo +stable-x86_64-pc-windows-msvc test -p barnowl-core --target x86_64-pc-windows-msvc
```

67 tests cover: CRC and sample packing, history ring, windows and coverage,
trends, Li-ion curve, autonomy, thresholds and hysteresis for all four alerts,
BME280 compensation against the datasheet example, AHT20 (20-bit values + CRC),
DHT11 checksum/decoding, date/time formatting, and configuration serialization.

On hardware (ESP32 rev1 board, no sensor and no cell):

- boot, I2C scan, OLED `0x3C`, display and page flush;
- missing sensor ⇒ `self` alert and `--` values, no crash;
- AP `barnowl-setup`, real DHCP (Windows obtained `192.168.4.50`);
- `GET /`, `/api/v1/now`, `/api/v1/history?hours=1`, `/api/v1/config`,
  `POST /api/v1/config` (interval change applied, rebooted and persisted);
- timer deep sleep: `wake=Timer`, RTC time +60 s, history and `boot_count`
  recovered from the journal;
- journal append/read with CRC (14 sectors, A/B state).

Still pending hardware: a real AHT20/BMP280, a cell and battery divider, SNTP
against an Internet-connected network, and the three-week autonomy measurement.
The procedure for the sensor, battery and alert test is in
[docs/tests/sensor-battery-protocol.md](docs/tests/sensor-battery-protocol.md),
with a report template next to it; `tools/api_snapshot.py` saves what the API
serves for those reports.

Bench tools (host, Python 3.8+, standard library only), against a fake station:

```bash
python3 -m unittest discover -s tools -p "test_*.py"
```

---

## 10. Layout

```
core/                 pure logic, no hardware (67 tests)
  aht20.rs            AHT20 decoding + CRC
  bme280.rs           BME280/BMP280 compensation
  dht11.rs            DHT11 checksum + integer/tenths decoding
  alerts.rs           rules, hysteresis, priority
  battery.rs          Li-ion curve, modes, autonomy
  config.rs           CRC-protected config/state
  history.rs          288-sample ring
  sample.rs           20-byte record + CRC
  fmt.rs              dates, times and numbers without alloc
src/
  main.rs             one wake: measure, decide, persist, show, publish, sleep
  board.rs            pins and constants
  display.rs          SSD1306 + 128x64 layout
  dht11.rs            DHT11 single-wire driver on GPIO4
  sensor.rs           AHT20 + BMP280 (BME280/DHT11 fallbacks)
  storage.rs          flash journal and state
  net.rs              Wi-Fi, SNTP, HTTP, DHCP, provisioning
  pending.rs          RTC-staged config across a reset
  timebase.rs         RTC + wall-clock handling
tools/
  api_snapshot.py     saves /api/v1/now, history and config for bench reports
  barnowl_log.py      logs /api/v1/now to CSV for the autonomy test
  barnowl_autonomy.py compares the logged drain with the duty-cycle model
  test_tools.py       tests of the log and autonomy tools against a fake station
docs/
  autonomy-test.md    how to measure consumption and autonomy
  tests/              sensor, battery and alert protocol and report template
partitions.csv        factory 3.8 MiB + storage 64 KiB
PINOUT.md             wiring
```

---

## 11. One-minute demo

1. Put the station on a shelf, with the cell and no cable.
2. The screen wakes, showing values, trends and days left.
3. Cut the Wi-Fi in front of the visitor: the station keeps measuring and
   showing.
4. With pressure falling, the bottom strip shows `LLUVIA PROBABLE`; the alert
   was born inside the chip.
5. Leave it there. Weeks later it is still alive and the history can be queried.

---

## 12. Honest limits

- It is not a weather forecast: the rain alert comes from the physics of its own
  pressure, with hours of margin, not from an external model.
- It is not a laboratory instrument: it declares ±0.3 °C, ±2 %RH and ±1 hPa; the
  battery ADC is approximate (±0.15 V) and the Li-ion curve is ±10 %.
- Three weeks of autonomy is **not** achievable with the devkit and its
  regulator; the firmware declares the cost and keeps the sleep-current
  parameter configurable.
- The provisioning AP is open and unauthenticated. It is a temporary
  commissioning network, not something to leave running.
- No OTA or remote update. Flash over USB.
- The GPIO33 button is reserved; firmware 0.3 wakes only on the timer.

---

## License

MIT OR Apache-2.0. See [LICENSE-MIT](LICENSE-MIT) and [LICENSE-APACHE](LICENSE-APACHE).



