#include "iso.h"

#include <Arduino.h>
#include <string.h>

#include "utility/imxrt_usbhs.h"

// ---- the controller's isochronous transfer descriptor (one frame, eight microframes)

namespace {

constexpr uint32_t ACTIVE = 1u << 31;
constexpr uint32_t ERRORS = 7u << 28;  // buffer, babble, transaction
constexpr uint32_t IOC = 1u << 15;
constexpr uint32_t TERMINATE = 1;
constexpr uint32_t BUFFER_POOL = 96 * 1024;
constexpr uint32_t BUFFERS = 8;  // frames of buffer per stream, more than in flight at once

struct Itd {
  volatile uint32_t next;
  volatile uint32_t status[8];
  volatile uint32_t page[7];
} __attribute__((aligned(32)));
static_assert(sizeof(Itd) == 64, "the controller's layout");

struct IsoStream {
  bool used;
  uint8_t address, ep;
  bool in;
  uint16_t packet;       // bytes per transaction
  uint8_t every;         // microframes between transactions (1, 2, 4, 8), or
  uint8_t frame_every;   // frames between transactions when longer than a frame
  iso_in_fn on_in;
  iso_out_fn on_out;
  void *ctx;
  uint8_t *buf;          // BUFFERS frames of 8 packets
  uint32_t armed_to;     // the last frame armed (absolute)
  uint32_t done_to;      // the last frame collected (absolute)
  uint32_t first;        // the frame the stream started at
  iso_stats_t stats;
  Itd itd[ISO_FRAMES];
};

uint32_t frame_list[ISO_FRAMES] __attribute__((aligned(4096)));
uint32_t heads[ISO_FRAMES];  // the library's queue heads, slot by slot
IsoStream streams[ISO_STREAMS];
uint8_t pool[BUFFER_POOL] __attribute__((aligned(32)));
uint32_t pool_used;
uint32_t frames_seen;  // absolute frame count, from the controller's index
uint32_t last_index;

// Absolute frame now: the controller's 32-frame index, unwrapped.
uint32_t frame_now() {
  uint32_t const index = (USBHS_FRINDEX >> 3) & (ISO_FRAMES - 1);
  frames_seen += (index - last_index) & (ISO_FRAMES - 1);
  last_index = index;
  return frames_seen;
}

// Re-links one slot: the streams' descriptors in order, then the library's queue heads.
void link_slot(uint32_t slot) {
  uint32_t next = heads[slot];
  for (int i = ISO_STREAMS - 1; i >= 0; i--) {
    if (!streams[i].used) continue;
    streams[i].itd[slot].next = next;
    next = (uint32_t)&streams[i].itd[slot];  // type 0: a transfer descriptor
  }
  frame_list[slot] = next;
}

void link_all() {
  for (uint32_t slot = 0; slot < ISO_FRAMES; slot++) link_slot(slot);
  asm volatile("dsb");
}

uint8_t *frame_buffer(IsoStream &s, uint32_t frame) {
  return s.buf + (frame % BUFFERS) * 8u * s.packet;
}

bool frame_runs(IsoStream const &s, uint32_t frame) {
  return s.frame_every <= 1 || (frame - s.first) % s.frame_every == 0;
}

void arm(IsoStream &s, uint32_t frame) {
  Itd &d = s.itd[frame % ISO_FRAMES];
  if (!frame_runs(s, frame)) {
    for (int u = 0; u < 8; u++) d.status[u] = 0;
    return;
  }
  uint8_t *const base = frame_buffer(s, frame);
  uint32_t const page0 = (uint32_t)base & ~0xFFFu;
  for (int p = 0; p < 7; p++) {
    uint32_t const keep = d.page[p] & 0xFFFu;
    d.page[p] = (page0 + 0x1000u * (uint32_t)p) | keep;
  }
  int last = -1;
  for (int u = 0; u < 8; u += s.every) last = u;
  for (int u = 0; u < 8; u++) {
    if (u % s.every != 0) {
      d.status[u] = 0;
      continue;
    }
    uint8_t *const at = base + (uint32_t)u * s.packet;
    uint16_t len = s.packet;
    if (!s.in) len = s.on_out(s.ctx, at, s.packet, frame - s.first);
    uint32_t const offset = (uint32_t)at - page0;
    d.status[u] = ACTIVE | ((uint32_t)len << 16) | ((offset >> 12) << 12) | (offset & 0xFFFu) |
                  (u == last ? IOC : 0);
  }
}

void collect(IsoStream &s, uint32_t frame) {
  Itd &d = s.itd[frame % ISO_FRAMES];
  if (!frame_runs(s, frame)) return;
  uint8_t const *const base = frame_buffer(s, frame);
  for (int u = 0; u < 8; u += s.every) {
    uint32_t const st = d.status[u];
    d.status[u] = 0;
    if (st & ACTIVE) {
      s.stats.missed++;
      continue;
    }
    if (st & ERRORS) s.stats.errors++;
    uint16_t const len = (st >> 16) & 0xFFFu;
    s.stats.packets++;
    if (!s.in) continue;
    s.stats.bytes += len;
    if (len == 0) s.stats.empty++;
    s.on_in(s.ctx, base + (uint32_t)u * s.packet, len, frame - s.first);
  }
}

void run(IsoStream &s, uint32_t now) {
  // Frames before `now` are over: collect them. Then arm up to ISO_LEAD ahead.
  while (s.done_to + 1 < now && s.done_to < s.armed_to) collect(s, ++s.done_to);
  if (s.armed_to < now) {  // the interrupt came too late: skip what has passed
    s.stats.missed += now - s.armed_to;
    s.armed_to = now;
    s.done_to = now;
  }
  while (s.armed_to < now + ISO_LEAD) arm(s, ++s.armed_to);
  asm volatile("dsb");
}

}  // namespace

