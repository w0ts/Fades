"""Fades bridge board: parts and connections (one source for all variants).

Variants: base (always), simple (5 V input only), pd (USB PD charge-through, sheet to come),
direct (no hub: controller port straight to socket 1), hub (USB2514B + 4 sockets).
Each part carries the variants it is fitted in; 'all' = every variant.
"""

import os
REF_LIB = os.path.join(os.path.dirname(os.path.abspath(__file__)), '..', 'ref', 'MIMXRT1062DVJ6B.kicad_sym')

R0402 = 'Resistor_SMD:R_0402_1005Metric'
C0402 = 'Capacitor_SMD:C_0402_1005Metric'
C0603 = 'Capacitor_SMD:C_0603_1608Metric'
C0805 = 'Capacitor_SMD:C_0805_2012Metric'

PARTS = []
NOTES = []


def P(block, prefix, sym, value, fp, nets, lcsc='', fit='all', note=''):
    PARTS.append(dict(block=block, prefix=prefix, sym=sym, value=value, fp=fp,
                      nets=nets, lcsc=lcsc, fit=fit, note=note))


def R(block, value, a, b, fit='all', lcsc='', fp=R0402):
    P(block, 'R', 'Device:R', value, fp, {'1': a, '2': b}, lcsc, fit)


def C(block, value, a, b='GND', fp=C0402, fit='all', lcsc=''):
    if fp == C0402 and value.startswith('4.7uF'):
        fp = C0603  # no 4.7 uF in 0402 among JLC basic parts
    P(block, 'C', 'Device:C', value, fp, {'1': a, '2': b}, lcsc, fit)


# ---------------------------------------------------------------- MCU
P('mcu', 'U', 'ref:MIMXRT1062DVJ6B', 'MIMXRT1062CVL5B',
  'bridge:LFBGA-196_10x10mm_Layout14x14_P0.65mm', {
      r'^(VSS|DCDC_GND)(_\d+)?$': 'GND', r'^TEST_MODE$': 'GND', r'^NGND_KEL0$': 'GND',
      r'^(DCDC_IN|DCDC__?IN_Q)(_\d+)?$': '+3V3',
      r'^(VDD_HIGH_IN|VDDA_ADC_3P3|VDD_SNVS_IN)$': '+3V3',
      r'^(NVCC_GPIO|NVCC_EMC|NVCC_SD0|NVCC_SD1)(_\d+)?$': '+3V3',
      r'^(VDD_SOC_IN)(_\d+)?$': 'VDD_SOC', r'^DCDC_SENSE$': 'VDD_SOC',
      r'^DCDC_LP(_\d+)?$': 'DCDC_LP',
      r'^VDD_HIGH_CAP$': 'VDD_HIGH_CAP', r'^VDD_SNVS_CAP$': 'VDD_SNVS_CAP',
      r'^VDD_USB_CAP$': 'VDD_USB_CAP', r'^NVCC_PLL$': 'NVCC_PLL',
      r'^DCDC_PSWITCH$': 'DCDC_PSWITCH', r'^POR_B$': 'POR_B',
      r'^USB_OTG1_DP$': 'DEV_DP', r'^USB_OTG1_DN$': 'DEV_DN', r'^USB_OTG1_VBUS$': 'DEV_VBUS_SENSE',
      r'^USB_OTG2_DP$': 'HOST_DP', r'^USB_OTG2_DN$': 'HOST_DN', r'^USB_OTG2_VBUS$': 'HOST_VBUS_SENSE',
      r'^XTALI$': 'XT24_IN', r'^XTALO$': 'XT24_OUT',
      r'^RTC_XTALI$': 'GND', r'^RTC_XTALO$': '',  # no 32 kHz crystal: on-chip 40 kHz oscillator (NXP)
      r'^GPIO_SD_B1_06$': 'FLASH_CS', r'^GPIO_SD_B1_07$': 'FLASH_CLK',
      r'^GPIO_SD_B1_08$': 'FLASH_IO0', r'^GPIO_SD_B1_09$': 'FLASH_IO1',
      r'^GPIO_SD_B1_10$': 'FLASH_IO2', r'^GPIO_SD_B1_11$': 'FLASH_IO3',
      r'^GPIO_AD_B0_04$': 'BOOT_MODE0',
      r'^GPIO_B0_03$': 'LED',
      r'^GPIO_EMC_40$': 'HOST_PWR_EN',
      r'^GPIO_AD_B0_06$': 'SWDIO', r'^GPIO_AD_B0_07$': 'SWCLK',
      r'^GPIO_AD_B1_00$': 'I2C_SCL', r'^GPIO_AD_B1_01$': 'I2C_SDA',
      r'^GPIO_AD_B1_02$': 'PDIN_INT_N', r'^GPIO_AD_B1_03$': 'PDDEV_INT_N',
      r'^GPIO_AD_B1_07$': 'I2C3_SCL', r'^GPIO_AD_B1_06$': 'I2C3_SDA', r'^GPIO_AD_B1_08$': 'IPAD_VBUS_EN',
  }, lcsc='C2990557')

