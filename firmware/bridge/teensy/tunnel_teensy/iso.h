#ifndef ISO_H_
#define ISO_H_

// Isochronous transfers on the USB host port, for the audio of a high-speed device (the USB
// host library has none). Each stream owns one transfer descriptor per frame of the 32-frame
// schedule, linked for good ahead of the library's queue heads. Every frame the periodic
// interrupt collects the frame just done and arms the one ISO_LEAD frames ahead: an IN packet
// reaches its callback at most a frame after it arrived, an OUT packet is asked for ISO_LEAD
// frames before it goes.
//
// The callbacks run in the USB interrupt: they copy and return, nothing more.

#include <stdbool.h>
#include <stdint.h>

#define ISO_STREAMS 4
#define ISO_FRAMES 32  // the library's periodic schedule
#define ISO_LEAD 2     // frames armed ahead of the one the controller runs

// One packet came in (len may be 0); `frame` counts frames since the stream started.
typedef void (*iso_in_fn)(void *ctx, uint8_t const *data, uint16_t len, uint32_t frame);
// Fills one packet to send, at most `max` bytes; returns its length.
typedef uint16_t (*iso_out_fn)(void *ctx, uint8_t *data, uint16_t max, uint32_t frame);

typedef struct {
  uint32_t packets, bytes, empty;
  uint32_t errors;   // transaction, babble or buffer errors
  uint32_t missed;   // frames the interrupt came too late to arm
} iso_stats_t;

// Starts a stream on a high-speed device's isochronous endpoint (`ep` with its direction bit,
// `max_packet` as in the endpoint descriptor, `interval` its bInterval). Returns its number, or
// -1 when no stream or buffer is free or the endpoint is not one this code can run.
int iso_start(uint8_t address, uint8_t ep, uint16_t max_packet, uint8_t interval, iso_in_fn in,
              iso_out_fn out, void *ctx);
// Stops a stream; its callbacks are not called again once this returns.
void iso_stop(int stream);
// Stops every stream of a device (it went away).
void iso_stop_device(uint8_t address);
// The stream's counters so far (a copy).
iso_stats_t iso_stats(int stream);

#endif
