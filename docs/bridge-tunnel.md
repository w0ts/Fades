# Bridge tunnel protocol, version 1 (2026-12-14)

The bridge box is USB host to one or more controllers and a class-compliant USB MIDI device to the
iPhone/iPad (or a computer). It carries the controllers' own USB traffic, unchanged, inside SysEx
on one MIDI cable, so Fades opens a tunnelled controller exactly as a local one: same VID/PID
match, same report parser, same light writer. The box translates nothing.

Generic: any controller. The box enumerates whatever is plugged in, sends its descriptors up, and
streams its HID interrupt IN endpoints by default; endpoints of vendor-specific interfaces stream
when Fades asks for them (`OPEN`). Fades picks the driver or profile from the VID, PID and
descriptors, as on the desktop.

Reference code: the firmware's `firmware/bridge/common/tunnel_codec.c` and the Fades
crate `crates/control/src/tunnel/` (`codec.rs`). Both check the same test vectors,
`crates/control/src/tunnel/vectors.txt` in the Fades repo.

## USB device side (what the phone sees)

The box presents its own USB device (`teensy/tunnel_teensy/usbdev.cpp`, firmware 0.2 and up):

- One USB MIDI 1.0 interface: cable 0 the tunnel, then one cable per MIDI cable of each device
  behind the box, in the order the devices came (up to 15).
- A small HID interface (usage page `0xFFC9`) whose feature report `A9 45 C2 6B` restarts the box
  into the board's loader, for installing firmware (`crates/control/src/tunnel/flash.rs`).
- When a high-speed device behind it has a standard sound card, a copy of that sound card
  (`common/audio.c`), relayed both ways (`teensy/tunnel_teensy/relay.cpp`): the phone sees it as
  an ordinary USB sound card with the controller's channels.

| Cable | Port name | Carries |
|---|---|---|
| 0 | `Fades tunnel` | the tunnel: SysEx messages below, both ways |
| 1.. | the device's product name, numbered when it has several cables | plain MIDI of that device's cable, both ways |

Systems prefix the box's name: macOS and iOS show `Fades bridge Fades tunnel` and, for an S4 MK2,
`Fades bridge Traktor Kontrol S4 MK2`. Fades picks a MIDI profile for such a port by the name
after the prefix. When the devices or the sound card change, the box leaves the bus for 100 ms and
comes back with its new descriptors; its serial number changes with them, because macOS keeps the
port names of a MIDI device it has seen before and would show the old ones.

Boxes with firmware 0.1 had two cables (`Fades tunnel`, `Fades bridge MIDI`, or numbered ports
`Port 1`, `Port 2` on iOS); Fades still recognises them.

## Framing

Every message is one or more SysEx frames on cable 0:

```
F0 7D 46 54 <version> <kind> <device> <part> <flags> <packed payload ...> F7
```

| Byte | Meaning |
|---|---|
| `7D` | SysEx id for non-commercial and test use |
| `46 54` | "FT", Fades tunnel |
| version | `01` |
| kind | message kind, table below. Up (box to Fades) `01`-`3F`, down (Fades to box) `41`-`7F` |
| device | `00` the box itself, `01`-`7F` a USB device behind the box (its bus address on the box) |
| part | `00`-`7F`, index of this frame in its message |
| flags | bit 0: more frames of this message follow. Other bits 0 |

Every header byte is 7-bit. The payload is 8-bit data, 7-bit packed:

- Each group of up to 7 data bytes becomes one byte holding their top bits (bit `i` = top bit of
  data byte `i` of the group), then the bytes with their top bit cleared. 7 bytes become 8; a last
  group of `n` bytes becomes `n + 1`.
- So `packed_len = len + ceil(len / 7)`, and `len = packed_len - ceil(packed_len / 8)`. A packed
  length that is 1 more than a multiple of 8 is malformed.

### Chunking

A frame carries at most `frame_max` payload bytes before packing (256 up, and what the box
announces in `HELLO` down). A longer message is cut into frames with parts 0, 1, 2…, all with the
same kind and device, the last one with flag bit 0 clear. At most 128 frames, so 32 KiB per
message. Fades also never sends a down message over the box's `message_max`.

The receiver joins parts per (device, kind). A frame with part 0 starts a new message (dropping an
unfinished one); a frame whose part is not the next expected one drops the message being joined,
and the receiver ignores frames of that (device, kind) until the next part 0.

Up, frames of other (device, kind) pairs may come between the parts of a message (input reports
keep flowing while a descriptor is on its way). Down, Fades sends the frames of a message one after
the other, so the box joins one message at a time.

### Versions and unknown things

- A frame with another version byte is ignored whole.
- A message of an unknown kind is skipped (it is a whole SysEx, so it is skipped by its end).
- Payloads only grow at their end: a reader ignores extra bytes after the fields it knows, and
  takes missing trailing fields as their default (0).
- `ATTACH` records (TLV) of an unknown tag are skipped by their length.

All multi-byte numbers in payloads are little-endian.

## Messages

### Up: box to Fades

| Kind | Name | Device | Payload |
|---|---|---|---|
| `01` | HELLO | 0 | the box, see below |
| `02` | ATTACH | n | the device's descriptors, TLV records, see below |
| `03` | DETACH | n | empty |
| `04` | INPUT | n | `u32 time_us`, `u8 interface`, `u8 endpoint`, data |
| `05` | CONTROL_RESULT | n | `u8 tag`, `u8 status`, data read (IN requests) |
| `06` | NOTICE | 0 or n | `u8 code`, then the code's fields |

HELLO (sent at start-up, and as the answer to `HELLO_REQUEST`):

