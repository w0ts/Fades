// Checks the shared vectors file against the C codec.

#include <stdlib.h>
#include <string.h>

#include "test_util.h"
#include "tunnel_codec.h"

#define FIELD_MAX 16384
#define FIELDS_MAX 16

static uint8_t bufs[FIELDS_MAX][FIELD_MAX];
static long lens[FIELDS_MAX];

void hex_print(uint8_t const *data, size_t len) {
  if (len == 0) printf("-");
  for (size_t i = 0; i < len; i++) printf("%02x", data[i]);
}

static int nibble(char c) {
  if (c >= '0' && c <= '9') return c - '0';
  if (c >= 'a' && c <= 'f') return c - 'a' + 10;
  if (c >= 'A' && c <= 'F') return c - 'A' + 10;
  return -1;
}

long hex_parse(char const *text, uint8_t *out, size_t cap) {
  if (strcmp(text, "-") == 0) return 0;
  size_t const n = strlen(text);
  if (n % 2 || n / 2 > cap) return -1;
  for (size_t i = 0; i < n / 2; i++) {
    int const hi = nibble(text[2 * i]), lo = nibble(text[2 * i + 1]);
    if (hi < 0 || lo < 0) return -1;
    out[i] = (uint8_t)(hi << 4 | lo);
  }
  return (long)(n / 2);
}

static bool same(uint8_t const *a, size_t alen, uint8_t const *b, size_t blen) {
  return alen == blen && (alen == 0 || memcmp(a, b, alen) == 0);
}

static void check_pack(void) {
  static uint8_t out[FIELD_MAX];
  size_t const n = tunnel_pack(bufs[1], (size_t)lens[1], out);
  CHECK(same(out, n, bufs[2], (size_t)lens[2]));
  int const m = tunnel_unpack(bufs[2], (size_t)lens[2], out);
  CHECK(m >= 0 && same(out, (size_t)m, bufs[1], (size_t)lens[1]));
}

static void check_frame(char **f) {
  static uint8_t out[FIELD_MAX];
  tunnel_header_t const h = {(uint8_t)strtoul(f[1], NULL, 16), (uint8_t)strtoul(f[2], NULL, 16),
                             (uint8_t)strtoul(f[3], NULL, 16), (uint8_t)strtoul(f[4], NULL, 16)};
  size_t const n = tunnel_frame(h, bufs[5], (size_t)lens[5], out);
  CHECK(same(out, n, bufs[6], (size_t)lens[6]));
  tunnel_header_t back;
  int const m = tunnel_parse(bufs[6], (size_t)lens[6], &back, out);
  CHECK(m >= 0 && same(out, (size_t)m, bufs[5], (size_t)lens[5]));
  CHECK(back.kind == h.kind && back.device == h.device && back.part == h.part && back.flags == h.flags);
}

static void check_chunks(char **f, int count) {
  static uint8_t out[FIELD_MAX], joined[FIELD_MAX], payload[FIELD_MAX];
  tunnel_chunker_t c;
  size_t const frame_max = strtoul(f[3], NULL, 10);
  tunnel_chunker_init(&c, (uint8_t)strtoul(f[1], NULL, 16), (uint8_t)strtoul(f[2], NULL, 16),
                      bufs[4], (size_t)lens[4], frame_max);
  tunnel_joiner_t j;
  tunnel_joiner_init(&j, joined, sizeof(joined));
  int i = 5;
  tunnel_join_t last = TJ_IGNORED;
  for (size_t n; (n = tunnel_chunker_next(&c, out)) != 0; i++) {
    CHECK(i < count && same(out, n, bufs[i], (size_t)lens[i]));
    tunnel_header_t h;
    int const m = tunnel_parse(out, n, &h, payload);
    CHECK(m >= 0);
    last = tunnel_joiner_push(&j, h, payload, (size_t)m);
  }
  CHECK(i == count);
  CHECK(tunnel_message_frames((size_t)lens[4], frame_max) == (size_t)(count - 5));
  CHECK(last == TJ_DONE && same(joined, j.len, bufs[4], (size_t)lens[4]));
}

static void check_line(char *line) {
  char *f[FIELDS_MAX];
  int count = 0;
  for (char *t = strtok(line, " \t\r\n"); t && count < FIELDS_MAX; t = strtok(NULL, " \t\r\n")) {
    f[count] = t;
    lens[count] = hex_parse(t, bufs[count], FIELD_MAX);
    count++;
  }
  if (count == 0 || f[0][0] == '#') return;
  static uint8_t out[FIELD_MAX];
  tunnel_header_t h;
  if (strcmp(f[0], "pack") == 0 && count == 3) check_pack();
  else if (strcmp(f[0], "frame") == 0 && count == 7) check_frame(f);
  else if (strcmp(f[0], "chunks") == 0 && count >= 6) check_chunks(f, count);
  else if (strcmp(f[0], "bad") == 0 && count == 2) CHECK(tunnel_parse(bufs[1], (size_t)lens[1], &h, out) < 0);
  else if (strcmp(f[0], "unpack_bad") == 0 && count == 2) CHECK(tunnel_unpack(bufs[1], (size_t)lens[1], out) < 0);
  else {
    printf("FAIL unknown vector line: %s\n", f[0]);
    g_failures++;
  }
}

void check_vectors_file(char const *path) {
  FILE *file = fopen(path, "r");
  if (file == NULL) {
    printf("FAIL cannot open %s\n", path);
    g_failures++;
    return;
  }
  static char line[FIELD_MAX * 2 * 4];
  int n = 0;
  while (fgets(line, sizeof(line), file)) {
    check_line(line);
    n++;
  }
  fclose(file);
  printf("vectors: %d lines from %s\n", n, path);
}
