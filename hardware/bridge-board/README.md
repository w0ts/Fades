# Fades bridge board (rev 7: RT1062, 4 layers, USB PD, 102 parts)

## State (2026-12-19, work stopped here)

- **Schematic rev 7, final for now** (ERC 0): no BOOT_CFG resistors (the first flash burns BT_FUSE_SEL; to confirm
  in NXP's IMXRT1060RM "System Boot" that BOOT_MODE 00 with a blank fuse enters the USB serial downloader),
  decoupling cut to the Teensy 4.1's set, the iPad 5 V switch is two AO3401A back to back (blocks both ways: a
  self-powered controller back-feeds VBUS and an iPad then refuses to attach; the controller switch SY6280 already
  blocks reverse current). Chip: RT1062 (the RT1052 has the identical ball map, ~EUR 3 less, needs a firmware port).
- **Layout, 4 layers, 50 x 40 mm** (`layout/`). `layout/fab/` and `layout/pictures/` are the last COMPLETE state:
  routed, KiCad DRC 0 errors but **HOST_DP unrouted** (the host pair leaves the ball grid 0.325 mm apart).
  `layout/bridge.kicad_pcb` and the scripts there were caught **half way** through the rework of both USB pairs
  (coupled 90 ohm pairs on L1 over L2 GND) and the 3 A iPad path: rebuild and DRC before trusting them.
  2 layers was tried and failed at JLC's free rules (a via in the BGA's diagonal gap clears the balls by 0.085 mm).
- **Real JLC quotes** (4-layer, Economic assembly, EUR, before shipping), from `quote/`:
  RT1062 x5 126.37 (25.27 a board) - RT1052 x5 110.85 - RT1062 x10 199.20 (19.92) - RT1052 x10 172.72.
  Fixed per order: setup 7.72, stencil 1.45, extended parts 26.04 (9 types), X-ray 7.72 (x5) / 15.45 (x10).
  One JLC order = one BOM (no mixed chips). Decision: RT1062, 5 boards. Nothing ordered.
- **Next:** finish the USB pairs and the 3 A path, then adversarial reviews of schematic and layout until two
  rounds in a row find no major issue. Only then an order.
- `quote/`: visible-browser JLC quote scripts (see `run3.sh`; need playwright and a Chrome profile signed in to
  JLCPCB, `JLC_PROFILE`). `ref/`: the RT1062 symbol (MIT, its LICENSE kept). The text below is the earlier
  rev 6 study, kept for the reasoning.

## Earlier notes (rev 6)


An i.MX RT1062 board between USB controllers and an iPhone/iPad: the same chip and the same
USB ports as the Teensy 4.1 (OTG1 = device to the iPad, OTG2 = host to the controllers), so
the bridge firmware moves over unchanged.

