# barnowl · local HTTP API

The station serves HTTP/1.1 on port 80 of the home network. It is
unauthenticated and meant for the LAN (see [SECURITY.md](../SECURITY.md)).
Every response closes the connection and carries `Cache-Control: no-store`.

**When it answers.** In bench mode (USB, no cell) and in provisioning mode,
always. In battery mode only during the publish window: on every
`publish_every`-th wake (3 by default, so every 15 min at 300 s), for about
8 s after the station joins the Wi-Fi. Outside that window the station is
asleep and nothing answers; `tools/barnowl_log.py` polls every couple of
seconds for that reason.

Message strings are Spanish (the station lives in a Spanish-speaking home);
identifiers are English and stable.

| Method | Path | Returns |
|---|---|---|
| GET | `/` | HTML dashboard (the setup form when no network is configured) |
| GET | `/api/v1/now` | Current state |
| GET | `/api/v1/history?hours=N` | Samples of the last N hours (1–24, default 6) |
| GET | `/api/v1/config` | Effective configuration, without the password |
| POST | `/api/v1/config` | Change the configuration; the station restarts |
| GET | `/setup` | Provisioning form |
| POST | `/setup` | Network credentials, time zone and clock; the station restarts |
| GET | `/healthz` | `ok` |

Errors: `400` for a form that is not valid (`ssid required`, `too long`,
`bad form encoding`), `404` for an unknown path, `503 starting` before the
first measurement is published, `503 busy` when a change is already staged.

## GET /api/v1/now

```json
{
  "station": "barnowl",
  "version": "0.4.0",
  "now": 1797193538,
  "time_synced": true,
  "sensor": {
    "ok": true,
    "temp_c": 21.43,
    "rh_pct": 48.2,
    "pressure_hpa": 1013.27,
    "error": { "temp_c": 0.3, "rh_pct": 2.0, "pressure_hpa": 1.0 }
  },
  "battery": { "present": true, "mv": 3980, "percent": 87, "days_left": 4.1, "usb": false },
  "trends": { "temp": "stable", "rh": "rising", "pressure": "falling" },
  "alerts": [
    { "id": "rain", "name": "lluvia", "active": true, "since": 1797182738, "condition": "presion cae >= 1.5 hPa en 3 h (ventana movil)" },
    { "id": "mold", "name": "moho", "active": false, "since": 0, "condition": "humedad media >= 70 % durante 6 h" },
    { "id": "cold", "name": "frio", "active": false, "since": 0, "condition": "temperatura <= 3.0 C; se retira a > 5.0 C" },
    { "id": "self", "name": "estado", "active": false, "since": 0, "condition": "sensor sin respuesta o bateria <= 15 %" }
  ],
  "power": {
    "mode": "normal",
    "interval_s": 300,
    "awake_ms": 4210,
    "awake_ms_avg": 3120,
    "wakes": 412,
    "total_awake_s": 1291,
    "autonomy_days": 4.1
  },
  "network": { "state": "online", "ip": "192.168.1.50" }
}
```

The values above are an illustration of the format, not a measurement.

| Field | Meaning |
|---|---|
| `now` | Station clock, Unix seconds. Before the first SNTP sync it is the last known time plus the interval, or the build date. |
| `time_synced` | Whether the clock has been set by SNTP or by the setup form since power-up. |
| `sensor.ok` | All three quantities were read. When `false`, the three values are `null`, even if one of them was read (one flag per record). |
| `sensor.error` | Declared accuracy of each quantity, from the datasheets. |
| `battery.present` | A cell is on the divider (2.5–4.4 V at GPIO34 × 2). |
| `battery.percent` | Piecewise Li-ion curve, declared ±10 %. |
| `battery.days_left`, `power.autonomy_days` | Duty-cycle model of README section 5 with the configured currents; `null` without a cell. |
| `trends.*` | `rising`, `falling`, `stable` or `unknown`: latest reading against the one 1 h ago (3 h for pressure), with a deadband of 0.3 °C, 2 %RH and 0.3 hPa. Samples without a working sensor, or older than twice that time, are never used. |
| `alerts[].since` | Onset, Unix seconds: the start of the evidence window for rain and mold, the first sample that met the condition for cold and station health. Rebuilt from the journal on every wake. `0` when inactive. |
| `power.mode` | `normal`, `eco` (≤ 25 %, left at 30 %) or `survival` (≤ 12 %, left at 17 %). |
| `power.interval_s` | Effective interval for the mode. |
| `power.awake_ms` | Time from boot to this measurement. In battery mode it does not include the 8 s HTTP window that follows; in bench mode it is the time since boot. |
| `power.awake_ms_avg` | Moving average of whole battery wakes (HTTP window included) that feeds the autonomy estimate. |
| `power.wakes` | Boots counted by the statistics; on battery, one per wake. |
| `power.total_awake_s` | Seconds awake across battery wakes, quiet ones included. Its change over a log divided by the elapsed time is the measured duty cycle. |
| `network.state` | `online`, `connecting`, `ap` or `off`. |

`awake_ms_avg`, `wakes` and `total_awake_s` are reported by firmware 0.4.0
and later. They come from the statistics carried across deep sleep and
written to flash at most once per hour, so a power cut sends them back to the
last hourly save.

## GET /api/v1/history?hours=N

```json
{"station":"barnowl","now":1797193538,"hours":6,"samples":[
 {"ts":1797193523,"iso":"2026-12-13T20:25:23Z","temp_c":21.4,"rh_pct":48.2,
  "pressure_hpa":1013.2,"battery_mv":3980,"alerts":0,"stale":false}
]}
```

`alerts` is the bit mask after that sample: 1 rain, 2 mold, 4 cold, 8 station
health. `stale` is `true` when the sample is older than two intervals plus one
minute: the explicit way of saying "measured while nobody could ask". In
battery mode the history is what the journal holds (one sample per wake); in
bench mode, one entry per interval, the newest always being the latest
reading.

## POST /api/v1/config

Form-encoded (`application/x-www-form-urlencoded`). Any subset of:

| Field | Range | Meaning |
|---|---|---|
| `interval` | 10–3600 | Seconds between measurements (battery mode never goes below 60) |
| `publish` | 1–12 | Join the Wi-Fi on every N-th wake |
| `tz` | −720–840 | Local offset from UTC, minutes |
| `capacity` | 100–20000 | Rated cell capacity, mAh |
| `sleep_ua` | 10–200000 | Declared sleep current, µA |
| `awake_ma` | 1–250 | Declared awake current, mA |
| `power` | 0, 1, 2 | Automatic, force bench, force battery |

Out-of-range values are clamped. The answer is
`{"saved":true,"restart":true}`: the change is staged in RTC memory, the
station restarts and writes it to flash before the radio starts. In battery
mode it is applied when the publish window closes.

```bash
curl -d interval=600 -d publish=2 http://192.168.1.50/api/v1/config
```

## POST /setup

Form fields `ssid` (required, up to 32 bytes), `pass` (up to 64 bytes), `tz`
(minutes) and `epoch` (the browser's clock, Unix seconds). Values are UTF-8:
a network called `Cañón` works. The station restarts and joins the network.
If it cannot get an address it returns to the provisioning access point,
after 20 s in bench mode or after six failed publish wakes on battery. The
saved network is kept and tried again after 10 minutes or on a reset.
