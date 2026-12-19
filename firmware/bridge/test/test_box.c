// The box's logic against a fake platform: what goes up for a device, what Fades' messages do.

#include <string.h>

#include "box.h"
#include "test_util.h"
#include "tunnel_codec.h"

extern uint8_t const g_test_config[];
extern size_t const g_test_config_len;
extern uint8_t const g_test_hid[21];

// ---- fake platform

typedef struct {
  uint8_t kind, dev;
  size_t len;
  uint8_t payload[BOX_ATTACH_MAX];
} msg_t;

static struct {
  size_t room;
  uint8_t sysex[4096];
  size_t sysex_len;
  msg_t msgs[16];
  size_t msg_count;
  uint8_t joined[BOX_ATTACH_MAX];
  tunnel_joiner_t joiner;
  uint8_t midi[8][4];
  size_t midi_count;
  struct {
    uint8_t dev, ep;
    uint16_t buflen;
  } opened[8];
  size_t open_count;
  uint8_t out_ep;
  uint8_t out_data[64];
  size_t out_len, out_count;
  bool out_busy;
  uint8_t setup[8];
  size_t control_count;
  bool control_busy;
  bool keep_log;  // log lines are left out unless a test looks at them
} fake;

static uint32_t fake_now(void) { return 0; }
static size_t fake_room(void) { return fake.room; }

static void fake_frame(uint8_t const *frame, size_t len) {
  static uint8_t payload[512];
  CHECK(len <= fake.room);
  fake.room -= len;
  tunnel_header_t h;
  int const n = tunnel_parse(frame, len, &h, payload);
  CHECK(n >= 0);
  if (n < 0) return;
  if (tunnel_joiner_push(&fake.joiner, h, payload, (size_t)n) != TJ_DONE) return;
  if (h.kind == TK_NOTICE && fake.joined[0] == TN_LOG && !fake.keep_log) return;
  if (fake.msg_count >= 16) return;
  msg_t *m = &fake.msgs[fake.msg_count++];
  m->kind = h.kind;
  m->dev = h.device;
  m->len = fake.joiner.len;
  memcpy(m->payload, fake.joined, fake.joiner.len);
}

static bool fake_midi(uint8_t const packet[4]) {
  if (fake.midi_count < 8) memcpy(fake.midi[fake.midi_count++], packet, 4);
  return true;
}

static bool fake_open(uint8_t dev, uint8_t const *ep_desc, uint16_t buflen) {
  if (fake.open_count < 8) {
    fake.opened[fake.open_count].dev = dev;
    fake.opened[fake.open_count].ep = ep_desc[2];
    fake.opened[fake.open_count].buflen = buflen;
    fake.open_count++;
  }
  return true;
}

static void fake_close(uint8_t dev, uint8_t ep) {
  (void)dev;
  (void)ep;
}

static bool fake_out(uint8_t dev, uint8_t const *ep_desc, uint8_t const *data, uint16_t len) {
  (void)dev;
  if (fake.out_busy) return false;
  fake.out_ep = ep_desc[2];
  fake.out_len = len < sizeof(fake.out_data) ? len : sizeof(fake.out_data);
  memcpy(fake.out_data, data, fake.out_len);
  fake.out_count++;
  return true;
}

static bool fake_control(uint8_t dev, uint8_t const setup[8], uint8_t const *data) {
  (void)dev;
  (void)data;
  if (fake.control_busy) return false;
  memcpy(fake.setup, setup, 8);
  fake.control_count++;
  return true;
}

static box_platform_t const platform = {
    .now_us = fake_now,
    .up_room = fake_room,
    .up_frame = fake_frame,
    .up_midi = fake_midi,
    .open_in = fake_open,
    .close_in = fake_close,
    .send_out = fake_out,
    .control = fake_control,
};

// ---- helpers

static void down(uint8_t kind, uint8_t dev, uint8_t const *payload, size_t len, size_t frame_max) {
  uint8_t frame[512];
  tunnel_chunker_t c;
  tunnel_chunker_init(&c, kind, dev, payload, len, frame_max);
  for (size_t n; (n = tunnel_chunker_next(&c, frame)) != 0;) box_down_bytes(frame, n);
}

static msg_t const *find(uint8_t kind) {
  for (size_t i = 0; i < fake.msg_count; i++) {
    if (fake.msgs[i].kind == kind) return &fake.msgs[i];
  }
  return NULL;
}

