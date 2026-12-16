# Changelog

Versions follow [SemVer](https://semver.org/). The firmware reports its version in `/api/v1/now` (`"version"`).

## 0.3.1 · unreleased
- The firmware and the core report their real version (0.3.1); tags v0.1.1 to v0.3.0 still reported 0.1.0.
- CI: host tests, clippy and rustfmt for the core, and an ESP32 firmware build, on every push and pull request.
- License files carry the author's full name.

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
