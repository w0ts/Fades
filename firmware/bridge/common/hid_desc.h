#ifndef HID_DESC_H_
#define HID_DESC_H_

#include <stdbool.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define HID_MAX_REPORTS 32

typedef struct {
  uint8_t id;            // 0 when the descriptor uses no report ids
  uint32_t in_bits;      // payload bits, without the id byte
  uint32_t out_bits;
  uint32_t feature_bits;
} hid_report_size_t;

typedef struct {
  bool uses_ids;
  uint8_t count;
  hid_report_size_t reports[HID_MAX_REPORTS];
} hid_report_sizes_t;

// Walks a report descriptor and sums Input/Output/Feature bits per report id.
// Returns false on a malformed descriptor (the sizes found so far are kept).
bool hid_desc_sizes(uint8_t const *desc, uint16_t len, hid_report_sizes_t *out);

// Bytes on the wire for one report, id byte included when ids are used.
uint16_t hid_wire_bytes(hid_report_sizes_t const *s, uint32_t bits);

#ifdef __cplusplus
}
#endif

#endif