static uint8_t const *record(msg_t const *m, uint8_t tag, uint16_t *len) {
  for (size_t at = 0; at + 3 <= m->len;) {
    uint16_t const n = tunnel_get16(m->payload + at + 1);
    if (m->payload[at] == tag) {
      *len = n;
      return m->payload + at + 3;
    }
    at += 3u + n;
  }
  return NULL;
}

static uint8_t const device_desc[18] = {18, 1, 0, 2, 0, 0, 0, 64, 0xCC, 0x17, 0x10, 0x13, 0, 1, 1, 2, 0, 1};
static box_device_t device;

static void reset(void) {
  memset(&fake, 0, sizeof(fake));
  fake.room = 100000;
  tunnel_joiner_init(&fake.joiner, fake.joined, sizeof(fake.joined));
  box_init(&platform, (box_hello_t){0, 1, 0, BOX_BOARD_TEENSY41, BOX_SPEED_HIGH, BOX_SPEED_HIGH});
  device = (box_device_t){.vid = 0x17CC, .pid = 0x1310, .bcd = 0x0100, .speed = BOX_SPEED_FULL,
                          .device_desc = device_desc, .config = g_test_config,
                          .config_len = (uint16_t)g_test_config_len, .product = "Test S4",
                          .hid_count = 1};
  device.hid[0].itf = 2;
  device.hid[0].desc = g_test_hid;
  device.hid[0].len = sizeof(g_test_hid);
}

// ---- tests

static void hello_then_attach_with_descriptors(void) {
  reset();
  box_attach(1, &device);
  box_poll();
  CHECK(fake.msg_count == 2 && fake.msgs[0].kind == TK_HELLO && fake.msgs[1].kind == TK_ATTACH);
  CHECK(fake.msgs[0].len == 12 && fake.msgs[0].payload[4] == BOX_BOARD_TEENSY41);
  // the HID interrupt IN streams, sized for report 2 (78 bytes and its id); MIDI IN too
  CHECK(fake.open_count == 2);
  CHECK(fake.opened[0].ep == 0x84 && fake.opened[0].buflen == 79);
  CHECK(fake.opened[1].ep == 0x83 && fake.opened[1].buflen == 64);
  msg_t const *a = find(TK_ATTACH);
  uint16_t len = 0;
  uint8_t const *id = a ? record(a, TT_IDENTITY, &len) : NULL;
  CHECK(id && len == 9 && tunnel_get16(id) == 0x17CC && tunnel_get16(id + 2) == 0x1310);
  uint8_t const *cfg = a ? record(a, TT_CONFIG, &len) : NULL;
  CHECK(cfg && len == g_test_config_len && memcmp(cfg, g_test_config, len) == 0);
  uint8_t const *name = a ? record(a, TT_PRODUCT, &len) : NULL;
  CHECK(name && len == 7 && memcmp(name, "Test S4", 7) == 0);
  uint8_t const *hid = a ? record(a, TT_HID_REPORT, &len) : NULL;
  CHECK(hid && len == 22 && hid[0] == 2 && memcmp(hid + 1, g_test_hid, 21) == 0);
  uint8_t const *streams = a ? record(a, TT_STREAMS, &len) : NULL;
  CHECK(streams && len == 2 && streams[0] == 2 && streams[1] == 0x84);
  CHECK(a && record(a, TT_MANUFACTURER, &len) == NULL);
}

static void attach_waits_for_room(void) {
  reset();
  box_attach(1, &device);
  fake.room = 50;
  box_poll();
  CHECK(fake.msg_count == 1 && fake.msgs[0].kind == TK_HELLO);
  fake.room = 100000;
  box_poll();
  CHECK(fake.msg_count == 2 && fake.msgs[1].kind == TK_ATTACH);
}

