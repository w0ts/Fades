#include "box.h"

#include <stdarg.h>
#include <stdio.h>
#include <string.h>

#include "hid_desc.h"
#include "tunnel_codec.h"
#include "usb_walk.h"
#include "usbmidi.h"

#define STREAM_BUF_MAX 1024  // largest transfer the box asks for on an IN endpoint
#define VENDOR_BULK_BUF 512
#define QUICK_RESULTS 8
#define CONTROL_QUEUE 4
#define SETUP_LEN 8

typedef enum { SLOT_FREE = 0, SLOT_ATTACHING, SLOT_LIVE, SLOT_DETACHING } slot_state_t;

typedef struct {
  slot_state_t state;
  uint8_t addr;
  box_device_t const *info;
  usb_ep_t eps[BOX_EPS];
  size_t ep_count;
  bool streaming[BOX_EPS];
  int midi_in, midi_out;  // its MIDI streaming endpoints (indexes in eps), -1 for none
  uint8_t midi_cables;
} slot_t;

typedef struct {
  uint8_t slot, cable;  // a device's MIDI cable, carried on the phone's cable (index + 1)
} route_t;

typedef struct {
  uint8_t dev;
  uint8_t ep;
  uint16_t len;
  uint8_t data[BOX_DOWN_MESSAGE_MAX];
} out_t;

typedef struct {
  uint8_t dev;
  uint8_t tag;
  uint8_t setup[SETUP_LEN];
  uint16_t len;
  uint8_t data[BOX_DOWN_MESSAGE_MAX];
} control_t;

typedef struct {
  uint8_t dev, tag, status;
} quick_t;

typedef struct {
  uint8_t dev;
  uint8_t len;
  uint8_t bytes[4];  // code, then its fields
} notice_t;

static struct {
  box_platform_t const *p;
  box_hello_t hello;
  bool hello_pending;
  slot_t slots[BOX_DEVICES];
  route_t routes[BOX_CABLES];
  size_t route_count;

  tunnel_sysex_reader_t reader;
  uint8_t sysex[TUNNEL_HEADER_LEN + 1 + BOX_DOWN_FRAME_MAX + (BOX_DOWN_FRAME_MAX + 6) / 7];
  uint8_t frame_payload[BOX_DOWN_FRAME_MAX + (BOX_DOWN_FRAME_MAX + 6) / 7];
  tunnel_joiner_t joiner;
  uint8_t message[BOX_DOWN_MESSAGE_MAX];

  out_t out[BOX_OUT_QUEUE];
  size_t out_head, out_count;
  control_t controls[CONTROL_QUEUE];
  size_t control_head, control_count;
  bool control_in_flight;
  uint8_t flight_dev, flight_tag;
  struct {
    bool pending;
    uint8_t dev, tag, status;
    uint16_t len;
    uint8_t data[BOX_DOWN_MESSAGE_MAX];
  } result;
  quick_t quick[QUICK_RESULTS];
  size_t quick_count;
  notice_t notices[BOX_NOTICES];
  size_t notice_count;
  uint32_t input_dropped, down_dropped;
  char log[BOX_LOG_LINES][BOX_LOG_LINE + 1];
  size_t log_head, log_count;
  // Fades asked for a hello at least once: the log goes out from then on, so the lines written
  // at start-up wait for it instead of being sent before anyone listens.
  bool linked;

  uint8_t scratch[BOX_ATTACH_MAX];
  uint8_t frame[TUNNEL_HEADER_LEN + 1 + TUNNEL_FRAME_MAX_UP + (TUNNEL_FRAME_MAX_UP + 6) / 7];
} box;

// ---- sending up

// Sends a whole message, or nothing when the link has no room for all of it.
static bool emit(uint8_t kind, uint8_t dev, uint8_t const *payload, size_t len) {
  size_t const frames = tunnel_message_frames(len, TUNNEL_FRAME_MAX_UP);
  if (frames > TUNNEL_PARTS_MAX) return true;  // can never go: given up
  size_t const need = tunnel_message_bytes(len, TUNNEL_FRAME_MAX_UP) + 2 * frames;
  if (box.p->up_room() < need) return false;
  tunnel_chunker_t c;
  tunnel_chunker_init(&c, kind, dev, payload, len, TUNNEL_FRAME_MAX_UP);
  for (size_t n; (n = tunnel_chunker_next(&c, box.frame)) != 0;) box.p->up_frame(box.frame, n);
  return true;
}

