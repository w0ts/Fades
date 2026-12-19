#ifndef TEST_UTIL_H_
#define TEST_UTIL_H_

#include <stddef.h>
#include <stdint.h>
#include <stdio.h>

extern int g_failures;

#define CHECK(cond)                                                    \
  do {                                                                 \
    if (!(cond)) {                                                     \
      printf("FAIL %s:%d: %s\n", __FILE__, __LINE__, #cond);           \
      g_failures++;                                                    \
    }                                                                  \
  } while (0)

void hex_print(uint8_t const *data, size_t len);
// Parses hex ("-" for none) into out; returns the length, or -1.
long hex_parse(char const *text, uint8_t *out, size_t cap);

void check_vectors_file(char const *path);
void test_codec(void);
void test_usbmidi(void);
void test_walk(void);
void test_box(void);
void test_usbdesc(void);
void test_audio(void);

#endif