static void inputs_go_up_with_their_time_and_drops_are_counted(void) {
  reset();
  box_attach(1, &device);
  box_poll();
  uint8_t report[79] = {0x02};
  report[78] = 0xFF;
  box_input(1, 0x84, report, sizeof(report), 0x12345678);
  msg_t const *m = &fake.msgs[fake.msg_count - 1];
  CHECK(m->kind == TK_INPUT && m->dev == 1 && m->len == 85);
  CHECK(m->payload[0] == 0x78 && m->payload[3] == 0x12 && m->payload[4] == 2 && m->payload[5] == 0x84);
  CHECK(memcmp(m->payload + 6, report, 79) == 0);
  fake.room = 10;
  box_input(1, 0x84, report, sizeof(report), 1);
  box_input(1, 0x84, report, sizeof(report), 2);
  fake.room = 100000;
  size_t const before = fake.msg_count;
  box_poll();
  m = &fake.msgs[fake.msg_count - 1];
  CHECK(fake.msg_count == before + 1 && m->kind == TK_NOTICE && m->payload[0] == TN_INPUT_DROPPED);
  CHECK(m->payload[1] == 2);
}

static void midi_goes_through_cable_one(void) {
  reset();
  box_attach(1, &device);
  box_poll();
  uint8_t const packets[12] = {0x09, 0x90, 60, 100, 0x00, 0, 0, 0, 0x19, 0x90, 61, 1};
  box_input(1, 0x83, packets, sizeof(packets), 0);
  CHECK(fake.midi_count == 1 && fake.midi[0][0] == 0x19 && fake.midi[0][2] == 60);
  uint8_t const back[4] = {0x1B, 0xB0, 7, 64};
  box_down_midi(back);
  CHECK(fake.out_count == 1 && fake.out_ep == 0x02 && fake.out_data[0] == 0x0B);
}

// A device with two MIDI cables after one with one: cables 2 and 3 are the second device's.
static uint8_t const two_cable_config[] = {
    9, 2, 48, 0, 1, 1, 0, 0x80, 50,
    9, 4, 0, 0, 2, 1, 3, 0, 0,                // MIDI streaming
    9, 5, 0x81, 2, 64, 0, 0, 0, 0, 6, 0x25, 1, 2, 3, 7,  // IN, 2 cables
    9, 5, 0x01, 2, 64, 0, 0, 0, 0, 6, 0x25, 1, 2, 1, 5,  // OUT, 2 cables
};

static void every_midi_cable_gets_a_port(void) {
  reset();
  box_attach(1, &device);
  box_device_t two = device;
  two.config = two_cable_config;
  two.config_len = sizeof(two_cable_config);
  two.product = "Pads";
  two.hid_count = 0;
  box_attach(2, &two);
  box_poll();
  char names[BOX_CABLES][BOX_CABLE_NAME];
  CHECK(box_midi_ports(names, BOX_CABLES) == 3);
  CHECK(strcmp(names[0], "Test S4") == 0 && strcmp(names[1], "Pads 1") == 0 && strcmp(names[2], "Pads 2") == 0);
  uint8_t const second[4] = {0x19, 0x90, 62, 90};  // the second device's cable 1
  box_input(2, 0x81, second, 4, 0);
  CHECK(fake.midi_count == 1 && fake.midi[0][0] == 0x39);
  uint8_t const back[4] = {0x2B, 0xB0, 1, 2};  // the phone's cable 2: the second device's cable 0
  box_down_midi(back);
  CHECK(fake.out_count == 1 && fake.out_ep == 0x01 && fake.out_data[0] == 0x0B);
  box_detach(1);
  CHECK(box_midi_ports(names, BOX_CABLES) == 2 && strcmp(names[0], "Pads 1") == 0);
}

static void output_and_control_reach_the_device(void) {
  reset();
  box_attach(1, &device);
  box_poll();
  uint8_t out[2 + 21] = {2, 0x04, 0x80};
  out[22] = 0x7F;
  fake.out_busy = true;
  down(TK_OUTPUT, 1, out, sizeof(out), 8);  // in three frames
  box_poll();
  CHECK(fake.out_count == 0);  // busy: kept
  fake.out_busy = false;
  box_poll();
  CHECK(fake.out_count == 1 && fake.out_ep == 0x04 && fake.out_len == 21 && fake.out_data[20] == 0x7F);

  uint8_t const get_feature[9] = {9, 0xA1, 0x01, 0xD0, 0x03, 2, 0, 33, 0};
  down(TK_CONTROL, 1, get_feature, sizeof(get_feature), 256);
  box_poll();
  CHECK(fake.control_count == 1 && fake.setup[1] == 0x01 && fake.setup[2] == 0xD0);
  uint8_t const data[3] = {0xD0, 1, 2};
  box_control_done(1, TS_OK, data, 3);
  box_poll();
  msg_t const *r = &fake.msgs[fake.msg_count - 1];
  CHECK(r->kind == TK_CONTROL_RESULT && r->len == 5 && r->payload[0] == 9 && r->payload[1] == TS_OK);
  CHECK(r->payload[2] == 0xD0);

  uint8_t const set_config[9] = {3, 0x00, 9, 1, 0, 0, 0, 0, 0};
  down(TK_CONTROL, 1, set_config, sizeof(set_config), 256);
  box_poll();
  r = &fake.msgs[fake.msg_count - 1];
  CHECK(r->kind == TK_CONTROL_RESULT && r->payload[0] == 3 && r->payload[1] == TS_REFUSED);
  down(TK_CONTROL, 7, get_feature, sizeof(get_feature), 256);
  box_poll();
  r = &fake.msgs[fake.msg_count - 1];
  CHECK(r->kind == TK_CONTROL_RESULT && r->dev == 7 && r->payload[1] == TS_NO_DEVICE);
}

