# Changelog

Versions follow [SemVer](https://semver.org/). The firmware reports its version in `/api/v1/now` (`"version"`).

## Unreleased

Firmware (host tests and the ESP32 build in CI; not yet tested on a board)
- Alert onsets survive deep sleep: each battery wake rebuilds them from the journal instead of moving `since` to the previous wake.
- Trends never use a failed reading as their reference.
- A battery wake reads the sensors once and records one sample (it read them twice and served two entries a second apart).
- Eco and survival modes are left at 30 % and 17 % instead of 25 % and 12 %, and the cell voltage is the mean of 16 ADC reads. Battery-mode behaviour change.
- `total_awake_s` keeps sub-second wakes (statistics layout `STA2`; `STA1` is still read). `/api/v1/now` adds `power.awake_ms_avg`, `power.wakes` and `power.total_awake_s`.
- HTTP: a POST whose body arrives in a second TCP segment is read whole; form values are decoded as UTF-8 (an SSID with `ñ` works) and refused when they are not; the SSID is escaped in `/api/v1/config`.

Tooling and docs
- CI runs on every branch, tests the bench tools on Python 3.8 and 3.12, builds the API docs, replays a synthetic day and reports the firmware size.
- Property tests for the flash formats, the history ring, the alert rules and the HTTP helpers; `core/examples/replay.rs`.
- The bench logger records the station's wake counters, and the autonomy script uses them for the real duty cycle.
- README rewritten around status, quick start from the release image and the bench results still to fill in; new `docs/design.md`, `docs/api.md`, `SECURITY.md`, `CONTRIBUTING.md`, issue templates; every public item of `barnowl-core` is documented.

## 0.3.1 · 2026-12-21
Firmware
- The firmware and the core report their real version (0.3.1); tags v0.1.1 to v0.3.0 still reported 0.1.0.
- Battery mode: a configuration posted during the publish window is applied (with a reset when the window closes) instead of being acknowledged and dropped.
- Awake statistics behind `autonomy_days` survive deep sleep in RTC memory, reach flash at most once per hour, and cover the whole wake, HTTP window included.
- Mold alert needs 70 % coverage of its 6 h window, like rain.
- Bench mode keeps one history entry per interval, so the 3 h and 6 h alert windows fit and rain can fire there.
- On the barnowl-lp board (rev 3), GPIO25 switches the peripheral rail.

Tooling and docs
- CI: host tests, clippy and rustfmt for the core, and an ESP32 firmware build, on every push and pull request.
- Tagged releases build the merged firmware image and publish it with its ELF and SHA-256 sums.
- `tools/`: logger for `/api/v1/now` and a comparison of measured autonomy against the model.
- `docs/tests/`: bench protocol and report template for the sensor, battery and alerts.
- `hardware/barnowl-lp/`: low-power board design (KiCad project, Gerber, BOM and CPL for JLCPCB, kicad-verify config). Demonstration design, not fabricated.
- License files carry the author's full name.

Not yet tested on a board: the battery-mode fixes, the RTC carry across deep sleep and the barnowl-lp board.

## 0.3.0 · 2026-12-14
- Once on the network, the OLED header shows the station's IPv4 address (`AP 192.168.4.1` in provisioning mode).

## 0.2.1 · 2026-12-14
- Keeps the last good DHT11 reading across intermittent reads.

## 0.2.0 · 2026-12-14
- Optional DHT11 humidity backup on GPIO4, used when the AHT20 humidity is missing or saturated.

## 0.1.5 · 2026-12-14
- AHT20 start-up follows the datasheet sequence; new test for a saturated reading.

## 0.1.4 · 2026-12-14
- Documents which Ideaspark board revisions can charge the cell on board.

## 0.1.3 · 2026-12-13
- Documents the limitations of the Ideaspark on-board battery connector.

## 0.1.2 · 2026-12-13
- With no network configured, `/` serves the provisioning form.

## 0.1.1 · 2026-12-13
- OLED text baseline fixed; AHT20 initialised reliably.

## 0.1.0 · 2026-12-13
- First version: timer wake, AHT20 + BMP280, four on-device alerts, OLED UI, CRC-protected flash journal, local HTTP API and provisioning AP.
