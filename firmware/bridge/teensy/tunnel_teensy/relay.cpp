#include "relay.h"

#include <Arduino.h>
#include <string.h>

#include "audio.h"
#include "iso.h"
#include "tunnel_driver.h"
#include "usbdesc.h"
#include "usbdev.h"

namespace {

constexpr uint32_t FIFO_BYTES = 16384;  // a power of two
constexpr uint32_t TARGET_US = 2000;    // what each FIFO holds in steady state
constexpr int32_t GAIN_SHIFT = 10;      // level error to rate: 1/1024 frame per frame of error
constexpr uint16_t REQUEST_MAX = 256;

// A byte FIFO with one writer and one reader, each in its own interrupt.
struct Fifo {
  uint8_t buf[FIFO_BYTES];
  volatile uint32_t w, r;
  uint32_t level() const { return w - r; }
  uint32_t room() const { return FIFO_BYTES - level(); }
  void push(uint8_t const *d, uint32_t n) {
    uint32_t at = w;
    for (uint32_t i = 0; i < n; i++) buf[(at + i) & (FIFO_BYTES - 1)] = d[i];
    asm volatile("dmb");
    w = at + n;
  }
  void pop(uint8_t *d, uint32_t n) {
    uint32_t at = r;
    for (uint32_t i = 0; i < n; i++) d[i] = buf[(at + i) & (FIFO_BYTES - 1)];
    asm volatile("dmb");
    r = at + n;
  }
};

// One direction of audio: the stream on the controller and the endpoint on the phone.
struct Dir {
  audio_alt_t alt;
  volatile bool phone_on;   // the phone has the stream open
  int data_stream = -1;     // on the controller
  int feedback_stream = -1;
  uint8_t phone_ep, phone_fb_ep;
  uint32_t period;          // microframes per packet
  uint32_t nominal;         // frames per packet, 16.16
  volatile uint32_t ctrl_fb;  // the controller's feedback, frames per microframe 16.16, 0 unknown
  uint32_t acc_phone, acc_ctrl;
  bool primed_phone, primed_ctrl;
  uint32_t fb_tick;
  volatile uint32_t underruns, overruns;
  Fifo fifo;
};

audio_map_t amap;
uint8_t mirror[USBDESC_CONFIG_MAX];
size_t mirror_len;
TunnelDriver *driver;
uint8_t address;
volatile uint32_t rate = 48000;
Dir rec, play;  // controller to phone, phone to controller

enum : uint8_t { REQ_NONE, REQ_QUEUED, REQ_SENT };
struct {
  uint8_t setup[8];
  uint8_t data[REQUEST_MAX];
  volatile uint8_t state;
} req;

volatile uint8_t wanted_alt[AUDIO_ITFS];
uint8_t applied_alt[AUDIO_ITFS];
int itf_sent = -1;  // the interface whose SET_INTERFACE is on its way to the controller
uint8_t alt_sent;

uint32_t frames_per_packet(uint32_t period) { return (uint32_t)(((uint64_t)rate * period << 16) / 8000u); }
uint32_t target_frames() { return rate * TARGET_US / 1000000u; }

int32_t clamp(int32_t v, int32_t limit) { return v > limit ? limit : v < -limit ? -limit : v; }

// Frames for the next packet: the nominal count (or the controller's), corrected by how far the
// FIFO is from its target, with the fraction carried to the next packet.
uint32_t next_frames(uint32_t base, uint32_t *acc, int32_t error_frames) {
  int32_t const corr = clamp(error_frames * (65536 >> GAIN_SHIFT), (int32_t)(base >> 5));
  *acc += (uint32_t)((int32_t)base + corr);
  uint32_t const n = *acc >> 16;
  *acc &= 0xFFFF;
  return n;
}

// ---- recording: controller -> phone

void rec_in(void *, uint8_t const *data, uint16_t len, uint32_t) {
  if (len == 0) return;
  if (rec.fifo.room() < len) {
    rec.overruns++;
    return;
  }
  rec.fifo.push(data, len);
}

void rec_phone_packet() {
  if (!rec.phone_on || rec.data_stream < 0 || usbdev_queued(rec.phone_ep & 0x0F) >= 2) return;
  uint32_t const fb = rec.alt.frame_bytes;
  int32_t const level = (int32_t)(rec.fifo.level() / fb);
  int32_t const target = (int32_t)target_frames();
  uint8_t packet[AUDIO_PACKET_MAX];
  if (!rec.primed_phone) {
    rec.primed_phone = level >= target;
    if (!rec.primed_phone) {
      usbdev_send(rec.phone_ep & 0x0F, packet, 0);
      return;
    }
  }
  uint32_t n = next_frames(rec.nominal, &rec.acc_phone, level - target);
  uint32_t const max = rec.alt.data_max / fb;
  if (n > max) n = max;
  if ((int32_t)n > level) {
    n = (uint32_t)level;
    rec.underruns++;
    rec.primed_phone = false;
  }
  rec.fifo.pop(packet, n * fb);
  usbdev_send(rec.phone_ep & 0x0F, packet, (uint16_t)(n * fb));
}

// ---- playback: phone -> controller

void play_feedback_in(void *, uint8_t const *data, uint16_t len, uint32_t) {
  uint32_t const v = audio_feedback_value(data, len);
  uint32_t const nominal = frames_per_packet(1);
  if (v > nominal - nominal / 8 && v < nominal + nominal / 8) play.ctrl_fb = v;
}

uint16_t play_out(void *, uint8_t *data, uint16_t max, uint32_t) {
  uint32_t const fb = play.alt.frame_bytes;
  uint32_t const base = play.ctrl_fb ? play.ctrl_fb * play.period : play.nominal;
  uint32_t n = next_frames(base, &play.acc_ctrl, 0);
  if (n * fb > max) n = max / fb;
  uint32_t const level = play.fifo.level() / fb;
  if (!play.primed_ctrl) play.primed_ctrl = level >= target_frames();
  uint32_t got = 0;
  if (play.primed_ctrl) {
    got = n < level ? n : level;
    play.fifo.pop(data, got * fb);
    if (got < n) {
      play.underruns++;
      play.primed_ctrl = false;
    }
  }
  memset(data + got * fb, 0, (n - got) * fb);
  return (uint16_t)(n * fb);
}

void play_received(uint8_t const *data, uint16_t len) {
  if (!play.phone_on || play.data_stream < 0) return;
  if (play.fifo.room() < len) {
    play.overruns++;
    return;
  }
  play.fifo.push(data, len);
}

// The box's feedback to the phone: the controller's rate, nudged towards the FIFO's target.
void play_phone_feedback() {
  if (!play.phone_on || play.phone_fb_ep == 0) return;
  uint32_t const every = 1u << (play.alt.feedback_interval - 1);
  if (++play.fb_tick < every) return;
  play.fb_tick = 0;
  if (usbdev_queued(play.phone_fb_ep & 0x0F) > 0) return;
  uint32_t const base = play.ctrl_fb ? play.ctrl_fb : frames_per_packet(1);
  int32_t const error = (int32_t)target_frames() - (int32_t)(play.fifo.level() / play.alt.frame_bytes);
  uint32_t const value = (uint32_t)((int32_t)base + clamp(error * (65536 >> GAIN_SHIFT), (int32_t)(base >> 6)));
  uint8_t const bytes[4] = {(uint8_t)value, (uint8_t)(value >> 8), (uint8_t)(value >> 16), (uint8_t)(value >> 24)};
  usbdev_send(play.phone_fb_ep & 0x0F, bytes, 4);
}

// ---- streams on the controller (loop side)

void stop_dir(Dir &d) {
  if (d.data_stream >= 0) iso_stop(d.data_stream);
  if (d.feedback_stream >= 0) iso_stop(d.feedback_stream);
  d.data_stream = d.feedback_stream = -1;
}

void reset_dir(Dir &d, audio_alt_t const &a) {
  __disable_irq();
  d.alt = a;
  d.period = 1u << (a.data_interval - 1);
  d.nominal = frames_per_packet(d.period);
  d.ctrl_fb = 0;
  d.acc_phone = d.acc_ctrl = 0;
  d.primed_phone = d.primed_ctrl = false;
  d.fb_tick = 0;
  d.fifo.w = d.fifo.r = 0;
  d.phone_ep = audio_phone_ep(&amap, a.data_ep);
  d.phone_fb_ep = a.feedback_ep ? audio_phone_ep(&amap, a.feedback_ep) : 0;
  __enable_irq();
}

void start_streams(uint8_t ctrl_itf, uint8_t alt) {
  for (Dir *d : {&rec, &play}) {
    if (d->data_stream >= 0 && d->alt.ctrl_itf == ctrl_itf) stop_dir(*d);
  }
  audio_alt_t const *a = audio_alt(&amap, ctrl_itf, alt);
  if (a == nullptr || a->data_ep == 0) return;
  if (a->frame_bytes == 0) {
    box_log("audio: interface %u alt %u has no format the box reads", ctrl_itf, alt);
    return;
  }
  bool const in = (a->data_ep & 0x80) != 0;
  Dir &d = in ? rec : play;
  stop_dir(d);
  reset_dir(d, *a);
  d.data_stream = in ? iso_start(address, a->data_ep, a->data_max, a->data_interval, rec_in, nullptr, &d)
                     : iso_start(address, a->data_ep, a->data_max, a->data_interval, nullptr, play_out, &d);
  if (!in && a->feedback_ep) {
    d.feedback_stream = iso_start(address, a->feedback_ep, 4, a->feedback_interval, play_feedback_in, nullptr, &d);
  }
  box_log("audio: %s on, interface %u alt %u, %u Hz, %u bytes a frame", in ? "recording" : "playback",
          ctrl_itf, alt, (unsigned)rate, a->frame_bytes);
}


}  // namespace

