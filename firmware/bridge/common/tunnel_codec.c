#include "tunnel_codec.h"

#include <string.h>

static uint8_t const MAGIC[4] = {0xF0, 0x7D, 0x46, 0x54};

size_t tunnel_pack(uint8_t const *in, size_t len, uint8_t *out) {
  size_t o = 0;
  for (size_t at = 0; at < len; at += 7) {
    size_t const n = len - at < 7 ? len - at : 7;
    uint8_t top = 0;
    for (size_t i = 0; i < n; i++) top |= (uint8_t)((in[at + i] >> 7) << i);
    out[o++] = top;
    for (size_t i = 0; i < n; i++) out[o++] = in[at + i] & 0x7F;
  }
  return o;
}

int tunnel_unpack(uint8_t const *in, size_t len, uint8_t *out) {
  if (len % 8 == 1) return -1;
  size_t o = 0;
  for (size_t at = 0; at < len; at += 8) {
    size_t const n = len - at < 8 ? len - at - 1 : 7;
    uint8_t const top = in[at];
    if (top & 0x80) return -1;
    for (size_t i = 0; i < n; i++) {
      uint8_t const b = in[at + 1 + i];
      if (b & 0x80) return -1;
      out[o++] = (uint8_t)(b | (((top >> i) & 1) << 7));
    }
  }
  return (int)o;
}

size_t tunnel_frame(tunnel_header_t h, uint8_t const *payload, size_t len, uint8_t *out) {
  memcpy(out, MAGIC, sizeof(MAGIC));
  out[4] = TUNNEL_VERSION;
  out[5] = h.kind & 0x7F;
  out[6] = h.device & 0x7F;
  out[7] = h.part & 0x7F;
  out[8] = h.flags & 0x7F;
  size_t const n = tunnel_pack(payload, len, out + TUNNEL_HEADER_LEN);
  out[TUNNEL_HEADER_LEN + n] = 0xF7;
  return TUNNEL_HEADER_LEN + n + 1;
}

int tunnel_parse(uint8_t const *frame, size_t len, tunnel_header_t *h, uint8_t *payload) {
  if (len < TUNNEL_HEADER_LEN + 1 || memcmp(frame, MAGIC, sizeof(MAGIC)) != 0) return -1;
  if (frame[len - 1] != 0xF7 || frame[4] != TUNNEL_VERSION) return -1;
  for (size_t i = 5; i < TUNNEL_HEADER_LEN; i++) {
    if (frame[i] & 0x80) return -1;
  }
  h->kind = frame[5];
  h->device = frame[6];
  h->part = frame[7];
  h->flags = frame[8];
  return tunnel_unpack(frame + TUNNEL_HEADER_LEN, len - TUNNEL_HEADER_LEN - 1, payload);
}

void tunnel_chunker_init(tunnel_chunker_t *c, uint8_t kind, uint8_t device, uint8_t const *payload,
                         size_t len, size_t frame_max) {
  *c = (tunnel_chunker_t){.kind = kind, .device = device, .payload = payload, .len = len,
                          .frame_max = frame_max ? frame_max : 1};
}

size_t tunnel_message_frames(size_t len, size_t frame_max) {
  if (frame_max == 0) frame_max = 1;
  return len == 0 ? 1 : (len + frame_max - 1) / frame_max;
}

size_t tunnel_message_bytes(size_t len, size_t frame_max) {
  if (frame_max == 0) frame_max = 1;
  size_t total = 0;
  size_t rest = len;
  do {
    size_t const n = rest < frame_max ? rest : frame_max;
    total += tunnel_frame_len(n);
    rest -= n;
  } while (rest > 0);
  return total;
}

size_t tunnel_chunker_next(tunnel_chunker_t *c, uint8_t *out) {
  if (c->started && c->at >= c->len) return 0;
  if (tunnel_message_frames(c->len, c->frame_max) > TUNNEL_PARTS_MAX) return 0;
  size_t const rest = c->len - c->at;
  size_t const n = rest < c->frame_max ? rest : c->frame_max;
  bool const more = c->at + n < c->len;
  tunnel_header_t const h = {c->kind, c->device, c->part, more ? TUNNEL_FLAG_MORE : 0};
  size_t const written = tunnel_frame(h, c->payload + c->at, n, out);
  c->at += n;
  c->part++;
  c->started = true;
  if (!more) c->at = c->len;
  return written;
}

void tunnel_sysex_reader_init(tunnel_sysex_reader_t *r, uint8_t *buf, size_t cap) {
  *r = (tunnel_sysex_reader_t){.buf = buf, .cap = cap};
}

bool tunnel_sysex_reader_push(tunnel_sysex_reader_t *r, uint8_t byte) {
  if (byte >= 0xF8) return false;  // real-time: may come anywhere
  if (byte == 0xF0) {
    r->in_sysex = true;
    r->overflow = false;
    r->len = 0;
  } else if (!r->in_sysex) {
    return false;
  } else if (byte & 0x80 && byte != 0xF7) {
    r->in_sysex = false;  // another status ends the SysEx unfinished
    return false;
  }
  if (r->len < r->cap) r->buf[r->len++] = byte;
  else r->overflow = true;
  if (byte == 0xF7) {
    r->in_sysex = false;
    return !r->overflow;
  }
  return false;
}

void tunnel_joiner_init(tunnel_joiner_t *j, uint8_t *buf, size_t cap) {
  *j = (tunnel_joiner_t){.buf = buf, .cap = cap};
}

tunnel_join_t tunnel_joiner_push(tunnel_joiner_t *j, tunnel_header_t h, uint8_t const *payload,
                                 size_t len) {
  if (h.part == 0) {
    j->active = true;
    j->device = h.device;
    j->kind = h.kind;
    j->next_part = 0;
    j->len = 0;
  } else if (!j->active) {
    return TJ_IGNORED;
  }
  if (h.device != j->device || h.kind != j->kind || h.part != j->next_part ||
      j->len + len > j->cap) {
    j->active = false;
    return TJ_DROPPED;
  }
  memcpy(j->buf + j->len, payload, len);
  j->len += len;
  j->next_part++;
  if (h.flags & TUNNEL_FLAG_MORE) {
    if (j->next_part >= TUNNEL_PARTS_MAX) {
      j->active = false;
      return TJ_DROPPED;
    }
    return TJ_PENDING;
  }
  j->active = false;
  return TJ_DONE;
}
