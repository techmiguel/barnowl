# Barnowl v1 pinout

Board: **ESP32-D0WD rev1.0** (classic), 4 MiB flash, USB-CH340, integrated
0.96" SSD1306 OLED. The firmware uses exactly these pins; the numbers live in
`src/board.rs`.

## Table

| Function | ESP32 pin | Type | Notes |
|---|---|---|---|
| I2C SDA | **GPIO21** | bidirectional | Shared bus: OLED + AHT20 + BMP280 |
| I2C SCL | **GPIO22** | output | 400 kHz in the firmware |
| OLED SSD1306 | — | I2C `0x3C` | Integrated; reset tied to EN on most boards |
| AHT20 | — | I2C `0x38` | VDD 3.3 V, GND, SDA, SCL |
| BMP280 | — | I2C `0x76` / `0x77` | SDO to GND = `0x76`; SDO to VDD = `0x77` |
| DHT11 DATA | **GPIO4** | input/output, 3.3 V logic | VCC 3.3 V, GND, DATA; 4.7–10 kΩ pull-up to 3V3 if the module has none |
| Sensor power | **3V3** | 3.3 V | Do not power the breakout from 5 V |
| Ground | **GND** | 0 V | Common ground with the board |
| Battery voltage | **GPIO34** | ADC1_CH6, input only | 100 kΩ / 100 kΩ divider + 100 nF to GND |
| Button (reserved) | **GPIO33** | input, pull-up | To GND; not used by firmware 0.3 |
| Status LED | **GPIO2** | output | On-board LED on many devkits; not used yet |
| Peripheral power (barnowl-lp) | **GPIO25** | output, active low | Driven low at boot; switches the OLED, I2C pull-ups and DHT11 on the barnowl-lp board; unconnected on the devkit |
| UART0 TX | **GPIO1** | output | Logs at 115200 |
| UART0 RX | **GPIO3** | input | Free for a future bench command |
| 5 V | **VIN/5V** | power | USB or boost from the cell |
| 3.3 V | **3V3** | power | Board regulator output |

## Diagram

```
                    ┌─────────────────────────────┐
                    │        ESP32-D0WD           │
                    │        (devkit + OLED)      │
                    │                             │
   AHT20+BMP280     │                             │
   ┌──────────┐     │                             │
   │ VDD  ●───┼─────┤  3V3                        │
   │ GND  ●───┼─────┤  GND                        │
   │ SDA  ●───┼─────┤  GPIO21                     │
   │ SCL  ●───┼─────┤  GPIO22                     │
   └──────────┘     │                             │
                    │  OLED SSD1306 0x3C (same I2C)
                    │                             │
   DHT11 (optional) │                             │
   ┌──────────┐     │                             │
   │ VCC  ●───┼─────┤  3V3                        │
   │ DATA ●───┼─────┤  GPIO4                      │
   │ GND  ●───┼─────┤  GND                        │
   └──────────┘     │  (4.7k–10k DATA→3V3 if needed)
                    │                             │
   LiPo cell        │                             │
   ┌──────────┐     │                             │
   │ + ●──────┼─────┤ 100k                        │
   │          │     │   ├──── GPIO34 (ADC)        │
   │          │     │ 100k                        │
   │ - ●──────┼─────┤   ├──── GND                  │
   └──────────┘     │   │ 100nF to GND            │
                    │                             │
   Optional button  │                             │
   ┌────┐           │                             │
   │ ●──┼───────────┤ GPIO33                      │
   │ ●──┼───────────┤ GND                         │
   └────┘           │                             │
                    │  GPIO1 TX → USB serial      │
                    │  GPIO3 RX                   │
                    └─────────────────────────────┘
```

## Wiring notes

### I2C bus

- SDA = GPIO21, SCL = GPIO22, 3.3 V, GND.
- The AHT20+BMP280 breakout and the OLED share the bus. Addresses do not
  collide: `0x3C` (OLED), `0x38` (AHT20), `0x76`/`0x77` (BMP280).
- If the breakout has no pull-ups, add **4.7 kΩ from SDA to 3V3** and
  **4.7 kΩ from SCL to 3V3**. The integrated OLED usually has them; do not
  duplicate them blindly.
- The firmware scans the bus at boot and logs every address that answers. If it
  does not see `0x3C`, the display stays blank but the station keeps measuring
  and serving HTTP.
- The AHT20 needs 80 ms per measurement and the BMP280 10 ms in forced mode.
  The driver waits; nothing else to configure.

### AHT20 + BMP280 sensor

4-pin breakout:

| Breakout pin | Connect to |
|---|---|
| VDD | 3V3 (3.3 V) |
| GND | GND |
| SDA | GPIO21 |
| SCL | GPIO22 |

- Do not power it from 5 V: both the AHT20 and BMP280 are 3.3 V parts.
- The BMP280 on the breakout usually has SDO tied to GND (`0x76`). The firmware
  probes both `0x76` and `0x77`, so either works.
- If only one of the two chips responds, the station says so: the display shows
  `--` for the missing channel and raises `REVISAR ESTACION`. It does not invent
  the missing value.
- The firmware also accepts a BME280 at `0x76`/`0x77` if an all-in-one sensor is
  used instead of the combo; in that case it uses its humidity channel.

### DHT11 (optional humidity backup)

| DHT11 pin | Connect to |
|---|---|
| VCC (or +) | 3V3 |
| DATA (or OUT/S) | GPIO4 |
| GND (or −) | GND |
| NC on 4-pin bare sensors | leave unconnected |

- Use **3.3 V**, not 5 V. A 5 V supply also pulls DATA to 5 V, which is above
  the ESP32's 3.3 V limit.
