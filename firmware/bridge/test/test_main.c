// Host tests of the box's common code (codec, USB-MIDI packets, descriptor walk, box logic).
// Build and run: test/run.sh [vectors file]. With --gen, prints the shared test vectors instead.

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "box.h"
#include "test_util.h"
#include "tunnel_codec.h"
#include "usb_walk.h"
#include "usbmidi.h"

int g_failures;

// ---- shared vectors

static void pattern(uint8_t *out, size_t len, uint32_t seed) {
  for (size_t i = 0; i < len; i++) {
    seed = seed * 1103515245u + 12345u;
    out[i] = (uint8_t)(seed >> 16);
  }
}

static void gen_pack(size_t len, uint32_t seed) {
  uint8_t raw[64], packed[80];
  pattern(raw, len, seed);
  size_t const n = tunnel_pack(raw, len, packed);
  printf("pack ");
  hex_print(raw, len);
  printf(" ");
  hex_print(packed, n);
  printf("\n");
}

static void gen_frame(uint8_t kind, uint8_t dev, uint8_t part, uint8_t flags, uint8_t const *p,
                      size_t len) {
  static uint8_t frame[2048];
  size_t const n = tunnel_frame((tunnel_header_t){kind, dev, part, flags}, p, len, frame);
  printf("frame %02x %02x %02x %02x ", kind, dev, part, flags);
  hex_print(p, len);
  printf(" ");
  hex_print(frame, n);
  printf("\n");
}

static void gen_chunks(uint8_t kind, uint8_t dev, size_t frame_max, size_t len, uint32_t seed) {
  static uint8_t payload[4096], frame[2048];
  pattern(payload, len, seed);
  tunnel_chunker_t c;
  tunnel_chunker_init(&c, kind, dev, payload, len, frame_max);
  printf("chunks %02x %02x %zu ", kind, dev, frame_max);
  hex_print(payload, len);
  for (size_t n; (n = tunnel_chunker_next(&c, frame)) != 0;) {
    printf(" ");
    hex_print(frame, n);
  }
  printf("\n");
}

static void gen_vectors(void) {
  printf("# Tunnel protocol v1 test vectors (docs/bridge-tunnel.md).\n");
  printf("# Checked by the firmware's host tests (firmware/bridge/test) and by Fades\n");
  printf("# (crates/control/src/tunnel/codec.rs). Hex, '-' for no bytes. Lines:\n");
  printf("#   pack <raw> <packed>\n");
  printf("#   frame <kind> <device> <part> <flags> <payload> <frame>\n");
  printf("#   chunks <kind> <device> <frame_max> <payload> <frame> <frame>...\n");
  printf("#   bad <frame>   (must not parse)\n");
  printf("#   unpack_bad <packed>   (must not unpack)\n");
  size_t const lens[] = {0, 1, 2, 6, 7, 8, 13, 14, 15, 20, 63};
  for (size_t i = 0; i < sizeof(lens) / sizeof(lens[0]); i++) gen_pack(lens[i], (uint32_t)(i + 1));
  uint8_t const all_top[7] = {0x80, 0x81, 0xFF, 0x7F, 0x00, 0xC0, 0x01};
  gen_frame(TK_HELLO_REQUEST, 0, 0, 0, NULL, 0);
  uint8_t hello[12] = {1, 0, 1, 0, BOX_BOARD_TEENSY41, BOX_SPEED_HIGH, BOX_SPEED_HIGH, 0, 1, 0, 4, 4};
  gen_frame(TK_HELLO, 0, 0, 0, hello, sizeof(hello));
  gen_frame(TK_OUTPUT, 1, 0, 0, all_top, sizeof(all_top));
  uint8_t input[6 + 20] = {0x78, 0x56, 0x34, 0x12, 4, 0x84, 0x01};
  gen_frame(TK_INPUT, 3, 0, 0, input, sizeof(input));
  uint8_t control[9] = {7, 0xA1, 0x01, 0xD0, 0x03, 4, 0, 0x21, 0};
  gen_frame(TK_CONTROL, 2, 0, 0, control, sizeof(control));
  gen_frame(TK_ATTACH, 5, 3, TUNNEL_FLAG_MORE, all_top, 3);
  gen_chunks(TK_ATTACH, 1, 256, 600, 42);
  gen_chunks(TK_INPUT, 1, 256, 256, 43);
  gen_chunks(TK_OUTPUT, 1, 16, 33, 44);
  gen_chunks(TK_DETACH, 9, 256, 0, 45);
  printf("bad f07d46540241000000f7\n");     // version 2
  printf("bad f07d46530141000000f7\n");     // other magic
  printf("bad f07d4654014100000000\n");     // no F7 at the end
  printf("bad f07d46540141800000f7\n");     // a top bit in the header
  printf("bad f07d4654014201000000f7\n");   // a packed payload of 8n+1 bytes
  printf("unpack_bad 00\n");
  printf("unpack_bad 0081\n");
  printf("unpack_bad 8001\n");
}

int main(int argc, char **argv) {
  if (argc > 1 && strcmp(argv[1], "--gen") == 0) {
    gen_vectors();
    return 0;
  }
  if (argc > 1) check_vectors_file(argv[1]);
  else printf("no vectors file given: shared vectors not checked\n");
  test_codec();
  test_usbmidi();
  test_walk();
  test_box();
  test_usbdesc();
  test_audio();
  if (g_failures) {
    printf("%d FAILED\n", g_failures);
    return 1;
  }
  printf("all passed\n");
  return 0;
}
