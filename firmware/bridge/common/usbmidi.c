#include "usbmidi.h"

enum {
  CIN_SYSEX_START = 0x4,  // SysEx starts or continues, 3 bytes
  CIN_SYSEX_END_1 = 0x5,  // SysEx ends with 1 byte (or a single-byte system common message)
  CIN_SYSEX_END_2 = 0x6,
  CIN_SYSEX_END_3 = 0x7,
};

size_t usbmidi_sysex_packet(uint8_t cable, uint8_t const *bytes, size_t len, size_t at,
                            uint8_t packet[4]) {
  if (at >= len) return 0;
  size_t const rest = len - at;
  size_t const n = rest < 3 ? rest : 3;
  uint8_t cin = CIN_SYSEX_START;
  if (rest <= 3) cin = (uint8_t)(CIN_SYSEX_END_1 + n - 1);
  packet[0] = (uint8_t)((cable << 4) | cin);
  for (size_t i = 0; i < 3; i++) packet[1 + i] = i < n ? bytes[at + i] : 0;
  return n;
}

size_t usbmidi_packet_bytes(uint8_t const packet[4], uint8_t out[3]) {
  static uint8_t const sizes[16] = {0, 0, 2, 3, 3, 1, 2, 3, 3, 3, 3, 3, 2, 2, 3, 1};
  out[0] = packet[1];  // all three copied; the count says how many mean something
  out[1] = packet[2];
  out[2] = packet[3];
  return sizes[packet[0] & 0x0F];
}
