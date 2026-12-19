#include "tunnel_driver.h"

#include "relay.h"

#include <string.h>

#include "events.h"
#include "tunnel_codec.h"
#include "usb_walk.h"

namespace {

constexpr uint8_t CLASS_HUB = 0x09;
constexpr uint16_t LANG_EN = 0x0409;
constexpr uint32_t CONTROL_TIMEOUT_US = 500000;  // USBHost_t36 does not report a failed request
constexpr uint8_t GET_DESCRIPTOR = 6;

uint8_t speed_of(Device_t const *dev) {
  switch (dev->speed) {  // 0 = 12, 1 = 1.5, 2 = 480 Mbit/s
    case 1: return BOX_SPEED_LOW;
    case 2: return BOX_SPEED_HIGH;
    default: return BOX_SPEED_FULL;
  }
}

}  // namespace

TunnelDriver::TunnelDriver(USBHost &host) {
  (void)host;
  contribute_Pipes(mypipes, sizeof(mypipes) / sizeof(Pipe_t));
  contribute_Transfers(mytransfers, sizeof(mytransfers) / sizeof(Transfer_t));
  driver_ready_for_device(this);
}

// ---- interrupt side

bool TunnelDriver::claim(Device_t *dev, int type, uint8_t const *descriptors, uint32_t len) {
  (void)descriptors;
  (void)len;
  if (type != 0 || dev->bDeviceClass == CLASS_HUB) return false;
  address_ = dev->address;
  step_ = DEV;
  hid_next_ = 0;
  waiting_ = false;
  ctl_done_ = false;
  gone_ = false;
  for (Stream &s : streams_) s.pipe = nullptr;
  for (Out &o : outs_) o.pipe = nullptr;
  memset(strings_, 0, sizeof(strings_));
  bound_ = true;
  return true;
}

void TunnelDriver::control(Transfer_t const *transfer) {
  ctl_len_ = static_cast<uint16_t>(transfer->length);
  ctl_done_ = true;
}

void TunnelDriver::disconnect() {
  // Pipes and transfers are freed by USBHost_t36 itself; the isochronous streams are ours.
  iso_stop_device(address_);
  for (Iso &i : isos_) i = Iso{};
  if (bound_ && step_ >= DONE) events_push(EV_DETACHED, address_, 0, nullptr, 0, micros());
  bound_ = false;
  gone_ = true;
}

void TunnelDriver::in_callback(Transfer_t const *transfer) {
  if (transfer->driver) static_cast<TunnelDriver *>(transfer->driver)->received(transfer);
}

void TunnelDriver::out_callback(Transfer_t const *transfer) {
  if (transfer->driver) static_cast<TunnelDriver *>(transfer->driver)->sent(transfer);
}

void TunnelDriver::received(Transfer_t const *transfer) {
  uint32_t const t = micros();
  for (Stream &s : streams_) {
    if (s.pipe != transfer->pipe) continue;
    uint32_t const len = transfer->length - ((transfer->qtd.token >> 16) & 0x7FFF);
    if (len) events_push(EV_INPUT, address_, s.ep, s.buf, static_cast<uint16_t>(len), t);
    if (!queue_Data_Transfer(s.pipe, s.buf, s.buflen, this)) {
      events_push(EV_STOPPED, address_, s.ep, nullptr, 0, t);
      s.pipe = nullptr;
    }
    return;
  }
}

void TunnelDriver::sent(Transfer_t const *transfer) {
  for (Out &o : outs_) {
    if (o.pipe == transfer->pipe) o.busy = false;
  }
}

// ---- loop side: descriptors

bool TunnelDriver::request(uint8_t type, uint8_t req, uint16_t value, uint16_t index, uint16_t length,
                           void *buf) {
  mk_setup(setup_, type, req, value, index, length);
  ctl_done_ = false;
  ctl_started_ = micros();
  waiting_ = queue_Control_Transfer(device, &setup_, buf, this);
  return waiting_;
}

void TunnelDriver::collect_hid() {
  usb_itf_t itfs[16];
  size_t const n = usb_walk_interfaces(cfg_, cfg_len_, itfs, 16);
  info_.hid_count = 0;
  for (size_t i = 0; i < n && info_.hid_count < BOX_HID_MAX; i++) {
    if (itfs[i].cls != USB_CLASS_HID) continue;
    uint16_t len = itfs[i].hid_report_len;
    if (len == 0 || len > HID_DESC_MAX) len = HID_DESC_MAX;
    uint8_t const k = info_.hid_count++;
    info_.hid[k].itf = itfs[i].number;
    info_.hid[k].desc = hid_[k];
    info_.hid[k].len = len;
  }
}

