# barnowl-lp · low-power board, design notes

Status: **demonstration design**, not going to fabrication for now (the
station is built on the devkit with a perfboard and a battery). Not
fabricated, nothing measured. Every current below is an estimate from
datasheets.

Goal: let the station sleep at tens of microamps instead of the ~20 mA the
Ideaspark devkit draws (AMS1117 + CH340 always powered).

## Blocks

| Block | Part | Why |
|---|---|---|
| MCU | ESP32-WROOM-32E-N4 (rev 3, 4 MiB) | Current module; same pins as `src/board.rs` |
| 3V3 regulator | RT9080-33GJ5, 600 mA, Iq ~2 µA | AMS1117 draws mA at idle |
| Power path | B5819W from VBUS, AO3401A P-MOSFET from the cell | USB powers the board and charges the cell; on battery the FET conducts |
| Charger | MCP73831-2 from VBUS, 500 mA (PROG 2 kΩ) | Cell with its own protection on JST-PH |
| USB-UART | CH340C on its own XC6206 3V3 LDO fed from VBUS only | Without USB the bridge is unpowered: 0 µA |
| Auto-reset | Two MMBT3904 on DTR/RTS | Off when the bridge is unpowered |
| UART isolation | ESP TX → CH340 RXD through a BAT54 (pull-up on the bridge side); CH340 TXD → ESP RX through 1 kΩ | No back-powering of the unpowered bridge from the ESP TX line |
| Sensors | AHT20 + BMP280 on a slotted peninsula, always on 3V3 | ESP32 and regulator heat must not reach them; <1 µA asleep |
| Switched rail `3V3_SW` | AO3401A from 3V3, gate on GPIO25 (100 kΩ pull-up: off by default) | OLED module, I2C pull-ups and DHT11 lose power in deep sleep |
| Battery sense | 1 MΩ / 1 MΩ + 100 nF to GPIO34 | ~2 µA at 4.2 V; same ratio (2) as the firmware |
| UI | Button GPIO33 to GND (100 kΩ pull-up), LED GPIO2, DHT11 header GPIO4 | Same as `PINOUT.md` |

## Pin map (same as `src/board.rs` / `PINOUT.md`)

| Signal | ESP32 | Note |
|---|---|---|
| I2C SDA / SCL | GPIO21 / GPIO22 | Pull-ups 4.7 kΩ to `3V3_SW` |
| Battery sense | GPIO34 | ADC1_CH6 |
| Button | GPIO33 | RTC GPIO, active low |
| LED | GPIO2 | Active high, strapping pin: the LED to GND keeps it low at boot |
| DHT11 | GPIO4 | 10 kΩ pull-up to `3V3_SW` |
| `PERIPH_EN_N` | **GPIO25 (new)** | Low = `3V3_SW` on. The firmware must drive it low before using the I2C bus |
| UART0 | GPIO1 / GPIO3 | To the CH340C |

**Firmware impact:** the only new pin is GPIO25. With the current firmware the
OLED, the I2C pull-ups and the DHT11 stay unpowered on this board, so the
sensors will not answer until the firmware drives GPIO25 low at boot (BO-C2).
On the Ideaspark devkit GPIO25 is unconnected, so the change is harmless there.

## Sleep budget (estimated, not measured)

| Load | Estimate |
|---|---|
| ESP32 deep sleep, RTC timer | ~10 µA (module datasheet: 5 µA chip + flash leakage) |
| RT9080 quiescent | ~2 µA |
| Divider 1 MΩ + 1 MΩ at 4.2 V | 2.1 µA |
| AHT20 + BMP280 asleep | <1 µA |
| MCP73831, XC6206, CH340C without VBUS | ~0 (reverse leakage of the cell into VBAT pin of the MCP73831 is ≤2 µA by datasheet) |
| `3V3_SW` off | ~0 |
| **Total** | **~15–17 µA** |

With ~3 s awake every 300 s at ~90 mA, the average is about 0.9 mA: roughly
three months from 2000 mAh. Both numbers are estimates and will be measured on
the board (BO-T2 repeated on this board).

## Layout

60 x 42 mm, two layers. The module antenna sits on the
top edge with a copper keep-out under it on both layers. The sensors are in
the top-right corner behind two milled slots (x 145-146 and y 111.5-112.5 mm),
joined to the rest through a 5 mm neck on the right edge. See
[README.md](README.md) for verification and fabrication files.

## Review points for Migue

1. Battery connector polarity: JST-PH pin 1 = `+`. Many LiPo leads come
   reversed; check before plugging.
2. Use a cell with its own protection board (the board has no DW01).
3. OLED module pin order assumed GND-VCC-SCL-SDA; some modules swap VCC/GND.
4. Charge current 500 mA (R PROG 2 kΩ): change it for cells under 500 mAh.
5. Module thermal vias drilled 0.3 mm (0.15 mm ring) and the CPL origin of U3
   and J1: confirm both with JLCPCB if the board is ever ordered.
