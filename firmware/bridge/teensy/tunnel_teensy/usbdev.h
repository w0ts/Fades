#ifndef USBDEV_H_
#define USBDEV_H_

// The box's USB device side, on the board's device port (the micro-USB connector), our own code
// instead of the core's (the core is built with USB_DISABLED). Descriptors are given at start, so
// they can be built at run time; the box stops and starts the port to present new ones.
//
// Callbacks marked (irq) run in the USB interrupt: they copy and return.

#include <stdbool.h>
#include <stdint.h>

#define USBDEV_EPS 8          // endpoint numbers 0..7
#define USBDEV_QUEUE 8        // transfers queued per endpoint and direction
#define USBDEV_EP_BUF 512     // bytes per queued transfer
#define USBDEV_CONTROL_MAX 2048

enum { USBDEV_REPLY = 0, USBDEV_LATER = 1, USBDEV_STALL = 2 };

typedef struct {
  uint8_t const *device;  // 18 bytes
  uint8_t const *config;  // the whole configuration
  uint16_t config_len;
  // The HID report descriptor of an interface, or NULL.
  uint8_t const *(*hid_report)(uint8_t interface, uint16_t *len);
  // String `index` (1 and up) as ASCII, or NULL.
  char const *(*string)(uint8_t index);
  // (irq) A class or vendor request. `data` is the OUT data stage, if any. Return USBDEV_REPLY
  // after calling usbdev_control_reply, USBDEV_LATER to answer later, or USBDEV_STALL.
  int (*request)(uint8_t const setup[8], uint8_t const *data);
  // (irq) The host chose an alternate setting (already acknowledged).
  void (*interface)(uint8_t interface, uint8_t alt);
  // (irq) The host configured the device (true) or reset it (false).
  void (*configured)(bool on);
  // (irq) An OUT transfer arrived on `ep` (1..7); the buffer is reused once this returns.
  void (*received)(uint8_t ep, uint8_t const *data, uint16_t len);
  // (irq) Every microframe while some endpoint is isochronous.
  void (*microframe)(uint16_t frame_index);
} usbdev_config_t;

// Starts the port with these descriptors (the pointers must stay valid until usbdev_stop).
void usbdev_start(usbdev_config_t const *config);
// Lets go of the host (as if unplugged); usbdev_start again to come back with new descriptors.
void usbdev_stop(void);
bool usbdev_configured(void);
// No traffic on the bus for 3 ms or more: the host suspended it, or the cable is out while the
// box is powered from elsewhere (then no bus reset comes, and the box stays configured).
bool usbdev_suspended(void);
bool usbdev_high_speed(void);

// Queues `len` bytes to send on IN endpoint `ep` (1..7), copied; false when its queue is full.
bool usbdev_send(uint8_t ep, uint8_t const *data, uint16_t len);
// Transfers waiting to be taken by the host on IN endpoint `ep`.
int usbdev_queued(uint8_t ep);
// Answers the request in progress: the data (device to host), or the status (host to device).
void usbdev_control_reply(uint8_t const *data, uint16_t len);
void usbdev_control_stall(void);

#endif
