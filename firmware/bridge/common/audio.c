#include "audio.h"

#include <string.h>

enum {
  DESC_INTERFACE = 4,
  DESC_ENDPOINT = 5,
  DESC_IAD = 0x0B,
  CS_INTERFACE = 0x24,
  CLASS_AUDIO = 1,
  SUB_CONTROL = 1,
  SUB_STREAMING = 2,
  AS_GENERAL = 1,
  FORMAT_TYPE = 2,
  AC_HEADER = 1,
};

static uint16_t le16(uint8_t const *p) { return (uint16_t)(p[0] | (p[1] << 8)); }

static int itf_index(audio_map_t const *m, uint8_t ctrl_itf) {
  for (int i = 0; i < m->itf_count; i++) {
    if (m->ctrl_itf[i] == ctrl_itf) return i;
  }
  return -1;
}

int audio_ctrl_itf(audio_map_t const *m, uint8_t phone_itf) {
  int const i = phone_itf - m->first_itf;
  return i >= 0 && i < m->itf_count ? m->ctrl_itf[i] : -1;
}

uint8_t audio_phone_ep(audio_map_t const *m, uint8_t ctrl_ep) {
  uint8_t const n = m->ep_to_phone[ctrl_ep & 0x0F];
  return n ? (uint8_t)(n | (ctrl_ep & 0x80)) : 0;
}

uint8_t audio_ctrl_ep(audio_map_t const *m, uint8_t phone_ep) {
  for (uint8_t n = 1; n < 16; n++) {
    if (m->ep_to_phone[n] == (phone_ep & 0x0F)) return (uint8_t)(n | (phone_ep & 0x80));
  }
  return 0;
}

audio_alt_t const *audio_alt(audio_map_t const *m, uint8_t ctrl_itf, uint8_t alt) {
  for (int i = 0; i < m->alt_count; i++) {
    if (m->alts[i].ctrl_itf == ctrl_itf && m->alts[i].alt == alt) return &m->alts[i];
  }
  return NULL;
}

// Which descriptors belong to the audio function: the walk's state.
typedef struct {
  uint8_t const *cfg;
  size_t len;
  int ac_itf;       // the first audio control interface, -1 until seen
  uint8_t ac_protocol;
} scan_t;

static bool in_function(uint8_t cls, uint8_t sub) {
  return cls == CLASS_AUDIO && (sub == SUB_CONTROL || sub == SUB_STREAMING);
}

// The interfaces of the first audio function, in order: its control interface and the
// streaming interfaces after it, up to the next control interface.
static void collect_interfaces(scan_t *s, audio_map_t *m) {
  for (size_t at = 0; at + 2 <= s->len && s->cfg[at] >= 2; at += s->cfg[at]) {
    uint8_t const *p = s->cfg + at;
    if (p[1] != DESC_INTERFACE || p[0] < 9 || at + 9 > s->len) continue;
    if (p[5] != CLASS_AUDIO) continue;
    if (p[6] == SUB_CONTROL) {
      if (s->ac_itf >= 0 && p[2] != s->ac_itf) return;  // a second function
      s->ac_itf = p[2];
      s->ac_protocol = p[7];
      m->uac = p[7] == 0x20 ? 2 : 1;
    }
    if (s->ac_itf < 0 || !in_function(p[5], p[6])) continue;
    if (itf_index(m, p[2]) < 0 && m->itf_count < AUDIO_ITFS) m->ctrl_itf[m->itf_count++] = p[2];
  }
}

static void note_format(audio_alt_t *a, uint8_t uac, uint8_t const *p, uint8_t *channels,
                        uint8_t *subslot) {
  if (p[2] == AS_GENERAL && uac == 2 && p[0] >= 11) *channels = p[10];
  if (p[2] == FORMAT_TYPE && p[3] == 1) {
    if (uac == 2 && p[0] >= 6) *subslot = p[4];
    if (uac == 1 && p[0] >= 8) {
      *channels = p[4];
      *subslot = p[5];
    }
  }
  a->frame_bytes = (uint8_t)(*channels * *subslot);
}

static void note_endpoint(audio_alt_t *a, uint8_t const *p) {
  if ((p[3] & 3) != 1) return;  // isochronous only
  uint16_t const max = le16(p + 4) & 0x7FF;
  bool const feedback = ((p[3] >> 4) & 3) == 1 || (a->data_ep && p[2] != a->data_ep &&
                                                   (p[2] & 0x80) && !(a->data_ep & 0x80));
  if (feedback) {
    a->feedback_ep = p[2];
    a->feedback_interval = p[6];
  } else if (!a->data_ep) {
    a->data_ep = p[2];
    a->data_max = max;
    a->data_interval = p[6];
  }
}

// Copies one descriptor, rewriting its interface and endpoint numbers.
static bool copy_descriptor(audio_map_t const *m, uint8_t const *p, uint8_t *out, size_t *at,
                            size_t cap, uint8_t itf_sub) {
  if (*at + p[0] > cap) return false;
  uint8_t *d = out + *at;
  memcpy(d, p, p[0]);
  *at += p[0];
  if (p[1] == DESC_INTERFACE) d[2] = (uint8_t)(m->first_itf + itf_index(m, p[2]));
  if (p[1] == DESC_ENDPOINT) {
    d[2] = audio_phone_ep(m, p[2]);
    if (p[0] >= 9 && p[8]) d[8] = audio_phone_ep(m, p[8]);  // UAC1 sync endpoint
  }
  if (p[1] == CS_INTERFACE && p[2] == AC_HEADER && itf_sub == SUB_CONTROL && m->uac == 1 &&
      p[0] >= 8) {
    for (uint8_t i = 0; i < p[7] && 8u + i < p[0]; i++) {
      int const k = itf_index(m, p[8 + i]);
      d[8 + i] = k >= 0 ? (uint8_t)(m->first_itf + k) : p[8 + i];
    }
  }
  return true;
}

