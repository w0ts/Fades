#ifndef TUNNEL_DRIVER_H_
#define TUNNEL_DRIVER_H_

// A USBHost_t36 driver that claims any device but a hub, reads its descriptors and moves its
// endpoints for the box logic (common/box.c). USBHost_t36 calls claim(), control(), disconnect()
// and the transfer callbacks from its interrupt: they only record what happened; poll() and the
// event queue (events.h) carry it to the loop, where the box runs.

#include <USBHost_t36.h>

#include "box.h"
#include "iso.h"

class TunnelDriver : public USBDriver {
 public:
  explicit TunnelDriver(USBHost &host);

  // Loop side.
  void poll();
  uint8_t address() const { return bound_ ? address_ : 0; }
  bool open_in(uint8_t const *ep_desc, uint16_t buflen);
  void close_in(uint8_t ep);
  bool send_out(uint8_t const *ep_desc, uint8_t const *data, uint16_t len);
  // `for_relay`: its end goes to relay_control_done instead of the box.
  bool control_request(uint8_t const setup[8], uint8_t const *data, bool for_relay = false);
  // Isochronous endpoints (audio), on the box's own engine (iso.h).
  bool open_iso(uint8_t const *ep_desc);
  void close_iso(uint8_t ep);
  void log_iso();

 protected:
  bool claim(Device_t *dev, int type, uint8_t const *descriptors, uint32_t len) override;
  void control(Transfer_t const *transfer) override;
  void disconnect() override;

 private:
  static constexpr int STREAMS = 6;
  static constexpr int OUTS = 4;
  static constexpr uint16_t STREAM_BUF = 1024;
  static constexpr uint16_t CFG_MAX = 2048;
  static constexpr uint16_t HID_DESC_MAX = 2048;
  static constexpr uint16_t STRING_MAX = 64;

  bool relay_control_ = false;
  enum Step : uint8_t { DEV, CFG_HDR, CFG_FULL, STR_M, STR_P, STR_S, HID, DONE, FAILED, BOX_CONTROL };

  struct Stream {
    Pipe_t *pipe;
    uint8_t ep;
    uint16_t buflen;
    uint8_t buf[STREAM_BUF] __attribute__((aligned(32)));
  };
  struct Out {
    Pipe_t *pipe;
    uint8_t ep;
    volatile bool busy;
    uint8_t buf[BOX_DOWN_MESSAGE_MAX] __attribute__((aligned(32)));
  };

  static void in_callback(Transfer_t const *transfer);
  static void out_callback(Transfer_t const *transfer);
  void received(Transfer_t const *transfer);
  void sent(Transfer_t const *transfer);
  bool request(uint8_t type, uint8_t req, uint16_t value, uint16_t index, uint16_t length, void *buf);
  void step_done(uint16_t len);
  void next_step();
  void finish();
  void collect_hid();

  Pipe_t mypipes[STREAMS + OUTS] __attribute__((aligned(32)));
  Transfer_t mytransfers[2 * (STREAMS + OUTS)] __attribute__((aligned(32)));

  volatile bool bound_ = false;
  volatile bool gone_ = false;
  uint8_t address_ = 0;
  Step step_ = DEV;
  uint8_t hid_next_ = 0;
  bool waiting_ = false;
  volatile bool ctl_done_ = false;
  volatile uint16_t ctl_len_ = 0;
  uint32_t ctl_started_ = 0;
  setup_t setup_;

  Stream streams_[STREAMS];
  Out outs_[OUTS];
  uint8_t dev_desc_[18] __attribute__((aligned(32)));
  uint8_t cfg_[CFG_MAX] __attribute__((aligned(32)));
  uint16_t cfg_len_ = 0;
  uint8_t str_[256] __attribute__((aligned(32)));
  char strings_[3][STRING_MAX];
  uint8_t hid_[BOX_HID_MAX][HID_DESC_MAX] __attribute__((aligned(32)));
  uint8_t ctl_buf_[BOX_DOWN_MESSAGE_MAX] __attribute__((aligned(32)));
  box_device_t info_;
  struct Iso {
    int stream = -1;
    uint8_t ep = 0;
    iso_stats_t last = {};
  } isos_[ISO_STREAMS];
};

#endif
