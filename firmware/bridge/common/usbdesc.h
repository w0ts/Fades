#ifndef USBDESC_H_
#define USBDESC_H_

// The descriptors the box presents to the phone or computer, built at run time: a MIDI function
// (cable 0 the tunnel, cable 1 the controller's own MIDI), a small HID interface that takes the
// request to restart into the loader, and, when the controller behind the box has a standard
// sound card, a copy of its audio function (see audio_mirror.h).

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define USBDESC_VENDOR 0x16C0
#define USBDESC_PRODUCT 0x0485
#define USBDESC_CONFIG_MAX 2048

// Endpoints of the box's own interfaces; the audio copy takes 3 and up.
enum { USBDESC_EP_MIDI = 1, USBDESC_EP_RESTART = 2, USBDESC_EP_AUDIO_FIRST = 3 };
enum { USBDESC_ITF_MIDI_CONTROL = 0, USBDESC_ITF_MIDI = 1, USBDESC_ITF_RESTART = 2,
       USBDESC_ITF_AUDIO_FIRST = 3 };

// Strings: 1 maker, 2 product, 3 serial, 4 the tunnel cable; from USBDESC_STRING_CABLES + 1 on,
// the names of the cables after the tunnel, which the caller keeps.
#define USBDESC_STRING_CABLES 4
#define USBDESC_CABLES_MAX 16
char const *usbdesc_string(uint8_t index);

// The device descriptor; `layout` tells hosts that cache descriptors that they changed.
void usbdesc_device(uint8_t out[18], uint16_t layout);

// The configuration with the box's own interfaces (MIDI with `cables` cables, the tunnel first),
// then `audio` (interfaces and endpoints already numbered from USBDESC_ITF_AUDIO_FIRST and
// USBDESC_EP_AUDIO_FIRST), `audio_itfs` of them. Returns its length, or 0 when it does not fit in
// `cap` or `cables` is not 1..USBDESC_CABLES_MAX.
size_t usbdesc_config(uint8_t *out, size_t cap, uint8_t cables, uint8_t const *audio,
                      size_t audio_len, uint8_t audio_itfs);

// The restart interface's report descriptor, and whether a feature report asks for the loader.
uint8_t const *usbdesc_restart_report(uint16_t *len);
int usbdesc_is_restart(uint8_t const *report, size_t len);

#ifdef __cplusplus
}
#endif

#endif
