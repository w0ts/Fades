#ifndef PACKET_RING_H_
#define PACKET_RING_H_

// Single-producer, single-consumer ring of 4-byte USB-MIDI packets between the two sides of the
// box (the USB host side and the USB device side). Never blocks: a full ring refuses.

#include <stdbool.h>
#include <stdint.h>
#include <string.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct {
  uint32_t *slots;
  uint32_t size;  // a power of two
  uint32_t head;  // written by the producer only
  uint32_t tail;  // written by the consumer only
} packet_ring_t;

static inline void packet_ring_init(packet_ring_t *r, uint32_t *slots, uint32_t size) {
  r->slots = slots;
  r->size = size;
  r->head = 0;
  r->tail = 0;
}

static inline uint32_t packet_ring_free(packet_ring_t const *r) {
  uint32_t const head = __atomic_load_n(&r->head, __ATOMIC_RELAXED);
  uint32_t const tail = __atomic_load_n(&r->tail, __ATOMIC_ACQUIRE);
  return r->size - (head - tail);
}

static inline bool packet_ring_push(packet_ring_t *r, uint8_t const packet[4]) {
  if (packet_ring_free(r) == 0) return false;
  uint32_t const head = r->head;
  uint32_t word;
  memcpy(&word, packet, 4);
  r->slots[head & (r->size - 1)] = word;
  __atomic_store_n(&r->head, head + 1, __ATOMIC_RELEASE);
  return true;
}

static inline bool packet_ring_peek(packet_ring_t const *r, uint8_t packet[4]) {
  uint32_t const tail = r->tail;
  if (__atomic_load_n(&r->head, __ATOMIC_ACQUIRE) == tail) return false;
  uint32_t const word = r->slots[tail & (r->size - 1)];
  memcpy(packet, &word, 4);
  return true;
}

static inline void packet_ring_drop(packet_ring_t *r) {
  __atomic_store_n(&r->tail, r->tail + 1, __ATOMIC_RELEASE);
}

static inline bool packet_ring_pop(packet_ring_t *r, uint8_t packet[4]) {
  if (!packet_ring_peek(r, packet)) return false;
  packet_ring_drop(r);
  return true;
}

#ifdef __cplusplus
}
#endif

#endif
