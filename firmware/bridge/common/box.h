#ifndef BOX_H_
#define BOX_H_

// The box's logic, free of any USB stack: which endpoints of a device to stream, the messages to
// Fades, and what Fades' messages ask of the devices. Each board gives it a platform (the calls
// below) and feeds it the USB events. Single-threaded: every box_* call comes from one thread.

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define BOX_DEVICES 4
#define BOX_HID_MAX 4
#define BOX_EPS 16
#define BOX_DOWN_FRAME_MAX 256  // payload bytes per down frame
#define BOX_DOWN_MESSAGE_MAX 1024
#define BOX_OUT_QUEUE 8
#define BOX_ATTACH_MAX 8192
#define BOX_NOTICES 8
#define BOX_CABLES 15  // the phone's MIDI cables 1..15
#define BOX_CABLE_NAME 40

enum { BOX_SPEED_LOW = 0, BOX_SPEED_FULL = 1, BOX_SPEED_HIGH = 2 };
enum { BOX_BOARD_TEENSY41 = 2 }; // 1 was a test board, retired: not reused

typedef struct {
  uint8_t major, minor, patch;
  uint8_t board;
  uint8_t host_speed;
  uint8_t link_speed;
} box_hello_t;

// What the platform has read from a device. Pointers stay valid until box_detach.
typedef struct {
  uint16_t vid, pid, bcd;
  uint8_t speed;  // BOX_SPEED_*
  uint8_t hub, port;
  uint8_t const *device_desc;  // 18 bytes
  uint8_t const *config;
  uint16_t config_len;
  char const *manufacturer, *product, *serial;  // UTF-8, may be NULL
  uint8_t hid_count;
  struct {
    uint8_t itf;
    uint8_t const *desc;
    uint16_t len;
  } hid[BOX_HID_MAX];
} box_device_t;

typedef struct {
  uint32_t (*now_us)(void);
  // Bytes of SysEx the tunnel cable can take now, and one whole frame onto it.
  size_t (*up_room)(void);
  void (*up_frame)(uint8_t const *frame, size_t len);
  // One USB-MIDI packet onto cable 1 (its cable nibble set); false when full.
  bool (*up_midi)(uint8_t const packet[4]);
  // Starts reading an IN endpoint (transfers of up to `buflen` bytes, each to box_input).
  bool (*open_in)(uint8_t dev, uint8_t const *ep_desc, uint16_t buflen);
  void (*close_in)(uint8_t dev, uint8_t ep);
  // One transfer to an OUT endpoint (opened on first use; the data is copied). False while the
  // endpoint is still busy: the box tries again later.
  bool (*send_out)(uint8_t dev, uint8_t const *ep_desc, uint8_t const *data, uint16_t len);
  // A control request (`setup` 8 bytes, then the OUT data). False while the control pipe is busy.
  // Its end comes back through box_control_done.
  bool (*control)(uint8_t dev, uint8_t const setup[8], uint8_t const *data);
  // Starts or stops an isochronous stream (NULL where the board has none).
  bool (*open_iso)(uint8_t dev, uint8_t const *ep_desc);
  void (*close_iso)(uint8_t dev, uint8_t ep);
} box_platform_t;

void box_init(box_platform_t const *platform, box_hello_t hello);

// Device events, from the platform.
void box_attach(uint8_t dev, box_device_t const *device);
void box_detach(uint8_t dev);
void box_enum_failed(uint8_t reason);
void box_input(uint8_t dev, uint8_t ep, uint8_t const *data, uint16_t len, uint32_t time_us);
void box_control_done(uint8_t dev, uint8_t status, uint8_t const *data, uint16_t len);
void box_stream_stopped(uint8_t dev, uint8_t ep);

// What the phone sends: the tunnel cable's MIDI bytes, and the packets of cables 1 and up.
void box_down_bytes(uint8_t const *bytes, size_t len);
void box_down_midi(uint8_t const packet[4]);

// The names of the phone's MIDI cables 1 and up (one per MIDI cable of each device: its product
// name, numbered when it has several). The board presents them; they change on attach and detach.
size_t box_midi_ports(char names[][BOX_CABLE_NAME], size_t max);

// A line of the box's log, sent to Fades as a notice (printf format; cut at BOX_LOG_LINE bytes;
// dropped while BOX_LOG_LINES lines already wait).
#define BOX_LOG_LINES 16
#define BOX_LOG_LINE 120
void box_log(char const *format, ...) __attribute__((format(printf, 1, 2)));

// Sends what waits (hello, attaches, results, notices) and moves the queues. Call it often.
void box_poll(void);

#ifdef __cplusplus
}
#endif

#endif
