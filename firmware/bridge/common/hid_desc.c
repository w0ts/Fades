#include "hid_desc.h"

#include <string.h>

enum { TYPE_MAIN = 0, TYPE_GLOBAL = 1 };
enum { MAIN_INPUT = 8, MAIN_OUTPUT = 9, MAIN_FEATURE = 11 };
enum { GLOBAL_REPORT_SIZE = 7, GLOBAL_REPORT_ID = 8, GLOBAL_REPORT_COUNT = 9, GLOBAL_PUSH = 10, GLOBAL_POP = 11 };

#define STACK_DEPTH 4

typedef struct {
  uint32_t size;
  uint32_t count;
  uint8_t id;
} globals_t;

static hid_report_size_t *slot_for(hid_report_sizes_t *out, uint8_t id) {
  for (uint8_t i = 0; i < out->count; i++) {
    if (out->reports[i].id == id) return &out->reports[i];
  }
  if (out->count >= HID_MAX_REPORTS) return NULL;
  hid_report_size_t *r = &out->reports[out->count++];
  memset(r, 0, sizeof(*r));
  r->id = id;
  return r;
}

static uint32_t item_value(uint8_t const *p, uint8_t size) {
  uint32_t v = 0;
  for (uint8_t i = 0; i < size; i++) v |= (uint32_t)p[i] << (8 * i);
  return v;
}

static void add_main(hid_report_sizes_t *out, globals_t const *g, uint8_t tag) {
  if (tag != MAIN_INPUT && tag != MAIN_OUTPUT && tag != MAIN_FEATURE) return;  // collections
  hid_report_size_t *r = slot_for(out, g->id);
  if (r == NULL) return;
  uint32_t const bits = g->size * g->count;
  if (tag == MAIN_INPUT) r->in_bits += bits;
  else if (tag == MAIN_OUTPUT) r->out_bits += bits;
  else if (tag == MAIN_FEATURE) r->feature_bits += bits;
}

bool hid_desc_sizes(uint8_t const *desc, uint16_t len, hid_report_sizes_t *out) {
  memset(out, 0, sizeof(*out));
  globals_t g = {0};
  globals_t stack[STACK_DEPTH];
  uint8_t depth = 0;
  uint16_t i = 0;

  while (i < len) {
    uint8_t const prefix = desc[i];
    if (prefix == 0xFE) {  // long item: skip
      if (i + 2 >= len) return false;
      i = (uint16_t)(i + 3 + desc[i + 1]);
      continue;
    }
    uint8_t const size = (prefix & 3) == 3 ? 4 : (prefix & 3);
    uint8_t const type = (prefix >> 2) & 3;
    uint8_t const tag = prefix >> 4;
    if (i + 1 + size > len) return false;
    uint32_t const value = item_value(&desc[i + 1], size);

    if (type == TYPE_MAIN) {
      add_main(out, &g, tag);
    } else if (type == TYPE_GLOBAL) {
      if (tag == GLOBAL_REPORT_SIZE) g.size = value;
      else if (tag == GLOBAL_REPORT_COUNT) g.count = value;
      else if (tag == GLOBAL_REPORT_ID) {
        g.id = (uint8_t)value;
        out->uses_ids = true;
      } else if (tag == GLOBAL_PUSH && depth < STACK_DEPTH) stack[depth++] = g;
      else if (tag == GLOBAL_POP && depth > 0) g = stack[--depth];
    }
    i = (uint16_t)(i + 1 + size);
  }
  return true;
}

uint16_t hid_wire_bytes(hid_report_sizes_t const *s, uint32_t bits) {
  return (uint16_t)((bits + 7) / 8 + (s->uses_ids ? 1 : 0));
}
