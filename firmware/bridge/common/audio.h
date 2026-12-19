#ifndef AUDIO_H_
#define AUDIO_H_

// The controller's sound card, as the box presents it: its audio function (the audio control
// interface and the streaming interfaces, not its MIDI) copied into the box's own descriptors with
// the interfaces and endpoints renumbered, and what the box needs to relay its streams.
// Pure code, tested on the computer (test/test_audio.c).

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define AUDIO_ITFS 6
#define AUDIO_ALTS 12
#define AUDIO_PACKET_MAX 512  // the box's buffers: bigger streams are left out

typedef struct {
  uint8_t ctrl_itf, alt;
  uint8_t data_ep;      // the controller's address (direction bit included), 0 for none
  uint16_t data_max;    // bytes per packet
  uint8_t data_interval;
  uint8_t feedback_ep;  // 0 for none
  uint8_t feedback_interval;
  uint8_t frame_bytes;  // bytes per sample frame (channels x subslot)
} audio_alt_t;

typedef struct {
  uint8_t uac;  // 1 or 2
  uint8_t itf_count;
  uint8_t ctrl_itf[AUDIO_ITFS];  // phone interface first_itf + i is the controller's ctrl_itf[i]
  uint8_t first_itf, first_ep;
  uint8_t ep_to_phone[16];  // the controller's endpoint number -> the box's, 0 for none
  uint8_t alt_count;
  audio_alt_t alts[AUDIO_ALTS];
} audio_map_t;

// Copies the first audio function of `cfg` (a whole configuration descriptor) into `out`, its
// interfaces numbered from `first_itf` and its endpoints from `first_ep` (up to 7). Returns the
// bytes written, 0 when the configuration has no sound card the box can carry.
size_t audio_mirror(uint8_t const *cfg, size_t len, uint8_t first_itf, uint8_t first_ep,
                    uint8_t *out, size_t cap, audio_map_t *map);

// The controller's interface for one of the box's, or -1.
int audio_ctrl_itf(audio_map_t const *map, uint8_t phone_itf);
// The controller's endpoint address for one of the box's, or 0.
uint8_t audio_ctrl_ep(audio_map_t const *map, uint8_t phone_ep);
// The box's endpoint address for one of the controller's, or 0.
uint8_t audio_phone_ep(audio_map_t const *map, uint8_t ctrl_ep);
// An alternate setting of a controller interface, or NULL (alt 0, the silent one, has none).
audio_alt_t const *audio_alt(audio_map_t const *map, uint8_t ctrl_itf, uint8_t alt);

// A class request from the phone rewritten for the controller (wIndex's interface or endpoint).
// False when it is not for the audio function.
bool audio_translate_request(audio_map_t const *map, uint8_t setup[8]);

// The sample rate a request sets, or 0: a UAC2 SET_CUR of a clock's frequency, or a UAC1 SET_CUR
// of an endpoint's.
uint32_t audio_rate_of(uint8_t const setup[8], uint8_t const *data);

// Explicit feedback, as samples per microframe in 16.16, from its packet (4 bytes 16.16 at high
// speed, 3 bytes 10.14 otherwise); 0 when malformed.
uint32_t audio_feedback_value(uint8_t const *data, uint16_t len);

#ifdef __cplusplus
}
#endif

#endif
