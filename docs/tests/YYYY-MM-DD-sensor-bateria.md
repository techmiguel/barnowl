# Bench test YYYY-MM-DD: real sensor, battery and alerts (BO-T1)

<!--
Template. Copy it to docs/tests/<date>-sensor-bateria.md, put captures and
photos in docs/tests/data/<date>/, and fill in every field. The procedure is
docs/tests/sensor-battery-protocol.md; the section numbers below refer to it.
A step that was not done stays as "not done" with the reason. Do not write
numbers that were not measured.
-->

## Summary

| Item | Result |
|---|---|
| Date and place | |
| Firmware | version reported by `/api/v1/now` (expected `0.4.1`): · release flashed: v0.4.1 · SHA-256 of the image checked: yes / no |
| Board | Ideaspark ESP32-D0WD rev 1.0 · battery connector revision: |
| Sensor | AHT20 + BMP280 breakout · BMP280 address: `0x76` / `0x77` |
| DHT11 fitted | yes / no |
| Reference instruments | thermohygrometer (model, declared accuracy): · weather station (name, altitude, source): |
| Sensor altitude | m (how it was obtained: ) |
| Overall result | pass / pass with remarks / fail |

Remarks in one paragraph:

## 5.2 Boot and I2C scan

| Check | Expected | Observed |
|---|---|---|
| Addresses found | `0x38`, `0x3C`, `0x76` or `0x77` | |
| Display | `display: SSD1306 at 0x3C ready` | |
| Sensor | `sensor: ready` | |
| First loop line | `sensor=true alerts=0000` | |
| Version | `barnowl 0.4.1` in the boot line and `"version":"0.4.1"` in the API | |
| Storage after flashing over 0.3.1 (if not erased) | Wi-Fi, configuration and history kept; `power.wakes` continues | not applicable / |

Boot log: `data/YYYY-MM-DD/serial-boot.log`

## 5.3 Provisioning and clock

| Check | Expected | Observed |
|---|---|---|
| AP `barnowl-setup` and form at `192.168.4.1` | yes | |
| Station IP after joining | shown in log and OLED header | |
| SNTP | `sntp: clock synced`, `time_synced: true` | |
| Time from boot to synced clock | — | s |
| Time-zone offset entered | — | min |
| Network name with `ñ` or an accent (optional) | joined, new IP shown, dashboard opens from the hotspot | not done / |

## 5.4 Comparison with the reference (1 h)

Breakout to board distance: cm. Settling time before the first reading: min.

| Time | Station temp (°C) | Ref temp (°C) | Δ temp | Station RH (%) | Ref RH (%) | Δ RH | Station p (hPa) | Weather station QNH (hPa) | QNH at sensor altitude (hPa) | Δ p |
|---|---|---|---|---|---|---|---|---|---|---|
| +0 min | | | | | | | | | | |
| +10 min | | | | | | | | | | |
| +20 min | | | | | | | | | | |
| +30 min | | | | | | | | | | |
| +40 min | | | | | | | | | | |
| +50 min | | | | | | | | | | |
| +60 min | | | | | | | | | | |
| **Mean Δ** | | | | | | | | | | |
| **Max \|Δ\|** | | | | | | | | | | |

`p_station = p_sea_level × (1 − 2.25577e-5 × h)^5.25588`

| Channel | Criterion | Result |
|---|---|---|
| Temperature | \|Δ\| ≤ 0.3 °C + reference error ( °C) | pass / fail |
| Humidity | \|Δ\| ≤ 2 %RH + reference error ( %RH) | pass / fail |
| Pressure | \|Δ\| ≤ 1 hPa + reference error + altitude uncertainty ( hPa) | pass / fail |

Capture: `data/YYYY-MM-DD/reference/…-now.jsonl` · Photo: `data/YYYY-MM-DD/reference.jpg`

## 5.5 Cold alert

Cold source: gel packs / freezer / other:

| Event | Expected | Time | Temperature (°C) | Observed |
|---|---|---|---|---|
| Onset | ≤ 3.0 °C, `! FRIO EXTREMO`, `alerts=0100`, `cold` active | | | |
| `since` in the API | first sample ≤ 3.0 °C | | — | |
| Between 3.0 and 5.0 °C on the way up | alert stays | | | |
| Clear | > 5.0 °C | | | |

