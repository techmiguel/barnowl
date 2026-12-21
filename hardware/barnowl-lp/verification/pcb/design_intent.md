# Design intent

Read by the independent reviewer. Facts the schematic cannot show; keep it short.

- Purpose of the board: battery-powered barnowl weather station (ESP32-WROOM-32E, AHT20 + BMP280, optional OLED and DHT11 headers). Same firmware as the devkit build; GPIO25 switches the peripheral rail.
- Supply input: USB-C 5 V (sink only, CC 5.1 kΩ) or one 1S Li-ion/LiPo cell (3.0-4.2 V) on JST-PH. The cell must have its own protection circuit; the board has none.
- Loads and their currents: ESP32 Wi-Fi bursts up to ~500 mA from +3V3 (datasheet peak); charger 500 mA (PROG 2 kΩ). Deep sleep target ~15-17 µA, estimated, not measured.
- External connectors: J1 USB-C (power + CH340C UART), J2 battery, J3 0.96" I2C OLED module, J4 DHT11 module.
- Environment: indoor/outdoor enclosure, no mains anywhere on the board.
- Target fab/assembly house and process: JLCPCB 2-layer 1.6 mm, standard PCBA (LCSC codes on every part).
- Decisions that look wrong but are intentional:
  - D2 (charge LED) anode on VBUS, cathode to MCP73831 STAT through R5: STAT pulls low while charging, so the LED lights only on USB power. No pull-up on STAT is needed.
  - The CH340C runs from its own 3V3_USB LDO (XC6206 from VBUS) so it is unpowered on battery; D3 (BAT54WS) and R10 keep it from back-powering through the UART lines.
  - Q1 (P-MOSFET, gate on VBUS) is the load-sharing switch: on USB the system runs from VBUS through D1 and the cell is isolated; on battery Q1 conducts.
  - Sensors are always powered from +3V3 (<1 µA asleep); only the OLED, DHT11 and I2C pull-ups sit on the switched 3V3_SW rail.
  - The sensor corner is separated by milled slots to keep module and regulator heat away from the sensors.
  - No copper under the module antenna (top edge, both layers).
