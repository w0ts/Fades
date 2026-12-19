#include "usbdev.h"

#include <Arduino.h>
#include <string.h>

// The device controller: per endpoint and direction a queue head the controller reads, and
// transfer descriptors it works through (i.MX RT1060 reference manual, USB device chapter).

namespace {

constexpr uint32_t TD_ACTIVE = 1u << 7;
constexpr uint32_t TD_ERRORS = 0x68;  // halted, buffer error, transaction error
constexpr uint32_t TD_IOC = 1u << 15;
constexpr uint32_t TERMINATE = 1;

struct Qh {
  volatile uint32_t config;
  volatile uint32_t current;
  volatile uint32_t next;
  volatile uint32_t status;
  volatile uint32_t pointer[5];
  volatile uint32_t reserved;
  volatile uint32_t setup0, setup1;
  uint32_t pad[4];
} __attribute__((aligned(64)));
static_assert(sizeof(Qh) == 64, "the controller's layout");

struct Td {
  volatile uint32_t next;
  volatile uint32_t status;
  volatile uint32_t pointer[5];
  uint16_t len;  // ours: bytes asked for
  uint16_t pad;
} __attribute__((aligned(32)));
static_assert(sizeof(Td) == 32, "the controller's layout");

struct Queue {
  Td td[USBDEV_QUEUE];
  uint8_t buf[USBDEV_QUEUE][USBDEV_EP_BUF] __attribute__((aligned(32)));
  uint8_t head, count;
  uint8_t type;  // 0 unused, 1 iso, 2 bulk, 3 interrupt
  uint16_t max_packet;
};

Qh qh[USBDEV_EPS * 2] __attribute__((aligned(2048)));
Queue queues[USBDEV_EPS][2];  // [ep][0 out, 1 in]; endpoint 0 is not queued
Td td_ep0_data __attribute__((aligned(32)));
Td td_ep0_status __attribute__((aligned(32)));
uint8_t ep0_buf[USBDEV_CONTROL_MAX] __attribute__((aligned(32)));
uint8_t ep0_desc[USBDEV_CONTROL_MAX] __attribute__((aligned(32)));

usbdev_config_t const *cfg;
volatile bool configured_ = false;
bool any_iso = false;
uint8_t setup_now[8];
bool data_out_pending = false;  // waiting for the OUT data stage of setup_now
uint8_t alts[32];

uint32_t bit_of(uint8_t ep, bool in) { return in ? 1u << (16 + ep) : 1u << ep; }
Qh &qh_of(uint8_t ep, bool in) { return qh[ep * 2 + (in ? 1 : 0)]; }
uint16_t le16(uint8_t const *p) { return (uint16_t)(p[0] | (p[1] << 8)); }

void fill_td(Td &t, void const *data, uint16_t len, bool ioc) {
  t.next = TERMINATE;
  t.status = ((uint32_t)len << 16) | (ioc ? TD_IOC : 0) | TD_ACTIVE;
  uint32_t const addr = (uint32_t)data;
  t.pointer[0] = addr;
  for (int i = 1; i < 5; i++) t.pointer[i] = (addr & ~0xFFFu) + 0x1000u * (uint32_t)i;
  t.len = len;
}

void prime(uint8_t ep, bool in, Td &first) {
  Qh &q = qh_of(ep, in);
  q.next = (uint32_t)&first;
  q.status &= ~(TD_ACTIVE | 0x40u);
  asm volatile("dsb");
  USB1_ENDPTPRIME |= bit_of(ep, in);
}

// ---- endpoint 0

void ep0_send(void const *data, uint16_t len) {
  uint16_t const asked = le16(setup_now + 6);
  if (len > asked) len = asked;
  if (data != ep0_buf && len > 0) memcpy(ep0_buf, data, len);
  fill_td(td_ep0_data, ep0_buf, len, false);
  prime(0, true, td_ep0_data);
  fill_td(td_ep0_status, nullptr, 0, true);  // the host's zero-length OUT
  prime(0, false, td_ep0_status);
}

void ep0_status_in() {
  fill_td(td_ep0_status, nullptr, 0, true);
  prime(0, true, td_ep0_status);
}

void ep0_stall() { USB1_ENDPTCTRL0 = (USB1_ENDPTCTRL0 | USB_ENDPTCTRL_TXS | USB_ENDPTCTRL_RXS); }

// Walks the configuration: calls `fn` for each endpoint descriptor with its interface.
template <typename F>
void each_endpoint(F fn) {
  uint8_t itf = 0;
  for (uint16_t at = 0; at + 2 <= cfg->config_len && cfg->config[at] >= 2;) {
    uint8_t const *p = cfg->config + at;
    if (p[1] == 4 && p[0] >= 9) itf = p[2];
    if (p[1] == 5 && p[0] >= 7) fn(itf, p);
    at += p[0];
  }
}

void endpoint_control(uint8_t ep, uint32_t value) {
  volatile uint32_t *ctrl = &USB1_ENDPTCTRL0 + ep;
  *ctrl = value;
}

void configure_endpoints() {
  memset(queues, 0, sizeof(queues));
  any_iso = false;
  each_endpoint([](uint8_t, uint8_t const *p) {
    uint8_t const ep = p[2] & 0x0F;
    bool const in = (p[2] & 0x80) != 0;
    if (ep == 0 || ep >= USBDEV_EPS) return;
    Queue &q = queues[ep][in ? 1 : 0];
    if (q.type) return;  // the same endpoint in another alternate setting
    q.type = p[3] & 3;
    uint16_t const wmax = le16(p + 4);
    q.max_packet = wmax & 0x7FF;
    uint32_t config = ((uint32_t)q.max_packet << 16) | (1u << 29);  // no automatic zero-length
    if (q.type == 1) {
      config |= (((wmax >> 11) & 3u) + 1u) << 30;  // transactions per microframe
      any_iso = true;
    }
    qh_of(ep, in).config = config;
  });
  for (uint8_t ep = 1; ep < USBDEV_EPS; ep++) {
    uint32_t ctrl = 0;
    uint8_t const rx = queues[ep][0].type, tx = queues[ep][1].type;
    // An unused direction of a used endpoint must not stay a control type.
    ctrl |= USB_ENDPTCTRL_RXT(rx ? rx : 2) | (rx ? USB_ENDPTCTRL_RXE | USB_ENDPTCTRL_RXR : 0);
    ctrl |= USB_ENDPTCTRL_TXT(tx ? tx : 2) | (tx ? USB_ENDPTCTRL_TXE | USB_ENDPTCTRL_TXR : 0);
    endpoint_control(ep, (rx || tx) ? ctrl : 0);
  }
  // Every OUT endpoint always has its whole queue ready to receive.
  for (uint8_t ep = 1; ep < USBDEV_EPS; ep++) {
    Queue &q = queues[ep][0];
    if (!q.type) continue;
    uint16_t const len = q.type == 1 && q.max_packet < USBDEV_EP_BUF ? q.max_packet : USBDEV_EP_BUF;
    for (int i = 0; i < USBDEV_QUEUE; i++) {
      fill_td(q.td[i], q.buf[i], len, true);
      q.td[i].next = (uint32_t)&q.td[(i + 1) % USBDEV_QUEUE];
    }
    q.td[USBDEV_QUEUE - 1].next = TERMINATE;
    q.head = 0;
    q.count = USBDEV_QUEUE;
    prime(ep, false, q.td[0]);
  }
  if (any_iso) {
    USB1_USBSTS = USB_USBSTS_SRI;
    USB1_USBINTR |= USB_USBINTR_SRE;
  }
}

uint16_t string_descriptor(uint8_t index, uint8_t *out) {
  if (index == 0) {
    static uint8_t const english[4] = {4, 3, 0x09, 0x04};
    memcpy(out, english, 4);
    return 4;
  }
  char const *s = cfg->string ? cfg->string(index) : nullptr;
  if (s == nullptr) return 0;
  uint16_t n = 0;
  while (s[n] && n < 126) {
    out[2 + 2 * n] = (uint8_t)s[n];
    out[3 + 2 * n] = 0;
    n++;
  }
  out[0] = (uint8_t)(2 + 2 * n);
  out[1] = 3;
  return out[0];
}

bool get_descriptor(uint8_t const *s) {
  uint8_t const type = s[3], index = s[2];
  uint16_t len = 0;
  uint8_t const *src = nullptr;
  if (type == 1) {
    src = cfg->device;
    len = 18;
  } else if (type == 2) {
    src = cfg->config;
    len = cfg->config_len;
  } else if (type == 3) {
    len = string_descriptor(index, ep0_desc);
    src = ep0_desc;
  } else if (type == 6) {  // device qualifier: the same device at the other speed
    uint8_t const q[10] = {10, 6, cfg->device[2], cfg->device[3], cfg->device[4], cfg->device[5],
                           cfg->device[6], cfg->device[7], 1, 0};
    memcpy(ep0_desc, q, 10);
    src = ep0_desc;
    len = 10;
  } else if (type == 0x22 && cfg->hid_report) {
    src = cfg->hid_report(s[4], &len);
  }
  if (src == nullptr || len == 0 || len > USBDEV_CONTROL_MAX) return false;
  if (src != ep0_desc) memcpy(ep0_desc, src, len);
  ep0_send(ep0_desc, len);
  return true;
}

bool standard_request(uint8_t const *s) {
  uint8_t const type = s[0], req = s[1];
  uint16_t const value = le16(s + 2), index = le16(s + 4);
  switch (req | (type << 8)) {
    case 0x0005:  // SET_ADDRESS
      USB1_DEVICEADDR = USB_DEVICEADDR_USBADR(value) | USB_DEVICEADDR_USBADRA;
      ep0_status_in();
      return true;
    case 0x0009:  // SET_CONFIGURATION
      configure_endpoints();
      configured_ = value != 0;
      ep0_status_in();
      if (cfg->configured) cfg->configured(configured_);
      return true;
    case 0x8008: {  // GET_CONFIGURATION
      uint8_t const c = configured_ ? 1 : 0;
      ep0_send(&c, 1);
      return true;
    }
    case 0x8006:  // GET_DESCRIPTOR
    case 0x8106:
      return get_descriptor(s);
    case 0x8000:  // GET_STATUS
    case 0x8100:
    case 0x8200: {
      uint8_t const z[2] = {0, 0};
      ep0_send(z, 2);
      return true;
    }
    case 0x0101:  // CLEAR_FEATURE (interface)
    case 0x0201:  // CLEAR_FEATURE (endpoint halt): the data toggle starts over
    case 0x0203:  // SET_FEATURE (endpoint halt)
      if ((type & 3) == 2) {
        uint8_t const ep = index & 0x0F;
        bool const in = (index & 0x80) != 0;
        if (ep > 0 && ep < USBDEV_EPS) {
          volatile uint32_t *ctrl = &USB1_ENDPTCTRL0 + ep;
          if (req == 1) *ctrl |= in ? USB_ENDPTCTRL_TXR : USB_ENDPTCTRL_RXR;
        }
      }
      ep0_status_in();
      return true;
    case 0x010B:  // SET_INTERFACE
      if (index < sizeof(alts)) alts[index] = (uint8_t)value;
      ep0_status_in();
      if (cfg->interface) cfg->interface((uint8_t)index, (uint8_t)value);
      return true;
    case 0x810A: {  // GET_INTERFACE
      uint8_t const a = index < sizeof(alts) ? alts[index] : 0;
      ep0_send(&a, 1);
      return true;
    }
    default:
      return false;
  }
}

void class_request(uint8_t const *s, uint8_t const *data) {
  int const r = cfg->request ? cfg->request(s, data) : USBDEV_STALL;
  if (r == USBDEV_STALL) ep0_stall();
}

void on_setup(uint8_t const *s) {
  memcpy(setup_now, s, 8);
  data_out_pending = false;
  if ((s[0] & 0x60) == 0) {
    if (!standard_request(s)) ep0_stall();
    return;
  }
  uint16_t const len = le16(s + 6);
  if ((s[0] & 0x80) == 0 && len > 0) {
    if (len > USBDEV_CONTROL_MAX) {
      ep0_stall();
      return;
    }
    data_out_pending = true;  // the request is handled once its data is in
    fill_td(td_ep0_data, ep0_buf, len, true);
    prime(0, false, td_ep0_data);
    return;
  }
  class_request(s, nullptr);
}

// ---- queues

void complete(uint8_t ep, bool in) {
  Queue &q = queues[ep][in ? 1 : 0];
  while (q.count > 0) {
    Td &t = q.td[q.head];
    uint32_t const status = t.status;
    if (status & TD_ACTIVE) break;
    uint8_t const slot = q.head;
    q.head = (uint8_t)((q.head + 1) % USBDEV_QUEUE);
    q.count--;
    if (in) continue;
    uint16_t const left = (status >> 16) & 0x7FFF;
    uint16_t const got = (status & TD_ERRORS) ? 0 : (uint16_t)(t.len - left);
    if (cfg->received && got > 0) cfg->received(ep, q.buf[slot], got);
    // Ready to receive again, at the end of the queue.
    uint16_t const len = t.len;
    fill_td(t, q.buf[slot], len, true);
    // The receive ring keeps its order: the slot just freed becomes the queue's end.
    Td &last = q.td[(slot + USBDEV_QUEUE - 1) % USBDEV_QUEUE];
    bool const others = q.count > 0;
    q.count++;
    if (others) {
      last.next = (uint32_t)&t;
      uint32_t const bit = bit_of(ep, false);
      if (USB1_ENDPTPRIME & bit) continue;
      uint32_t stat;
      do {
        USB1_USBCMD |= USB_USBCMD_ATDTW;
        stat = USB1_ENDPTSTATUS;
      } while (!(USB1_USBCMD & USB_USBCMD_ATDTW));
      USB1_USBCMD &= ~USB_USBCMD_ATDTW;
      if (stat & bit) continue;
    }
    prime(ep, false, t);
  }
}

void isr() {
  uint32_t const status = USB1_USBSTS;
  USB1_USBSTS = status;
  if (status & USB_USBSTS_UI) {
    for (uint32_t setup; (setup = USB1_ENDPTSETUPSTAT) != 0;) {
      USB1_ENDPTSETUPSTAT = setup;
      uint32_t w0, w1;
      do {
        USB1_USBCMD |= USB_USBCMD_SUTW;
        w0 = qh[0].setup0;
        w1 = qh[0].setup1;
      } while (!(USB1_USBCMD & USB_USBCMD_SUTW));
      USB1_USBCMD &= ~USB_USBCMD_SUTW;
      USB1_ENDPTFLUSH = bit_of(0, true) | bit_of(0, false);
      while (USB1_ENDPTFLUSH & (bit_of(0, true) | bit_of(0, false))) {
      }
      uint8_t s[8];
      memcpy(s, &w0, 4);
      memcpy(s + 4, &w1, 4);
      on_setup(s);
    }
    uint32_t const done = USB1_ENDPTCOMPLETE;
    USB1_ENDPTCOMPLETE = done;
    if ((done & bit_of(0, false)) && data_out_pending && !(td_ep0_data.status & TD_ACTIVE)) {
      data_out_pending = false;
      class_request(setup_now, ep0_buf);
    }
    for (uint8_t ep = 1; ep < USBDEV_EPS; ep++) {
      if (done & bit_of(ep, false)) complete(ep, false);
      if (done & bit_of(ep, true)) complete(ep, true);
    }
  }
  if (status & USB_USBSTS_URI) {  // bus reset
    USB1_ENDPTSETUPSTAT = USB1_ENDPTSETUPSTAT;
    USB1_ENDPTCOMPLETE = USB1_ENDPTCOMPLETE;
    while (USB1_ENDPTPRIME != 0) {
    }
    USB1_ENDPTFLUSH = 0xFFFFFFFF;
    bool const was = configured_;
    configured_ = false;
    memset(alts, 0, sizeof(alts));
    USB1_USBINTR &= ~USB_USBINTR_SRE;
    if (was && cfg->configured) cfg->configured(false);
  }
  if ((status & USB_USBSTS_SRI) && any_iso && configured_ && cfg->microframe) {
    cfg->microframe((uint16_t)(USB1_FRINDEX & 0x3FFF));
  }
}

}  // namespace