Photos: `data/YYYY-MM-DD/cold-banner.jpg`, `data/YYYY-MM-DD/cold-cleared.jpg`

## 5.6 Mold alert (bench mode, 6 h window)

Mean humidity before the humid box: %. Humidity reached in the box: %.

| Event | Expected | Time | Minutes since change | Humidity (%) | Observed |
|---|---|---|---|---|---|
| Into the humid box | — | | 0 | | |
| Onset | mean of the last 6 h ≥ 70 %, `! RIESGO DE MOHO`, `alerts=0010` | | | | |
| Out of the box | — | | 0 | | |
| Clear | mean < 65 % | | | | |

Hours of dry air before the box: h. Any reboot during the test: yes / no.

Photo: `data/YYYY-MM-DD/mold-banner.jpg`

## 5.7 Station-health alert

| Event | Expected | Observed |
|---|---|---|
| Breakout unplugged | `! REVISAR ESTACION`, `--.-C`, `----`, `HR --%`, `sensor=false alerts=1000`, API `ok:false`, `self` active | |
| Breakout plugged back, no reset | not defined by the code (no re-probe in bench mode) | readings came back: yes / no, after s |
| Trends after the replug | `unknown` or `stable`, no arrow from the failed reads | |
| After reset (if needed) | `sensor: ready`, `self` clears | |

Photo: `data/YYYY-MM-DD/self-banner.jpg`

## 5.8 Wi-Fi outage and stale samples

| Item | Value |
|---|---|
| Outage start / end | / |
| Station kept measuring (log and OLED) | yes / no |
| Time until `/healthz` answered again | s |
| Gap in `ts` during the outage | none / from to |
| Samples older than 660 s with `stale: true` | all / some / none |
| Samples newer than 660 s with `stale: false` | all / some / none |
| Reset during an outage (0.4.1) | AP after 20 s: yes / no · `~` on the clock: yes / no · joined again without setup after min |

Snapshots: `data/YYYY-MM-DD/wifi-before/`, `data/YYYY-MM-DD/wifi-after/`

History after 24 h without a reset (end of 5.6): samples returned , station still answering: yes / no.

## 5.9 Battery divider and reading

Divider: kΩ / kΩ, capacitor nF. Charger: . Cell: (capacity, protection).

Split POST (`curl -H "Expect: 100-continue" -d "power=1"`): answer , `power_override` after the reboot (expected 1): .

| Time | Charging | Multimeter at the cell (V) | `battery.mv` | Error (mV) | `percent` | Curve percent for the multimeter voltage |
|---|---|---|---|---|---|---|
| | yes / no | | | | | |
| | yes / no | | | | | |
| | yes / no | | | | | |

Criterion: \|error\| ≤ 150 mV (README).

## 5.10 Battery mode

Configuration: interval s, publish every wakes.

| Item | Value |
|---|---|
| `sleep 60s` in the log and `wake=Timer` on the next boot | yes / no |
| `power.awake_ms`, at least 10 wakes | |
| `awake_ms` mean / min / max | / / ms |
| `power.mode` | |
| `battery.days_left` / `power.autonomy_days` | / |
| OLED off during sleep | yes / no |
| `version` in the logger CSV | |
| `wakes` grows by one per row | yes / no |
| `total_awake_s` growth per wake (s) | |
| One `t=...` line per wake in the serial log | yes / no |
| History entries per wake (snapshot `--hours 1`) | |

Onset across deep sleep, sensor unplugged for at least three wakes:

| Window | Time | `self` active | `since` | `ts` of the first wake without the sensor |
|---|---|---|---|---|
| First snapshot | | | | |
| Second snapshot | | | | |
| After the replug | | expected no | — | — |

Logger CSV: `data/YYYY-MM-DD/battery.csv` · Log of two or three wakes: `data/YYYY-MM-DD/serial-battery.log`

## 5.11 Rain alert

Done / not done (reason). Method: weather / altitude step ( m). Mode: bench / battery.

| Event | Time | Station p (hPa) | Weather station trend | Observed |
|---|---|---|---|---|
| Start | | | | |
| Step or front | | | | |
| Onset of `! LLUVIA PROBABLE` | | | | |
| Clear | | | | |

## Defaults restored

`/api/v1/config` after section 6: `interval_s` , `publish_every` , `power_override` .

## Open points

Differences from the protocol, failures and anything that needs a decision:

-
