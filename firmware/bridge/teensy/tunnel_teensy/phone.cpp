#include "phone.h"

#include <Arduino.h>
#include <string.h>

#include "box.h"
#include "packet_ring.h"
#include "relay.h"
#include "usbdesc.h"
#include "usbdev.h"

namespace {

constexpr uint16_t LAYOUT_PLAIN = 0x0200;  // device release: changes with what is presented
constexpr uint16_t LAYOUT_AUDIO = 0x0201;
constexpr uint32_t RX_PACKETS = 1024;
constexpr uint32_t RESTART_DELAY_MS = 20;  // lets the host see its request acknowledged
constexpr uint32_t ABSENT_MS = 100;         // unplugged that long, so the host notices

uint8_t device_desc[18];
uint8_t config[USBDESC_CONFIG_MAX];
usbdev_config_t usb;

// What is presented, and what is to be.
struct Layout {
  uint8_t audio[USBDESC_CONFIG_MAX - 512];
  size_t audio_len;
  uint8_t audio_itfs;
  char names[BOX_CABLES][BOX_CABLE_NAME];
  size_t cables;
};
Layout shown, wanted;
bool started;
uint32_t absent_since;  // millis() when the box went away to change its layout, 0 when not

uint32_t rx_slots[RX_PACKETS];
packet_ring_t rx;
uint8_t tx[USBDEV_EP_BUF];
size_t tx_len;
volatile uint32_t restart_at;  // millis() when asked, 0 when not

uint8_t const *hid_report(uint8_t interface, uint16_t *len) {
  if (interface != USBDESC_ITF_RESTART) return nullptr;
  return usbdesc_restart_report(len);
}

int request(uint8_t const setup[8], uint8_t const *data) {
  bool const to_restart_itf = (setup[0] & 0x1F) == 1 && setup[4] == USBDESC_ITF_RESTART;
  if (to_restart_itf && setup[0] == 0x21) {
    if (setup[1] == 0x09 && data && usbdesc_is_restart(data, setup[6] | (setup[7] << 8))) {
      restart_at = millis() | 1;
    }
    if (setup[1] == 0x09 || setup[1] == 0x0A) {  // SET_REPORT, SET_IDLE
      usbdev_control_reply(nullptr, 0);
      return USBDEV_REPLY;
    }
  }
  return relay_request(setup, data);
}

void received(uint8_t ep, uint8_t const *data, uint16_t len) {
  if (ep != USBDESC_EP_MIDI) {
    relay_received(ep, data, len);
    return;
  }
  for (uint16_t at = 0; at + 4 <= len; at += 4) {
    if (data[at] != 0) packet_ring_push(&rx, data + at);
  }
}

// The serial number names the layout: computers that remember a MIDI device's port names by
// its identity then see the new names as a new device.
char serial[12];

void make_serial(Layout const &l) {
  uint32_t h = 2166136261u;  // FNV-1a over what is presented
  auto mix = [&h](uint8_t const *p, size_t n) {
    for (size_t i = 0; i < n; i++) h = (h ^ p[i]) * 16777619u;
  };
  mix(l.audio, l.audio_len);
  mix(reinterpret_cast<uint8_t const *>(l.names), sizeof(l.names[0]) * l.cables);
  static char const hex[] = "0123456789ABCDEF";
  serial[0] = 'B';
  for (int i = 0; i < 8; i++) serial[1 + i] = hex[(h >> (28 - 4 * i)) & 0xF];
  serial[9] = 0;
}

char const *string(uint8_t index) {
  if (index == 3) return serial;
  if (index > USBDESC_STRING_CABLES && index - USBDESC_STRING_CABLES - 1u < shown.cables) {
    return shown.names[index - USBDESC_STRING_CABLES - 1];
  }
  return usbdesc_string(index);
}

void configured(bool on) {
  if (!on) relay_phone_reset();
}

void interface(uint8_t itf, uint8_t alt) { relay_interface(itf, alt); }

void microframe(uint16_t frindex) { relay_microframe(frindex); }

void start() {
  make_serial(shown);
  packet_ring_init(&rx, rx_slots, RX_PACKETS);
  tx_len = 0;
  usbdesc_device(device_desc, shown.audio_len ? LAYOUT_AUDIO : LAYOUT_PLAIN);
  memset(&usb, 0, sizeof(usb));
  usb.device = device_desc;
  usb.config = config;
  usb.config_len = (uint16_t)usbdesc_config(config, sizeof(config), (uint8_t)(1 + shown.cables),
                                            shown.audio, shown.audio_len, shown.audio_itfs);
  usb.hid_report = hid_report;
  usb.string = string;
  usb.request = request;
  usb.received = received;
  usb.configured = configured;
  usb.interface = interface;
  usb.microframe = microframe;
  usbdev_start(&usb);
  started = true;
}

bool same(Layout const &a, Layout const &b) {
  return a.audio_len == b.audio_len && a.audio_itfs == b.audio_itfs && a.cables == b.cables &&
         memcmp(a.audio, b.audio, a.audio_len) == 0 &&
         memcmp(a.names, b.names, sizeof(a.names[0]) * a.cables) == 0;
}

}  // namespace