- `bridge.kicad_sch` / `bridge.pdf`: the schematic (one A1 sheet). Open `bridge.kicad_pro` in KiCad.
- `bridge-parts.csv`: every part with its footprint, LCSC number and the versions it is fitted in.
- `bridge-parts-priced.csv`: the same with the JLCPCB part picked for each line (basic, then preferred,
  then extended), stock and price at 10 and 100. Made by `python3 gen/cost.py bridge-parts.csv bridge-parts-priced.csv`
  (prices from the jlcsearch mirror of JLCPCB's catalogue, 2026-12-19; the basic/preferred flags to confirm on JLC).
- `gen/`: the generator. Edit `gen/design.py` (parts and connections), then
  `cd gen && python3 gen.py ../bridge.kicad_sch`. The schematic is generated: do not edit it by hand
  while the generator is still the source.
- `bridge.kicad_sym`, `bridge.pretty/`: the board's own symbols and the 0.65 mm BGA footprint.

## Version

One version (the User, 2026-12-19): USB PD charging and one controller socket; a cheap USB hub
can be plugged into it. The hub and 5 V-only parts of rev 3 were removed (copy of the rev 3
generator in the session scratchpad only). No 32 kHz crystal (on-chip 40 kHz oscillator, NXP HDG);
flash GD25Q16E.

## Checked (2026-12-19)

Against NXP's Hardware Development Guide MIMXRT105060HDUG Rev.0 (forum copy) and the part datasheets:

- Decoupling: Table 2 quantities, each cap noted with the balls it sits next to.
- DCDC inductor: 4.7 uH, 2 A, 160 mohm (NXP: >1 A, <0.2 ohm). The reference's LQM21PN (800 mA, 288 mohm) did not meet it.
- DCDC_PSWITCH: 10k/1uF crosses half of 3.3 V after ~7 ms (NXP: >1 ms after DCDC_IN), plus a discharge diode.
- BOOT_CFG[11:0] (GPIO_B0_04..15) all pulled down: NXP says never floating; all 0 = FlexSPI NOR.
- 24 MHz: XTALI biased by 2.2M to GND (NXP), load caps 27 pF for CL 18 pF. 32.768 kHz: 12 pF for CL 9 pF, no bias.
- USB_OTGx_VBUS: 1 uF 10 V each.
- SY6280: pinout OUT/GND/ISET/EN/IN, ILIM = 6800/RSET (0.4-2 A): 3.9k = 1.74 A, 6.8k = 1 A.
- TPS2116: priority mode = MODE tied to VIN1, PR1 divider from VIN1.

## Cost (estimate, 2026-12-19)

**Assembly: JLC Economic**, as for the jank chip board: JLC's capabilities page allows BGA down to
0.5 mm pitch (ours 0.65 mm), 2/4/6 layers, one side, 0402 smallest, up to 50 boards. Fees as seen on the
jank quotes (2026-11-10): setup $8.24, stencil $1.55, $3.09 per Extended part type (Preferred exempt),
$0.0017 per joint. All parts go on the top side. Still an estimate: the 4-layer bare board (~$20 for 10)
is not quoted yet.

| | Parts | Extended types | Parts/board @10 | Board @10 (Economic) |
|---|---|---|---|---|
| rev 4 | 130 | 17 | $16.69 | ~$31 (Standard assumed) |
| rev 5 | 134 | 10 | $17.21 | ~$27 |
| **rev 6 (this one)** | 130 | 9 | $15.66 | **~$22** (4 layers) |

At 100 boards (Standard assembly, Economic stops at 50): ~$16.

**Extended types left (9 x $3.09 = $28 per order) and why none can be Basic:**

| LCSC | Part | $ @10 | Why Extended |
|---|---|---|---|
| C2990557 | MIMXRT1062CVL5B | 9.27 | the chip; no Basic MCU has two High-Speed USB ports |
| C2904431 | GD25Q16E flash | 0.55 | the only Basic flash is W25Q128 at +$2.2 a board (dearer than the fee from 2 boards) |
| C70571 | 24 MHz crystal | 0.11 | JLC has no Basic 24 MHz crystal |
| C165948 | USB-C 16P (x3, one type) | 0.19 | no Basic USB-C socket |
| C558442 | USBLC6-2SC6 ESD (x2) | 0.04 | no Basic low-capacitance USB ESD (could be left out: the Teensy has none) |
| C55136 | SY6280 socket power switch | 0.07 | no Basic current-limited switch (a Basic AO3401A would switch but not limit) |
| C132291 | FUSB302BMPX (x2, one type) | 0.77 | PD interface for both ports; the PD logic runs in the RT1062; no Basic PD chip |
| C327676 | TPS565201 5 V / 5 A | 0.87 | no Basic buck above 3 A (TPS5430 is Basic but 3 A: not enough for iPad 3 A + controller) |
| C207840 | 4.7 uH 5.5 A coil (x2, one type) | 0.11 | no Basic power coil; the RT1062's DCDC uses the same part |

Rev 5 swaps: red LED (Basic), 2.2M 0603, SMAJ13A, BAT60B (Preferred), three 22 uF ceramics for the
electrolytic, controller socket USB-C like the others, one coil type for both converters.

## Still open

1. BGA pad size (0.30 mm now) against NXP's land pattern for LFBGA196 0.65 mm.
2. PD (rev 6): FUSB302 with external Rd on the charger port, VCONN pins left open (datasheet check);
   the board needs the charger (no dead-battery path from the iPad); the iPad 5 V switch (AO3401A) has no
   current limit; the PD stack in the bridge firmware (sink 9 V, source 5 V/3 A + data role swap) is to write.
3. Layers: 4 should do (corrected 2026-12-19). A via fits in the DIAGONAL gap between four BGA balls
   (0.46 mm from each ball centre: 0.4 mm via pad, 0.3 mm ball pad -> 0.11 mm clearance, JLC asks 0.09),
   and one 0.09 mm track passes between two balls (0.35 mm gap). Only ~30 balls carry signals, mostly
   in the outer rows; the inner ones are power and ground. To confirm at placement.
4. Flash GD25Q16E: quad mode (QE bit) set by the boot header, unlike the W25Q16JV-IQ where it is fixed on.
5. Behind a plugged-in hub, Full-Speed audio devices need split isochronous transfers in the firmware.

## Credits

The RT1062 symbol and the power/flash/crystal circuit follow jenschr/Teensy-4.1-example
(MIT licence, see `ref/LICENSE`).

## Eurocircuits (checked 2026-12-19, dropped)

Their online calculator, no account: 6-layer 50 x 40 mm x10 (standard pool, 7 WD) EUR 235.20 net,
4-layer EUR 156.80 (JLC ~$50 / ~$20). Assembly: only 13 of 42 BOM lines priced without an account
(RT1062 and most parts "On Demand"), FUSB302 ~EUR 1.25 vs $0.77. 5-8x JLC on the bare board alone:
dropped (the User). The uploaded BOM and placeholder placement are in `quote/`.
