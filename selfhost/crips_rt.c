#include <stdint.h>
#include <stddef.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdbool.h>
#include <errno.h>
#include <pthread.h>

typedef struct {
    void* (*fn)(void*);
    void* arg;
    void* result;
} crips_thread_start;

static void* crips_thread_entry(void* p) {
    crips_thread_start* s = (crips_thread_start*)p;
    s->result = s->fn(s->arg);
    return NULL;
}

typedef struct { const char* p; size_t len; } crips_str;
typedef struct { uint8_t* p; size_t len; } crips_bytes;
typedef struct { int64_t start; int64_t end; } crips_range;

static crips_bytes crips_read_file(crips_str path, int* ok);
static int crips_write_file(crips_str path, crips_str content);

__attribute__((noreturn, cold, noinline))
static void crips_panic(const char* msg) {
    fprintf(stderr, "panic: %s\n", msg);
    fflush(stderr);
    abort();
}

__attribute__((noreturn, cold, noinline))
static void crips_panic_str(crips_str s) {
    fprintf(stderr, "panic: %.*s\n", (int)s.len, s.p);
    fflush(stderr);
    abort();
}

static crips_str crips_str_lit(const char* p, size_t len) {
    crips_str s = { p, len };
    return s;
}

static crips_str crips_str_empty(void) {
    crips_str s = { "", 0 };
    return s;
}

static crips_str crips_str_concat(crips_str a, crips_str b) {
    char* p = (char*)malloc(a.len + b.len + 1);
    if (!p) crips_panic("out of memory");
    if (a.len) memcpy(p, a.p, a.len);
    if (b.len) memcpy(p + a.len, b.p, b.len);
    p[a.len + b.len] = 0;
    crips_str s = { p, a.len + b.len };
    return s;
}

static crips_str crips_str_concat_many(const crips_str* arr, size_t n) {
    size_t total = 0;
    for (size_t i = 0; i < n; i++) total += arr[i].len;
    char* p = (char*)malloc(total + 1);
    if (!p) crips_panic("out of memory");
    size_t at = 0;
    for (size_t i = 0; i < n; i++) {
        if (arr[i].len) memcpy(p + at, arr[i].p, arr[i].len);
        at += arr[i].len;
    }
    p[total] = 0;
    crips_str s = { p, total };
    return s;
}

static crips_str crips_read_text_panic(crips_str path) {
    int ok = 0;
    crips_bytes b = crips_read_file(path, &ok);
    if (!ok) crips_panic("cannot read file");
    crips_str s = { (const char*)b.p, b.len };
    return s;
}

static int crips_write_text(crips_str path, crips_str content) {
    return crips_write_file(path, content);
}

static int64_t crips_system(crips_str cmd) {
    char* p = (char*)malloc(cmd.len + 1);
    if (!p) crips_panic("out of memory");
    memcpy(p, cmd.p, cmd.len);
    p[cmd.len] = 0;
    int r = system(p);
    free(p);
    return (int64_t)r;
}

static crips_str crips_str_from_cstr(const char* c) {
    crips_str s = { c, strlen(c) };
    return s;
}

static bool crips_str_eq(crips_str a, crips_str b) {
    if (a.len != b.len) return false;
    if (a.len == 0) return true;
    return memcmp(a.p, b.p, a.len) == 0;
}

static int crips_str_cmp(crips_str a, crips_str b) {
    size_t n = a.len < b.len ? a.len : b.len;
    int c = n ? memcmp(a.p, b.p, n) : 0;
    if (c != 0) return c;
    if (a.len < b.len) return -1;
    if (a.len > b.len) return 1;
    return 0;
}

static crips_str crips_i64_to_str(int64_t x) {
    char* p = (char*)malloc(32);
    if (!p) crips_panic("out of memory");
    int n = snprintf(p, 32, "%lld", (long long)x);
    crips_str s = { p, (size_t)n };
    return s;
}

static crips_str crips_u64_to_str(uint64_t x) {
    char* p = (char*)malloc(32);
    if (!p) crips_panic("out of memory");
    int n = snprintf(p, 32, "%llu", (unsigned long long)x);
    crips_str s = { p, (size_t)n };
    return s;
}