# decoupling: one set per supply group, as on the Teensy 4.1 (PJRC schematic41.png, 18 caps on its RT1062);
# NXP's HDG Table 2 asks for one per ball. Place each next to the named balls.
DEC_3V3 = [  # (value, where)
    ('22uF', 'DCDC_IN L1/L2'), ('4.7uF', 'DCDC_IN L1/L2'), ('0.22uF', 'DCDC_IN L1/L2'),
    ('4.7uF', 'NVCC_GPIO/EMC/SD, VDD_HIGH_IN, VDDA_ADC'), ('0.22uF', 'NVCC group'), ('100nF', 'NVCC group'),
    ('0.22uF', 'VDD_SNVS_IN M9'),
]
for v, where in DEC_3V3:
    P('mcu_dec', 'C', 'Device:C', v, C0603 if v == '22uF' else C0402, {'1': '+3V3', '2': 'GND'}, note=where)
for v in ('22uF', '4.7uF', '0.22uF', '100nF'):
    P('mcu_dec', 'C', 'Device:C', v, C0603 if v == '22uF' else C0402, {'1': 'VDD_SOC', '2': 'GND'},
      note='VDD_SOC_IN F6/F7/F8...')
P('mcu_dec', 'L', 'Device:L', '4.7uH 5.5A', 'Inductor_SMD:L_Bourns_SRP7028A_7.3x6.6mm',
  {'1': 'DCDC_LP', '2': 'VDD_SOC'}, lcsc='C207840', note='same part as the 5 V coil (one type less); NXP: >1 A, <0.2 ohm')
C('mcu_dec', '4.7uF', 'VDD_HIGH_CAP'); C('mcu_dec', '0.22uF', 'VDD_HIGH_CAP')
C('mcu_dec', '4.7uF', 'VDD_SNVS_CAP'); C('mcu_dec', '0.22uF', 'VDD_SNVS_CAP')
C('mcu_dec', '0.22uF', 'VDD_USB_CAP'); C('mcu_dec', '0.22uF', 'NVCC_PLL')
C('mcu_dec', '1uF 10V', 'DEV_VBUS_SENSE'); C('mcu_dec', '1uF 10V', 'HOST_VBUS_SENSE')

# reset / power switch / boot
R('boot', '10k', '+3V3', 'POR_B'); C('boot', '100nF', 'POR_B')
P('boot', 'SW', 'Switch:SW_Push', 'RESET', 'Button_Switch_SMD:SW_Push_1P1T_XKB_TS-1187A',
  {'1': 'POR_B', '2': 'GND'}, lcsc='C318884')
R('boot', '10k', '+3V3', 'DCDC_PSWITCH'); C('boot', '1uF', 'DCDC_PSWITCH')
P('boot', 'D', 'Device:D_Schottky', 'BAT60B', 'Diode_SMD:D_SOD-323', {'1': '+3V3', '2': 'DCDC_PSWITCH'},
  lcsc='C7502695', note='discharges the delay cap on a fast power cycle')