// ---- loop side

void relay_attach(TunnelDriver *d, box_device_t const *device) {
  if (driver != nullptr) return;
  if (device->speed != BOX_SPEED_HIGH) return;
  size_t const len = audio_mirror(device->config, device->config_len, USBDESC_ITF_AUDIO_FIRST,
                                  USBDESC_EP_AUDIO_FIRST, mirror, sizeof(mirror) - 256, &amap);
  if (len == 0) return;
  driver = d;
  address = d->address();
  mirror_len = len;
  rate = 48000;
  memset((void *)wanted_alt, 0, sizeof(wanted_alt));
  memset(applied_alt, 0, sizeof(applied_alt));
  itf_sent = -1;
  req.state = REQ_NONE;
  box_log("audio: device %u has a sound card (%u interfaces): presenting it", address, amap.itf_count);
}

void relay_gone(uint8_t addr) {
  if (driver == nullptr || addr != address) return;
  stop_dir(rec);
  stop_dir(play);
  rec.phone_on = play.phone_on = false;
  driver = nullptr;
  mirror_len = 0;
  box_log("audio: the sound card went away");
}

void relay_poll(void) {
  if (driver == nullptr || itf_sent >= 0 || req.state == REQ_SENT) return;
  if (req.state == REQ_QUEUED) {
    if (driver->control_request(req.setup, req.data, true)) req.state = REQ_SENT;
    return;
  }
  for (int i = 0; i < amap.itf_count; i++) {
    uint8_t const alt = wanted_alt[i];
    if (alt == applied_alt[i]) continue;
    uint8_t const setup[8] = {0x01, 0x0B, alt, 0, amap.ctrl_itf[i], 0, 0, 0};
    if (driver->control_request(setup, nullptr, true)) {
      itf_sent = i;
      alt_sent = alt;
    }
    return;
  }
}

