#ifndef PHONE_H_
#define PHONE_H_

// The box's side towards the phone or computer, on our USB device code (usbdev.h): the MIDI
// cables, the request to restart into the loader, and the descriptors to present.

#include <stddef.h>
#include <stdint.h>

#include "box.h"

// What the box presents: `audio` the copied audio function (may be empty), `names` the MIDI
// cables after the tunnel. When it differs from what the phone sees, the phone sees the box
// unplugged, then back with the new descriptors (phone_poll). Call it every loop.
void phone_present(uint8_t const *audio, size_t audio_len, uint8_t audio_itfs,
                   char const names[][BOX_CABLE_NAME], size_t cables);
bool phone_connected(void);

// MIDI packets (4 bytes, cable in the high nibble of the first) to the phone: gathered into one
// transfer, sent by phone_poll. Room is in packets.
size_t phone_midi_room(void);
void phone_midi_write(uint8_t const packet[4]);
// The next packet from the phone, or false.
bool phone_midi_read(uint8_t packet[4]);

// Sends what was gathered, restarts into the loader when asked. Call it every loop.
void phone_poll(void);

#endif