static void open_streams_a_vendor_endpoint(void) {
  reset();
  box_attach(1, &device);
  box_poll();
  uint8_t const open[3] = {3, 0x85, 0};
  down(TK_OPEN, 1, open, 3, 256);
  box_poll();
  CHECK(fake.open_count == 3 && fake.opened[2].ep == 0x85 && fake.opened[2].buflen == 512);
  msg_t const *n = &fake.msgs[fake.msg_count - 1];
  CHECK(n->kind == TK_NOTICE && n->payload[0] == TN_STREAM && n->payload[3] == TN_STREAM_OPENED);
  uint8_t const wrong[3] = {2, 0x85, 0};
  down(TK_OPEN, 1, wrong, 3, 256);
  box_poll();
  n = &fake.msgs[fake.msg_count - 1];
  CHECK(n->payload[3] == TN_STREAM_REFUSED);
}

static void hello_request_replays_and_detach_goes_up(void) {
  reset();
  box_attach(1, &device);
  box_poll();
  down(TK_HELLO_REQUEST, 0, NULL, 0, 256);
  box_poll();
  CHECK(fake.msg_count == 4 && fake.msgs[2].kind == TK_HELLO && fake.msgs[3].kind == TK_ATTACH);
  box_detach(1);
  box_poll();
  CHECK(fake.msgs[fake.msg_count - 1].kind == TK_DETACH && fake.msgs[fake.msg_count - 1].dev == 1);
  uint8_t report[4] = {1};
  size_t const before = fake.msg_count;
  box_input(1, 0x84, report, 4, 0);
  box_poll();
  CHECK(fake.msg_count == before);
  // unknown down kinds are skipped with a notice
  down(0x7E, 0, NULL, 0, 256);
  box_poll();
  CHECK(fake.msgs[fake.msg_count - 1].kind == TK_NOTICE && fake.msgs[fake.msg_count - 1].payload[1] == 0x7E);
}

static void log_lines_wait_for_fades_then_go_up_as_notices(void) {
  reset();
  fake.keep_log = true;
  box_log("seen %d", 42);
  box_poll();
  for (size_t i = 0; i < fake.msg_count; i++) CHECK(fake.msgs[i].kind != TK_NOTICE);  // held back
  down(TK_HELLO_REQUEST, 0, NULL, 0, 256);
  box_poll();
  bool seen = false;  // the line written before Fades asked arrives now, first of the lines
  for (size_t i = 0; i < fake.msg_count && !seen; i++) {
    msg_t const *m = &fake.msgs[i];
    if (m->kind != TK_NOTICE || m->payload[0] != TN_LOG) continue;
    CHECK(m->len == 8 && memcmp(m->payload + 1, "seen 42", 7) == 0);
    seen = true;
  }
  CHECK(seen);
  for (int i = 0; i < BOX_LOG_LINES + 4; i++) box_log("x");
  fake.msg_count = 0;
  box_poll();
  CHECK(fake.msg_count == BOX_LOG_LINES);  // the lines past the queue are dropped
}

void test_box(void) {
  hello_then_attach_with_descriptors();
  attach_waits_for_room();
  inputs_go_up_with_their_time_and_drops_are_counted();
  midi_goes_through_cable_one();
  every_midi_cable_gets_a_port();
  output_and_control_reach_the_device();
  open_streams_a_vendor_endpoint();
  hello_request_replays_and_detach_goes_up();
  log_lines_wait_for_fades_then_go_up_as_notices();
}
