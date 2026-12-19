#include "usbdesc.h"

#include <string.h>

static char const *const strings[] = {
    NULL, "Fades", "Fades bridge", "1", "Fades tunnel",
};

char const *usbdesc_string(uint8_t index) {
  return index < sizeof(strings) / sizeof(strings[0]) ? strings[index] : NULL;
}

void usbdesc_device(uint8_t out[18], uint16_t layout) {
  uint8_t const d[18] = {
      18, 1, 0x00, 0x02,  // USB 2.0
      0xEF, 0x02, 0x01,   // composite with interface associations
      64,
      USBDESC_VENDOR & 0xFF, USBDESC_VENDOR >> 8, USBDESC_PRODUCT & 0xFF, USBDESC_PRODUCT >> 8,
      (uint8_t)(layout & 0xFF), (uint8_t)(layout >> 8),
      1, 2, 3, 1,
  };
  memcpy(out, d, 18);
}

typedef struct {
  uint8_t *p;
  size_t len, cap;
} buf_t;

static void put(buf_t *b, uint8_t const *bytes, size_t n) {
  if (b->len + n <= b->cap) memcpy(b->p + b->len, bytes, n);
  b->len += n;
}

#define PUT(b, ...)                                \
  do {                                             \
    uint8_t const bytes_[] = {__VA_ARGS__};        \
    put((b), bytes_, sizeof(bytes_));              \
  } while (0)

static void put16_at(buf_t *b, size_t at, size_t v) {
  if (at + 2 <= b->cap) {
    b->p[at] = (uint8_t)(v & 0xFF);
    b->p[at + 1] = (uint8_t)(v >> 8);
  }
}

static void midi_function(buf_t *b, uint8_t cables) {
  // Interface association, audio control (MIDI 1.0 needs one), MIDI streaming.
  PUT(b, 8, 0x0B, USBDESC_ITF_MIDI_CONTROL, 2, 0x01, 0x03, 0x00, 0);
  PUT(b, 9, 4, USBDESC_ITF_MIDI_CONTROL, 0, 0, 0x01, 0x01, 0x00, 0);
  PUT(b, 9, 0x24, 0x01, 0x00, 0x01, 9, 0, 1, USBDESC_ITF_MIDI);
  PUT(b, 9, 4, USBDESC_ITF_MIDI, 0, 2, 0x01, 0x03, 0x00, 0);
  size_t const ms = b->len;
  PUT(b, 7, 0x24, 0x01, 0x00, 0x01, 0, 0);
  for (uint8_t c = 0; c < cables; c++) {
    uint8_t const id = (uint8_t)(1 + 4 * c), name = (uint8_t)(USBDESC_STRING_CABLES + c);
    PUT(b, 6, 0x24, 0x02, 0x01, id, name);          // IN jack, embedded (from the host)
    PUT(b, 6, 0x24, 0x02, 0x02, id + 1, 0);         // IN jack, external
    PUT(b, 9, 0x24, 0x03, 0x01, id + 2, 1, id + 1, 1, name);  // OUT jack, embedded (to the host)
    PUT(b, 9, 0x24, 0x03, 0x02, id + 3, 1, id, 1, 0);         // OUT jack, external
  }
  // Each endpoint lists its embedded jacks: from the host (IN jacks), to the host (OUT jacks).
  uint8_t jacks[4 + USBDESC_CABLES_MAX];
  PUT(b, 9, 5, USBDESC_EP_MIDI, 0x02, 0x00, 0x02, 0, 0, 0);
  jacks[0] = (uint8_t)(4 + cables), jacks[1] = 0x25, jacks[2] = 0x01, jacks[3] = cables;
  for (uint8_t c = 0; c < cables; c++) jacks[4 + c] = (uint8_t)(1 + 4 * c);
  put(b, jacks, jacks[0]);
  PUT(b, 9, 5, 0x80 | USBDESC_EP_MIDI, 0x02, 0x00, 0x02, 0, 0, 0);
  for (uint8_t c = 0; c < cables; c++) jacks[4 + c] = (uint8_t)(3 + 4 * c);
  put(b, jacks, jacks[0]);
  put16_at(b, ms + 5, b->len - ms);
}

static uint8_t const restart_report[] = {
    0x06, 0xC9, 0xFF,  // usage page: the box's own
    0x09, 0x04,        // usage
    0xA1, 0x01,        // collection
    0x15, 0x00, 0x26, 0xFF, 0x00, 0x75, 0x08,
    0x95, 0x04, 0x09, 0x01, 0xB1, 0x02,  // feature: 4 bytes
    0x95, 0x04, 0x09, 0x02, 0x81, 0x02,  // input: 4 bytes
    0xC0,
};

uint8_t const *usbdesc_restart_report(uint16_t *len) {
  *len = sizeof(restart_report);
  return restart_report;
}

int usbdesc_is_restart(uint8_t const *report, size_t len) {
  static uint8_t const magic[4] = {0xA9, 0x45, 0xC2, 0x6B};
  return len >= 4 && memcmp(report, magic, 4) == 0;
}

static void restart_interface(buf_t *b) {
  PUT(b, 9, 4, USBDESC_ITF_RESTART, 0, 1, 0x03, 0x00, 0x00, 0);
  PUT(b, 9, 0x21, 0x11, 0x01, 0, 1, 0x22, sizeof(restart_report), 0);
  PUT(b, 7, 5, 0x80 | USBDESC_EP_RESTART, 0x03, 4, 0, 8);
}

size_t usbdesc_config(uint8_t *out, size_t cap, uint8_t cables, uint8_t const *audio,
                      size_t audio_len, uint8_t audio_itfs) {
  if (cables < 1 || cables > USBDESC_CABLES_MAX) return 0;
  buf_t b = {out, 0, cap};
  PUT(&b, 9, 2, 0, 0, (uint8_t)(USBDESC_ITF_AUDIO_FIRST + audio_itfs), 1, 0, 0x80, 250);
  midi_function(&b, cables);
  restart_interface(&b);
  if (audio_len) put(&b, audio, audio_len);
  if (b.len > cap) return 0;
  put16_at(&b, 2, b.len);
  return b.len;
}