void usbdev_start(usbdev_config_t const *config) {
  cfg = config;
  configured_ = false;
  PMU_REG_3P0 = PMU_REG_3P0_OUTPUT_TRG(0x0F) | PMU_REG_3P0_BO_OFFSET(6) | PMU_REG_3P0_ENABLE_LINREG;
  CCM_CCGR6 |= CCM_CCGR6_USBOH3(CCM_CCGR_ON);
  USB1_BURSTSIZE = 0x0404;
  // A controller left running (by the loader, or by usbdev_stop) starts from a reset.
  USBPHY1_CTRL_SET = USBPHY_CTRL_SFTRST;
  USB1_USBCMD |= USB_USBCMD_RST;
  while (USB1_USBCMD & USB_USBCMD_RST) {
  }
  NVIC_CLEAR_PENDING(IRQ_USB1);
  USBPHY1_CTRL_CLR = USBPHY_CTRL_SFTRST;
  delay(25);
  USBPHY1_CTRL_CLR = USBPHY_CTRL_CLKGATE;
  USBPHY1_PWD = 0;
  USB1_USBMODE = USB_USBMODE_CM(2) | USB_USBMODE_SLOM;
  memset(qh, 0, sizeof(qh));
  memset(alts, 0, sizeof(alts));
  qh[0].config = (64u << 16) | (1u << 15);  // control out: interrupt on setup
  qh[1].config = (64u << 16);
  USB1_ENDPOINTLISTADDR = (uint32_t)qh;
  USB1_USBINTR = USB_USBINTR_UE | USB_USBINTR_UEE | USB_USBINTR_URE | USB_USBINTR_SLE;
  attachInterruptVector(IRQ_USB1, isr);
  NVIC_SET_PRIORITY(IRQ_USB1, 64);
  NVIC_ENABLE_IRQ(IRQ_USB1);
  USB1_USBCMD = USB_USBCMD_RS;  // run, interrupts at once (no threshold)
}