static crips_str crips_f64_to_str(double x) {
    char* p = (char*)malloc(64);
    if (!p) crips_panic("out of memory");
    int n = snprintf(p, 64, "%.15g", x);
    crips_str s = { p, (size_t)n };
    return s;
}

static crips_str crips_bool_to_str(bool b) {
    return b ? crips_str_lit("true", 4) : crips_str_lit("false", 5);
}

static crips_str crips_char_to_str(uint32_t c) {
    char* p = (char*)malloc(8);
    if (!p) crips_panic("out of memory");
    size_t n = 0;
    if (c < 0x80) { p[n++] = (char)c; }
    else if (c < 0x800) { p[n++] = (char)(0xC0 | (c >> 6)); p[n++] = (char)(0x80 | (c & 0x3F)); }
    else if (c < 0x10000) { p[n++] = (char)(0xE0 | (c >> 12)); p[n++] = (char)(0x80 | ((c >> 6) & 0x3F)); p[n++] = (char)(0x80 | (c & 0x3F)); }
    else { p[n++] = (char)(0xF0 | (c >> 18)); p[n++] = (char)(0x80 | ((c >> 12) & 0x3F)); p[n++] = (char)(0x80 | ((c >> 6) & 0x3F)); p[n++] = (char)(0x80 | (c & 0x3F)); }
    p[n] = 0;
    crips_str s = { p, n };
    return s;
}

static void crips_print_str(crips_str s) {
    if (s.len) fwrite(s.p, 1, s.len, stdout);
    fflush(stdout);
}

static void crips_println_str(crips_str s) {
    if (s.len) fwrite(s.p, 1, s.len, stdout);
    fputc('\n', stdout);
    fflush(stdout);
}

static void crips_eprintln_str(crips_str s) {
    if (s.len) fwrite(s.p, 1, s.len, stderr);
    fputc('\n', stderr);
    fflush(stderr);
}

static int64_t crips_utf8_count(crips_str s) {
    int64_t n = 0;
    for (size_t i = 0; i < s.len; ) {
        unsigned char c = (unsigned char)s.p[i];
        i += (c < 0x80) ? 1 : (c < 0xE0) ? 2 : (c < 0xF0) ? 3 : 4;
        n++;
    }
    return n;
}

static size_t crips_utf8_offset(crips_str s, int64_t idx) {
    if (idx < 0) crips_panic("text index out of bounds");
    size_t i = 0;
    int64_t n = 0;
    while (i < s.len && n < idx) {
        unsigned char c = (unsigned char)s.p[i];
        i += (c < 0x80) ? 1 : (c < 0xE0) ? 2 : (c < 0xF0) ? 3 : 4;
        n++;
    }
    if (n != idx || i > s.len) crips_panic("text index out of bounds");
    return i;
}

static crips_str crips_text_slice(crips_str s, int64_t start, int64_t end) {
    if (start < 0 || end < start) crips_panic("text slice out of bounds");
    size_t a = crips_utf8_offset(s, start);
    size_t b = crips_utf8_offset(s, end);
    crips_str r = { s.p + a, b - a };
    return r;
}

static uint32_t crips_text_at(crips_str s, int64_t idx) {
    size_t off = crips_utf8_offset(s, idx);
    if (off >= s.len) crips_panic("text index out of bounds");
    unsigned char c = (unsigned char)s.p[off];
    if (c < 0x80) return c;
    if ((c & 0xE0) == 0xC0 && off + 1 < s.len) return ((c & 0x1F) << 6) | ((unsigned char)s.p[off+1] & 0x3F);
    if ((c & 0xF0) == 0xE0 && off + 2 < s.len) return ((c & 0x0F) << 12) | (((unsigned char)s.p[off+1] & 0x3F) << 6) | ((unsigned char)s.p[off+2] & 0x3F);
    if ((c & 0xF8) == 0xF0 && off + 3 < s.len) return ((c & 0x07) << 18) | (((unsigned char)s.p[off+1] & 0x3F) << 12) | (((unsigned char)s.p[off+2] & 0x3F) << 6) | ((unsigned char)s.p[off+3] & 0x3F);
    return c;
}

