// Fades bridge box on a Teensy 4.1 (tunnel protocol v1, docs/bridge-tunnel.md).
// USB device (micro-USB, High-Speed): our own USB code (phone.h, usbdev.h), MIDI with two cables:
// cable 0 the tunnel, cable 1 the controller's own MIDI. USB host (5-pin header, High-Speed):
// the USB host library with TunnelDriver, which takes any device but a hub. Build: ../build.sh.

#include <Arduino.h>
#include <USBHost_t36.h>

#include "box.h"
#include "events.h"
#include "phone.h"
#include "relay.h"
#include "tunnel_driver.h"
#include "usbdev.h"
#include "usbmidi.h"

#define FW_MAJOR 0
#define FW_MINOR 2
#define FW_PATCH 6

USBHost host;
USBHub hub1(host);  // hubs first, so they take the hubs
USBHub hub2(host);
TunnelDriver drivers[BOX_DEVICES] = {TunnelDriver(host), TunnelDriver(host), TunnelDriver(host),
                                     TunnelDriver(host)};

static TunnelDriver *driver_of(uint8_t dev) {
  for (TunnelDriver &d : drivers) {
    if (d.address() == dev) return &d;
  }
  return nullptr;
}

// The core's own yield() is left out of the build (build.sh): nothing runs between loops.
void yield(void) {}

// What the core expects of its USB code, which this build leaves out: its crash report calls the
// USB interrupt, and printf writes go nowhere (the box logs through box_log).
extern "C" void usb_isr(void) {}
extern "C" int _write(int, void const *, size_t len) { return (int)len; }

// ---- the box's platform

static uint32_t plat_now(void) { return micros(); }

// Room in SysEx bytes: each packet carries up to 3.
static size_t plat_up_room(void) { return phone_midi_room() * 3; }

static void plat_up_frame(uint8_t const *frame, size_t len) {
  uint8_t packet[4];
  for (size_t at = 0, n; (n = usbmidi_sysex_packet(0, frame, len, at, packet)) != 0; at += n) {
    phone_midi_write(packet);
  }
}

static bool plat_up_midi(uint8_t const packet[4]) {
  if (phone_midi_room() == 0) return false;
  phone_midi_write(packet);
  return true;
}

static bool plat_open_in(uint8_t dev, uint8_t const *ep_desc, uint16_t buflen) {
  TunnelDriver *d = driver_of(dev);
  return d && d->open_in(ep_desc, buflen);
}

static void plat_close_in(uint8_t dev, uint8_t ep) {
  TunnelDriver *d = driver_of(dev);
  if (d) d->close_in(ep);
}

static bool plat_send_out(uint8_t dev, uint8_t const *ep_desc, uint8_t const *data, uint16_t len) {
  TunnelDriver *d = driver_of(dev);
  return d && d->send_out(ep_desc, data, len);
}

static bool plat_control(uint8_t dev, uint8_t const setup[8], uint8_t const *data) {
  TunnelDriver *d = driver_of(dev);
  return d && d->control_request(setup, data);
}

static bool plat_open_iso(uint8_t dev, uint8_t const *ep_desc) {
  TunnelDriver *d = driver_of(dev);
  return d && d->open_iso(ep_desc);
}

static void plat_close_iso(uint8_t dev, uint8_t ep) {
  TunnelDriver *d = driver_of(dev);
  if (d) d->close_iso(ep);
}

static box_platform_t const platform = {
    plat_now, plat_up_room, plat_up_frame, plat_up_midi, plat_open_in,
    plat_close_in, plat_send_out, plat_control, plat_open_iso, plat_close_iso,
};

// ---- loop

static void read_phone(void) {
  uint8_t packet[4];
  for (int i = 0; i < 64 && phone_midi_read(packet); i++) {
    if (usbmidi_cable(packet) >= 1) {
      box_down_midi(packet);
    } else if (usbmidi_cable(packet) == 0) {
      uint8_t bytes[3];
      size_t const n = usbmidi_packet_bytes(packet, bytes);
      box_down_bytes(bytes, n);
    }
  }
}

static void handle_events(void) {
  for (event_t const *e; (e = events_peek()) != nullptr; events_release()) {
    switch (e->kind) {
      case EV_INPUT: box_input(e->dev, e->ep, e->data, e->len, e->time_us); break;
      case EV_STOPPED: box_stream_stopped(e->dev, e->ep); break;
      case EV_DETACHED:
        box_log("device %u detached", e->dev);
        relay_gone(e->dev);
        box_detach(e->dev);
        break;
      default: break;
    }
  }
}

// While the box holds the controller port off for a host that went quiet, and a little after the
// power comes back, what it presents stays as it was: a sleeping tablet then finds the same box
// when it wakes, instead of a box that went away and came back twice.
static bool hold_layout = false;
static uint32_t hold_until = 0;  // 0: held until the port's power comes back
static constexpr uint32_t HOLD_AFTER_MS = 6000;

