#ifndef EVENTS_H_
#define EVENTS_H_

// From USBHost_t36's interrupt to the loop: input transfers, stopped streams and detached devices.
// One producer (the USB host interrupt), one consumer (the loop).

#include <stdbool.h>
#include <stdint.h>

enum { EV_INPUT = 1, EV_STOPPED = 2, EV_DETACHED = 3 };

#define EVENT_DATA_MAX 1024

typedef struct {
  uint8_t kind;
  uint8_t dev;
  uint8_t ep;
  uint16_t len;
  uint32_t time_us;
  uint8_t data[EVENT_DATA_MAX];
} event_t;

// Interrupt side: false (and counted) when the queue is full.
bool events_push(uint8_t kind, uint8_t dev, uint8_t ep, uint8_t const *data, uint16_t len, uint32_t time_us);
// Loop side: the oldest event, or NULL; release it once handled.
event_t const *events_peek(void);
void events_release(void);
uint32_t events_take_dropped(void);

#endif