- Most 3-pin DHT11 modules already have a 10 kΩ pull-up. If you have a bare
  sensor or a module without one, add **4.7–10 kΩ from DATA to 3V3**.
- The DHT11 is read on GPIO4 with a 20 ms low start pulse and microsecond
  timing. The firmware enforces its **1 s minimum interval** and keeps a cached
  reading for the boot/measurement sequence.
- Firmware priority: a healthy AHT20 is still the primary humidity sensor
  (better accuracy). If the AHT20 humidity is missing or reports ≥99 % (the
  saturated failure seen on the first prototype), the DHT11 takes over. If the
  DHT11 does not answer either, an AHT20 stuck at full scale is reported as
  missing humidity, not as 100 %. If the AHT20 is absent, the DHT11 supplies
  both temperature and humidity; the AHT20 remains the preferred thermometer
  whenever it is present.
- DHT11 accuracy is modest (typically ±2 °C, ±5 %RH); it is a backup for
  humidity, not a replacement for the AHT20 temperature channel.
- Keep DATA wires short; the DHT11 is sensitive to cable capacitance. If it
  fails at boot, check the pull-up and the 3.3 V supply; in bench mode the
  firmware tries it again every 5 s.

### Battery measurement

- Resistive divider: **100 kΩ** from `VBAT` to GPIO34, **100 kΩ** from GPIO34 to
  GND.
- Add **100 nF** from GPIO34 to GND to filter ADC noise.
- With 4.2 V in the cell, GPIO34 sees 2.1 V; with 3.0 V it sees 1.5 V. That is
  inside the 11 dB ADC range (≈3.1 V).
- The divider draws ≈21 µA at 4.2 V. If that matters for three weeks, use
  1 MΩ / 1 MΩ and a capacitor; the firmware does not change (it only declares
  the error).
- GPIO34 is **input only** and has no internal pull-up. Without a cell the pin
  floats; the firmware treats a reading outside 2.5–4.4 V as "no battery".
- The Li-ion curve in the firmware is approximate (±10 %). For a precise reading,
  calibrate the 3.7 V point and document the result.

### Button

- GPIO33 to GND with the internal pull-up. It is reserved for "wake and stay
  awake" in a future version; firmware 0.4 **does not** use it to wake.
- Do not use GPIO0 (BOOT) as a wake button: if held during reset, the chip enters
  download mode and the station does not start.

### Power

- USB: 5 V to VIN, like any devkit.
- Cell: LiPo 3.7 V → TP4056 charger → **low-quiescent-current regulator** → 3V3.
  The devkit's AMS1117 quiescent current ruins autonomy; for three weeks use a
  bare module or an HT7333/DC-DC with enable.

### Ideaspark on-board battery connector (revision dependent)

Ideaspark shipped more than one revision of this board, and the battery
connector is not identical across them:

- The older SSD1306 board documented by the community has a 2-pin connector on
  the underside, **no charger IC**, and a diode into the 5 V/AMS1117 path. That
  version needs roughly 4.6 V at the input; a fully charged 3.7 V cell is not
  enough to boot it.
- Newer listings and manuals describe a 1.25 mm JST for a 3.7 V LiPo and
  charging through the micro-USB port. If your manual says this, treat that as
  the starting point, but verify it on the PCB before trusting a cell.

Before connecting or charging a cell, check your exact revision:

1. USB unplugged: check continuity from each battery pin to GND, 3V3 and VIN.
2. USB plugged in: measure the battery-pin voltage. ~5 V means it is tied to the
   5 V rail (a 3.7 V cell will not work); ~3.3 V means it is tied to the 3.3 V
   rail (a 4.2 V cell would overvoltage it); 0 V means it is floating or
   switched.
3. Look for a `TP4056`/`DW01` (or a similar charger/protection IC) near the USB
   connector. If absent, there is no charging or protection on board.
4. Check the JST polarity against the PCB silkscreen; do not rely on wire colour.

If your revision has the charger, a protected 3.7 V LiPo can be connected to the
JST, but the board still has no battery-sense divider unless you add one:

```
LiPo 3.7 V ── JST (board charger) ── 100k/100k ── GPIO34
                                   └── 100nF to GND
```

Without that divider the firmware reports `battery.present: false`. Do not feed
the cell directly into 3V3 without checking the board's regulator: some devkits
do not tolerate 4.2 V on that rail. The OLED is turned off by software before
sleeping; its charge pump does not stay on.

If your revision has no charger, use an external build:

```
LiPo 3.7 V ── TP4056 (charge + protection) ── HT7333 (3.3 V, low Iq) ── 3V3
                                   └── 100k/100k divider ── GPIO34
```

or, if the board must be fed at 5 V, a boost converter after the TP4056. See the
README power section for the autonomy consequences.

### UART

- GPIO1 TX and GPIO3 RX, 115200 8N1. The boot log prints the version, reset
  reason, I2C addresses found, sensor state and IP.
- The board's USB-CH340 is already connected to those pins; no external adapter
  is needed.

## Quick wiring summary

```
AHT20+BMP280: VDD→3V3, GND→GND, SDA→GPIO21, SCL→GPIO22
DHT11:        VCC→3V3, DATA→GPIO4, GND→GND (pull-up 4.7k–10k DATA→3V3)
Battery:      VBAT→100k→GPIO34→100k→GND, 100nF GPIO34→GND
Button:       GPIO33→GND (optional, reserved)
OLED:         integrated, 0x3C, SDA=21, SCL=22
Serial:       GPIO1/GPIO3, 115200
```
