# barnowl hardware

`barnowl-lp/` is a low-power board for the station: ESP32-WROOM-32E, USB-C
with LiPo charging, a 2 µA regulator, AHT20 + BMP280 on their own corner, and
headers for the OLED and DHT11 modules. Design notes and the estimated sleep
budget are in [DESIGN.md](DESIGN.md).

**Status: demonstration design.** It is not going to fabrication for now:
the station is being built on the Ideaspark devkit with a perfboard and a
battery, and the firmware targets that setup. Not fabricated, nothing
measured. The fab gate of kicad-verify passes with the deviations listed
below; the full verification and the human sign-offs (fit, polarity,
placement preview, prototype) wait until the board is finished.

![top](barnowl-lp/renders/barnowl-lp-top.png)

## Contents

| Path | What |
|---|---|
| `barnowl-lp/barnowl-lp.kicad_*` | KiCad 10 project: schematic and 2-layer PCB, 60 x 42 mm |
| `barnowl-lp/barnowl.kicad_sym`, `barnowl.pretty/` | Project library: AHT20, XC6206 symbol; AHT20 footprint; WROOM-32E footprint with 0.3 mm thermal vias |
| `barnowl-lp/fabrication/` | JLCPCB outputs: Gerbers + drill (`gerbers_JLCPCB.zip`), `BOM_JLCPCB.csv`, `CPL_JLCPCB.csv`. Generated to show the design is complete; not sent to a fab |
| `barnowl-lp/scripts/generate_fab.py` | Regenerates `fabrication/` |
| `barnowl-lp/renders/` | 3D renders and the schematic as PDF |
| `barnowl-lp/verification/pcb/` | kicad-verify requirements, critical pins, approved footprints, waivers |

Regenerate the fabrication files after any change (KiCad 10, its bundled Python):

```
"C:/Program Files/KiCad/10.0/bin/python.exe" hardware/barnowl-lp/scripts/generate_fab.py
```

## Layout

- Two layers, 1.6 mm, JLCPCB standard rules (0.15 mm track/space, 0.3 mm vias).
- The module antenna sits over the top edge with no copper under it on either
  layer.
- The sensors sit in the top-right corner, cut off by two 1 mm slots; only
  SDA, SCL, 3V3 and GND reach it, through a 5 mm neck on the right edge.
- GND pours on both layers, stitched with vias; none within 3 mm of the
  mounting holes.
- Power nets (VBUS, VSYS, VBAT) are 0.4 mm wide. Routed with Freerouting, then
  SCL to the sensor corner by hand.

## Verification

```
pip install "git+https://github.com/techmiguel/kicad-verify@v0.6.0"
kicadverify verify hardware/barnowl-lp --gate fab
```

CI runs the same gate (`.github/workflows/hw-verify.yml`) on changes under
`hardware/`. Locally on 2026-12-19: ERC 0 errors, DRC 0 errors and 0 unconnected,
fab gate PASS (34 requirements verified, 1 failed outside the gate: the AHT20
footprint has no 3D model).

Accepted deviations (`verification/pcb/waivers.yaml`), all pending Migue's review:

| Check | What | Why it is accepted |
|---|---|---|
| CIR-POL-001 | D2 "reversed" | Charge LED from VBUS into MCP73831 STAT (open drain): correct |
| PCB-ERC-001 | BMP280 SDO on GND | On purpose, I2C address 0x76 |
| PCB-ERC-001 | Local labels `+3V3` and `GND` next to power symbols | Only the newer KiCad 10 in CI reports it; netlist and PCB have one `+3V3` and one `GND` net |
| FAB-DFM-001 | WROOM-32E thermal vias, 0.15 mm ring | GND vias inside the module pad; confirm with JLCPCB |
| FAB-CPL-001 | U3 and J1 placement origin | Footprint origin is not the pad centroid; confirm in the JLCPCB preview |

Not checked: the 79 DRC warnings are silkscreen overlaps and clipping
(cosmetic); no fiducials; no ESD
diode on VBUS.

## Cost (estimated)

Rough figure from the board's part count, not a quote: about **USD 25 for 5
assembled boards** at JLCPCB (PCB ~2, parts ~14, assembly ~9), before shipping
and extended-part fees. No order is planned, so it has not been quoted.

## Review guide

When the board is finished, run kicad-verify again and check in this order:

1. **Schematic** (`renders/barnowl-lp-schematic.pdf`) against [DESIGN.md](DESIGN.md):
   power path (D1, Q1, R3), charger (U1, R4), regulator (U2), switched rail (Q4, R14).
2. **Critical pins** in `verification/pcb/pins.yaml` against the datasheets.
3. **Battery polarity**: JST-PH pin 1 is `+`. Check every cell lead.
4. **OLED header** order GND-VCC-SCL-SDA against the module you will use.
5. **Charge current** 500 mA (R4 2 kΩ): lower it for cells under 500 mAh.
6. **Footprints** in `verification/pcb/approved_footprints.txt`.
7. **JLCPCB preview**: rotation and position of U3, J1, J2, U6, U7 after
   uploading the BOM and CPL.
8. Record the sign-offs: `kicadverify signoff HUM-POL-001 --by <name>` (and
   HUM-FIT-001, HUM-CPL-001, HUM-PROTO-001 after the prototype).

The firmware runs on the devkit. Support for this board's switched rail
(GPIO25 low at boot powers the OLED, the I2C pull-ups and the DHT11) is kept
apart in BO-C2 until the board is built.