P('boot', 'SW', 'Switch:SW_Push', 'BOOT', 'Button_Switch_SMD:SW_Push_1P1T_XKB_TS-1187A',
  {'1': '+3V3', '2': 'BOOT_MODE0'}, lcsc='C318884', note='NXP HDG: a switch to the rail needs no pull-down')
R('boot', '1k', 'LED', 'LED_A')
P('boot', 'D', 'Device:LED', 'red', 'LED_SMD:LED_0603_1608Metric', {'2': 'LED_A', '1': 'GND'}, lcsc='C2286')
for n in ('SWDIO', 'SWCLK', '+3V3', 'GND', 'POR_B'):
    P('boot', 'TP', 'Connector:TestPoint', n, 'TestPoint:TestPoint_Pad_D1.0mm', {'1': n}, fit='all')

# flash + clocks
P('mem', 'U', 'Memory_Flash:W25Q16JVSS', 'GD25Q16ETIGR', 'Package_SO:SOIC-8_3.9x4.9mm_P1.27mm', {
    '1': 'FLASH_CS', '6': 'FLASH_CLK', '5': 'FLASH_IO0', '2': 'FLASH_IO1',
    '3': 'FLASH_IO2', '7': 'FLASH_IO3', '8': '+3V3', '4': 'GND'},
  lcsc='C2904431')
C('mem', '100nF', '+3V3'); R('mem', '10k', '+3V3', 'FLASH_CS')
P('mem', 'Y', 'Device:Crystal_GND24', '24MHz', 'Crystal:Crystal_SMD_3225-4Pin_3.2x2.5mm',
  {'1': 'XT24_IN', '3': 'XT24_OUT', '2': 'GND', '4': 'GND'}, lcsc='C70571')
C('mem', '27pF', 'XT24_IN'); C('mem', '27pF', 'XT24_OUT')
R('mem', '2.2M', 'XT24_IN', 'GND', fp='Resistor_SMD:R_0603_1608Metric', lcsc='C22938')
R('mem', '2.2k', '+3V3', 'I2C_SCL'); R('mem', '2.2k', '+3V3', 'I2C_SDA')

# ---------------------------------------------------------------- power
P('power', 'J', 'Connector:USB_C_Receptacle_USB2.0_16P', 'iPad / iPhone',
  'Connector_USB:USB_C_Receptacle_HRO_TYPE-C-31-M-12', {
      'VBUS': 'VBUS_DEV', 'CC1': 'CC1_DEV', 'CC2': 'CC2_DEV', 'D+': 'DEV_DP', 'D-': 'DEV_DN',
      '^GND$': 'GND', 'SHIELD': 'GND'}, lcsc='C165948', note='USB device port to the iPad')
R('power', '5.1k', 'CC1_DEV', 'GND', fit='simple'); R('power', '5.1k', 'CC2_DEV', 'GND', fit='simple')
P('power', 'U', 'Power_Protection:USBLC6-2SC6', 'USBLC6-2SC6', 'Package_TO_SOT_SMD:SOT-23-6',
  {'1': 'DEV_DP', '6': 'DEV_DP', '3': 'DEV_DN', '4': 'DEV_DN', '2': 'GND', '5': '+5V'}, lcsc='C558442')
R('power', '0R', 'VBUS_DEV', 'DEV_VBUS_SENSE', fit='simple')
R('power', '0R', '+5V', 'DEV_VBUS_SENSE', fit='pd')
P('power', 'J', 'Connector:USB_C_Receptacle_USB2.0_16P', 'Power in',
  'Connector_USB:USB_C_Receptacle_HRO_TYPE-C-31-M-12', {
      'VBUS': 'VBUS_IN', 'CC1': 'CC1_IN', 'CC2': 'CC2_IN', '^GND$': 'GND', 'SHIELD': 'GND'},
  lcsc='C165948', note='charger')