static bool crips_text_contains(crips_str a, crips_str b) {
    if (b.len == 0) return true;
    if (b.len > a.len) return false;
    for (size_t i = 0; i + b.len <= a.len; i++) {
        if (memcmp(a.p + i, b.p, b.len) == 0) return true;
    }
    return false;
}

static bool crips_text_starts(crips_str a, crips_str b) {
    if (b.len > a.len) return false;
    return memcmp(a.p, b.p, b.len) == 0;
}

static bool crips_text_ends(crips_str a, crips_str b) {
    if (b.len > a.len) return false;
    return memcmp(a.p + a.len - b.len, b.p, b.len) == 0;
}

static crips_str crips_text_trim(crips_str a) {
    size_t s = 0, e = a.len;
    while (s < e && (a.p[s] == ' ' || a.p[s] == '\t' || a.p[s] == '\n' || a.p[s] == '\r')) s++;
    while (e > s && (a.p[e-1] == ' ' || a.p[e-1] == '\t' || a.p[e-1] == '\n' || a.p[e-1] == '\r')) e--;
    crips_str r = { a.p + s, e - s };
    return r;
}

/* byte buffers */
static crips_bytes crips_bytes_zeros(int64_t n) {
    if (n < 0) crips_panic("negative bytes length");
    uint8_t* p = (uint8_t*)calloc((size_t)(n > 0 ? n : 1), 1);
    if (!p) crips_panic("out of memory");
    crips_bytes b = { p, (size_t)n };
    return b;
}

static crips_bytes crips_bytes_filled(int64_t n, uint8_t v) {
    if (n < 0) crips_panic("negative bytes length");
    uint8_t* p = (uint8_t*)malloc((size_t)(n > 0 ? n : 1));
    if (!p) crips_panic("out of memory");
    if (n > 0) memset(p, v, (size_t)n);
    crips_bytes b = { p, (size_t)n };
    return b;
}

static crips_bytes crips_bytes_from_lit(const uint8_t* p, size_t len) {
    uint8_t* q = (uint8_t*)malloc(len ? len : 1);
    if (!q) crips_panic("out of memory");
    if (len) memcpy(q, p, len);
    crips_bytes b = { q, len };
    return b;
}

static uint8_t crips_bytes_at(crips_bytes b, int64_t i) {
    if (i < 0 || (size_t)i >= b.len) crips_panic("bytes index out of bounds");
    return b.p[i];
}

static void crips_bytes_set(crips_bytes b, int64_t i, uint8_t v) {
    if (i < 0 || (size_t)i >= b.len) crips_panic("bytes index out of bounds");
    b.p[i] = v;
}

static crips_bytes crips_bytes_clone(crips_bytes b) {
    return crips_bytes_from_lit(b.p, b.len);
}

/* checked integer arithmetic */
static int64_t crips_chk_add_i64(int64_t a, int64_t b) {
    int64_t r;
    if (__builtin_add_overflow(a, b, &r)) crips_panic("integer overflow");
    return r;
}
static int64_t crips_chk_sub_i64(int64_t a, int64_t b) {
    int64_t r;
    if (__builtin_sub_overflow(a, b, &r)) crips_panic("integer overflow");
    return r;
}
static int64_t crips_chk_mul_i64(int64_t a, int64_t b) {
    int64_t r;
    if (__builtin_mul_overflow(a, b, &r)) crips_panic("integer overflow");
    return r;
}
static int64_t crips_chk_div_i64(int64_t a, int64_t b) {
    if (b == 0) crips_panic("integer division by zero");
    if (a == INT64_MIN && b == -1) crips_panic("integer overflow");
    return a / b;
}
static int64_t crips_chk_mod_i64(int64_t a, int64_t b) {
    if (b == 0) crips_panic("integer modulo by zero");
    if (a == INT64_MIN && b == -1) return 0;
    return a % b;
}