static void notice(uint8_t dev, uint8_t code, uint8_t a, uint8_t b, uint8_t c, uint8_t fields) {
  if (box.notice_count >= BOX_NOTICES) return;
  notice_t *n = &box.notices[box.notice_count++];
  *n = (notice_t){.dev = dev, .len = (uint8_t)(1 + fields), .bytes = {code, a, b, c}};
}

static void quick_result(uint8_t dev, uint8_t tag, uint8_t status) {
  if (box.quick_count < QUICK_RESULTS) box.quick[box.quick_count++] = (quick_t){dev, tag, status};
  else box.down_dropped++;
}

// ---- devices

static slot_t *slot_of(uint8_t dev) {
  for (size_t i = 0; i < BOX_DEVICES; i++) {
    slot_t *s = &box.slots[i];
    if (s->state != SLOT_FREE && s->addr == dev) return s;
  }
  return NULL;
}

static slot_t *live(uint8_t dev) {
  slot_t *s = slot_of(dev);
  return s && s->state == SLOT_LIVE ? s : NULL;
}

static uint16_t hid_in_buflen(slot_t const *s, usb_ep_t const *ep) {
  uint16_t len = ep->max_packet;
  for (uint8_t i = 0; i < s->info->hid_count; i++) {
    if (s->info->hid[i].itf != ep->itf.number) continue;
    hid_report_sizes_t sizes;
    hid_desc_sizes(s->info->hid[i].desc, s->info->hid[i].len, &sizes);
    for (uint8_t r = 0; r < sizes.count; r++) {
      uint32_t const bits = sizes.reports[r].in_bits;
      uint16_t const bytes = bits ? hid_wire_bytes(&sizes, bits) : 0;
      if (bytes > len) len = bytes;
    }
  }
  return len > STREAM_BUF_MAX ? STREAM_BUF_MAX : len;
}

static void open_stream(slot_t *s, size_t i, uint16_t buflen) {
  if (s->streaming[i]) return;
  s->streaming[i] = box.p->open_in(s->addr, s->eps[i].desc, buflen);
}

// The number of cables a MIDI endpoint carries: its class descriptor, right after it.
static uint8_t cables_of(slot_t const *s, usb_ep_t const *ep) {
  uint8_t const *end = s->info->config + s->info->config_len;
  uint8_t const *cs = ep->desc + ep->desc[0];
  if (cs + 4 > end || cs[0] < 4 || cs + cs[0] > end || cs[1] != 0x25 || cs[2] != 0x01) return 1;
  return cs[3] ? cs[3] : 1;
}

static void find_midi(slot_t *s) {
  s->midi_in = s->midi_out = -1;
  s->midi_cables = 0;
  for (size_t i = 0; i < s->ep_count; i++) {
    usb_ep_t const *ep = &s->eps[i];
    if (!usb_itf_midi(&ep->itf) || ep->type != USB_XFER_BULK) continue;
    int *which = usb_ep_in(ep) ? &s->midi_in : &s->midi_out;
    if (*which >= 0) continue;
    *which = (int)i;
    uint8_t const n = cables_of(s, ep);
    if (n > s->midi_cables) s->midi_cables = n > 16 ? 16 : n;
  }
  if (s->midi_in >= 0) open_stream(s, (size_t)s->midi_in, s->eps[s->midi_in].max_packet);
}

static bool is_midi_in(slot_t const *s, size_t i) { return s->midi_in >= 0 && (size_t)s->midi_in == i; }

// The phone's cables, 1 and up: every MIDI cable of every device, in slot order.
static void route_midi(void) {
  box.route_count = 0;
  for (size_t si = 0; si < BOX_DEVICES; si++) {
    slot_t const *s = &box.slots[si];
    if (s->state != SLOT_ATTACHING && s->state != SLOT_LIVE) continue;
    for (uint8_t c = 0; c < s->midi_cables && box.route_count < BOX_CABLES; c++) {
      box.routes[box.route_count++] = (route_t){(uint8_t)si, c};
    }
  }
}

size_t box_midi_ports(char names[][BOX_CABLE_NAME], size_t max) {
  size_t n = 0;
  for (; n < box.route_count && n < max; n++) {
    route_t const r = box.routes[n];
    slot_t const *s = &box.slots[r.slot];
    char const *product = s->info->product ? s->info->product : "MIDI device";
    if (s->midi_cables > 1) {
      snprintf(names[n], BOX_CABLE_NAME, "%s %u", product, (unsigned)r.cable + 1);
    } else {
      snprintf(names[n], BOX_CABLE_NAME, "%s", product);
    }
  }
  return n;
}