void relay_control_done(bool ok, uint8_t const *data, uint16_t len) {
  if (itf_sent >= 0) {
    int const i = itf_sent;
    itf_sent = -1;
    applied_alt[i] = alt_sent;
    if (!ok) box_log("audio: the controller refused interface %u alt %u", amap.ctrl_itf[i], alt_sent);
    start_streams(amap.ctrl_itf[i], alt_sent);
    return;
  }
  if (req.state != REQ_SENT) return;
  if (ok) {
    uint32_t const r = audio_rate_of(req.setup, req.data);
    if (r >= 8000 && r <= 384000) {
      rate = r;
      for (Dir *d : {&rec, &play}) d->nominal = frames_per_packet(d->period ? d->period : 1);
    }
    usbdev_control_reply(data, (req.setup[0] & 0x80) ? len : 0);
  } else {
    usbdev_control_stall();
  }
  req.state = REQ_NONE;
}

// Logs a stream's state when its underruns or overruns changed, and once a minute.
uint8_t const *relay_audio(size_t *len, uint8_t *itfs) {
  *len = driver ? mirror_len : 0;
  *itfs = driver ? amap.itf_count : 0;
  return driver ? mirror : nullptr;
}

void relay_log(void) {
  static uint32_t last_counts[2], quiet_s;
  if (driver == nullptr) return;
  bool const minute = ++quiet_s >= 60;
  if (minute) quiet_s = 0;
  for (Dir *d : {&rec, &play}) {
    if (d->data_stream < 0) continue;
    uint32_t &last = last_counts[d == &rec ? 0 : 1];
    uint32_t const counts = d->underruns + d->overruns;
    if (counts == last && !minute) continue;
    last = counts;
    box_log("audio %s: %lu frames held, phone %s, fb %lu, %lu underruns, %lu overruns",
            d == &rec ? "rec" : "play", (unsigned long)(d->fifo.level() / d->alt.frame_bytes),
            d->phone_on ? "on" : "off", (unsigned long)d->ctrl_fb, (unsigned long)d->underruns,
            (unsigned long)d->overruns);
  }
}