| Field | Meaning |
|---|---|
| `u8 protocol` | 1 |
| `u8 major, u8 minor, u8 patch` | firmware version |
| `u8 board` | 2 Teensy 4.1 (1 was a test board, retired: not reused) |
| `u8 host_speed` | fastest speed of the box's host port: 0 low, 1 full, 2 high |
| `u8 link_speed` | speed of the link to Fades (same coding) |
| `u16 frame_max` | payload bytes per down frame the box accepts |
| `u16 message_max` | payload bytes of a whole down message the box accepts |
| `u8 devices` | how many devices the box handles at once |

ATTACH: sent once the box has read the device's descriptors and opened its default streams. A
list of records `u8 tag`, `u16 length`, `length` bytes:

| Tag | Record |
|---|---|
| `01` | identity: `u16 vid`, `u16 pid`, `u16 bcd_device`, `u8 speed` (0 low, 1 full, 2 high), `u8 hub` (address of the hub it is on, 0 for the box's own port), `u8 port` (hub port) |
| `02` | device descriptor, raw (18 bytes) |
| `03` | the active configuration descriptor, raw and whole (`wTotalLength` bytes) |
| `04` | manufacturer string, UTF-8 |
| `05` | product string, UTF-8 |
| `06` | serial number string, UTF-8 |
| `07` | HID report descriptor: `u8 interface`, then the descriptor (one record per HID interface) |
| `08` | open streams: pairs `u8 interface`, `u8 endpoint` |

DETACH: the device is gone. Everything of that device number is forgotten (the number can come back
for another device). An ATTACH for a device number Fades already knows replaces that device, as a
DETACH then an ATTACH would. A box that starts again sends HELLO: Fades forgets every device then.

INPUT: one transfer as the device delivered it (one HID input report, report id first when the
device uses ids, exactly as the desktop HID stack hands it over; or one chunk of a vendor stream).
`time_us` is the box's clock when the transfer completed; it wraps every 71 minutes, so only
differences mean something.

CONTROL_RESULT status: 0 done, 1 the device stalled, 2 failed (transfer error, timeout), 3 no such
device, 4 busy (the box's queue is full: try again), 5 too large, 6 refused (a request the box keeps
to itself: SET_ADDRESS, SET_CONFIGURATION, SET_INTERFACE in v1).

NOTICE codes:

| Code | Fields | Meaning |
|---|---|---|
| 1 | `u32 count` | input transfers dropped since the last notice, the link to Fades being full |
| 2 | `u32 count` | down messages dropped (queue full, too large, malformed) |
| 3 | `u8 reason` | a device could not be enumerated (1 too many devices, 2 descriptors unreadable, 3 out of memory) |
| 4 | `u8 interface`, `u8 endpoint`, `u8 state` | a stream changed: 0 closed, 1 opened, 2 refused, 3 stopped after errors |
| 5 | `u8 kind` | a down message of an unknown kind was skipped |
| 6 | UTF-8 text, the rest of the message | a line of the box's own log, for debugging (Fades writes it to its log) |

### Down: Fades to box

| Kind | Name | Device | Payload |
|---|---|---|---|
| `41` | HELLO_REQUEST | 0 | empty |
| `42` | OUTPUT | n | `u8 interface`, `u8 endpoint` (OUT address), data |
| `43` | CONTROL | n | `u8 tag`, the 8-byte setup packet (`bmRequestType`, `bRequest`, `u16 wValue`, `u16 wIndex`, `u16 wLength`), then `wLength` data bytes for an OUT request |
| `44` | OPEN | n | `u8 interface`, `u8 endpoint` (IN address), `u8 flags` (bit 0: close instead) |

HELLO_REQUEST: the box answers `HELLO`, then an `ATTACH` for every device it has. Fades sends it
when it opens the port, so it never depends on having seen the box start.

OUTPUT: one transfer to an OUT endpoint, as is (a HID output report with its id first when the
device uses ids; a vendor bulk OUT chunk, for example a screen's pixels). The box opens the
endpoint on first use. Without an OUT endpoint, a HID output report goes as a control request
(`SET_REPORT`), which Fades sends as `CONTROL`.

CONTROL: any control request to the device: `SET_REPORT`/`GET_REPORT` (feature, input and output
reports), vendor requests. The box answers each with one `CONTROL_RESULT` carrying the same tag,
in the order they were sent.

OPEN: starts (or stops) a stream from an IN endpoint the box did not open by default, such as the
bulk or interrupt IN of a vendor-specific interface. The box answers with `NOTICE` 4.

## What the box streams by default

- Every interrupt IN endpoint of a HID interface (alternate setting 0), into `INPUT`.
- The bulk IN of each device's first MIDI streaming interface, onto its cables.
- The sound card's streams, while the phone has them open (outside the tunnel).
- Nothing else. No DFU, no mass storage, no vendor interface until `OPEN`.

## Flow control

- Up: when the link to Fades is full, the box drops input transfers (never parts of a message) and
  counts them; `NOTICE` 1 says how many once there is room again. `ATTACH`, `HELLO` and
  `CONTROL_RESULT` wait for room instead of being dropped.
- Down: the box queues a few messages per device; when the queue is full it drops the message and
  sends `NOTICE` 2 (and `CONTROL_RESULT` status 4 for a `CONTROL`). Lights are sent whole by Fades,
  so a dropped one is repaired by the next.

## Several devices

Every message names its device. The box's own port can take a hub; v1 boxes handle up to 4
devices (`HELLO.devices`). Each device's MIDI cables get cables of their own on the phone side.

## Size of a typical message

An S4 MK2 input report of 79 bytes: payload 6 + 79 = 85 bytes, packed 98, frame 9 + 98 + 1 = 108
SysEx bytes, carried in 36 USB-MIDI event packets (144 bytes on the wire).
