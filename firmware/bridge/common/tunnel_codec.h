#ifndef TUNNEL_CODEC_H_
#define TUNNEL_CODEC_H_

// Tunnel protocol v1 (docs/bridge-tunnel.md): SysEx framing, 7-bit packing, chunking
// and joining. Pure C, no USB stack: the same file builds for the boards and for the host tests.

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define TUNNEL_VERSION 0x01
#define TUNNEL_HEADER_LEN 9  // F0 7D 46 54 version kind device part flags
#define TUNNEL_FLAG_MORE 0x01
#define TUNNEL_PARTS_MAX 128
#define TUNNEL_FRAME_MAX_UP 256  // payload bytes per frame, box to Fades

// Kinds. Up (box to Fades) 0x01-0x3F, down (Fades to box) 0x41-0x7F.
enum {
  TK_HELLO = 0x01,
  TK_ATTACH = 0x02,
  TK_DETACH = 0x03,
  TK_INPUT = 0x04,
  TK_CONTROL_RESULT = 0x05,
  TK_NOTICE = 0x06,
  TK_HELLO_REQUEST = 0x41,
  TK_OUTPUT = 0x42,
  TK_CONTROL = 0x43,
  TK_OPEN = 0x44,
};

// ATTACH record tags.
enum {
  TT_IDENTITY = 0x01,
  TT_DEVICE = 0x02,
  TT_CONFIG = 0x03,
  TT_MANUFACTURER = 0x04,
  TT_PRODUCT = 0x05,
  TT_SERIAL = 0x06,
  TT_HID_REPORT = 0x07,
  TT_STREAMS = 0x08,
};

// CONTROL_RESULT status.
enum {
  TS_OK = 0,
  TS_STALL = 1,
  TS_FAILED = 2,
  TS_NO_DEVICE = 3,
  TS_BUSY = 4,
  TS_TOO_LARGE = 5,
  TS_REFUSED = 6,
};

// NOTICE codes.
enum {
  TN_INPUT_DROPPED = 1,
  TN_DOWN_DROPPED = 2,
  TN_ENUM_FAILED = 3,
  TN_STREAM = 4,
  TN_UNKNOWN_KIND = 5,
  TN_LOG = 6,
};

enum { TN_STREAM_CLOSED = 0, TN_STREAM_OPENED = 1, TN_STREAM_REFUSED = 2, TN_STREAM_STOPPED = 3 };

// ---- 7-bit packing

static inline size_t tunnel_packed_len(size_t len) { return len + (len + 6) / 7; }

// Packs `len` bytes into `out` (room for tunnel_packed_len(len)). Returns the bytes written.
size_t tunnel_pack(uint8_t const *in, size_t len, uint8_t *out);

// Unpacks `len` packed bytes into `out` (room for `len` bytes is always enough).
// Returns the bytes written, or -1 when the input is malformed (a byte with its top bit set, or a
// group of only its top-bits byte).
int tunnel_unpack(uint8_t const *in, size_t len, uint8_t *out);

// ---- frames

typedef struct {
  uint8_t kind;
  uint8_t device;
  uint8_t part;
  uint8_t flags;
} tunnel_header_t;

// Bytes of one frame carrying `payload_len` payload bytes.
static inline size_t tunnel_frame_len(size_t payload_len) {
  return TUNNEL_HEADER_LEN + tunnel_packed_len(payload_len) + 1;
}

// Writes one frame into `out` (room for tunnel_frame_len(len)). Returns its length.
size_t tunnel_frame(tunnel_header_t h, uint8_t const *payload, size_t len, uint8_t *out);

// Parses one whole frame (F0 .. F7). Fills `h` and the unpacked payload (room for `len` bytes).
// Returns the payload length, or -1 when it is not a tunnel frame of this version or malformed.
int tunnel_parse(uint8_t const *frame, size_t len, tunnel_header_t *h, uint8_t *payload);

// ---- chunking: one message to its frames, one frame at a time

typedef struct {
  uint8_t kind;
  uint8_t device;
  uint8_t const *payload;
  size_t len;
  size_t frame_max;  // payload bytes per frame
  size_t at;         // payload bytes already framed
  uint8_t part;
  bool started;
} tunnel_chunker_t;

void tunnel_chunker_init(tunnel_chunker_t *c, uint8_t kind, uint8_t device, uint8_t const *payload,
                         size_t len, size_t frame_max);

// Number of frames and total bytes the whole message takes.
size_t tunnel_message_frames(size_t len, size_t frame_max);
size_t tunnel_message_bytes(size_t len, size_t frame_max);

// Writes the next frame into `out` (room for tunnel_frame_len(frame_max)); returns its length, 0
// once the message is done. A message too long for 128 frames gives 0 at once.
size_t tunnel_chunker_next(tunnel_chunker_t *c, uint8_t *out);

// ---- SysEx stream to frames: feed MIDI bytes as they come, get whole frames back

typedef struct {
  uint8_t *buf;
  size_t cap;
  size_t len;
  bool in_sysex;
  bool overflow;
} tunnel_sysex_reader_t;

void tunnel_sysex_reader_init(tunnel_sysex_reader_t *r, uint8_t *buf, size_t cap);

// Feeds one byte. Returns true when `r->buf[0 .. r->len]` now holds a whole SysEx (F0 .. F7);
// SysEx messages longer than `cap` are dropped whole. Real-time bytes (F8-FF) inside a SysEx are
// ignored, any other status byte ends it unfinished.
bool tunnel_sysex_reader_push(tunnel_sysex_reader_t *r, uint8_t byte);

// ---- joining parts back into messages, per (device, kind)

typedef struct {
  uint8_t device;
  uint8_t kind;
  uint8_t next_part;
  bool active;
  size_t len;
  uint8_t *buf;
  size_t cap;
} tunnel_joiner_t;

typedef enum {
  TJ_PENDING = 0,  // the part was taken, more to come
  TJ_DONE = 1,     // the message is whole: joiner->buf[0 .. joiner->len]
  TJ_DROPPED = 2,  // out of order or too large: the message was dropped
  TJ_IGNORED = 3,  // not part 0 and no message being joined
} tunnel_join_t;

void tunnel_joiner_init(tunnel_joiner_t *j, uint8_t *buf, size_t cap);

// Adds a frame's payload. The caller keeps one joiner per (device, kind) it joins, and finishes
// with a TJ_DONE message before it pushes the next frame.
tunnel_join_t tunnel_joiner_push(tunnel_joiner_t *j, tunnel_header_t h, uint8_t const *payload,
                                 size_t len);

// ---- little-endian helpers for payloads

static inline void tunnel_put16(uint8_t *p, uint16_t v) {
  p[0] = (uint8_t)v;
  p[1] = (uint8_t)(v >> 8);
}
static inline void tunnel_put32(uint8_t *p, uint32_t v) {
  p[0] = (uint8_t)v;
  p[1] = (uint8_t)(v >> 8);
  p[2] = (uint8_t)(v >> 16);
  p[3] = (uint8_t)(v >> 24);
}
static inline uint16_t tunnel_get16(uint8_t const *p) { return (uint16_t)(p[0] | (p[1] << 8)); }

#ifdef __cplusplus
}
#endif

#endif
