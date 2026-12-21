# barnowl · design and decisions

How the station is put together and why. The README says what it does; this
page is for someone who wants to change it, review it, or argue with it.

## 1. Two crates, one rule

```mermaid
flowchart LR
    subgraph host["barnowl-core (no_std, no dependencies, no unsafe)"]
        sample["sample<br/>20-byte record + CRC"]
        history["history<br/>288-sample ring, windows"]
        alerts["alerts<br/>rules, hysteresis, onsets"]
        trend["trend<br/>1 h / 3 h deadbands"]
        battery["battery<br/>Li-ion curve, modes, autonomy"]
        config["config<br/>CRC-protected config + stats"]
        drivers["aht20 · bme280 · dht11<br/>byte decoding"]
        http["http<br/>request framing, forms, JSON"]
        fmt["fmt<br/>numbers and dates without alloc"]
    end
    subgraph fw["barnowl (firmware, esp-hal 0.23)"]
        main["main.rs<br/>one wake"]
        sensor["sensor.rs<br/>I2C"]
        storage["storage.rs<br/>flash journal"]
        net["net.rs<br/>Wi-Fi, SNTP, HTTP, DHCP"]
        display["display.rs<br/>SSD1306"]
        pending["pending.rs<br/>RTC slow memory"]
    end
    main --> alerts & trend & battery & history
    sensor --> drivers
    storage --> sample & config
    net --> http & fmt
    display --> fmt
```

Everything that decides something lives in `core/`: thresholds, windows,
hysteresis, the record format, the battery model, the parsing of what arrives
over the network. It has no dependencies and no `unsafe`, and it runs on the
host, where 80 unit tests, 18 property tests and a replay of a synthetic day
exercise it. The firmware in `src/` moves bytes: I2C, ADC, flash, radio,
display. If a rule is wrong, it is wrong in one place, and that place has a
test.

## 2. One wake

```mermaid
sequenceDiagram
    participant RTC as RTC timer
    participant FW as main.rs
    participant J as flash journal
    participant S as sensors
    participant R as radio
    RTC->>FW: wake (fresh boot)
    FW->>J: load config, stats, last 288 samples
    FW->>FW: restore previous alerts and their onsets
    FW->>S: read AHT20 + BMP280 (DHT11 fallback), 16 ADC reads of the cell
    FW->>FW: evaluate the four alerts, pick the power mode
    FW->>J: append the sample (before the radio exists)
    alt every publish_every-th wake
        FW->>R: join Wi-Fi, SNTP, serve HTTP for 8 s
    end
    FW->>FW: show, update the awake statistics
    FW->>RTC: deep sleep for the interval
```

On battery every wake is a fresh boot: nothing survives deep sleep except the
flash and a few hundred bytes of RTC slow memory (`pending.rs`). That shapes the
whole design: the journal is the station's memory, and the alert state is
rebuilt from it on every wake.

## 3. Decisions

**esp-hal 0.23, not 1.x.** The devkit is an ESP32-D0WD rev 1.0. esp-hal 1.x
and the bootloader of espflash 4.x require rev 3.0. The firmware therefore
stays on the last esp-hal line that runs on rev 1, and the release image is
built with espflash 3.3. The same image runs on rev 3 (the barnowl-lp board),
so one build serves both. Moving to esp-hal 1.x would drop the devkit the
station is built on.

**Flash is written only before the radio starts.** On this dual-core ESP32,
writing flash while Wi-Fi is active loses writes silently. The journal append
and the hourly statistics save happen before Wi-Fi is initialized; a
configuration posted over HTTP is staged in RTC slow memory, the station
resets, and the next boot writes it before the radio exists. That is why
`POST /api/v1/config` answers `restart: true`.

**A 20-byte record with a CRC.** Fixed-point fields (hundredths of a degree,
of a percent, of a hPa; millivolts), a flags word with the alert bits and the
power mode, and a CRC-16/CCITT. A torn write after a power cut fails the CRC
and is skipped; a property test checks that every single-bit error is caught.
14 sectors hold 2,856 records, about ten days at five minutes, and a sector is
erased about every 17 hours.

**Alerts are rules, not models.** Each alert has a condition written so it can
be argued with, served verbatim by the API. Windows need 70 % coverage before
they may have an opinion, so a reboot cannot invent rain from two samples.
Every alert has a release threshold below its trigger, so the banner does not
chatter.

**The onset of an alert is the start of its evidence.** `since` is when the
evidence that raised the alert begins: for rain and mold, the start of the
window over which the drop or the mean was measured (never before the oldest
sample held); for cold and station health, the first sample that met the
condition. The journal stores which alerts were active after each sample, so
a battery wake rebuilds the same onsets a station that never slept would have
(`Alerts::restore`, checked by a property test over random weather).

**Hysteresis on the power mode too.** Eco starts at 25 % and survival at 12 %,
as documented; the station leaves them only at 30 % and 17 %. A single ADC
read moves by tens of millivolts and the cell sags under radio load, which is
a few percent of charge near the thresholds; without hysteresis the interval
and the publication cadence could change on alternate wakes. The cell voltage
is the mean of 16 ADC reads. Not yet checked on a board.

**HTTP on the LAN, no cloud.** The station serves a dashboard and a small JSON
API to the home network. No broker, no account, nothing to keep running
elsewhere. The cost is that the API is reachable only while the station is
awake, which in battery mode is about 8 s every 15 minutes; the bench tools
(`tools/`) are built around that.

**Honest numbers.** The station declares its errors (±0.3 °C, ±2 %RH, ±1 hPa,
±0.15 V on the battery ADC, ±10 % on the Li-ion curve) in the README and in
the API. Pressure is shown in whole hPa because the error does not justify
tenths. The autonomy estimate exposes its inputs, and the measured figures
stay "not yet measured" until the bench test fills them in.

## 4. Known limits, on purpose or not yet solved

- **A partial sensor blanks all three values.** The record has one
  `sensor_ok` flag, so a reading with temperature but no pressure is stored and
  served as "no reading". Per-quantity flags need a new record format.
- **The API builds its responses in memory.** `/api/v1/history?hours=24` is
  about 40 KiB of JSON on a 72 KiB heap shared with the Wi-Fi stack. It has
  not been checked on a board after 24 hours of history; the bench protocol
  includes the check.
- **Bench mode persists one sample per boot.** With the radio always on, the
  journal is written only before it starts; later bench readings live in RAM.
- **No authentication.** See [SECURITY.md](../SECURITY.md).
- **The RC oscillator drifts.** The devkit has no 32 kHz crystal; without
  SNTP the clock is marked `~` on screen and `time_synced: false` in the API.
- **The first sample after a power loss has an estimated time.** It is written
  before the radio starts, so its time is the last journal time plus one
  interval, and it is flagged as not synced. SNTP does not correct it later.