R('power', '5.1k', 'CC1_IN', 'GND', fit='simple'); R('power', '5.1k', 'CC2_IN', 'GND', fit='simple')
P('power', 'U', 'Power_Management:TPS2116DRL', 'TPS2116', 'Package_TO_SOT_SMD:SOT-583-8', {
    'VIN1': 'VBUS_IN', 'VIN2': 'VBUS_DEV_MUX', 'VOUT': '+5V', 'GND': 'GND', 'PR1': 'PR1',
    'MODE': 'VBUS_IN', 'ST': ''}, lcsc='C3235557', fit='simple',
  note='charger first, iPad VBUS second')
R('power', '0R', 'VBUS_DEV', 'VBUS_DEV_MUX', fit='simple')
R('power', '100k', 'VBUS_IN', 'PR1', fit='simple'); R('power', '100k', 'PR1', 'GND', fit='simple')
C('power', '10uF 10V', 'VBUS_DEV', fp=C0603)
for _ in range(3):  # bulk on +5V from basic ceramics (no electrolytic type)
    C('power', '22uF 25V', '+5V', fp=C0805)
C('power', '22uF', '+5V', fp=C0805)
P('power', 'U', 'Regulator_Linear:AMS1117-3.3', 'AMS1117-3.3', 'Package_TO_SOT_SMD:SOT-223-3_TabPin2',
  {'VI': '+5V', 'VO': '+3V3', 'GND': 'GND', 'ADJ': 'GND'}, lcsc='C6186')
C('power', '22uF', '+3V3', fp=C0805); C('power', '10uF 10V', '+5V', fp=C0603)
for n in ('GND', 'VBUS_IN', 'VBUS_DEV', 'VIN_SYS', '+5V'):
    P('power', '#FLG', 'power:PWR_FLAG', 'PWR_FLAG', '', {'1': n}, fit='all')

# ---------------------------------------------------------------- controller side
# one socket, straight from the host port; power switch enabled by the MCU
R('host', '0R', '+5V', 'HOST_VBUS_SENSE')
P('ports', 'U', 'bridge:SY6280AAC', 'SY6280AAC', 'Package_TO_SOT_SMD:SOT-23-5', {
    'IN': '+5V', 'GND': 'GND', 'EN': 'HOST_PWR_EN', 'ISET': 'P1_ISET', 'OUT': 'P1_VBUS'},
  lcsc='C55136', note='1.74 A')
R('ports', '3.9k', 'P1_ISET', 'GND')
C('ports', '22uF', 'P1_VBUS', fp=C0805)
P('ports', 'J', 'Connector:USB_C_Receptacle_USB2.0_16P', 'Controller',
  'Connector_USB:USB_C_Receptacle_HRO_TYPE-C-31-M-12', {
      'VBUS': 'P1_VBUS', 'CC1': 'CC1_HOST', 'CC2': 'CC2_HOST', 'D+': 'HOST_DP', 'D-': 'HOST_DN',
      '^GND$': 'GND', 'SHIELD': 'GND'}, lcsc='C165948', note='same socket as the others (one type less)')
R('ports', '56k', '+5V', 'CC1_HOST'); R('ports', '56k', '+5V', 'CC2_HOST')  # Rp: default USB power
P('ports', 'U', 'Power_Protection:USBLC6-2SC6', 'USBLC6-2SC6', 'Package_TO_SOT_SMD:SOT-23-6',
  {'1': 'HOST_DP', '6': 'HOST_DP', '3': 'HOST_DN', '4': 'HOST_DN', '2': 'GND', '5': 'P1_VBUS'}, lcsc='C558442')
R('ports', '10k', 'HOST_PWR_EN', 'GND')


