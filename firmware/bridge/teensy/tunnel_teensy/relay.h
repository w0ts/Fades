#ifndef RELAY_H_
#define RELAY_H_

// The controller's sound card through the box: the box presents a copy of the controller's audio
// function (common/audio.h) and relays between the two USB ports:
// - the phone's class requests go to the controller, their answers come back;
// - a stream the phone opens is opened on the controller;
// - recording: the controller's packets go into a FIFO the phone side empties a packet per
//   microframe, its size following the controller's rate and the FIFO's level;
// - playback: the phone's packets go into a FIFO the controller side empties at the rate the
//   controller asks for (its feedback), and the box's own feedback to the phone keeps that FIFO at
//   its level.
// One sound card at a time: the first high-speed device that has one.

#include <stddef.h>
#include <stdint.h>

#include "box.h"

class TunnelDriver;

// Loop side.
void relay_attach(TunnelDriver *driver, box_device_t const *device);
void relay_gone(uint8_t address);
void relay_poll(void);
void relay_log(void);
// The audio function the box presents (NULL and 0 when none).
uint8_t const *relay_audio(size_t *len, uint8_t *itfs);
// The end of a control request relay_poll started on the controller.
void relay_control_done(bool ok, uint8_t const *data, uint16_t len);

// The phone side, from the USB interrupt.
int relay_request(uint8_t const setup[8], uint8_t const *data);
void relay_interface(uint8_t itf, uint8_t alt);
void relay_received(uint8_t ep, uint8_t const *data, uint16_t len);
void relay_microframe(uint16_t frindex);
void relay_phone_reset(void);

#endif