void box_attach(uint8_t dev, box_device_t const *device) {
  box_log("device %u attached: %04x:%04x, %s speed", dev, device->vid, device->pid,
          device->speed == BOX_SPEED_HIGH ? "high" : device->speed == BOX_SPEED_FULL ? "full" : "low");
  slot_t *s = slot_of(dev);
  for (size_t i = 0; s == NULL && i < BOX_DEVICES; i++) {
    if (box.slots[i].state == SLOT_FREE) s = &box.slots[i];
  }
  if (s == NULL) {
    notice(0, TN_ENUM_FAILED, 1, 0, 0, 1);
    return;
  }
  memset(s, 0, sizeof(*s));
  s->state = SLOT_ATTACHING;
  s->addr = dev;
  s->info = device;
  s->ep_count = usb_walk_endpoints(device->config, device->config_len, s->eps, BOX_EPS);
  for (size_t i = 0; i < s->ep_count; i++) {
    usb_ep_t const *ep = &s->eps[i];
    if (ep->itf.cls == USB_CLASS_HID && ep->type == USB_XFER_INTERRUPT && usb_ep_in(ep)) {
      open_stream(s, i, hid_in_buflen(s, ep));
    }
  }
  find_midi(s);
  route_midi();
}

void box_detach(uint8_t dev) {
  slot_t *s = slot_of(dev);
  if (s == NULL) return;
  s->state = s->state == SLOT_ATTACHING ? SLOT_FREE : SLOT_DETACHING;
  route_midi();
}

void box_enum_failed(uint8_t reason) { notice(0, TN_ENUM_FAILED, reason, 0, 0, 1); }

static bool tlv(size_t *at, uint8_t tag, uint8_t const *a, size_t alen, uint8_t const *b,
                size_t blen) {
  size_t const len = alen + blen;
  if (len > 0xFFFF || *at + 3 + len > sizeof(box.scratch)) return false;
  uint8_t *p = box.scratch + *at;
  p[0] = tag;
  tunnel_put16(p + 1, (uint16_t)len);
  if (alen) memcpy(p + 3, a, alen);
  if (blen) memcpy(p + 3 + alen, b, blen);
  *at += 3 + len;
  return true;
}

static bool tlv_string(size_t *at, uint8_t tag, char const *text) {
  return text == NULL || tlv(at, tag, (uint8_t const *)text, strlen(text), NULL, 0);
}

static size_t attach_payload(slot_t const *s) {
  box_device_t const *d = s->info;
  size_t at = 0;
  uint8_t id[9];
  tunnel_put16(id, d->vid);
  tunnel_put16(id + 2, d->pid);
  tunnel_put16(id + 4, d->bcd);
  id[6] = d->speed;
  id[7] = d->hub;
  id[8] = d->port;
  bool ok = tlv(&at, TT_IDENTITY, id, sizeof(id), NULL, 0) &&
            tlv(&at, TT_DEVICE, d->device_desc, 18, NULL, 0) &&
            tlv(&at, TT_CONFIG, d->config, d->config_len, NULL, 0) &&
            tlv_string(&at, TT_MANUFACTURER, d->manufacturer) &&
            tlv_string(&at, TT_PRODUCT, d->product) && tlv_string(&at, TT_SERIAL, d->serial);
  for (uint8_t i = 0; ok && i < d->hid_count; i++) {
    ok = tlv(&at, TT_HID_REPORT, &d->hid[i].itf, 1, d->hid[i].desc, d->hid[i].len);
  }
  uint8_t streams[2 * BOX_EPS];
  size_t n = 0;
  for (size_t i = 0; i < s->ep_count; i++) {
    if (!s->streaming[i] || is_midi_in(s, i)) continue;
    streams[n++] = s->eps[i].itf.number;
    streams[n++] = s->eps[i].address;
  }
  if (ok) tlv(&at, TT_STREAMS, streams, n, NULL, 0);
  return at;
}

