#ifndef USBMIDI_H_
#define USBMIDI_H_

// USB-MIDI 1.0 event packets (4 bytes: cable and code index, then up to 3 MIDI bytes).

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

// The packet that carries `bytes[at ..]` of a whole SysEx (F0 .. F7) on `cable`.
// Returns how many bytes it took (1-3); 0 when `at` is already at the end.
size_t usbmidi_sysex_packet(uint8_t cable, uint8_t const *bytes, size_t len, size_t at,
                            uint8_t packet[4]);

// Packets a whole SysEx of `len` bytes takes.
static inline size_t usbmidi_sysex_packets(size_t len) { return (len + 2) / 3; }

// The MIDI bytes a packet carries, in `out`; returns how many (0-3).
size_t usbmidi_packet_bytes(uint8_t const packet[4], uint8_t out[3]);

static inline uint8_t usbmidi_cable(uint8_t const packet[4]) { return packet[0] >> 4; }

#ifdef __cplusplus
}
#endif

#endif