void TunnelDriver::finish() {
  Device_t const *dev = device;
  info_.vid = dev->idVendor;
  info_.pid = dev->idProduct;
  info_.bcd = static_cast<uint16_t>(dev_desc_[12] | (dev_desc_[13] << 8));
  info_.speed = speed_of(dev);
  info_.hub = dev->hub_address;
  info_.port = dev->hub_port;
  info_.device_desc = dev_desc_;
  info_.config = cfg_;
  info_.config_len = cfg_len_;
  info_.manufacturer = strings_[0][0] ? strings_[0] : nullptr;
  info_.product = strings_[1][0] ? strings_[1] : nullptr;
  info_.serial = strings_[2][0] ? strings_[2] : nullptr;
  step_ = DONE;
  relay_attach(this, &info_);
  box_attach(address_, &info_);
}

void TunnelDriver::step_done(uint16_t len) {
  switch (step_) {
    case DEV:
      step_ = CFG_HDR;
      break;
    case CFG_HDR: {
      uint16_t const total = static_cast<uint16_t>(cfg_[2] | (cfg_[3] << 8));
      if (total < 9) {
        step_ = FAILED;
        box_enum_failed(2);
        return;
      }
      cfg_len_ = total > CFG_MAX ? CFG_MAX : total;
      step_ = CFG_FULL;
      break;
    }
    case CFG_FULL:
      collect_hid();
      step_ = STR_M;
      break;
    case STR_M:
    case STR_P:
    case STR_S: {
      uint16_t const got = str_[0] <= len ? str_[0] : len;
      usb_string_utf8(str_, got, strings_[step_ - STR_M], STRING_MAX);
      step_ = static_cast<Step>(step_ + 1);
      break;
    }
    case HID:
      hid_next_++;
      break;
    default: break;
  }
}

void TunnelDriver::next_step() {
  static uint8_t const string_index[3] = {14, 15, 16};
  switch (step_) {
    case DEV: request(0x80, GET_DESCRIPTOR, 0x0100, 0, 18, dev_desc_); return;
    case CFG_HDR: request(0x80, GET_DESCRIPTOR, 0x0200, 0, 9, cfg_); return;
    case CFG_FULL: request(0x80, GET_DESCRIPTOR, 0x0200, 0, cfg_len_, cfg_); return;
    case STR_M:
    case STR_P:
    case STR_S: {
      uint8_t const index = dev_desc_[string_index[step_ - STR_M]];
      if (index == 0) step_ = static_cast<Step>(step_ + 1);
      else request(0x80, GET_DESCRIPTOR, 0x0300 | index, LANG_EN, sizeof(str_), str_);
      return;
    }
    case HID:
      if (hid_next_ >= info_.hid_count) {
        finish();
        return;
      }
      request(0x81, GET_DESCRIPTOR, 0x2200, info_.hid[hid_next_].itf, info_.hid[hid_next_].len,
              hid_[hid_next_]);
      return;
    default: return;
  }
}

void TunnelDriver::poll() {
  if (!bound_) {
    if (gone_ && step_ == BOX_CONTROL) {
      if (relay_control_) relay_control_done(false, nullptr, 0);
      else box_control_done(address_, TS_NO_DEVICE, nullptr, 0);
    }
    if (gone_) step_ = FAILED;
    return;
  }
  bool const timed_out = waiting_ && !ctl_done_ && micros() - ctl_started_ > CONTROL_TIMEOUT_US;
  if (waiting_ && !ctl_done_ && !timed_out) return;
  if (waiting_) {
    waiting_ = false;
    if (step_ == BOX_CONTROL) {
      step_ = DONE;
      uint16_t const got = (setup_.bmRequestType & 0x80) ? ctl_len_ : 0;
      if (relay_control_) relay_control_done(!timed_out, ctl_buf_, got);
      else if (timed_out) box_control_done(address_, TS_FAILED, nullptr, 0);
      else box_control_done(address_, TS_OK, ctl_buf_, got);
      return;
    }
    bool const must_have = step_ == DEV || step_ == CFG_HDR || step_ == CFG_FULL;
    if (timed_out && must_have) {
      step_ = FAILED;
      box_enum_failed(2);
      return;
    }
    if (timed_out && step_ == HID) info_.hid[hid_next_].len = 0;  // goes up empty
    if (timed_out && step_ != HID) str_[0] = 0;
    step_done(timed_out ? 0 : ctl_len_);
  }
  if (step_ < DONE) next_step();
}

// ---- loop side: the box's platform calls