void phone_present(uint8_t const *audio, size_t audio_len, uint8_t audio_itfs,
                   char const names[][BOX_CABLE_NAME], size_t cables) {
  if (audio_len > sizeof(wanted.audio)) audio_len = 0;  // too big to carry: left out
  if (cables > BOX_CABLES) cables = BOX_CABLES;
  wanted.audio_len = audio_len;
  wanted.audio_itfs = audio_len ? audio_itfs : 0;
  if (audio_len) memcpy(wanted.audio, audio, audio_len);
  wanted.cables = cables;
  memset(wanted.names, 0, sizeof(wanted.names));
  for (size_t i = 0; i < cables; i++) memcpy(wanted.names[i], names[i], BOX_CABLE_NAME);
  if (started && same(wanted, shown)) return;
  if (absent_since == 0) {
    box_log("presenting the box again: %u MIDI cables, %s", (unsigned)cables,
            audio_len ? "a sound card" : "no sound card");
  }
  if (started && absent_since == 0) {
    usbdev_stop();
    absent_since = millis() | 1;
  }
  if (!started && absent_since == 0) absent_since = millis() | 1;
}

bool phone_connected(void) { return started && usbdev_configured(); }

size_t phone_midi_room(void) {
  if (!usbdev_configured()) return 0;
  int const free_transfers = USBDEV_QUEUE - usbdev_queued(USBDESC_EP_MIDI) - 1;
  if (free_transfers <= 0) return 0;
  return ((size_t)free_transfers * USBDEV_EP_BUF + (USBDEV_EP_BUF - tx_len)) / 4;
}

void phone_midi_write(uint8_t const packet[4]) {
  if (!usbdev_configured()) return;
  if (tx_len + 4 > sizeof(tx)) {
    if (!usbdev_send(USBDESC_EP_MIDI, tx, (uint16_t)tx_len)) return;  // full: dropped
    tx_len = 0;
  }
  memcpy(tx + tx_len, packet, 4);
  tx_len += 4;
}

bool phone_midi_read(uint8_t packet[4]) {
  __disable_irq();
  bool const got = packet_ring_pop(&rx, packet);
  __enable_irq();
  return got;
}

void phone_poll(void) {
  if (absent_since && millis() - absent_since >= (started ? ABSENT_MS : 0)) {
    absent_since = 0;
    shown = wanted;
    start();
  }
  if (tx_len > 0 && usbdev_send(USBDESC_EP_MIDI, tx, (uint16_t)tx_len)) tx_len = 0;
  if (restart_at && millis() - restart_at >= RESTART_DELAY_MS) {
    usbdev_stop();
    delay(5);
    asm volatile("bkpt #251");  // the board's loader
  }
#ifdef BRIDGE_DEV_SAFETY
  // While our USB code is young: a box no computer has configured within 8 s of starting goes
  // to its loader, where the flasher can always reach it.
  static bool ever = false;
  ever |= usbdev_configured();
  if (!ever && millis() > 8000) asm volatile("bkpt #251");
#endif
}
