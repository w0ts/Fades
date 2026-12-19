#include "events.h"

#include <Arduino.h>

#include <string.h>

#define EVENTS 32  // a power of two

static event_t queue[EVENTS];
static volatile uint32_t head;  // written by the interrupt
static volatile uint32_t tail;  // written by the loop
static volatile uint32_t dropped;

bool events_push(uint8_t kind, uint8_t dev, uint8_t ep, uint8_t const *data, uint16_t len, uint32_t time_us) {
  uint32_t const h = head;
  if (h - tail >= EVENTS) {
    dropped = dropped + 1;
    return false;
  }
  event_t *e = &queue[h & (EVENTS - 1)];
  if (len > EVENT_DATA_MAX) len = EVENT_DATA_MAX;
  e->kind = kind;
  e->dev = dev;
  e->ep = ep;
  e->len = len;
  e->time_us = time_us;
  if (len) memcpy(e->data, data, len);
  __atomic_store_n(&head, h + 1, __ATOMIC_RELEASE);
  return true;
}

event_t const *events_peek(void) {
  uint32_t const t = tail;
  if (__atomic_load_n(&head, __ATOMIC_ACQUIRE) == t) return NULL;
  return &queue[t & (EVENTS - 1)];
}

void events_release(void) { __atomic_store_n(&tail, tail + 1, __ATOMIC_RELEASE); }

uint32_t events_take_dropped(void) {
  __disable_irq();
  uint32_t const n = dropped;
  dropped = 0;
  __enable_irq();
  return n;
}