# ---------------------------------------------------------------- USB PD (two FUSB302, PD logic in the RT1062)
FUSB = ('Interface_USB:FUSB302BMPX', 'FUSB302BMPX', 'Package_DFN_QFN:WQFN-14-1EP_2.5x2.5mm_P0.5mm_EP1.45x1.45mm')
# Charger port (sink). Fixed Rd: the charger gives 5 V while the board is still off, the board starts
# on it (the buck passes ~5 V through), then the RT1062 asks for 9 V over LPI2C1.
P('pd', 'U', FUSB[0], FUSB[1], FUSB[2], {
    'VBUS': 'VBUS_IN', 'VDD': '+3V3', 'CC1': 'CC1_IN', 'CC2': 'CC2_IN', 'SCL': 'I2C_SCL', 'SDA': 'I2C_SDA',
    'INT_N': 'PDIN_INT_N', 'VCONN': '', 'GND': 'GND'}, lcsc='C132291', note='charger PD, I2C1 0x22')
R('pd', '5.1k', 'CC1_IN', 'GND'); R('pd', '5.1k', 'CC2_IN', 'GND')
C('pd', '1uF', '+3V3'); C('pd', '100nF', '+3V3')
R('pd', '10k', '+3V3', 'PDIN_INT_N')
P('pd', 'D', 'Device:D_TVS', 'SMAJ13A', 'Diode_SMD:D_SMA', {'1': 'VBUS_IN', '2': 'GND'}, lcsc='C19077533')
C('pd', '10uF 25V', 'VBUS_IN', fp=C0805)
R('pd', '0R', 'VBUS_IN', 'VIN_SYS')
# 5 V for the board, the controller and the iPad (up to 5 A)
P('pd', 'U', 'Regulator_Switching:TPS565208', 'TPS565201', 'Package_TO_SOT_SMD:SOT-23-6', {
    'VIN': 'VIN_SYS', 'EN': 'VIN_SYS', 'GND': 'GND', 'SW': 'BUCK_SW', 'VBST': 'BUCK_BST', 'FB': 'BUCK_FB'},
  lcsc='C327676', note='17 V max input')
P('pd', 'L', 'Device:L', '4.7uH 5.5A', 'Inductor_SMD:L_Bourns_SRP7028A_7.3x6.6mm', {'1': 'BUCK_SW', '2': '+5V'},
  lcsc='C207840')
C('pd', '100nF', 'BUCK_BST', 'BUCK_SW')
R('pd', '56k', '+5V', 'BUCK_FB'); R('pd', '10k', 'BUCK_FB', 'GND')
C('pd', '22uF 25V', 'VIN_SYS', fp='Capacitor_SMD:C_1206_3216Metric')
for _ in range(3):
    C('pd', '22uF', '+5V', fp=C0805)
# iPad port (source, then a data role swap so the board stays the USB device), over LPI2C3
P('pd', 'U', FUSB[0], FUSB[1], FUSB[2], {
    'VBUS': 'VBUS_DEV', 'VDD': '+3V3', 'CC1': 'CC1_DEV', 'CC2': 'CC2_DEV', 'SCL': 'I2C3_SCL', 'SDA': 'I2C3_SDA',
    'INT_N': 'PDDEV_INT_N', 'VCONN': '', 'GND': 'GND'}, lcsc='C132291', note='iPad PD, I2C3 0x22')
C('pd', '1uF', '+3V3'); C('pd', '100nF', '+3V3')
R('pd', '10k', '+3V3', 'PDDEV_INT_N')
R('pd', '2.2k', '+3V3', 'I2C3_SCL'); R('pd', '2.2k', '+3V3', 'I2C3_SDA')
# 5 V switch to the iPad: two PMOS back to back (common source), off by default, turned on by the RT1062 after
# the PD contract. Blocks BOTH ways when off: the board's 5 V never reaches an unattached iPad, and the iPad's VBUS
# never feeds +5V (and through the buck's body diode out of the charger socket, which a charger then refuses).
P('pd', 'Q', 'Transistor_FET:AO3401A', 'AO3401A', 'Package_TO_SOT_SMD:SOT-23',
  {'1': 'IPAD_G', '2': 'IPAD_S', '3': '+5V'}, lcsc='C15127', note='board side, 3 A')
P('pd', 'Q', 'Transistor_FET:AO3401A', 'AO3401A', 'Package_TO_SOT_SMD:SOT-23',
  {'1': 'IPAD_G', '2': 'IPAD_S', '3': 'VBUS_DEV'}, lcsc='C15127', note='iPad side, 3 A')