// What the box presents to the phone: the sound card and the MIDI cables of the devices behind it.
static void present(void) {
  if (hold_layout) return;
  static char names[BOX_CABLES][BOX_CABLE_NAME];
  size_t const cables = box_midi_ports(names, BOX_CABLES);
  size_t audio_len;
  uint8_t itfs;
  uint8_t const *audio = relay_audio(&audio_len, &itfs);
  phone_present(audio, audio_len, itfs, names, cables);
}

// The controller port's power is on only while a computer or tablet has set the box up and keeps
// its bus running. A controller with a power supply of its own can push power back into the box
// through its cable; a tablet does not take a box that already has power on its plug. With the
// port's switch off, a box unplugged from the tablet goes dark, and the tablet finds it unpowered,
// as it expects, whichever is switched on first. A cable pulled out brings no bus reset, only a
// bus gone quiet, so a bus suspended for a while counts as a host gone too.
// A controller that has not shown up some time after the port's power came on, or after it went
// away, gets the power switched off and on, which is what unplugging it and plugging it back does.
static constexpr uint32_t HOST_GONE_MS = 3000;  // longer than the box's own re-presenting
static constexpr uint32_t FIRST_KICK_MS = 4000;
static constexpr uint32_t KICK_EVERY_MS = 10000;
static constexpr uint32_t PORT_OFF_MS = 300;
static constexpr uint32_t PORT_POWER = 1u << 26;  // GPIO_EMC_40: the host port's power switch

static void port_power(bool on) {
  if (on) {
    GPIO8_DR_SET = PORT_POWER;
  } else {
    GPIO8_DR_CLEAR = PORT_POWER;
  }
}

static void run_port_power(bool any) {
  static bool powered = false;
  static uint32_t host_seen = 0;
  static uint32_t since = 0;
  static uint32_t off_at = 0;
  static bool kicked_off = false;
  static unsigned kicks = 0;
  uint32_t const now = millis();
  bool const host = usbdev_configured() && !usbdev_suspended();
  if (host) host_seen = now;
  // Released once the port has had power again long enough for the controller to come back.
  if (hold_layout && hold_until != 0 && !kicked_off && (int32_t)(now - hold_until) >= 0) {
    hold_layout = false;
  }
  if (!powered) {
    if (!host) return;
    powered = true;
    since = now;
    kicks = 0;
    box_log("set up by the host: the controller port's power goes on");
    port_power(true);
    if (hold_layout) hold_until = (now + HOLD_AFTER_MS) | 1;
    return;
  }
  if (!host && now - host_seen >= HOST_GONE_MS) {
    box_log(usbdev_configured() ? "the host's bus is quiet: the controller port's power goes off"
                                : "the host is gone: the controller port's power goes off");
    port_power(false);
    powered = false;
    kicked_off = false;
    if (usbdev_configured()) {  // still set up: a host asleep, or the cable out
      hold_layout = true;
      hold_until = 0;
    }
    return;
  }
  if (kicked_off) {
    if (now - off_at >= PORT_OFF_MS) {
      port_power(true);
      kicked_off = false;
      since = now;
    }
    return;
  }
  if (any) {
    since = now;
    kicks = 0;
    return;
  }
  if (now - since < (kicks == 0 ? FIRST_KICK_MS : KICK_EVERY_MS)) return;
  kicks++;
  box_log("no device for %lu ms: the port's power goes off and on (%u)",
          (unsigned long)(now - since), kicks);
  port_power(false);
  kicked_off = true;
  off_at = now;
}

void setup() {
  pinMode(LED_BUILTIN, OUTPUT);
  box_init(&platform, box_hello_t{FW_MAJOR, FW_MINOR, FW_PATCH, BOX_BOARD_TEENSY41, BOX_SPEED_HIGH,
                                  BOX_SPEED_HIGH});
  // Why the board last started (power on, brown-out, watchdog...): the reset status bits.
  uint32_t const reset = SRC_SRSR;
  SRC_SRSR = reset;  // cleared, so the next start shows its own cause
  box_log("box started: firmware %u.%u.%u, reset status %08lx", FW_MAJOR, FW_MINOR, FW_PATCH,
          (unsigned long)reset);
  present();
  host.begin();
  port_power(false);  // until a host sets the box up (run_port_power)
}

void loop() {
  host.Task();
  bool any = false;
  for (TunnelDriver &d : drivers) {
    d.poll();
    any |= d.address() != 0;
  }
  handle_events();
  read_phone();
  box_poll();
  relay_poll();
  static uint32_t presented = 0;
  if (millis() - presented >= 50) {
    presented = millis();
    present();
  }
  phone_poll();
  digitalWriteFast(LED_BUILTIN, any);
  run_port_power(any);
  static uint32_t logged = 0;
  if (millis() - logged >= 1000) {
    logged = millis();
    for (TunnelDriver &d : drivers) d.log_iso();
    relay_log();
  }
}
