// Codec, USB-MIDI packet and descriptor walk tests.

#include <string.h>

#include "test_util.h"
#include "tunnel_codec.h"
#include "usb_walk.h"
#include "usbmidi.h"

static void pack_round_trips_every_length(void) {
  uint8_t raw[300], packed[400], back[400];
  for (size_t i = 0; i < sizeof(raw); i++) raw[i] = (uint8_t)(i * 37 + 11);
  for (size_t len = 0; len <= sizeof(raw); len++) {
    size_t const n = tunnel_pack(raw, len, packed);
    CHECK(n == tunnel_packed_len(len));
    for (size_t i = 0; i < n; i++) CHECK((packed[i] & 0x80) == 0);
    int const m = tunnel_unpack(packed, n, back);
    CHECK(m == (int)len && memcmp(back, raw, len) == 0);
  }
}

static void reader_takes_frames_split_anywhere(void) {
  uint8_t const payload[5] = {1, 2, 0x80, 4, 5};
  uint8_t frame[64];
  size_t const n = tunnel_frame((tunnel_header_t){TK_OUTPUT, 1, 0, 0}, payload, 5, frame);
  uint8_t buf[64];
  tunnel_sysex_reader_t r;
  tunnel_sysex_reader_init(&r, buf, sizeof(buf));
  // noise, a real-time byte inside, a note before
  CHECK(!tunnel_sysex_reader_push(&r, 0x90));
  CHECK(!tunnel_sysex_reader_push(&r, 0x40));
  int whole = 0;
  for (size_t i = 0; i < n; i++) {
    if (i == 4) CHECK(!tunnel_sysex_reader_push(&r, 0xF8));
    whole += tunnel_sysex_reader_push(&r, frame[i]);
  }
  CHECK(whole == 1 && r.len == n && memcmp(buf, frame, n) == 0);
  // too long for the buffer: dropped whole
  uint8_t small[8];
  tunnel_sysex_reader_init(&r, small, sizeof(small));
  whole = 0;
  for (size_t i = 0; i < n; i++) whole += tunnel_sysex_reader_push(&r, frame[i]);
  CHECK(whole == 0);
  // a status byte ends a SysEx unfinished
  tunnel_sysex_reader_init(&r, buf, sizeof(buf));
  CHECK(!tunnel_sysex_reader_push(&r, 0xF0));
  CHECK(!tunnel_sysex_reader_push(&r, 0x90));
  CHECK(!tunnel_sysex_reader_push(&r, 0xF7));
}

static void joiner_drops_a_message_with_a_missing_part(void) {
  uint8_t buf[32];
  tunnel_joiner_t j;
  tunnel_joiner_init(&j, buf, sizeof(buf));
  uint8_t const p[4] = {1, 2, 3, 4};
  tunnel_header_t h = {TK_ATTACH, 2, 0, TUNNEL_FLAG_MORE};
  CHECK(tunnel_joiner_push(&j, h, p, 4) == TJ_PENDING);
  h.part = 2;
  CHECK(tunnel_joiner_push(&j, h, p, 4) == TJ_DROPPED);
  h.part = 3;
  h.flags = 0;
  CHECK(tunnel_joiner_push(&j, h, p, 4) == TJ_IGNORED);
  h.part = 0;
  CHECK(tunnel_joiner_push(&j, h, p, 4) == TJ_DONE && j.len == 4);
  // too large for the buffer
  h.flags = TUNNEL_FLAG_MORE;
  uint8_t big[40] = {0};
  CHECK(tunnel_joiner_push(&j, h, big, sizeof(big)) == TJ_DROPPED);
}

static void chunker_refuses_more_than_128_frames(void) {
  static uint8_t payload[129];
  uint8_t frame[32];
  tunnel_chunker_t c;
  tunnel_chunker_init(&c, TK_OUTPUT, 1, payload, sizeof(payload), 1);
  CHECK(tunnel_chunker_next(&c, frame) == 0);
  tunnel_chunker_init(&c, TK_OUTPUT, 1, payload, 128, 1);
  size_t frames = 0, bytes = 0;
  for (size_t n; (n = tunnel_chunker_next(&c, frame)) != 0;) {
    frames++;
    bytes += n;
  }
  CHECK(frames == 128 && bytes == tunnel_message_bytes(128, 1));
}

void test_codec(void) {
  pack_round_trips_every_length();
  reader_takes_frames_split_anywhere();
  joiner_drops_a_message_with_a_missing_part();
  chunker_refuses_more_than_128_frames();
}

