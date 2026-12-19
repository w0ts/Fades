#ifndef USB_WALK_H_
#define USB_WALK_H_

// Walks a whole configuration descriptor: its interfaces and their endpoints.

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

enum {
  USB_CLASS_AUDIO = 0x01,
  USB_CLASS_HID = 0x03,
  USB_CLASS_VENDOR = 0xFF,
  USB_SUBCLASS_MIDI_STREAMING = 0x03,
  USB_XFER_CONTROL = 0,
  USB_XFER_ISO = 1,
  USB_XFER_BULK = 2,
  USB_XFER_INTERRUPT = 3,
};

typedef struct {
  uint8_t number;
  uint8_t alt;
  uint8_t cls;
  uint8_t subclass;
  uint8_t protocol;
  uint16_t hid_report_len;  // from the HID class descriptor; 0 for other classes
} usb_itf_t;

typedef struct {
  usb_itf_t itf;
  uint8_t const *desc;  // the endpoint descriptor itself (7 bytes or more)
  uint8_t address;
  uint8_t type;  // USB_XFER_*
  uint16_t max_packet;
  uint8_t interval;
} usb_ep_t;

static inline bool usb_ep_in(usb_ep_t const *ep) { return (ep->address & 0x80) != 0; }
static inline bool usb_itf_midi(usb_itf_t const *i) {
  return i->cls == USB_CLASS_AUDIO && i->subclass == USB_SUBCLASS_MIDI_STREAMING;
}

// The interfaces with alternate setting 0, in order. Returns how many were found (up to `max`).
size_t usb_walk_interfaces(uint8_t const *cfg, size_t len, usb_itf_t *out, size_t max);

// The endpoints of alternate setting 0, in order, each with its interface.
size_t usb_walk_endpoints(uint8_t const *cfg, size_t len, usb_ep_t *out, size_t max);

// The descriptor of the isochronous endpoint `address` in any alternate setting, or NULL.
uint8_t const *usb_find_iso_endpoint(uint8_t const *cfg, size_t len, uint8_t address);

// A string descriptor (UTF-16LE) as UTF-8, NUL-terminated, cut at `cap - 1` bytes on a whole
// character. Returns the bytes written without the NUL.
size_t usb_string_utf8(uint8_t const *desc, size_t len, char *out, size_t cap);

#ifdef __cplusplus
}
#endif

#endif