static bool map_endpoints(scan_t const *s, audio_map_t *m) {
  uint8_t next = m->first_ep;
  int itf = -1;
  for (size_t at = 0; at + 2 <= s->len && s->cfg[at] >= 2; at += s->cfg[at]) {
    uint8_t const *p = s->cfg + at;
    if (p[1] == DESC_INTERFACE && p[0] >= 9) itf = itf_index(m, p[2]);
    if (itf < 0 || p[1] != DESC_ENDPOINT || p[0] < 7) continue;
    uint8_t const n = p[2] & 0x0F;
    if (n == 0 || m->ep_to_phone[n]) continue;
    if (next > 7) return false;
    m->ep_to_phone[n] = next++;
  }
  return true;
}

size_t audio_mirror(uint8_t const *cfg, size_t len, uint8_t first_itf, uint8_t first_ep,
                    uint8_t *out, size_t cap, audio_map_t *m) {
  memset(m, 0, sizeof(*m));
  m->first_itf = first_itf;
  m->first_ep = first_ep;
  scan_t s = {cfg, len, -1, 0};
  collect_interfaces(&s, m);
  if (m->itf_count < 2 || !map_endpoints(&s, m)) return 0;  // no stream to carry
  size_t at = 0;
  uint8_t const iad[8] = {8, DESC_IAD, first_itf, m->itf_count, CLASS_AUDIO, 0, s.ac_protocol, 0};
  if (cap < sizeof(iad)) return 0;
  memcpy(out, iad, sizeof(iad));
  at = sizeof(iad);
  int itf = -1;
  uint8_t sub = 0, channels = 0, subslot = 0;
  audio_alt_t *alt = NULL;
  for (size_t p_at = 0; p_at + 2 <= len && cfg[p_at] >= 2; p_at += cfg[p_at]) {
    uint8_t const *p = cfg + p_at;
    if (p_at + p[0] > len) return 0;
    if (p[1] == DESC_IAD) continue;
    if (p[1] == DESC_INTERFACE && p[0] >= 9) {
      itf = itf_index(m, p[2]);
      sub = p[6];
      channels = subslot = 0;
      alt = NULL;
      if (itf >= 0 && sub == SUB_STREAMING && p[4] > 0 && m->alt_count < AUDIO_ALTS) {
        alt = &m->alts[m->alt_count++];
        alt->ctrl_itf = p[2];
        alt->alt = p[3];
      }
    }
    if (itf < 0) continue;
    if (alt && p[1] == CS_INTERFACE) note_format(alt, m->uac, p, &channels, &subslot);
    if (alt && p[1] == DESC_ENDPOINT && p[0] >= 7) note_endpoint(alt, p);
    if (!copy_descriptor(m, p, out, &at, cap, sub)) return 0;
  }
  for (int i = 0; i < m->alt_count; i++) {
    if (m->alts[i].data_max > AUDIO_PACKET_MAX) return 0;
  }
  return at;
}

bool audio_translate_request(audio_map_t const *m, uint8_t setup[8]) {
  uint8_t const recipient = setup[0] & 0x1F;
  if (recipient == 1) {
    int const itf = audio_ctrl_itf(m, setup[4]);
    if (itf < 0) return false;
    setup[4] = (uint8_t)itf;
    return true;
  }
  if (recipient == 2) {
    uint8_t const ep = audio_ctrl_ep(m, setup[4]);
    if (ep == 0) return false;
    setup[4] = ep;
    return true;
  }
  return false;
}

uint32_t audio_rate_of(uint8_t const setup[8], uint8_t const *data) {
  if (data == NULL || setup[0] & 0x80 || setup[1] != 0x01) return 0;
  uint8_t const recipient = setup[0] & 0x1F;
  uint16_t const length = le16(setup + 6);
  if (recipient == 1 && setup[3] == 0x01 && length == 4) {  // UAC2: clock frequency
    return (uint32_t)data[0] | ((uint32_t)data[1] << 8) | ((uint32_t)data[2] << 16) |
           ((uint32_t)data[3] << 24);
  }
  if (recipient == 2 && setup[3] == 0x01 && length == 3) {  // UAC1: endpoint frequency
    return (uint32_t)data[0] | ((uint32_t)data[1] << 8) | ((uint32_t)data[2] << 16);
  }
  return 0;
}

uint32_t audio_feedback_value(uint8_t const *data, uint16_t len) {
  if (len >= 4) {
    return (uint32_t)data[0] | ((uint32_t)data[1] << 8) | ((uint32_t)data[2] << 16) |
           ((uint32_t)data[3] << 24);
  }
  if (len == 3) {
    uint32_t const v = (uint32_t)data[0] | ((uint32_t)data[1] << 8) | ((uint32_t)data[2] << 16);
    return v << 2;
  }
  return 0;
}
