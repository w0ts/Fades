#include "usb_walk.h"

enum { DESC_INTERFACE = 4, DESC_ENDPOINT = 5, DESC_HID = 0x21 };

typedef struct {
  uint8_t const *cfg;
  size_t len;
  size_t at;
} cursor_t;

// The next descriptor, or NULL at the end (or on a descriptor that runs past the end).
static uint8_t const *next(cursor_t *c) {
  if (c->at + 2 > c->len) return NULL;
  uint8_t const *p = c->cfg + c->at;
  if (p[0] < 2 || c->at + p[0] > c->len) return NULL;
  c->at += p[0];
  return p;
}

static usb_itf_t interface_of(uint8_t const *p) {
  return (usb_itf_t){.number = p[2], .alt = p[3], .cls = p[5], .subclass = p[6], .protocol = p[7]};
}

// Walks every descriptor; `on_itf` and `on_ep` get the ones of alternate setting 0.
typedef struct {
  usb_itf_t *itfs;
  size_t itf_max;
  size_t itf_count;
  usb_ep_t *eps;
  size_t ep_max;
  size_t ep_count;
} walk_t;

static void walk(uint8_t const *cfg, size_t len, walk_t *w) {
  cursor_t c = {cfg, len, 0};
  usb_itf_t cur = {0};
  bool in_alt0 = false;
  usb_itf_t *stored = NULL;
  for (uint8_t const *p; (p = next(&c)) != NULL;) {
    if (p[1] == DESC_INTERFACE && p[0] >= 9) {
      cur = interface_of(p);
      in_alt0 = cur.alt == 0;
      stored = NULL;
      if (in_alt0 && w->itfs && w->itf_count < w->itf_max) {
        stored = &w->itfs[w->itf_count++];
        *stored = cur;
      }
    } else if (p[1] == DESC_HID && p[0] >= 9 && in_alt0 && cur.cls == USB_CLASS_HID) {
      cur.hid_report_len = (uint16_t)(p[7] | (p[8] << 8));
      if (stored) stored->hid_report_len = cur.hid_report_len;
    } else if (p[1] == DESC_ENDPOINT && p[0] >= 7 && in_alt0 && w->eps && w->ep_count < w->ep_max) {
      w->eps[w->ep_count++] = (usb_ep_t){
          .itf = cur,
          .desc = p,
          .address = p[2],
          .type = p[3] & 3,
          .max_packet = (uint16_t)((p[4] | (p[5] << 8)) & 0x7FF),
          .interval = p[6],
      };
    }
  }
}

uint8_t const *usb_find_iso_endpoint(uint8_t const *cfg, size_t len, uint8_t address) {
  cursor_t c = {cfg, len, 0};
  for (uint8_t const *p; (p = next(&c)) != NULL;) {
    if (p[1] == DESC_ENDPOINT && p[0] >= 7 && p[2] == address && (p[3] & 3) == USB_XFER_ISO) return p;
  }
  return NULL;
}

size_t usb_walk_interfaces(uint8_t const *cfg, size_t len, usb_itf_t *out, size_t max) {
  walk_t w = {.itfs = out, .itf_max = max};
  walk(cfg, len, &w);
  return w.itf_count;
}

size_t usb_walk_endpoints(uint8_t const *cfg, size_t len, usb_ep_t *out, size_t max) {
  walk_t w = {.eps = out, .ep_max = max};
  walk(cfg, len, &w);
  return w.ep_count;
}

static size_t utf8_len(uint32_t cp) { return cp < 0x80 ? 1 : cp < 0x800 ? 2 : cp < 0x10000 ? 3 : 4; }

static void put_utf8(uint32_t cp, char *out) {
  size_t const n = utf8_len(cp);
  if (n == 1) {
    out[0] = (char)cp;
    return;
  }
  static uint8_t const lead[5] = {0, 0, 0xC0, 0xE0, 0xF0};
  for (size_t i = n - 1; i > 0; i--) {
    out[i] = (char)(0x80 | (cp & 0x3F));
    cp >>= 6;
  }
  out[0] = (char)(lead[n] | cp);
}

size_t usb_string_utf8(uint8_t const *desc, size_t len, char *out, size_t cap) {
  if (cap == 0) return 0;
  size_t o = 0;
  size_t const end = len >= 2 && desc[0] <= len ? desc[0] : len;
  for (size_t i = 2; i + 1 < end; i += 2) {
    uint32_t cp = (uint32_t)(desc[i] | (desc[i + 1] << 8));
    if (cp >= 0xD800 && cp < 0xDC00 && i + 3 < end) {
      uint32_t const low = (uint32_t)(desc[i + 2] | (desc[i + 3] << 8));
      if (low >= 0xDC00 && low < 0xE000) {
        cp = 0x10000 + ((cp - 0xD800) << 10) + (low - 0xDC00);
        i += 2;
      }
    }
    if (cp >= 0xD800 && cp < 0xE000) cp = 0xFFFD;  // a lone surrogate
    if (o + utf8_len(cp) > cap - 1) break;
    put_utf8(cp, out + o);
    o += utf8_len(cp);
  }
  out[o] = 0;
  return o;
}
