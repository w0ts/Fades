# Traktor Kontrol S4 MK2 on iOS and iPadOS

How Fades talks to the S4 MK2 on an iPad: its controls and its lights, next to
the audio that already works as a class-compliant interface. Checked on an
iPad (10th generation, USB-C) with the S4 MK2 plugged in directly.

On the desktop the controller is a HID device. iOS and iPadOS give apps no
access to HID devices of this kind, so there the same reports travel over
another of the controller's USB interfaces: its accessory interface, which an
app opens through the system's External Accessory framework.

## At a glance

| | Desktop | iOS / iPadOS |
|---|---|---|
| Audio | class-compliant USB audio | the same |
| Controls | HID input reports 1 and 2 | the same two reports, in one frame, over the accessory session |
| Lights | HID output reports 0x80, 0x81, 0x82 | their contents, in one frame, over the accessory session |
| Stored knob calibration | HID feature reports 0xD0 to 0xD5 | can be asked for over the session; **not used yet**, defaults apply |
| MIDI port | not used | visible, carries nothing |

## The controller's USB interfaces

The S4 MK2 (vendor 0x17CC, product 0x1310) has one configuration with seven
interfaces:

| Interface | What |
|---|---|
| 0 to 2 | audio |
| 3 | MIDI |
| 4 | HID (what the desktop uses) |
| 5 | firmware update |
| 6 | accessory interface: vendor class 0xFF, subclass 0xF0, bulk out 0x04, bulk in 0x85, interrupt in 0x86 |

## Opening the session

1. **Declare the protocol.** The controller announces one protocol name:

   ```
   com.native-instruments.traktordj.kontrols4mk2
   ```

   The app's `Info.plist` must list it under
   `UISupportedExternalAccessoryProtocols` (`scripts/ios-bundle.sh` writes it).
   Without that entry the system shows the app no accessory at all:
   `EAAccessoryManager.connectedAccessories` stays empty.
2. **Find the accessory** whose `protocolStrings` holds that name and open an
   `EASession` with it for that protocol.
3. **Open both streams**, input and output, scheduled on the main run loop.

Things that go wrong otherwise:

- **Main queue only.** The accessory manager answers only on the main queue
  (from another thread it reports no accessories), and a session's streams
  deliver nothing when they are scheduled on another thread's run loop.
  `accessory/session.rs` makes the session, reads and writes on the main queue
  and hands the bytes to the controller thread.
- **One app at a time.** While another app holds the session, opening it is
  refused. Close the other app first.
- **Plug it in fresh.** The controller offers its accessory link only during
  the first five seconds or so after it is plugged in (or switched on). A
  device that is the direct USB host always catches it. Behind anything that
  enumerates the controller first and only later passes it on, the link never
  comes up, and neither a USB reset nor a new configuration brings it back:
  only unplugging and plugging the controller again does.

A development build signed with an ordinary wildcard profile opens the session;
no special entitlement was needed. Whether a store build needs more than that
has not been checked.

## Frames

Everything inside the session is framed the same way: a five byte header, then
the body.

| Bytes | What |
|---|---|
| 0, 1 | the mark (see below) |
| 2, 3 | the body's length, big end first |
| 4 | zero |
| 5 … | the body |

Several frames can arrive in one read, and a frame can be split over two reads.

### Controls, from the controller

Mark `33 C3`, body of 99 bytes: the two HID input reports one after the other,
each with its report id first and cut to the bytes the controller uses.

| Body bytes | What |
|---|---|
| 0 to 19 | report 1 (id `01`): jog wheels and buttons |
| 20 to 98 | report 2 (id `02`): encoders, knobs and faders |

Inside each report the layout is the HID one (`crates/control/src/kontrol/s4mk2.rs`),
so the same decoder reads both. The controller sends a frame only when
something changed, and needs no command to start: frames flow as soon as the
session is open.

### Lights, to the controller

Mark `B3 C3`, body of 175 bytes: the id `83`, then the contents of the three
HID light reports one after the other, without their own ids.

| Body bytes | What |
|---|---|
| 0 | `83` |
| 1 to 52 | the 52 bytes of HID report 0x80 |
| 53 to 114 | the 62 bytes of HID report 0x81 |
| 115 to 174 | the 60 bytes of HID report 0x82 |

Each byte is one light's level as over HID, `00` off to `7F` full. The frame
always carries every light, so one frame sets the whole surface. Nothing has
to be sent first.

A frame of lights with the controls' mark, or with the HID report ids in front
of each block, is accepted by the stream and ignored by the controller.

### Asking for a report

Mark `33 C3`, body of one byte: a report id. The controller answers with a
frame under the same mark whose body is that report, id first.

| Asked | Answer |
|---|---|
| `01` | the 99 byte controls body, as it stands now |
| `D0` to `D5` | the stored calibration, 33 bytes each with the id |

Fades does not ask for these yet. On iOS the knobs and faders therefore use the
default calibration, not the values stored in the controller.

## In the code

| Where | What |
|---|---|
| `crates/control/src/kontrol/accessory.rs` | the frames: splitting what was read, the reports in a body, the frame of lights; tests next to it |
| `crates/control/src/kontrol/accessory/session.rs` | the session on the main queue: open, read, write (iOS only) |
| `crates/control/src/s4mk3.rs`, `supervise` and `read_accessory` under `cfg(target_os = "ios")` | keeps the controller connected, decodes its frames, sends the lights when they change and a dark frame on letting go |
| `scripts/ios-bundle.sh` | the protocol entry in `Info.plist` |

A test checks that the bundle script lists the protocol the link asks for, so
the two cannot drift apart.

## Trying it

1. `scripts/ios-device.sh "<device name>"` builds, signs and installs.
2. Close any other app that uses the controller.
3. Plug the S4 MK2 into the iPad (directly or through a hub), freshly.
4. Open Fades. The log says the controller connected as an accessory; the
   controls drive the app and the lights follow it.

## Open

- Read the stored calibration over the session (the format is above).
- Other controllers of the family announce accessory protocols of their own.
  None has been tried; each would need its own frame sizes checked.