void box_input(uint8_t dev, uint8_t ep, uint8_t const *data, uint16_t len, uint32_t time_us) {
  slot_t *s = slot_of(dev);
  if (s == NULL) return;
  size_t i = 0;
  while (i < s->ep_count && s->eps[i].address != ep) i++;
  if (i == s->ep_count) return;
  if (is_midi_in(s, i)) {
    uint8_t const si = (uint8_t)(s - box.slots);
    for (uint16_t at = 0; at + 4 <= len; at += 4) {
      uint8_t packet[4];
      memcpy(packet, data + at, 4);
      if ((packet[0] & 0x0F) == 0) continue;  // empty
      for (size_t r = 0; r < box.route_count; r++) {
        if (box.routes[r].slot != si || box.routes[r].cable != usbmidi_cable(packet)) continue;
        packet[0] = (uint8_t)(((r + 1) << 4) | (packet[0] & 0x0F));
        box.p->up_midi(packet);
        break;
      }
    }
    return;
  }
  if (s->state != SLOT_LIVE || (size_t)len + 6 > sizeof(box.scratch)) {
    box.input_dropped++;
    return;
  }
  tunnel_put32(box.scratch, time_us);
  box.scratch[4] = s->eps[i].itf.number;
  box.scratch[5] = ep;
  memcpy(box.scratch + 6, data, len);
  if (!emit(TK_INPUT, dev, box.scratch, (size_t)len + 6)) box.input_dropped++;
}

void box_control_done(uint8_t dev, uint8_t status, uint8_t const *data, uint16_t len) {
  if (!box.control_in_flight) return;
  box.control_in_flight = false;
  if (len > sizeof(box.result.data)) len = sizeof(box.result.data);
  box.result.pending = true;
  box.result.dev = dev;
  box.result.tag = box.flight_tag;
  box.result.status = status;
  box.result.len = len;
  if (len) memcpy(box.result.data, data, len);
}

void box_stream_stopped(uint8_t dev, uint8_t ep) {
  slot_t *s = slot_of(dev);
  if (s == NULL) return;
  for (size_t i = 0; i < s->ep_count; i++) {
    if (s->eps[i].address != ep || !s->streaming[i]) continue;
    s->streaming[i] = false;
    notice(dev, TN_STREAM, s->eps[i].itf.number, ep, TN_STREAM_STOPPED, 3);
  }
}

// ---- messages from Fades

static void on_output(uint8_t dev, uint8_t const *m, size_t len) {
  if (len < 2 || live(dev) == NULL || box.out_count >= BOX_OUT_QUEUE) {
    box.down_dropped++;
    return;
  }
  out_t *o = &box.out[(box.out_head + box.out_count++) % BOX_OUT_QUEUE];
  o->dev = dev;
  o->ep = m[1];
  o->len = (uint16_t)(len - 2);
  memcpy(o->data, m + 2, len - 2);
}

static bool refused(uint8_t const setup[SETUP_LEN]) {
  bool const standard = (setup[0] & 0x60) == 0;
  uint8_t const r = setup[1];
  return standard && (r == 5 || r == 9 || r == 11);  // SET_ADDRESS, SET_CONFIGURATION, SET_INTERFACE
}

static void on_control(uint8_t dev, uint8_t const *m, size_t len) {
  if (len < 1 + SETUP_LEN) {
    box.down_dropped++;
    return;
  }
  uint8_t const tag = m[0];
  uint8_t const *setup = m + 1;
  uint16_t const w_length = tunnel_get16(setup + 6);
  bool const out = (setup[0] & 0x80) == 0;
  size_t const data_len = len - 1 - SETUP_LEN;
  if (live(dev) == NULL) quick_result(dev, tag, TS_NO_DEVICE);
  else if (refused(setup)) quick_result(dev, tag, TS_REFUSED);
  else if (w_length > BOX_DOWN_MESSAGE_MAX || (out && data_len < w_length)) quick_result(dev, tag, TS_TOO_LARGE);
  else if (box.control_count >= CONTROL_QUEUE) quick_result(dev, tag, TS_BUSY);
  else {
    control_t *c = &box.controls[(box.control_head + box.control_count++) % CONTROL_QUEUE];
    c->dev = dev;
    c->tag = tag;
    memcpy(c->setup, setup, SETUP_LEN);
    c->len = out ? w_length : 0;
    if (c->len) memcpy(c->data, m + 1 + SETUP_LEN, c->len);
  }
}