// ---- phone side (USB interrupt)

int relay_request(uint8_t const setup[8], uint8_t const *data) {
  if (driver == nullptr || req.state != REQ_NONE) return USBDEV_STALL;
  uint16_t const length = (uint16_t)(setup[6] | (setup[7] << 8));
  if (length > REQUEST_MAX) return USBDEV_STALL;
  memcpy(req.setup, setup, 8);
  if (!audio_translate_request(&amap, req.setup)) return USBDEV_STALL;
  if (!(setup[0] & 0x80) && length) memcpy(req.data, data, length);
  req.state = REQ_QUEUED;
  return USBDEV_LATER;
}

void relay_interface(uint8_t itf, uint8_t alt) {
  int const ctrl = audio_ctrl_itf(&amap, itf);
  if (driver == nullptr || ctrl < 0) return;
  wanted_alt[itf - amap.first_itf] = alt;
  for (Dir *d : {&rec, &play}) {
    if (d->alt.ctrl_itf == ctrl) d->phone_on = false;
  }
  audio_alt_t const *a = audio_alt(&amap, (uint8_t)ctrl, alt);
  if (a == nullptr || a->data_ep == 0) return;
  Dir &d = (a->data_ep & 0x80) ? rec : play;
  d.alt.ctrl_itf = a->ctrl_itf;
  d.primed_phone = false;
  d.phone_on = true;
}

void relay_received(uint8_t ep, uint8_t const *data, uint16_t len) {
  if ((play.phone_ep & 0x0F) == ep) play_received(data, len);
}

void relay_microframe(uint16_t) {
  rec_phone_packet();
  play_phone_feedback();
}

void relay_phone_reset(void) {
  rec.phone_on = play.phone_on = false;
  for (int i = 0; i < AUDIO_ITFS; i++) wanted_alt[i] = 0;
}
