# Security

barnowl is a hobby environmental station for a home network. This page says
what it protects, what it does not, and how to report a problem.

## Threat model

The station assumes a trusted home LAN.

- **The HTTP API has no authentication.** Anyone on the same network can read
  the measurements and the configuration (never the Wi-Fi password) and can
  change the configuration with `POST /api/v1/config`, including forcing
  bench or battery mode. `POST /setup` can replace the Wi-Fi credentials at
  any time, which disconnects the station from the network.
- **The provisioning access point is open.** `barnowl-setup` has no password,
  and the credentials typed in the form travel in clear text over it. It is a
  short-lived commissioning network: set the station up, check that it joined
  your Wi-Fi, and the access point goes away.
- **No TLS, no OTA.** The firmware is updated over USB only, so the network
  cannot replace it.
- **The Wi-Fi password is stored in flash in clear text**, in the
  configuration sector. Anyone with the board and a USB cable can read it.

Do not put the station on a network you do not trust, and do not forward its
port to the Internet.

## What is defended

- Requests are bounded: 2 KiB per request, 3 s per connection, one
  connection at a time. A slow or oversized client is dropped.
- Form values are decoded as UTF-8 and refused otherwise; text the station
  serves back (the SSID) is escaped in JSON.
- Configuration values are clamped to safe ranges before they are stored, and
  every flash record is CRC-protected, so a torn write or a bad value cannot
  wedge the station.
- The pure core (`core/`) forbids `unsafe` code; property tests feed its
  decoders arbitrary bytes.

## Reporting

Open a GitHub issue for anything that is not sensitive. For something that
should not be public, use GitHub's private vulnerability reporting on this
repository (Security tab, "Report a vulnerability"). There is no bounty; a
fix and a credit in the CHANGELOG, if you want one.