static void on_open(uint8_t dev, uint8_t const *m, size_t len) {
  slot_t *s = live(dev);
  if (len < 3 || s == NULL) {
    box.down_dropped++;
    return;
  }
  bool const close = m[2] & 1;
  for (size_t i = 0; i < s->ep_count; i++) {
    usb_ep_t const *ep = &s->eps[i];
    if (ep->address != m[1] || ep->itf.number != m[0]) continue;
    bool const usable = usb_ep_in(ep) && (ep->type == USB_XFER_BULK || ep->type == USB_XFER_INTERRUPT);
    if (!usable || is_midi_in(s, i)) break;
    if (close && s->streaming[i]) {
      box.p->close_in(dev, ep->address);
      s->streaming[i] = false;
    } else if (!close) {
      uint16_t const buflen = ep->type == USB_XFER_BULK ? VENDOR_BULK_BUF : hid_in_buflen(s, ep);
      open_stream(s, i, buflen);
    }
    uint8_t const state = s->streaming[i] ? TN_STREAM_OPENED : TN_STREAM_CLOSED;
    notice(dev, TN_STREAM, m[0], m[1], state, 3);
    return;
  }
  uint8_t const *iso = usb_find_iso_endpoint(s->info->config, s->info->config_len, m[1]);
  if (iso != NULL && box.p->open_iso != NULL) {
    if (close) box.p->close_iso(dev, m[1]);
    bool const open = !close && box.p->open_iso(dev, iso);
    notice(dev, TN_STREAM, m[0], m[1], close ? TN_STREAM_CLOSED : open ? TN_STREAM_OPENED : TN_STREAM_REFUSED, 3);
    return;
  }
  notice(dev, TN_STREAM, m[0], m[1], TN_STREAM_REFUSED, 3);
}

static void on_message(uint8_t kind, uint8_t dev, uint8_t const *m, size_t len) {
  switch (kind) {
    case TK_HELLO_REQUEST:
      box_log("hello asked, up %lu ms", (unsigned long)(box.p->now_us() / 1000u));
      box.hello_pending = true;
      box.linked = true;
      for (size_t i = 0; i < BOX_DEVICES; i++) {
        if (box.slots[i].state == SLOT_LIVE) box.slots[i].state = SLOT_ATTACHING;
      }
      break;
    case TK_OUTPUT: on_output(dev, m, len); break;
    case TK_CONTROL: on_control(dev, m, len); break;
    case TK_OPEN: on_open(dev, m, len); break;
    default: notice(0, TN_UNKNOWN_KIND, kind, 0, 0, 1); break;
  }
}

static void on_frame(void) {
  tunnel_header_t h;
  int const n = tunnel_parse(box.sysex, box.reader.len, &h, box.frame_payload);
  if (n < 0) return;  // not ours, or another version
  switch (tunnel_joiner_push(&box.joiner, h, box.frame_payload, (size_t)n)) {
    case TJ_DONE: on_message(h.kind, h.device, box.message, box.joiner.len); break;
    case TJ_DROPPED: box.down_dropped++; break;
    default: break;
  }
}

void box_down_bytes(uint8_t const *bytes, size_t len) {
  for (size_t i = 0; i < len; i++) {
    if (tunnel_sysex_reader_push(&box.reader, bytes[i])) on_frame();
  }
}

void box_down_midi(uint8_t const packet[4]) {
  size_t const r = (size_t)usbmidi_cable(packet);
  if (r == 0 || r > box.route_count) return;
  slot_t *s = &box.slots[box.routes[r - 1].slot];
  if ((s->state != SLOT_LIVE && s->state != SLOT_ATTACHING) || s->midi_out < 0) return;
  uint8_t p[4];
  memcpy(p, packet, 4);
  p[0] = (uint8_t)((box.routes[r - 1].cable << 4) | (p[0] & 0x0F));
  if (!box.p->send_out(s->addr, s->eps[s->midi_out].desc, p, 4)) box.down_dropped++;
}

// ---- poll

static void poll_devices(void) {
  for (size_t i = 0; i < BOX_DEVICES && !box.hello_pending; i++) {
    slot_t *s = &box.slots[i];
    if (s->state == SLOT_ATTACHING && emit(TK_ATTACH, s->addr, box.scratch, attach_payload(s))) {
      s->state = SLOT_LIVE;
    } else if (s->state == SLOT_DETACHING && emit(TK_DETACH, s->addr, NULL, 0)) {
      s->state = SLOT_FREE;
    }
  }
}

static void poll_results(void) {
  if (box.result.pending) {
    box.scratch[0] = box.result.tag;
    box.scratch[1] = box.result.status;
    memcpy(box.scratch + 2, box.result.data, box.result.len);
    if (emit(TK_CONTROL_RESULT, box.result.dev, box.scratch, 2u + box.result.len)) {
      box.result.pending = false;
    }
  }
  while (box.quick_count > 0) {
    uint8_t const r[2] = {box.quick[0].tag, box.quick[0].status};
    if (!emit(TK_CONTROL_RESULT, box.quick[0].dev, r, 2)) break;
    memmove(box.quick, box.quick + 1, (--box.quick_count) * sizeof(quick_t));
  }
}