// ---- the library's hooks (see vendor/USBHost_t36/ehci.cpp)

extern "C++" uint32_t *usbhost_hardware_frame_list(uint32_t *table) {
  for (uint32_t i = 0; i < ISO_FRAMES; i++) heads[i] = frame_list[i] = table[i];
  return frame_list;
}

extern "C++" void usbhost_periodic_head_changed(uint32_t slot, uint32_t head) {
  heads[slot] = head;
  link_slot(slot);
}

extern "C++" void usbhost_periodic_interrupt(void) {
  uint32_t const now = frame_now();
  for (IsoStream &s : streams) {
    if (s.used) run(s, now);
  }
}

// ---- streams

int iso_start(uint8_t address, uint8_t ep, uint16_t max_packet, uint8_t interval, iso_in_fn in,
              iso_out_fn out, void *ctx) {
  uint16_t const packet = max_packet & 0x7FF;
  bool const is_in = (ep & 0x80) != 0;
  if (packet == 0 || (max_packet >> 11) != 0 || interval < 1 || interval > 16) return -1;  // one transaction per microframe
  if ((is_in && in == nullptr) || (!is_in && out == nullptr)) return -1;
  uint32_t const need = BUFFERS * 8u * ((packet + 31u) & ~31u);
  int free_one = -1;
  for (int i = 0; i < ISO_STREAMS && free_one < 0; i++) {
    if (!streams[i].used) free_one = i;
  }
  if (free_one < 0 || pool_used + need > BUFFER_POOL) return -1;

  IsoStream &s = streams[free_one];
  memset(&s, 0, sizeof(s));
  s.address = address;
  s.ep = ep;
  s.in = is_in;
  s.packet = (packet + 31u) & ~31u;
  uint32_t const period = 1u << (interval - 1);  // microframes
  s.every = period >= 8 ? 8 : (uint8_t)period;
  s.frame_every = period > 8 ? (uint8_t)(period / 8) : 1;
  s.on_in = in;
  s.on_out = out;
  s.ctx = ctx;
  s.buf = pool + pool_used;
  pool_used += need;
  for (Itd &d : s.itd) {
    d.next = TERMINATE;
    for (int u = 0; u < 8; u++) d.status[u] = 0;
    d.page[0] = ((uint32_t)(ep & 0x0F) << 8) | (address & 0x7F);
    d.page[1] = (is_in ? 1u << 11 : 0) | packet;
    d.page[2] = 1;  // one transaction per microframe
    for (int p = 3; p < 7; p++) d.page[p] = 0;
  }

  __disable_irq();
  uint32_t const now = frame_now();
  s.first = s.armed_to = s.done_to = now;
  s.used = true;
  link_all();
  run(s, now);
  __enable_irq();
  return free_one;
}

void iso_stop(int stream) {
  if (stream < 0 || stream >= ISO_STREAMS || !streams[stream].used) return;
  __disable_irq();
  streams[stream].used = false;
  for (Itd &d : streams[stream].itd) {
    for (int u = 0; u < 8; u++) d.status[u] = 0;
  }
  link_all();
  __enable_irq();
  delay(2);  // the controller may still hold a descriptor of the frame it ran
  bool any = false;
  for (IsoStream const &s : streams) any |= s.used;
  if (!any) pool_used = 0;
}

void iso_stop_device(uint8_t address) {
  for (int i = 0; i < ISO_STREAMS; i++) {
    if (streams[i].used && streams[i].address == address) iso_stop(i);
  }
}

iso_stats_t iso_stats(int stream) {
  iso_stats_t out = {};
  if (stream < 0 || stream >= ISO_STREAMS) return out;
  __disable_irq();
  out = streams[stream].stats;
  __enable_irq();
  return out;
}