void test_usbmidi(void) {
  uint8_t sysex[40];
  for (size_t len = 2; len <= sizeof(sysex); len++) {
    sysex[0] = 0xF0;
    for (size_t i = 1; i + 1 < len; i++) sysex[i] = (uint8_t)(i & 0x7F);
    sysex[len - 1] = 0xF7;
    uint8_t back[40];
    size_t got = 0, packets = 0;
    uint8_t packet[4];
    for (size_t at = 0, n; (n = usbmidi_sysex_packet(1, sysex, len, at, packet)) != 0; at += n) {
      CHECK(usbmidi_cable(packet) == 1);
      uint8_t bytes[3];
      size_t const m = usbmidi_packet_bytes(packet, bytes);
      CHECK(m == n);
      memcpy(back + got, bytes, m);
      got += m;
      packets++;
    }
    CHECK(got == len && memcmp(back, sysex, len) == 0);
    CHECK(packets == usbmidi_sysex_packets(len));
  }
  uint8_t const note[4] = {0x19, 0x90, 60, 100};
  uint8_t bytes[3];
  CHECK(usbmidi_packet_bytes(note, bytes) == 3 && bytes[0] == 0x90 && usbmidi_cable(note) == 1);
  uint8_t const program[4] = {0x0C, 0xC0, 5, 0};
  CHECK(usbmidi_packet_bytes(program, bytes) == 2);
}

// A controller like the S4 MK2 at Full-Speed: a MIDI streaming interface (bulk in and out) and a
// HID interface (interrupt in and out), an audio streaming interface with an alternate setting.
uint8_t const g_test_config[] = {
    9, 2, 0, 0, 4, 1, 0, 0x80, 250,
    // audio streaming, alt 0 then alt 1 with an iso endpoint
    9, 4, 0, 0, 0, 1, 2, 0x20, 0,
    9, 4, 0, 1, 1, 1, 2, 0x20, 0,
    7, 5, 0x01, 0x05, 0x00, 0x01, 1,
    // MIDI streaming
    9, 4, 1, 0, 2, 1, 3, 0, 0,
    7, 0x24, 1, 0, 1, 7, 0,
    9, 5, 0x02, 0x02, 64, 0, 0, 0, 0,
    5, 0x25, 1, 1, 1,
    9, 5, 0x83, 0x02, 64, 0, 0, 0, 0,
    5, 0x25, 1, 1, 3,
    // HID
    9, 4, 2, 0, 2, 3, 0, 0, 0,
    9, 0x21, 0x11, 0x01, 0, 1, 0x22, 21, 0,
    7, 5, 0x84, 0x03, 64, 0, 1,
    7, 5, 0x04, 0x03, 64, 0, 2,
    // vendor
    9, 4, 3, 0, 2, 0xFF, 0xF0, 0, 0,
    7, 5, 0x85, 0x02, 64, 0, 0,
    7, 5, 0x05, 0x02, 64, 0, 0,
};
size_t const g_test_config_len = sizeof(g_test_config);

// Report 1: 19 bytes in; report 2: 78 bytes in; report 0x80: 20 bytes out.
uint8_t const g_test_hid[21] = {
    0x85, 0x01, 0x75, 0x08, 0x95, 19, 0x81, 0x02,
    0x85, 0x02, 0x95, 78, 0x81, 0x02,
    0x85, 0x80, 0x95, 20, 0x91, 0x02, 0xC0,
};

void test_walk(void) {
  usb_itf_t itfs[8];
  size_t const ni = usb_walk_interfaces(g_test_config, g_test_config_len, itfs, 8);
  CHECK(ni == 4);
  CHECK(usb_itf_midi(&itfs[1]) && itfs[2].cls == USB_CLASS_HID && itfs[2].hid_report_len == 21);
  usb_ep_t eps[8];
  size_t const ne = usb_walk_endpoints(g_test_config, g_test_config_len, eps, 8);
  CHECK(ne == 6);  // the iso endpoint of alt 1 is left out
  CHECK(eps[0].address == 0x02 && eps[0].type == USB_XFER_BULK && usb_itf_midi(&eps[0].itf));
  CHECK(eps[2].address == 0x84 && eps[2].type == USB_XFER_INTERRUPT && usb_ep_in(&eps[2]));
  CHECK(eps[2].itf.number == 2 && eps[2].max_packet == 64);
  CHECK(eps[4].itf.cls == USB_CLASS_VENDOR);
  // a truncated descriptor stops the walk instead of reading past the end
  CHECK(usb_walk_endpoints(g_test_config, 40, eps, 8) == 0);

  uint8_t const str[] = {12, 3, 'S', 0, '4', 0, 0xE9, 0, 0x3D, 0xD8, 0x00, 0xDE};
  char out[16];
  CHECK(usb_string_utf8(str, sizeof(str), out, sizeof(out)) == 8);
  CHECK(strcmp(out, "S4\xC3\xA9\xF0\x9F\x98\x80") == 0);
  CHECK(usb_string_utf8(str, sizeof(str), out, 5) == 4 && strcmp(out, "S4\xC3\xA9") == 0);
}