static crips_bytes crips_read_file(crips_str path, int* ok) {
    char* p = (char*)malloc(path.len + 1);
    if (!p) crips_panic("out of memory");
    memcpy(p, path.p, path.len);
    p[path.len] = 0;
    FILE* f = fopen(p, "rb");
    free(p);
    if (!f) { *ok = 0; crips_bytes b = { NULL, 0 }; return b; }
    fseek(f, 0, SEEK_END);
    long n = ftell(f);
    fseek(f, 0, SEEK_SET);
    if (n < 0) n = 0;
    uint8_t* buf = (uint8_t*)malloc((size_t)n + 1);
    if (!buf) { fclose(f); *ok = 0; crips_bytes b = { NULL, 0 }; return b; }
    size_t got = fread(buf, 1, (size_t)n, f);
    fclose(f);
    buf[got] = 0;
    *ok = 1;
    crips_bytes b = { buf, got };
    return b;
}

static int crips_write_file(crips_str path, crips_str content) {
    char* p = (char*)malloc(path.len + 1);
    if (!p) crips_panic("out of memory");
    memcpy(p, path.p, path.len);
    p[path.len] = 0;
    FILE* f = fopen(p, "wb");
    free(p);
    if (!f) return 0;
    size_t w = fwrite(content.p, 1, content.len, f);
    fclose(f);
    return w == content.len;
}

static int crips_parse_i64(crips_str s, int64_t* out) {
    crips_str t = crips_text_trim(s);
    char* p = (char*)malloc(t.len + 1);
    if (!p) crips_panic("out of memory");
    memcpy(p, t.p, t.len);
    p[t.len] = 0;
    char* end = NULL;
    errno = 0;
    long long v = strtoll(p, &end, 10);
    int ok = (end && end != p && *end == 0 && errno == 0);
    free(p);
    if (ok) *out = (int64_t)v;
    return ok;
}

static int crips_parse_f64(crips_str s, double* out) {
    crips_str t = crips_text_trim(s);
    char* p = (char*)malloc(t.len + 1);
    if (!p) crips_panic("out of memory");
    memcpy(p, t.p, t.len);
    p[t.len] = 0;
    char* end = NULL;
    errno = 0;
    double v = strtod(p, &end);
    int ok = (end && end != p && *end == 0 && errno == 0);
    free(p);
    if (ok) *out = v;
    return ok;
}

static crips_str* crips_text_split_arr(crips_str s, crips_str sep, size_t* out_n) {
    size_t cap = 8, n = 0;
    crips_str* arr = (crips_str*)malloc(cap * sizeof(crips_str));
    if (!arr) crips_panic("out of memory");
    if (sep.len == 0) {
        size_t i = 0;
        while (i < s.len) {
            unsigned char c = (unsigned char)s.p[i];
            size_t l = (c < 0x80) ? 1 : (c < 0xE0) ? 2 : (c < 0xF0) ? 3 : 4;
            if (i + l > s.len) l = 1;
            if (n == cap) { cap *= 2; arr = (crips_str*)realloc(arr, cap * sizeof(crips_str)); if (!arr) crips_panic("out of memory"); }
            arr[n].p = s.p + i; arr[n].len = l; n++;
            i += l;
        }
    } else {
        size_t start = 0, i = 0;
        while (i + sep.len <= s.len) {
            if (memcmp(s.p + i, sep.p, sep.len) == 0) {
                if (n == cap) { cap *= 2; arr = (crips_str*)realloc(arr, cap * sizeof(crips_str)); if (!arr) crips_panic("out of memory"); }
                arr[n].p = s.p + start; arr[n].len = i - start; n++;
                i += sep.len;
                start = i;
            } else {
                i++;
            }
        }
        if (n == cap) { cap *= 2; arr = (crips_str*)realloc(arr, cap * sizeof(crips_str)); if (!arr) crips_panic("out of memory"); }
        arr[n].p = s.p + start; arr[n].len = s.len - start; n++;
    }
    *out_n = n;
    return arr;
}