bool TunnelDriver::open_in(uint8_t const *ep_desc, uint16_t buflen) {
  if (!bound_) return false;
  for (Stream &s : streams_) {
    if (s.pipe) continue;
    uint16_t const mps = static_cast<uint16_t>((ep_desc[4] | (ep_desc[5] << 8)) & 0x7FF);
    s.pipe = new_Pipe(device, ep_desc[3] & 3, ep_desc[2] & 0x0F, 1, mps, ep_desc[6]);
    if (s.pipe == nullptr) return false;
    s.pipe->callback_function = in_callback;
    s.ep = ep_desc[2];
    s.buflen = buflen > STREAM_BUF ? STREAM_BUF : buflen;
    if (queue_Data_Transfer(s.pipe, s.buf, s.buflen, this)) return true;
    s.pipe = nullptr;
    return false;
  }
  return false;
}

void TunnelDriver::close_in(uint8_t ep) {
  // USBHost_t36 has no call to take one pipe away: the stream is only no longer forwarded.
  for (Stream &s : streams_) {
    if (s.pipe && s.ep == ep) s.ep = 0;
  }
}

bool TunnelDriver::send_out(uint8_t const *ep_desc, uint8_t const *data, uint16_t len) {
  if (!bound_) return false;
  Out *o = nullptr;
  for (Out &candidate : outs_) {
    if (candidate.pipe && candidate.ep == ep_desc[2]) o = &candidate;
  }
  for (Out &candidate : outs_) {
    if (o == nullptr && candidate.pipe == nullptr) {
      uint16_t const mps = static_cast<uint16_t>((ep_desc[4] | (ep_desc[5] << 8)) & 0x7FF);
      candidate.pipe = new_Pipe(device, ep_desc[3] & 3, ep_desc[2] & 0x0F, 0, mps, ep_desc[6]);
      if (candidate.pipe == nullptr) return false;
      candidate.pipe->callback_function = out_callback;
      candidate.ep = ep_desc[2];
      candidate.busy = false;
      o = &candidate;
    }
  }
  if (o == nullptr || o->busy) return false;
  if (len > sizeof(o->buf)) len = sizeof(o->buf);
  memcpy(o->buf, data, len);
  o->busy = true;
  if (queue_Data_Transfer(o->pipe, o->buf, len, this)) return true;
  o->busy = false;
  return false;
}

bool TunnelDriver::control_request(uint8_t const setup[8], uint8_t const *data, bool for_relay) {
  if (!bound_ || step_ != DONE || waiting_) return false;
  uint16_t const length = static_cast<uint16_t>(setup[6] | (setup[7] << 8));
  if (length > sizeof(ctl_buf_)) return false;
  if (!(setup[0] & 0x80) && length) memcpy(ctl_buf_, data, length);
  uint16_t const value = static_cast<uint16_t>(setup[2] | (setup[3] << 8));
  uint16_t const index = static_cast<uint16_t>(setup[4] | (setup[5] << 8));
  if (!request(setup[0], setup[1], value, index, length, ctl_buf_)) return false;
  step_ = BOX_CONTROL;
  relay_control_ = for_relay;
  return true;
}

// ---- isochronous endpoints

namespace {
void iso_count_only(void *, uint8_t const *, uint16_t, uint32_t) {}
uint16_t iso_silence(void *, uint8_t *data, uint16_t max, uint32_t) {
  memset(data, 0, max);
  return max;
}
}  // namespace

bool TunnelDriver::open_iso(uint8_t const *ep_desc) {
  if (!bound_ || device->speed != 2) return false;  // high speed only (no split transactions)
  close_iso(ep_desc[2]);
  for (Iso &i : isos_) {
    if (i.stream >= 0) continue;
    uint16_t const max_packet = static_cast<uint16_t>(ep_desc[4] | (ep_desc[5] << 8));
    i.stream = iso_start(address_, ep_desc[2], max_packet, ep_desc[6], iso_count_only, iso_silence, this);
    if (i.stream < 0) return false;
    i.ep = ep_desc[2];
    i.last = iso_stats_t{};
    box_log("iso %02x opened: packet %u, interval %u", ep_desc[2], max_packet, ep_desc[6]);
    return true;
  }
  return false;
}

void TunnelDriver::close_iso(uint8_t ep) {
  for (Iso &i : isos_) {
    if (i.stream < 0 || i.ep != ep) continue;
    iso_stop(i.stream);
    i = Iso{};
  }
}

void TunnelDriver::log_iso() {
  for (Iso &i : isos_) {
    if (i.stream < 0) continue;
    iso_stats_t const now = iso_stats(i.stream);
    box_log("iso %02x: %lu packets, %lu bytes, %lu empty, %lu errors, %lu missed", i.ep,
            (unsigned long)(now.packets - i.last.packets), (unsigned long)(now.bytes - i.last.bytes),
            (unsigned long)(now.empty - i.last.empty), (unsigned long)(now.errors - i.last.errors),
            (unsigned long)(now.missed - i.last.missed));
    i.last = now;
  }
}
