# Changelog

Versions follow [SemVer](https://semver.org/). The firmware reports its version in `/api/v1/now` (`"version"`).

## Unreleased

Tooling
- `tools/journal_dump.py` decodes the flash journal read over USB (`espflash read-flash`), one row per wake, so a battery run needs no computer on the station's network.

## 0.4.1 · 2026-12-21

Patch version: fixes for what the first bench session of the v0.4.0 image
showed (BO-T1, steps 5.2 to 5.7). No API or flash format changes. Built and
tested on the host and in CI (ESP32 build included); **none of it has been
tested on a board yet**.

Firmware
- A failed join no longer erases the saved network. The station opens `barnowl-setup` for 10 minutes and then tries the saved network again; a power cycle or a reset also tries it.
- The DHT11 backup is retried while the station runs. One lost read at boot used to disable it until the next reset.
- An AHT20 whose humidity is stuck at full scale is no longer reported as 100 %RH when the DHT11 does not answer: the humidity is missing and the station-health alert is raised.
- Trends ignore samples older than twice their window (2 h, or 6 h for pressure). After a long time switched off, the arrows compared with samples from before the outage.
- After a power loss or an EN reset the restored clock is reported as not synced (`~`, `time_synced: false`) until SNTP or the setup form sets it. It used to inherit the flag of the last sample.

Upgrading from 0.4.0
- Flash the image at `0x0` as before; the `storage` partition is kept, with the configuration, the Wi-Fi credentials, the journal and the statistics.
- Journal samples written by 0.4.0 after a power loss may carry a time days in the past. The trends ignore them; `/api/v1/history` leaves out those older than 24 h.

## 0.4.0 · 2026-12-21

Minor version: `/api/v1/now` gains fields and the statistics in flash move to
a new layout. Built and tested on the host and in CI (ESP32 build included);
**none of it has been tested on a board yet**. The bench protocol in
`docs/tests/` lists what to check.

Firmware
- Alert onsets survive deep sleep: each battery wake rebuilds `since` from the run of journal samples that carry the alert, instead of moving it to the previous wake.
- Trends never use a failed reading (stored as zeros) as their reference.
- A battery wake reads the sensors once and records one sample; it read them twice and served two history entries a second apart.
- Eco and survival modes are still entered at 25 % and 12 %, and are now left at 30 % and 17 %. The cell voltage is the mean of 16 ADC reads instead of one. Battery-mode behaviour change.
- `total_awake_s` keeps the sub-second remainder of each wake, so wakes shorter than 500 ms no longer count as zero (statistics layout `STA2`).
- `/api/v1/now` adds `power.awake_ms_avg`, `power.wakes` and `power.total_awake_s`.
- HTTP: a POST whose body arrives in a later TCP segment is read whole (browsers did this and got `ssid required` or an empty change); form values are decoded as UTF-8, so an SSID or password with `ñ` or an accent works, and a value that is not UTF-8 is refused with `400`; the SSID is escaped in `/api/v1/config`.

Upgrading from 0.3.1
- Flash the image at `0x0` as before; the `storage` partition is kept. The configuration, Wi-Fi credentials and journal carry over, and `STA1` statistics are read and rewritten as `STA2`.
- Going back to 0.3.1 keeps the configuration and journal but resets the statistics, because 0.3.1 cannot read `STA2`.

Tooling and docs
- CI runs on every branch, cancels superseded runs, tests the bench tools on Python 3.8 and 3.12, builds the API docs with warnings as errors, replays a synthetic day and reports the firmware size. The Xtensa toolchain install gets a token in CI and in the release workflow (anonymous API rate limit), and the release notes say how to check the image's SHA-256 on Windows.
- Property tests for the flash formats, the history ring, the alert rules, the mode hysteresis and the HTTP helpers; `core/examples/replay.rs` runs 24 synthetic hours through the rules.
- The bench logger records the station's wake counters, and the autonomy script uses them for the real duty cycle; `api_snapshot.py` prints the version, the counters and the onset of each active alert.
- README rewritten around status, quick start from the release image and the bench results still to fill in; new `docs/design.md`, `docs/api.md`, `SECURITY.md`, `CONTRIBUTING.md` and issue templates; every public item of `barnowl-core` is documented.
- The bench protocol flashes the v0.4.0 image (with its SHA-256 check), says what to check for each change above, and adds a schedule and a checklist.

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
