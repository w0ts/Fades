// The descriptors the box presents: well formed, and walked by the box's own reader.

#include <string.h>

#include "test_util.h"
#include "usb_walk.h"
#include "usbdesc.h"

static void the_box_alone_has_midi_and_restart(void) {
  uint8_t cfg[USBDESC_CONFIG_MAX];
  size_t const len = usbdesc_config(cfg, sizeof(cfg), 2, NULL, 0, 0);
  CHECK(len > 0 && cfg[0] == 9 && cfg[1] == 2);
  CHECK((size_t)(cfg[2] | (cfg[3] << 8)) == len);
  CHECK(cfg[4] == 3);
  // every descriptor's length adds up to the whole
  size_t at = 0;
  while (at < len && cfg[at] >= 2) at += cfg[at];
  CHECK(at == len);
  usb_itf_t itfs[8];
  CHECK(usb_walk_interfaces(cfg, len, itfs, 8) == 3);
  CHECK(usb_itf_midi(&itfs[1]) && itfs[2].cls == USB_CLASS_HID);
  usb_ep_t eps[8];
  size_t const n = usb_walk_endpoints(cfg, len, eps, 8);
  CHECK(n == 3 && eps[0].address == 0x01 && eps[1].address == 0x81 && eps[2].address == 0x82);
  CHECK(eps[0].max_packet == 512 && eps[2].type == USB_XFER_INTERRUPT);
}

static void the_audio_copy_is_appended_and_counted(void) {
  uint8_t const audio[] = {9, 4, USBDESC_ITF_AUDIO_FIRST, 0, 0, 0x01, 0x01, 0x20, 0};
  uint8_t cfg[USBDESC_CONFIG_MAX];
  size_t const len = usbdesc_config(cfg, sizeof(cfg), 2, audio, sizeof(audio), 1);
  CHECK(cfg[4] == 4 && memcmp(cfg + len - sizeof(audio), audio, sizeof(audio)) == 0);
  CHECK(usbdesc_config(cfg, 20, 2, audio, sizeof(audio), 1) == 0);
}

static void cables_are_counted(void) {
  uint8_t cfg[USBDESC_CONFIG_MAX];
  CHECK(usbdesc_config(cfg, sizeof(cfg), 0, NULL, 0, 0) == 0);
  CHECK(usbdesc_config(cfg, sizeof(cfg), 17, NULL, 0, 0) == 0);
  size_t const len = usbdesc_config(cfg, sizeof(cfg), 16, NULL, 0, 0);
  CHECK(len > 0);
  // the IN endpoint's class descriptor lists 16 jacks, the last one 61
  size_t at = 0;
  int seen = 0;
  for (; at < len; at += cfg[at]) {
    if (cfg[at + 1] == 0x25 && cfg[at + 3] == 16) {
      seen++;
      CHECK(cfg[at] == 20 && (cfg[at + 19] == 61 || cfg[at + 19] == 63));
    }
  }
  CHECK(seen == 2);
  // the jack names: the tunnel's string, then 5..19
  size_t names = 0;
  for (at = 0; at < len; at += cfg[at]) {
    if (cfg[at + 1] == 0x24 && cfg[at + 2] == 0x02 && cfg[at + 3] == 0x01) {
      CHECK(cfg[at + 5] == USBDESC_STRING_CABLES + names);
      names++;
    }
  }
  CHECK(names == 16);
}

static void strings_and_restart(void) {
  CHECK(strcmp(usbdesc_string(4), "Fades tunnel") == 0 && usbdesc_string(5) == NULL);
  uint8_t const ask[4] = {0xA9, 0x45, 0xC2, 0x6B}, other[4] = {1, 2, 3, 4};
  CHECK(usbdesc_is_restart(ask, 4) && !usbdesc_is_restart(other, 4) && !usbdesc_is_restart(ask, 3));
  uint8_t d[18];
  usbdesc_device(d, 0x0201);
  CHECK(d[0] == 18 && d[12] == 0x01 && d[13] == 0x02 && d[8] == 0xC0 && d[9] == 0x16);
}

void test_usbdesc(void) {
  the_box_alone_has_midi_and_restart();
  the_audio_copy_is_appended_and_counted();
  cables_are_counted();
  strings_and_restart();
}