void box_log(char const *format, ...) {
  if (box.log_count >= BOX_LOG_LINES) return;
  char *line = box.log[(box.log_head + box.log_count) % BOX_LOG_LINES];
  line[0] = TN_LOG;
  va_list args;
  va_start(args, format);
  vsnprintf(line + 1, BOX_LOG_LINE, format, args);
  va_end(args);
  box.log_count++;
}

static void poll_log(void) {
  while (box.linked && box.log_count > 0) {
    char const *line = box.log[box.log_head];
    if (!emit(TK_NOTICE, 0, (uint8_t const *)line, strlen(line))) return;
    box.log_head = (box.log_head + 1) % BOX_LOG_LINES;
    box.log_count--;
  }
}

static void poll_notices(void) {
  while (box.notice_count > 0) {
    if (!emit(TK_NOTICE, box.notices[0].dev, box.notices[0].bytes, box.notices[0].len)) return;
    memmove(box.notices, box.notices + 1, (--box.notice_count) * sizeof(notice_t));
  }
  uint32_t *const counts[2] = {&box.input_dropped, &box.down_dropped};
  uint8_t const codes[2] = {TN_INPUT_DROPPED, TN_DOWN_DROPPED};
  for (size_t i = 0; i < 2; i++) {
    if (*counts[i] == 0) continue;
    uint8_t m[5] = {codes[i]};
    tunnel_put32(m + 1, *counts[i]);
    if (emit(TK_NOTICE, 0, m, sizeof(m))) *counts[i] = 0;
  }
}

static void poll_control(void) {
  if (box.control_in_flight || box.result.pending || box.control_count == 0) return;
  control_t const *c = &box.controls[box.control_head];
  if (live(c->dev) == NULL) {
    quick_result(c->dev, c->tag, TS_NO_DEVICE);
  } else if (box.p->control(c->dev, c->setup, c->data)) {
    box.control_in_flight = true;
    box.flight_dev = c->dev;
    box.flight_tag = c->tag;
  } else {
    return;  // pipe busy: next poll
  }
  box.control_head = (box.control_head + 1) % CONTROL_QUEUE;
  box.control_count--;
}

static usb_ep_t const *out_endpoint(slot_t const *s, uint8_t address) {
  for (size_t i = 0; i < s->ep_count; i++) {
    if (s->eps[i].address == address && !usb_ep_in(&s->eps[i]) && s->eps[i].type != USB_XFER_ISO) {
      return &s->eps[i];
    }
  }
  return NULL;
}

static void poll_out(void) {
  while (box.out_count > 0) {
    out_t const *o = &box.out[box.out_head];
    slot_t const *s = live(o->dev);
    usb_ep_t const *ep = s ? out_endpoint(s, o->ep) : NULL;
    if (ep == NULL) box.down_dropped++;
    else if (!box.p->send_out(o->dev, ep->desc, o->data, o->len)) return;  // busy: next poll
    box.out_head = (box.out_head + 1) % BOX_OUT_QUEUE;
    box.out_count--;
  }
}

static size_t hello_payload(uint8_t *m) {
  m[0] = TUNNEL_VERSION;
  m[1] = box.hello.major;
  m[2] = box.hello.minor;
  m[3] = box.hello.patch;
  m[4] = box.hello.board;
  m[5] = box.hello.host_speed;
  m[6] = box.hello.link_speed;
  tunnel_put16(m + 7, BOX_DOWN_FRAME_MAX);
  tunnel_put16(m + 9, BOX_DOWN_MESSAGE_MAX);
  m[11] = BOX_DEVICES;
  return 12;
}

void box_poll(void) {
  if (box.hello_pending) {
    uint8_t m[12];
    if (emit(TK_HELLO, 0, m, hello_payload(m))) box.hello_pending = false;
  }
  poll_devices();
  poll_results();
  poll_notices();
  poll_log();
  poll_control();
  poll_out();
}

void box_init(box_platform_t const *platform, box_hello_t hello) {
  memset(&box, 0, sizeof(box));
  box.p = platform;
  box.hello = hello;
  box.hello_pending = true;
  tunnel_sysex_reader_init(&box.reader, box.sysex, sizeof(box.sysex));
  tunnel_joiner_init(&box.joiner, box.message, sizeof(box.message));
}