void usbdev_stop(void) {
  NVIC_DISABLE_IRQ(IRQ_USB1);
  USB1_USBCMD &= ~USB_USBCMD_RS;  // the host sees the device unplugged
  bool const was = configured_;
  configured_ = false;
  if (was && cfg && cfg->configured) cfg->configured(false);
}

bool usbdev_configured(void) { return configured_; }
bool usbdev_suspended(void) { return (USB1_PORTSC1 & USB_PORTSC1_SUSP) != 0; }
bool usbdev_high_speed(void) { return (USB1_PORTSC1 & USB_PORTSC1_HSP) != 0; }

bool usbdev_send(uint8_t ep, uint8_t const *data, uint16_t len) {
  if (!configured_ || ep == 0 || ep >= USBDEV_EPS || len > USBDEV_EP_BUF) return false;
  Queue &q = queues[ep][1];
  if (!q.type) return false;
  bool ok = false;
  __disable_irq();
  complete(ep, true);
  if (q.count < USBDEV_QUEUE) {
    uint8_t const slot = (uint8_t)((q.head + q.count) % USBDEV_QUEUE);
    Td &t = q.td[slot];
    memcpy(q.buf[slot], data, len);
    fill_td(t, q.buf[slot], len, true);
    if (q.type == 1) t.status |= 1u << 10;  // isochronous: one transaction in this microframe
    bool const others = q.count > 0;
    q.count++;
    ok = true;
    bool primed = false;
    if (others) {
      q.td[(slot + USBDEV_QUEUE - 1) % USBDEV_QUEUE].next = (uint32_t)&t;
      uint32_t const bit = bit_of(ep, true);
      if (USB1_ENDPTPRIME & bit) {
        primed = true;
      } else {
        uint32_t stat;
        do {
          USB1_USBCMD |= USB_USBCMD_ATDTW;
          stat = USB1_ENDPTSTATUS;
        } while (!(USB1_USBCMD & USB_USBCMD_ATDTW));
        USB1_USBCMD &= ~USB_USBCMD_ATDTW;
        primed = (stat & bit) != 0;
      }
    }
    if (!primed) prime(ep, true, t);
  }
  __enable_irq();
  return ok;
}

int usbdev_queued(uint8_t ep) {
  if (ep == 0 || ep >= USBDEV_EPS) return 0;
  __disable_irq();
  complete(ep, true);
  int const n = queues[ep][1].count;
  __enable_irq();
  return n;
}

void usbdev_control_reply(uint8_t const *data, uint16_t len) {
  __disable_irq();
  if (setup_now[0] & 0x80) {
    ep0_send(data, len);
  } else {
    ep0_status_in();
  }
  __enable_irq();
}

void usbdev_control_stall(void) {
  __disable_irq();
  ep0_stall();
  __enable_irq();
}