R('pd', '100k', 'IPAD_S', 'IPAD_G')
P('pd', 'Q', 'Transistor_FET:AO3400A', 'AO3400A', 'Package_TO_SOT_SMD:SOT-23',
  {'1': 'IPAD_VBUS_EN', '2': 'GND', '3': 'IPAD_G'}, lcsc='C20917')
R('pd', '10k', 'IPAD_VBUS_EN', 'GND')
P('pd', 'D', 'Device:D_TVS', 'SMAJ13A', 'Diode_SMD:D_SMA', {'1': 'VBUS_DEV', '2': 'GND'}, lcsc='C19077533')
C('pd', '10uF 10V', 'VBUS_DEV', fp=C0603)
R('pd', '10k', 'VBUS_DEV', 'GND')  # discharge after unplug

NOTES += [
    ('title', 'Fades bridge board - stage 1 schematic (draft for review)'),
    ('mcu', 'MCU: i.MX RT1062 (CVL5B, 0.65 mm BGA). Same USB ports as the Teensy 4.1: OTG1 = iPad (device), OTG2 = controllers (host).'),
    ('mcu_dec', 'Decoupling per NXP MIMXRT105060HDUG Table 2 (place each next to the ball in its note). DCDC inductor per NXP: 4.7-10 uH, >1 A, <0.2 ohm.'),
    ('boot', 'Boot: BOOT_MODE[1:0] on the chip\'s own 100k pull-downs = 00 = boot from fuses. New chip (BT_FUSE_SEL blank) -> ROM USB loader on the iPad port; the first flash writes the firmware and burns BT_FUSE_SEL=1 (one bit, once); the BOOT_CFG fuses stay blank = 0 = FlexSPI NOR, so the 12 BOOT_CFG pins are ignored and free (as on the Teensy 4.1). Hold BOOT + press RESET = 01 = USB loader for recovery. TO CHECK in IMXRT1060RM System Boot: 00 + BT_FUSE_SEL=0 -> serial downloader. DCDC_PSWITCH: 10k/1uF reaches half of 3.3 V after ~7 ms (NXP: >1 ms after DCDC_IN); the diode empties it on a fast power cycle.'),
    ('mem', 'Flash GD25Q16E on FlexSPI A (quad mode set by the boot header, to check). 24 MHz: CL 18 pF -> 27 pF, XTALI biased by 2.2M to GND (NXP). No 32 kHz crystal: RTC_XTALI to GND, RTC_XTALO open, on-chip 40 kHz oscillator (NXP HDG).'),
    ('power', 'Charger port: see the PD block. The board runs from +5V; the RT1062 sees its USB VBUS from +5V.'),
    ('host', 'Fit "direct": 0R links send the host port straight to socket 1. Fit "hub": the links go to the USB2514B instead.'),
    ('ports', 'One controller socket straight on the host port (a hub can be plugged in). SY6280: ILIM = 6800/RSET, 3.9k = 1.74 A (2 A max). Controller socket is USB-C like the other two (USB-C to USB-B cable for the S4); 56k Rp = default USB power.'),
    ('pd', 'PD by two FUSB302 (same part, one on LPI2C1, one on LPI2C3: both are 0x22). Charger: fixed Rd 5.1k so the charger gives 5 V to a board that is off; the board starts, the RT1062 asks 9 V / 3 A. Buck -> 5 V / 5 A. iPad: FUSB302 shows Rp, PD contract 5 V / 3 A, data role swap so the board stays the USB device; the RT1062 turns the PMOS on. The board needs the charger (the iPad does not power it). To check: FUSB302 with external Rd, VCONN pins left open.'),
]

# This board is the PD, one-socket version (the User, 2026-12-19): the 5 V-only parts are left out.
PARTS[:] = [p for p in PARTS if p['fit'] in ('all', 'pd')]
for p in PARTS:
    p['fit'] = 'all'
