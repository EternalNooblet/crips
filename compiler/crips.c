/*
 * Crips compiler.
 *
 * The compiler is written in portable C and emits native Linux x86-64 ELF
 * executables directly (no external assembler, linker, C compiler, or C
 * runtime).  Everything above the small machine/OS primitive layer is
 * written in Crips in the runtime, standard library, and tools.
 */
#define _GNU_SOURCE
#include <stdio.h>
#include <stdlib.h>
#include <stdint.h>
#include <stdbool.h>
#include <string.h>
#include <stdarg.h>
#include <ctype.h>
#include <errno.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <unistd.h>
#include <limits.h>

#ifndef CRIPS_NO_EMBEDDED_STDLIB
#include "stdlib_embed.inc"
#endif

/* ------------------------------------------------------------------ */
/* Small utilities                                                     */
/* ------------------------------------------------------------------ */

/* Every compiler allocation goes through this registry so all owned
 * memory is released deterministically on both success and error exits. */
typedef struct AllocSlot {
  void *ptr; /* NULL empty, (void*)1 tombstone, otherwise live allocation */
} AllocSlot;

static AllocSlot *g_alloc_slots;
static size_t g_alloc_cap;
static size_t g_alloc_used; /* live + tombstones */
static size_t g_alloc_live;
static int g_alloc_cleanup_registered;

static void alloc_native_free(void *p) { free(p); }

static void alloc_cleanup(void) {
  if (!g_alloc_slots) return;
  for (size_t i = 0; i < g_alloc_cap; i++) {
    void *p = g_alloc_slots[i].ptr;
    if (p && p != (void *)(uintptr_t)1) alloc_native_free(p);
  }
  alloc_native_free(g_alloc_slots);
  g_alloc_slots = NULL;
  g_alloc_cap = 0;
  g_alloc_used = 0;
  g_alloc_live = 0;
}

static size_t alloc_hash_ptr(void *p, size_t cap) {
  uintptr_t x = (uintptr_t)p;
  x ^= x >> 33;
  x *= (uintptr_t)0xff51afd7ed558ccdULL;
  x ^= x >> 33;
  return (size_t)x & (cap - 1);
}

static void alloc_track_grow(void) {
  size_t ncap = g_alloc_cap ? g_alloc_cap * 2 : 256;
  AllocSlot *ns = calloc(ncap, sizeof(AllocSlot));
  if (!ns) { fprintf(stderr, "crips: out of memory\n"); exit(2); }
  for (size_t i = 0; i < g_alloc_cap; i++) {
    void *p = g_alloc_slots[i].ptr;
    if (!p || p == (void *)(uintptr_t)1) continue;
    size_t j = alloc_hash_ptr(p, ncap);
    while (ns[j].ptr) j = (j + 1) & (ncap - 1);
    ns[j].ptr = p;
  }
  alloc_native_free(g_alloc_slots);
  g_alloc_slots = ns;
  g_alloc_cap = ncap;
  g_alloc_used = g_alloc_live;
}

static void alloc_track_add(void *p) {
  if (!g_alloc_cleanup_registered) {
    g_alloc_cleanup_registered = 1;
    atexit(alloc_cleanup);
  }
  if (!p) return;
  if (g_alloc_cap == 0 || (g_alloc_used + 1) * 10 >= g_alloc_cap * 7)
    alloc_track_grow();
  size_t i = alloc_hash_ptr(p, g_alloc_cap);
  size_t first_tomb = (size_t)-1;
  while (g_alloc_slots[i].ptr) {
    if (g_alloc_slots[i].ptr == p) return; /* already tracked */
    if (g_alloc_slots[i].ptr == (void *)(uintptr_t)1 && first_tomb == (size_t)-1)
      first_tomb = i;
    i = (i + 1) & (g_alloc_cap - 1);
  }
  if (first_tomb != (size_t)-1) i = first_tomb;
  else g_alloc_used++;
  g_alloc_slots[i].ptr = p;
  g_alloc_live++;
}

static int alloc_track_remove(void *p) {
  if (!p || !g_alloc_cap) return 0;
  size_t i = alloc_hash_ptr(p, g_alloc_cap);
  for (;;) {
    void *cur = g_alloc_slots[i].ptr;
    if (!cur) return 0;
    if (cur == p) {
      g_alloc_slots[i].ptr = (void *)(uintptr_t)1;
      g_alloc_live--;
      return 1;
    }
    i = (i + 1) & (g_alloc_cap - 1);
  }
}

static void xfree(void *p) {
  if (!p) return;
  alloc_track_remove(p);
  alloc_native_free(p);
}
#define free(p) xfree(p)

static void *xmalloc(size_t n) {
  void *p = malloc(n ? n : 1);
  if (!p) { fprintf(stderr, "crips: out of memory\n"); exit(2); }
  alloc_track_add(p);
  return p;
}
static void *xcalloc(size_t n, size_t s) {
  void *p = calloc(n ? n : 1, s ? s : 1);
  if (!p) { fprintf(stderr, "crips: out of memory\n"); exit(2); }
  alloc_track_add(p);
  return p;
}
static void *xrealloc(void *p, size_t n) {
  if (p) alloc_track_remove(p);
  void *q = realloc(p, n ? n : 1);
  if (!q) { fprintf(stderr, "crips: out of memory\n"); exit(2); }
  alloc_track_add(q);
  return q;
}
static char *xstrdup(const char *s) {
  char *p = xmalloc(strlen(s) + 1);
  strcpy(p, s);
  return p;
}
static char *xstrndup(const char *s, size_t n) {
  char *p = xmalloc(n + 1);
  memcpy(p, s, n);
  p[n] = 0;
  return p;
}

typedef struct Buf {
  char *data;
  size_t len, cap;
} Buf;

static void buf_grow(Buf *b, size_t extra) {
  if (b->len + extra + 1 > b->cap) {
    size_t nc = b->cap ? b->cap * 2 : 256;
    while (nc < b->len + extra + 1) nc *= 2;
    b->data = xrealloc(b->data, nc);
    b->cap = nc;
  }
}
static void buf_putc(Buf *b, char c) {
  buf_grow(b, 1);
  b->data[b->len++] = c;
  b->data[b->len] = 0;
}
static void buf_puts(Buf *b, const char *s) {
  size_t n = strlen(s);
  buf_grow(b, n);
  memcpy(b->data + b->len, s, n);
  b->len += n;
  b->data[b->len] = 0;
}
static void buf_putn(Buf *b, const char *s, size_t n) {
  buf_grow(b, n);
  memcpy(b->data + b->len, s, n);
  b->len += n;
  b->data[b->len] = 0;
}
static void buf_printf(Buf *b, const char *fmt, ...) {
  va_list ap;
  va_start(ap, fmt);
  va_list ap2;
  va_copy(ap2, ap);
  int n = vsnprintf(NULL, 0, fmt, ap);
  va_end(ap);
  if (n < 0) { va_end(ap2); return; }
  buf_grow(b, (size_t)n);
  vsnprintf(b->data + b->len, (size_t)n + 1, fmt, ap2);
  va_end(ap2);
  b->len += (size_t)n;
}
static char *buf_take(Buf *b) {
  if (!b->data) return xstrdup("");
  return b->data;
}

typedef struct Loc {
  const char *file;
  int line;
  int col;
} Loc;

static void die_loc(Loc loc, const char *fmt, ...) {
  fprintf(stderr, "%s:%d:%d: error: ", loc.file ? loc.file : "<input>", loc.line, loc.col);
  va_list ap;
  va_start(ap, fmt);
  vfprintf(stderr, fmt, ap);
  va_end(ap);
  fputc('\n', stderr);
  exit(1);
}

static void die_fmt(const char *fmt, ...) {
  fprintf(stderr, "crips: error: ");
  va_list ap;
  va_start(ap, fmt);
  vfprintf(stderr, fmt, ap);
  va_end(ap);
  fputc('\n', stderr);
  exit(1);
}

/* ------------------------------------------------------------------ */
/* Lexer / S-expression parser                                         */
/* ------------------------------------------------------------------ */

typedef enum NodeKind {
  N_LIST,
  N_SYM,
  N_INT,
  N_UINT,
  N_FLOAT,
  N_STR,
  N_CHAR,
  N_QUOTE,
  N_UNQUOTE,
  N_SPLICE
} NodeKind;

typedef struct Node Node;
struct Node {
  NodeKind kind;
  Loc loc;
  char *str;       /* symbol name or string bytes */
  int slen;        /* string byte length */
  int64_t ival;
  uint64_t uval;
  double fval;
  uint32_t ch;
  Node **kids;
  int nkids;
  int cap;
  Node *child;     /* quote/unquote/splice */
  int macro_mark;
};

static Node *node_new(NodeKind k, Loc loc) {
  Node *n = xcalloc(1, sizeof(Node));
  n->kind = k;
  n->loc = loc;
  return n;
}
static void node_add(Node *n, Node *k) {
  if (n->nkids + 1 > n->cap) {
    n->cap = n->cap ? n->cap * 2 : 4;
    n->kids = xrealloc(n->kids, sizeof(Node *) * (size_t)n->cap);
  }
  n->kids[n->nkids++] = k;
}
static Node *node_sym(Loc loc, const char *s) {
  Node *n = node_new(N_SYM, loc);
  n->str = xstrdup(s);
  n->slen = (int)strlen(s);
  return n;
}
static Node *node_list(Loc loc) { return node_new(N_LIST, loc); }
static Node *node_clone(Node *n) {
  if (!n) return NULL;
  Node *c = node_new(n->kind, n->loc);
  *c = *n;
  c->kids = NULL;
  c->cap = 0;
  c->nkids = 0;
  if (n->str) c->str = xstrdup(n->str);
  if (n->kind == N_QUOTE || n->kind == N_UNQUOTE || n->kind == N_SPLICE)
    c->child = node_clone(n->child);
  if (n->nkids) {
    c->cap = n->nkids;
    c->nkids = n->nkids;
    c->kids = xmalloc(sizeof(Node *) * (size_t)c->cap);
    for (int i = 0; i < n->nkids; i++) c->kids[i] = node_clone(n->kids[i]);
  }
  return c;
}

typedef struct Parser {
  const char *src;
  size_t pos;
  const char *file;
  int line, col;
} Parser;

static void p_adv(Parser *p) {
  if (p->src[p->pos] == '\n') { p->line++; p->col = 1; }
  else p->col++;
  p->pos++;
}
static char p_peek(Parser *p) { return p->src[p->pos]; }
static int is_delim(char c) {
  return c == 0 || isspace((unsigned char)c) || c == '(' || c == ')' ||
         c == ';' || c == '"' || c == '`' || c == ',';
}

static void p_skip(Parser *p) {
  for (;;) {
    while (isspace((unsigned char)p_peek(p))) p_adv(p);
    if (p_peek(p) == ';') {
      while (p_peek(p) && p_peek(p) != '\n') p_adv(p);
      continue;
    }
    break;
  }
}

static void utf8_encode(Buf *b, uint32_t cp) {
  if (cp <= 0x7f) buf_putc(b, (char)cp);
  else if (cp <= 0x7ff) {
    buf_putc(b, (char)(0xc0 | (cp >> 6)));
    buf_putc(b, (char)(0x80 | (cp & 0x3f)));
  } else if (cp <= 0xffff) {
    buf_putc(b, (char)(0xe0 | (cp >> 12)));
    buf_putc(b, (char)(0x80 | ((cp >> 6) & 0x3f)));
    buf_putc(b, (char)(0x80 | (cp & 0x3f)));
  } else {
    buf_putc(b, (char)(0xf0 | (cp >> 18)));
    buf_putc(b, (char)(0x80 | ((cp >> 12) & 0x3f)));
    buf_putc(b, (char)(0x80 | ((cp >> 6) & 0x3f)));
    buf_putc(b, (char)(0x80 | (cp & 0x3f)));
  }
}

static Node *p_parse(Parser *p);

static Node *p_parse_string(Parser *p) {
  Loc loc = { p->file, p->line, p->col };
  p_adv(p); /* opening quote */
  Buf b = {0};
  while (p_peek(p) && p_peek(p) != '"') {
    char c = p_peek(p);
    if (c == '\\') {
      p_adv(p);
      char e = p_peek(p);
      if (!e) die_loc(loc, "unterminated string escape");
      p_adv(p);
      switch (e) {
        case 'n': buf_putc(&b, '\n'); break;
        case 't': buf_putc(&b, '\t'); break;
        case 'r': buf_putc(&b, '\r'); break;
        case '\\': buf_putc(&b, '\\'); break;
        case '"': buf_putc(&b, '"'); break;
        case '0': buf_putc(&b, '\0'); break;
        case 'u': {
          if (p_peek(p) != '{') die_loc(loc, "expected '{' after \\u");
          p_adv(p);
          uint32_t cp = 0;
          int nd = 0;
          while (p_peek(p) && p_peek(p) != '}') {
            char h = p_peek(p);
            int v;
            if (h >= '0' && h <= '9') v = h - '0';
            else if (h >= 'a' && h <= 'f') v = h - 'a' + 10;
            else if (h >= 'A' && h <= 'F') v = h - 'A' + 10;
            else die_loc(loc, "invalid \\u escape");
            cp = cp * 16 + (uint32_t)v;
            nd++;
            p_adv(p);
          }
          if (p_peek(p) != '}' || nd == 0) die_loc(loc, "invalid \\u escape");
          p_adv(p);
          utf8_encode(&b, cp);
          break;
        }
        default:
          die_loc(loc, "unknown string escape \\%c", e);
      }
    } else {
      buf_putc(&b, c);
      p_adv(p);
    }
  }
  if (p_peek(p) != '"') die_loc(loc, "unterminated string literal");
  p_adv(p);
  Node *n = node_new(N_STR, loc);
  n->slen = (int)b.len;
  n->str = xmalloc(b.len + 1);
  memcpy(n->str, b.data ? b.data : "", b.len);
  n->str[b.len] = 0;
  free(b.data);
  return n;
}

static Node *p_parse_char(Parser *p) {
  Loc loc = { p->file, p->line, p->col };
  p_adv(p); /* # */
  if (p_peek(p) != '\\') die_loc(loc, "invalid character literal");
  p_adv(p);
  uint32_t cp = 0;
  char c = p_peek(p);
  if (!isalpha((unsigned char)c)) {
    cp = (unsigned char)c;
    p_adv(p);
  } else {
    Buf b = {0};
    while (isalpha((unsigned char)p_peek(p)) || isdigit((unsigned char)p_peek(p)))
      { buf_putc(&b, p_peek(p)); p_adv(p); }
    char *s = buf_take(&b);
    if (!strcmp(s, "space")) cp = ' ';
    else if (!strcmp(s, "newline")) cp = '\n';
    else if (!strcmp(s, "tab")) cp = '\t';
    else if (!strcmp(s, "return")) cp = '\r';
    else if (!strcmp(s, "eof")) cp = 0;
    else if (!strcmp(s, "nul")) cp = 0;
    else if (strlen(s) == 1) cp = (unsigned char)s[0];
    else die_loc(loc, "unknown character name '%s'", s);
    free(s);
  }
  Node *n = node_new(N_CHAR, loc);
  n->ch = cp;
  n->str = xmalloc(2);
  n->str[0] = (char)(cp < 128 ? cp : '?');
  n->str[1] = 0;
  n->slen = 1;
  return n;
}

static int parse_int_literal(const char *s, int *is_uint, uint64_t *uval, int64_t *ival) {
  const char *p = s;
  int neg = 0;
  if (*p == '-') { neg = 1; p++; }
  else if (*p == '+') p++;
  if (!*p) return 0;
  char *end = NULL;
  errno = 0;
  uint64_t u;
  if (p[0] == '0' && (p[1] == 'x' || p[1] == 'X')) {
    u = strtoull(p, &end, 16);
  } else {
    u = strtoull(p, &end, 10);
  }
  if (end == p) return 0;
  int type_u = 0;
  if (!strcmp(end, "u64") || !strcmp(end, "u32") || !strcmp(end, "u")) {
    type_u = 1; end += (end[0] == 'u' && end[1] == '6' ? 3 : (end[0] == 'u' && end[1] == '3' ? 3 : 1));
  } else if (!strcmp(end, "i64") || !strcmp(end, "i32") || !strcmp(end, "i")) {
    end += (end[0] == 'i' && end[1] != 0 ? 3 : 1);
  }
  if (*end) return 0;
  if (neg) {
    *is_uint = 0;
    *ival = -(int64_t)u;
    *uval = (uint64_t)(-(int64_t)u);
  } else {
    *is_uint = type_u;
    *ival = (int64_t)u;
    *uval = u;
  }
  return 1;
}

static int parse_float_literal(const char *s, double *out) {
  if (!strchr(s, '.')) return 0;
  char *end = NULL;
  errno = 0;
  double d = strtod(s, &end);
  if (end == s || *end != 0) return 0;
  *out = d;
  return 1;
}

static Node *p_parse_atom(Parser *p) {
  Loc loc = { p->file, p->line, p->col };
  size_t start = p->pos;
  while (!is_delim(p_peek(p))) p_adv(p);
  char *s = xstrndup(p->src + start, p->pos - start);
  int isu = 0;
  uint64_t uv = 0;
  int64_t iv = 0;
  double fv = 0;
  if (parse_int_literal(s, &isu, &uv, &iv)) {
    Node *n = node_new(isu ? N_UINT : N_INT, loc);
    n->uval = uv;
    n->ival = iv;
    n->str = s;
    n->slen = (int)strlen(s);
    return n;
  }
  if (parse_float_literal(s, &fv)) {
    Node *n = node_new(N_FLOAT, loc);
    n->fval = fv;
    n->str = s;
    n->slen = (int)strlen(s);
    return n;
  }
  Node *n = node_new(N_SYM, loc);
  n->str = s;
  n->slen = (int)strlen(s);
  return n;
}

static Node *p_parse(Parser *p) {
  p_skip(p);
  Loc loc = { p->file, p->line, p->col };
  char c = p_peek(p);
  if (!c) die_loc(loc, "unexpected end of input");
  if (c == ')') die_loc(loc, "unexpected ')'");
  if (c == '(') {
    p_adv(p);
    Node *n = node_list(loc);
    for (;;) {
      p_skip(p);
      if (!p_peek(p)) die_loc(loc, "unterminated list");
      if (p_peek(p) == ')') { p_adv(p); break; }
      node_add(n, p_parse(p));
    }
    return n;
  }
  if (c == '"') return p_parse_string(p);
  if (c == '#') return p_parse_char(p);
  if (c == '`') {
    p_adv(p);
    Node *n = node_new(N_QUOTE, loc);
    n->child = p_parse(p);
    return n;
  }
  if (c == ',') {
    p_adv(p);
    int splice = 0;
    if (p_peek(p) == '@') { p_adv(p); splice = 1; }
    Node *n = node_new(splice ? N_SPLICE : N_UNQUOTE, loc);
    n->child = p_parse(p);
    return n;
  }
  if (c == '@' ) {
    /* tolerate whitespace-less splice typo? */
    p_adv(p);
    Node *n = node_new(N_SPLICE, loc);
    n->child = p_parse(p);
    return n;
  }
  return p_parse_atom(p);
}

static char *read_whole_file(const char *path) {
  FILE *f = fopen(path, "rb");
  if (!f) return NULL;
  if (fseek(f, 0, SEEK_END) != 0) { fclose(f); return NULL; }
  long sz = ftell(f);
  if (sz < 0) { fclose(f); return NULL; }
  rewind(f);
  char *s = xmalloc((size_t)sz + 1);
  size_t rd = fread(s, 1, (size_t)sz, f);
  s[rd] = 0;
  fclose(f);
  return s;
}

static Node *parse_source_text(const char *path, const char *src) {
  Parser p = { src, 0, path, 1, 1 };
  Node *n = p_parse(&p);
  p_skip(&p);
  if (p_peek(&p)) die_loc((Loc){path, p.line, p.col}, "unexpected trailing input");
  return n;
}

static Node *parse_file(const char *path) {
  char *src = read_whole_file(path);
  if (!src) die_fmt("cannot read '%s': %s", path, strerror(errno));
  Node *n = parse_source_text(path, src);
  free(src);
  return n;
}

/* ------------------------------------------------------------------ */
/* Types                                                               */
/* ------------------------------------------------------------------ */

typedef struct Type Type;
typedef struct Blueprint Blueprint;
typedef struct Contract Contract;
typedef struct Impl Impl;
typedef struct FuncDecl FuncDecl;
typedef struct FuncInst FuncInst;
typedef struct Module Module;
typedef struct Var Var;
typedef struct E E;
typedef struct Program Program;
typedef struct MacroDecl MacroDecl;
typedef struct ConstDecl ConstDecl;

typedef enum TypeKind {
  TY_UNIT,
  TY_INT,
  TY_U64,
  TY_BOOL,
  TY_FLOAT,
  TY_CHAR,
  TY_TEXT,
  TY_LIST,
  TY_RECORD,
  TY_CHOICE,
  TY_CLOSURE,
  TY_VIEW,
  TY_EDIT,
  TY_TASK,
  TY_NEVER,
  TY_VAR
} TypeKind;

typedef struct Field {
  char *name;
  Type *type;
  int index;
} Field;

typedef struct Variant {
  char *name;
  Field *fields;
  int nfields;
  int tag;
} Variant;

struct Type {
  TypeKind kind;
  Type *elem;          /* list element / view/edit base / task result */
  Blueprint *bp;       /* record / choice */
  Type **targs;
  int ntargs;
  Field *fields;       /* record fields (resolved) */
  int nfields;
  Variant *variants;   /* choice variants (resolved) */
  int nvariants;
  Type **cparams;      /* closure */
  int ncparams;
  Type *cret;
  int varid;           /* TY_VAR */
  Type *bound;         /* TY_VAR binding */
  Type *default_type;  /* TY_VAR optional default */
};

static Type *ty_unit, *ty_int, *ty_u64, *ty_bool, *ty_float, *ty_char,
            *ty_text, *ty_never;
static int next_type_var = 1;
static int next_inst_id = 1;

static Type *type_new(TypeKind k) {
  Type *t = xcalloc(1, sizeof(Type));
  t->kind = k;
  return t;
}

static void types_init(void) {
  ty_unit = type_new(TY_UNIT);
  ty_int = type_new(TY_INT);
  ty_u64 = type_new(TY_U64);
  ty_bool = type_new(TY_BOOL);
  ty_float = type_new(TY_FLOAT);
  ty_char = type_new(TY_CHAR);
  ty_text = type_new(TY_TEXT);
  ty_never = type_new(TY_NEVER);
}

static Type *type_var(const char *name, Type *def) {
  Type *t = type_new(TY_VAR);
  t->varid = next_type_var++;
  t->bound = NULL;
  t->default_type = def;
  t->elem = NULL;
  t->bp = NULL;
  /* Store a display name in targs?  Use fields pointer cast is unsafe; add name? */
  (void)name;
  return t;
}

static Type *type_resolve(Type *t) {
  if (!t) return NULL;
  int guard = 0;
  while (t && t->kind == TY_VAR && t->bound && guard++ < 1000) t = t->bound;
  return t;
}

static Type *type_list(Type *elem) {
  Type *t = type_new(TY_LIST);
  t->elem = elem;
  return t;
}
static Type *type_view(Type *inner) {
  Type *t = type_new(TY_VIEW);
  t->elem = inner;
  return t;
}
static Type *type_edit(Type *inner) {
  Type *t = type_new(TY_EDIT);
  t->elem = inner;
  return t;
}
static Type *type_task(Type *res) {
  Type *t = type_new(TY_TASK);
  t->elem = res;
  return t;
}
static Type *type_closure(Type **params, int n, Type *ret) {
  Type *t = type_new(TY_CLOSURE);
  t->cparams = xmalloc(sizeof(Type *) * (size_t)(n ? n : 1));
  for (int i = 0; i < n; i++) t->cparams[i] = params[i];
  t->ncparams = n;
  t->cret = ret;
  return t;
}

static const char *type_kind_name(TypeKind k) {
  switch (k) {
    case TY_UNIT: return "()";
    case TY_INT: return "Int";
    case TY_U64: return "U64";
    case TY_BOOL: return "Bool";
    case TY_FLOAT: return "Float";
    case TY_CHAR: return "Char";
    case TY_TEXT: return "Text";
    case TY_LIST: return "List";
    case TY_RECORD: return "record";
    case TY_CHOICE: return "choice";
    case TY_CLOSURE: return "Cane";
    case TY_VIEW: return "view";
    case TY_EDIT: return "edit";
    case TY_TASK: return "Task";
    case TY_NEVER: return "Never";
    case TY_VAR: return "?";
  }
  return "?";
}

static const char *bp_display_name(Blueprint *bp);

static void type_to_buf(Buf *b, Type *t) {
  t = type_resolve(t);
  if (!t) { buf_puts(b, "<null>"); return; }
  switch (t->kind) {
    case TY_RECORD:
    case TY_CHOICE:
      buf_puts(b, t->bp ? bp_display_name(t->bp) : type_kind_name(t->kind));
      if (t->ntargs) {
        buf_puts(b, " ");
        for (int i = 0; i < t->ntargs; i++) {
          if (i) buf_puts(b, " ");
          Type *a = t->targs[i];
          if (a && a->kind == TY_VAR) buf_printf(b, "?%d", a->varid);
          else type_to_buf(b, a);
        }
      }
      break;
    case TY_LIST:
      buf_puts(b, "(List ");
      type_to_buf(b, t->elem);
      buf_puts(b, ")");
      break;
    case TY_VIEW:
      buf_puts(b, "(view ");
      type_to_buf(b, t->elem);
      buf_puts(b, ")");
      break;
    case TY_EDIT:
      buf_puts(b, "(edit ");
      type_to_buf(b, t->elem);
      buf_puts(b, ")");
      break;
    case TY_TASK:
      buf_puts(b, "(Task ");
      type_to_buf(b, t->elem);
      buf_puts(b, ")");
      break;
    case TY_CLOSURE:
      buf_puts(b, "(Cane (");
      for (int i = 0; i < t->ncparams; i++) {
        if (i) buf_puts(b, " ");
        type_to_buf(b, t->cparams[i]);
      }
      buf_puts(b, ") -> ");
      type_to_buf(b, t->cret);
      buf_puts(b, ")");
      break;
    case TY_VAR:
      buf_printf(b, "?%d", t->varid);
      break;
    default:
      buf_puts(b, type_kind_name(t->kind));
      break;
  }
}

static char *type_name(Type *t) {
  Buf b = {0};
  type_to_buf(&b, t);
  return buf_take(&b);
}

/* ------------------------------------------------------------------ */
/* Raw declarations and modules                                        */
/* ------------------------------------------------------------------ */

typedef struct RawField {
  char *name;
  Node *type;
  Loc loc;
} RawField;

typedef struct RawVariant {
  char *name;
  RawField *fields;
  int nfields;
  int tag;
  Loc loc;
} RawVariant;

struct Blueprint {
  char *name;
  Module *mod;
  Loc loc;
  int is_choice;
  char **tparams;
  Node **tdefaults;
  int ntparams;
  RawField *fields;
  int nfields;
  RawVariant *variants;
  int nvariants;
  int is_copy;
  int is_public;
  Type *base_inst;
  int copy_builtin;
};

static const char *bp_display_name(Blueprint *bp) { return bp ? bp->name : "?"; }

typedef struct RawParam {
  char *name;
  Node *type_node;
  Loc loc;
} RawParam;

typedef enum ParamMode { PM_OWNED, PM_TAKE, PM_VIEW, PM_EDIT } ParamMode;

typedef struct ParamSpec {
  char *name;
  Node *type_node;
  Loc loc;
} ParamSpec;

typedef struct ContractMethod {
  char *name;
  Loc loc;
  ParamSpec *params;
  int nparams;
  Node *ret_node;
  Node **body;
  int nbody;
  int has_default;
} ContractMethod;

struct Contract {
  char *name;
  Module *mod;
  Loc loc;
  char **tparams;
  int ntparams;
  ContractMethod *methods;
  int nmethods;
  int builtin_kind; /* 1 Copy */
  int is_public;
};

typedef struct ImplMethod {
  char *name;
  Loc loc;
  Node *cane_node;
} ImplMethod;

struct Impl {
  Contract *contract;
  char *contract_name;
  Module *mod;
  Loc loc;
  Node *contract_node;
  Node *target_node;
  char **tparams;
  int ntparams;
  ImplMethod *methods;
  int nmethods;
  Node **default_bodies; /* unused */
  int validated;
};

struct FuncDecl {
  char *name;
  Module *mod;
  Loc loc;
  char **tparams;
  int ntparams;
  ParamSpec *params;
  int nparams;
  Node *ret_node;
  Node **body;
  int nbody;
  Node **where_nodes;
  int nwhere;
  int is_public;
  int is_extern;
  char *extern_name;
  Node *cane_node;
  int is_method;
  Contract *method_contract;
  ContractMethod *method;
  Impl *impl;
  /* cache instances */
  FuncInst **instances;
  int ninstances;
  Type **type_arg_cache;
  int ntype_arg_cache;
};

struct MacroDecl {
  char *name;
  Module *mod;
  Loc loc;
  char **params;
  int nparams;
  Node *template_node; /* N_QUOTE */
};

struct ConstDecl {
  char *name;
  Module *mod;
  Loc loc;
  Node *value;
  Type *type;
  int is_public;
  int global_id;
  int slot;
  int lit_kind; /* 0 none, 1 int, 2 uint, 3 float, 4 text, 5 char, 6 bool */
  int64_t lit_i;
  uint64_t lit_u;
  double lit_f;
  char *lit_s;
  int lit_slen;
  uint32_t lit_ch;
  int lit_b;
  int const_ready;
  int data_label;
};

typedef struct UseDecl {
  char *module_name;
  char *alias;
  char **names;
  int nnames;
  Loc loc;
} UseDecl;

struct Module {
  char *name;
  char *path;
  Node *set_node;
  char **exports;
  int nexports;
  UseDecl *uses;
  int nuses;
  Blueprint **bps;
  int nbps;
  Contract **contracts;
  int ncontracts;
  FuncDecl **funcs;
  int nfuncs;
  ConstDecl *consts;
  int nconsts;
  MacroDecl *macros;
  int nmacros;
  Impl **impls;
  int nimps;
  int is_prelude;
  int loading;
};

typedef struct VariantRef {
  Blueprint *bp;
  int variant_idx;
  char *name;
} VariantRef;

typedef struct LibModule {
  char *name;
  char *source;
} LibModule;

struct Program {
  Module **modules;
  int nmodules;
  Module *main_mod;
  Module *prelude_mod;
  const char *main_path;
  char **lib_dirs;
  int nlib_dirs;
  LibModule *libmods;
  int nlibmods;
  LibModule *stdlibmods;
  int nstdlibmods;
  VariantRef *variants;
  int nvariants;
  Blueprint **all_bps;
  int nall_bps;
  Contract **all_contracts;
  int nall_contracts;
  Contract **builtin_contracts;
  int nbuiltin_contracts;
  FuncDecl **externs;
  int nexterns;
  int next_global_id;
  Type *problem_type;
  Type *outcome_int_problem;
  Blueprint *bp_problem;
  Blueprint *bp_outcome;
  Blueprint *bp_maybe;
  Blueprint *bp_ordering;
};

static char *node_sym_name(Node *n) {
  if (!n) return NULL;
  if (n->kind == N_SYM) return n->str;
  return NULL;
}
static int node_is_sym(Node *n, const char *s) {
  return n && n->kind == N_SYM && !strcmp(n->str, s);
}
static int node_list_head(Node *n, const char *s) {
  return n && n->kind == N_LIST && n->nkids > 0 && node_is_sym(n->kids[0], s);
}

static void mod_add_name(char ***arr, int *n, const char *name) {
  *arr = xrealloc(*arr, sizeof(char *) * (size_t)(*n + 1));
  (*arr)[(*n)++] = xstrdup(name);
}

static char *path_dirname(const char *path) {
  const char *slash = strrchr(path, '/');
  if (!slash) return xstrdup(".");
  if (slash == path) return xstrdup("/");
  return xstrndup(path, (size_t)(slash - path));
}
static int file_exists(const char *path) {
  struct stat st;
  return stat(path, &st) == 0 && S_ISREG(st.st_mode);
}
static char *path_join(const char *a, const char *b) {
  Buf buf = {0};
  buf_puts(&buf, a);
  if (buf.len && buf.data[buf.len - 1] != '/') buf_putc(&buf, '/');
  buf_puts(&buf, b);
  return buf_take(&buf);
}

static Module *program_find_module(Program *prog, const char *name) {
  for (int i = 0; i < prog->nmodules; i++)
    if (!strcmp(prog->modules[i]->name, name)) return prog->modules[i];
  return NULL;
}

static char *find_module_path(Program *prog, const char *name, const char *from_path) {
  char *fname = xmalloc(strlen(name) + 8);
  sprintf(fname, "%s.crips", name);
  /* 1: directory of importing file */
  if (from_path) {
    char *d = path_dirname(from_path);
    char *p = path_join(d, fname);
    if (file_exists(p)) { free(d); free(fname); return p; }
    free(p); free(d);
  }
  /* 2: lib dirs */
  for (int i = 0; i < prog->nlib_dirs; i++) {
    char *p = path_join(prog->lib_dirs[i], fname);
    if (file_exists(p)) { free(fname); return p; }
    free(p);
  }
  /* 3: relative lib / runtime */
  const char *defaults[] = { "lib", "runtime", "../lib", "../runtime" };
  for (size_t i = 0; i < sizeof(defaults) / sizeof(defaults[0]); i++) {
    char *p = path_join(defaults[i], fname);
    if (file_exists(p)) { free(fname); return p; }
    free(p);
  }
  /* 4: main source dir / ../lib */
  if (prog->main_path) {
    char *md = path_dirname(prog->main_path);
    char *p = path_join(md, fname);
    if (file_exists(p)) { free(md); free(fname); return p; }
    free(p);
    char *up = path_join(md, "..");
    char *lib = path_join(up, "lib");
    p = path_join(lib, fname);
    free(md); free(up); free(lib);
    if (file_exists(p)) { free(fname); return p; }
    free(p);
  }
  free(fname);
  return NULL;
}

static Module *load_module(Program *prog, const char *name, const char *from_path, int is_prelude);

static void parse_use_decl(Module *mod, Node *n) {
  if (n->nkids < 2) die_loc(n->loc, "malformed use");
  Node *mnode = n->kids[1];
  if (mnode->kind != N_SYM) die_loc(mnode->loc, "use expects module name");
  UseDecl u = {0};
  u.module_name = xstrdup(mnode->str);
  u.loc = n->loc;
  int i = 2;
  if (i < n->nkids && node_is_sym(n->kids[i], "as")) {
    if (i + 1 >= n->nkids || n->kids[i + 1]->kind != N_SYM)
      die_loc(n->loc, "use ... as expects alias");
    u.alias = xstrdup(n->kids[i + 1]->str);
    i += 2;
  } else if (i < n->nkids && n->kids[i]->kind == N_LIST) {
    Node *lst = n->kids[i];
    for (int j = 0; j < lst->nkids; j++) {
      if (lst->kids[j]->kind != N_SYM) die_loc(lst->kids[j]->loc, "use item must be a name");
      mod_add_name(&u.names, &u.nnames, lst->kids[j]->str);
    }
    i++;
  }
  mod->uses = xrealloc(mod->uses, sizeof(UseDecl) * (size_t)(mod->nuses + 1));
  mod->uses[mod->nuses++] = u;
}

static int g_windows_target = 0;

static int cfg_matches_node(Node *sel, Loc loc) {
  if (!sel) die_loc(loc, "cfg expects a target selector");
  if (sel->kind == N_SYM) {
    const char *s = sel->str;
    if (!strcmp(s, "linux") || !strcmp(s, "unix")) return !g_windows_target;
    if (!strcmp(s, "windows") || !strcmp(s, "win32")) return g_windows_target;
    if (!strcmp(s, "not-linux") || !strcmp(s, "windows-only")) return g_windows_target;
    if (!strcmp(s, "not-windows") || !strcmp(s, "linux-only")) return !g_windows_target;
    if (!strcmp(s, "always") || !strcmp(s, "true")) return 1;
    if (!strcmp(s, "never") || !strcmp(s, "false")) return 0;
    die_loc(sel->loc, "unknown cfg selector '%s'", s);
  }
  if (sel->kind == N_LIST && sel->nkids > 0 && sel->kids[0]->kind == N_SYM) {
    const char *op = sel->kids[0]->str;
    if (!strcmp(op, "not")) {
      if (sel->nkids != 2) die_loc(sel->loc, "cfg (not ...) expects one selector");
      return !cfg_matches_node(sel->kids[1], loc);
    }
    if (!strcmp(op, "and")) {
      for (int i = 1; i < sel->nkids; i++)
        if (!cfg_matches_node(sel->kids[i], loc)) return 0;
      return 1;
    }
    if (!strcmp(op, "or")) {
      for (int i = 1; i < sel->nkids; i++)
        if (cfg_matches_node(sel->kids[i], loc)) return 1;
      return 0;
    }
  }
  die_loc(loc, "malformed cfg selector");
  return 0;
}

static void flatten_cfg_node(Node *d, Node ***out, int *n) {
  if (node_list_head(d, "cfg")) {
    if (d->nkids < 2) die_loc(d->loc, "cfg expects a target selector and declarations");
    if (cfg_matches_node(d->kids[1], d->loc)) {
      for (int i = 2; i < d->nkids; i++) flatten_cfg_node(d->kids[i], out, n);
    }
    return;
  }
  *out = xrealloc(*out, sizeof(Node *) * (size_t)(*n + 1));
  (*out)[(*n)++] = d;
}

static Node **flatten_module_decls(Module *mod, int *out_n) {
  Node **out = NULL;
  int n = 0;
  Node *set = mod->set_node;
  for (int i = 2; i < set->nkids; i++) flatten_cfg_node(set->kids[i], &out, &n);
  *out_n = n;
  return out;
}

static Module *load_module(Program *prog, const char *name, const char *from_path, int is_prelude) {
  Module *existing = program_find_module(prog, name);
  if (existing) return existing;
  char *path = NULL;
  if (!strcmp(name, "Prelude")) {
    const char *cands[] = { "lib/Prelude.crips", "../lib/Prelude.crips", "runtime/Prelude.crips" };
    for (size_t i = 0; i < sizeof(cands) / sizeof(cands[0]); i++)
      if (file_exists(cands[i])) { path = xstrdup(cands[i]); break; }
    if (!path && is_prelude && from_path) {
      char *d = path_dirname(from_path);
      char *p = path_join(d, "Prelude.crips");
      if (file_exists(p)) path = p; else free(p);
      free(d);
    }
  }
  const char *lib_src = NULL;
  for (int i = 0; i < prog->nlibmods; i++) {
    if (!strcmp(prog->libmods[i].name, name)) {
      lib_src = prog->libmods[i].source;
      break;
    }
  }
  const char *stdlib_src = NULL;
  for (int i = 0; i < prog->nstdlibmods; i++) {
    if (!strcmp(prog->stdlibmods[i].name, name)) {
      stdlib_src = prog->stdlibmods[i].source;
      break;
    }
  }
  Node *set = NULL;
  if (lib_src) {
    path = xstrdup(name);
    set = parse_source_text(name, lib_src);
  } else {
    if (!path) path = find_module_path(prog, name, from_path);
    if (path) {
      set = parse_file(path);
    } else if (stdlib_src) {
      Buf ep = {0};
      buf_puts(&ep, "<stdlib>/");
      buf_puts(&ep, name);
      buf_puts(&ep, ".crips");
      path = buf_take(&ep);
      set = parse_source_text(path, stdlib_src);
    } else {
      die_fmt("cannot find module '%s'", name);
    }
  }
  if (!node_list_head(set, "set") || set->nkids < 2 || set->kids[1]->kind != N_SYM)
    die_loc(set->loc, "file must contain a single (set Module ...) form");
  Module *mod = xcalloc(1, sizeof(Module));
  mod->name = xstrdup(set->kids[1]->str);
  mod->path = path;
  mod->set_node = set;
  mod->is_prelude = is_prelude;
  mod->loading = 1;
  prog->modules = xrealloc(prog->modules, sizeof(Module *) * (size_t)(prog->nmodules + 1));
  prog->modules[prog->nmodules++] = mod;
  if (mod->name && !strcmp(mod->name, "Prelude")) prog->prelude_mod = mod;
  int ndecls = 0;
  Node **decls = flatten_module_decls(mod, &ndecls);
  for (int i = 0; i < ndecls; i++) {
    Node *d = decls[i];
    if (node_list_head(d, "use")) parse_use_decl(mod, d);
    if (node_list_head(d, "export")) {
      for (int j = 1; j < d->nkids; j++) {
        if (d->kids[j]->kind != N_SYM) die_loc(d->kids[j]->loc, "export item must be a name");
        mod_add_name(&mod->exports, &mod->nexports, d->kids[j]->str);
      }
    }
  }
  free(decls);
  /* Load dependencies after recording uses. */
  for (int i = 0; i < mod->nuses; i++) {
    load_module(prog, mod->uses[i].module_name, mod->path, 0);
  }
  mod->loading = 0;
  return mod;
}

/* ---- helpers to parse cane declarations ---- */

static int sym_in_list(char **arr, int n, const char *s) {
  for (int i = 0; i < n; i++) if (arr[i] && !strcmp(arr[i], s)) return 1;
  return 0;
}

static void parse_cane_node(Node *n, char **out_name, char ***out_tparams, int *out_ntparams,
                            ParamSpec **out_params, int *out_nparams,
                            Node **out_ret, Node ***out_body, int *out_nbody,
                            Loc *out_loc, int is_closure_allowed, char **closure_tmp) {
  (void)is_closure_allowed; (void)closure_tmp;
  if (!node_list_head(n, "cane")) die_loc(n->loc, "expected cane");
  int i = 1;
  char *name = NULL;
  char **tparams = NULL;
  int ntparams = 0;
  if (i >= n->nkids) die_loc(n->loc, "malformed cane");
  Node *head = n->kids[i];
  if (head->kind == N_SYM) {
    name = xstrdup(head->str);
    i++;
  } else if (head->kind == N_LIST && head->nkids > 0 && head->kids[0]->kind == N_SYM &&
             !(head->nkids > 1 && head->kids[1]->kind == N_LIST)) {
    /* generic name list (name T U) */
    name = xstrdup(head->kids[0]->str);
    for (int j = 1; j < head->nkids; j++) {
      if (head->kids[j]->kind != N_SYM) die_loc(head->kids[j]->loc, "generic parameter must be a name");
      mod_add_name(&tparams, &ntparams, head->kids[j]->str);
    }
    i++;
  }
  /* If we have a name, next is params list.  Otherwise head was params list. */
  Node *params_node = NULL;
  if (name) {
    if (i >= n->nkids) die_loc(n->loc, "missing parameter list in cane");
    params_node = n->kids[i++];
  } else {
    params_node = head;
    i++;
  }
  if (params_node->kind != N_LIST) die_loc(params_node->loc, "cane parameters must be a list");
  ParamSpec *params = NULL;
  int nparams = 0;
  for (int j = 0; j < params_node->nkids; j++) {
    Node *p = params_node->kids[j];
    if (p->kind != N_LIST || p->nkids != 2 || p->kids[0]->kind != N_SYM)
      die_loc(p->loc, "parameter must be (name Type)");
    params = xrealloc(params, sizeof(ParamSpec) * (size_t)(nparams + 1));
    params[nparams].name = xstrdup(p->kids[0]->str);
    params[nparams].type_node = p->kids[1];
    params[nparams].loc = p->kids[0]->loc;
    nparams++;
  }
  if (i >= n->nkids || !node_is_sym(n->kids[i], "->"))
    die_loc(n->loc, "expected '->' in cane");
  i++;
  if (i >= n->nkids) die_loc(n->loc, "missing return type in cane");
  Node *ret = n->kids[i++];
  int nbody = n->nkids - i;
  Node **body = NULL;
  if (nbody > 0) {
    body = xmalloc(sizeof(Node *) * (size_t)nbody);
    for (int j = 0; j < nbody; j++) body[j] = n->kids[i + j];
  }
  if (out_name) *out_name = name;
  if (out_tparams) *out_tparams = tparams;
  if (out_ntparams) *out_ntparams = ntparams;
  if (out_params) *out_params = params;
  if (out_nparams) *out_nparams = nparams;
  if (out_ret) *out_ret = ret;
  if (out_body) *out_body = body;
  if (out_nbody) *out_nbody = nbody;
  if (out_loc) *out_loc = n->loc;
  if (!name) {
    /* caller is a closure; pass back via out_name == NULL not allowed when parsing decls */
  }
}

/* extract constructed type params from a type node (for generic impls) */
static void collect_type_params(Node *n, char ***arr, int *count) {
  if (!n) return;
  if (n->kind == N_SYM) {
    const char *s = n->str;
    if (!strcmp(s, "Int") || !strcmp(s, "U64") || !strcmp(s, "Bool") ||
        !strcmp(s, "Float") || !strcmp(s, "Char") || !strcmp(s, "Text") ||
        !strcmp(s, "List") || !strcmp(s, "Cane") || !strcmp(s, "view") ||
        !strcmp(s, "edit") || !strcmp(s, "take") || !strcmp(s, "Self") ||
        !strcmp(s, "Unit")) return;
    if (s[0] >= 'A' && s[0] <= 'Z' && !sym_in_list(*arr, *count, s)) {
      mod_add_name(arr, count, s);
    }
    return;
  }
  if (n->kind == N_LIST) {
    for (int i = 0; i < n->nkids; i++) collect_type_params(n->kids[i], arr, count);
  }
}

static void collect_module_decls(Program *prog, Module *mod) {
  int ndecls = 0;
  Node **decls = flatten_module_decls(mod, &ndecls);
  for (int i = 0; i < ndecls; i++) {
    Node *d = decls[i];
    if (d->kind != N_LIST || d->nkids == 0) continue;
    if (node_list_head(d, "export") || node_list_head(d, "use")) continue;
    if (node_list_head(d, "blueprint")) {
      if (d->nkids < 2) die_loc(d->loc, "malformed blueprint");
      Blueprint *bp = xcalloc(1, sizeof(Blueprint));
      bp->mod = mod;
      bp->loc = d->loc;
      int head_idx = 1;
      Node *name_node = d->kids[head_idx++];
      if (name_node->kind == N_SYM) {
        bp->name = xstrdup(name_node->str);
      } else if (name_node->kind == N_LIST && name_node->nkids >= 1 &&
                 name_node->kids[0]->kind == N_SYM) {
        bp->name = xstrdup(name_node->kids[0]->str);
        for (int j = 1; j < name_node->nkids; j++) {
          Node *tp = name_node->kids[j];
          if (tp->kind == N_SYM) {
            mod_add_name(&bp->tparams, &bp->ntparams, tp->str);
            bp->tdefaults = xrealloc(bp->tdefaults, sizeof(Node *) * (size_t)bp->ntparams);
            bp->tdefaults[bp->ntparams - 1] = NULL;
          } else if (tp->kind == N_LIST && tp->nkids == 2 && tp->kids[0]->kind == N_SYM) {
            mod_add_name(&bp->tparams, &bp->ntparams, tp->kids[0]->str);
            bp->tdefaults = xrealloc(bp->tdefaults, sizeof(Node *) * (size_t)bp->ntparams);
            bp->tdefaults[bp->ntparams - 1] = tp->kids[1];
          } else die_loc(tp->loc, "malformed blueprint type parameter");
        }
      } else die_loc(d->loc, "malformed blueprint name");
      /* fields or cases */
      int variant_count = 0;
      for (int j = head_idx; j < d->nkids; j++) {
        Node *f = d->kids[j];
        if (f->kind == N_LIST && f->nkids > 0 && node_is_sym(f->kids[0], "case")) {
          variant_count++;
        }
      }
      bp->is_choice = variant_count > 0;
      if (!bp->is_choice) {
        int nf = d->nkids > head_idx ? d->nkids - head_idx : 1;
        bp->fields = xcalloc((size_t)nf, sizeof(RawField));
        for (int j = head_idx; j < d->nkids; j++) {
          Node *f = d->kids[j];
          if (f->kind != N_LIST || f->nkids != 2 || f->kids[0]->kind != N_SYM)
            die_loc(f->loc, "record field must be (name Type)");
          bp->fields[bp->nfields].name = xstrdup(f->kids[0]->str);
          bp->fields[bp->nfields].type = f->kids[1];
          bp->fields[bp->nfields].loc = f->loc;
          bp->nfields++;
        }
      } else {
        bp->variants = xcalloc((size_t)variant_count, sizeof(RawVariant));
        for (int j = head_idx; j < d->nkids; j++) {
          Node *f = d->kids[j];
          if (!(f->kind == N_LIST && f->nkids >= 1 && node_is_sym(f->kids[0], "case")))
            die_loc(f->loc, "choice blueprint may only contain case entries");
          if (f->nkids < 2 || f->kids[1]->kind != N_SYM)
            die_loc(f->loc, "case expects variant name");
          RawVariant *v = &bp->variants[bp->nvariants];
          v->name = xstrdup(f->kids[1]->str);
          v->loc = f->loc;
          v->tag = bp->nvariants;
          v->fields = xcalloc((size_t)(f->nkids > 2 ? f->nkids - 2 : 1), sizeof(RawField));
          for (int k = 2; k < f->nkids; k++) {
            Node *ff = f->kids[k];
            if (ff->kind != N_LIST || ff->nkids != 2 || ff->kids[0]->kind != N_SYM)
              die_loc(ff->loc, "case field must be (name Type)");
            v->fields[v->nfields].name = xstrdup(ff->kids[0]->str);
            v->fields[v->nfields].type = ff->kids[1];
            v->fields[v->nfields].loc = ff->loc;
            v->nfields++;
          }
          bp->nvariants++;
        }
      }
      mod->bps = xrealloc(mod->bps, sizeof(Blueprint *) * (size_t)(mod->nbps + 1));
      mod->bps[mod->nbps++] = bp;
      prog->all_bps = xrealloc(prog->all_bps, sizeof(Blueprint *) * (size_t)(prog->nall_bps + 1));
      prog->all_bps[prog->nall_bps++] = bp;
      if (bp->is_choice) {
        for (int v = 0; v < bp->nvariants; v++) {
          prog->variants = xrealloc(prog->variants, sizeof(VariantRef) * (size_t)(prog->nvariants + 1));
          prog->variants[prog->nvariants].bp = bp;
          prog->variants[prog->nvariants].variant_idx = v;
          prog->variants[prog->nvariants].name = bp->variants[v].name;
          prog->nvariants++;
        }
      }
    } else if (node_list_head(d, "contract")) {
      if (d->nkids < 2) die_loc(d->loc, "malformed contract");
      Contract *c = xcalloc(1, sizeof(Contract));
      c->mod = mod;
      c->loc = d->loc;
      Node *cn = d->kids[1];
      int start = 2;
      if (cn->kind == N_SYM) {
        c->name = xstrdup(cn->str);
      } else if (cn->kind == N_LIST && cn->nkids >= 1 && cn->kids[0]->kind == N_SYM) {
        c->name = xstrdup(cn->kids[0]->str);
        for (int j = 1; j < cn->nkids; j++) {
          if (cn->kids[j]->kind != N_SYM) die_loc(cn->kids[j]->loc, "contract parameter must be a name");
          mod_add_name(&c->tparams, &c->ntparams, cn->kids[j]->str);
        }
      } else die_loc(d->loc, "malformed contract name");
      if (!strcmp(c->name, "Copy")) c->builtin_kind = 1;
      for (int j = start; j < d->nkids; j++) {
        Node *mnode = d->kids[j];
        if (!node_list_head(mnode, "cane")) die_loc(mnode->loc, "contract contains non-cane declaration");
        ContractMethod m = {0};
        parse_cane_node(mnode, &m.name, NULL, NULL, &m.params, &m.nparams, &m.ret_node,
                        &m.body, &m.nbody, &m.loc, 0, NULL);
        if (!m.name) die_loc(mnode->loc, "contract method must have a name");
        if (m.nbody > 0) m.has_default = 1;
        c->methods = xrealloc(c->methods, sizeof(ContractMethod) * (size_t)(c->nmethods + 1));
        c->methods[c->nmethods++] = m;
      }
      mod->contracts = xrealloc(mod->contracts, sizeof(Contract *) * (size_t)(mod->ncontracts + 1));
      mod->contracts[mod->ncontracts++] = c;
      prog->all_contracts = xrealloc(prog->all_contracts, sizeof(Contract *) * (size_t)(prog->nall_contracts + 1));
      prog->all_contracts[prog->nall_contracts++] = c;
      if (c->builtin_kind) {
        prog->builtin_contracts = xrealloc(prog->builtin_contracts, sizeof(Contract *) * (size_t)(prog->nbuiltin_contracts + 1));
        prog->builtin_contracts[prog->nbuiltin_contracts++] = c;
      }
    } else if (node_list_head(d, "implement")) {
      if (d->nkids < 3) die_loc(d->loc, "malformed implement");
      Impl *im = xcalloc(1, sizeof(Impl));
      im->mod = mod;
      im->loc = d->loc;
      im->contract_node = d->kids[1];
      if (d->kids[1]->kind == N_SYM) im->contract_name = xstrdup(d->kids[1]->str);
      else if (d->kids[1]->kind == N_LIST && d->kids[1]->nkids > 0 && d->kids[1]->kids[0]->kind == N_SYM)
        im->contract_name = xstrdup(d->kids[1]->kids[0]->str);
      else die_loc(d->loc, "malformed implement contract");
      im->target_node = d->kids[2];
      for (int j = 3; j < d->nkids; j++) {
        if (!node_list_head(d->kids[j], "cane")) die_loc(d->kids[j]->loc, "implement body must be cane");
        ImplMethod imeth = {0};
        imeth.cane_node = d->kids[j];
        imeth.loc = d->kids[j]->loc;
        im->methods = xrealloc(im->methods, sizeof(ImplMethod) * (size_t)(im->nmethods + 1));
        im->methods[im->nmethods++] = imeth;
      }
      mod->impls = xrealloc(mod->impls, sizeof(Impl *) * (size_t)(mod->nimps + 1));
      mod->impls[mod->nimps++] = im;
    } else if (node_list_head(d, "cane")) {
      FuncDecl *f = xcalloc(1, sizeof(FuncDecl));
      f->mod = mod;
      f->cane_node = d;
      parse_cane_node(d, &f->name, &f->tparams, &f->ntparams, &f->params, &f->nparams,
                      &f->ret_node, &f->body, &f->nbody, &f->loc, 0, NULL);
      if (!f->name) die_loc(d->loc, "top-level cane needs a name");
      mod->funcs = xrealloc(mod->funcs, sizeof(FuncDecl *) * (size_t)(mod->nfuncs + 1));
      mod->funcs[mod->nfuncs++] = f;
    } else if (node_list_head(d, "extern")) {
      if (d->nkids < 3) die_loc(d->loc, "malformed extern");
      /* (extern "c" name (params) -> ret) or (extern "c" name params -> ret) */
      FuncDecl *f = xcalloc(1, sizeof(FuncDecl));
      f->mod = mod;
      f->loc = d->loc;
      f->is_extern = 1;
      int idx = 1;
      if (d->kids[idx]->kind == N_STR) idx++; /* "c" */
      if (idx >= d->nkids || d->kids[idx]->kind != N_SYM) die_loc(d->loc, "malformed extern name");
      f->extern_name = xstrdup(d->kids[idx]->str);
      f->name = xstrdup(d->kids[idx]->str);
      idx++;
      Node *params_node = (idx < d->nkids) ? d->kids[idx++] : NULL;
      if (!params_node || params_node->kind != N_LIST) die_loc(d->loc, "extern expects parameter list");
      for (int j = 0; j < params_node->nkids; j++) {
        Node *p = params_node->kids[j];
        if (p->kind != N_LIST || p->nkids != 2 || p->kids[0]->kind != N_SYM)
          die_loc(p->loc, "parameter must be (name Type)");
        f->params = xrealloc(f->params, sizeof(ParamSpec) * (size_t)(f->nparams + 1));
        f->params[f->nparams].name = xstrdup(p->kids[0]->str);
        f->params[f->nparams].type_node = p->kids[1];
        f->params[f->nparams].loc = p->loc;
        f->nparams++;
      }
      if (idx >= d->nkids || !node_is_sym(d->kids[idx], "->"))
        die_loc(d->loc, "extern expects '->'");
      idx++;
      if (idx >= d->nkids) die_loc(d->loc, "extern expects return type");
      f->ret_node = d->kids[idx];
      mod->funcs = xrealloc(mod->funcs, sizeof(FuncDecl *) * (size_t)(mod->nfuncs + 1));
      mod->funcs[mod->nfuncs++] = f;
      prog->externs = xrealloc(prog->externs, sizeof(FuncDecl *) * (size_t)(prog->nexterns + 1));
      prog->externs[prog->nexterns++] = f;
    } else if (node_list_head(d, "macro")) {
      if (d->nkids < 4) die_loc(d->loc, "malformed macro");
      MacroDecl *m = xcalloc(1, sizeof(MacroDecl));
      m->mod = mod;
      m->loc = d->loc;
      if (d->kids[1]->kind != N_SYM) die_loc(d->loc, "macro name must be symbol");
      m->name = xstrdup(d->kids[1]->str);
      Node *pn = d->kids[2];
      if (pn->kind != N_LIST) die_loc(pn->loc, "macro parameter list expected");
      for (int j = 0; j < pn->nkids; j++) {
        if (pn->kids[j]->kind != N_SYM) die_loc(pn->kids[j]->loc, "macro param must be symbol");
        mod_add_name(&m->params, &m->nparams, pn->kids[j]->str);
      }
      m->template_node = d->kids[3];
      if (m->template_node->kind != N_QUOTE)
        die_loc(m->template_node->loc, "macro body must be a quasiquote template");
      mod->macros = xrealloc(mod->macros, sizeof(MacroDecl) * (size_t)(mod->nmacros + 1));
      mod->macros[mod->nmacros++] = *m;
      free(m);
    } else if (node_list_head(d, "const")) {
      if (d->nkids != 3 || d->kids[1]->kind != N_SYM)
        die_loc(d->loc, "malformed const");
      mod->consts = xrealloc(mod->consts, sizeof(ConstDecl) * (size_t)(mod->nconsts + 1));
      ConstDecl *c = &mod->consts[mod->nconsts++];
      memset(c, 0, sizeof(*c));
      c->mod = mod;
      c->loc = d->loc;
      c->name = xstrdup(d->kids[1]->str);
      c->value = d->kids[2];
      c->global_id = prog->next_global_id++;
    } else {
      die_loc(d->loc, "unknown declaration '%.*s'", d->kids[0]->kind == N_SYM ? d->kids[0]->slen : 1,
              d->kids[0]->kind == N_SYM ? d->kids[0]->str : "?");
    }
  }
  /* export visibility flags */
  for (int i = 0; i < mod->nbps; i++) {
    Blueprint *bp = mod->bps[i];
    for (int e = 0; e < mod->nexports; e++) if (!strcmp(mod->exports[e], bp->name)) bp->is_public = 1;
  }
  for (int i = 0; i < mod->ncontracts; i++) {
    Contract *c = mod->contracts[i];
    for (int e = 0; e < mod->nexports; e++) if (!strcmp(mod->exports[e], c->name)) c->is_public = 1;
  }
  for (int i = 0; i < mod->nfuncs; i++) {
    FuncDecl *f = mod->funcs[i];
    for (int e = 0; e < mod->nexports; e++) if (!strcmp(mod->exports[e], f->name)) f->is_public = 1;
  }
  for (int i = 0; i < mod->nconsts; i++) {
    ConstDecl *c = &mod->consts[i];
    for (int e = 0; e < mod->nexports; e++) if (!strcmp(mod->exports[e], c->name)) c->is_public = 1;
  }
  free(decls);
}

/* ---- macro expansion with simple hygienic renaming of template binders ---- */

typedef struct RenameEnt {
  char *from;
  char *to;
  struct RenameEnt *next;
} RenameEnt;

static int macro_counter = 0;

static const char *rename_lookup(RenameEnt *env, const char *s) {
  for (RenameEnt *e = env; e; e = e->next) if (!strcmp(e->from, s)) return e->to;
  return s;
}

static Node *rename_template(Node *t, MacroDecl *m, RenameEnt *env) {
  if (!t) return NULL;
  if (t->kind == N_UNQUOTE || t->kind == N_SPLICE) {
    return node_clone(t);
  }
  if (t->kind == N_SYM) {
    const char *r = rename_lookup(env, t->str);
    Node *c = node_clone(t);
    if (r != t->str) { free(c->str); c->str = xstrdup(r); c->slen = (int)strlen(r); }
    return c;
  }
  if (t->kind != N_LIST) return node_clone(t);
  /* Handle do blocks with sequential let/var binders. */
  if (t->nkids > 0 && node_is_sym(t->kids[0], "do")) {
    Node *out = node_new(N_LIST, t->loc);
    node_add(out, rename_template(t->kids[0], m, env));
    RenameEnt *newenv = env;
    for (int i = 1; i < t->nkids; i++) {
      Node *k = t->kids[i];
      if (k->kind == N_LIST && k->nkids >= 3 && (node_is_sym(k->kids[0], "let") || node_is_sym(k->kids[0], "var")) &&
          k->kids[1]->kind == N_SYM && !sym_in_list(m->params, m->nparams, k->kids[1]->str)) {
        Node *nk = node_new(N_LIST, k->loc);
        node_add(nk, rename_template(k->kids[0], m, newenv));
        char *fresh = xmalloc(strlen(k->kids[1]->str) + 32);
        sprintf(fresh, "__m%d_%s", macro_counter, k->kids[1]->str);
        Node *bn = node_sym(k->kids[1]->loc, fresh);
        node_add(nk, bn);
        RenameEnt *ent = xmalloc(sizeof(RenameEnt));
        ent->from = xstrdup(k->kids[1]->str);
        ent->to = fresh;
        ent->next = newenv;
        newenv = ent;
        for (int j = 2; j < k->nkids; j++) node_add(nk, rename_template(k->kids[j], m, env));
        node_add(out, nk);
      } else {
        node_add(out, rename_template(k, m, newenv));
      }
    }
    return out;
  }
  Node *out = node_new(N_LIST, t->loc);
  for (int i = 0; i < t->nkids; i++) node_add(out, rename_template(t->kids[i], m, env));
  return out;
}

static Node *expand_macros(Module *mod, Node *n, int depth);

static int macro_param_index(MacroDecl *m, Node *n) {
  if (n && n->kind == N_SYM) {
    for (int i = 0; i < m->nparams; i++) if (!strcmp(m->params[i], n->str)) return i;
  }
  return -1;
}

static Node *subst_template(Node *t, MacroDecl *m, Node **args) {
  if (!t) return NULL;
  if (t->kind == N_UNQUOTE) {
    int idx = macro_param_index(m, t->child);
    if (idx >= 0) return node_clone(args[idx]);
    return node_clone(t->child);
  }
  if (t->kind == N_SPLICE) {
    /* only valid as a list child; handled by caller */
    int idx = macro_param_index(m, t->child);
    if (idx >= 0) return node_clone(args[idx]);
    return node_clone(t->child);
  }
  if (t->kind != N_LIST) return node_clone(t);
  Node *out = node_new(N_LIST, t->loc);
  for (int i = 0; i < t->nkids; i++) {
    Node *k = t->kids[i];
    if (k->kind == N_SPLICE) {
      int idx = macro_param_index(m, k->child);
      Node *val = idx >= 0 ? args[idx] : k->child;
      if (val && val->kind == N_LIST) {
        for (int j = 0; j < val->nkids; j++) node_add(out, node_clone(val->kids[j]));
      } else if (val) {
        node_add(out, node_clone(val));
      }
    } else {
      node_add(out, subst_template(k, m, args));
    }
  }
  return out;
}

static MacroDecl *module_find_macro(Module *mod, const char *name) {
  for (int i = 0; i < mod->nmacros; i++)
    if (!strcmp(mod->macros[i].name, name)) return &mod->macros[i];
  return NULL;
}

static Node *expand_macros(Module *mod, Node *n, int depth) {
  if (!n || depth > 200) {
    if (depth > 200) die_loc(n ? n->loc : (Loc){0}, "macro expansion too deep");
    return n;
  }
  if (n->kind == N_LIST && n->nkids > 0 && n->kids[0]->kind == N_SYM) {
    MacroDecl *m = module_find_macro(mod, n->kids[0]->str);
    if (m) {
      int nargs = n->nkids - 1;
      if (nargs != m->nparams)
        die_loc(n->loc, "macro %s expects %d arguments, got %d", m->name, m->nparams, nargs);
      Node **args = xmalloc(sizeof(Node *) * (size_t)(nargs ? nargs : 1));
      for (int i = 0; i < nargs; i++) args[i] = expand_macros(mod, n->kids[i + 1], depth + 1);
      macro_counter++;
      RenameEnt *env = NULL;
      Node *hyg = rename_template(m->template_node->child, m, env);
      Node *res = subst_template(hyg, m, args);
      free(args);
      return expand_macros(mod, res, depth + 1);
    }
  }
  if (n->kind == N_LIST) {
    Node *out = node_new(N_LIST, n->loc);
    for (int i = 0; i < n->nkids; i++) node_add(out, expand_macros(mod, n->kids[i], depth));
    return out;
  }
  if (n->kind == N_QUOTE || n->kind == N_UNQUOTE || n->kind == N_SPLICE) {
    Node *out = node_new(n->kind, n->loc);
    out->child = expand_macros(mod, n->child, depth);
    return out;
  }
  return n;
}

static void expand_module_macros(Module *mod) {
  for (int i = 0; i < mod->nfuncs; i++) {
    FuncDecl *f = mod->funcs[i];
    for (int j = 0; j < f->nbody; j++) f->body[j] = expand_macros(mod, f->body[j], 0);
  }
  for (int i = 0; i < mod->nconsts; i++) {
    mod->consts[i].value = expand_macros(mod, mod->consts[i].value, 0);
  }
  for (int i = 0; i < mod->ncontracts; i++) {
    Contract *c = mod->contracts[i];
    for (int j = 0; j < c->nmethods; j++) {
      for (int k = 0; k < c->methods[j].nbody; k++)
        c->methods[j].body[k] = expand_macros(mod, c->methods[j].body[k], 0);
    }
  }
  for (int i = 0; i < mod->nimps; i++) {
    Impl *im = mod->impls[i];
    for (int j = 0; j < im->nmethods; j++) {
      Node *cn = im->methods[j].cane_node;
      for (int k = 0; k < cn->nkids; k++) {
        if (node_is_sym(cn->kids[k], "->") && k + 2 < cn->nkids) {
          for (int b = k + 2; b < cn->nkids; b++)
            cn->kids[b] = expand_macros(mod, cn->kids[b], 0);
          break;
        }
      }
    }
  }
}

/* ------------------------------------------------------------------ */
/* Program-wide resolution and type instantiation                      */
/* ------------------------------------------------------------------ */

static Program *g_prog;

typedef struct TypeEnv {
  char **names;
  Type **types;
  int n;
} TypeEnv;

static Type *resolve_type_node(Module *mod, Node *n, TypeEnv *env);
static Blueprint *try_lookup_bp(Module *ctx, const char *name);

static Blueprint *module_find_bp(Module *mod, const char *name) {
  for (int i = 0; i < mod->nbps; i++)
    if (!strcmp(mod->bps[i]->name, name)) return mod->bps[i];
  return NULL;
}
static Contract *module_find_contract(Module *mod, const char *name) {
  for (int i = 0; i < mod->ncontracts; i++)
    if (!strcmp(mod->contracts[i]->name, name)) return mod->contracts[i];
  return NULL;
}
static FuncDecl *module_find_func(Module *mod, const char *name) {
  for (int i = 0; i < mod->nfuncs; i++)
    if (!strcmp(mod->funcs[i]->name, name)) return mod->funcs[i];
  return NULL;
}
static ConstDecl *module_find_const(Module *mod, const char *name) {
  for (int i = 0; i < mod->nconsts; i++)
    if (!strcmp(mod->consts[i].name, name)) return &mod->consts[i];
  return NULL;
}

typedef struct ModPrefix {
  Module *mod;
  char *rest;
} ModPrefix;

static int split_module_alias(Module *ctx, const char *name, Module **out_mod, const char **out_rest) {
  const char *dot = strchr(name, '.');
  if (!dot) return 0;
  char *prefix = xstrndup(name, (size_t)(dot - name));
  Module *found = NULL;
  for (int i = 0; i < ctx->nuses; i++) {
    UseDecl *u = &ctx->uses[i];
    if (u->alias && !strcmp(u->alias, prefix)) {
      found = program_find_module(g_prog, u->module_name);
      break;
    }
  }
  if (!found) {
    for (int i = 0; i < g_prog->nmodules; i++) {
      if (!strcmp(g_prog->modules[i]->name, prefix)) { found = g_prog->modules[i]; break; }
    }
  }
  free(prefix);
  if (!found) return 0;
  *out_mod = found;
  *out_rest = dot + 1;
  return 1;
}

static int module_exports(Module *mod, const char *name) {
  for (int i = 0; i < mod->nexports; i++) if (!strcmp(mod->exports[i], name)) return 1;
  return 0;
}

static Blueprint *lookup_bp(Module *ctx, const char *name, Loc loc) {
  Module *pm = NULL;
  const char *rest = NULL;
  if (split_module_alias(ctx, name, &pm, &rest)) {
    Blueprint *bp = module_find_bp(pm, rest);
    if (bp && module_exports(pm, rest)) return bp;
    die_loc(loc, "unknown type '%s'", name);
  }
  Blueprint *bp = module_find_bp(ctx, name);
  if (bp) return bp;
  for (int i = 0; i < ctx->nuses; i++) {
    UseDecl *u = &ctx->uses[i];
    if (u->alias) continue;
    if (!strcmp(u->module_name, "Prelude") && ctx == g_prog->prelude_mod) continue;
    for (int j = 0; j < u->nnames; j++) {
      if (!strcmp(u->names[j], name)) {
        Module *tm = program_find_module(g_prog, u->module_name);
        if (tm && module_exports(tm, name)) {
          Blueprint *b = module_find_bp(tm, name);
          if (b) return b;
        }
      }
    }
  }
  if (g_prog->prelude_mod && g_prog->prelude_mod != ctx &&
      module_exports(g_prog->prelude_mod, name)) {
    Blueprint *b = module_find_bp(g_prog->prelude_mod, name);
    if (b) return b;
  }
  die_loc(loc, "unknown type '%s'", name);
  return NULL;
}

static Contract *lookup_contract(Module *ctx, const char *name, Loc loc) {
  Module *pm = NULL; const char *rest = NULL;
  if (split_module_alias(ctx, name, &pm, &rest)) {
    Contract *c = module_find_contract(pm, rest);
    if (c && module_exports(pm, rest)) return c;
    die_loc(loc, "unknown contract '%s'", name);
  }
  Contract *c = module_find_contract(ctx, name);
  if (c) return c;
  for (int i = 0; i < ctx->nuses; i++) {
    UseDecl *u = &ctx->uses[i];
    if (u->alias) continue;
    for (int j = 0; j < u->nnames; j++) {
      if (!strcmp(u->names[j], name)) {
        Module *tm = program_find_module(g_prog, u->module_name);
        if (tm && module_exports(tm, name)) {
          Contract *cc = module_find_contract(tm, name);
          if (cc) return cc;
        }
      }
    }
  }
  if (g_prog->prelude_mod && g_prog->prelude_mod != ctx &&
      module_exports(g_prog->prelude_mod, name)) {
    Contract *cc = module_find_contract(g_prog->prelude_mod, name);
    if (cc) return cc;
  }
  die_loc(loc, "unknown contract '%s'", name);
  return NULL;
}

static FuncDecl *lookup_func(Module *ctx, const char *name, Loc loc, int complain) {
  Module *pm = NULL; const char *rest = NULL;
  if (split_module_alias(ctx, name, &pm, &rest)) {
    FuncDecl *f = module_find_func(pm, rest);
    if (f && module_exports(pm, rest)) return f;
    if (complain) die_loc(loc, "unknown function '%s'", name);
    return NULL;
  }
  FuncDecl *f = module_find_func(ctx, name);
  if (f) return f;
  for (int i = 0; i < ctx->nuses; i++) {
    UseDecl *u = &ctx->uses[i];
    if (u->alias) continue;
    for (int j = 0; j < u->nnames; j++) {
      if (!strcmp(u->names[j], name)) {
        Module *tm = program_find_module(g_prog, u->module_name);
        if (tm && module_exports(tm, name)) {
          FuncDecl *ff = module_find_func(tm, name);
          if (ff) return ff;
        }
      }
    }
  }
  if (g_prog->prelude_mod && g_prog->prelude_mod != ctx &&
      module_exports(g_prog->prelude_mod, name)) {
    FuncDecl *ff = module_find_func(g_prog->prelude_mod, name);
    if (ff) return ff;
  }
  if (complain) die_loc(loc, "unknown function '%s'", name);
  return NULL;
}

static ConstDecl *lookup_const(Module *ctx, const char *name, Loc loc, int complain) {
  Module *pm = NULL; const char *rest = NULL;
  if (split_module_alias(ctx, name, &pm, &rest)) {
    ConstDecl *c = module_find_const(pm, rest);
    if (c && module_exports(pm, rest)) return c;
    if (complain) die_loc(loc, "unknown constant '%s'", name);
    return NULL;
  }
  ConstDecl *c = module_find_const(ctx, name);
  if (c) return c;
  for (int i = 0; i < ctx->nuses; i++) {
    UseDecl *u = &ctx->uses[i];
    if (u->alias) continue;
    for (int j = 0; j < u->nnames; j++) {
      if (!strcmp(u->names[j], name)) {
        Module *tm = program_find_module(g_prog, u->module_name);
        if (tm && module_exports(tm, name)) {
          ConstDecl *cc = module_find_const(tm, name);
          if (cc) return cc;
        }
      }
    }
  }
  if (g_prog->prelude_mod && g_prog->prelude_mod != ctx &&
      module_exports(g_prog->prelude_mod, name)) {
    ConstDecl *cc = module_find_const(g_prog->prelude_mod, name);
    if (cc) return cc;
  }
  if (complain) die_loc(loc, "unknown constant '%s'", name);
  return NULL;
}

static int variant_exported(Module *mod, VariantRef *v) {
  return module_exports(mod, v->name) || module_exports(mod, v->bp->name);
}

static VariantRef *lookup_variant(Module *ctx, const char *name, Loc loc, int complain) {
  Module *pm = NULL; const char *rest = NULL;
  const char *want = name;
  if (split_module_alias(ctx, name, &pm, &rest)) {
    want = rest;
    for (int i = 0; i < g_prog->nvariants; i++) {
      VariantRef *v = &g_prog->variants[i];
      if (v->bp->mod == pm && !strcmp(v->name, want) && variant_exported(pm, v))
        return v;
    }
    if (complain) die_loc(loc, "unknown constructor '%s'", name);
    return NULL;
  }
  /* local module first */
  for (int i = 0; i < g_prog->nvariants; i++) {
    VariantRef *v = &g_prog->variants[i];
    if (v->bp->mod == ctx && !strcmp(v->name, want)) return v;
  }
  for (int i = 0; i < ctx->nuses; i++) {
    UseDecl *u = &ctx->uses[i];
    if (u->alias) continue;
    Module *tm = program_find_module(g_prog, u->module_name);
    if (!tm) continue;
    for (int j = 0; j < g_prog->nvariants; j++) {
      VariantRef *v = &g_prog->variants[j];
      if (v->bp->mod == tm && !strcmp(v->name, want) && variant_exported(tm, v)) return v;
    }
  }
  if (g_prog->prelude_mod && g_prog->prelude_mod != ctx) {
    for (int j = 0; j < g_prog->nvariants; j++) {
      VariantRef *v = &g_prog->variants[j];
      if (v->bp->mod == g_prog->prelude_mod && !strcmp(v->name, want) &&
          variant_exported(g_prog->prelude_mod, v)) return v;
    }
  }
  if (complain) die_loc(loc, "unknown constructor '%s'", name);
  return NULL;
}

static Type *instantiate_bp(Blueprint *bp, Type **args, int nargs) {
  if (nargs != bp->ntparams) {
    /* fill defaults / report */
    Type **full = xcalloc((size_t)(bp->ntparams ? bp->ntparams : 1), sizeof(Type *));
    TypeEnv env = {0};
    for (int i = 0; i < bp->ntparams; i++) {
      Type *t = i < nargs ? args[i] : NULL;
      if (!t) {
        if (bp->tdefaults && bp->tdefaults[i]) {
          t = resolve_type_node(bp->mod, bp->tdefaults[i], &env);
        } else {
          die_loc(bp->loc, "type %s requires %d type arguments", bp->name, bp->ntparams);
        }
      }
      full[i] = t;
      env.names = xrealloc(env.names, sizeof(char *) * (size_t)(i + 1));
      env.types = xrealloc(env.types, sizeof(Type *) * (size_t)(i + 1));
      env.names[i] = bp->tparams[i];
      env.types[i] = t;
      env.n = i + 1;
    }
    Type *res = instantiate_bp(bp, full, bp->ntparams);
    free(full); free(env.names); free(env.types);
    return res;
  }
  if (bp->ntparams == 0 && bp->base_inst) return bp->base_inst;
  Type *t = type_new(bp->is_choice ? TY_CHOICE : TY_RECORD);
  t->bp = bp;
  t->ntargs = nargs;
  if (bp->ntparams == 0) bp->base_inst = t;
  if (nargs) {
    t->targs = xmalloc(sizeof(Type *) * (size_t)nargs);
    for (int i = 0; i < nargs; i++) t->targs[i] = args[i];
  }
  TypeEnv env = {0};
  env.n = bp->ntparams;
  if (env.n) {
    env.names = xmalloc(sizeof(char *) * (size_t)env.n);
    env.types = xmalloc(sizeof(Type *) * (size_t)env.n);
    for (int i = 0; i < env.n; i++) {
      env.names[i] = bp->tparams[i];
      env.types[i] = args[i];
    }
  }
  if (!bp->is_choice) {
    t->nfields = bp->nfields;
    t->fields = xcalloc((size_t)(bp->nfields ? bp->nfields : 1), sizeof(Field));
    for (int i = 0; i < bp->nfields; i++) {
      t->fields[i].name = bp->fields[i].name;
      t->fields[i].type = resolve_type_node(bp->mod, bp->fields[i].type, &env);
      t->fields[i].index = i;
    }
  } else {
    t->nvariants = bp->nvariants;
    t->variants = xcalloc((size_t)(bp->nvariants ? bp->nvariants : 1), sizeof(Variant));
    for (int i = 0; i < bp->nvariants; i++) {
      RawVariant *rv = &bp->variants[i];
      Variant *v = &t->variants[i];
      v->name = rv->name;
      v->tag = i;
      v->nfields = rv->nfields;
      v->fields = xcalloc((size_t)(rv->nfields ? rv->nfields : 1), sizeof(Field));
      for (int j = 0; j < rv->nfields; j++) {
        v->fields[j].name = rv->fields[j].name;
        v->fields[j].type = resolve_type_node(bp->mod, rv->fields[j].type, &env);
        v->fields[j].index = j;
      }
    }
  }
  free(env.names); free(env.types);
  return t;
}

static Type *bp_instantiate_fresh(Blueprint *bp, Type ***out_args, int *out_nargs) {
  int n = bp->ntparams;
  Type **args = xcalloc((size_t)(n ? n : 1), sizeof(Type *));
  TypeEnv env = {0};
  for (int i = 0; i < n; i++) {
    Type *def = NULL;
    if (bp->tdefaults && bp->tdefaults[i]) {
      /* tentatively resolve default with previous params; may itself refer to later? */
      def = resolve_type_node(bp->mod, bp->tdefaults[i], &env);
    }
    args[i] = type_var(bp->tparams[i], def);
    env.names = xrealloc(env.names, sizeof(char *) * (size_t)(i + 1));
    env.types = xrealloc(env.types, sizeof(Type *) * (size_t)(i + 1));
    env.names[i] = bp->tparams[i];
    env.types[i] = args[i];
    env.n = i + 1;
  }
  free(env.names); free(env.types);
  if (out_args) *out_args = args;
  if (out_nargs) *out_nargs = n;
  Type *t = instantiate_bp(bp, args, n);
  return t;
}

static Blueprint *lookup_bp_complain(Module *ctx, const char *name, Loc loc) {
  return lookup_bp(ctx, name, loc);
}

static Type *resolve_type_node(Module *mod, Node *n, TypeEnv *env) {
  if (!n) die_loc((Loc){mod->path, 0, 0}, "missing type");
  if (env) {
    for (int i = env->n - 1; i >= 0; i--)
      if (!strcmp(env->names[i], n->kind == N_SYM ? n->str : "")) return env->types[i];
  }
  if (n->kind == N_LIST && n->nkids == 0) return ty_unit;
  if (n->kind == N_SYM) {
    const char *s = n->str;
    if (!strcmp(s, "Int")) return ty_int;
    if (!strcmp(s, "U64")) return ty_u64;
    if (!strcmp(s, "Bool")) return ty_bool;
    if (!strcmp(s, "Float")) return ty_float;
    if (!strcmp(s, "Char")) return ty_char;
    if (!strcmp(s, "Text")) return ty_text;
    if (!strcmp(s, "Unit") || !strcmp(s, "()")) return ty_unit;
    if (!strcmp(s, "Never")) return ty_never;
    Blueprint *bp = lookup_bp(mod, s, n->loc);
    if (bp->ntparams == 0) return instantiate_bp(bp, NULL, 0);
    /* instantiate missing params with fresh or defaults; error for required */
    Type **args = xcalloc((size_t)bp->ntparams, sizeof(Type *));
    TypeEnv e2 = {0};
    for (int i = 0; i < bp->ntparams; i++) {
      if (bp->tdefaults && bp->tdefaults[i])
        args[i] = resolve_type_node(bp->mod, bp->tdefaults[i], &e2);
      else die_loc(n->loc, "type %s requires type arguments", s);
      e2.names = xrealloc(e2.names, sizeof(char *) * (size_t)(i + 1));
      e2.types = xrealloc(e2.types, sizeof(Type *) * (size_t)(i + 1));
      e2.names[i] = bp->tparams[i]; e2.types[i] = args[i]; e2.n = i + 1;
    }
    free(e2.names); free(e2.types);
    Type *t = instantiate_bp(bp, args, bp->ntparams);
    free(args);
    return t;
  }
  if (n->kind != N_LIST || n->nkids == 0 || n->kids[0]->kind != N_SYM)
    die_loc(n->loc, "malformed type expression");
  const char *h = n->kids[0]->str;
  if (!strcmp(h, "List")) {
    if (n->nkids != 2) die_loc(n->loc, "List expects one type argument");
    return type_list(resolve_type_node(mod, n->kids[1], env));
  }
  if (!strcmp(h, "Task")) {
    if (n->nkids != 2) die_loc(n->loc, "Task expects one type argument");
    return type_task(resolve_type_node(mod, n->kids[1], env));
  }
  if (!strcmp(h, "view")) {
    if (n->nkids != 2) die_loc(n->loc, "view expects one type argument");
    return type_view(resolve_type_node(mod, n->kids[1], env));
  }
  if (!strcmp(h, "edit")) {
    if (n->nkids != 2) die_loc(n->loc, "edit expects one type argument");
    return type_edit(resolve_type_node(mod, n->kids[1], env));
  }
  if (!strcmp(h, "take")) {
    if (n->nkids != 2) die_loc(n->loc, "take expects one type argument");
    return resolve_type_node(mod, n->kids[1], env);
  }
  if (!strcmp(h, "Cane")) {
    if (n->nkids < 4 || !node_is_sym(n->kids[2], "->"))
      die_loc(n->loc, "malformed Cane type");
    Node *pn = n->kids[1];
    if (pn->kind != N_LIST) die_loc(pn->loc, "Cane parameter types must be a list");
    Type **params = xcalloc((size_t)(pn->nkids ? pn->nkids : 1), sizeof(Type *));
    for (int i = 0; i < pn->nkids; i++)
      params[i] = resolve_type_node(mod, pn->kids[i], env);
    Type *ret = resolve_type_node(mod, n->kids[3], env);
    Type *t = type_closure(params, pn->nkids, ret);
    free(params);
    return t;
  }
  Blueprint *bp = lookup_bp(mod, h, n->loc);
  int nargs = n->nkids - 1;
  Type **args = xcalloc((size_t)(bp->ntparams ? bp->ntparams : 1), sizeof(Type *));
  TypeEnv e2 = {0};
  for (int i = 0; i < bp->ntparams; i++) {
    if (i < nargs) {
      args[i] = resolve_type_node(mod, n->kids[1 + i], env);
    } else if (bp->tdefaults && bp->tdefaults[i]) {
      args[i] = resolve_type_node(bp->mod, bp->tdefaults[i], &e2);
    } else {
      die_loc(n->loc, "type %s expects %d arguments, got %d", bp->name, bp->ntparams, nargs);
    }
    e2.names = xrealloc(e2.names, sizeof(char *) * (size_t)(i + 1));
    e2.types = xrealloc(e2.types, sizeof(Type *) * (size_t)(i + 1));
    e2.names[i] = bp->tparams[i]; e2.types[i] = args[i]; e2.n = i + 1;
  }
  if (nargs > bp->ntparams)
    die_loc(n->loc, "type %s expects %d arguments, got %d", bp->name, bp->ntparams, nargs);
  free(e2.names); free(e2.types);
  Type *t = instantiate_bp(bp, args, bp->ntparams);
  free(args);
  return t;
}

static int type_contains_var(Type *t, Type *v) {
  t = type_resolve(t);
  if (!t) return 0;
  if (t == v) return 1;
  if (t->kind == TY_VAR) return 0;
  switch (t->kind) {
    case TY_LIST: case TY_VIEW: case TY_EDIT: case TY_TASK:
      return type_contains_var(t->elem, v);
    case TY_CLOSURE:
      for (int i = 0; i < t->ncparams; i++)
        if (type_contains_var(t->cparams[i], v)) return 1;
      return type_contains_var(t->cret, v);
    case TY_RECORD: case TY_CHOICE:
      for (int i = 0; i < t->ntargs; i++)
        if (type_contains_var(t->targs[i], v)) return 1;
      return 0;
    default: return 0;
  }
}

static void type_unify(Type *a, Type *b, Loc loc, const char *ctx) {
  a = type_resolve(a); b = type_resolve(b);
  if (a == b) return;
  if (a->kind == TY_NEVER || b->kind == TY_NEVER) return;
  if (a->kind == TY_VAR) {
    if (type_contains_var(b, a))
      die_loc(loc, "%s: recursive type unification (?%d with itself)", ctx ? ctx : "type error", a->varid);
    a->bound = b;
    if (b->kind == TY_VAR && !b->default_type && a->default_type) b->default_type = a->default_type;
    return;
  }
  if (b->kind == TY_VAR) {
    if (type_contains_var(a, b))
      die_loc(loc, "%s: recursive type unification (?%d with itself)", ctx ? ctx : "type error", b->varid);
    b->bound = a;
    if (a->kind == TY_VAR && !a->default_type && b->default_type) a->default_type = b->default_type;
    return;
  }
  if (a->kind != b->kind) {
    char *an = type_name(a), *bn = type_name(b);
    die_loc(loc, "%s: type mismatch: expected %s, got %s", ctx ? ctx : "type error", an, bn);
  }
  switch (a->kind) {
    case TY_LIST: case TY_VIEW: case TY_EDIT: case TY_TASK:
      type_unify(a->elem, b->elem, loc, ctx); break;
    case TY_CLOSURE:
      if (a->ncparams != b->ncparams)
        die_loc(loc, "%s: closure arity mismatch", ctx ? ctx : "type error");
      for (int i = 0; i < a->ncparams; i++)
        type_unify(a->cparams[i], b->cparams[i], loc, ctx);
      type_unify(a->cret, b->cret, loc, ctx);
      break;
    case TY_RECORD: case TY_CHOICE:
      if (a->bp != b->bp) {
        char *an = type_name(a), *bn = type_name(b);
        die_loc(loc, "%s: type mismatch: expected %s, got %s", ctx ? ctx : "type error", an, bn);
      }
      for (int i = 0; i < a->ntargs && i < b->ntargs; i++)
        type_unify(a->targs[i], b->targs[i], loc, ctx);
      break;
    case TY_VAR:
      break;
    default: break;
  }
}

static void type_finalize_var(Type *v, Loc loc, const char *ctx) {
  v = type_resolve(v);
  if (v->kind == TY_VAR) {
    if (v->default_type) {
      v->bound = v->default_type;
    } else {
      die_loc(loc, "%s: cannot infer generic type parameter", ctx ? ctx : "type error");
    }
  }
}

static int type_is_copy(Type *t) {
  t = type_resolve(t);
  if (!t) return 0;
  switch (t->kind) {
    case TY_UNIT: case TY_INT: case TY_U64: case TY_BOOL: case TY_FLOAT:
    case TY_CHAR: case TY_TEXT: case TY_VIEW: case TY_EDIT:
    case TY_CLOSURE: case TY_NEVER: case TY_VAR:
      return 1;
    case TY_TASK: return 1;
    case TY_LIST: return 0;
    case TY_RECORD: case TY_CHOICE:
      return t->bp && t->bp->is_copy;
  }
  return 0;
}

static Type *type_base(Type *t) {
  t = type_resolve(t);
  if (t && (t->kind == TY_VIEW || t->kind == TY_EDIT)) return type_resolve(t->elem);
  return t;
}

static int type_is_viewish(Type *t) {
  t = type_resolve(t);
  return t && (t->kind == TY_VIEW || t->kind == TY_EDIT);
}

/* ------------------------------------------------------------------ */
/* Typed expression AST                                                */
/* ------------------------------------------------------------------ */

/* ------------------------------------------------------------------ */
/* Native code emitter                                                 */
/* ------------------------------------------------------------------ */

enum Reg {
  R_AX = 0, R_CX = 1, R_DX = 2, R_BX = 3, R_SP = 4, R_BP = 5,
  R_SI = 6, R_DI = 7, R_8 = 8, R_9 = 9, R_10 = 10, R_11 = 11,
  R_12 = 12, R_13 = 13, R_14 = 14, R_15 = 15
};

#define CC_E 4
#define CC_NE 5
#define CC_B 2
#define CC_AE 3
#define CC_A 7
#define CC_BE 6
#define CC_O 0
#define CC_NO 1
#define CC_L 12
#define CC_GE 13
#define CC_LE 14
#define CC_G 15

static Buf g_code, g_data;
static size_t g_bss_size;
static int g_pic_mode;
typedef struct AsmLabel { int kind; /* -1 unbound, 0 code, 1 data, 2 bss */ size_t off; } AsmLabel;
static AsmLabel *g_labels;
static char **g_label_names;
static int g_nlabels;
typedef struct Fixup {
  int kind; /* 0 abs64 in code, 1 rel32 in code, 2 abs64 in data */
  size_t off;
  int label;
  int addend;
} Fixup;
static Fixup *g_fixups;
static int g_nfixups;

static int *g_label_lines;
static int asm_new_label_impl(void) {
  g_labels = xrealloc(g_labels, sizeof(AsmLabel) * (size_t)(g_nlabels + 1));
  g_labels[g_nlabels].kind = -1;
  g_labels[g_nlabels].off = 0;
  g_label_names = xrealloc(g_label_names, sizeof(char *) * (size_t)(g_nlabels + 1));
  g_label_names[g_nlabels] = NULL;
  g_label_lines = xrealloc(g_label_lines, sizeof(int) * (size_t)(g_nlabels + 1));
  g_label_lines[g_nlabels] = 0;
  return g_nlabels++;
}
static void label_set_name(int l, const char *name) {
  if (l < 0 || l >= g_nlabels) return;
  if (g_label_names[l]) return;
  g_label_names[l] = xstrdup(name);
}
static const char *label_get_name(int l) {
  if (l < 0 || l >= g_nlabels) return NULL;
  return g_label_names[l];
}
static int asm_new_label_at(int line) {
  int id = asm_new_label_impl();
  g_label_lines[id] = line;
  return id;
}
#define asm_new_label() asm_new_label_at(__LINE__)
static void asm_bind_code(int l) { g_labels[l].kind = 0; g_labels[l].off = g_code.len; }
static void asm_bind_data(int l) { g_labels[l].kind = 1; g_labels[l].off = g_data.len; }
static void asm_bind_bss(int l, size_t align, size_t size) {
  if (align > 1 && (g_bss_size % align)) g_bss_size += align - (g_bss_size % align);
  g_labels[l].kind = 2;
  g_labels[l].off = g_bss_size;
  g_bss_size += size;
}
static void add_fixup(int kind, size_t off, int label, int addend) {
  g_fixups = xrealloc(g_fixups, sizeof(Fixup) * (size_t)(g_nfixups + 1));
  g_fixups[g_nfixups].kind = kind;
  g_fixups[g_nfixups].off = off;
  g_fixups[g_nfixups].label = label;
  g_fixups[g_nfixups].addend = addend;
  g_nfixups++;
}

static void e8(uint8_t b) { buf_putn(&g_code, (char *)&b, 1); }
static void e32(uint32_t v) { buf_putn(&g_code, (char *)&v, 4); }
static void e64(uint64_t v) { buf_putn(&g_code, (char *)&v, 8); }
static void e_rex(int w, int r, int x, int b) {
  uint8_t p = 0x40;
  if (w) p |= 8;
  if (r) p |= 4;
  if (x) p |= 2;
  if (b) p |= 1;
  if (p != 0x40) e8(p);
}
static void e_modrm_mem(int reg, int base, int32_t disp) {
  /* Always use mod=10 disp32; SIB for RSP/R12. */
  int b3 = base & 7;
  uint8_t modrm = (uint8_t)(0x80 | ((reg & 7) << 3) | b3);
  e8(modrm);
  if (b3 == 4) e8(0x24);
  e32((uint32_t)disp);
}
static void emit_mov_rr(int dst, int src) {
  e_rex(1, src >= 8, 0, dst >= 8);
  e8(0x89);
  e8((uint8_t)(0xC0 | ((src & 7) << 3) | (dst & 7)));
}
static void emit_mov_rr32(int dst, int src) {
  e_rex(0, src >= 8, 0, dst >= 8);
  e8(0x89);
  e8((uint8_t)(0xC0 | ((src & 7) << 3) | (dst & 7)));
}
static void emit_mov_r_imm64(int dst, uint64_t imm) {
  e_rex(1, 0, 0, dst >= 8);
  e8((uint8_t)(0xB8 + (dst & 7)));
  e64(imm);
}
static void emit_mov_r_imm32(int dst, uint32_t imm) {
  e_rex(0, 0, 0, dst >= 8);
  e8((uint8_t)(0xB8 + (dst & 7)));
  e32(imm);
}
static void emit_mov_r_imm_sext32(int dst, int32_t imm) {
  /* mov r64, imm32 sign-extended (7 bytes vs 10-byte movabs) */
  e_rex(1, 0, 0, dst >= 8);
  e8(0xC7);
  e8((uint8_t)(0xC0 | (dst & 7)));
  e32((uint32_t)imm);
}
static void emit_mov_r_label(int dst, int label, int addend) {
  if (g_pic_mode) {
    /* lea dst, [rip + disp32] -- position-independent label address */
    e_rex(1, dst >= 8, 0, 0);
    e8(0x8D);
    e8((uint8_t)(((dst & 7) << 3) | 5));
    size_t off = g_code.len;
    e32(0);
    add_fixup(1, off, label, addend);
    return;
  }
  e_rex(1, 0, 0, dst >= 8);
  e8((uint8_t)(0xB8 + (dst & 7)));
  size_t off = g_code.len;
  e64(0);
  add_fixup(0, off, label, addend);
}
static void emit_lea_label(int dst, int label, int addend) {
  /* mov dst, imm64(label) -- absolute address materialization */
  emit_mov_r_label(dst, label, addend);
}
static void emit_mov_r_mem(int dst, int base, int32_t disp) {
  e_rex(1, dst >= 8, 0, base >= 8);
  e8(0x8B);
  e_modrm_mem(dst, base, disp);
}
static void emit_mov_mem_r(int base, int32_t disp, int src) {
  e_rex(1, src >= 8, 0, base >= 8);
  e8(0x89);
  e_modrm_mem(src, base, disp);
}
static void emit_mov_r_mem_index(int dst, int base, int index, int scale_bits, int32_t disp) {
  e_rex(1, dst >= 8, index >= 8, base >= 8);
  e8(0x8B);
  e8((uint8_t)(0x80 | ((dst & 7) << 3) | 4));
  e8((uint8_t)(((scale_bits & 3) << 6) | ((index & 7) << 3) | (base & 7)));
  e32((uint32_t)disp);
}
static void emit_mov_mem_index_r(int base, int index, int scale_bits, int32_t disp, int src) {
  e_rex(1, src >= 8, index >= 8, base >= 8);
  e8(0x89);
  e8((uint8_t)(0x80 | ((src & 7) << 3) | 4));
  e8((uint8_t)(((scale_bits & 3) << 6) | ((index & 7) << 3) | (base & 7)));
  e32((uint32_t)disp);
}
static void emit_mov_mem_imm32(int base, int32_t disp, int32_t imm) {
  e_rex(1, 0, 0, base >= 8);
  e8(0xC7);
  e_modrm_mem(0, base, disp);
  e32((uint32_t)imm);
}
static void emit_lea(int dst, int base, int32_t disp) {
  e_rex(1, dst >= 8, 0, base >= 8);
  e8(0x8D);
  e_modrm_mem(dst, base, disp);
}
static void emit_movzx_r8(int dst, int base, int32_t disp) {
  e_rex(1, dst >= 8, 0, base >= 8);
  e8(0x0F); e8(0xB6);
  e_modrm_mem(dst, base, disp);
}
static void emit_mov_mem8_r(int base, int32_t disp, int src) {
  int need_rex = (base >= 8) || (src >= 8) || (src >= 4);
  if (need_rex) e_rex(0, src >= 8, 0, base >= 8);
  e8(0x88);
  e_modrm_mem(src, base, disp);
}
static void emit_mov_mem_imm8(int base, int32_t disp, uint8_t imm) {
  if (base >= 8) e_rex(0, 0, 0, 1);
  e8(0xC6);
  e_modrm_mem(0, base, disp);
  e8(imm);
}
static void emit_alu_rr_op(uint8_t op, int dst, int src) {
  e_rex(1, src >= 8, 0, dst >= 8);
  e8(op);
  e8((uint8_t)(0xC0 | ((src & 7) << 3) | (dst & 7)));
}
static void emit_add_rr(int dst, int src) { emit_alu_rr_op(0x01, dst, src); }
static void emit_sub_rr(int dst, int src) { emit_alu_rr_op(0x29, dst, src); }
static void emit_and_rr(int dst, int src) { emit_alu_rr_op(0x21, dst, src); }
static void emit_or_rr(int dst, int src) { emit_alu_rr_op(0x09, dst, src); }
static void emit_xor_rr(int dst, int src) { emit_alu_rr_op(0x31, dst, src); }
static void emit_cmp_rr(int dst, int src) { emit_alu_rr_op(0x39, dst, src); }
static void emit_test_rr(int dst, int src) { emit_alu_rr_op(0x85, dst, src); }
static void emit_alu_r_imm32(int ext, int reg, int32_t imm) {
  e_rex(1, 0, 0, reg >= 8);
  e8(0x81);
  e8((uint8_t)(0xC0 | ((ext & 7) << 3) | (reg & 7)));
  e32((uint32_t)imm);
}
static void emit_add_imm(int reg, int32_t imm) { emit_alu_r_imm32(0, reg, imm); }
static void emit_sub_imm(int reg, int32_t imm) { emit_alu_r_imm32(5, reg, imm); }
static void emit_and_imm(int reg, int32_t imm) { emit_alu_r_imm32(4, reg, imm); }
static void emit_or_imm(int reg, int32_t imm) { emit_alu_r_imm32(1, reg, imm); }
static void emit_cmp_imm(int reg, int32_t imm) { emit_alu_r_imm32(7, reg, imm); }
static void emit_sub_rsp(int32_t n) { emit_alu_r_imm32(5, R_SP, n); }
static void emit_add_rsp(int32_t n) { emit_alu_r_imm32(0, R_SP, n); }
static void emit_imul_rr(int dst, int src) {
  e_rex(1, dst >= 8, 0, src >= 8);
  e8(0x0F); e8(0xAF);
  e8((uint8_t)(0xC0 | ((dst & 7) << 3) | (src & 7)));
}
static void emit_neg_r(int reg) {
  e_rex(1, 0, 0, reg >= 8);
  e8(0xF7);
  e8((uint8_t)(0xD8 | (reg & 7)));
}
static void emit_div_r(int reg, int is_signed) {
  if (is_signed) { e8(0x48); e8(0x99); }
  else { emit_xor_rr(R_DX, R_DX); }
  e_rex(1, 0, 0, reg >= 8);
  e8(0xF7);
  e8((uint8_t)(0xF8 | (reg & 7)));
}
static void emit_mul_r(int reg) {
  /* Unsigned multiply: RDX:RAX = RAX * reg. */
  e_rex(1, 0, 0, reg >= 8);
  e8(0xF7);
  e8((uint8_t)(0xE0 | (reg & 7)));
}
static void emit_shl_imm(int reg, uint8_t imm) {
  e_rex(1, 0, 0, reg >= 8);
  e8(0xC1);
  e8((uint8_t)(0xE0 | (reg & 7)));
  e8(imm);
}
static void emit_shr_imm(int reg, uint8_t imm) {
  e_rex(1, 0, 0, reg >= 8);
  e8(0xC1);
  e8((uint8_t)(0xE8 | (reg & 7)));
  e8(imm);
}
static void emit_shl_cl(int reg) {
  e_rex(1, 0, 0, reg >= 8);
  e8(0xD3);
  e8((uint8_t)(0xE0 | (reg & 7)));
}
static void emit_shr_cl(int reg) {
  e_rex(1, 0, 0, reg >= 8);
  e8(0xD3);
  e8((uint8_t)(0xE8 | (reg & 7)));
}
static void emit_push(int reg) {
  if (reg >= 8) e8(0x41);
  e8((uint8_t)(0x50 + (reg & 7)));
}
static void emit_pop(int reg) {
  if (reg >= 8) e8(0x41);
  e8((uint8_t)(0x58 + (reg & 7)));
}
static void emit_ret(void) { e8(0xC3); }
static void emit_call_label(int label) {
  e8(0xE8);
  size_t off = g_code.len;
  e32(0);
  add_fixup(1, off, label, 0);
}
static void emit_jmp_label(int label) {
  e8(0xE9);
  size_t off = g_code.len;
  e32(0);
  add_fixup(1, off, label, 0);
}
static void emit_jcc_label(int cc, int label) {
  e8(0x0F);
  e8((uint8_t)(0x80 + cc));
  size_t off = g_code.len;
  e32(0);
  add_fixup(1, off, label, 0);
}
static void emit_call_reg(int reg) {
  if (reg >= 8) e8(0x41);
  e8(0xFF);
  e8((uint8_t)(0xD0 | (reg & 7)));
}
static void emit_setcc_al(int cc) { e8(0x0F); e8((uint8_t)(0x90 + cc)); e8(0xC0); }
static void emit_movzx_eax_al(void) { e8(0x0F); e8(0xB6); e8(0xC0); }
static void emit_xor_eax_eax(void) { e8(0x31); e8(0xC0); }
static void emit_syscall(void) { e8(0x0F); e8(0x05); }
static void emit_hlt(void) { e8(0xF4); }
static void emit_leave_ret(void) { e8(0xC9); e8(0xC3); }
static void emit_rep_movsb(void) { e8(0xF3); e8(0xA4); }
static void emit_rep_movsq(void) { e8(0xF3); e8(0x48); e8(0xA5); }
static void emit_cld(void) { e8(0xFC); }
static void emit_lock_xadd_mem_reg(int base, int32_t disp, int reg) {
  e8(0xF0);
  e_rex(1, reg >= 8, 0, base >= 8);
  e8(0x0F); e8(0xC1);
  e_modrm_mem(reg, base, disp);
}
static void emit_lock_add_mem_reg(int base, int32_t disp, int reg) {
  e8(0xF0);
  e_rex(1, reg >= 8, 0, base >= 8);
  e8(0x01);
  e_modrm_mem(reg, base, disp);
}
static void emit_xchg_mem_reg(int base, int32_t disp, int reg) {
  e_rex(1, reg >= 8, 0, base >= 8);
  e8(0x87);
  e_modrm_mem(reg, base, disp);
}
static void emit_lock_xchg_mem_reg(int base, int32_t disp, int reg) {
  e8(0xF0);
  emit_xchg_mem_reg(base, disp, reg);
}
static void emit_lock_cmpxchg_mem_reg(int base, int32_t disp, int reg) {
  e8(0xF0);
  e_rex(1, reg >= 8, 0, base >= 8);
  e8(0x0F); e8(0xB1);
  e_modrm_mem(reg, base, disp);
}
static void emit_mfence(void) { e8(0x0F); e8(0xAE); e8(0xF0); }
static void emit_pause(void) { e8(0xF3); e8(0x90); }
static void emit_mov_mem16_r(int base, int32_t disp, int src) {
  /* mov word [base+disp], src16 */
  e8(0x66);
  if (base >= 8 || src >= 8) e_rex(0, src >= 8, 0, base >= 8);
  e8(0x89);
  e_modrm_mem(src, base, disp);
}
static void emit_movzx_r16(int dst, int base, int32_t disp) {
  e_rex(1, dst >= 8, 0, base >= 8);
  e8(0x0F); e8(0xB7);
  e_modrm_mem(dst, base, disp);
}
/* SSE helpers, using only xmm0/xmm1 */
static void emit_movq_xmm0_rax(void) { e8(0x66); e8(0x48); e8(0x0F); e8(0x6E); e8(0xC0); }
static void emit_movq_rax_xmm0(void) { e8(0x66); e8(0x48); e8(0x0F); e8(0x7E); e8(0xC0); }
static void emit_movq_xmm1_rax(void) { e8(0x66); e8(0x48); e8(0x0F); e8(0x6E); e8(0xC8); }
static void emit_movq_rax_xmm1(void) { e8(0x66); e8(0x48); e8(0x0F); e8(0x7E); e8(0xC8); }
static void emit_addsd(void) { e8(0xF2); e8(0x0F); e8(0x58); e8(0xC1); }
static void emit_subsd(void) { e8(0xF2); e8(0x0F); e8(0x5C); e8(0xC1); }
static void emit_mulsd(void) { e8(0xF2); e8(0x0F); e8(0x59); e8(0xC1); }
static void emit_divsd(void) { e8(0xF2); e8(0x0F); e8(0x5E); e8(0xC1); }
static void emit_ucomisd(void) { e8(0x66); e8(0x0F); e8(0x2E); e8(0xC1); }
static void emit_cvttsd2si_rax_xmm0(void) { e8(0xF2); e8(0x48); e8(0x0F); e8(0x2C); e8(0xC0); }
static void emit_cvtsi2sd_xmm1_rax(void) { e8(0xF2); e8(0x48); e8(0x0F); e8(0x2A); e8(0xC8); }
static void emit_cvtsi2sd_xmm0_rax(void) { e8(0xF2); e8(0x48); e8(0x0F); e8(0x2A); e8(0xC0); }
static void emit_movq_xmm_reg(int xmm, int reg) {
  e8(0x66);
  e8((uint8_t)(0x48 | (xmm >= 8 ? 4 : 0) | (reg >= 8 ? 1 : 0)));
  e8(0x0F); e8(0x6E);
  e8((uint8_t)(0xC0 | ((xmm & 7) << 3) | (reg & 7)));
}
static void emit_movq_reg_xmm(int reg, int xmm) {
  e8(0x66);
  e8((uint8_t)(0x48 | (xmm >= 8 ? 4 : 0) | (reg >= 8 ? 1 : 0)));
  e8(0x0F); e8(0x7E);
  e8((uint8_t)(0xC0 | ((xmm & 7) << 3) | (reg & 7)));
}
static void emit_sse_bin(uint8_t op, int dstx, int srcx) {
  e8(0xF2);
  if ((dstx >= 8) || (srcx >= 8)) e8((uint8_t)(0x40 | (dstx >= 8 ? 4 : 0) | (srcx >= 8 ? 1 : 0)));
  e8(0x0F); e8(op);
  e8((uint8_t)(0xC0 | ((dstx & 7) << 3) | (srcx & 7)));
}
static void emit_cvtsi2sd_xmm_rax(int xmm) {
  e8(0xF2);
  e8((uint8_t)(0x48 | (xmm >= 8 ? 4 : 0)));
  e8(0x0F); e8(0x2A);
  e8((uint8_t)(0xC0 | ((xmm & 7) << 3)));
}

/* data emission helpers */
static void d_align8(void) {
  while (g_data.len % 8) buf_putc(&g_data, 0);
}
static void d_u64(uint64_t v) { buf_putn(&g_data, (char *)&v, 8); }
static void d_label_ptr(int label) {
  d_align8();
  size_t off = g_data.len;
  d_u64(0);
  add_fixup(2, off, label, 0);
}
static int intern_text_label(const char *s, int len) {
  d_align8();
  int l = asm_new_label();
  asm_bind_data(l);
  d_u64((uint64_t)len);
  buf_putn(&g_data, s, (size_t)len);
  buf_putc(&g_data, 0);
  return l;
}

/* runtime labels and static data */
typedef struct PeImport { char *name; int iat; } PeImport;
static PeImport *g_pe_imports;
static int g_pe_nimports;
static int pe_import(const char *name) {
  for (int i = 0; i < g_pe_nimports; i++)
    if (!strcmp(g_pe_imports[i].name, name)) return g_pe_imports[i].iat;
  int lbl = asm_new_label();
  g_pe_imports = xrealloc(g_pe_imports, sizeof(PeImport) * (size_t)(g_pe_nimports + 1));
  g_pe_imports[g_pe_nimports].name = xstrdup(name);
  g_pe_imports[g_pe_nimports].iat = lbl;
  g_pe_nimports++;
  return lbl;
}
static void emit_win_begin(int stack_n) {
  int sz = 32 + 8 * stack_n;
  sz = (sz + 15) & ~15;
  emit_push(R_12);
  emit_mov_rr(R_12, R_SP);
  emit_and_imm(R_SP, -16);
  emit_sub_rsp(sz);
}
static void emit_win_call(int iat) {
  emit_mov_r_label(R_11, iat, 0);
  emit_mov_r_mem(R_11, R_11, 0);
  emit_call_reg(R_11);
  emit_mov_rr(R_SP, R_12);
  emit_pop(R_12);
}

typedef struct Runtime {
  int heap_cur, heap_end, small_cur, small_arena, task_count, task_array, argv_ptr, envp_ptr;
  int lbl_true, lbl_false, lbl_unit, lbl_problem_code, lbl_error_code;
  int lbl_invalid_int, lbl_panic_prefix, lbl_assert_msg, lbl_newline, lbl_empty;
  int lbl_bin_sh, lbl_dash_c, lbl_path, lbl_read_err, lbl_write_err, lbl_bounds_err;
  int lbl_overflow_err, lbl_divzero_err, lbl_shift_err;
  int alloc, int_to_text, float_to_text, text_concat_n, text_from_char, text_slice,
      text_eq, text_starts, text_ends, text_contains, text_split, text_trim, parse_float,
      win_thread_start, win_written, win_size,
      list_new, list_push, list_at, list_pop, list_clear, list_set, list_clone, range,
      println, panic, assert_fail, write_text, read_file, write_file,
      parse_int, problem_from_text, problem_new, problem_context,
      spawn, await_task, wait_all, thread_entry, token_new, token_cancel, token_cancelled,
      text_len, text_at, putc_err, system_exec, args, list_dir;
  int start_label;
} Runtime;

static Runtime RT;

static int g_debug_symbols;
/* Build mode tuning. Defaults preserve the standard optimized output. */
static int g_opt_level = 1;
static int g_frameless_enabled = 1;
static int g_fast_entry_enabled = 1;
static int g_compact_imm = 0;
static int g_hardened = 0;
typedef struct DebugFuncRec {
  int label;
  FuncInst *fn;
} DebugFuncRec;
static DebugFuncRec *g_dbg_funcs;
static int g_ndbg_funcs;
static void debug_record_func(int label, FuncInst *fn);
typedef struct LineRec {
  size_t off;
  const char *file;
  int line;
} LineRec;
static LineRec *g_line_recs;
static int g_nline_recs;
static void record_line(size_t off, Loc loc) {
  if (!g_debug_symbols || !loc.file || loc.line <= 0) return;
  if (g_nline_recs > 0 && g_line_recs[g_nline_recs - 1].off == off) {
    g_line_recs[g_nline_recs - 1].file = loc.file;
    g_line_recs[g_nline_recs - 1].line = loc.line;
    return;
  }
  g_line_recs = xrealloc(g_line_recs, sizeof(LineRec) * (size_t)(g_nline_recs + 1));
  g_line_recs[g_nline_recs].off = off;
  g_line_recs[g_nline_recs].file = loc.file;
  g_line_recs[g_nline_recs].line = loc.line;
  g_nline_recs++;
}
static int g_emit_object;
static int g_emit_shared;
static int g_emit_dll;
static char *g_object_module_name;
static Module *g_emit_module;
static int g_lbl_epfd;
static int *g_sym_labels;
static char **g_sym_names;
static int g_nsyms;
static void sym_record(int label, const char *name) {
  g_sym_labels = xrealloc(g_sym_labels, sizeof(int) * (size_t)(g_nsyms + 1));
  g_sym_names = xrealloc(g_sym_names, sizeof(char *) * (size_t)(g_nsyms + 1));
  g_sym_labels[g_nsyms] = label;
  g_sym_names[g_nsyms] = xstrdup(name);
  g_nsyms++;
}
static void debug_record_func(int label, FuncInst *fn) {
  g_dbg_funcs = xrealloc(g_dbg_funcs, sizeof(DebugFuncRec) * (size_t)(g_ndbg_funcs + 1));
  g_dbg_funcs[g_ndbg_funcs].label = label;
  g_dbg_funcs[g_ndbg_funcs].fn = fn;
  g_ndbg_funcs++;
}

static void emit_runtime(void) {
  RT.heap_cur = asm_new_label();
  asm_bind_bss(RT.heap_cur, 8, 8);
  RT.heap_end = asm_new_label();
  asm_bind_bss(RT.heap_end, 8, 8);
  RT.small_cur = asm_new_label();
  asm_bind_bss(RT.small_cur, 8, 8);
  RT.small_arena = asm_new_label();
  asm_bind_bss(RT.small_arena, 16, 272);
  RT.task_count = asm_new_label();
  asm_bind_bss(RT.task_count, 8, 8);
  RT.task_array = asm_new_label();
  asm_bind_bss(RT.task_array, 8, 8 * 65536);
  RT.argv_ptr = asm_new_label();
  asm_bind_bss(RT.argv_ptr, 8, 8);
  RT.envp_ptr = asm_new_label();
  asm_bind_bss(RT.envp_ptr, 8, 8);

  RT.lbl_true = intern_text_label("true", 4);
  RT.lbl_false = intern_text_label("false", 5);
  RT.lbl_unit = intern_text_label("()", 2);
  RT.lbl_problem_code = intern_text_label("problem", 7);
  RT.lbl_error_code = intern_text_label("error", 5);
  RT.lbl_invalid_int = intern_text_label("invalid integer", 15);
  RT.lbl_panic_prefix = intern_text_label("panic: ", 7);
  RT.lbl_assert_msg = intern_text_label("assertion failed\n", 17);
  RT.lbl_newline = intern_text_label("\n", 1);
  RT.lbl_empty = intern_text_label("", 0);
  RT.lbl_bin_sh = intern_text_label("/bin/sh", 7);
  RT.lbl_dash_c = intern_text_label("-c", 2);
  RT.lbl_path = intern_text_label("PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin", 65);
  RT.lbl_read_err = intern_text_label("read failed", 11);
  RT.lbl_write_err = intern_text_label("write failed", 12);
  RT.lbl_bounds_err = intern_text_label("bounds check failed", 19);
  RT.lbl_overflow_err = intern_text_label("arithmetic overflow/underflow", 29);
  RT.lbl_divzero_err = intern_text_label("division by zero", 16);
  RT.lbl_shift_err = intern_text_label("shift count out of range", 24);

  RT.alloc = asm_new_label();
  RT.int_to_text = asm_new_label();
  RT.float_to_text = asm_new_label();
  RT.text_concat_n = asm_new_label();
  RT.text_from_char = asm_new_label();
  RT.text_slice = asm_new_label();
  RT.text_eq = asm_new_label();
  RT.text_starts = asm_new_label();
  RT.text_ends = asm_new_label();
  RT.text_contains = asm_new_label();
  RT.text_split = asm_new_label();
  RT.text_trim = asm_new_label();
  RT.parse_float = asm_new_label();
  RT.list_new = asm_new_label();
  RT.list_push = asm_new_label();
  RT.list_at = asm_new_label();
  RT.list_pop = asm_new_label();
  RT.list_clear = asm_new_label();
  RT.list_set = asm_new_label();
  RT.list_clone = asm_new_label();
  RT.range = asm_new_label();
  RT.println = asm_new_label();
  RT.panic = asm_new_label();
  RT.assert_fail = asm_new_label();
  RT.write_text = asm_new_label();
  RT.read_file = asm_new_label();
  RT.write_file = asm_new_label();
  RT.parse_int = asm_new_label();
  RT.problem_from_text = asm_new_label();
  RT.problem_new = asm_new_label();
  RT.problem_context = asm_new_label();
  RT.spawn = asm_new_label();
  RT.await_task = asm_new_label();
  RT.wait_all = asm_new_label();
  RT.thread_entry = asm_new_label();
  RT.win_thread_start = asm_new_label();
  RT.win_written = asm_new_label();
  asm_bind_bss(RT.win_written, 8, 8);
  RT.win_size = asm_new_label();
  asm_bind_bss(RT.win_size, 8, 8);
  RT.token_new = asm_new_label();
  RT.token_cancel = asm_new_label();
  RT.token_cancelled = asm_new_label();
  RT.putc_err = asm_new_label();
  RT.text_len = asm_new_label();
  RT.text_at = asm_new_label();
  RT.system_exec = asm_new_label();
  RT.args = asm_new_label();
  RT.list_dir = asm_new_label();
  RT.start_label = asm_new_label();

  /* rt_alloc(rdi=size) -> rax */
  asm_bind_code(RT.alloc);
  if (!g_windows_target) {
    emit_add_imm(R_DI, 15);
    emit_and_imm(R_DI, -16);
    /* Small allocations come from a static arena in the already-faulted
       runtime BSS page, avoiding a first-touch heap page fault for tiny work. */
    int alloc_heap = asm_new_label(), alloc_retry = asm_new_label();
    emit_mov_r_label(R_10, RT.small_cur, 0);
    emit_mov_r_mem(R_AX, R_10, 0);
    asm_bind_code(alloc_retry);
    emit_mov_rr(R_CX, R_AX);
    emit_add_rr(R_CX, R_DI);
    emit_cmp_imm(R_CX, 256);
    emit_jcc_label(CC_A, alloc_heap);
    emit_lock_cmpxchg_mem_reg(R_10, 0, R_CX);
    emit_jcc_label(CC_NE, alloc_retry);
    emit_mov_r_label(R_11, RT.small_arena, 0);
    emit_add_imm(R_11, 15);
    emit_and_imm(R_11, -16);
    emit_add_rr(R_AX, R_11);
    emit_ret();
    asm_bind_code(alloc_heap);
    int alloc_have = asm_new_label();
    emit_mov_r_label(R_10, RT.heap_cur, 0);
    emit_mov_r_mem(R_AX, R_10, 0);
    emit_test_rr(R_AX, R_AX);
    emit_jcc_label(CC_NE, alloc_have);
    /* Lazy heap initialization for shared libraries (programs init in _start). */
    emit_sub_rsp(8);
    emit_mov_mem_r(R_SP, 0, R_DI);
    emit_mov_r_imm32(R_AX, 9); /* mmap 256 MiB */
    emit_xor_rr(R_DI, R_DI);
    emit_mov_r_imm32(R_SI, 1073741824);
    emit_mov_r_imm32(R_DX, 3);
    emit_mov_r_imm32(R_10, 0x22);
    emit_mov_r_imm64(R_8, (uint64_t)-1);
    emit_xor_rr(R_9, R_9);
    emit_syscall();
    emit_mov_r_label(R_10, RT.heap_cur, 0);
    emit_mov_mem_r(R_10, 0, R_AX);
    emit_mov_rr(R_DX, R_AX);
    emit_mov_r_imm32(R_CX, 1073741824);
    emit_add_rr(R_DX, R_CX);
    emit_mov_r_label(R_11, RT.heap_end, 0);
    emit_mov_mem_r(R_11, 0, R_DX);
    emit_mov_r_mem(R_DI, R_SP, 0);
    emit_add_rsp(8);
    asm_bind_code(alloc_have);
    emit_mov_rr(R_AX, R_DI);
    emit_mov_r_label(R_10, RT.heap_cur, 0);
    emit_lock_xadd_mem_reg(R_10, 0, R_AX);
    emit_mov_rr(R_DX, R_AX);
    emit_mov_r_label(R_11, RT.heap_end, 0);
    emit_mov_r_mem(R_8, R_11, 0);
    emit_add_rr(R_DX, R_DI);
    emit_mov_rr(R_AX, R_AX);
    emit_ret();
  } else {
    int iat = pe_import("VirtualAlloc");
    emit_mov_rr(R_DX, R_DI);
    emit_win_begin(0);
    emit_mov_r_imm32(R_CX, 0);
    emit_mov_r_imm32(R_8, 0x3000);
    emit_mov_r_imm32(R_9, 0x04);
    emit_win_call(iat);
    emit_ret();
  }

  /* rt_text_len(rdi=text) -> rax */
  asm_bind_code(RT.text_len);
  emit_mov_r_mem(R_AX, R_DI, 0);
  emit_ret();

  /* rt_int_to_text(rdi=int) -> Text */
  asm_bind_code(RT.int_to_text);
  emit_push(R_BX); emit_push(R_12); emit_push(R_13); emit_push(R_14);
  emit_sub_rsp(48);
  emit_mov_rr(R_8, R_DI);
  emit_xor_rr(R_9, R_9); /* neg flag */
  emit_test_rr(R_8, R_8);
  int it_pos = asm_new_label();
  emit_jcc_label(CC_GE, it_pos);
  emit_mov_r_imm32(R_9, 1);
  emit_neg_r(R_8);
  asm_bind_code(it_pos);
  emit_lea(R_10, R_SP, 47);
  emit_mov_rr(R_11, R_10);
  emit_mov_rr(R_AX, R_8);
  int it_nz = asm_new_label(), it_loop = asm_new_label(), it_done = asm_new_label();
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_NE, it_nz);
  emit_sub_imm(R_10, 1);
  emit_mov_mem_imm8(R_10, 0, '0');
  emit_jmp_label(it_done);
  asm_bind_code(it_nz);
  asm_bind_code(it_loop);
  emit_xor_rr(R_DX, R_DX);
  emit_mov_r_imm32(R_CX, 10);
  emit_div_r(R_CX, 0);
  emit_add_imm(R_DX, '0');
  emit_sub_imm(R_10, 1);
  emit_mov_mem8_r(R_10, 0, R_DX);
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_NE, it_loop);
  asm_bind_code(it_done);
  emit_test_rr(R_9, R_9);
  int it_nosign = asm_new_label();
  emit_jcc_label(CC_E, it_nosign);
  emit_sub_imm(R_10, 1);
  emit_mov_mem_imm8(R_10, 0, '-');
  asm_bind_code(it_nosign);
  emit_mov_rr(R_12, R_10);       /* src ptr */
  emit_mov_rr(R_13, R_11);
  emit_sub_rr(R_13, R_12);       /* len */
  emit_mov_rr(R_DI, R_13);
  emit_add_imm(R_DI, 9);
  emit_call_label(RT.alloc);
  emit_mov_rr(R_BX, R_AX);
  emit_mov_mem_r(R_BX, 0, R_13);
  emit_lea(R_DI, R_BX, 8);
  emit_mov_rr(R_SI, R_12);
  emit_mov_rr(R_CX, R_13);
  emit_cld();
  emit_rep_movsb();
  emit_mov_mem_imm8(R_DI, 0, 0);
  emit_mov_rr(R_AX, R_BX);
  emit_add_rsp(48);
  emit_pop(R_14); emit_pop(R_13); emit_pop(R_12); emit_pop(R_BX);
  emit_ret();

  /* rt_float_to_text(rdi=double bits) -> Text (decimal, trailing zeros trimmed) */
  asm_bind_code(RT.float_to_text);
  emit_push(R_BX); emit_push(R_12); emit_push(R_13); emit_push(R_14); emit_push(R_15);
  emit_xor_rr(R_12, R_12); /* sign */
  emit_mov_rr(R_AX, R_DI);
  emit_shr_imm(R_AX, 63);
  emit_test_rr(R_AX, R_AX);
  int ft_positive = asm_new_label(), ft_gotbits = asm_new_label();
  emit_jcc_label(CC_E, ft_positive);
  emit_mov_r_imm32(R_12, 1);
  emit_mov_r_imm64(R_CX, 0x7fffffffffffffffULL);
  emit_mov_rr(R_AX, R_DI);
  emit_and_rr(R_AX, R_CX);
  emit_jmp_label(ft_gotbits);
  asm_bind_code(ft_positive);
  emit_mov_rr(R_AX, R_DI);
  asm_bind_code(ft_gotbits);
  emit_movq_xmm0_rax();
  emit_cvttsd2si_rax_xmm0();
  emit_mov_rr(R_14, R_AX); /* int part */
  emit_cvtsi2sd_xmm1_rax();
  emit_sse_bin(0x5C, 0, 1); /* subsd xmm0, xmm1 */
  double million = 1000000.0, half = 0.5;
  uint64_t mb, hb;
  memcpy(&mb, &million, 8);
  memcpy(&hb, &half, 8);
  emit_mov_r_imm64(R_AX, mb);
  emit_movq_xmm_reg(2, R_AX);
  emit_sse_bin(0x59, 0, 2); /* mulsd */
  emit_mov_r_imm64(R_AX, hb);
  emit_movq_xmm_reg(2, R_AX);
  emit_sse_bin(0x58, 0, 2); /* addsd 0.5 */
  emit_cvttsd2si_rax_xmm0();
  emit_mov_rr(R_13, R_AX); /* frac6 */
  int ft_fixcarry = asm_new_label();
  emit_cmp_imm(R_13, 1000000);
  emit_jcc_label(CC_L, ft_fixcarry);
  emit_sub_imm(R_13, 1000000);
  emit_add_imm(R_14, 1);
  asm_bind_code(ft_fixcarry);
  /* count fractional digits after trimming trailing zeros */
  emit_mov_r_imm32(R_15, 6);
  emit_mov_rr(R_CX, R_13);
  int ft_trim = asm_new_label(), ft_trimdone = asm_new_label();
  asm_bind_code(ft_trim);
  emit_test_rr(R_15, R_15);
  emit_jcc_label(CC_E, ft_trimdone);
  emit_mov_rr(R_AX, R_CX);
  emit_xor_rr(R_DX, R_DX);
  emit_mov_r_imm32(R_SI, 10);
  emit_div_r(R_SI, 0);
  emit_test_rr(R_DX, R_DX);
  emit_jcc_label(CC_NE, ft_trimdone);
  emit_mov_rr(R_CX, R_AX);
  emit_sub_imm(R_15, 1);
  emit_jmp_label(ft_trim);
  asm_bind_code(ft_trimdone);
  /* integer text */
  emit_mov_rr(R_DI, R_14);
  emit_call_label(RT.int_to_text);
  emit_mov_rr(R_14, R_AX); /* int text */
  /* total length */
  emit_mov_rr(R_8, R_12); /* sign len */
  emit_mov_r_mem(R_CX, R_14, 0);
  emit_add_rr(R_8, R_CX);
  emit_test_rr(R_15, R_15);
  int ft_no_frac_len = asm_new_label();
  emit_jcc_label(CC_E, ft_no_frac_len);
  emit_add_imm(R_8, 1);
  emit_add_rr(R_8, R_15);
  asm_bind_code(ft_no_frac_len);
  emit_mov_rr(R_DI, R_8);
  emit_add_imm(R_DI, 9);
  emit_push(R_8);
  emit_call_label(RT.alloc);
  emit_pop(R_CX);
  emit_mov_rr(R_BX, R_AX);
  emit_mov_mem_r(R_BX, 0, R_CX);
  emit_lea(R_10, R_BX, 8);
  int ft_nosign = asm_new_label();
  emit_test_rr(R_12, R_12);
  emit_jcc_label(CC_E, ft_nosign);
  emit_mov_mem_imm8(R_10, 0, '-');
  emit_add_imm(R_10, 1);
  asm_bind_code(ft_nosign);
  emit_mov_r_mem(R_CX, R_14, 0);
  emit_lea(R_SI, R_14, 8);
  emit_mov_rr(R_DI, R_10);
  emit_cld();
  emit_rep_movsb();
  emit_mov_rr(R_10, R_DI);
  int ft_nofrac_digits = asm_new_label(), ft_nofrac_all = asm_new_label();
  emit_test_rr(R_15, R_15);
  emit_jcc_label(CC_E, ft_nofrac_all);
  emit_mov_mem_imm8(R_10, 0, '.');
  emit_add_imm(R_10, 1);
  emit_mov_r_imm32(R_8, 100000);
  emit_mov_rr(R_9, R_15);
  asm_bind_code(ft_nofrac_digits);
  emit_test_rr(R_9, R_9);
  emit_jcc_label(CC_E, ft_nofrac_all);
  emit_mov_rr(R_AX, R_13);
  emit_xor_rr(R_DX, R_DX);
  emit_div_r(R_8, 0); /* rax=digit, rdx=remainder */
  emit_mov_rr(R_13, R_DX);
  emit_add_imm(R_AX, '0');
  emit_mov_mem8_r(R_10, 0, R_AX);
  emit_add_imm(R_10, 1);
  emit_mov_rr(R_AX, R_8);
  emit_xor_rr(R_DX, R_DX);
  emit_mov_r_imm32(R_CX, 10);
  emit_div_r(R_CX, 0);
  emit_mov_rr(R_8, R_AX);
  emit_sub_imm(R_9, 1);
  emit_jmp_label(ft_nofrac_digits);
  asm_bind_code(ft_nofrac_all);
  emit_mov_mem_imm8(R_10, 0, 0);
  emit_mov_rr(R_AX, R_BX);
  emit_pop(R_15); emit_pop(R_14); emit_pop(R_13); emit_pop(R_12); emit_pop(R_BX);
  emit_ret();

  /* rt_text_from_char(rdi=codepoint) -> Text (UTF-8) */
  asm_bind_code(RT.text_from_char);
  emit_push(R_BX); emit_push(R_12);
  emit_mov_rr(R_12, R_DI);
  emit_mov_r_imm32(R_DI, 16);
  emit_call_label(RT.alloc);
  emit_mov_rr(R_BX, R_AX);
  emit_cmp_imm(R_12, 128);
  int tfc_2 = asm_new_label(), tfc_3 = asm_new_label(), tfc_4 = asm_new_label(), tfc_done = asm_new_label();
  emit_jcc_label(CC_AE, tfc_2);
  emit_mov_mem_imm32(R_BX, 0, 1);
  emit_mov_mem8_r(R_BX, 8, R_12);
  emit_mov_mem_imm8(R_BX, 9, 0);
  emit_jmp_label(tfc_done);
  asm_bind_code(tfc_2);
  emit_cmp_imm(R_12, 2048);
  emit_jcc_label(CC_AE, tfc_3);
  emit_mov_mem_imm32(R_BX, 0, 2);
  emit_mov_rr(R_AX, R_12);
  emit_shr_imm(R_AX, 6);
  emit_or_imm(R_AX, 0xC0);
  emit_mov_mem8_r(R_BX, 8, R_AX);
  emit_mov_rr(R_AX, R_12);
  emit_and_imm(R_AX, 0x3F);
  emit_or_imm(R_AX, 0x80);
  emit_mov_mem8_r(R_BX, 9, R_AX);
  emit_mov_mem_imm8(R_BX, 10, 0);
  emit_jmp_label(tfc_done);
  asm_bind_code(tfc_3);
  emit_cmp_imm(R_12, 65536);
  emit_jcc_label(CC_AE, tfc_4);
  emit_mov_mem_imm32(R_BX, 0, 3);
  emit_mov_rr(R_AX, R_12);
  emit_shr_imm(R_AX, 12);
  emit_or_imm(R_AX, 0xE0);
  emit_mov_mem8_r(R_BX, 8, R_AX);
  emit_mov_rr(R_AX, R_12);
  emit_shr_imm(R_AX, 6);
  emit_and_imm(R_AX, 0x3F);
  emit_or_imm(R_AX, 0x80);
  emit_mov_mem8_r(R_BX, 9, R_AX);
  emit_mov_rr(R_AX, R_12);
  emit_and_imm(R_AX, 0x3F);
  emit_or_imm(R_AX, 0x80);
  emit_mov_mem8_r(R_BX, 10, R_AX);
  emit_mov_mem_imm8(R_BX, 11, 0);
  emit_jmp_label(tfc_done);
  asm_bind_code(tfc_4);
  emit_mov_mem_imm32(R_BX, 0, 4);
  emit_mov_rr(R_AX, R_12);
  emit_shr_imm(R_AX, 18);
  emit_or_imm(R_AX, 0xF0);
  emit_mov_mem8_r(R_BX, 8, R_AX);
  emit_mov_rr(R_AX, R_12);
  emit_shr_imm(R_AX, 12);
  emit_and_imm(R_AX, 0x3F);
  emit_or_imm(R_AX, 0x80);
  emit_mov_mem8_r(R_BX, 9, R_AX);
  emit_mov_rr(R_AX, R_12);
  emit_shr_imm(R_AX, 6);
  emit_and_imm(R_AX, 0x3F);
  emit_or_imm(R_AX, 0x80);
  emit_mov_mem8_r(R_BX, 10, R_AX);
  emit_mov_rr(R_AX, R_12);
  emit_and_imm(R_AX, 0x3F);
  emit_or_imm(R_AX, 0x80);
  emit_mov_mem8_r(R_BX, 11, R_AX);
  emit_mov_mem_imm8(R_BX, 12, 0);
  asm_bind_code(tfc_done);
  emit_mov_rr(R_AX, R_BX);
  emit_pop(R_12); emit_pop(R_BX);
  emit_ret();

  /* rt_text_concat_n(rdi=count, rsi=array of Text ptrs) -> Text */
  asm_bind_code(RT.text_concat_n);
  emit_push(R_BX); emit_push(R_12); emit_push(R_13); emit_push(R_14); emit_push(R_15);
  emit_mov_rr(R_12, R_DI);
  emit_mov_rr(R_13, R_SI);
  emit_xor_rr(R_14, R_14); /* total len */
  emit_xor_rr(R_15, R_15); /* i */
  int tc_sum = asm_new_label(), tc_sumdone = asm_new_label(), tc_copy = asm_new_label(), tc_copydone = asm_new_label();
  asm_bind_code(tc_sum);
  emit_cmp_rr(R_15, R_12);
  emit_jcc_label(CC_GE, tc_sumdone);
  emit_mov_rr(R_AX, R_15);
  emit_shl_imm(R_AX, 3);
  emit_add_rr(R_AX, R_13);
  emit_mov_r_mem(R_AX, R_AX, 0);
  emit_mov_r_mem(R_CX, R_AX, 0);
  emit_add_rr(R_14, R_CX);
  emit_add_imm(R_15, 1);
  emit_jmp_label(tc_sum);
  asm_bind_code(tc_sumdone);
  emit_mov_rr(R_DI, R_14);
  emit_add_imm(R_DI, 9);
  emit_call_label(RT.alloc);
  emit_mov_rr(R_BX, R_AX);
  emit_mov_mem_r(R_BX, 0, R_14);
  emit_lea(R_10, R_BX, 8); /* dest */
  emit_xor_rr(R_15, R_15);
  asm_bind_code(tc_copy);
  emit_cmp_rr(R_15, R_12);
  emit_jcc_label(CC_GE, tc_copydone);
  emit_mov_rr(R_AX, R_15);
  emit_shl_imm(R_AX, 3);
  emit_add_rr(R_AX, R_13);
  emit_mov_r_mem(R_AX, R_AX, 0); /* text */
  emit_mov_r_mem(R_CX, R_AX, 0);
  emit_lea(R_SI, R_AX, 8);
  emit_mov_rr(R_DI, R_10);
  emit_cld();
  emit_rep_movsb();
  emit_mov_rr(R_10, R_DI);
  emit_add_imm(R_15, 1);
  emit_jmp_label(tc_copy);
  asm_bind_code(tc_copydone);
  emit_mov_mem_imm8(R_10, 0, 0);
  emit_mov_rr(R_AX, R_BX);
  emit_pop(R_15); emit_pop(R_14); emit_pop(R_13); emit_pop(R_12); emit_pop(R_BX);
  emit_ret();

  /* rt_text_slice(rdi=text, rsi=start, rdx=end) -> Text */
  asm_bind_code(RT.text_slice);
  if (g_hardened) {
    int ts_bad = asm_new_label(), ts_endok = asm_new_label();
    emit_test_rr(R_SI, R_SI);
    emit_jcc_label(CC_L, ts_bad);
    emit_cmp_rr(R_SI, R_DX);
    emit_jcc_label(CC_G, ts_bad);
    emit_mov_r_mem(R_AX, R_DI, 0);
    emit_cmp_rr(R_DX, R_AX);
    emit_jcc_label(CC_LE, ts_endok);
    asm_bind_code(ts_bad);
    emit_mov_r_label(R_DI, RT.lbl_bounds_err, 0);
    emit_call_label(RT.panic);
    emit_hlt();
    asm_bind_code(ts_endok);
  }
  emit_push(R_BX); emit_push(R_12); emit_push(R_13);
  emit_mov_rr(R_12, R_DI);
  emit_mov_rr(R_13, R_SI); /* start */
  emit_push(R_DX); /* end */
  emit_mov_rr(R_DI, R_DX);
  emit_sub_rr(R_DI, R_SI);
  emit_mov_rr(R_BX, R_DI); /* len */
  emit_add_imm(R_DI, 9);
  emit_call_label(RT.alloc);
  emit_mov_mem_r(R_AX, 0, R_BX);
  emit_pop(R_DX); /* end */
  emit_sub_rr(R_DX, R_13); /* len */
  emit_mov_rr(R_CX, R_DX);
  emit_lea(R_SI, R_12, 8);
  emit_add_rr(R_SI, R_13);
  emit_lea(R_DI, R_AX, 8);
  emit_push(R_AX);
  emit_cld();
  emit_rep_movsb();
  emit_mov_mem_imm8(R_DI, 0, 0);
  emit_pop(R_AX);
  emit_pop(R_13); emit_pop(R_12); emit_pop(R_BX);
  emit_ret();

  /* rt_text_at(rdi=text, rsi=index) -> Char */
  asm_bind_code(RT.text_at);
  if (g_hardened) {
    int ta_ok = asm_new_label(), ta_bad = asm_new_label();
    emit_test_rr(R_SI, R_SI);
    emit_jcc_label(CC_L, ta_bad);
    emit_mov_r_mem(R_AX, R_DI, 0);
    emit_cmp_rr(R_SI, R_AX);
    emit_jcc_label(CC_L, ta_ok);
    asm_bind_code(ta_bad);
    emit_mov_r_label(R_DI, RT.lbl_bounds_err, 0);
    emit_call_label(RT.panic);
    emit_hlt();
    asm_bind_code(ta_ok);
  }
  emit_lea(R_AX, R_DI, 8);
  emit_add_rr(R_AX, R_SI);
  emit_movzx_r8(R_AX, R_AX, 0);
  emit_ret();

  /* rt_text_eq(rdi=a, rsi=b) -> Bool */
  asm_bind_code(RT.text_eq);
  emit_mov_r_mem(R_AX, R_DI, 0);
  emit_mov_r_mem(R_CX, R_SI, 0);
  emit_cmp_rr(R_AX, R_CX);
  int teq_no = asm_new_label(), teq_loop = asm_new_label(), teq_yes = asm_new_label(), teq_done = asm_new_label();
  emit_jcc_label(CC_NE, teq_no);
  emit_xor_rr(R_8, R_8);
  asm_bind_code(teq_loop);
  emit_cmp_rr(R_8, R_AX);
  emit_jcc_label(CC_GE, teq_yes);
  emit_mov_rr(R_9, R_DI);
  emit_add_rr(R_9, R_8);
  emit_movzx_r8(R_10, R_9, 8);
  emit_mov_rr(R_9, R_SI);
  emit_add_rr(R_9, R_8);
  emit_movzx_r8(R_11, R_9, 8);
  emit_cmp_rr(R_10, R_11);
  emit_jcc_label(CC_NE, teq_no);
  emit_add_imm(R_8, 1);
  emit_jmp_label(teq_loop);
  asm_bind_code(teq_yes);
  emit_mov_r_imm32(R_AX, 1);
  emit_jmp_label(teq_done);
  asm_bind_code(teq_no);
  emit_xor_rr(R_AX, R_AX);
  asm_bind_code(teq_done);
  emit_ret();

  /* rt_list_new() -> List */
  asm_bind_code(RT.list_new);
  emit_push(R_BX);
  emit_mov_r_imm32(R_DI, 24);
  emit_call_label(RT.alloc);
  emit_mov_mem_imm32(R_AX, 0, 0);
  emit_mov_mem_imm32(R_AX, 8, 0);
  emit_mov_mem_imm32(R_AX, 16, 0);
  emit_pop(R_BX);
  emit_ret();

  /* rt_list_push(rdi=list, rsi=val) */
  asm_bind_code(RT.list_push);
  /* Fast path uses only caller-saved registers so variable-heavy callers keep
     their values in callee-saved registers without spill traffic here. */
  emit_mov_r_mem(R_8, R_DI, 0);   /* len */
  emit_mov_r_mem(R_CX, R_DI, 8);  /* cap */
  emit_cmp_rr(R_8, R_CX);
  int lp_grow = asm_new_label();
  emit_jcc_label(CC_GE, lp_grow);
  emit_mov_r_mem(R_AX, R_DI, 16); /* data */
  emit_mov_mem_index_r(R_AX, R_8, 3, 0, R_SI); /* data[len] = val */
  emit_add_imm(R_8, 1);
  emit_mov_mem_r(R_DI, 0, R_8);
  emit_ret();
  asm_bind_code(lp_grow);
  /* Slow path: grow capacity, copy old elements, then append. */
  emit_sub_rsp(8);
  emit_push(R_DI);
  emit_push(R_SI);
  emit_push(R_8);
  /* newcap = cap ? cap*2 : 8 */
  int lp_capok = asm_new_label(), lp_capset = asm_new_label();
  emit_test_rr(R_CX, R_CX);
  emit_jcc_label(CC_NE, lp_capok);
  emit_mov_r_imm32(R_CX, 8);
  emit_jmp_label(lp_capset);
  asm_bind_code(lp_capok);
  emit_add_rr(R_CX, R_CX);
  asm_bind_code(lp_capset);
  emit_push(R_CX);
  emit_mov_rr(R_DI, R_CX);
  emit_shl_imm(R_DI, 3);
  emit_call_label(RT.alloc);
  emit_pop(R_9);  /* newcap */
  emit_pop(R_8);  /* len */
  emit_pop(R_SI); /* val */
  emit_pop(R_DI); /* list */
  emit_add_rsp(8);
  emit_mov_mem_r(R_DI, 8, R_9);     /* cap = newcap */
  emit_mov_r_mem(R_CX, R_DI, 16);   /* old data */
  emit_mov_mem_r(R_DI, 16, R_AX);   /* data = newdata */
  emit_mov_rr(R_10, R_AX);          /* newdata */
  emit_mov_rr(R_11, R_DI);          /* list */
  emit_mov_rr(R_DX, R_SI);          /* val */
  emit_mov_rr(R_SI, R_CX);          /* src = old data */
  emit_mov_rr(R_DI, R_10);          /* dst = newdata */
  emit_mov_rr(R_CX, R_8);           /* count = len */
  emit_cld();
  emit_rep_movsq();
  emit_mov_mem_index_r(R_10, R_8, 3, 0, R_DX);
  emit_add_imm(R_8, 1);
  emit_mov_mem_r(R_11, 0, R_8);
  emit_ret();

  /* rt_list_at(rdi=list, rsi=idx) -> val */
  asm_bind_code(RT.list_at);
  if (g_hardened) {
    int la_ok = asm_new_label(), la_bad = asm_new_label();
    emit_test_rr(R_SI, R_SI);
    emit_jcc_label(CC_L, la_bad);
    emit_mov_r_mem(R_AX, R_DI, 0);
    emit_cmp_rr(R_SI, R_AX);
    emit_jcc_label(CC_L, la_ok);
    asm_bind_code(la_bad);
    emit_mov_r_label(R_DI, RT.lbl_bounds_err, 0);
    emit_call_label(RT.panic);
    emit_hlt();
    asm_bind_code(la_ok);
  }
  emit_mov_r_mem(R_AX, R_DI, 16);
  emit_mov_r_mem_index(R_AX, R_AX, R_SI, 3, 0);
  emit_ret();

  /* rt_list_pop(rdi=list) -> val */
  asm_bind_code(RT.list_pop);
  emit_mov_r_mem(R_AX, R_DI, 0);
  int lpop_empty = asm_new_label(), lpop_done = asm_new_label();
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_E, lpop_empty);
  emit_sub_imm(R_AX, 1);
  emit_mov_mem_r(R_DI, 0, R_AX);
  emit_mov_r_mem(R_CX, R_DI, 16);
  emit_mov_r_mem_index(R_AX, R_CX, R_AX, 3, 0);
  emit_jmp_label(lpop_done);
  asm_bind_code(lpop_empty);
  emit_xor_rr(R_AX, R_AX);
  asm_bind_code(lpop_done);
  emit_ret();

  /* rt_list_clear(rdi=list) -> 1 */
  asm_bind_code(RT.list_clear);
  emit_mov_mem_imm32(R_DI, 0, 0);
  emit_mov_r_imm32(R_AX, 1);
  emit_ret();

  /* rt_list_set(rdi=list, rsi=idx, rdx=val) */
  asm_bind_code(RT.list_set);
  if (g_hardened) {
    int ls_ok = asm_new_label(), ls_bad = asm_new_label();
    emit_test_rr(R_SI, R_SI);
    emit_jcc_label(CC_L, ls_bad);
    emit_mov_r_mem(R_AX, R_DI, 0);
    emit_cmp_rr(R_SI, R_AX);
    emit_jcc_label(CC_L, ls_ok);
    asm_bind_code(ls_bad);
    emit_mov_r_label(R_DI, RT.lbl_bounds_err, 0);
    emit_call_label(RT.panic);
    emit_hlt();
    asm_bind_code(ls_ok);
  }
  emit_mov_r_mem(R_AX, R_DI, 16);
  emit_mov_mem_index_r(R_AX, R_SI, 3, 0, R_DX);
  emit_ret();

  /* rt_list_clone(rdi=list) -> list */
  asm_bind_code(RT.list_clone);
  emit_push(R_BX); emit_push(R_12); emit_push(R_13); emit_push(R_14);
  emit_mov_rr(R_12, R_DI);
  emit_mov_r_mem(R_13, R_12, 0); /* len */
  emit_mov_r_imm32(R_DI, 24);
  emit_call_label(RT.alloc);
  emit_mov_rr(R_BX, R_AX);
  emit_mov_mem_r(R_BX, 0, R_13);
  emit_mov_mem_r(R_BX, 8, R_13);
  emit_mov_rr(R_DI, R_13);
  emit_shl_imm(R_DI, 3);
  emit_call_label(RT.alloc);
  emit_mov_mem_r(R_BX, 16, R_AX);
  emit_mov_r_mem(R_SI, R_12, 16);
  emit_mov_rr(R_DI, R_AX);
  emit_mov_rr(R_CX, R_13);
  emit_cld();
  emit_rep_movsq();
  emit_mov_rr(R_AX, R_BX);
  emit_pop(R_14); emit_pop(R_13); emit_pop(R_12); emit_pop(R_BX);
  emit_ret();

  /* rt_range(rdi=start, rsi=end) -> List Int */
  asm_bind_code(RT.range);
  emit_push(R_BX); emit_push(R_12); emit_push(R_13); emit_push(R_14);
  emit_mov_rr(R_12, R_DI); /* cur */
  emit_mov_rr(R_13, R_SI); /* end */
  emit_call_label(RT.list_new);
  emit_mov_rr(R_14, R_AX);
  int rg_loop = asm_new_label(), rg_done = asm_new_label();
  asm_bind_code(rg_loop);
  emit_cmp_rr(R_12, R_13);
  emit_jcc_label(CC_GE, rg_done);
  emit_mov_rr(R_DI, R_14);
  emit_mov_rr(R_SI, R_12);
  emit_call_label(RT.list_push);
  emit_add_imm(R_12, 1);
  emit_jmp_label(rg_loop);
  asm_bind_code(rg_done);
  emit_mov_rr(R_AX, R_14);
  emit_pop(R_14); emit_pop(R_13); emit_pop(R_12); emit_pop(R_BX);
  emit_ret();

  /* rt_println(rdi=text) */
  asm_bind_code(RT.println);
  if (!g_windows_target) {
    emit_push(R_12);
    emit_mov_rr(R_12, R_DI);
    emit_mov_r_imm32(R_AX, 1);
    emit_mov_r_imm32(R_DI, 1);
    emit_lea(R_SI, R_12, 8);
    emit_mov_r_mem(R_DX, R_12, 0);
    emit_syscall();
    emit_mov_r_imm32(R_AX, 1);
    emit_mov_r_imm32(R_DI, 1);
    emit_mov_r_label(R_SI, RT.lbl_newline, 0);
    emit_add_imm(R_SI, 8);
    emit_mov_r_imm32(R_DX, 1);
    emit_syscall();
    emit_pop(R_12);
    emit_ret();
  } else {
    int igsh = pe_import("GetStdHandle"), iwf = pe_import("WriteFile");
    emit_push(R_BX); emit_push(R_13);
    emit_mov_rr(R_13, R_DI);
    emit_win_begin(0);
    emit_mov_r_imm32(R_CX, (uint32_t)-11);
    emit_win_call(igsh);
    emit_mov_rr(R_BX, R_AX);
    emit_win_begin(0);
    emit_mov_rr(R_CX, R_BX);
    emit_lea(R_DX, R_13, 8);
    emit_mov_r_mem(R_8, R_13, 0);
    emit_mov_r_label(R_9, RT.win_written, 0);
    emit_mov_mem_imm32(R_SP, 32, 0);
    emit_win_call(iwf);
    emit_win_begin(0);
    emit_mov_rr(R_CX, R_BX);
    emit_mov_r_label(R_DX, RT.lbl_newline, 0);
    emit_add_imm(R_DX, 8);
    emit_mov_r_imm32(R_8, 1);
    emit_mov_r_label(R_9, RT.win_written, 0);
    emit_mov_mem_imm32(R_SP, 32, 0);
    emit_win_call(iwf);
    emit_pop(R_13); emit_pop(R_BX);
    emit_ret();
  }

  /* rt_putc_err(rdi=text) writes text to stderr */
  asm_bind_code(RT.putc_err);
  if (!g_windows_target) {
    emit_push(R_12);
    emit_mov_rr(R_12, R_DI);
    emit_mov_r_imm32(R_AX, 1);
    emit_mov_r_imm32(R_DI, 2);
    emit_lea(R_SI, R_12, 8);
    emit_mov_r_mem(R_DX, R_12, 0);
    emit_syscall();
    emit_pop(R_12);
    emit_ret();
  } else {
    int igsh = pe_import("GetStdHandle"), iwf = pe_import("WriteFile");
    emit_push(R_BX); emit_push(R_13);
    emit_mov_rr(R_13, R_DI);
    emit_win_begin(0);
    emit_mov_r_imm32(R_CX, (uint32_t)-12);
    emit_win_call(igsh);
    emit_mov_rr(R_BX, R_AX);
    emit_win_begin(0);
    emit_mov_rr(R_CX, R_BX);
    emit_lea(R_DX, R_13, 8);
    emit_mov_r_mem(R_8, R_13, 0);
    emit_mov_r_label(R_9, RT.win_written, 0);
    emit_mov_mem_imm32(R_SP, 32, 0);
    emit_win_call(iwf);
    emit_pop(R_13); emit_pop(R_BX);
    emit_ret();
  }

  /* rt_panic(rdi=text) */
  asm_bind_code(RT.panic);
  if (!g_windows_target) {
    emit_push(R_12);
    emit_mov_rr(R_12, R_DI);
    emit_mov_r_label(R_DI, RT.lbl_panic_prefix, 0);
    emit_call_label(RT.putc_err);
    emit_mov_rr(R_DI, R_12);
    emit_call_label(RT.putc_err);
    emit_mov_r_label(R_DI, RT.lbl_newline, 0);
    emit_call_label(RT.putc_err);
    emit_mov_r_imm32(R_AX, 231);
    emit_mov_r_imm32(R_DI, 1);
    emit_syscall();
    emit_hlt();
    emit_pop(R_12);
    emit_ret();
  } else {
    int iexit = pe_import("ExitProcess");
    emit_push(R_12);
    emit_mov_rr(R_12, R_DI);
    emit_mov_r_label(R_DI, RT.lbl_panic_prefix, 0);
    emit_call_label(RT.putc_err);
    emit_mov_rr(R_DI, R_12);
    emit_call_label(RT.putc_err);
    emit_mov_r_label(R_DI, RT.lbl_newline, 0);
    emit_call_label(RT.putc_err);
    emit_win_begin(0);
    emit_mov_r_imm32(R_CX, 1);
    emit_win_call(iexit);
    emit_hlt();
    emit_pop(R_12);
    emit_ret();
  }

  /* rt_assert_fail() */
  asm_bind_code(RT.assert_fail);
  emit_mov_r_label(R_DI, RT.lbl_assert_msg, 0);
  emit_call_label(RT.putc_err);
  if (!g_windows_target) {
    emit_mov_r_imm32(R_AX, 231);
    emit_mov_r_imm32(R_DI, 1);
    emit_syscall();
  } else {
    int iexit = pe_import("ExitProcess");
    emit_win_begin(0);
    emit_mov_r_imm32(R_CX, 1);
    emit_win_call(iexit);
  }
  emit_hlt();
  emit_ret();

  /* rt_write_text(rdi=path, rsi=content) -> Bool */
  asm_bind_code(RT.write_text);
  emit_push(R_BX); emit_push(R_12); emit_push(R_13);
  emit_mov_rr(R_12, R_DI);
  emit_mov_rr(R_13, R_SI);
  int wt_fail = asm_new_label(), wt_ok = asm_new_label(), wt_done = asm_new_label();
  if (!g_windows_target) {
    emit_mov_r_imm32(R_AX, 2); /* open */
    emit_lea(R_DI, R_12, 8);
    emit_mov_r_imm32(R_SI, 577);
    emit_mov_r_imm32(R_DX, 420);
    emit_syscall();
    emit_mov_rr(R_BX, R_AX);
    emit_test_rr(R_BX, R_BX);
    emit_jcc_label(CC_L, wt_fail);
    emit_mov_r_imm32(R_AX, 1);
    emit_mov_rr(R_DI, R_BX);
    emit_lea(R_SI, R_13, 8);
    emit_mov_r_mem(R_DX, R_13, 0);
    emit_syscall();
    emit_mov_r_imm32(R_AX, 3);
    emit_mov_rr(R_DI, R_BX);
    emit_syscall();
  } else {
    int icf = pe_import("CreateFileA"), iwf = pe_import("WriteFile"), icl = pe_import("CloseHandle");
    emit_win_begin(3);
    emit_lea(R_CX, R_12, 8);
    emit_mov_r_imm32(R_DX, 0x40000000);
    emit_xor_rr(R_8, R_8);
    emit_xor_rr(R_9, R_9);
    emit_mov_mem_imm32(R_SP, 32, 2);
    emit_mov_mem_imm32(R_SP, 40, 0x80);
    emit_mov_mem_imm32(R_SP, 48, 0);
    emit_win_call(icf);
    emit_cmp_imm(R_AX, -1);
    emit_jcc_label(CC_E, wt_fail);
    emit_mov_rr(R_BX, R_AX);
    emit_win_begin(0);
    emit_mov_rr(R_CX, R_BX);
    emit_lea(R_DX, R_13, 8);
    emit_mov_r_mem(R_8, R_13, 0);
    emit_mov_r_label(R_9, RT.win_written, 0);
    emit_mov_mem_imm32(R_SP, 32, 0);
    emit_win_call(iwf);
    emit_win_begin(0);
    emit_mov_rr(R_CX, R_BX);
    emit_win_call(icl);
  }
  asm_bind_code(wt_ok);
  emit_mov_r_imm32(R_AX, 1);
  emit_jmp_label(wt_done);
  asm_bind_code(wt_fail);
  emit_xor_rr(R_AX, R_AX);
  asm_bind_code(wt_done);
  emit_pop(R_13); emit_pop(R_12); emit_pop(R_BX);
  emit_ret();

  /* rt_problem_from_text(rdi=msg) -> Problem {code,message,context} */
  asm_bind_code(RT.problem_from_text);
  emit_push(R_BX); emit_push(R_12); emit_push(R_13);
  emit_mov_rr(R_12, R_DI);
  emit_call_label(RT.list_new);
  emit_mov_rr(R_13, R_AX);
  emit_mov_r_imm32(R_DI, 24);
  emit_call_label(RT.alloc);
  emit_mov_rr(R_BX, R_AX);
  emit_mov_r_label(R_AX, RT.lbl_error_code, 0);
  emit_mov_mem_r(R_BX, 0, R_AX);
  emit_mov_mem_r(R_BX, 8, R_12);
  emit_mov_mem_r(R_BX, 16, R_13);
  emit_mov_rr(R_AX, R_BX);
  emit_pop(R_13); emit_pop(R_12); emit_pop(R_BX);
  emit_ret();

  /* rt_problem_new(rdi=count, rsi=args Text ptrs) -> Problem */
  asm_bind_code(RT.problem_new);
  emit_push(R_BX); emit_push(R_12); emit_push(R_13); emit_push(R_14); emit_push(R_15);
  emit_mov_rr(R_12, R_DI);
  emit_mov_rr(R_13, R_SI);
  emit_call_label(RT.list_new);
  emit_mov_rr(R_14, R_AX); /* context list */
  emit_mov_r_imm32(R_15, 1); /* i=1 */
  int pn_loop = asm_new_label(), pn_done = asm_new_label();
  asm_bind_code(pn_loop);
  emit_cmp_rr(R_15, R_12);
  emit_jcc_label(CC_GE, pn_done);
  emit_mov_rr(R_AX, R_15);
  emit_shl_imm(R_AX, 3);
  emit_add_rr(R_AX, R_13);
  emit_mov_r_mem(R_SI, R_AX, 0);
  emit_mov_rr(R_DI, R_14);
  emit_call_label(RT.list_push);
  emit_add_imm(R_15, 1);
  emit_jmp_label(pn_loop);
  asm_bind_code(pn_done);
  emit_mov_r_imm32(R_DI, 24);
  emit_call_label(RT.alloc);
  emit_mov_rr(R_BX, R_AX);
  emit_mov_r_label(R_AX, RT.lbl_problem_code, 0);
  emit_mov_mem_r(R_BX, 0, R_AX);
  emit_mov_r_mem(R_AX, R_13, 0);
  emit_mov_mem_r(R_BX, 8, R_AX);
  emit_mov_mem_r(R_BX, 16, R_14);
  emit_mov_rr(R_AX, R_BX);
  emit_pop(R_15); emit_pop(R_14); emit_pop(R_13); emit_pop(R_12); emit_pop(R_BX);
  emit_ret();

  /* rt_problem_context(rdi=problem, rsi=text) -> problem */
  asm_bind_code(RT.problem_context);
  emit_push(R_12);
  emit_mov_rr(R_12, R_DI);
  emit_mov_r_mem(R_DI, R_DI, 16);
  emit_call_label(RT.list_push);
  emit_mov_rr(R_AX, R_12);
  emit_pop(R_12);
  emit_ret();

  /* rt_parse_int(rdi=text) -> Outcome Int Problem */
  asm_bind_code(RT.parse_int);
  emit_push(R_BX); emit_push(R_12); emit_push(R_13); emit_push(R_14); emit_push(R_15);
  emit_mov_rr(R_12, R_DI); /* text */
  emit_mov_r_mem(R_13, R_12, 0); /* len */
  emit_xor_rr(R_14, R_14); /* i */
  emit_xor_rr(R_15, R_15); /* val */
  emit_xor_rr(R_BX, R_BX); /* neg flag */
  int pi_fail = asm_new_label(), pi_loop = asm_new_label(), pi_done = asm_new_label(), pi_arg = asm_new_label();
  emit_test_rr(R_13, R_13);
  emit_jcc_label(CC_E, pi_fail);
  /* optional '-' */
  emit_lea(R_AX, R_12, 8);
  emit_movzx_r8(R_8, R_AX, 0);
  emit_cmp_imm(R_8, '-');
  emit_jcc_label(CC_NE, pi_arg);
  emit_mov_r_imm32(R_BX, 1);
  emit_add_imm(R_14, 1);
  asm_bind_code(pi_arg);
  asm_bind_code(pi_loop);
  emit_cmp_rr(R_14, R_13);
  emit_jcc_label(CC_GE, pi_done);
  emit_lea(R_AX, R_12, 8);
  emit_add_rr(R_AX, R_14);
  emit_movzx_r8(R_8, R_AX, 0);
  emit_cmp_imm(R_8, '0');
  emit_jcc_label(CC_L, pi_fail);
  emit_cmp_imm(R_8, '9');
  emit_jcc_label(CC_G, pi_fail);
  emit_sub_imm(R_8, '0');
  emit_mov_r_imm32(R_9, 10);
  emit_imul_rr(R_15, R_9);
  emit_add_rr(R_15, R_8);
  emit_add_imm(R_14, 1);
  emit_jmp_label(pi_loop);
  asm_bind_code(pi_done);
  emit_test_rr(R_BX, R_BX);
  int pi_nonneg = asm_new_label();
  emit_jcc_label(CC_E, pi_nonneg);
  emit_neg_r(R_15);
  asm_bind_code(pi_nonneg);
  emit_mov_r_imm32(R_DI, 16);
  emit_call_label(RT.alloc);
  emit_mov_rr(R_BX, R_AX);
  emit_mov_mem_imm32(R_BX, 0, 0);
  emit_mov_mem_r(R_BX, 8, R_15);
  emit_mov_rr(R_AX, R_BX);
  int pi_exit = asm_new_label();
  emit_jmp_label(pi_exit);
  asm_bind_code(pi_fail);
  emit_mov_r_label(R_DI, RT.lbl_invalid_int, 0);
  emit_call_label(RT.problem_from_text);
  emit_mov_rr(R_15, R_AX);
  emit_mov_r_imm32(R_DI, 16);
  emit_call_label(RT.alloc);
  emit_mov_rr(R_BX, R_AX);
  emit_mov_mem_imm32(R_BX, 0, 1);
  emit_mov_mem_r(R_BX, 8, R_15);
  emit_mov_rr(R_AX, R_BX);
  asm_bind_code(pi_exit);
  emit_pop(R_15); emit_pop(R_14); emit_pop(R_13); emit_pop(R_12); emit_pop(R_BX);
  emit_ret();

  /* rt_spawn(rdi=closure) -> Task */
  asm_bind_code(RT.spawn);
  emit_push(R_BX); emit_push(R_12);
  emit_mov_rr(R_12, R_DI); /* closure */
  emit_mov_r_imm32(R_DI, 40);
  emit_call_label(RT.alloc);
  emit_mov_rr(R_BX, R_AX);
  emit_mov_mem_imm32(R_BX, 0, 0);
  emit_mov_mem_imm32(R_BX, 8, 0);
  emit_mov_mem_imm32(R_BX, 16, 0);
  emit_mov_mem_r(R_BX, 24, R_12);
  if (!g_windows_target) {
    /* mmap 1 MiB task stack (recursive DNS resolution needs >64 KiB) */
    emit_mov_r_imm32(R_AX, 9);
    emit_mov_r_imm32(R_DI, 0);
    emit_mov_r_imm32(R_SI, 1048576);
    emit_mov_r_imm32(R_DX, 3);
    emit_mov_r_imm32(R_10, 0x22);
    emit_mov_r_imm64(R_8, (uint64_t)-1);
    emit_mov_r_imm32(R_9, 0);
    emit_syscall();
    emit_add_imm(R_AX, 1048576);
    emit_sub_imm(R_AX, 8);
    emit_mov_rr(R_SI, R_AX);
    emit_mov_r_imm32(R_AX, 56);
    emit_mov_r_imm32(R_DI, 0x50F00);
    emit_xor_rr(R_DX, R_DX);
    emit_xor_rr(R_10, R_10);
    emit_xor_rr(R_8, R_8);
    emit_syscall();
    int spawn_parent = asm_new_label();
    emit_test_rr(R_AX, R_AX);
    emit_jcc_label(CC_NE, spawn_parent);
    /* child */
    emit_mov_r_mem(R_12, R_BX, 24);
    emit_sub_rsp(8);
    emit_mov_mem_r(R_SP, 0, R_12);
    emit_mov_r_mem(R_AX, R_12, 0);
    emit_call_reg(R_AX);
    emit_add_rsp(8);
    emit_mov_mem_r(R_BX, 8, R_AX);
    emit_mov_r_imm32(R_AX, 1);
    emit_lock_xchg_mem_reg(R_BX, 0, R_AX);
    emit_mov_r_imm32(R_AX, 202);
    emit_mov_rr(R_DI, R_BX);
    emit_mov_r_imm32(R_SI, 1);
    emit_mov_r_imm32(R_DX, 1);
    emit_syscall();
    emit_mov_r_imm32(R_AX, 60);
    emit_xor_rr(R_DI, R_DI);
    emit_syscall();
    emit_hlt();
    asm_bind_code(spawn_parent);
    emit_mov_mem_r(R_BX, 16, R_AX);
  } else {
    int ict = pe_import("CreateThread");
    emit_win_begin(2);
    emit_xor_rr(R_CX, R_CX);
    emit_xor_rr(R_DX, R_DX);
    emit_mov_r_label(R_8, RT.win_thread_start, 0);
    emit_mov_rr(R_9, R_BX);
    emit_mov_mem_imm32(R_SP, 32, 0);
    emit_mov_mem_imm32(R_SP, 40, 0);
    emit_win_call(ict);
    emit_mov_mem_r(R_BX, 16, R_AX);
  }
  /* register task pointer in global array */
  emit_mov_r_imm32(R_AX, 1);
  emit_mov_r_label(R_10, RT.task_count, 0);
  emit_lock_xadd_mem_reg(R_10, 0, R_AX);
  emit_shl_imm(R_AX, 3);
  emit_mov_r_label(R_11, RT.task_array, 0);
  emit_add_rr(R_11, R_AX);
  emit_mov_mem_r(R_11, 0, R_BX);
  emit_mov_rr(R_AX, R_BX);
  emit_pop(R_12); emit_pop(R_BX);
  emit_ret();

  /* rt_await_task(rdi=task) -> result */
  asm_bind_code(RT.await_task);
  if (!g_windows_target) {
    int aw_wait = asm_new_label(), aw_done = asm_new_label();
    asm_bind_code(aw_wait);
    emit_mov_r_mem(R_AX, R_DI, 0);
    emit_test_rr(R_AX, R_AX);
    emit_jcc_label(CC_NE, aw_done);
    emit_mov_r_imm32(R_AX, 202);
    emit_xor_rr(R_SI, R_SI);
    emit_xor_rr(R_DX, R_DX);
    emit_xor_rr(R_10, R_10);
    emit_syscall();
    emit_jmp_label(aw_wait);
    asm_bind_code(aw_done);
    emit_mov_r_mem(R_AX, R_DI, 8);
    emit_ret();
  } else {
    int iwso = pe_import("WaitForSingleObject");
    emit_push(R_12);
    emit_mov_rr(R_12, R_DI);
    emit_win_begin(0);
    emit_mov_r_mem(R_CX, R_12, 16);
    emit_mov_r_imm32(R_DX, 0xffffffff);
    emit_win_call(iwso);
    emit_mov_r_mem(R_AX, R_12, 8);
    emit_pop(R_12);
    emit_ret();
  }

  /* rt_wait_all() */
  asm_bind_code(RT.wait_all);
  emit_push(R_BX); emit_push(R_12); emit_push(R_13);
  emit_xor_rr(R_12, R_12);
  int wa_loop = asm_new_label(), wa_check = asm_new_label(), wa_done = asm_new_label();
  asm_bind_code(wa_loop);
  emit_mov_r_label(R_10, RT.task_count, 0);
  emit_mov_r_mem(R_13, R_10, 0);
  asm_bind_code(wa_check);
  emit_cmp_rr(R_12, R_13);
  emit_jcc_label(CC_GE, wa_done);
  emit_mov_rr(R_AX, R_12);
  emit_shl_imm(R_AX, 3);
  emit_mov_r_label(R_11, RT.task_array, 0);
  emit_add_rr(R_11, R_AX);
  emit_mov_r_mem(R_DI, R_11, 0);
  emit_call_label(RT.await_task);
  emit_add_imm(R_12, 1);
  emit_jmp_label(wa_loop);
  asm_bind_code(wa_done);
  emit_pop(R_13); emit_pop(R_12); emit_pop(R_BX);
  emit_ret();

  /* Windows thread callback stub (bound in both builds to keep labels resolved) */
  asm_bind_code(RT.win_thread_start);
  if (!g_windows_target) {
    emit_ret();
  } else {
    emit_push(R_BX); emit_push(R_BP); emit_push(R_DI); emit_push(R_SI);
    emit_push(R_12); emit_push(R_13); emit_push(R_14); emit_push(R_15);
    emit_mov_rr(R_12, R_CX); /* task */
    emit_mov_r_mem(R_BX, R_12, 24); /* closure */
    emit_sub_rsp(8);
    emit_mov_mem_r(R_SP, 0, R_BX);
    emit_mov_r_mem(R_AX, R_BX, 0);
    emit_call_reg(R_AX);
    emit_add_rsp(8);
    emit_mov_mem_r(R_12, 8, R_AX);
    emit_mov_r_imm32(R_AX, 1);
    emit_lock_xchg_mem_reg(R_12, 0, R_AX);
    emit_xor_rr(R_AX, R_AX);
    emit_pop(R_15); emit_pop(R_14); emit_pop(R_13); emit_pop(R_12);
    emit_pop(R_SI); emit_pop(R_DI); emit_pop(R_BP); emit_pop(R_BX);
    emit_ret();
  }

  /* token helpers */
  asm_bind_code(RT.token_new);
  emit_push(R_BX);
  emit_mov_r_imm32(R_DI, 8);
  emit_call_label(RT.alloc);
  emit_mov_mem_imm32(R_AX, 0, 0);
  emit_pop(R_BX);
  emit_ret();
  asm_bind_code(RT.token_cancel);
  emit_mov_r_imm32(R_CX, 1);
  emit_lock_xchg_mem_reg(R_DI, 0, R_CX);
  emit_xor_rr(R_AX, R_AX);
  emit_test_rr(R_CX, R_CX);
  emit_setcc_al(CC_E);
  emit_movzx_eax_al();
  emit_ret();
  asm_bind_code(RT.token_cancelled);
  emit_mov_r_mem(R_AX, R_DI, 0);
  emit_test_rr(R_AX, R_AX);
  emit_setcc_al(CC_NE);
  emit_movzx_eax_al();
  emit_ret();

  asm_bind_code(RT.thread_entry);
  emit_ret();

  /* rt_text_starts(rdi=text, rsi=prefix) -> Bool */
  asm_bind_code(RT.text_starts);
  emit_mov_r_mem(R_8, R_DI, 0);
  emit_mov_r_mem(R_9, R_SI, 0);
  int ts_no = asm_new_label(), ts_yes = asm_new_label(), ts_loop = asm_new_label(), ts_done = asm_new_label();
  emit_cmp_rr(R_9, R_8);
  emit_jcc_label(CC_G, ts_no);
  emit_xor_rr(R_10, R_10);
  asm_bind_code(ts_loop);
  emit_cmp_rr(R_10, R_9);
  emit_jcc_label(CC_GE, ts_yes);
  emit_mov_rr(R_AX, R_DI);
  emit_add_imm(R_AX, 8);
  emit_add_rr(R_AX, R_10);
  emit_movzx_r8(R_CX, R_AX, 0);
  emit_mov_rr(R_DX, R_SI);
  emit_add_imm(R_DX, 8);
  emit_add_rr(R_DX, R_10);
  emit_movzx_r8(R_11, R_DX, 0);
  emit_cmp_rr(R_CX, R_11);
  emit_jcc_label(CC_NE, ts_no);
  emit_add_imm(R_10, 1);
  emit_jmp_label(ts_loop);
  asm_bind_code(ts_yes);
  emit_mov_r_imm32(R_AX, 1);
  emit_jmp_label(ts_done);
  asm_bind_code(ts_no);
  emit_xor_rr(R_AX, R_AX);
  asm_bind_code(ts_done);
  emit_ret();

  /* rt_text_ends(rdi=text, rsi=suffix) -> Bool */
  asm_bind_code(RT.text_ends);
  emit_mov_r_mem(R_8, R_DI, 0);
  emit_mov_r_mem(R_9, R_SI, 0);
  int te2_no = asm_new_label(), te2_yes = asm_new_label(), te2_loop = asm_new_label(), te2_done = asm_new_label();
  emit_cmp_rr(R_9, R_8);
  emit_jcc_label(CC_G, te2_no);
  emit_mov_rr(R_10, R_8);
  emit_sub_rr(R_10, R_9);
  emit_xor_rr(R_11, R_11);
  asm_bind_code(te2_loop);
  emit_cmp_rr(R_11, R_9);
  emit_jcc_label(CC_GE, te2_yes);
  emit_mov_rr(R_AX, R_DI);
  emit_add_imm(R_AX, 8);
  emit_add_rr(R_AX, R_10);
  emit_add_rr(R_AX, R_11);
  emit_movzx_r8(R_CX, R_AX, 0);
  emit_mov_rr(R_DX, R_SI);
  emit_add_imm(R_DX, 8);
  emit_add_rr(R_DX, R_11);
  emit_movzx_r8(R_AX, R_DX, 0);
  emit_cmp_rr(R_CX, R_AX);
  emit_jcc_label(CC_NE, te2_no);
  emit_add_imm(R_11, 1);
  emit_jmp_label(te2_loop);
  asm_bind_code(te2_yes);
  emit_mov_r_imm32(R_AX, 1);
  emit_jmp_label(te2_done);
  asm_bind_code(te2_no);
  emit_xor_rr(R_AX, R_AX);
  asm_bind_code(te2_done);
  emit_ret();

  /* rt_text_contains(rdi=text, rsi=needle) -> Bool */
  asm_bind_code(RT.text_contains);
  emit_push(R_BX); emit_push(R_12); emit_push(R_13);
  emit_mov_r_mem(R_8, R_DI, 0);
  emit_mov_r_mem(R_9, R_SI, 0);
  int tct_yes = asm_new_label(), tct_no = asm_new_label(), tct_outer = asm_new_label();
  int tct_inner = asm_new_label(), tct_next = asm_new_label(), tct_done = asm_new_label();
  emit_test_rr(R_9, R_9);
  emit_jcc_label(CC_E, tct_yes);
  emit_cmp_rr(R_9, R_8);
  emit_jcc_label(CC_G, tct_no);
  emit_mov_rr(R_10, R_8);
  emit_sub_rr(R_10, R_9); /* max start */
  emit_xor_rr(R_11, R_11); /* i */
  asm_bind_code(tct_outer);
  emit_cmp_rr(R_11, R_10);
  emit_jcc_label(CC_G, tct_no);
  emit_xor_rr(R_BX, R_BX); /* j */
  asm_bind_code(tct_inner);
  emit_cmp_rr(R_BX, R_9);
  emit_jcc_label(CC_GE, tct_yes);
  emit_mov_rr(R_AX, R_DI);
  emit_add_imm(R_AX, 8);
  emit_add_rr(R_AX, R_11);
  emit_add_rr(R_AX, R_BX);
  emit_movzx_r8(R_12, R_AX, 0);
  emit_mov_rr(R_AX, R_SI);
  emit_add_imm(R_AX, 8);
  emit_add_rr(R_AX, R_BX);
  emit_movzx_r8(R_13, R_AX, 0);
  emit_cmp_rr(R_12, R_13);
  emit_jcc_label(CC_NE, tct_next);
  emit_add_imm(R_BX, 1);
  emit_jmp_label(tct_inner);
  asm_bind_code(tct_next);
  emit_add_imm(R_11, 1);
  emit_jmp_label(tct_outer);
  asm_bind_code(tct_yes);
  emit_mov_r_imm32(R_AX, 1);
  emit_jmp_label(tct_done);
  asm_bind_code(tct_no);
  emit_xor_rr(R_AX, R_AX);
  asm_bind_code(tct_done);
  emit_pop(R_13); emit_pop(R_12); emit_pop(R_BX);
  emit_ret();

  /* rt_text_split(rdi=text, rsi=sep) -> List Text */
  asm_bind_code(RT.text_split);
  emit_push(R_BX); emit_push(R_12); emit_push(R_13); emit_push(R_14); emit_push(R_15);
  emit_mov_rr(R_12, R_DI);
  emit_mov_rr(R_13, R_SI);
  emit_call_label(RT.list_new);
  emit_mov_rr(R_14, R_AX);
  emit_xor_rr(R_15, R_15); /* start */
  emit_xor_rr(R_BX, R_BX);  /* i */
  emit_mov_r_mem(R_CX, R_13, 0);
  int tsp_empty = asm_new_label(), tsp_outer = asm_new_label();
  int tsp_inner = asm_new_label(), tsp_match = asm_new_label(), tsp_nomatch = asm_new_label();
  int tsp_tail = asm_new_label(), tsp_done = asm_new_label();
  emit_test_rr(R_CX, R_CX);
  emit_jcc_label(CC_E, tsp_empty);
  asm_bind_code(tsp_outer);
  emit_mov_r_mem(R_AX, R_12, 0);
  emit_mov_r_mem(R_CX, R_13, 0);
  emit_sub_rr(R_AX, R_CX);
  emit_cmp_rr(R_BX, R_AX);
  emit_jcc_label(CC_G, tsp_tail);
  emit_xor_rr(R_8, R_8);
  asm_bind_code(tsp_inner);
  emit_mov_r_mem(R_CX, R_13, 0);
  emit_cmp_rr(R_8, R_CX);
  emit_jcc_label(CC_GE, tsp_match);
  emit_mov_rr(R_AX, R_12);
  emit_add_imm(R_AX, 8);
  emit_add_rr(R_AX, R_BX);
  emit_add_rr(R_AX, R_8);
  emit_movzx_r8(R_9, R_AX, 0);
  emit_mov_rr(R_AX, R_13);
  emit_add_imm(R_AX, 8);
  emit_add_rr(R_AX, R_8);
  emit_movzx_r8(R_10, R_AX, 0);
  emit_cmp_rr(R_9, R_10);
  emit_jcc_label(CC_NE, tsp_nomatch);
  emit_add_imm(R_8, 1);
  emit_jmp_label(tsp_inner);
  asm_bind_code(tsp_match);
  emit_mov_rr(R_DI, R_12);
  emit_mov_rr(R_SI, R_15);
  emit_mov_rr(R_DX, R_BX);
  emit_call_label(RT.text_slice);
  emit_mov_rr(R_DI, R_14);
  emit_mov_rr(R_SI, R_AX);
  emit_call_label(RT.list_push);
  emit_mov_r_mem(R_AX, R_13, 0);
  emit_add_rr(R_BX, R_AX);
  emit_mov_rr(R_15, R_BX);
  emit_jmp_label(tsp_outer);
  asm_bind_code(tsp_nomatch);
  emit_add_imm(R_BX, 1);
  emit_jmp_label(tsp_outer);
  asm_bind_code(tsp_empty);
  emit_mov_rr(R_DI, R_14);
  emit_mov_rr(R_SI, R_12);
  emit_call_label(RT.list_push);
  int tsp_emptydone = asm_new_label();
  emit_jmp_label(tsp_emptydone);
  asm_bind_code(tsp_tail);
  emit_mov_rr(R_DI, R_12);
  emit_mov_rr(R_SI, R_15);
  emit_mov_r_mem(R_DX, R_12, 0);
  emit_call_label(RT.text_slice);
  emit_mov_rr(R_DI, R_14);
  emit_mov_rr(R_SI, R_AX);
  emit_call_label(RT.list_push);
  asm_bind_code(tsp_emptydone);
  asm_bind_code(tsp_done);
  emit_mov_rr(R_AX, R_14);
  emit_pop(R_15); emit_pop(R_14); emit_pop(R_13); emit_pop(R_12); emit_pop(R_BX);
  emit_ret();

  /* rt_text_trim(rdi=text) -> Text */
  asm_bind_code(RT.text_trim);
  emit_push(R_BX); emit_push(R_12); emit_push(R_13); emit_push(R_14); emit_push(R_15);
  emit_mov_rr(R_12, R_DI);
  emit_mov_r_mem(R_13, R_12, 0); /* len */
  emit_xor_rr(R_14, R_14);       /* start */
  emit_mov_rr(R_15, R_13);       /* end */
  int tt_lstart = asm_new_label(), tt_ldone = asm_new_label();
  int tt_rend = asm_new_label(), tt_rdone = asm_new_label();
  int tt_go = asm_new_label();
  asm_bind_code(tt_lstart);
  emit_cmp_rr(R_14, R_15);
  emit_jcc_label(CC_GE, tt_ldone);
  emit_lea(R_AX, R_12, 8);
  emit_add_rr(R_AX, R_14);
  emit_movzx_r8(R_CX, R_AX, 0);
  emit_cmp_imm(R_CX, 32);
  emit_jcc_label(CC_G, tt_ldone);
  emit_add_imm(R_14, 1);
  emit_jmp_label(tt_lstart);
  asm_bind_code(tt_ldone);
  asm_bind_code(tt_rend);
  emit_cmp_rr(R_15, R_14);
  emit_jcc_label(CC_LE, tt_rdone);
  emit_lea(R_AX, R_12, 8);
  emit_add_rr(R_AX, R_15);
  emit_sub_imm(R_AX, 1);
  emit_movzx_r8(R_CX, R_AX, 0);
  emit_cmp_imm(R_CX, 32);
  emit_jcc_label(CC_G, tt_rdone);
  emit_sub_imm(R_15, 1);
  emit_jmp_label(tt_rend);
  asm_bind_code(tt_rdone);
  asm_bind_code(tt_go);
  emit_mov_rr(R_DI, R_12);
  emit_mov_rr(R_SI, R_14);
  emit_mov_rr(R_DX, R_15);
  emit_call_label(RT.text_slice);
  emit_pop(R_15); emit_pop(R_14); emit_pop(R_13); emit_pop(R_12); emit_pop(R_BX);
  emit_ret();

  /* rt_parse_float(rdi=text) -> Outcome Float Problem */
  asm_bind_code(RT.parse_float);
  emit_push(R_BX); emit_push(R_12); emit_push(R_13); emit_push(R_14); emit_push(R_15);
  emit_mov_rr(R_12, R_DI);
  emit_mov_r_mem(R_13, R_12, 0); /* len */
  emit_xor_rr(R_14, R_14);       /* i */
  emit_xor_rr(R_15, R_15);       /* neg */
  emit_xor_rr(R_8, R_8);         /* int acc */
  emit_xor_rr(R_BX, R_BX);       /* digit count */
  int pf_fail = asm_new_label(), pf_digits = asm_new_label(), pf_intdone = asm_new_label();
  int pf_no_dot = asm_new_label(), pf_fracloop = asm_new_label(), pf_fracdone = asm_new_label();
  int pf_expcheck = asm_new_label(), pf_exploop = asm_new_label(), pf_expdone = asm_new_label();
  int pf_done_num = asm_new_label(), pf_exit = asm_new_label();
  int pf_c1 = asm_new_label(), pf_c2 = asm_new_label(), pf_c3 = asm_new_label();
  emit_test_rr(R_13, R_13);
  emit_jcc_label(CC_E, pf_fail);
  emit_lea(R_AX, R_12, 8);
  emit_movzx_r8(R_9, R_AX, 0);
  emit_cmp_imm(R_9, '-');
  emit_jcc_label(CC_NE, pf_c1);
  emit_mov_r_imm32(R_15, 1);
  emit_add_imm(R_14, 1);
  asm_bind_code(pf_c1);
  emit_cmp_imm(R_9, '+');
  emit_jcc_label(CC_NE, pf_c2);
  emit_add_imm(R_14, 1);
  asm_bind_code(pf_c2);
  asm_bind_code(pf_digits);
  emit_cmp_rr(R_14, R_13);
  emit_jcc_label(CC_GE, pf_intdone);
  emit_lea(R_AX, R_12, 8);
  emit_add_rr(R_AX, R_14);
  emit_movzx_r8(R_9, R_AX, 0);
  emit_cmp_imm(R_9, '0');
  emit_jcc_label(CC_L, pf_intdone);
  emit_cmp_imm(R_9, '9');
  emit_jcc_label(CC_G, pf_intdone);
  emit_sub_imm(R_9, '0');
  emit_mov_r_imm32(R_AX, 10);
  emit_imul_rr(R_8, R_AX);
  emit_add_rr(R_8, R_9);
  emit_add_imm(R_BX, 1);
  emit_add_imm(R_14, 1);
  emit_jmp_label(pf_digits);
  asm_bind_code(pf_intdone);
  emit_mov_rr(R_AX, R_8);
  emit_cvtsi2sd_xmm_rax(0);
  emit_xor_rr(R_10, R_10); /* frac acc */
  emit_xor_rr(R_11, R_11); /* frac len */
  emit_cmp_rr(R_14, R_13);
  emit_jcc_label(CC_GE, pf_no_dot);
  emit_lea(R_AX, R_12, 8);
  emit_add_rr(R_AX, R_14);
  emit_movzx_r8(R_9, R_AX, 0);
  emit_cmp_imm(R_9, '.');
  emit_jcc_label(CC_NE, pf_no_dot);
  emit_add_imm(R_14, 1);
  asm_bind_code(pf_fracloop);
  emit_cmp_rr(R_14, R_13);
  emit_jcc_label(CC_GE, pf_fracdone);
  emit_lea(R_AX, R_12, 8);
  emit_add_rr(R_AX, R_14);
  emit_movzx_r8(R_9, R_AX, 0);
  emit_cmp_imm(R_9, '0');
  emit_jcc_label(CC_L, pf_fracdone);
  emit_cmp_imm(R_9, '9');
  emit_jcc_label(CC_G, pf_fracdone);
  emit_sub_imm(R_9, '0');
  emit_mov_r_imm32(R_AX, 10);
  emit_imul_rr(R_10, R_AX);
  emit_add_rr(R_10, R_9);
  emit_add_imm(R_BX, 1);
  emit_add_imm(R_11, 1);
  emit_add_imm(R_14, 1);
  emit_jmp_label(pf_fracloop);
  asm_bind_code(pf_fracdone);
  emit_mov_rr(R_AX, R_10);
  emit_cvtsi2sd_xmm_rax(1);
  emit_mov_r_imm32(R_AX, 1);
  emit_cvtsi2sd_xmm_rax(2);
  uint64_t tenbits = 0; double ten = 10.0; memcpy(&tenbits, &ten, 8);
  emit_mov_r_imm64(R_AX, tenbits);
  emit_movq_xmm_reg(3, R_AX);
  emit_mov_rr(R_9, R_11);
  int pf_pow = asm_new_label(), pf_powdone = asm_new_label();
  asm_bind_code(pf_pow);
  emit_test_rr(R_9, R_9);
  emit_jcc_label(CC_E, pf_powdone);
  emit_sse_bin(0x59, 2, 3);
  emit_sub_imm(R_9, 1);
  emit_jmp_label(pf_pow);
  asm_bind_code(pf_powdone);
  emit_sse_bin(0x5E, 1, 2);
  emit_sse_bin(0x58, 0, 1);
  emit_jmp_label(pf_expcheck);
  asm_bind_code(pf_no_dot);
  asm_bind_code(pf_expcheck);
  emit_cmp_rr(R_14, R_13);
  emit_jcc_label(CC_GE, pf_done_num);
  emit_lea(R_AX, R_12, 8);
  emit_add_rr(R_AX, R_14);
  emit_movzx_r8(R_9, R_AX, 0);
  emit_cmp_imm(R_9, 'e');
  emit_jcc_label(CC_E, pf_c3);
  emit_cmp_imm(R_9, 'E');
  emit_jcc_label(CC_NE, pf_done_num);
  asm_bind_code(pf_c3);
  emit_add_imm(R_14, 1);
  emit_xor_rr(R_10, R_10); /* exp neg */
  emit_cmp_rr(R_14, R_13);
  emit_jcc_label(CC_GE, pf_fail);
  emit_lea(R_AX, R_12, 8);
  emit_add_rr(R_AX, R_14);
  emit_movzx_r8(R_9, R_AX, 0);
  int pf_exp_negsign = asm_new_label(), pf_exp_plus = asm_new_label(), pf_exp_start = asm_new_label();
  emit_cmp_imm(R_9, '-');
  emit_jcc_label(CC_NE, pf_exp_negsign);
  emit_mov_r_imm32(R_10, 1);
  emit_add_imm(R_14, 1);
  asm_bind_code(pf_exp_negsign);
  emit_cmp_imm(R_9, '+');
  emit_jcc_label(CC_NE, pf_exp_plus);
  emit_add_imm(R_14, 1);
  asm_bind_code(pf_exp_plus);
  asm_bind_code(pf_exp_start);
  emit_xor_rr(R_9, R_9);
  emit_xor_rr(R_11, R_11);
  asm_bind_code(pf_exploop);
  emit_cmp_rr(R_14, R_13);
  emit_jcc_label(CC_GE, pf_expdone);
  emit_lea(R_AX, R_12, 8);
  emit_add_rr(R_AX, R_14);
  emit_movzx_r8(R_8, R_AX, 0);
  emit_cmp_imm(R_8, '0');
  emit_jcc_label(CC_L, pf_expdone);
  emit_cmp_imm(R_8, '9');
  emit_jcc_label(CC_G, pf_expdone);
  emit_sub_imm(R_8, '0');
  emit_mov_r_imm32(R_AX, 10);
  emit_imul_rr(R_9, R_AX);
  emit_add_rr(R_9, R_8);
  emit_add_imm(R_11, 1);
  emit_add_imm(R_14, 1);
  emit_jmp_label(pf_exploop);
  asm_bind_code(pf_expdone);
  emit_test_rr(R_11, R_11);
  emit_jcc_label(CC_E, pf_fail);
  emit_mov_r_imm64(R_AX, tenbits);
  emit_movq_xmm_reg(2, R_AX);
  int pf_eloop = asm_new_label(), pf_edone = asm_new_label();
  asm_bind_code(pf_eloop);
  emit_test_rr(R_9, R_9);
  emit_jcc_label(CC_E, pf_edone);
  int pf_epos = asm_new_label(), pf_edone2 = asm_new_label();
  emit_test_rr(R_10, R_10);
  emit_jcc_label(CC_E, pf_epos);
  emit_sse_bin(0x5E, 0, 2);
  emit_jmp_label(pf_edone2);
  asm_bind_code(pf_epos);
  emit_sse_bin(0x59, 0, 2);
  asm_bind_code(pf_edone2);
  emit_sub_imm(R_9, 1);
  emit_jmp_label(pf_eloop);
  asm_bind_code(pf_edone);
  asm_bind_code(pf_done_num);
  emit_test_rr(R_15, R_15);
  int pf_pos = asm_new_label();
  emit_jcc_label(CC_E, pf_pos);
  uint64_t negonebits = 0; double negone = -1.0; memcpy(&negonebits, &negone, 8);
  emit_mov_r_imm64(R_AX, negonebits);
  emit_movq_xmm_reg(1, R_AX);
  emit_sse_bin(0x59, 0, 1);
  asm_bind_code(pf_pos);
  emit_test_rr(R_BX, R_BX);
  emit_jcc_label(CC_E, pf_fail);
  emit_movq_reg_xmm(R_AX, 0);
  emit_push(R_AX);
  emit_mov_r_imm32(R_DI, 16);
  emit_call_label(RT.alloc);
  emit_pop(R_CX);
  emit_mov_mem_imm32(R_AX, 0, 0);
  emit_mov_mem_r(R_AX, 8, R_CX);
  emit_jmp_label(pf_exit);
  asm_bind_code(pf_fail);
  emit_mov_r_label(R_DI, RT.lbl_invalid_int, 0);
  emit_call_label(RT.problem_from_text);
  emit_mov_rr(R_15, R_AX);
  emit_mov_r_imm32(R_DI, 16);
  emit_call_label(RT.alloc);
  emit_mov_mem_imm32(R_AX, 0, 1);
  emit_mov_mem_r(R_AX, 8, R_15);
  asm_bind_code(pf_exit);
  emit_pop(R_15); emit_pop(R_14); emit_pop(R_13); emit_pop(R_12); emit_pop(R_BX);
  emit_ret();

  /* rt_read_file(rdi=path Text) -> Outcome Text Problem */
  asm_bind_code(RT.read_file);
  if (g_windows_target) {
    int icf = pe_import("CreateFileA"), igfs = pe_import("GetFileSize");
    int irf = pe_import("ReadFile"), icl = pe_import("CloseHandle");
    emit_push(R_BX); emit_push(R_12); emit_push(R_13); emit_push(R_14); emit_push(R_15);
    emit_mov_rr(R_12, R_DI);
    emit_win_begin(3);
    emit_lea(R_CX, R_12, 8);
    emit_mov_r_imm32(R_DX, 0x80000000);
    emit_mov_r_imm32(R_8, 1);
    emit_xor_rr(R_9, R_9);
    emit_mov_mem_imm32(R_SP, 32, 3);
    emit_mov_mem_imm32(R_SP, 40, 0x80);
    emit_mov_mem_imm32(R_SP, 48, 0);
    emit_win_call(icf);
    int rf_fail = asm_new_label(), rf_done = asm_new_label();
    emit_cmp_imm(R_AX, -1);
    emit_jcc_label(CC_E, rf_fail);
    emit_mov_rr(R_BX, R_AX);
    emit_win_begin(0);
    emit_mov_rr(R_CX, R_BX);
    emit_xor_rr(R_DX, R_DX);
    emit_win_call(igfs);
    emit_mov_rr(R_13, R_AX);
    emit_mov_rr(R_DI, R_13);
    emit_add_imm(R_DI, 9);
    emit_call_label(RT.alloc);
    emit_mov_rr(R_14, R_AX);
    emit_mov_mem_r(R_14, 0, R_13);
    emit_win_begin(0);
    emit_mov_rr(R_CX, R_BX);
    emit_lea(R_DX, R_14, 8);
    emit_mov_rr(R_8, R_13);
    emit_mov_r_label(R_9, RT.win_written, 0);
    emit_mov_mem_imm32(R_SP, 32, 0);
    emit_win_call(irf);
    emit_win_begin(0);
    emit_mov_rr(R_CX, R_BX);
    emit_win_call(icl);
    emit_lea(R_DI, R_14, 8);
    emit_add_rr(R_DI, R_13);
    emit_mov_mem_imm8(R_DI, 0, 0);
    emit_mov_r_imm32(R_DI, 16);
    emit_call_label(RT.alloc);
    emit_mov_mem_imm32(R_AX, 0, 0);
    emit_mov_mem_r(R_AX, 8, R_14);
    emit_jmp_label(rf_done);
    asm_bind_code(rf_fail);
    emit_mov_r_label(R_DI, RT.lbl_read_err, 0);
    emit_call_label(RT.problem_from_text);
    emit_mov_rr(R_15, R_AX);
    emit_mov_r_imm32(R_DI, 16);
    emit_call_label(RT.alloc);
    emit_mov_mem_imm32(R_AX, 0, 1);
    emit_mov_mem_r(R_AX, 8, R_15);
    asm_bind_code(rf_done);
    emit_pop(R_15); emit_pop(R_14); emit_pop(R_13); emit_pop(R_12); emit_pop(R_BX);
    emit_ret();
    goto read_file_done_emit;
  }
  emit_push(R_BX); emit_push(R_12); emit_push(R_13); emit_push(R_14); emit_push(R_15);
  emit_sub_rsp(256);
  emit_mov_rr(R_12, R_DI);
  emit_mov_r_imm32(R_AX, 2);
  emit_lea(R_DI, R_12, 8);
  emit_xor_rr(R_SI, R_SI);
  emit_xor_rr(R_DX, R_DX);
  emit_syscall();
  int rf_fail = asm_new_label(), rf_closefail = asm_new_label(), rf_done = asm_new_label();
  int rf_readloop = asm_new_label(), rf_readdone = asm_new_label();
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_L, rf_fail);
  emit_mov_rr(R_BX, R_AX);
  emit_mov_r_imm32(R_AX, 5);
  emit_mov_rr(R_DI, R_BX);
  emit_mov_rr(R_SI, R_SP);
  emit_syscall();
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_L, rf_closefail);
  emit_mov_r_mem(R_13, R_SP, 48);
  emit_mov_rr(R_DI, R_13);
  emit_add_imm(R_DI, 9);
  emit_call_label(RT.alloc);
  emit_mov_rr(R_14, R_AX);
  emit_mov_mem_r(R_14, 0, R_13);
  emit_xor_rr(R_15, R_15);
  asm_bind_code(rf_readloop);
  emit_cmp_rr(R_15, R_13);
  emit_jcc_label(CC_GE, rf_readdone);
  emit_mov_r_imm32(R_AX, 0);
  emit_mov_rr(R_DI, R_BX);
  emit_lea(R_SI, R_14, 8);
  emit_add_rr(R_SI, R_15);
  emit_mov_rr(R_DX, R_13);
  emit_sub_rr(R_DX, R_15);
  emit_syscall();
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_LE, rf_readdone);
  emit_add_rr(R_15, R_AX);
  emit_jmp_label(rf_readloop);
  asm_bind_code(rf_readdone);
  emit_mov_r_imm32(R_AX, 3);
  emit_mov_rr(R_DI, R_BX);
  emit_syscall();
  emit_mov_mem_r(R_14, 0, R_15);
  emit_lea(R_DI, R_14, 8);
  emit_add_rr(R_DI, R_15);
  emit_mov_mem_imm8(R_DI, 0, 0);
  emit_mov_r_imm32(R_DI, 16);
  emit_call_label(RT.alloc);
  emit_mov_mem_imm32(R_AX, 0, 0);
  emit_mov_mem_r(R_AX, 8, R_14);
  emit_jmp_label(rf_done);
  asm_bind_code(rf_closefail);
  emit_mov_r_imm32(R_AX, 3);
  emit_mov_rr(R_DI, R_BX);
  emit_syscall();
  asm_bind_code(rf_fail);
  emit_mov_r_label(R_DI, RT.lbl_read_err, 0);
  emit_call_label(RT.problem_from_text);
  emit_mov_rr(R_15, R_AX);
  emit_mov_r_imm32(R_DI, 16);
  emit_call_label(RT.alloc);
  emit_mov_mem_imm32(R_AX, 0, 1);
  emit_mov_mem_r(R_AX, 8, R_15);
  asm_bind_code(rf_done);
  emit_add_rsp(256);
  emit_pop(R_15); emit_pop(R_14); emit_pop(R_13); emit_pop(R_12); emit_pop(R_BX);
  emit_ret();
  read_file_done_emit: ;

  /* rt_write_file(rdi=path, rsi=content) -> Outcome () Problem */
  asm_bind_code(RT.write_file);
  emit_push(R_BX); emit_push(R_12); emit_push(R_13);
  emit_mov_rr(R_12, R_DI);
  emit_mov_rr(R_13, R_SI);
  int wf_fail = asm_new_label(), wf_done = asm_new_label();
  if (!g_windows_target) {
    emit_mov_r_imm32(R_AX, 2);
    emit_lea(R_DI, R_12, 8);
    emit_mov_r_imm32(R_SI, 577);
    emit_mov_r_imm32(R_DX, 420);
    emit_syscall();
    emit_test_rr(R_AX, R_AX);
    emit_jcc_label(CC_L, wf_fail);
    emit_mov_rr(R_BX, R_AX);
    emit_mov_r_imm32(R_AX, 1);
    emit_mov_rr(R_DI, R_BX);
    emit_lea(R_SI, R_13, 8);
    emit_mov_r_mem(R_DX, R_13, 0);
    emit_syscall();
    emit_mov_r_imm32(R_AX, 3);
    emit_mov_rr(R_DI, R_BX);
    emit_syscall();
  } else {
    int icf = pe_import("CreateFileA"), iwf = pe_import("WriteFile"), icl = pe_import("CloseHandle");
    emit_win_begin(3);
    emit_lea(R_CX, R_12, 8);
    emit_mov_r_imm32(R_DX, 0x40000000);
    emit_xor_rr(R_8, R_8);
    emit_xor_rr(R_9, R_9);
    emit_mov_mem_imm32(R_SP, 32, 2);
    emit_mov_mem_imm32(R_SP, 40, 0x80);
    emit_mov_mem_imm32(R_SP, 48, 0);
    emit_win_call(icf);
    emit_cmp_imm(R_AX, -1);
    emit_jcc_label(CC_E, wf_fail);
    emit_mov_rr(R_BX, R_AX);
    emit_win_begin(0);
    emit_mov_rr(R_CX, R_BX);
    emit_lea(R_DX, R_13, 8);
    emit_mov_r_mem(R_8, R_13, 0);
    emit_mov_r_label(R_9, RT.win_written, 0);
    emit_mov_mem_imm32(R_SP, 32, 0);
    emit_win_call(iwf);
    emit_win_begin(0);
    emit_mov_rr(R_CX, R_BX);
    emit_win_call(icl);
  }
  emit_mov_r_imm32(R_DI, 16);
  emit_call_label(RT.alloc);
  emit_mov_mem_imm32(R_AX, 0, 0);
  emit_mov_mem_imm32(R_AX, 8, 0);
  emit_jmp_label(wf_done);
  asm_bind_code(wf_fail);
  emit_mov_r_label(R_DI, RT.lbl_write_err, 0);
  emit_call_label(RT.problem_from_text);
  emit_mov_rr(R_13, R_AX);
  emit_mov_r_imm32(R_DI, 16);
  emit_call_label(RT.alloc);
  emit_mov_mem_imm32(R_AX, 0, 1);
  emit_mov_mem_r(R_AX, 8, R_13);
  asm_bind_code(wf_done);
  emit_pop(R_13); emit_pop(R_12); emit_pop(R_BX);
  emit_ret();

  /* rt_system(rdi=cmd Text) -> exit status */
  asm_bind_code(RT.system_exec);
  if (g_windows_target) {
    emit_mov_r_imm64(R_AX, (uint64_t)-1);
    emit_ret();
    goto system_done_emit;
  }
  emit_push(R_BX); emit_push(R_12);
  emit_mov_rr(R_12, R_DI);
  emit_mov_r_imm32(R_AX, 57); /* fork */
  emit_syscall();
  int sys_parent = asm_new_label(), sys_fail = asm_new_label(), sys_done = asm_new_label();
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_NE, sys_parent);
  /* child */
  emit_sub_rsp(48);
  emit_mov_r_label(R_10, RT.lbl_bin_sh, 0);
  emit_add_imm(R_10, 8);
  emit_mov_mem_r(R_SP, 0, R_10);
  emit_mov_r_label(R_10, RT.lbl_dash_c, 0);
  emit_add_imm(R_10, 8);
  emit_mov_mem_r(R_SP, 8, R_10);
  emit_mov_rr(R_10, R_12);
  emit_add_imm(R_10, 8);
  emit_mov_mem_r(R_SP, 16, R_10);
  emit_mov_mem_imm32(R_SP, 24, 0);
  emit_mov_r_label(R_10, RT.lbl_path, 0);
  emit_add_imm(R_10, 8);
  emit_mov_mem_r(R_SP, 32, R_10);
  emit_mov_mem_imm32(R_SP, 40, 0);
  emit_mov_r_label(R_10, RT.envp_ptr, 0);
  emit_mov_r_mem(R_DX, R_10, 0);
  int sys_env_fallback = asm_new_label(), sys_exec_now = asm_new_label();
  emit_test_rr(R_DX, R_DX);
  emit_jcc_label(CC_E, sys_env_fallback);
  emit_jmp_label(sys_exec_now);
  asm_bind_code(sys_env_fallback);
  emit_lea(R_DX, R_SP, 32);
  asm_bind_code(sys_exec_now);
  emit_mov_r_imm32(R_AX, 59); /* execve */
  emit_mov_r_label(R_DI, RT.lbl_bin_sh, 0);
  emit_add_imm(R_DI, 8);
  emit_lea(R_SI, R_SP, 0);
  emit_syscall();
  emit_mov_r_imm32(R_AX, 60);
  emit_mov_r_imm32(R_DI, 127);
  emit_syscall();
  emit_hlt();
  asm_bind_code(sys_parent);
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_L, sys_fail);
  emit_mov_rr(R_BX, R_AX);
  emit_sub_rsp(16);
  emit_mov_r_imm32(R_AX, 61); /* wait4 */
  emit_mov_rr(R_DI, R_BX);
  emit_lea(R_SI, R_SP, 0);
  emit_xor_rr(R_DX, R_DX);
  emit_xor_rr(R_10, R_10);
  emit_syscall();
  emit_mov_r_mem(R_AX, R_SP, 0);
  emit_add_rsp(16);
  emit_shr_imm(R_AX, 8);
  emit_and_imm(R_AX, 0xff);
  emit_jmp_label(sys_done);
  asm_bind_code(sys_fail);
  emit_mov_r_imm64(R_AX, (uint64_t)-1);
  asm_bind_code(sys_done);
  emit_pop(R_12); emit_pop(R_BX);
  emit_ret();
  system_done_emit: ;

  /* rt_args() -> List Text using saved initial stack pointer */
  asm_bind_code(RT.args);
  if (g_windows_target) {
    int igcl = pe_import("GetCommandLineA");
    emit_push(R_BX); emit_push(R_12); emit_push(R_13); emit_push(R_14); emit_push(R_15);
    emit_win_begin(0);
    emit_win_call(igcl);
    /* rax = char* command line */
    emit_mov_rr(R_8, R_AX);
    emit_xor_rr(R_CX, R_CX);
    int ag2_len = asm_new_label(), ag2_lend = asm_new_label();
    asm_bind_code(ag2_len);
    emit_mov_rr(R_9, R_8);
    emit_add_rr(R_9, R_CX);
    emit_movzx_r8(R_10, R_9, 0);
    emit_test_rr(R_10, R_10);
    emit_jcc_label(CC_E, ag2_lend);
    emit_add_imm(R_CX, 1);
    emit_jmp_label(ag2_len);
    asm_bind_code(ag2_lend);
    emit_push(R_8); emit_push(R_CX);
    emit_mov_rr(R_DI, R_CX);
    emit_add_imm(R_DI, 9);
    emit_call_label(RT.alloc);
    emit_pop(R_CX); emit_pop(R_8);
    emit_mov_mem_r(R_AX, 0, R_CX);
    emit_mov_rr(R_12, R_AX);
    emit_lea(R_DI, R_12, 8);
    emit_mov_rr(R_SI, R_8);
    emit_cld();
    emit_rep_movsb();
    emit_mov_mem_imm8(R_DI, 0, 0);
    emit_call_label(RT.list_new);
    emit_mov_rr(R_15, R_AX);
    emit_mov_rr(R_DI, R_15);
    emit_mov_rr(R_SI, R_12);
    emit_call_label(RT.list_push);
    emit_mov_rr(R_AX, R_15);
    emit_pop(R_15); emit_pop(R_14); emit_pop(R_13); emit_pop(R_12); emit_pop(R_BX);
    emit_ret();
    goto args_done_emit;
  }
  emit_push(R_BX); emit_push(R_12); emit_push(R_13); emit_push(R_14); emit_push(R_15);
  emit_mov_r_label(R_10, RT.argv_ptr, 0);
  emit_mov_r_mem(R_12, R_10, 0);
  emit_mov_r_mem(R_13, R_12, 0); /* argc */
  emit_lea(R_14, R_12, 8);       /* argv */
  emit_call_label(RT.list_new);
  emit_mov_rr(R_15, R_AX);
  emit_xor_rr(R_BX, R_BX);
  int ag_loop = asm_new_label(), ag_len = asm_new_label(), ag_lend = asm_new_label(), ag_done = asm_new_label();
  asm_bind_code(ag_loop);
  emit_cmp_rr(R_BX, R_13);
  emit_jcc_label(CC_GE, ag_done);
  emit_mov_rr(R_AX, R_BX);
  emit_shl_imm(R_AX, 3);
  emit_add_rr(R_AX, R_14);
  emit_mov_r_mem(R_8, R_AX, 0); /* char* */
  emit_xor_rr(R_CX, R_CX);
  asm_bind_code(ag_len);
  emit_mov_rr(R_9, R_8);
  emit_add_rr(R_9, R_CX);
  emit_movzx_r8(R_10, R_9, 0);
  emit_test_rr(R_10, R_10);
  emit_jcc_label(CC_E, ag_lend);
  emit_add_imm(R_CX, 1);
  emit_jmp_label(ag_len);
  asm_bind_code(ag_lend);
  emit_push(R_8); emit_push(R_CX);
  emit_mov_rr(R_DI, R_CX);
  emit_add_imm(R_DI, 9);
  emit_call_label(RT.alloc);
  emit_pop(R_CX); emit_pop(R_8);
  emit_mov_mem_r(R_AX, 0, R_CX);
  emit_mov_rr(R_10, R_AX);
  emit_lea(R_DI, R_10, 8);
  emit_mov_rr(R_SI, R_8);
  emit_cld();
  emit_rep_movsb();
  emit_mov_mem_imm8(R_DI, 0, 0);
  emit_mov_rr(R_DI, R_15);
  emit_mov_rr(R_SI, R_10);
  emit_call_label(RT.list_push);
  emit_add_imm(R_BX, 1);
  emit_jmp_label(ag_loop);
  asm_bind_code(ag_done);
  emit_mov_rr(R_AX, R_15);
  emit_pop(R_15); emit_pop(R_14); emit_pop(R_13); emit_pop(R_12); emit_pop(R_BX);
  emit_ret();
  args_done_emit: ;

  /* rt_list_dir(rdi=path Text) -> List Text */
  asm_bind_code(RT.list_dir);
  if (g_windows_target) {
    emit_call_label(RT.list_new);
    emit_ret();
    goto list_dir_done_emit;
  }
  emit_push(R_BX); emit_push(R_12); emit_push(R_13); emit_push(R_14); emit_push(R_15);
  emit_mov_rr(R_12, R_DI);
  emit_mov_r_imm32(R_AX, 2);
  emit_lea(R_DI, R_12, 8);
  emit_mov_r_imm32(R_SI, 0x10000); /* O_RDONLY|O_DIRECTORY */
  emit_xor_rr(R_DX, R_DX);
  emit_syscall();
  int ld_fail = asm_new_label(), ld_done = asm_new_label();
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_L, ld_fail);
  emit_mov_rr(R_BX, R_AX);
  emit_mov_r_imm32(R_DI, 32768);
  emit_call_label(RT.alloc);
  emit_mov_rr(R_14, R_AX);
  emit_call_label(RT.list_new);
  emit_mov_rr(R_15, R_AX);
  int ld_get = asm_new_label(), ld_entry = asm_new_label(), ld_skip = asm_new_label();
  int ld_keep = asm_new_label(), ld_len = asm_new_label(), ld_lend = asm_new_label();
  int ld_after_advance = asm_new_label(), ld_final = asm_new_label();
  asm_bind_code(ld_get);
  emit_mov_r_imm32(R_AX, 217); /* getdents64 */
  emit_mov_rr(R_DI, R_BX);
  emit_mov_rr(R_SI, R_14);
  emit_mov_r_imm32(R_DX, 32768);
  emit_syscall();
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_LE, ld_done);
  emit_mov_rr(R_13, R_AX);
  emit_xor_rr(R_12, R_12);
  asm_bind_code(ld_entry);
  emit_cmp_rr(R_12, R_13);
  emit_jcc_label(CC_GE, ld_get);
  emit_mov_rr(R_8, R_14);
  emit_add_rr(R_8, R_12);
  /* 32-bit load at entry+16 */
  e_rex(0, R_9 >= 8, 0, R_8 >= 8);
  e8(0x8B);
  e_modrm_mem(R_9, R_8, 16);
  emit_and_imm(R_9, 0xffff); /* reclen */
  emit_push(R_9);
  emit_push(R_8);
  emit_lea(R_10, R_8, 19); /* name */
  emit_movzx_r8(R_11, R_10, 0);
  emit_cmp_imm(R_11, '.');
  emit_jcc_label(CC_NE, ld_keep);
  emit_movzx_r8(R_11, R_10, 1);
  emit_test_rr(R_11, R_11);
  emit_jcc_label(CC_E, ld_skip);
  emit_cmp_imm(R_11, '.');
  emit_jcc_label(CC_NE, ld_keep);
  emit_movzx_r8(R_11, R_10, 2);
  emit_test_rr(R_11, R_11);
  emit_jcc_label(CC_E, ld_skip);
  asm_bind_code(ld_keep);
  emit_xor_rr(R_CX, R_CX);
  asm_bind_code(ld_len);
  emit_mov_rr(R_11, R_10);
  emit_add_rr(R_11, R_CX);
  emit_movzx_r8(R_AX, R_11, 0);
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_E, ld_lend);
  emit_add_imm(R_CX, 1);
  emit_jmp_label(ld_len);
  asm_bind_code(ld_lend);
  emit_push(R_10);
  emit_push(R_CX);
  emit_mov_rr(R_DI, R_CX);
  emit_add_imm(R_DI, 9);
  emit_call_label(RT.alloc);
  emit_pop(R_CX); emit_pop(R_10);
  emit_mov_mem_r(R_AX, 0, R_CX);
  emit_mov_rr(R_11, R_AX);
  emit_lea(R_DI, R_11, 8);
  emit_mov_rr(R_SI, R_10);
  emit_cld();
  emit_rep_movsb();
  emit_mov_mem_imm8(R_DI, 0, 0);
  emit_mov_rr(R_DI, R_15);
  emit_mov_rr(R_SI, R_11);
  emit_call_label(RT.list_push);
  emit_jmp_label(ld_after_advance);
  asm_bind_code(ld_skip);
  asm_bind_code(ld_after_advance);
  emit_pop(R_8);
  emit_pop(R_9);
  emit_add_rr(R_12, R_9);
  emit_jmp_label(ld_entry);
  asm_bind_code(ld_done);
  emit_mov_r_imm32(R_AX, 3);
  emit_mov_rr(R_DI, R_BX);
  emit_syscall();
  emit_mov_rr(R_AX, R_15);
  emit_jmp_label(ld_final);
  asm_bind_code(ld_fail);
  emit_call_label(RT.list_new);
  asm_bind_code(ld_final);
  emit_pop(R_15); emit_pop(R_14); emit_pop(R_13); emit_pop(R_12); emit_pop(R_BX);
  emit_ret();
  list_dir_done_emit: ;
}

/* ------------------------------------------------------------------ */
/* Native primitive layer used by lib/ extern declarations             */
/* ------------------------------------------------------------------ */

typedef struct PrimEntry { char *name; int label; } PrimEntry;
static PrimEntry *g_prim_entries;
static int g_nprim_entries;

static void prim_register(const char *name, int label) {
  for (int i = 0; i < g_nprim_entries; i++)
    if (!strcmp(g_prim_entries[i].name, name)) return;
  g_prim_entries = xrealloc(g_prim_entries, sizeof(PrimEntry) * (size_t)(g_nprim_entries + 1));
  g_prim_entries[g_nprim_entries].name = xstrdup(name);
  g_prim_entries[g_nprim_entries].label = label;
  g_nprim_entries++;
}
static int prim_find(const char *name) {
  for (int i = 0; i < g_nprim_entries; i++)
    if (!strcmp(g_prim_entries[i].name, name)) return g_prim_entries[i].label;
  return -1;
}
static int prim_define(const char *name) {
  int l = asm_new_label();
  prim_register(name, l);
  label_set_name(l, name);
  if (g_debug_symbols) sym_record(l, name);
  return l;
}
static void prim_alias(const char *name, int label) {
  prim_register(name, label);
}

static void emit_prim_smart(void) {
  int l;
  /* cell */
  l = prim_define("crips_cell_new");
  asm_bind_code(l);
  emit_push(R_12); emit_mov_rr(R_12, R_DI);
  emit_mov_r_imm32(R_DI, 8); emit_call_label(RT.alloc);
  emit_mov_mem_r(R_AX, 0, R_12);
  emit_pop(R_12); emit_ret();

  l = prim_define("crips_cell_get"); asm_bind_code(l);
  emit_mov_r_mem(R_AX, R_DI, 0); emit_ret();

  l = prim_define("crips_cell_set"); asm_bind_code(l);
  emit_mov_mem_r(R_DI, 0, R_SI);
  emit_mov_r_imm32(R_AX, 1); emit_ret();

  /* refcell: [value, borrows] */
  l = prim_define("crips_refcell_new"); asm_bind_code(l);
  emit_push(R_12); emit_mov_rr(R_12, R_DI);
  emit_mov_r_imm32(R_DI, 16); emit_call_label(RT.alloc);
  emit_mov_mem_r(R_AX, 0, R_12);
  emit_mov_mem_imm32(R_AX, 8, 0);
  emit_pop(R_12); emit_ret();

  l = prim_define("crips_refcell_get"); asm_bind_code(l);
  emit_mov_r_mem(R_AX, R_DI, 0); emit_ret();

  l = prim_define("crips_refcell_set"); asm_bind_code(l);
  emit_mov_mem_r(R_DI, 0, R_SI);
  emit_mov_r_imm32(R_AX, 1); emit_ret();

  l = prim_define("crips_refcell_borrow_read"); asm_bind_code(l);
  int rr_fail = asm_new_label(), rr_ok = asm_new_label(), rr_done = asm_new_label();
  emit_mov_r_mem(R_AX, R_DI, 8);
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_L, rr_fail);
  emit_mov_r_mem(R_CX, R_DI, 8);
  emit_add_imm(R_CX, 1);
  emit_mov_mem_r(R_DI, 8, R_CX);
  asm_bind_code(rr_ok);
  emit_mov_r_imm32(R_AX, 1); emit_jmp_label(rr_done);
  asm_bind_code(rr_fail); emit_xor_rr(R_AX, R_AX);
  asm_bind_code(rr_done); emit_ret();

  l = prim_define("crips_refcell_borrow_write"); asm_bind_code(l);
  int bw_fail = asm_new_label(), bw_done = asm_new_label();
  emit_mov_r_mem(R_AX, R_DI, 8);
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_NE, bw_fail);
  emit_mov_mem_imm32(R_DI, 8, -1);
  emit_mov_r_imm32(R_AX, 1); emit_jmp_label(bw_done);
  asm_bind_code(bw_fail); emit_xor_rr(R_AX, R_AX);
  asm_bind_code(bw_done); emit_ret();

  l = prim_define("crips_refcell_release_read"); asm_bind_code(l);
  int rlr_fail = asm_new_label(), rlr_done = asm_new_label();
  emit_mov_r_mem(R_CX, R_DI, 8);
  emit_test_rr(R_CX, R_CX);
  emit_jcc_label(CC_LE, rlr_fail);
  emit_sub_imm(R_CX, 1);
  emit_mov_mem_r(R_DI, 8, R_CX);
  emit_mov_r_imm32(R_AX, 1); emit_jmp_label(rlr_done);
  asm_bind_code(rlr_fail); emit_xor_rr(R_AX, R_AX);
  asm_bind_code(rlr_done); emit_ret();

  l = prim_define("crips_refcell_release_write"); asm_bind_code(l);
  int rlw_fail = asm_new_label(), rlw_done = asm_new_label();
  emit_mov_r_mem(R_CX, R_DI, 8);
  emit_cmp_imm(R_CX, -1);
  emit_jcc_label(CC_NE, rlw_fail);
  emit_mov_mem_imm32(R_DI, 8, 0);
  emit_mov_r_imm32(R_AX, 1); emit_jmp_label(rlw_done);
  asm_bind_code(rlw_fail); emit_xor_rr(R_AX, R_AX);
  asm_bind_code(rlw_done); emit_ret();

  /* shared_i64: [strong, weak, value] */
  l = prim_define("crips_shared_i64_new"); asm_bind_code(l);
  emit_push(R_12); emit_mov_rr(R_12, R_DI);
  emit_mov_r_imm32(R_DI, 24); emit_call_label(RT.alloc);
  emit_mov_mem_imm32(R_AX, 0, 1);
  emit_mov_mem_imm32(R_AX, 8, 0);
  emit_mov_mem_r(R_AX, 16, R_12);
  emit_pop(R_12); emit_ret();

  l = prim_define("crips_shared_i64_clone"); asm_bind_code(l);
  emit_mov_r_imm32(R_AX, 1);
  emit_lock_xadd_mem_reg(R_DI, 0, R_AX);
  emit_mov_rr(R_AX, R_DI); emit_ret();

  l = prim_define("crips_shared_i64_get"); asm_bind_code(l);
  emit_mov_r_mem(R_AX, R_DI, 16); emit_ret();

  l = prim_define("crips_shared_i64_strong"); asm_bind_code(l);
  emit_mov_r_mem(R_AX, R_DI, 0); emit_ret();

  l = prim_define("crips_shared_i64_drop"); asm_bind_code(l);
  int sd_zero = asm_new_label(), sd_done = asm_new_label();
  emit_mov_r_imm32(R_AX, 1);
  emit_neg_r(R_AX);
  emit_lock_xadd_mem_reg(R_DI, 0, R_AX);
  emit_cmp_imm(R_AX, 1);
  emit_jcc_label(CC_G, sd_zero);
  emit_mov_r_imm32(R_AX, 1); emit_jmp_label(sd_done);
  asm_bind_code(sd_zero); emit_xor_rr(R_AX, R_AX);
  asm_bind_code(sd_done); emit_ret();

  l = prim_define("crips_shared_i64_downgrade"); asm_bind_code(l);
  emit_mov_r_imm32(R_AX, 1);
  emit_lock_xadd_mem_reg(R_DI, 8, R_AX);
  emit_mov_rr(R_AX, R_DI); emit_ret();

  l = prim_define("crips_shared_i64_upgrade"); asm_bind_code(l);
  int su_fail = asm_new_label();
  emit_mov_r_mem(R_AX, R_DI, 0);
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_LE, su_fail);
  emit_mov_r_imm32(R_AX, 1);
  emit_lock_xadd_mem_reg(R_DI, 0, R_AX);
  emit_mov_rr(R_AX, R_DI); emit_ret();
  asm_bind_code(su_fail); emit_xor_rr(R_AX, R_AX); emit_ret();

  l = prim_define("crips_shared_i64_weak_count"); asm_bind_code(l);
  emit_mov_r_mem(R_AX, R_DI, 8); emit_ret();

  l = prim_define("crips_shared_i64_weak_drop"); asm_bind_code(l);
  int wd_zero = asm_new_label(), wd_done = asm_new_label();
  emit_mov_r_imm32(R_AX, 1);
  emit_neg_r(R_AX);
  emit_lock_xadd_mem_reg(R_DI, 8, R_AX);
  emit_cmp_imm(R_AX, 1);
  emit_jcc_label(CC_G, wd_zero);
  emit_mov_r_imm32(R_AX, 1); emit_jmp_label(wd_done);
  asm_bind_code(wd_zero); emit_xor_rr(R_AX, R_AX);
  asm_bind_code(wd_done); emit_ret();

  /* arena uses the List header layout [len, cap, data] */
  prim_alias("crips_arena_new", RT.list_new);
  prim_alias("crips_arena_get", RT.list_at);
  prim_alias("crips_arena_clear", RT.list_clear);

  l = prim_define("crips_arena_push"); asm_bind_code(l);
  emit_push(R_12);
  emit_mov_r_mem(R_12, R_DI, 0);
  emit_call_label(RT.list_push);
  emit_mov_rr(R_AX, R_12);
  emit_pop(R_12); emit_ret();

  l = prim_define("crips_arena_set"); asm_bind_code(l);
  emit_call_label(RT.list_set);
  emit_mov_r_imm32(R_AX, 1); emit_ret();

  l = prim_define("crips_arena_len"); asm_bind_code(l);
  emit_mov_r_mem(R_AX, R_DI, 0); emit_ret();
}

static void emit_prim_sync(void) {
  int l;
  /* mutex */
  l = prim_define("crips_mutex_new"); asm_bind_code(l);
  emit_push(R_12); emit_mov_r_imm32(R_DI, 8); emit_call_label(RT.alloc);
  emit_mov_mem_imm32(R_AX, 0, 0);
  emit_pop(R_12); emit_ret();

  l = prim_define("crips_mutex_lock"); asm_bind_code(l);
  int ml_retry = asm_new_label(), ml_got = asm_new_label();
  asm_bind_code(ml_retry);
  emit_mov_r_imm32(R_AX, 1);
  emit_lock_xchg_mem_reg(R_DI, 0, R_AX);
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_E, ml_got);
  emit_pause(); emit_jmp_label(ml_retry);
  asm_bind_code(ml_got);
  emit_mov_r_imm32(R_AX, 1); emit_ret();

  l = prim_define("crips_mutex_unlock"); asm_bind_code(l);
  emit_mov_mem_imm32(R_DI, 0, 0);
  emit_mov_r_imm32(R_AX, 1); emit_ret();

  /* rwlock: [spin, readers, writer] */
  l = prim_define("crips_rwlock_new"); asm_bind_code(l);
  emit_push(R_12); emit_mov_r_imm32(R_DI, 24); emit_call_label(RT.alloc);
  emit_mov_mem_imm32(R_AX, 0, 0);
  emit_mov_mem_imm32(R_AX, 8, 0);
  emit_mov_mem_imm32(R_AX, 16, 0);
  emit_pop(R_12); emit_ret();

  l = prim_define("crips_rwlock_read_lock"); asm_bind_code(l);
  int rl_retry = asm_new_label(), rl_spin = asm_new_label(), rl_rel = asm_new_label(), rl_got = asm_new_label();
  asm_bind_code(rl_retry);
  emit_mov_r_imm32(R_AX, 1);
  emit_lock_xchg_mem_reg(R_DI, 0, R_AX);
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_E, rl_spin);
  emit_pause(); emit_jmp_label(rl_retry);
  asm_bind_code(rl_spin);
  emit_mov_r_mem(R_CX, R_DI, 16);
  emit_test_rr(R_CX, R_CX);
  emit_jcc_label(CC_NE, rl_rel);
  emit_mov_r_mem(R_CX, R_DI, 8);
  emit_add_imm(R_CX, 1);
  emit_mov_mem_r(R_DI, 8, R_CX);
  emit_mov_mem_imm32(R_DI, 0, 0);
  asm_bind_code(rl_got);
  emit_mov_r_imm32(R_AX, 1); emit_ret();
  asm_bind_code(rl_rel);
  emit_mov_mem_imm32(R_DI, 0, 0);
  emit_pause(); emit_jmp_label(rl_retry);

  l = prim_define("crips_rwlock_read_unlock"); asm_bind_code(l);
  emit_mov_r_mem(R_CX, R_DI, 8);
  emit_sub_imm(R_CX, 1);
  emit_mov_mem_r(R_DI, 8, R_CX);
  emit_mov_r_imm32(R_AX, 1); emit_ret();

  l = prim_define("crips_rwlock_write_lock"); asm_bind_code(l);
  int wl_retry = asm_new_label(), wl_spin = asm_new_label(), wl_rel = asm_new_label(), wl_got = asm_new_label();
  asm_bind_code(wl_retry);
  emit_mov_r_imm32(R_AX, 1);
  emit_lock_xchg_mem_reg(R_DI, 0, R_AX);
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_E, wl_spin);
  emit_pause(); emit_jmp_label(wl_retry);
  asm_bind_code(wl_spin);
  emit_mov_r_mem(R_CX, R_DI, 8);
  emit_test_rr(R_CX, R_CX);
  emit_jcc_label(CC_NE, wl_rel);
  emit_mov_r_mem(R_CX, R_DI, 16);
  emit_test_rr(R_CX, R_CX);
  emit_jcc_label(CC_NE, wl_rel);
  emit_mov_mem_imm32(R_DI, 16, 1);
  emit_mov_mem_imm32(R_DI, 0, 0);
  asm_bind_code(wl_got);
  emit_mov_r_imm32(R_AX, 1); emit_ret();
  asm_bind_code(wl_rel);
  emit_mov_mem_imm32(R_DI, 0, 0);
  emit_pause(); emit_jmp_label(wl_retry);

  l = prim_define("crips_rwlock_write_unlock"); asm_bind_code(l);
  emit_mov_mem_imm32(R_DI, 16, 0);
  emit_mov_r_imm32(R_AX, 1); emit_ret();

  /* atomics */
  l = prim_define("crips_atomic_new"); asm_bind_code(l);
  emit_push(R_12); emit_mov_rr(R_12, R_DI);
  emit_mov_r_imm32(R_DI, 8); emit_call_label(RT.alloc);
  emit_mov_mem_r(R_AX, 0, R_12);
  emit_pop(R_12); emit_ret();

  l = prim_define("crips_atomic_load"); asm_bind_code(l);
  emit_mov_r_mem(R_AX, R_DI, 0); emit_ret();

  l = prim_define("crips_atomic_store"); asm_bind_code(l);
  emit_mov_mem_r(R_DI, 0, R_SI);
  emit_mov_r_imm32(R_AX, 1); emit_ret();

  l = prim_define("crips_atomic_add"); asm_bind_code(l);
  emit_mov_rr(R_AX, R_SI);
  emit_lock_xadd_mem_reg(R_DI, 0, R_AX);
  emit_ret();

  l = prim_define("crips_atomic_cas"); asm_bind_code(l);
  emit_mov_rr(R_AX, R_SI);
  emit_lock_cmpxchg_mem_reg(R_DI, 0, R_DX);
  emit_setcc_al(CC_E);
  emit_movzx_eax_al();
  emit_ret();

  l = prim_define("crips_atomic_load_ex"); asm_bind_code(l);
  emit_mov_r_mem(R_AX, R_DI, 0); emit_ret();

  l = prim_define("crips_atomic_store_ex"); asm_bind_code(l);
  emit_mov_mem_r(R_DI, 0, R_SI);
  emit_mov_r_imm32(R_AX, 1); emit_ret();

  l = prim_define("crips_atomic_add_ex"); asm_bind_code(l);
  emit_mov_rr(R_AX, R_SI);
  emit_lock_xadd_mem_reg(R_DI, 0, R_AX);
  emit_ret();

  l = prim_define("crips_atomic_cas_ex"); asm_bind_code(l);
  emit_mov_rr(R_AX, R_SI);
  emit_lock_cmpxchg_mem_reg(R_DI, 0, R_DX);
  emit_setcc_al(CC_E);
  emit_movzx_eax_al();
  emit_ret();

  l = prim_define("crips_atomic_exchange_ex"); asm_bind_code(l);
  emit_lock_xchg_mem_reg(R_DI, 0, R_SI);
  emit_mov_rr(R_AX, R_SI);
  emit_ret();

  l = prim_define("crips_atomic_fence"); asm_bind_code(l);
  emit_mfence();
  emit_mov_r_imm32(R_AX, 1); emit_ret();

  /* cond var: 8-byte sequence word */
  l = prim_define("crips_cond_new"); asm_bind_code(l);
  emit_push(R_12); emit_mov_r_imm32(R_DI, 8); emit_call_label(RT.alloc);
  emit_mov_mem_imm32(R_AX, 0, 0);
  emit_pop(R_12); emit_ret();

  l = prim_define("crips_cond_wait"); asm_bind_code(l);
  emit_push(R_12); emit_push(R_13);
  emit_mov_rr(R_12, R_DI); emit_mov_rr(R_13, R_SI);
  emit_mov_mem_imm32(R_13, 0, 0); /* unlock mutex */
  emit_mov_r_mem(R_DX, R_12, 0);
  emit_mov_r_imm32(R_AX, 202);
  emit_mov_rr(R_DI, R_12);
  emit_xor_rr(R_SI, R_SI);
  emit_xor_rr(R_8, R_8);
  emit_xor_rr(R_10, R_10);
  emit_syscall();
  int cw_lock = asm_new_label(), cw_spin = asm_new_label();
  asm_bind_code(cw_lock);
  emit_mov_r_imm32(R_AX, 1);
  emit_lock_xchg_mem_reg(R_13, 0, R_AX);
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_E, cw_spin);
  emit_pause(); emit_jmp_label(cw_lock);
  asm_bind_code(cw_spin);
  emit_mov_r_imm32(R_AX, 1);
  emit_pop(R_13); emit_pop(R_12); emit_ret();

  l = prim_define("crips_cond_wait_timeout"); asm_bind_code(l);
  int cwt_lock = asm_new_label(), cwt_spin = asm_new_label(), cwt_notto = asm_new_label();
  emit_push(R_12); emit_push(R_13); emit_push(R_14); emit_push(R_15);
  emit_mov_rr(R_12, R_DI); emit_mov_rr(R_13, R_SI); emit_mov_rr(R_14, R_DX);
  emit_mov_mem_imm32(R_13, 0, 0);
  emit_sub_rsp(16);
  emit_mov_rr(R_AX, R_14);
  emit_xor_rr(R_DX, R_DX);
  emit_mov_r_imm32(R_CX, 1000);
  emit_div_r(R_CX, 0);
  emit_mov_mem_r(R_SP, 0, R_AX); /* tv_sec */
  emit_mov_r_mem(R_AX, R_SP, 0);
  emit_mov_rr(R_AX, R_14);
  emit_val: ;
  emit_mov_rr(R_AX, R_14);
  emit_xor_rr(R_DX, R_DX);
  emit_mov_r_imm32(R_CX, 1000);
  emit_div_r(R_CX, 0);
  emit_mov_rr(R_AX, R_DX);
  emit_mov_r_imm32(R_CX, 1000000);
  emit_imul_rr(R_AX, R_CX);
  emit_mov_mem_r(R_SP, 8, R_AX);
  emit_mov_r_imm32(R_15, 1);
  emit_mov_r_imm32(R_AX, 202);
  emit_mov_rr(R_DI, R_12);
  emit_xor_rr(R_SI, R_SI);
  emit_mov_r_mem(R_DX, R_12, 0);
  emit_mov_rr(R_10, R_SP);
  emit_xor_rr(R_8, R_8);
  emit_syscall();
  emit_cmp_imm(R_AX, -110);
  emit_jcc_label(CC_NE, cwt_notto);
  emit_xor_rr(R_15, R_15);
  asm_bind_code(cwt_notto);
  emit_add_rsp(16);
  asm_bind_code(cwt_lock);
  emit_mov_r_imm32(R_AX, 1);
  emit_lock_xchg_mem_reg(R_13, 0, R_AX);
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_E, cwt_spin);
  emit_pause(); emit_jmp_label(cwt_lock);
  asm_bind_code(cwt_spin);
  emit_mov_rr(R_AX, R_15);
  emit_pop(R_15); emit_pop(R_14); emit_pop(R_13); emit_pop(R_12); emit_ret();

  l = prim_define("crips_cond_notify"); asm_bind_code(l);
  emit_mov_r_imm32(R_AX, 1);
  emit_lock_xadd_mem_reg(R_DI, 0, R_AX);
  emit_mov_r_imm32(R_AX, 202);
  emit_xor_rr(R_SI, R_SI);
  emit_mov_r_imm32(R_SI, 1);
  emit_mov_r_imm32(R_DX, 1);
  emit_xor_rr(R_10, R_10);
  emit_xor_rr(R_8, R_8);
  emit_syscall();
  emit_mov_r_imm32(R_AX, 1); emit_ret();

  l = prim_define("crips_cond_notify_all"); asm_bind_code(l);
  emit_mov_r_imm32(R_AX, 1);
  emit_lock_xadd_mem_reg(R_DI, 0, R_AX);
  emit_mov_r_imm32(R_AX, 202);
  emit_xor_rr(R_SI, R_SI);
  emit_mov_r_imm32(R_SI, 1);
  emit_mov_r_imm32(R_DX, 0x7fffffff);
  emit_xor_rr(R_10, R_10);
  emit_xor_rr(R_8, R_8);
  emit_syscall();
  emit_mov_r_imm32(R_AX, 1); emit_ret();

  /* barrier: [count, arrived, generation] */
  l = prim_define("crips_barrier_new"); asm_bind_code(l);
  emit_push(R_12); emit_mov_rr(R_12, R_DI);
  emit_mov_r_imm32(R_DI, 24); emit_call_label(RT.alloc);
  emit_mov_mem_r(R_AX, 0, R_12);
  emit_mov_mem_imm32(R_AX, 8, 0);
  emit_mov_mem_imm32(R_AX, 16, 0);
  emit_pop(R_12); emit_ret();

  l = prim_define("crips_barrier_wait"); asm_bind_code(l);
  int bw_waitloop = asm_new_label(), bw_waitgen = asm_new_label(), bw_done = asm_new_label(), bw_ok = asm_new_label();
  emit_push(R_12); emit_push(R_13);
  emit_mov_rr(R_12, R_DI);
  emit_mov_r_mem(R_13, R_12, 16); /* generation */
  emit_mov_r_imm32(R_AX, 1);
  emit_lock_xadd_mem_reg(R_12, 8, R_AX);
  emit_add_imm(R_AX, 1);
  emit_mov_r_mem(R_CX, R_12, 0);
  emit_cmp_rr(R_AX, R_CX);
  emit_jcc_label(CC_L, bw_waitgen);
  emit_mov_mem_imm32(R_12, 8, 0);
  emit_mov_r_imm32(R_AX, 1);
  emit_lock_xadd_mem_reg(R_12, 16, R_AX);
  emit_mov_r_imm32(R_AX, 202);
  emit_lea(R_DI, R_12, 16);
  emit_mov_r_imm32(R_SI, 1);
  emit_mov_r_imm32(R_DX, 0x7fffffff);
  emit_xor_rr(R_10, R_10);
  emit_xor_rr(R_8, R_8);
  emit_syscall();
  emit_jmp_label(bw_ok);
  asm_bind_code(bw_waitgen);
  asm_bind_code(bw_waitloop);
  emit_mov_r_mem(R_AX, R_12, 16);
  emit_cmp_rr(R_AX, R_13);
  emit_jcc_label(CC_NE, bw_ok);
  emit_pause(); emit_jmp_label(bw_waitloop);
  asm_bind_code(bw_ok);
  emit_mov_r_imm32(R_AX, 1);
  emit_pop(R_13); emit_pop(R_12); emit_ret();
  asm_bind_code(bw_done);

  /* channels: [lock, count/futex, list, head] */
  int ch_new = prim_define("crips_chan_int_new");
  prim_alias("crips_chan_text_new", ch_new);
  asm_bind_code(ch_new);
  emit_push(R_12); emit_mov_r_imm32(R_DI, 48); emit_call_label(RT.alloc);
  emit_mov_rr(R_12, R_AX);
  emit_mov_mem_imm32(R_12, 0, 0);
  emit_mov_mem_imm32(R_12, 8, 0);
  emit_mov_mem_imm32(R_12, 16, 0);
  emit_mov_mem_imm32(R_12, 24, 0);
  emit_call_label(RT.list_new);
  emit_mov_mem_r(R_12, 16, R_AX);
  emit_mov_rr(R_AX, R_12);
  emit_pop(R_12); emit_ret();

  int ch_send = prim_define("crips_chan_int_send");
  prim_alias("crips_chan_text_send", ch_send);
  asm_bind_code(ch_send);
  int cs_lock = asm_new_label(), cs_locked = asm_new_label();
  emit_push(R_12); emit_push(R_13);
  emit_mov_rr(R_12, R_DI); emit_mov_rr(R_13, R_SI);
  asm_bind_code(cs_lock);
  emit_mov_r_imm32(R_AX, 1);
  emit_lock_xchg_mem_reg(R_12, 0, R_AX);
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_E, cs_locked);
  emit_pause(); emit_jmp_label(cs_lock);
  asm_bind_code(cs_locked);
  emit_mov_r_mem(R_DI, R_12, 16);
  emit_mov_rr(R_SI, R_13);
  emit_call_label(RT.list_push);
  emit_mov_r_imm32(R_AX, 1);
  emit_lock_xadd_mem_reg(R_12, 8, R_AX);
  emit_mov_mem_imm32(R_12, 0, 0);
  emit_mov_r_imm32(R_AX, 202);
  emit_lea(R_DI, R_12, 8);
  emit_mov_r_imm32(R_SI, 1);
  emit_mov_r_imm32(R_DX, 1);
  emit_xor_rr(R_10, R_10);
  emit_xor_rr(R_8, R_8);
  emit_syscall();
  emit_mov_r_imm32(R_AX, 1);
  emit_pop(R_13); emit_pop(R_12); emit_ret();

  int ch_recv = prim_define("crips_chan_int_recv");
  prim_alias("crips_chan_text_recv", ch_recv);
  asm_bind_code(ch_recv);
  int cr_loop = asm_new_label(), cr_lock = asm_new_label(), cr_locked = asm_new_label();
  int cr_have = asm_new_label();
  emit_push(R_12); emit_push(R_13);
  emit_mov_rr(R_12, R_DI);
  asm_bind_code(cr_loop);
  asm_bind_code(cr_lock);
  emit_mov_r_imm32(R_AX, 1);
  emit_lock_xchg_mem_reg(R_12, 0, R_AX);
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_E, cr_locked);
  emit_pause(); emit_jmp_label(cr_lock);
  asm_bind_code(cr_locked);
  emit_mov_r_mem(R_13, R_12, 16);
  emit_mov_r_mem(R_AX, R_13, 0);
  emit_mov_r_mem(R_CX, R_12, 24);
  emit_cmp_rr(R_CX, R_AX);
  emit_jcc_label(CC_L, cr_have);
  emit_mov_mem_imm32(R_12, 0, 0);
  emit_mov_r_imm32(R_AX, 202);
  emit_lea(R_DI, R_12, 8);
  emit_xor_rr(R_SI, R_SI);
  emit_xor_rr(R_DX, R_DX);
  emit_xor_rr(R_10, R_10);
  emit_xor_rr(R_8, R_8);
  emit_syscall();
  emit_jmp_label(cr_loop);
  asm_bind_code(cr_have);
  emit_mov_rr(R_DI, R_13);
  emit_mov_rr(R_SI, R_CX);
  emit_call_label(RT.list_at);
  emit_mov_rr(R_13, R_AX);
  emit_mov_r_mem(R_CX, R_12, 24);
  emit_add_imm(R_CX, 1);
  emit_mov_mem_r(R_12, 24, R_CX);
  emit_mov_r_imm32(R_AX, 1);
  emit_neg_r(R_AX);
  emit_lock_xadd_mem_reg(R_12, 8, R_AX);
  emit_mov_mem_imm32(R_12, 0, 0);
  emit_mov_rr(R_AX, R_13);
  emit_pop(R_13); emit_pop(R_12); emit_ret();
}

/* net_parse_ipv4(rdi=bytes, rsi=len, rdx=dest 4 bytes) -> rax 1/0 */
static int emit_ipv4_parser_helper(void) {
  int p4 = asm_new_label();
  int p4_oct = asm_new_label(), p4_digits = asm_new_label(), p4_digits_done = asm_new_label();
  int p4_dot = asm_new_label(), p4_ok = asm_new_label(), p4_fail = asm_new_label();
  int p4_done = asm_new_label();
  asm_bind_code(p4);
  emit_xor_rr(R_8, R_8);   /* index */
  emit_xor_rr(R_9, R_9);   /* octet */
  asm_bind_code(p4_oct);
  emit_xor_rr(R_10, R_10); /* value */
  emit_xor_rr(R_11, R_11); /* digit count */
  asm_bind_code(p4_digits);
  emit_cmp_rr(R_8, R_SI);
  emit_jcc_label(CC_GE, p4_digits_done);
  emit_mov_rr(R_AX, R_DI);
  emit_add_rr(R_AX, R_8);
  emit_movzx_r8(R_CX, R_AX, 0);
  emit_cmp_imm(R_CX, '0');
  emit_jcc_label(CC_L, p4_digits_done);
  emit_cmp_imm(R_CX, '9');
  emit_jcc_label(CC_G, p4_digits_done);
  emit_sub_imm(R_CX, '0');
  emit_mov_r_imm32(R_AX, 10);
  emit_imul_rr(R_10, R_AX);
  emit_add_rr(R_10, R_CX);
  emit_add_imm(R_11, 1);
  emit_cmp_imm(R_11, 3);
  emit_jcc_label(CC_G, p4_fail);
  emit_add_imm(R_8, 1);
  emit_jmp_label(p4_digits);
  asm_bind_code(p4_digits_done);
  emit_test_rr(R_11, R_11);
  emit_jcc_label(CC_E, p4_fail);
  emit_cmp_imm(R_10, 255);
  emit_jcc_label(CC_G, p4_fail);
  emit_mov_rr(R_AX, R_DX);
  emit_add_rr(R_AX, R_9);
  emit_mov_mem8_r(R_AX, 0, R_10);
  emit_cmp_imm(R_9, 3);
  emit_jcc_label(CC_NE, p4_dot);
  emit_cmp_rr(R_8, R_SI);
  emit_jcc_label(CC_NE, p4_fail);
  emit_jmp_label(p4_ok);
  asm_bind_code(p4_dot);
  emit_cmp_rr(R_8, R_SI);
  emit_jcc_label(CC_GE, p4_fail);
  emit_mov_rr(R_AX, R_DI);
  emit_add_rr(R_AX, R_8);
  emit_movzx_r8(R_CX, R_AX, 0);
  emit_cmp_imm(R_CX, '.');
  emit_jcc_label(CC_NE, p4_fail);
  emit_add_imm(R_8, 1);
  emit_add_imm(R_9, 1);
  emit_jmp_label(p4_oct);
  asm_bind_code(p4_ok);
  emit_mov_r_imm32(R_AX, 1);
  emit_jmp_label(p4_done);
  asm_bind_code(p4_fail);
  emit_xor_rr(R_AX, R_AX);
  asm_bind_code(p4_done);
  emit_ret();
  return p4;
}

/* parse_host(rdi=Text host, rsi=24-byte hostinfo) -> rax 1/0
 * hostinfo layout: +0 family (AF_INET=2/AF_INET6=10 as dword),
 * +4 16-byte network-order address (IPv4 occupies bytes +16..+19).
 * Accepts localhost, dotted IPv4, IPv6 literals, and bracketed IPv6/IPv4. */
static int emit_host_parser_helper(void) {
  int ipv4 = emit_ipv4_parser_helper();
  int h = asm_new_label();
  int lbl_localhost = intern_text_label("localhost", 9);
  asm_bind_code(h);
  emit_push(R_BX); emit_push(R_12); emit_push(R_13); emit_push(R_14); emit_push(R_15);
  emit_sub_rsp(64);
  emit_mov_rr(R_12, R_DI);
  emit_mov_r_mem(R_13, R_12, 0);
  emit_lea(R_14, R_12, 8);
  emit_mov_rr(R_15, R_SI);
  emit_xor_rr(R_AX, R_AX);
  emit_mov_mem_r(R_15, 0, R_AX);
  emit_mov_mem_r(R_15, 8, R_AX);
  emit_mov_mem_r(R_15, 16, R_AX);
  int hp_fail = asm_new_label(), hp_done = asm_new_label();
  int hp_no_bracket = asm_new_label();
  emit_test_rr(R_13, R_13);
  emit_jcc_label(CC_LE, hp_fail);
  emit_movzx_r8(R_AX, R_14, 0);
  emit_cmp_imm(R_AX, '[');
  emit_jcc_label(CC_NE, hp_no_bracket);
  emit_mov_rr(R_AX, R_14);
  emit_add_rr(R_AX, R_13);
  emit_sub_imm(R_AX, 1);
  emit_movzx_r8(R_CX, R_AX, 0);
  emit_cmp_imm(R_CX, ']');
  emit_jcc_label(CC_NE, hp_fail);
  emit_add_imm(R_14, 1);
  emit_sub_imm(R_13, 2);
  emit_cmp_imm(R_13, 0);
  emit_jcc_label(CC_LE, hp_fail);
  asm_bind_code(hp_no_bracket);
  /* localhost fast path */
  int hp_not_local = asm_new_label(), hp_lh_loop = asm_new_label(), hp_lh_done = asm_new_label();
  emit_cmp_imm(R_13, 9);
  emit_jcc_label(CC_NE, hp_not_local);
  emit_mov_r_label(R_8, lbl_localhost, 0);
  emit_add_imm(R_8, 8);
  emit_xor_rr(R_9, R_9);
  asm_bind_code(hp_lh_loop);
  emit_cmp_imm(R_9, 9);
  emit_jcc_label(CC_GE, hp_lh_done);
  emit_mov_rr(R_AX, R_14); emit_add_rr(R_AX, R_9); emit_movzx_r8(R_CX, R_AX, 0);
  emit_mov_rr(R_AX, R_8); emit_add_rr(R_AX, R_9); emit_movzx_r8(R_DX, R_AX, 0);
  emit_cmp_rr(R_CX, R_DX);
  emit_jcc_label(CC_NE, hp_not_local);
  emit_add_imm(R_9, 1);
  emit_jmp_label(hp_lh_loop);
  asm_bind_code(hp_lh_done);
  emit_mov_mem_imm32(R_15, 0, 2);
  emit_mov_mem_imm8(R_15, 16, 127);
  emit_mov_mem_imm8(R_15, 17, 0);
  emit_mov_mem_imm8(R_15, 18, 0);
  emit_mov_mem_imm8(R_15, 19, 1);
  emit_mov_r_imm32(R_AX, 1);
  emit_jmp_label(hp_done);
  asm_bind_code(hp_not_local);
  /* colon present selects IPv6 parser */
  emit_xor_rr(R_9, R_9);
  int hp_scan = asm_new_label(), hp_ipv4 = asm_new_label(), hp_ipv6 = asm_new_label();
  asm_bind_code(hp_scan);
  emit_cmp_rr(R_9, R_13);
  emit_jcc_label(CC_GE, hp_ipv4);
  emit_mov_rr(R_AX, R_14); emit_add_rr(R_AX, R_9); emit_movzx_r8(R_CX, R_AX, 0);
  emit_cmp_imm(R_CX, ':');
  emit_jcc_label(CC_E, hp_ipv6);
  emit_add_imm(R_9, 1);
  emit_jmp_label(hp_scan);
  asm_bind_code(hp_ipv4);
  emit_mov_rr(R_DI, R_14);
  emit_mov_rr(R_SI, R_13);
  emit_lea(R_DX, R_15, 16);
  emit_call_label(ipv4);
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_E, hp_fail);
  emit_mov_mem_imm32(R_15, 0, 2);
  emit_mov_r_imm32(R_AX, 1);
  emit_jmp_label(hp_done);
  /* IPv6 parser */
  asm_bind_code(hp_ipv6);
  emit_xor_rr(R_12, R_12); /* index */
  emit_xor_rr(R_BX, R_BX); /* address byte position */
  emit_xor_rr(R_AX, R_AX);
  emit_mov_mem_r(R_SP, 0, R_AX); /* seen :: */
  emit_mov_mem_r(R_SP, 8, R_AX); /* compress position */
  int ipv6_loop = asm_new_label(), ipv6_finish = asm_new_label();
  emit_cmp_rr(R_12, R_13);
  emit_jcc_label(CC_GE, hp_fail);
  emit_movzx_r8(R_AX, R_14, 0);
  emit_cmp_imm(R_AX, ':');
  int ipv6_init_done = asm_new_label();
  emit_jcc_label(CC_NE, ipv6_init_done);
  emit_mov_rr(R_AX, R_12); emit_add_imm(R_AX, 1);
  emit_cmp_rr(R_AX, R_13);
  emit_jcc_label(CC_GE, hp_fail);
  emit_mov_rr(R_CX, R_14); emit_add_rr(R_CX, R_AX); emit_movzx_r8(R_CX, R_CX, 0);
  emit_cmp_imm(R_CX, ':');
  emit_jcc_label(CC_NE, hp_fail);
  emit_mov_r_imm32(R_AX, 1);
  emit_mov_mem_r(R_SP, 0, R_AX);
  emit_xor_rr(R_AX, R_AX);
  emit_mov_mem_r(R_SP, 8, R_AX);
  emit_add_imm(R_12, 2);
  emit_cmp_rr(R_12, R_13);
  emit_jcc_label(CC_GE, ipv6_finish);
  asm_bind_code(ipv6_init_done);
  asm_bind_code(ipv6_loop);
  emit_cmp_rr(R_12, R_13);
  emit_jcc_label(CC_GE, ipv6_finish);
  emit_mov_mem_r(R_SP, 24, R_12); /* scan cursor / token end */
  emit_xor_rr(R_AX, R_AX);
  emit_mov_mem_r(R_SP, 32, R_AX); /* has dot */
  int ipv6_scan = asm_new_label(), ipv6_scan_done = asm_new_label(), ipv6_scan_nodot = asm_new_label();
  asm_bind_code(ipv6_scan);
  emit_mov_r_mem(R_AX, R_SP, 24);
  emit_cmp_rr(R_AX, R_13);
  emit_jcc_label(CC_GE, ipv6_scan_done);
  emit_mov_rr(R_CX, R_14); emit_add_rr(R_CX, R_AX);
  emit_movzx_r8(R_DX, R_CX, 0);
  emit_cmp_imm(R_DX, ':');
  emit_jcc_label(CC_E, ipv6_scan_done);
  emit_cmp_imm(R_DX, '.');
  emit_jcc_label(CC_NE, ipv6_scan_nodot);
  emit_mov_r_imm32(R_CX, 1);
  emit_mov_mem_r(R_SP, 32, R_CX);
  asm_bind_code(ipv6_scan_nodot);
  emit_add_imm(R_AX, 1);
  emit_mov_mem_r(R_SP, 24, R_AX);
  emit_jmp_label(ipv6_scan);
  asm_bind_code(ipv6_scan_done);
  emit_mov_r_mem(R_AX, R_SP, 24);
  emit_cmp_rr(R_AX, R_12);
  emit_jcc_label(CC_E, hp_fail);
  emit_mov_r_mem(R_AX, R_SP, 32);
  emit_test_rr(R_AX, R_AX);
  int ipv6_ipv4_tail = asm_new_label();
  emit_jcc_label(CC_NE, ipv6_ipv4_tail);
  /* hex group: r9=value r10=digits r8=j */
  emit_xor_rr(R_9, R_9);
  emit_xor_rr(R_10, R_10);
  emit_mov_rr(R_8, R_12);
  int hex_loop = asm_new_label(), hex_done = asm_new_label(), hex_ok = asm_new_label();
  int hex_upper = asm_new_label(), hex_lower = asm_new_label();
  asm_bind_code(hex_loop);
  emit_mov_r_mem(R_AX, R_SP, 24);
  emit_cmp_rr(R_8, R_AX);
  emit_jcc_label(CC_GE, hex_done);
  emit_mov_rr(R_CX, R_14); emit_add_rr(R_CX, R_8);
  emit_movzx_r8(R_CX, R_CX, 0);
  emit_cmp_imm(R_CX, '0'); emit_jcc_label(CC_L, hex_upper);
  emit_cmp_imm(R_CX, '9'); emit_jcc_label(CC_G, hex_upper);
  emit_sub_imm(R_CX, '0');
  emit_jmp_label(hex_ok);
  asm_bind_code(hex_upper);
  emit_cmp_imm(R_CX, 'A'); emit_jcc_label(CC_L, hex_lower);
  emit_cmp_imm(R_CX, 'F'); emit_jcc_label(CC_G, hex_lower);
  emit_sub_imm(R_CX, 'A' - 10);
  emit_jmp_label(hex_ok);
  asm_bind_code(hex_lower);
  emit_cmp_imm(R_CX, 'a'); emit_jcc_label(CC_L, hp_fail);
  emit_cmp_imm(R_CX, 'f'); emit_jcc_label(CC_G, hp_fail);
  emit_sub_imm(R_CX, 'a' - 10);
  asm_bind_code(hex_ok);
  emit_shl_imm(R_9, 4);
  emit_or_rr(R_9, R_CX);
  emit_add_imm(R_10, 1);
  emit_cmp_imm(R_10, 4);
  emit_jcc_label(CC_G, hp_fail);
  emit_add_imm(R_8, 1);
  emit_jmp_label(hex_loop);
  asm_bind_code(hex_done);
  emit_mov_rr(R_AX, R_BX); emit_add_imm(R_AX, 2);
  emit_cmp_imm(R_AX, 16);
  emit_jcc_label(CC_G, hp_fail);
  emit_lea(R_CX, R_15, 4); emit_add_rr(R_CX, R_BX);
  emit_mov_rr(R_AX, R_9); emit_shr_imm(R_AX, 8);
  emit_mov_mem8_r(R_CX, 0, R_AX);
  emit_mov_mem8_r(R_CX, 1, R_9);
  emit_add_imm(R_BX, 2);
  emit_mov_r_mem(R_12, R_SP, 24);
  emit_cmp_rr(R_12, R_13);
  emit_jcc_label(CC_GE, ipv6_finish);
  emit_add_imm(R_12, 1);
  emit_cmp_rr(R_12, R_13);
  emit_jcc_label(CC_GE, hp_fail);
  emit_mov_rr(R_CX, R_14); emit_add_rr(R_CX, R_12);
  emit_movzx_r8(R_AX, R_CX, 0);
  emit_cmp_imm(R_AX, ':');
  int ipv6_marker = asm_new_label();
  emit_jcc_label(CC_E, ipv6_marker);
  emit_jmp_label(ipv6_loop);
  asm_bind_code(ipv6_marker);
  emit_mov_r_mem(R_AX, R_SP, 0);
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_NE, hp_fail);
  emit_mov_r_imm32(R_AX, 1);
  emit_mov_mem_r(R_SP, 0, R_AX);
  emit_mov_mem_r(R_SP, 8, R_BX);
  emit_add_imm(R_12, 1);
  emit_cmp_rr(R_12, R_13);
  emit_jcc_label(CC_GE, ipv6_finish);
  emit_jmp_label(ipv6_loop);
  /* embedded IPv4 tail must consume the rest of the literal */
  asm_bind_code(ipv6_ipv4_tail);
  emit_mov_r_mem(R_AX, R_SP, 24);
  emit_cmp_rr(R_AX, R_13);
  emit_jcc_label(CC_NE, hp_fail);
  emit_mov_rr(R_AX, R_BX); emit_add_imm(R_AX, 4);
  emit_cmp_imm(R_AX, 16);
  emit_jcc_label(CC_G, hp_fail);
  emit_mov_rr(R_DI, R_14); emit_add_rr(R_DI, R_12);
  emit_mov_rr(R_SI, R_13); emit_sub_rr(R_SI, R_12);
  emit_lea(R_DX, R_15, 4); emit_add_rr(R_DX, R_BX);
  emit_call_label(ipv4);
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_E, hp_fail);
  emit_add_imm(R_BX, 4);
  emit_mov_rr(R_12, R_13);
  emit_jmp_label(ipv6_finish);
  asm_bind_code(ipv6_finish);
  emit_mov_r_mem(R_AX, R_SP, 0);
  emit_test_rr(R_AX, R_AX);
  int ipv6_compress = asm_new_label(), ipv6_ok = asm_new_label();
  emit_jcc_label(CC_NE, ipv6_compress);
  emit_cmp_imm(R_BX, 16);
  emit_jcc_label(CC_NE, hp_fail);
  emit_jmp_label(ipv6_ok);
  asm_bind_code(ipv6_compress);
  emit_cmp_imm(R_BX, 16);
  emit_jcc_label(CC_GE, hp_fail);
  emit_mov_r_mem(R_9, R_SP, 8); /* compress_pos */
  emit_mov_rr(R_10, R_BX); emit_sub_rr(R_10, R_9); /* suffix_len */
  emit_mov_r_imm32(R_11, 16); emit_sub_rr(R_11, R_10); /* dest */
  emit_mov_rr(R_CX, R_BX);
  emit_mov_r_imm32(R_8, 16); emit_sub_rr(R_8, R_BX);
  int ipv6_move_loop = asm_new_label(), ipv6_move_done = asm_new_label();
  asm_bind_code(ipv6_move_loop);
  emit_cmp_rr(R_CX, R_9);
  emit_jcc_label(CC_LE, ipv6_move_done);
  emit_sub_imm(R_CX, 1);
  emit_lea(R_AX, R_15, 4); emit_add_rr(R_AX, R_CX);
  emit_movzx_r8(R_DX, R_AX, 0);
  emit_lea(R_AX, R_15, 4); emit_add_rr(R_AX, R_CX); emit_add_rr(R_AX, R_8);
  emit_mov_mem8_r(R_AX, 0, R_DX);
  emit_jmp_label(ipv6_move_loop);
  asm_bind_code(ipv6_move_done);
  emit_mov_rr(R_CX, R_9);
  int ipv6_zero_loop = asm_new_label(), ipv6_zero_done = asm_new_label();
  asm_bind_code(ipv6_zero_loop);
  emit_cmp_rr(R_CX, R_11);
  emit_jcc_label(CC_GE, ipv6_zero_done);
  emit_lea(R_AX, R_15, 4); emit_add_rr(R_AX, R_CX);
  emit_mov_mem_imm8(R_AX, 0, 0);
  emit_add_imm(R_CX, 1);
  emit_jmp_label(ipv6_zero_loop);
  asm_bind_code(ipv6_zero_done);
  asm_bind_code(ipv6_ok);
  emit_mov_mem_imm32(R_15, 0, 10);
  emit_mov_r_imm32(R_AX, 1);
  emit_jmp_label(hp_done);
  asm_bind_code(hp_fail);
  emit_xor_rr(R_AX, R_AX);
  asm_bind_code(hp_done);
  emit_add_rsp(64);
  emit_pop(R_15); emit_pop(R_14); emit_pop(R_13); emit_pop(R_12); emit_pop(R_BX);
  emit_ret();
  return h;
}

static int g_prim_tcp_connect, g_prim_tcp_listen, g_prim_tcp_accept, g_prim_tcp_send,
           g_prim_tcp_recv, g_prim_tcp_close, g_prim_udp_bind, g_prim_udp_sendto,
           g_prim_udp_recvfrom, g_prim_parse_host, g_prim_fill_sockaddr, g_prim_fd_family;

static void emit_prim_net(int parse_host) {
  int tcp_connect = asm_new_label();
  int tcp_listen = asm_new_label();
  int tcp_accept = asm_new_label();
  int tcp_local_port = asm_new_label();
  int tcp_send = asm_new_label();
  int tcp_recv = asm_new_label();
  int tcp_close = asm_new_label();
  int udp_bind = asm_new_label();
  int udp_sendto = asm_new_label();
  int udp_recvfrom = asm_new_label();
  g_prim_tcp_connect = tcp_connect;
  g_prim_tcp_listen = tcp_listen;
  g_prim_tcp_accept = tcp_accept;
  g_prim_tcp_send = tcp_send;
  g_prim_tcp_recv = tcp_recv;
  g_prim_tcp_close = tcp_close;
  g_prim_udp_bind = udp_bind;
  g_prim_udp_sendto = udp_sendto;
  g_prim_udp_recvfrom = udp_recvfrom;
  g_prim_parse_host = parse_host;

  /* net_fill_sockaddr(rdi=hostinfo, rsi=port, rdx=out32, rcx=socket family)
   * -> addrlen (16 or 28) or 0 on family mismatch. IPv4 on a dual-stack
   * IPv6 socket is encoded as an IPv4-mapped sockaddr_in6. */
  int fill_sockaddr = asm_new_label();
  g_prim_fill_sockaddr = fill_sockaddr;
  asm_bind_code(fill_sockaddr);
  int fs_in6 = asm_new_label(), fs_in6_mapped = asm_new_label(), fs_in6_v6 = asm_new_label();
  int fs_in4 = asm_new_label(), fs_fail = asm_new_label(), fs_done = asm_new_label();
  emit_push(R_BX); emit_push(R_12); emit_push(R_13); emit_push(R_14); emit_push(R_15);
  emit_mov_rr(R_12, R_DI);
  emit_mov_rr(R_13, R_SI);
  emit_mov_rr(R_14, R_DX);
  emit_mov_rr(R_15, R_CX);
  emit_xor_rr(R_AX, R_AX);
  emit_mov_mem_r(R_14, 0, R_AX);
  emit_mov_mem_r(R_14, 8, R_AX);
  emit_mov_mem_r(R_14, 16, R_AX);
  emit_mov_mem_r(R_14, 24, R_AX);
  emit_mov_rr(R_AX, R_13); emit_shr_imm(R_AX, 8); emit_and_imm(R_AX, 0xff);
  emit_mov_mem8_r(R_14, 2, R_AX);
  emit_mov_rr(R_AX, R_13); emit_and_imm(R_AX, 0xff);
  emit_mov_mem8_r(R_14, 3, R_AX);
  emit_cmp_imm(R_15, 10);
  emit_jcc_label(CC_E, fs_in6);
  emit_cmp_imm(R_15, 2);
  emit_jcc_label(CC_E, fs_in4);
  emit_jmp_label(fs_fail);
  asm_bind_code(fs_in6);
  emit_mov_r_imm32(R_AX, 10);
  emit_mov_mem16_r(R_14, 0, R_AX);
  emit_mov_r_mem(R_AX, R_12, 0);
  emit_cmp_imm(R_AX, 2);
  emit_jcc_label(CC_E, fs_in6_mapped);
  emit_cmp_imm(R_AX, 10);
  emit_jcc_label(CC_E, fs_in6_v6);
  emit_jmp_label(fs_fail);
  asm_bind_code(fs_in6_mapped);
  emit_mov_r_imm32(R_AX, 0xff);
  emit_mov_mem8_r(R_14, 18, R_AX);
  emit_mov_mem8_r(R_14, 19, R_AX);
  emit_movzx_r8(R_AX, R_12, 16); emit_mov_mem8_r(R_14, 20, R_AX);
  emit_movzx_r8(R_AX, R_12, 17); emit_mov_mem8_r(R_14, 21, R_AX);
  emit_movzx_r8(R_AX, R_12, 18); emit_mov_mem8_r(R_14, 22, R_AX);
  emit_movzx_r8(R_AX, R_12, 19); emit_mov_mem8_r(R_14, 23, R_AX);
  emit_mov_r_imm32(R_AX, 28);
  emit_jmp_label(fs_done);
  asm_bind_code(fs_in6_v6);
  emit_mov_r_mem(R_AX, R_12, 4); emit_mov_mem_r(R_14, 8, R_AX);
  emit_mov_r_mem(R_AX, R_12, 12); emit_mov_mem_r(R_14, 16, R_AX);
  emit_mov_r_imm32(R_AX, 28);
  emit_jmp_label(fs_done);
  asm_bind_code(fs_in4);
  emit_mov_r_imm32(R_AX, 2);
  emit_mov_mem16_r(R_14, 0, R_AX);
  emit_mov_r_mem(R_AX, R_12, 0);
  emit_cmp_imm(R_AX, 2);
  emit_jcc_label(CC_NE, fs_fail);
  emit_movzx_r8(R_AX, R_12, 16); emit_mov_mem8_r(R_14, 4, R_AX);
  emit_movzx_r8(R_AX, R_12, 17); emit_mov_mem8_r(R_14, 5, R_AX);
  emit_movzx_r8(R_AX, R_12, 18); emit_mov_mem8_r(R_14, 6, R_AX);
  emit_movzx_r8(R_AX, R_12, 19); emit_mov_mem8_r(R_14, 7, R_AX);
  emit_mov_r_imm32(R_AX, 16);
  emit_jmp_label(fs_done);
  asm_bind_code(fs_fail);
  emit_xor_rr(R_AX, R_AX);
  asm_bind_code(fs_done);
  emit_pop(R_15); emit_pop(R_14); emit_pop(R_13); emit_pop(R_12); emit_pop(R_BX);
  emit_ret();

  /* net_fd_family(rdi=fd) -> AF_INET/AF_INET6 or 0 */
  int fd_family = asm_new_label();
  g_prim_fd_family = fd_family;
  asm_bind_code(fd_family);
  int ff_fail = asm_new_label(), ff_done = asm_new_label();
  emit_push(R_BX); emit_sub_rsp(48);
  emit_mov_rr(R_BX, R_DI);
  emit_mov_mem_imm32(R_SP, 32, 28);
  emit_mov_r_imm32(R_AX, 51);
  emit_mov_rr(R_DI, R_BX);
  emit_mov_rr(R_SI, R_SP);
  emit_lea(R_DX, R_SP, 32);
  emit_syscall();
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_L, ff_fail);
  emit_movzx_r16(R_AX, R_SP, 0);
  emit_jmp_label(ff_done);
  asm_bind_code(ff_fail);
  emit_xor_rr(R_AX, R_AX);
  asm_bind_code(ff_done);
  emit_add_rsp(48); emit_pop(R_BX); emit_ret();

  /* net_bind_any(rdi=port, rsi=socktype, rdx=listen flag) -> fd/-1
   * Prefer an IPv6 dual-stack wildcard socket, falling back to IPv4 when
   * IPv6 is unavailable. */
  int bind_any = asm_new_label();
  asm_bind_code(bind_any);
  int ba_try4 = asm_new_label(), ba_abort6 = asm_new_label(), ba_abort4 = asm_new_label();
  int ba_ok = asm_new_label(), ba_fail = asm_new_label(), ba_done = asm_new_label();
  emit_push(R_BX); emit_push(R_12); emit_push(R_13); emit_push(R_14);
  emit_sub_rsp(64);
  emit_mov_rr(R_12, R_DI);
  emit_mov_rr(R_13, R_SI);
  emit_mov_rr(R_14, R_DX);
  emit_mov_r_imm32(R_AX, 41);
  emit_mov_r_imm32(R_DI, 10);
  emit_mov_rr(R_SI, R_13);
  emit_xor_rr(R_DX, R_DX);
  emit_syscall();
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_L, ba_try4);
  emit_mov_rr(R_BX, R_AX);
  emit_xor_rr(R_AX, R_AX);
  emit_mov_mem_r(R_SP, 32, R_AX);
  emit_mov_r_imm32(R_AX, 54);
  emit_mov_rr(R_DI, R_BX);
  emit_mov_r_imm32(R_SI, 41);
  emit_mov_r_imm32(R_DX, 26);
  emit_lea(R_10, R_SP, 32);
  emit_mov_r_imm32(R_8, 4);
  emit_syscall();
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_L, ba_abort6);
  emit_xor_rr(R_AX, R_AX);
  emit_mov_mem_r(R_SP, 0, R_AX);
  emit_mov_mem_r(R_SP, 8, R_AX);
  emit_mov_mem_r(R_SP, 16, R_AX);
  emit_mov_mem_r(R_SP, 24, R_AX);
  emit_mov_r_imm32(R_AX, 10);
  emit_mov_mem16_r(R_SP, 0, R_AX);
  emit_mov_rr(R_AX, R_12); emit_shr_imm(R_AX, 8); emit_and_imm(R_AX, 0xff);
  emit_mov_mem8_r(R_SP, 2, R_AX);
  emit_mov_rr(R_AX, R_12); emit_and_imm(R_AX, 0xff);
  emit_mov_mem8_r(R_SP, 3, R_AX);
  emit_mov_r_imm32(R_AX, 49);
  emit_mov_rr(R_DI, R_BX);
  emit_mov_rr(R_SI, R_SP);
  emit_mov_r_imm32(R_DX, 28);
  emit_syscall();
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_L, ba_abort6);
  emit_test_rr(R_14, R_14);
  emit_jcc_label(CC_E, ba_ok);
  emit_mov_r_imm32(R_AX, 50);
  emit_mov_rr(R_DI, R_BX);
  emit_mov_r_imm32(R_SI, 16);
  emit_syscall();
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_L, ba_abort6);
  emit_jmp_label(ba_ok);
  asm_bind_code(ba_abort6);
  emit_mov_r_imm32(R_AX, 3);
  emit_mov_rr(R_DI, R_BX);
  emit_syscall();
  asm_bind_code(ba_try4);
  emit_mov_r_imm32(R_AX, 41);
  emit_mov_r_imm32(R_DI, 2);
  emit_mov_rr(R_SI, R_13);
  emit_xor_rr(R_DX, R_DX);
  emit_syscall();
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_L, ba_fail);
  emit_mov_rr(R_BX, R_AX);
  emit_xor_rr(R_AX, R_AX);
  emit_mov_mem_r(R_SP, 0, R_AX);
  emit_mov_mem_r(R_SP, 8, R_AX);
  emit_mov_r_imm32(R_AX, 2);
  emit_mov_mem16_r(R_SP, 0, R_AX);
  emit_mov_rr(R_AX, R_12); emit_shr_imm(R_AX, 8); emit_and_imm(R_AX, 0xff);
  emit_mov_mem8_r(R_SP, 2, R_AX);
  emit_mov_rr(R_AX, R_12); emit_and_imm(R_AX, 0xff);
  emit_mov_mem8_r(R_SP, 3, R_AX);
  emit_mov_r_imm32(R_AX, 49);
  emit_mov_rr(R_DI, R_BX);
  emit_mov_rr(R_SI, R_SP);
  emit_mov_r_imm32(R_DX, 16);
  emit_syscall();
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_L, ba_abort4);
  emit_test_rr(R_14, R_14);
  emit_jcc_label(CC_E, ba_ok);
  emit_mov_r_imm32(R_AX, 50);
  emit_mov_rr(R_DI, R_BX);
  emit_mov_r_imm32(R_SI, 16);
  emit_syscall();
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_L, ba_abort4);
  emit_jmp_label(ba_ok);
  asm_bind_code(ba_abort4);
  emit_mov_r_imm32(R_AX, 3);
  emit_mov_rr(R_DI, R_BX);
  emit_syscall();
  asm_bind_code(ba_fail);
  emit_mov_r_imm64(R_AX, (uint64_t)-1);
  emit_jmp_label(ba_done);
  asm_bind_code(ba_ok);
  emit_mov_rr(R_AX, R_BX);
  asm_bind_code(ba_done);
  emit_add_rsp(64);
  emit_pop(R_14); emit_pop(R_13); emit_pop(R_12); emit_pop(R_BX);
  emit_ret();

  /* tcp_connect(rdi=host Text, rsi=port) -> fd/-1 */
  asm_bind_code(tcp_connect);
  int tc_fail = asm_new_label(), tc_closefail = asm_new_label(), tc_success = asm_new_label(), tc_done = asm_new_label();
  emit_push(R_BX); emit_push(R_12); emit_push(R_13); emit_push(R_14); emit_push(R_15);
  emit_sub_rsp(80);
  emit_mov_rr(R_12, R_DI);
  emit_mov_rr(R_13, R_SI);
  emit_mov_rr(R_DI, R_12);
  emit_lea(R_SI, R_SP, 0);
  emit_call_label(parse_host);
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_E, tc_fail);
  emit_mov_r_mem(R_14, R_SP, 0); /* family */
  emit_lea(R_DI, R_SP, 0);
  emit_mov_rr(R_SI, R_13);
  emit_lea(R_DX, R_SP, 32);
  emit_mov_rr(R_CX, R_14);
  emit_call_label(g_prim_fill_sockaddr);
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_E, tc_fail);
  emit_mov_mem_r(R_SP, 64, R_AX);
  emit_mov_r_imm32(R_AX, 41);
  emit_mov_rr(R_DI, R_14);
  emit_mov_r_imm32(R_SI, 1);
  emit_xor_rr(R_DX, R_DX);
  emit_syscall();
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_L, tc_fail);
  emit_mov_rr(R_BX, R_AX);
  emit_mov_r_imm32(R_AX, 42);
  emit_mov_rr(R_DI, R_BX);
  emit_lea(R_SI, R_SP, 32);
  emit_mov_r_mem(R_DX, R_SP, 64);
  emit_syscall();
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_L, tc_closefail);
  emit_jmp_label(tc_success);
  asm_bind_code(tc_closefail);
  emit_mov_r_imm32(R_AX, 3);
  emit_mov_rr(R_DI, R_BX);
  emit_syscall();
  asm_bind_code(tc_fail);
  emit_mov_r_imm64(R_AX, (uint64_t)-1);
  emit_jmp_label(tc_done);
  asm_bind_code(tc_success);
  emit_mov_rr(R_AX, R_BX);
  asm_bind_code(tc_done);
  emit_add_rsp(80);
  emit_pop(R_15); emit_pop(R_14); emit_pop(R_13); emit_pop(R_12); emit_pop(R_BX);
  emit_ret();

  /* tcp_listen(rdi=port) -> fd/-1 (dual-stack wildcard when available) */
  asm_bind_code(tcp_listen);
  emit_sub_rsp(8);
  emit_mov_r_imm32(R_SI, 1);
  emit_mov_r_imm32(R_DX, 1);
  emit_call_label(bind_any);
  emit_add_rsp(8);
  emit_ret();

  /* tcp_accept(rdi=fd) -> fd/-1 */
  asm_bind_code(tcp_accept);
  emit_mov_r_imm32(R_AX, 43);
  emit_xor_rr(R_SI, R_SI);
  emit_xor_rr(R_DX, R_DX);
  emit_syscall();
  emit_ret();

  /* tcp_local_port(rdi=fd) -> port/-1 */
  asm_bind_code(tcp_local_port);
  emit_push(R_BX); emit_sub_rsp(48);
  emit_mov_rr(R_BX, R_DI);
  emit_mov_mem_imm32(R_SP, 32, 28);
  emit_mov_r_imm32(R_AX, 51);
  emit_mov_rr(R_DI, R_BX);
  emit_mov_rr(R_SI, R_SP);
  emit_lea(R_DX, R_SP, 32);
  emit_syscall();
  int tlp_fail = asm_new_label(), tlp_done = asm_new_label();
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_L, tlp_fail);
  emit_movzx_r8(R_AX, R_SP, 2);
  emit_shl_imm(R_AX, 8);
  emit_movzx_r8(R_CX, R_SP, 3);
  emit_or_rr(R_AX, R_CX);
  emit_jmp_label(tlp_done);
  asm_bind_code(tlp_fail);
  emit_mov_r_imm64(R_AX, (uint64_t)-1);
  asm_bind_code(tlp_done);
  emit_add_rsp(48); emit_pop(R_BX); emit_ret();

  /* tcp_send(rdi=fd, rsi=Text) -> Bool */
  asm_bind_code(tcp_send);
  int ts_zero = asm_new_label(), ts_done = asm_new_label();
  emit_mov_r_mem(R_DX, R_SI, 0);
  emit_lea(R_SI, R_SI, 8);
  emit_mov_r_imm32(R_AX, 1);
  emit_syscall();
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_L, ts_zero);
  emit_mov_r_imm32(R_AX, 1); emit_jmp_label(ts_done);
  asm_bind_code(ts_zero); emit_xor_rr(R_AX, R_AX);
  asm_bind_code(ts_done); emit_ret();

  /* tcp_recv(rdi=fd, rsi=max) -> Text */
  asm_bind_code(tcp_recv);
  int tr_zero = asm_new_label(), tr_done = asm_new_label();
  emit_push(R_BX); emit_push(R_12); emit_push(R_13); emit_push(R_14);
  emit_mov_rr(R_12, R_DI);
  emit_mov_rr(R_13, R_SI);
  emit_mov_rr(R_DI, R_13);
  emit_add_imm(R_DI, 9);
  emit_call_label(RT.alloc);
  emit_mov_rr(R_14, R_AX);
  emit_mov_r_imm32(R_AX, 0);
  emit_mov_rr(R_DI, R_12);
  emit_lea(R_SI, R_14, 8);
  emit_mov_rr(R_DX, R_13);
  emit_syscall();
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_LE, tr_zero);
  emit_mov_rr(R_13, R_AX);
  emit_mov_mem_r(R_14, 0, R_13);
  emit_lea(R_DI, R_14, 8);
  emit_add_rr(R_DI, R_13);
  emit_mov_mem_imm8(R_DI, 0, 0);
  emit_jmp_label(tr_done);
  asm_bind_code(tr_zero);
  emit_mov_mem_imm32(R_14, 0, 0);
  emit_mov_mem_imm8(R_14, 8, 0);
  asm_bind_code(tr_done);
  emit_mov_rr(R_AX, R_14);
  emit_pop(R_14); emit_pop(R_13); emit_pop(R_12); emit_pop(R_BX);
  emit_ret();

  /* tcp_close(rdi=fd) -> Bool */
  asm_bind_code(tcp_close);
  emit_mov_r_imm32(R_AX, 3);
  emit_syscall();
  emit_test_rr(R_AX, R_AX);
  emit_setcc_al(CC_GE);
  emit_movzx_eax_al();
  emit_ret();

  /* udp_bind(rdi=port) -> fd/-1 (dual-stack wildcard when available) */
  asm_bind_code(udp_bind);
  emit_sub_rsp(8);
  emit_mov_r_imm32(R_SI, 2);
  emit_xor_rr(R_DX, R_DX);
  emit_call_label(bind_any);
  emit_add_rsp(8);
  emit_ret();

  /* udp_sendto(rdi=fd, rsi=host Text, rdx=port, rcx=data Text) -> Bool */
  asm_bind_code(udp_sendto);
  int us_fail = asm_new_label(), us_done = asm_new_label();
  emit_push(R_BX); emit_push(R_12); emit_push(R_13); emit_push(R_14); emit_push(R_15);
  emit_sub_rsp(64);
  emit_mov_rr(R_12, R_DI);
  emit_mov_rr(R_13, R_SI);
  emit_mov_rr(R_14, R_DX);
  emit_mov_rr(R_15, R_CX);
  emit_mov_rr(R_DI, R_13);
  emit_lea(R_SI, R_SP, 0);
  emit_call_label(parse_host);
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_E, us_fail);
  emit_mov_rr(R_DI, R_12);
  emit_call_label(fd_family);
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_E, us_fail);
  emit_mov_rr(R_CX, R_AX);
  emit_lea(R_DI, R_SP, 0);
  emit_mov_rr(R_SI, R_14);
  emit_lea(R_DX, R_SP, 32);
  emit_call_label(fill_sockaddr);
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_E, us_fail);
  emit_mov_rr(R_BX, R_AX);
  emit_mov_r_imm32(R_AX, 44);
  emit_mov_rr(R_DI, R_12);
  emit_lea(R_SI, R_15, 8);
  emit_mov_r_mem(R_DX, R_15, 0);
  emit_xor_rr(R_10, R_10);
  emit_lea(R_8, R_SP, 32);
  emit_mov_rr(R_9, R_BX);
  emit_syscall();
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_L, us_fail);
  emit_mov_r_imm32(R_AX, 1); emit_jmp_label(us_done);
  asm_bind_code(us_fail);
  emit_xor_rr(R_AX, R_AX);
  asm_bind_code(us_done);
  emit_add_rsp(64);
  emit_pop(R_15); emit_pop(R_14); emit_pop(R_13); emit_pop(R_12); emit_pop(R_BX);
  emit_ret();

  /* udp_recvfrom(rdi=fd, rsi=max) -> Text (family-agnostic on dual-stack) */
  asm_bind_code(udp_recvfrom);
  int ur_zero = asm_new_label(), ur_done = asm_new_label();
  emit_push(R_BX); emit_push(R_12); emit_push(R_13); emit_push(R_14);
  emit_mov_rr(R_12, R_DI);
  emit_mov_rr(R_13, R_SI);
  emit_mov_rr(R_DI, R_13);
  emit_add_imm(R_DI, 9);
  emit_call_label(RT.alloc);
  emit_mov_rr(R_14, R_AX);
  emit_mov_r_imm32(R_AX, 45);
  emit_mov_rr(R_DI, R_12);
  emit_lea(R_SI, R_14, 8);
  emit_mov_rr(R_DX, R_13);
  emit_xor_rr(R_10, R_10);
  emit_xor_rr(R_8, R_8);
  emit_xor_rr(R_9, R_9);
  emit_syscall();
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_LE, ur_zero);
  emit_mov_rr(R_13, R_AX);
  emit_mov_mem_r(R_14, 0, R_13);
  emit_lea(R_DI, R_14, 8);
  emit_add_rr(R_DI, R_13);
  emit_mov_mem_imm8(R_DI, 0, 0);
  emit_jmp_label(ur_done);
  asm_bind_code(ur_zero);
  emit_mov_mem_imm32(R_14, 0, 0);
  emit_mov_mem_imm8(R_14, 8, 0);
  asm_bind_code(ur_done);
  emit_mov_rr(R_AX, R_14);
  emit_pop(R_14); emit_pop(R_13); emit_pop(R_12); emit_pop(R_BX);
  emit_ret();

  /* public TCP primitives */
  prim_alias("crips_tcp_connect", tcp_connect);
  prim_alias("crips_tcp_listen", tcp_listen);
  prim_alias("crips_tcp_accept", tcp_accept);
  prim_alias("crips_tcp_local_port", tcp_local_port);
  prim_alias("crips_tcp_send", tcp_send);
  prim_alias("crips_tcp_recv", tcp_recv);
  prim_alias("crips_tcp_close", tcp_close);
  prim_alias("crips_async_udp_bind", udp_bind);
  prim_alias("crips_async_udp_local_port", tcp_local_port);
  prim_alias("crips_async_udp_close", tcp_close);

  int udp_addr = prim_define("crips_async_udp_local_addr");
  asm_bind_code(udp_addr);
  int lbl_any = intern_text_label("0.0.0.0", 7);
  emit_mov_r_label(R_AX, lbl_any, 0);
  emit_ret();
}

/* async job helper labels and primitives */
static void emit_prim_async(void) {
  int lbl_empty = intern_text_label("", 0);
  int lbl_err_connect = intern_text_label("connect failed", 14);
  int lbl_err_send = intern_text_label("send failed", 11);
  int lbl_err_io = intern_text_label("io failed", 9);
  int lbl_err_cancel = intern_text_label("cancelled", 9);
  int lbl_timeout = intern_text_label("timeout", 7);
  int lbl_localhost_ip = intern_text_label("127.0.0.1", 9);
  int lbl_localhost_name = intern_text_label("localhost", 9);
  int spawn_worker = asm_new_label();
  int worker_dispatch = asm_new_label();
  int async_used_lbl = asm_new_label();
  asm_bind_bss(async_used_lbl, 8, 8);
  int epfd_lbl = asm_new_label();
  asm_bind_bss(epfd_lbl, 8, 8);
  g_lbl_epfd = epfd_lbl;
  int ep_get = asm_new_label();
  int ep_add = asm_new_label();
  int ep_del = asm_new_label();
  int job_process = asm_new_label();

  int job_new = asm_new_label();
  asm_bind_code(job_new);
  emit_push(R_12);
  emit_mov_r_imm32(R_DI, 96);
  emit_call_label(RT.alloc);
  for (int off = 0; off < 96; off += 8)
    emit_mov_mem_imm32(R_AX, off, 0);
  emit_mov_mem_imm32(R_AX, 24, -1);
  emit_mov_r_imm32(R_CX, 1);
  emit_mov_r_label(R_10, async_used_lbl, 0);
  emit_lock_xadd_mem_reg(R_10, 0, R_CX);
  emit_pop(R_12);
  emit_ret();

  int job_from_outcome = asm_new_label();
  asm_bind_code(job_from_outcome);
  emit_push(R_12); emit_push(R_13);
  emit_mov_rr(R_13, R_DI); /* outcome */
  emit_call_label(job_new);
  emit_mov_rr(R_12, R_AX);
  emit_mov_r_mem(R_CX, R_13, 0);
  int jfo_err = asm_new_label(), jfo_done = asm_new_label();
  emit_test_rr(R_CX, R_CX);
  emit_jcc_label(CC_NE, jfo_err);
  emit_mov_mem_imm32(R_12, 0, 1);
  emit_mov_r_mem(R_AX, R_13, 8);
  emit_mov_mem_r(R_12, 8, R_AX);
  emit_jmp_label(jfo_done);
  asm_bind_code(jfo_err);
  emit_mov_mem_imm32(R_12, 0, 2);
  emit_mov_r_mem(R_AX, R_13, 8); /* Problem */
  emit_mov_r_mem(R_AX, R_AX, 8); /* message */
  emit_mov_mem_r(R_12, 16, R_AX);
  asm_bind_code(jfo_done);
  emit_mov_rr(R_AX, R_12);
  emit_pop(R_13); emit_pop(R_12);
  emit_ret();

  /* spawn_worker(rdi=job): create a closure and launch a real worker thread */
  asm_bind_code(spawn_worker);
  emit_push(R_12);
  emit_mov_rr(R_12, R_DI);
  emit_mov_r_imm32(R_DI, 16);
  emit_call_label(RT.alloc);
  emit_mov_rr(R_10, R_AX);
  emit_mov_r_label(R_AX, worker_dispatch, 0);
  emit_mov_mem_r(R_10, 0, R_AX);
  emit_mov_mem_r(R_10, 8, R_12);
  emit_mov_rr(R_DI, R_10);
  emit_call_label(RT.spawn);
  emit_pop(R_12);
  emit_ret();

  /* worker_dispatch: runs file and DNS jobs off the caller's thread; the
     hidden closure argument is at [rbp+16] and holds the job at +8. */
  asm_bind_code(worker_dispatch);
  emit_push(R_BP);
  emit_mov_rr(R_BP, R_SP);
  emit_push(R_BX); emit_push(R_12); emit_push(R_13); emit_push(R_14); emit_push(R_15);
  int wd_done = asm_new_label(), wd_read = asm_new_label(), wd_write = asm_new_label();
  int wd_dns = asm_new_label(), wd_read_err = asm_new_label(), wd_write_err = asm_new_label();
  int wd_dns_localhost = asm_new_label(), wd_dns_hostip = asm_new_label();
  int wd_dns_ok = asm_new_label(), wd_dns_err = asm_new_label();
  emit_mov_r_mem(R_12, R_BP, 16); /* closure */
  emit_mov_r_mem(R_12, R_12, 8);  /* job */
  emit_mov_r_mem(R_AX, R_12, 40); /* op */
  emit_cmp_imm(R_AX, 7); emit_jcc_label(CC_E, wd_read);
  emit_cmp_imm(R_AX, 8); emit_jcc_label(CC_E, wd_write);
  emit_cmp_imm(R_AX, 9); emit_jcc_label(CC_E, wd_dns);
  emit_jmp_label(wd_done);
  asm_bind_code(wd_read);
  emit_mov_r_mem(R_DI, R_12, 48);
  emit_call_label(RT.read_file);
  emit_mov_rr(R_13, R_AX);
  emit_mov_r_mem(R_AX, R_12, 0);
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_NE, wd_done);
  emit_mov_r_mem(R_AX, R_13, 0);
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_NE, wd_read_err);
  emit_mov_r_mem(R_AX, R_13, 8);
  emit_mov_mem_r(R_12, 8, R_AX);
  emit_mov_mem_imm32(R_12, 0, 1);
  emit_jmp_label(wd_done);
  asm_bind_code(wd_read_err);
  emit_mov_r_mem(R_AX, R_13, 8);
  emit_mov_r_mem(R_AX, R_AX, 8);
  emit_mov_mem_r(R_12, 16, R_AX);
  emit_mov_mem_imm32(R_12, 0, 2);
  emit_jmp_label(wd_done);
  asm_bind_code(wd_write);
  emit_mov_r_mem(R_DI, R_12, 48);
  emit_mov_r_mem(R_SI, R_12, 56);
  emit_call_label(RT.write_file);
  emit_mov_rr(R_13, R_AX);
  emit_mov_r_mem(R_AX, R_12, 0);
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_NE, wd_done);
  emit_mov_r_mem(R_AX, R_13, 0);
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_NE, wd_write_err);
  emit_mov_mem_imm32(R_12, 0, 1);
  emit_jmp_label(wd_done);
  asm_bind_code(wd_write_err);
  emit_mov_r_mem(R_AX, R_13, 8);
  emit_mov_r_mem(R_AX, R_AX, 8);
  emit_mov_mem_r(R_12, 16, R_AX);
  emit_mov_mem_imm32(R_12, 0, 2);
  emit_jmp_label(wd_done);
  asm_bind_code(wd_dns);
  emit_mov_r_mem(R_13, R_12, 48);
  emit_mov_r_mem(R_AX, R_12, 0);
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_NE, wd_done);
  emit_mov_rr(R_DI, R_13);
  emit_mov_r_label(R_SI, lbl_localhost_name, 0);
  emit_call_label(RT.text_eq);
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_NE, wd_dns_localhost);
  emit_sub_rsp(32);
  emit_mov_rr(R_DI, R_13);
  emit_lea(R_SI, R_SP, 0);
  emit_call_label(g_prim_parse_host);
  emit_add_rsp(32);
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_NE, wd_dns_hostip);
  emit_jmp_label(wd_dns_err);
  asm_bind_code(wd_dns_localhost);
  emit_mov_r_label(R_13, lbl_localhost_ip, 0);
  emit_jmp_label(wd_dns_ok);
  asm_bind_code(wd_dns_hostip);
  asm_bind_code(wd_dns_ok);
  emit_mov_r_mem(R_AX, R_12, 0);
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_NE, wd_done);
  emit_mov_mem_r(R_12, 8, R_13);
  emit_mov_mem_imm32(R_12, 0, 1);
  emit_jmp_label(wd_done);
  asm_bind_code(wd_dns_err);
  emit_mov_r_mem(R_AX, R_12, 0);
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_NE, wd_done);
  emit_mov_r_label(R_AX, lbl_err_io, 0);
  emit_mov_mem_r(R_12, 16, R_AX);
  emit_mov_mem_imm32(R_12, 0, 2);
  asm_bind_code(wd_done);
  emit_pop(R_15); emit_pop(R_14); emit_pop(R_13); emit_pop(R_12); emit_pop(R_BX);
  emit_leave_ret();

  /* epoll helpers for non-blocking async socket jobs */
  asm_bind_code(ep_get);
  emit_mov_r_label(R_10, epfd_lbl, 0);
  emit_mov_r_mem(R_AX, R_10, 0);
  emit_test_rr(R_AX, R_AX);
  int eg_have = asm_new_label(), eg_fail = asm_new_label(), eg_done = asm_new_label();
  emit_jcc_label(CC_G, eg_have);
  emit_mov_r_imm32(R_AX, 291); /* epoll_create1 */
  emit_xor_rr(R_DI, R_DI);
  emit_syscall();
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_L, eg_fail);
  emit_mov_r_label(R_10, epfd_lbl, 0);
  emit_mov_mem_r(R_10, 0, R_AX);
  emit_jmp_label(eg_done);
  asm_bind_code(eg_have);
  emit_mov_r_label(R_10, epfd_lbl, 0);
  emit_mov_r_mem(R_AX, R_10, 0);
  emit_jmp_label(eg_done);
  asm_bind_code(eg_fail);
  emit_mov_r_imm64(R_AX, (uint64_t)-1);
  asm_bind_code(eg_done);
  emit_ret();

  asm_bind_code(ep_add);
  emit_push(R_12); emit_push(R_13); emit_push(R_14);
  emit_mov_rr(R_12, R_DI);
  emit_mov_rr(R_13, R_SI);
  emit_mov_rr(R_14, R_DX);
  emit_call_label(ep_get);
  int ea_fail = asm_new_label(), ea_done = asm_new_label();
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_L, ea_fail);
  emit_sub_rsp(16);
  emit_mov_mem_r(R_SP, 0, R_14);
  emit_mov_mem_r(R_SP, 4, R_13);
  emit_mov_rr(R_DI, R_AX);
  emit_mov_r_imm32(R_SI, 1); /* EPOLL_CTL_ADD */
  emit_mov_rr(R_DX, R_12);
  emit_mov_rr(R_10, R_SP);
  emit_mov_r_imm32(R_AX, 233);
  emit_syscall();
  emit_add_rsp(16);
  emit_jmp_label(ea_done);
  asm_bind_code(ea_fail);
  emit_mov_r_imm64(R_AX, (uint64_t)-1);
  asm_bind_code(ea_done);
  emit_pop(R_14); emit_pop(R_13); emit_pop(R_12);
  emit_ret();

  asm_bind_code(ep_del);
  emit_push(R_12);
  emit_mov_rr(R_12, R_DI);
  emit_call_label(ep_get);
  int ed_done = asm_new_label();
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_L, ed_done);
  emit_mov_rr(R_DI, R_AX);
  emit_mov_r_imm32(R_SI, 2); /* EPOLL_CTL_DEL */
  emit_mov_rr(R_DX, R_12);
  emit_xor_rr(R_10, R_10);
  emit_mov_r_imm32(R_AX, 233);
  emit_syscall();
  asm_bind_code(ed_done);
  emit_pop(R_12);
  emit_ret();

  asm_bind_code(job_process);
  emit_push(R_BX); emit_push(R_12); emit_push(R_13); emit_push(R_14); emit_push(R_15);
  emit_mov_rr(R_12, R_DI);
  emit_mov_r_mem(R_AX, R_12, 40); /* op */
  int jp_done = asm_new_label();
  int jp_connect = asm_new_label(), jp_accept = asm_new_label(), jp_send = asm_new_label();
  int jp_recv = asm_new_label(), jp_udp_send = asm_new_label();
  emit_cmp_imm(R_AX, 1); emit_jcc_label(CC_E, jp_connect);
  emit_cmp_imm(R_AX, 2); emit_jcc_label(CC_E, jp_accept);
  emit_cmp_imm(R_AX, 3); emit_jcc_label(CC_E, jp_send);
  emit_cmp_imm(R_AX, 4); emit_jcc_label(CC_E, jp_recv);
  emit_cmp_imm(R_AX, 5); emit_jcc_label(CC_E, jp_udp_send);
  emit_cmp_imm(R_AX, 6); emit_jcc_label(CC_E, jp_recv);
  emit_jmp_label(jp_done);

  asm_bind_code(jp_connect);
  emit_mov_r_mem(R_13, R_12, 48);
  emit_mov_rr(R_DI, R_13); emit_call_label(ep_del);
  emit_sub_rsp(32);
  emit_mov_mem_imm32(R_SP, 0, 0);
  emit_mov_mem_imm32(R_SP, 8, 4);
  emit_mov_r_imm32(R_AX, 55); /* getsockopt SO_ERROR */
  emit_mov_rr(R_DI, R_13);
  emit_mov_r_imm32(R_SI, 1);
  emit_mov_r_imm32(R_DX, 4);
  emit_lea(R_10, R_SP, 0);
  emit_lea(R_8, R_SP, 8);
  emit_syscall();
  int jc_fail = asm_new_label();
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_L, jc_fail);
  emit_mov_r_mem(R_AX, R_SP, 0);
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_NE, jc_fail);
  emit_add_rsp(32);
  emit_mov_r_imm32(R_AX, 72); /* clear O_NONBLOCK */
  emit_mov_rr(R_DI, R_13);
  emit_mov_r_imm32(R_SI, 4);
  emit_xor_rr(R_DX, R_DX);
  emit_syscall();
  emit_mov_mem_imm32(R_12, 0, 1);
  emit_mov_mem_r(R_12, 24, R_13);
  emit_jmp_label(jp_done);
  asm_bind_code(jc_fail);
  emit_add_rsp(32);
  emit_mov_r_imm32(R_AX, 3);
  emit_mov_rr(R_DI, R_13);
  emit_syscall();
  emit_mov_mem_imm32(R_12, 0, 2);
  emit_mov_r_label(R_AX, lbl_err_connect, 0);
  emit_mov_mem_r(R_12, 16, R_AX);
  emit_jmp_label(jp_done);

  asm_bind_code(jp_accept);
  emit_mov_r_mem(R_13, R_12, 48);
  emit_mov_rr(R_DI, R_13); emit_call_label(ep_del);
  emit_mov_r_imm32(R_AX, 43);
  emit_mov_rr(R_DI, R_13);
  emit_xor_rr(R_SI, R_SI);
  emit_xor_rr(R_DX, R_DX);
  emit_syscall();
  int ja_ok = asm_new_label(), ja_wait = asm_new_label(), ja_err = asm_new_label();
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_GE, ja_ok);
  emit_cmp_imm(R_AX, -11);
  emit_jcc_label(CC_E, ja_wait);
  emit_jmp_label(ja_err);
  asm_bind_code(ja_wait);
  emit_mov_rr(R_DI, R_13);
  emit_mov_rr(R_SI, R_12);
  emit_mov_r_imm32(R_DX, 1);
  emit_call_label(ep_add);
  emit_jmp_label(jp_done);
  asm_bind_code(ja_ok);
  emit_mov_mem_imm32(R_12, 0, 1);
  emit_mov_mem_r(R_12, 24, R_AX);
  emit_jmp_label(jp_done);
  asm_bind_code(ja_err);
  emit_mov_mem_imm32(R_12, 0, 2);
  emit_mov_r_label(R_AX, lbl_err_connect, 0);
  emit_mov_mem_r(R_12, 16, R_AX);
  emit_jmp_label(jp_done);

  asm_bind_code(jp_send);
  emit_mov_r_mem(R_13, R_12, 48);
  emit_mov_r_mem(R_14, R_12, 56);
  emit_mov_r_imm32(R_AX, 44);
  emit_mov_rr(R_DI, R_13);
  emit_lea(R_SI, R_14, 8);
  emit_mov_r_mem(R_DX, R_14, 0);
  emit_mov_r_imm32(R_10, 0x40);
  emit_xor_rr(R_8, R_8);
  emit_xor_rr(R_9, R_9);
  emit_syscall();
  int js_ok = asm_new_label(), js_err = asm_new_label();
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_GE, js_ok);
  emit_cmp_imm(R_AX, -11);
  emit_jcc_label(CC_E, jp_done);
  emit_jmp_label(js_err);
  asm_bind_code(js_ok);
  emit_mov_rr(R_DI, R_13); emit_call_label(ep_del);
  emit_mov_mem_imm32(R_12, 0, 1);
  emit_jmp_label(jp_done);
  asm_bind_code(js_err);
  emit_mov_rr(R_DI, R_13); emit_call_label(ep_del);
  emit_mov_mem_imm32(R_12, 0, 2);
  emit_mov_r_label(R_AX, lbl_err_send, 0);
  emit_mov_mem_r(R_12, 16, R_AX);
  emit_jmp_label(jp_done);

  asm_bind_code(jp_recv);
  emit_mov_r_mem(R_13, R_12, 48);
  emit_mov_r_mem(R_14, R_12, 56);
  emit_mov_r_mem(R_DX, R_12, 64);
  emit_mov_r_imm32(R_AX, 45);
  emit_mov_rr(R_DI, R_13);
  emit_lea(R_SI, R_14, 8);
  emit_mov_r_imm32(R_10, 0x40);
  emit_xor_rr(R_8, R_8);
  emit_xor_rr(R_9, R_9);
  emit_syscall();
  int jr_data = asm_new_label(), jr_eof = asm_new_label();
  int jr_ok = asm_new_label(), jr_err = asm_new_label();
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_G, jr_data);
  emit_jcc_label(CC_E, jr_eof);
  emit_cmp_imm(R_AX, -11);
  emit_jcc_label(CC_E, jp_done);
  emit_jmp_label(jr_err);
  asm_bind_code(jr_data);
  emit_mov_mem_r(R_14, 0, R_AX);
  emit_lea(R_DI, R_14, 8);
  emit_add_rr(R_DI, R_AX);
  emit_mov_mem_imm8(R_DI, 0, 0);
  emit_jmp_label(jr_ok);
  asm_bind_code(jr_eof);
  emit_mov_mem_imm32(R_14, 0, 0);
  emit_mov_mem_imm8(R_14, 8, 0);
  asm_bind_code(jr_ok);
  emit_mov_rr(R_DI, R_13); emit_call_label(ep_del);
  emit_mov_mem_imm32(R_12, 0, 1);
  emit_mov_mem_r(R_12, 8, R_14);
  emit_jmp_label(jp_done);
  asm_bind_code(jr_err);
  emit_mov_rr(R_DI, R_13); emit_call_label(ep_del);
  emit_mov_mem_imm32(R_12, 0, 2);
  emit_mov_r_label(R_AX, lbl_err_io, 0);
  emit_mov_mem_r(R_12, 16, R_AX);
  emit_jmp_label(jp_done);

  asm_bind_code(jp_udp_send);
  emit_mov_r_mem(R_13, R_12, 48);
  emit_mov_r_mem(R_14, R_12, 56);
  emit_mov_r_mem(R_15, R_12, 72);
  emit_mov_r_imm32(R_AX, 44);
  emit_mov_rr(R_DI, R_13);
  emit_lea(R_SI, R_14, 8);
  emit_mov_r_mem(R_DX, R_14, 0);
  emit_mov_r_imm32(R_10, 0x40);
  emit_mov_rr(R_8, R_15);
  emit_mov_r_mem(R_9, R_12, 80);
  emit_syscall();
  int ju_ok = asm_new_label(), ju_err = asm_new_label();
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_GE, ju_ok);
  emit_cmp_imm(R_AX, -11);
  emit_jcc_label(CC_E, jp_done);
  emit_jmp_label(ju_err);
  asm_bind_code(ju_ok);
  emit_mov_rr(R_DI, R_13); emit_call_label(ep_del);
  emit_mov_mem_imm32(R_12, 0, 1);
  emit_jmp_label(jp_done);
  asm_bind_code(ju_err);
  emit_mov_rr(R_DI, R_13); emit_call_label(ep_del);
  emit_mov_mem_imm32(R_12, 0, 2);
  emit_mov_r_label(R_AX, lbl_err_send, 0);
  emit_mov_mem_r(R_12, 16, R_AX);
  emit_jmp_label(jp_done);

  asm_bind_code(jp_done);
  emit_pop(R_15); emit_pop(R_14); emit_pop(R_13); emit_pop(R_12); emit_pop(R_BX);
  emit_ret();

  int arf = prim_define("crips_async_read_file");
  prim_alias("crips_async_read_file_timeout", arf);
  asm_bind_code(arf);
  emit_push(R_12); emit_push(R_13);
  emit_mov_rr(R_12, R_DI);
  emit_call_label(job_new);
  emit_mov_rr(R_13, R_AX);
  emit_mov_mem_imm32(R_13, 40, 7);
  emit_mov_mem_r(R_13, 48, R_12);
  emit_mov_rr(R_DI, R_13);
  emit_call_label(spawn_worker);
  emit_mov_rr(R_AX, R_13);
  emit_pop(R_13); emit_pop(R_12);
  emit_ret();

  int awf = prim_define("crips_async_write_file");
  prim_alias("crips_async_write_file_timeout", awf);
  asm_bind_code(awf);
  emit_push(R_12); emit_push(R_13); emit_push(R_14);
  emit_mov_rr(R_12, R_DI);
  emit_mov_rr(R_13, R_SI);
  emit_call_label(job_new);
  emit_mov_rr(R_14, R_AX);
  emit_mov_mem_imm32(R_14, 40, 8);
  emit_mov_mem_r(R_14, 48, R_12);
  emit_mov_mem_r(R_14, 56, R_13);
  emit_mov_rr(R_DI, R_14);
  emit_call_label(spawn_worker);
  emit_mov_rr(R_AX, R_14);
  emit_pop(R_14); emit_pop(R_13); emit_pop(R_12);
  emit_ret();

  /* async tcp connect: rdi host, rsi port (extra timeout arg ignored) */
  int atc = prim_define("crips_async_tcp_connect");
  prim_alias("crips_async_tcp_connect_timeout", atc);
  asm_bind_code(atc);
  emit_push(R_BX); emit_push(R_12); emit_push(R_13); emit_push(R_14); emit_push(R_15);
  emit_sub_rsp(80);
  emit_mov_rr(R_12, R_DI);
  emit_mov_rr(R_13, R_SI);
  emit_call_label(job_new);
  emit_mov_rr(R_14, R_AX);
  emit_lea(R_SI, R_SP, 0);
  emit_mov_rr(R_DI, R_12);
  emit_call_label(g_prim_parse_host);
  int atc_fail_job = asm_new_label(), atc_pending = asm_new_label();
  int atc_success = asm_new_label(), atc_done = asm_new_label();
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_E, atc_fail_job);
  emit_mov_r_mem(R_15, R_SP, 0); /* host family */
  emit_lea(R_DI, R_SP, 0);
  emit_mov_rr(R_SI, R_13);
  emit_lea(R_DX, R_SP, 32);
  emit_mov_rr(R_CX, R_15);
  emit_call_label(g_prim_fill_sockaddr);
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_E, atc_fail_job);
  emit_mov_mem_r(R_SP, 64, R_AX);
  emit_mov_r_imm32(R_AX, 41); /* socket(AF_*, SOCK_STREAM|SOCK_NONBLOCK) */
  emit_mov_rr(R_DI, R_15);
  emit_mov_r_imm32(R_SI, 0x801);
  emit_xor_rr(R_DX, R_DX);
  emit_syscall();
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_L, atc_fail_job);
  emit_mov_rr(R_BX, R_AX);
  emit_mov_r_imm32(R_AX, 42); /* connect */
  emit_mov_rr(R_DI, R_BX);
  emit_lea(R_SI, R_SP, 32);
  emit_mov_r_mem(R_DX, R_SP, 64);
  emit_syscall();
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_E, atc_success);
  emit_cmp_imm(R_AX, -115); /* EINPROGRESS */
  emit_jcc_label(CC_E, atc_pending);
  emit_mov_r_imm32(R_AX, 3);
  emit_mov_rr(R_DI, R_BX);
  emit_syscall();
  emit_jmp_label(atc_fail_job);
  asm_bind_code(atc_pending);
  emit_mov_mem_imm32(R_14, 40, 1);
  emit_mov_mem_r(R_14, 48, R_BX);
  emit_mov_rr(R_DI, R_BX);
  emit_mov_rr(R_SI, R_14);
  emit_mov_r_imm32(R_DX, 4); /* EPOLLOUT */
  emit_call_label(ep_add);
  emit_jmp_label(atc_done);
  asm_bind_code(atc_success);
  emit_mov_r_imm32(R_AX, 72); /* fcntl F_SETFL 0 -> blocking */
  emit_mov_rr(R_DI, R_BX);
  emit_mov_r_imm32(R_SI, 4);
  emit_xor_rr(R_DX, R_DX);
  emit_syscall();
  emit_mov_mem_imm32(R_14, 0, 1);
  emit_mov_mem_r(R_14, 24, R_BX);
  emit_jmp_label(atc_done);
  asm_bind_code(atc_fail_job);
  emit_mov_mem_imm32(R_14, 0, 2);
  emit_mov_r_label(R_AX, lbl_err_connect, 0);
  emit_mov_mem_r(R_14, 16, R_AX);
  asm_bind_code(atc_done);
  emit_mov_rr(R_AX, R_14);
  emit_add_rsp(80);
  emit_pop(R_15); emit_pop(R_14); emit_pop(R_13); emit_pop(R_12); emit_pop(R_BX);
  emit_ret();

  /* async tcp accept: rdi listener fd (extra timeout arg ignored) */
  int ata = prim_define("crips_async_tcp_accept");
  prim_alias("crips_async_tcp_accept_timeout", ata);
  asm_bind_code(ata);
  emit_push(R_12); emit_push(R_13);
  emit_mov_rr(R_12, R_DI);
  emit_call_label(job_new);
  emit_mov_rr(R_13, R_AX);
  emit_mov_mem_imm32(R_13, 40, 2);
  emit_mov_mem_r(R_13, 48, R_12);
  emit_mov_rr(R_DI, R_12);
  emit_mov_rr(R_SI, R_13);
  emit_mov_r_imm32(R_DX, 1); /* EPOLLIN */
  emit_call_label(ep_add);
  int ata_done = asm_new_label();
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_GE, ata_done);
  emit_mov_mem_imm32(R_13, 0, 2);
  emit_mov_r_label(R_AX, lbl_err_connect, 0);
  emit_mov_mem_r(R_13, 16, R_AX);
  asm_bind_code(ata_done);
  emit_mov_rr(R_AX, R_13);
  emit_pop(R_13); emit_pop(R_12);
  emit_ret();

  /* async tcp send: rdi stream fd, rsi data Text */
  int ats = prim_define("crips_async_tcp_send");
  prim_alias("crips_async_tcp_send_timeout", ats);
  asm_bind_code(ats);
  emit_push(R_BX); emit_push(R_12); emit_push(R_13); emit_push(R_14); emit_push(R_15);
  emit_mov_rr(R_12, R_DI);
  emit_mov_rr(R_13, R_SI);
  emit_call_label(job_new);
  emit_mov_rr(R_14, R_AX);
  emit_mov_mem_r(R_14, 48, R_12);
  emit_mov_mem_r(R_14, 56, R_13);
  emit_mov_r_imm32(R_AX, 44);
  emit_mov_rr(R_DI, R_12);
  emit_lea(R_SI, R_13, 8);
  emit_mov_r_mem(R_DX, R_13, 0);
  emit_mov_r_imm32(R_10, 0x40);
  emit_xor_rr(R_8, R_8);
  emit_xor_rr(R_9, R_9);
  emit_syscall();
  int ats_ok = asm_new_label(), ats_wait = asm_new_label(), ats_err = asm_new_label();
  int ats_done = asm_new_label();
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_GE, ats_ok);
  emit_cmp_imm(R_AX, -11);
  emit_jcc_label(CC_E, ats_wait);
  emit_jmp_label(ats_err);
  asm_bind_code(ats_wait);
  emit_mov_mem_imm32(R_14, 40, 3);
  emit_mov_rr(R_DI, R_12);
  emit_mov_rr(R_SI, R_14);
  emit_mov_r_imm32(R_DX, 4);
  emit_call_label(ep_add);
  emit_jmp_label(ats_done);
  asm_bind_code(ats_ok);
  emit_mov_mem_imm32(R_14, 0, 1);
  emit_jmp_label(ats_done);
  asm_bind_code(ats_err);
  emit_mov_mem_imm32(R_14, 0, 2);
  emit_mov_r_label(R_AX, lbl_err_send, 0);
  emit_mov_mem_r(R_14, 16, R_AX);
  asm_bind_code(ats_done);
  emit_mov_rr(R_AX, R_14);
  emit_pop(R_15); emit_pop(R_14); emit_pop(R_13); emit_pop(R_12); emit_pop(R_BX);
  emit_ret();

  /* async tcp recv: rdi stream fd, rsi max bytes */
  int atr = prim_define("crips_async_tcp_recv");
  prim_alias("crips_async_tcp_recv_timeout", atr);
  asm_bind_code(atr);
  emit_push(R_BX); emit_push(R_12); emit_push(R_13); emit_push(R_14); emit_push(R_15);
  emit_mov_rr(R_12, R_DI);
  emit_mov_rr(R_13, R_SI);
  emit_call_label(job_new);
  emit_mov_rr(R_14, R_AX);
  emit_mov_mem_r(R_14, 48, R_12);
  emit_mov_mem_r(R_14, 64, R_13);
  emit_mov_rr(R_DI, R_13);
  emit_add_imm(R_DI, 9);
  emit_call_label(RT.alloc);
  emit_mov_rr(R_15, R_AX);
  emit_mov_mem_r(R_14, 56, R_15);
  emit_mov_mem_imm32(R_15, 0, 0);
  emit_mov_mem_imm8(R_15, 8, 0);
  emit_mov_r_imm32(R_AX, 45);
  emit_mov_rr(R_DI, R_12);
  emit_lea(R_SI, R_15, 8);
  emit_mov_rr(R_DX, R_13);
  emit_mov_r_imm32(R_10, 0x40);
  emit_xor_rr(R_8, R_8);
  emit_xor_rr(R_9, R_9);
  emit_syscall();
  int atr_data = asm_new_label(), atr_eof = asm_new_label();
  int atr_ok = asm_new_label(), atr_wait = asm_new_label(), atr_err = asm_new_label();
  int atr_done = asm_new_label();
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_G, atr_data);
  emit_jcc_label(CC_E, atr_eof);
  emit_cmp_imm(R_AX, -11);
  emit_jcc_label(CC_E, atr_wait);
  emit_jmp_label(atr_err);
  asm_bind_code(atr_data);
  emit_mov_mem_r(R_15, 0, R_AX);
  emit_lea(R_DI, R_15, 8);
  emit_add_rr(R_DI, R_AX);
  emit_mov_mem_imm8(R_DI, 0, 0);
  emit_jmp_label(atr_ok);
  asm_bind_code(atr_eof);
  emit_mov_mem_imm32(R_15, 0, 0);
  emit_mov_mem_imm8(R_15, 8, 0);
  asm_bind_code(atr_ok);
  emit_mov_mem_imm32(R_14, 0, 1);
  emit_mov_mem_r(R_14, 8, R_15);
  emit_jmp_label(atr_done);
  asm_bind_code(atr_wait);
  emit_mov_mem_imm32(R_14, 40, 4);
  emit_mov_rr(R_DI, R_12);
  emit_mov_rr(R_SI, R_14);
  emit_mov_r_imm32(R_DX, 1);
  emit_call_label(ep_add);
  emit_jmp_label(atr_done);
  asm_bind_code(atr_err);
  emit_mov_mem_imm32(R_14, 0, 2);
  emit_mov_r_label(R_AX, lbl_err_io, 0);
  emit_mov_mem_r(R_14, 16, R_AX);
  asm_bind_code(atr_done);
  emit_mov_rr(R_AX, R_14);
  emit_pop(R_15); emit_pop(R_14); emit_pop(R_13); emit_pop(R_12); emit_pop(R_BX);
  emit_ret();

  int awa = prim_define("crips_async_await");
  asm_bind_code(awa);
  emit_push(R_BX); emit_push(R_12); emit_push(R_13); emit_push(R_14); emit_push(R_15);
  emit_sub_rsp(128);
  emit_mov_rr(R_12, R_DI);
  int awa_invalid = asm_new_label(), awa_loop = asm_new_label(), awa_status = asm_new_label();
  int awa_ev = asm_new_label(), awa_ok = asm_new_label(), awa_err = asm_new_label();
  int awa_iofail = asm_new_label(), awa_exit = asm_new_label(), awa_events = asm_new_label();
  emit_test_rr(R_12, R_12);
  emit_jcc_label(CC_E, awa_invalid);
  asm_bind_code(awa_loop);
  emit_mov_r_mem(R_AX, R_12, 0);
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_NE, awa_status);
  emit_call_label(ep_get);
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_L, awa_iofail);
  emit_mov_rr(R_DI, R_AX);
  emit_mov_rr(R_SI, R_SP);
  emit_mov_r_imm32(R_DX, 8);
  emit_xor_rr(R_10, R_10);
  emit_mov_r_imm32(R_AX, 232);
  emit_syscall();
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_G, awa_events);
  emit_mov_mem_imm32(R_SP, 96, 0);
  emit_mov_mem_imm32(R_SP, 104, 1000000);
  emit_mov_r_imm32(R_AX, 35);
  emit_lea(R_DI, R_SP, 96);
  emit_xor_rr(R_SI, R_SI);
  emit_syscall();
  emit_jmp_label(awa_loop);
  asm_bind_code(awa_events);
  emit_mov_rr(R_15, R_AX);
  emit_mov_r_imm32(R_CX, 12);
  emit_imul_rr(R_15, R_CX);
  emit_mov_rr(R_14, R_SP);
  emit_add_rr(R_15, R_14);
  asm_bind_code(awa_ev);
  emit_cmp_rr(R_14, R_15);
  emit_jcc_label(CC_GE, awa_loop);
  emit_mov_r_mem(R_DI, R_14, 4);
  emit_xor_rr(R_SI, R_SI);
  emit_call_label(job_process);
  emit_add_imm(R_14, 12);
  emit_jmp_label(awa_ev);
  asm_bind_code(awa_iofail);
  emit_mov_mem_imm32(R_12, 0, 2);
  emit_mov_r_label(R_AX, lbl_err_io, 0);
  emit_mov_mem_r(R_12, 16, R_AX);
  emit_jmp_label(awa_err);
  asm_bind_code(awa_status);
  emit_mov_r_mem(R_AX, R_12, 0);
  emit_cmp_imm(R_AX, 1);
  emit_jcc_label(CC_E, awa_ok);
  emit_jmp_label(awa_err);
  asm_bind_code(awa_ok);
  emit_xor_rr(R_AX, R_AX);
  emit_jmp_label(awa_exit);
  asm_bind_code(awa_err);
  emit_mov_r_imm32(R_AX, 1);
  emit_jmp_label(awa_exit);
  asm_bind_code(awa_invalid);
  emit_mov_r_imm64(R_AX, (uint64_t)-1);
  asm_bind_code(awa_exit);
  emit_add_rsp(128);
  emit_pop(R_15); emit_pop(R_14); emit_pop(R_13); emit_pop(R_12); emit_pop(R_BX);
  emit_ret();

  int awat = prim_define("crips_async_await_timeout");
  asm_bind_code(awat);
  emit_push(R_BX); emit_push(R_12); emit_push(R_13); emit_push(R_14); emit_push(R_15);
  emit_sub_rsp(128);
  emit_mov_rr(R_12, R_DI);
  emit_mov_rr(R_BX, R_SI);
  int awat_invalid = asm_new_label(), awat_loop = asm_new_label(), awat_status = asm_new_label();
  int awat_ev = asm_new_label(), awat_ok = asm_new_label(), awat_err = asm_new_label();
  int awat_timeout = asm_new_label(), awat_iofail = asm_new_label(), awat_exit = asm_new_label();
  int awat_zero = asm_new_label(), awat_events = asm_new_label();
  emit_test_rr(R_12, R_12);
  emit_jcc_label(CC_E, awat_invalid);
  asm_bind_code(awat_loop);
  emit_mov_r_mem(R_AX, R_12, 0);
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_NE, awat_status);
  emit_call_label(ep_get);
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_L, awat_iofail);
  emit_mov_rr(R_DI, R_AX);
  emit_mov_rr(R_SI, R_SP);
  emit_mov_r_imm32(R_DX, 8);
  emit_xor_rr(R_10, R_10);
  emit_mov_r_imm32(R_AX, 232);
  emit_syscall();
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_L, awat_loop);
  emit_jcc_label(CC_E, awat_zero);
  asm_bind_code(awat_events);
  emit_mov_rr(R_15, R_AX);
  emit_mov_r_imm32(R_CX, 12);
  emit_imul_rr(R_15, R_CX);
  emit_mov_rr(R_14, R_SP);
  emit_add_rr(R_15, R_14);
  asm_bind_code(awat_ev);
  emit_cmp_rr(R_14, R_15);
  emit_jcc_label(CC_GE, awat_loop);
  emit_mov_r_mem(R_DI, R_14, 4);
  emit_xor_rr(R_SI, R_SI);
  emit_call_label(job_process);
  emit_add_imm(R_14, 12);
  emit_jmp_label(awat_ev);
  asm_bind_code(awat_zero);
  emit_test_rr(R_BX, R_BX);
  emit_jcc_label(CC_LE, awat_timeout);
  emit_mov_mem_imm32(R_SP, 96, 0);
  emit_mov_mem_imm32(R_SP, 104, 1000000);
  emit_mov_r_imm32(R_AX, 35);
  emit_lea(R_DI, R_SP, 96);
  emit_xor_rr(R_SI, R_SI);
  emit_syscall();
  emit_sub_imm(R_BX, 1);
  emit_jmp_label(awat_loop);
  asm_bind_code(awat_timeout);
  emit_mov_mem_imm32(R_12, 0, 2);
  emit_mov_r_label(R_AX, lbl_timeout, 0);
  emit_mov_mem_r(R_12, 16, R_AX);
  emit_jmp_label(awat_err);
  asm_bind_code(awat_iofail);
  emit_mov_mem_imm32(R_12, 0, 2);
  emit_mov_r_label(R_AX, lbl_err_io, 0);
  emit_mov_mem_r(R_12, 16, R_AX);
  emit_jmp_label(awat_err);
  asm_bind_code(awat_status);
  emit_mov_r_mem(R_AX, R_12, 0);
  emit_cmp_imm(R_AX, 1);
  emit_jcc_label(CC_E, awat_ok);
  emit_jmp_label(awat_err);
  asm_bind_code(awat_ok);
  emit_xor_rr(R_AX, R_AX);
  emit_jmp_label(awat_exit);
  asm_bind_code(awat_err);
  emit_mov_r_imm32(R_AX, 1);
  emit_jmp_label(awat_exit);
  asm_bind_code(awat_invalid);
  emit_mov_r_imm64(R_AX, (uint64_t)-1);
  asm_bind_code(awat_exit);
  emit_add_rsp(128);
  emit_pop(R_15); emit_pop(R_14); emit_pop(R_13); emit_pop(R_12); emit_pop(R_BX);
  emit_ret();

  int awt = prim_define("crips_async_try_await");
  asm_bind_code(awt);
  emit_push(R_BX); emit_push(R_12); emit_push(R_13); emit_push(R_14); emit_push(R_15);
  emit_sub_rsp(128);
  emit_mov_rr(R_12, R_DI);
  int at_invalid = asm_new_label(), at_pending = asm_new_label(), at_ok = asm_new_label();
  int at_err = asm_new_label(), at_done = asm_new_label(), at_ev = asm_new_label();
  int at_check = asm_new_label(), at_iofail = asm_new_label();
  emit_test_rr(R_12, R_12);
  emit_jcc_label(CC_E, at_invalid);
  emit_mov_r_mem(R_AX, R_12, 0);
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_NE, at_check);
  emit_call_label(ep_get);
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_L, at_iofail);
  emit_mov_rr(R_DI, R_AX);
  emit_mov_rr(R_SI, R_SP);
  emit_mov_r_imm32(R_DX, 8);
  emit_xor_rr(R_10, R_10);
  emit_mov_r_imm32(R_AX, 232);
  emit_syscall();
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_LE, at_check);
  emit_mov_rr(R_15, R_AX);
  emit_mov_r_imm32(R_CX, 12);
  emit_imul_rr(R_15, R_CX);
  emit_mov_rr(R_14, R_SP);
  emit_add_rr(R_15, R_14);
  asm_bind_code(at_ev);
  emit_cmp_rr(R_14, R_15);
  emit_jcc_label(CC_GE, at_check);
  emit_mov_r_mem(R_DI, R_14, 4);
  emit_xor_rr(R_SI, R_SI);
  emit_call_label(job_process);
  emit_add_imm(R_14, 12);
  emit_jmp_label(at_ev);
  asm_bind_code(at_iofail);
  emit_mov_mem_imm32(R_12, 0, 2);
  emit_mov_r_label(R_AX, lbl_err_io, 0);
  emit_mov_mem_r(R_12, 16, R_AX);
  emit_jmp_label(at_err);
  asm_bind_code(at_check);
  emit_mov_r_mem(R_AX, R_12, 0);
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_E, at_pending);
  emit_cmp_imm(R_AX, 1);
  emit_jcc_label(CC_E, at_ok);
  emit_jmp_label(at_err);
  asm_bind_code(at_invalid);
  emit_mov_r_imm64(R_AX, (uint64_t)-1); emit_jmp_label(at_done);
  asm_bind_code(at_pending);
  emit_xor_rr(R_AX, R_AX); emit_jmp_label(at_done);
  asm_bind_code(at_ok);
  emit_mov_r_imm32(R_AX, 1); emit_jmp_label(at_done);
  asm_bind_code(at_err);
  emit_mov_r_imm32(R_AX, 2);
  asm_bind_code(at_done);
  emit_add_rsp(128);
  emit_pop(R_15); emit_pop(R_14); emit_pop(R_13); emit_pop(R_12); emit_pop(R_BX);
  emit_ret();

  int ast = prim_define("crips_async_status");
  asm_bind_code(ast);
  int ast_invalid = asm_new_label(), ast_done = asm_new_label();
  emit_test_rr(R_DI, R_DI);
  emit_jcc_label(CC_E, ast_invalid);
  emit_mov_r_mem(R_AX, R_DI, 0);
  emit_jmp_label(ast_done);
  asm_bind_code(ast_invalid);
  emit_mov_r_imm64(R_AX, (uint64_t)-1);
  asm_bind_code(ast_done);
  emit_ret();

  int aisd = prim_define("crips_async_is_done");
  asm_bind_code(aisd);
  int aisd_no = asm_new_label(), aisd_done = asm_new_label();
  emit_test_rr(R_DI, R_DI);
  emit_jcc_label(CC_E, aisd_no);
  emit_mov_r_mem(R_AX, R_DI, 0);
  emit_test_rr(R_AX, R_AX);
  emit_setcc_al(CC_NE);
  emit_movzx_eax_al();
  emit_ret();
  asm_bind_code(aisd_no);
  emit_xor_rr(R_AX, R_AX);
  asm_bind_code(aisd_done);
  emit_ret();

  int acan = prim_define("crips_async_cancel");
  asm_bind_code(acan);
  emit_push(R_12); emit_push(R_13);
  int acan_no = asm_new_label(), acan_done = asm_new_label();
  int acan_skip_del = asm_new_label(), acan_no_close = asm_new_label();
  int acan_worker = asm_new_label();
  emit_test_rr(R_DI, R_DI);
  emit_jcc_label(CC_E, acan_no);
  emit_mov_rr(R_12, R_DI);
  emit_mov_r_mem(R_AX, R_12, 0);
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_NE, acan_no);
  emit_mov_r_mem(R_AX, R_12, 40);
  emit_cmp_imm(R_AX, 7);
  emit_jcc_label(CC_GE, acan_worker);
  emit_mov_r_mem(R_13, R_12, 48);
  emit_test_rr(R_13, R_13);
  emit_jcc_label(CC_LE, acan_skip_del);
  emit_mov_rr(R_DI, R_13);
  emit_call_label(ep_del);
  emit_mov_r_mem(R_AX, R_12, 40);
  emit_cmp_imm(R_AX, 1);
  emit_jcc_label(CC_NE, acan_no_close);
  emit_mov_r_imm32(R_AX, 3);
  emit_mov_rr(R_DI, R_13);
  emit_syscall();
  asm_bind_code(acan_no_close);
  asm_bind_code(acan_skip_del);
  asm_bind_code(acan_worker);
  emit_mov_mem_imm32(R_12, 0, 2);
  emit_mov_r_label(R_AX, lbl_err_cancel, 0);
  emit_mov_mem_r(R_12, 16, R_AX);
  emit_mov_r_imm32(R_AX, 1);
  emit_jmp_label(acan_done);
  asm_bind_code(acan_no);
  emit_xor_rr(R_AX, R_AX);
  asm_bind_code(acan_done);
  emit_pop(R_13); emit_pop(R_12);
  emit_ret();

  int aerr = prim_define("crips_async_error");
  asm_bind_code(aerr);
  int aerr_none = asm_new_label(), aerr_done = asm_new_label();
  emit_test_rr(R_DI, R_DI);
  emit_jcc_label(CC_E, aerr_none);
  emit_mov_r_mem(R_AX, R_DI, 16);
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_E, aerr_none);
  emit_ret();
  asm_bind_code(aerr_none);
  emit_mov_r_label(R_AX, lbl_empty, 0);
  asm_bind_code(aerr_done);
  emit_ret();

  int art = prim_define("crips_async_result_text");
  asm_bind_code(art);
  int art_none = asm_new_label();
  emit_test_rr(R_DI, R_DI);
  emit_jcc_label(CC_E, art_none);
  emit_mov_r_mem(R_AX, R_DI, 8);
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_E, art_none);
  emit_ret();
  asm_bind_code(art_none);
  emit_mov_r_label(R_AX, lbl_empty, 0);
  emit_ret();

  int atf = prim_define("crips_async_take_fd");
  asm_bind_code(atf);
  int atf_bad = asm_new_label(), atf_done = asm_new_label();
  emit_test_rr(R_DI, R_DI);
  emit_jcc_label(CC_E, atf_bad);
  emit_mov_r_mem(R_AX, R_DI, 24);
  emit_mov_mem_imm32(R_DI, 24, -1);
  emit_ret();
  asm_bind_code(atf_bad);
  emit_mov_r_imm64(R_AX, (uint64_t)-1);
  asm_bind_code(atf_done);
  emit_ret();

  int arel = prim_define("crips_async_release");
  asm_bind_code(arel);
  int arel_bad = asm_new_label(), arel_done = asm_new_label();
  emit_test_rr(R_DI, R_DI);
  emit_jcc_label(CC_E, arel_bad);
  emit_mov_r_mem(R_CX, R_DI, 32);
  emit_test_rr(R_CX, R_CX);
  int arel_already = asm_new_label();
  emit_jcc_label(CC_NE, arel_already);
  emit_mov_mem_imm32(R_DI, 32, 1);
  emit_mov_r_imm32(R_CX, 1);
  emit_neg_r(R_CX);
  emit_mov_r_label(R_10, async_used_lbl, 0);
  emit_lock_xadd_mem_reg(R_10, 0, R_CX);
  asm_bind_code(arel_already);
  emit_mov_r_imm32(R_AX, 1); emit_ret();
  asm_bind_code(arel_bad);
  emit_xor_rr(R_AX, R_AX);
  asm_bind_code(arel_done);
  emit_ret();

  int atcap = prim_define("crips_async_table_capacity");
  asm_bind_code(atcap);
  emit_mov_r_imm32(R_AX, 256); emit_ret();

  int atused = prim_define("crips_async_table_used");
  asm_bind_code(atused);
  emit_mov_r_label(R_10, async_used_lbl, 0);
  emit_mov_r_mem(R_AX, R_10, 0); emit_ret();

  int aus = prim_define("crips_async_udp_send_to");
  prim_alias("crips_async_udp_send_to_timeout", aus);
  asm_bind_code(aus);
  /* args: rdi fd, rsi host, rdx port, rcx data, extra timeout ignored */
  emit_push(R_BX);
  emit_sub_rsp(96);
  emit_mov_mem_r(R_SP, 0, R_DI);
  emit_mov_mem_r(R_SP, 8, R_SI);
  emit_mov_mem_r(R_SP, 16, R_DX);
  emit_mov_mem_r(R_SP, 24, R_CX);
  emit_call_label(job_new);
  emit_mov_mem_r(R_SP, 32, R_AX);
  emit_mov_r_mem(R_DI, R_SP, 8);
  emit_lea(R_SI, R_SP, 64);
  emit_call_label(g_prim_parse_host);
  int aus_fail = asm_new_label(), aus_wait = asm_new_label();
  int aus_ok = asm_new_label(), aus_done = asm_new_label();
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_E, aus_fail);
  emit_mov_r_mem(R_DI, R_SP, 0);
  emit_call_label(g_prim_fd_family);
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_E, aus_fail);
  emit_mov_mem_r(R_SP, 56, R_AX);
  emit_mov_r_imm32(R_DI, 32);
  emit_call_label(RT.alloc);
  emit_mov_mem_r(R_SP, 40, R_AX);
  emit_lea(R_DI, R_SP, 64);
  emit_mov_r_mem(R_SI, R_SP, 16);
  emit_mov_r_mem(R_DX, R_SP, 40);
  emit_mov_r_mem(R_CX, R_SP, 56);
  emit_call_label(g_prim_fill_sockaddr);
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_E, aus_fail);
  emit_mov_mem_r(R_SP, 48, R_AX);
  emit_mov_r_mem(R_BX, R_SP, 32);
  emit_mov_r_mem(R_8, R_SP, 0);
  emit_mov_mem_r(R_BX, 48, R_8);
  emit_mov_r_mem(R_8, R_SP, 24);
  emit_mov_mem_r(R_BX, 56, R_8);
  emit_mov_r_mem(R_8, R_SP, 40);
  emit_mov_mem_r(R_BX, 72, R_8);
  emit_mov_r_mem(R_8, R_SP, 48);
  emit_mov_mem_r(R_BX, 80, R_8);
  emit_mov_r_mem(R_DI, R_SP, 0);
  emit_mov_r_mem(R_SI, R_SP, 24);
  emit_add_imm(R_SI, 8);
  emit_mov_r_mem(R_DX, R_SP, 24);
  emit_mov_r_mem(R_DX, R_DX, 0);
  emit_mov_r_imm32(R_10, 0x40);
  emit_mov_r_mem(R_8, R_SP, 40);
  emit_mov_r_mem(R_9, R_SP, 48);
  emit_mov_r_imm32(R_AX, 44);
  emit_syscall();
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_GE, aus_ok);
  emit_cmp_imm(R_AX, -11);
  emit_jcc_label(CC_E, aus_wait);
  emit_jmp_label(aus_fail);
  asm_bind_code(aus_wait);
  emit_mov_r_mem(R_BX, R_SP, 32);
  emit_mov_mem_imm32(R_BX, 40, 5);
  emit_mov_r_mem(R_DI, R_SP, 0);
  emit_mov_rr(R_SI, R_BX);
  emit_mov_r_imm32(R_DX, 4);
  emit_call_label(ep_add);
  emit_jmp_label(aus_done);
  asm_bind_code(aus_ok);
  emit_mov_r_mem(R_BX, R_SP, 32);
  emit_mov_mem_imm32(R_BX, 0, 1);
  emit_jmp_label(aus_done);
  asm_bind_code(aus_fail);
  emit_mov_r_mem(R_BX, R_SP, 32);
  emit_mov_mem_imm32(R_BX, 0, 2);
  emit_mov_r_label(R_AX, lbl_err_send, 0);
  emit_mov_mem_r(R_BX, 16, R_AX);
  asm_bind_code(aus_done);
  emit_mov_r_mem(R_AX, R_SP, 32);
  emit_add_rsp(96);
  emit_pop(R_BX);
  emit_ret();

  int aur = prim_define("crips_async_udp_recv_from");
  prim_alias("crips_async_udp_recv_from_timeout", aur);
  asm_bind_code(aur);
  emit_push(R_BX); emit_push(R_12); emit_push(R_13); emit_push(R_14); emit_push(R_15);
  emit_mov_rr(R_12, R_DI);
  emit_mov_rr(R_13, R_SI);
  emit_call_label(job_new);
  emit_mov_rr(R_14, R_AX);
  emit_mov_mem_r(R_14, 48, R_12);
  emit_mov_mem_r(R_14, 64, R_13);
  emit_mov_rr(R_DI, R_13);
  emit_add_imm(R_DI, 9);
  emit_call_label(RT.alloc);
  emit_mov_rr(R_15, R_AX);
  emit_mov_mem_r(R_14, 56, R_15);
  emit_mov_mem_imm32(R_15, 0, 0);
  emit_mov_mem_imm8(R_15, 8, 0);
  emit_mov_r_imm32(R_AX, 45);
  emit_mov_rr(R_DI, R_12);
  emit_lea(R_SI, R_15, 8);
  emit_mov_rr(R_DX, R_13);
  emit_mov_r_imm32(R_10, 0x40);
  emit_xor_rr(R_8, R_8);
  emit_xor_rr(R_9, R_9);
  emit_syscall();
  int aur_data = asm_new_label(), aur_eof = asm_new_label();
  int aur_ok = asm_new_label(), aur_wait = asm_new_label(), aur_err = asm_new_label();
  int aur_done = asm_new_label();
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_G, aur_data);
  emit_jcc_label(CC_E, aur_eof);
  emit_cmp_imm(R_AX, -11);
  emit_jcc_label(CC_E, aur_wait);
  emit_jmp_label(aur_err);
  asm_bind_code(aur_data);
  emit_mov_mem_r(R_15, 0, R_AX);
  emit_lea(R_DI, R_15, 8);
  emit_add_rr(R_DI, R_AX);
  emit_mov_mem_imm8(R_DI, 0, 0);
  emit_jmp_label(aur_ok);
  asm_bind_code(aur_eof);
  emit_mov_mem_imm32(R_15, 0, 0);
  emit_mov_mem_imm8(R_15, 8, 0);
  asm_bind_code(aur_ok);
  emit_mov_mem_imm32(R_14, 0, 1);
  emit_mov_mem_r(R_14, 8, R_15);
  emit_jmp_label(aur_done);
  asm_bind_code(aur_wait);
  emit_mov_mem_imm32(R_14, 40, 6);
  emit_mov_rr(R_DI, R_12);
  emit_mov_rr(R_SI, R_14);
  emit_mov_r_imm32(R_DX, 1);
  emit_call_label(ep_add);
  emit_jmp_label(aur_done);
  asm_bind_code(aur_err);
  emit_mov_mem_imm32(R_14, 0, 2);
  emit_mov_r_label(R_AX, lbl_err_io, 0);
  emit_mov_mem_r(R_14, 16, R_AX);
  asm_bind_code(aur_done);
  emit_mov_rr(R_AX, R_14);
  emit_pop(R_15); emit_pop(R_14); emit_pop(R_13); emit_pop(R_12); emit_pop(R_BX);
  emit_ret();

  int adns = prim_define("crips_async_dns_resolve");
  prim_alias("crips_async_dns_resolve_timeout", adns);
  asm_bind_code(adns);
  emit_push(R_12); emit_push(R_13);
  emit_mov_rr(R_12, R_DI); /* host */
  emit_call_label(job_new);
  emit_mov_rr(R_13, R_AX); /* job */
  emit_mov_mem_imm32(R_13, 40, 9);
  emit_mov_mem_r(R_13, 48, R_12);
  emit_mov_rr(R_DI, R_13);
  emit_call_label(spawn_worker);
  emit_mov_rr(R_AX, R_13);
  emit_pop(R_13); emit_pop(R_12);
  emit_ret();
}

static int g_lbl_env_get, g_lbl_monotonic_ms, g_lbl_monotonic_us, g_lbl_unix_ms, g_lbl_sleep_ms;

static void emit_prim_platform(void) {
  g_lbl_env_get = asm_new_label();
  g_lbl_monotonic_ms = asm_new_label();
  g_lbl_monotonic_us = asm_new_label();
  g_lbl_unix_ms = asm_new_label();
  g_lbl_sleep_ms = asm_new_label();

  /* env_get(rdi=Text name) -> Text (copy of value, or empty) */
  asm_bind_code(g_lbl_env_get);
  if (g_windows_target) {
    int igev = pe_import("GetEnvironmentVariableA");
    int eg_empty = asm_new_label(), eg_loop = asm_new_label(), eg_done = asm_new_label();
    emit_push(R_BX); emit_push(R_12); emit_push(R_13); emit_push(R_14);
    emit_mov_rr(R_BX, R_DI);
    emit_mov_r_imm32(R_DI, 4096);
    emit_call_label(RT.alloc);
    emit_mov_rr(R_13, R_AX);
    emit_win_begin(0);
    emit_lea(R_CX, R_BX, 8);
    emit_mov_rr(R_DX, R_13);
    emit_mov_r_imm32(R_8, 4095);
    emit_win_call(igev);
    emit_mov_rr(R_14, R_AX);
    emit_test_rr(R_14, R_14);
    emit_jcc_label(CC_LE, eg_empty);
    emit_mov_rr(R_DI, R_14);
    emit_add_imm(R_DI, 9);
    emit_call_label(RT.alloc);
    emit_mov_rr(R_12, R_AX);
    emit_mov_mem_r(R_12, 0, R_14);
    emit_lea(R_8, R_12, 8);
    emit_mov_rr(R_9, R_13);
    emit_mov_rr(R_CX, R_14);
    asm_bind_code(eg_loop);
    emit_test_rr(R_CX, R_CX);
    emit_jcc_label(CC_E, eg_done);
    emit_movzx_r8(R_AX, R_9, 0);
    emit_mov_mem8_r(R_8, 0, R_AX);
    emit_add_imm(R_8, 1);
    emit_add_imm(R_9, 1);
    emit_sub_imm(R_CX, 1);
    emit_jmp_label(eg_loop);
    asm_bind_code(eg_done);
    emit_mov_mem_imm8(R_8, 0, 0);
    emit_mov_rr(R_AX, R_12);
    int eg_ret = asm_new_label();
    emit_jmp_label(eg_ret);
    asm_bind_code(eg_empty);
    emit_mov_r_label(R_AX, RT.lbl_empty, 0);
    asm_bind_code(eg_ret);
    emit_pop(R_14); emit_pop(R_13); emit_pop(R_12); emit_pop(R_BX);
    emit_ret();
  } else {
    int eg_env_loop = asm_new_label(), eg_cmp_loop = asm_new_label(), eg_cmp_done = asm_new_label();
    int eg_len_loop = asm_new_label(), eg_len_done = asm_new_label(), eg_copy_loop = asm_new_label();
    int eg_copy_done = asm_new_label(), eg_next = asm_new_label(), eg_empty = asm_new_label();
    int eg_ret = asm_new_label();
    emit_push(R_BX); emit_push(R_12); emit_push(R_13); emit_push(R_14); emit_push(R_15);
    emit_mov_r_mem(R_13, R_DI, 0); /* name len */
    emit_lea(R_12, R_DI, 8);       /* name bytes */
    emit_mov_r_label(R_10, RT.envp_ptr, 0);
    emit_mov_r_mem(R_14, R_10, 0);
    asm_bind_code(eg_env_loop);
    emit_mov_r_mem(R_15, R_14, 0);
    emit_test_rr(R_15, R_15);
    emit_jcc_label(CC_E, eg_empty);
    emit_xor_rr(R_BX, R_BX);
    asm_bind_code(eg_cmp_loop);
    emit_cmp_rr(R_BX, R_13);
    emit_jcc_label(CC_GE, eg_cmp_done);
    emit_mov_rr(R_8, R_15);
    emit_add_rr(R_8, R_BX);
    emit_movzx_r8(R_AX, R_8, 0);
    emit_mov_rr(R_9, R_12);
    emit_add_rr(R_9, R_BX);
    emit_movzx_r8(R_CX, R_9, 0);
    emit_cmp_rr(R_AX, R_CX);
    emit_jcc_label(CC_NE, eg_next);
    emit_add_imm(R_BX, 1);
    emit_jmp_label(eg_cmp_loop);
    asm_bind_code(eg_cmp_done);
    emit_mov_rr(R_8, R_15);
    emit_add_rr(R_8, R_13);
    emit_movzx_r8(R_AX, R_8, 0);
    emit_cmp_imm(R_AX, '=');
    emit_jcc_label(CC_NE, eg_next);
    emit_add_imm(R_8, 1);
    emit_xor_rr(R_CX, R_CX);
    asm_bind_code(eg_len_loop);
    emit_mov_rr(R_9, R_8);
    emit_add_rr(R_9, R_CX);
    emit_movzx_r8(R_AX, R_9, 0);
    emit_test_rr(R_AX, R_AX);
    emit_jcc_label(CC_E, eg_len_done);
    emit_add_imm(R_CX, 1);
    emit_jmp_label(eg_len_loop);
    asm_bind_code(eg_len_done);
    emit_mov_rr(R_15, R_8);
    emit_mov_rr(R_14, R_CX);
    emit_mov_rr(R_DI, R_CX);
    emit_add_imm(R_DI, 9);
    emit_call_label(RT.alloc);
    emit_mov_rr(R_BX, R_AX);
    emit_mov_mem_r(R_BX, 0, R_14);
    emit_lea(R_8, R_BX, 8);
    emit_mov_rr(R_9, R_15);
    emit_mov_rr(R_CX, R_14);
    asm_bind_code(eg_copy_loop);
    emit_test_rr(R_CX, R_CX);
    emit_jcc_label(CC_E, eg_copy_done);
    emit_movzx_r8(R_AX, R_9, 0);
    emit_mov_mem8_r(R_8, 0, R_AX);
    emit_add_imm(R_8, 1);
    emit_add_imm(R_9, 1);
    emit_sub_imm(R_CX, 1);
    emit_jmp_label(eg_copy_loop);
    asm_bind_code(eg_copy_done);
    emit_mov_mem_imm8(R_8, 0, 0);
    emit_mov_rr(R_AX, R_BX);
    emit_jmp_label(eg_ret);
    asm_bind_code(eg_next);
    emit_add_imm(R_14, 8);
    emit_jmp_label(eg_env_loop);
    asm_bind_code(eg_empty);
    emit_mov_r_label(R_AX, RT.lbl_empty, 0);
    asm_bind_code(eg_ret);
    emit_pop(R_15); emit_pop(R_14); emit_pop(R_13); emit_pop(R_12); emit_pop(R_BX);
    emit_ret();
  }

  /* monotonic-ms() -> Int milliseconds */
  asm_bind_code(g_lbl_monotonic_ms);
  if (g_windows_target) {
    int igm = pe_import("GetTickCount64");
    emit_win_begin(0);
    emit_win_call(igm);
    emit_ret();
  } else {
    emit_sub_rsp(16);
    emit_mov_r_imm32(R_AX, 228); /* clock_gettime */
    emit_mov_r_imm32(R_DI, 1);   /* CLOCK_MONOTONIC */
    emit_mov_rr(R_SI, R_SP);
    emit_syscall();
    emit_mov_r_mem(R_AX, R_SP, 0);
    emit_mov_r_imm32(R_CX, 1000);
    emit_imul_rr(R_AX, R_CX);
    emit_mov_rr(R_8, R_AX);
    emit_mov_r_mem(R_AX, R_SP, 8);
    emit_mov_r_imm32(R_CX, 1000000);
    emit_div_r(R_CX, 0);
    emit_add_rr(R_AX, R_8);
    emit_add_rsp(16);
    emit_ret();
  }

  /* monotonic-us() -> Int microseconds */
  asm_bind_code(g_lbl_monotonic_us);
  if (g_windows_target) {
    int igu = pe_import("GetTickCount64");
    emit_win_begin(0);
    emit_win_call(igu);
    emit_mov_r_imm32(R_CX, 1000);
    emit_imul_rr(R_AX, R_CX);
    emit_ret();
  } else {
    emit_sub_rsp(16);
    emit_mov_r_imm32(R_AX, 228);
    emit_mov_r_imm32(R_DI, 1);
    emit_mov_rr(R_SI, R_SP);
    emit_syscall();
    emit_mov_r_mem(R_AX, R_SP, 0);
    emit_mov_r_imm32(R_CX, 1000000);
    emit_imul_rr(R_AX, R_CX);
    emit_mov_rr(R_8, R_AX);
    emit_mov_r_mem(R_AX, R_SP, 8);
    emit_mov_r_imm32(R_CX, 1000);
    emit_div_r(R_CX, 0);
    emit_add_rr(R_AX, R_8);
    emit_add_rsp(16);
    emit_ret();
  }

  /* unix-ms() -> Int milliseconds since epoch */
  asm_bind_code(g_lbl_unix_ms);
  if (g_windows_target) {
    int ium = pe_import("GetTickCount64");
    emit_win_begin(0);
    emit_win_call(ium);
    emit_ret();
  } else {
    emit_sub_rsp(16);
    emit_mov_r_imm32(R_AX, 228);
    emit_xor_rr(R_DI, R_DI); /* CLOCK_REALTIME */
    emit_mov_rr(R_SI, R_SP);
    emit_syscall();
    emit_mov_r_mem(R_AX, R_SP, 0);
    emit_mov_r_imm32(R_CX, 1000);
    emit_imul_rr(R_AX, R_CX);
    emit_mov_rr(R_8, R_AX);
    emit_mov_r_mem(R_AX, R_SP, 8);
    emit_mov_r_imm32(R_CX, 1000000);
    emit_div_r(R_CX, 0);
    emit_add_rr(R_AX, R_8);
    emit_add_rsp(16);
    emit_ret();
  }

  /* sleep-ms(rdi=ms) -> Unit */
  asm_bind_code(g_lbl_sleep_ms);
  if (g_windows_target) {
    int isl = pe_import("Sleep");
    emit_win_begin(0);
    emit_mov_rr(R_CX, R_DI);
    emit_win_call(isl);
    emit_ret();
  } else {
    emit_push(R_12);
    emit_mov_rr(R_12, R_DI);
    emit_sub_rsp(16);
    emit_mov_rr(R_AX, R_12);
    emit_mov_r_imm32(R_CX, 1000);
    emit_div_r(R_CX, 0);
    emit_mov_mem_r(R_SP, 0, R_AX);
    emit_mov_rr(R_AX, R_DX);
    emit_mov_r_imm32(R_CX, 1000000);
    emit_imul_rr(R_AX, R_CX);
    emit_mov_mem_r(R_SP, 8, R_AX);
    emit_mov_r_imm32(R_AX, 35); /* nanosleep */
    emit_mov_rr(R_DI, R_SP);
    emit_xor_rr(R_SI, R_SI);
    emit_syscall();
    emit_add_rsp(16);
    emit_pop(R_12);
    emit_ret();
  }

  /* crips_random_u64() -> Int
   * Linux: getrandom(2) syscall with EINTR/short-read retry and a
   * /dev/urandom fallback; all failures fail closed through panic.
   * Windows: fail closed; no Windows runtime binding is claimed yet. */
  int random_lbl = prim_define("crips_random_u64");
  asm_bind_code(random_lbl);
  if (g_windows_target) {
    int lbl_random_win = intern_text_label("random source unavailable on windows", 36);
    emit_mov_r_label(R_DI, lbl_random_win, 0);
    emit_call_label(RT.panic);
    emit_hlt();
    emit_ret();
  } else {
    int lbl_random_err = intern_text_label("random source failed", 20);
    int lbl_urandom = intern_text_label("/dev/urandom", 12);
    int rnd_loop = asm_new_label();
    int rnd_nonpos = asm_new_label();
    int rnd_ok = asm_new_label();
    int rnd_fallback = asm_new_label();
    int rnd_fail = asm_new_label();
    int rnd_read_loop = asm_new_label();
    int rnd_read_pos = asm_new_label();
    int rnd_read_fail = asm_new_label();
    int rnd_close = asm_new_label();
    emit_sub_rsp(16);
    emit_xor_rr(R_8, R_8); /* bytes received */
    asm_bind_code(rnd_loop);
    emit_mov_r_imm32(R_AX, 318); /* getrandom */
    emit_mov_rr(R_DI, R_SP);
    emit_add_rr(R_DI, R_8);
    emit_mov_r_imm32(R_SI, 8);
    emit_sub_rr(R_SI, R_8);
    emit_xor_rr(R_DX, R_DX); /* flags: block until initialized */
    emit_syscall();
    emit_test_rr(R_AX, R_AX);
    emit_jcc_label(CC_LE, rnd_nonpos);
    emit_add_rr(R_8, R_AX);
    emit_cmp_imm(R_8, 8);
    emit_jcc_label(CC_L, rnd_loop);
    emit_jmp_label(rnd_ok);
    asm_bind_code(rnd_nonpos);
    emit_cmp_imm(R_AX, -4); /* -EINTR */
    emit_jcc_label(CC_E, rnd_loop);
    /* Fallback: /dev/urandom (also covers ENOSYS on older kernels). */
    asm_bind_code(rnd_fallback);
    emit_mov_r_imm32(R_AX, 2); /* open */
    emit_mov_r_label(R_DI, lbl_urandom, 0);
    emit_xor_rr(R_SI, R_SI);
    emit_xor_rr(R_DX, R_DX);
    emit_syscall();
    emit_test_rr(R_AX, R_AX);
    emit_jcc_label(CC_L, rnd_fail);
    emit_mov_rr(R_9, R_AX); /* fd */
    emit_xor_rr(R_8, R_8);
    asm_bind_code(rnd_read_loop);
    emit_mov_r_imm32(R_AX, 0); /* read */
    emit_mov_rr(R_DI, R_9);
    emit_mov_rr(R_SI, R_SP);
    emit_add_rr(R_SI, R_8);
    emit_mov_r_imm32(R_DX, 8);
    emit_sub_rr(R_DX, R_8);
    emit_syscall();
    emit_test_rr(R_AX, R_AX);
    emit_jcc_label(CC_G, rnd_read_pos);
    emit_cmp_imm(R_AX, -4); /* -EINTR */
    emit_jcc_label(CC_E, rnd_read_loop);
    emit_jmp_label(rnd_read_fail);
    asm_bind_code(rnd_read_pos);
    emit_add_rr(R_8, R_AX);
    emit_cmp_imm(R_8, 8);
    emit_jcc_label(CC_L, rnd_read_loop);
    asm_bind_code(rnd_close);
    emit_mov_r_imm32(R_AX, 3); /* close */
    emit_mov_rr(R_DI, R_9);
    emit_syscall();
    asm_bind_code(rnd_ok);
    emit_mov_r_mem(R_AX, R_SP, 0);
    emit_add_rsp(16);
    emit_ret();
    asm_bind_code(rnd_read_fail);
    emit_mov_r_imm32(R_AX, 3);
    emit_mov_rr(R_DI, R_9);
    emit_syscall();
    asm_bind_code(rnd_fail);
    emit_add_rsp(16);
    emit_mov_r_label(R_DI, lbl_random_err, 0);
    emit_call_label(RT.panic);
    emit_hlt();
    emit_ret();
  }
}

static int g_lbl_library_load, g_lbl_library_symbol, g_lbl_library_call1;
static int g_lbl_text_from_bytes, g_lbl_text_to_bytes;

static void emit_prim_bytes(void) {
  g_lbl_text_from_bytes = asm_new_label();
  g_lbl_text_to_bytes = asm_new_label();
  /* text-from-bytes(rdi=List Int bytes) -> Text */
  asm_bind_code(g_lbl_text_from_bytes);
  emit_push(R_BX); emit_push(R_12); emit_push(R_13); emit_push(R_14); emit_push(R_15);
  emit_mov_rr(R_12, R_DI);
  emit_mov_r_mem(R_13, R_12, 0);
  emit_mov_rr(R_DI, R_13);
  emit_add_imm(R_DI, 9);
  emit_call_label(RT.alloc);
  emit_mov_rr(R_14, R_AX);
  emit_mov_mem_r(R_14, 0, R_13);
  emit_mov_r_mem(R_15, R_12, 16);
  emit_xor_rr(R_BX, R_BX);
  int tfb_loop = asm_new_label(), tfb_done = asm_new_label();
  asm_bind_code(tfb_loop);
  emit_cmp_rr(R_BX, R_13);
  emit_jcc_label(CC_GE, tfb_done);
  emit_mov_rr(R_AX, R_BX);
  emit_shl_imm(R_AX, 3);
  emit_add_rr(R_AX, R_15);
  emit_mov_r_mem(R_AX, R_AX, 0);
  emit_lea(R_8, R_14, 8);
  emit_add_rr(R_8, R_BX);
  emit_mov_mem8_r(R_8, 0, R_AX);
  emit_add_imm(R_BX, 1);
  emit_jmp_label(tfb_loop);
  asm_bind_code(tfb_done);
  emit_lea(R_8, R_14, 8);
  emit_add_rr(R_8, R_13);
  emit_mov_mem_imm8(R_8, 0, 0);
  emit_mov_rr(R_AX, R_14);
  emit_pop(R_15); emit_pop(R_14); emit_pop(R_13); emit_pop(R_12); emit_pop(R_BX);
  emit_ret();

  /* text-to-bytes(rdi=Text) -> List Int bytes */
  asm_bind_code(g_lbl_text_to_bytes);
  emit_push(R_BX); emit_push(R_12); emit_push(R_13); emit_push(R_14); emit_push(R_15);
  emit_mov_rr(R_12, R_DI);
  emit_mov_r_mem(R_13, R_12, 0);
  emit_call_label(RT.list_new);
  emit_mov_rr(R_14, R_AX);
  emit_xor_rr(R_BX, R_BX);
  int ttb_loop = asm_new_label(), ttb_done = asm_new_label();
  asm_bind_code(ttb_loop);
  emit_cmp_rr(R_BX, R_13);
  emit_jcc_label(CC_GE, ttb_done);
  emit_lea(R_DI, R_12, 8);
  emit_add_rr(R_DI, R_BX);
  emit_movzx_r8(R_AX, R_DI, 0);
  emit_mov_rr(R_DI, R_14);
  emit_mov_rr(R_SI, R_AX);
  emit_call_label(RT.list_push);
  emit_add_imm(R_BX, 1);
  emit_jmp_label(ttb_loop);
  asm_bind_code(ttb_done);
  emit_mov_rr(R_AX, R_14);
  emit_pop(R_15); emit_pop(R_14); emit_pop(R_13); emit_pop(R_12); emit_pop(R_BX);
  emit_ret();
}

static void emit_prim_shared_loader(void) {
  g_lbl_library_load = asm_new_label();
  g_lbl_library_symbol = asm_new_label();
  g_lbl_library_call1 = asm_new_label();
  if (g_windows_target) {
    asm_bind_code(g_lbl_library_load);
    emit_mov_r_imm64(R_AX, (uint64_t)-1);
    emit_ret();
    asm_bind_code(g_lbl_library_symbol);
    emit_xor_rr(R_AX, R_AX);
    emit_ret();
    asm_bind_code(g_lbl_library_call1);
    emit_xor_rr(R_AX, R_AX);
    emit_ret();
    return;
  }
  /* library-load(rdi=Text path) -> Int base or -1 */
  asm_bind_code(g_lbl_library_load);
  emit_push(R_BX); emit_push(R_12); emit_push(R_13); emit_push(R_14); emit_push(R_15);
  int ld_fail = asm_new_label(), ld_read = asm_new_label(), ld_read_done = asm_new_label();
  int ld_reloc = asm_new_label(), ld_done = asm_new_label(), ld_exit = asm_new_label();
  int ld_standard = asm_new_label(), ld_sfail = asm_new_label(), ld_sexit = asm_new_label();
  emit_mov_rr(R_12, R_DI);
  emit_mov_r_imm32(R_AX, 2); /* open */
  emit_lea(R_DI, R_12, 8);
  emit_xor_rr(R_SI, R_SI);
  emit_xor_rr(R_DX, R_DX);
  emit_syscall();
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_L, ld_fail);
  emit_mov_rr(R_13, R_AX); /* fd */
  emit_mov_r_imm32(R_AX, 8); /* lseek end */
  emit_mov_rr(R_DI, R_13);
  emit_xor_rr(R_SI, R_SI);
  emit_mov_r_imm32(R_DX, 2);
  emit_syscall();
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_LE, ld_fail);
  emit_mov_rr(R_15, R_AX); /* file size */
  emit_mov_r_imm32(R_AX, 8); /* lseek set */
  emit_mov_rr(R_DI, R_13);
  emit_xor_rr(R_SI, R_SI);
  emit_xor_rr(R_DX, R_DX);
  emit_syscall();
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_L, ld_fail);
  emit_mov_rr(R_DI, R_15);
  emit_call_label(RT.alloc);
  emit_mov_rr(R_14, R_AX);
  emit_xor_rr(R_BX, R_BX);
  asm_bind_code(ld_read);
  emit_cmp_rr(R_BX, R_15);
  emit_jcc_label(CC_GE, ld_read_done);
  emit_xor_rr(R_AX, R_AX); /* read */
  emit_mov_rr(R_DI, R_13);
  emit_mov_rr(R_SI, R_14);
  emit_add_rr(R_SI, R_BX);
  emit_mov_rr(R_DX, R_15);
  emit_sub_rr(R_DX, R_BX);
  emit_syscall();
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_LE, ld_fail);
  emit_add_rr(R_BX, R_AX);
  emit_jmp_label(ld_read);
  asm_bind_code(ld_read_done);
  emit_mov_r_imm32(R_AX, 3); /* close */
  emit_mov_rr(R_DI, R_13);
  emit_syscall();
  emit_cmp_imm(R_15, 0x140);
  emit_jcc_label(CC_L, ld_fail);
  emit_mov_r_mem(R_CX, R_14, 0x100);
  emit_mov_r_imm64(R_AX, 0x54454d5350495243ULL); /* CRIPSMET */
  emit_cmp_rr(R_CX, R_AX);
  emit_jcc_label(CC_NE, ld_standard);
  emit_mov_r_mem(R_BX, R_14, 0x108); /* elf_size */
  emit_mov_r_imm32(R_AX, 9); /* mmap */
  emit_xor_rr(R_DI, R_DI);
  emit_mov_r_mem(R_SI, R_14, 0x110); /* memsz */
  emit_mov_r_imm32(R_DX, 7);
  emit_mov_r_imm32(R_10, 0x22);
  emit_mov_r_imm64(R_8, (uint64_t)-1);
  emit_xor_rr(R_9, R_9);
  emit_syscall();
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_L, ld_fail);
  emit_mov_rr(R_12, R_AX); /* image base */
  emit_mov_rr(R_DI, R_12);
  emit_mov_rr(R_SI, R_14);
  emit_mov_rr(R_CX, R_BX);
  emit_cld();
  emit_rep_movsb();
  emit_mov_r_mem(R_13, R_12, 0x118);
  emit_add_rr(R_13, R_12);
  emit_mov_r_mem(R_15, R_12, 0x120);
  asm_bind_code(ld_reloc);
  emit_test_rr(R_15, R_15);
  emit_jcc_label(CC_LE, ld_done);
  emit_mov_r_mem(R_AX, R_13, 0);
  emit_mov_r_mem(R_DX, R_13, 16);
  emit_add_rr(R_AX, R_12);
  emit_add_rr(R_DX, R_12);
  emit_mov_mem_r(R_AX, 0, R_DX);
  emit_add_imm(R_13, 24);
  emit_sub_imm(R_15, 1);
  emit_jmp_label(ld_reloc);
  asm_bind_code(ld_done);
  emit_mov_rr(R_AX, R_12);
  emit_jmp_label(ld_exit);

  /* Standard ELF ET_DYN loader path (no CRIPSMET metadata): parse program
     headers, map the image, copy load data, and apply DT_RELA relative
     relocations.  This lets library-load open ordinary shared objects. */
  asm_bind_code(ld_standard);
  emit_cmp_imm(R_15, 64);
  emit_jcc_label(CC_L, ld_fail);
  emit_mov_r_mem(R_AX, R_14, 0);
  emit_mov_r_imm32(R_CX, 0xffffffff);
  emit_and_rr(R_AX, R_CX);
  emit_mov_r_imm32(R_CX, 0x464c457f);
  emit_cmp_rr(R_AX, R_CX);
  emit_jcc_label(CC_NE, ld_fail);
  emit_mov_r_mem(R_12, R_14, 32); /* e_phoff */
  emit_add_rr(R_12, R_14);
  emit_movzx_r16(R_13, R_14, 56); /* e_phnum */
  emit_sub_rsp(112);
  /* clear slots: 0 max_memsz, 8 dyn_va, 16 dyn_size, 24 rela, 32 relasz,
     40 relaent, 48 symtab, 56 strtab, 64 syment, 72 hash, 80 file size */
  for (int off = 0; off < 80; off += 8) emit_mov_mem_imm32(R_SP, off, 0);
  emit_mov_mem_r(R_SP, 80, R_15);
  emit_mov_r_imm32(R_15, 56); /* phentsize */
  int st_phloop = asm_new_label();
  int st_notload = asm_new_label(), st_nomax = asm_new_label(), st_notdyn = asm_new_label();
  int st_phdone = asm_new_label();
  asm_bind_code(st_phloop);
  emit_test_rr(R_13, R_13);
  emit_jcc_label(CC_LE, st_phdone);
  emit_mov_r_mem(R_AX, R_12, 0); /* p_type */
  emit_mov_r_imm32(R_CX, 0xffffffff);
  emit_and_rr(R_AX, R_CX);
  emit_cmp_imm(R_AX, 1);
  emit_jcc_label(CC_NE, st_notload);
  emit_mov_r_mem(R_CX, R_12, 16); /* p_vaddr */
  emit_mov_r_mem(R_DX, R_12, 40); /* p_memsz */
  emit_add_rr(R_CX, R_DX);
  emit_mov_r_mem(R_DX, R_SP, 0);
  emit_cmp_rr(R_CX, R_DX);
  emit_jcc_label(CC_BE, st_nomax);
  emit_mov_mem_r(R_SP, 0, R_CX);
  asm_bind_code(st_nomax);
  asm_bind_code(st_notload);
  emit_cmp_imm(R_AX, 2);
  emit_jcc_label(CC_NE, st_notdyn);
  emit_mov_r_mem(R_CX, R_12, 16); /* p_vaddr */
  emit_mov_mem_r(R_SP, 8, R_CX);
  emit_mov_r_mem(R_CX, R_12, 32); /* p_filesz */
  emit_mov_mem_r(R_SP, 16, R_CX);
  asm_bind_code(st_notdyn);
  emit_add_rr(R_12, R_15);
  emit_sub_imm(R_13, 1);
  emit_jmp_label(st_phloop);
  asm_bind_code(st_phdone);
  /* mmap anonymous RWX max_memsz + 0x1000 */
  emit_mov_r_mem(R_SI, R_SP, 0);
  emit_add_imm(R_SI, 0x1000);
  emit_mov_r_imm32(R_AX, 9);
  emit_xor_rr(R_DI, R_DI);
  emit_mov_r_imm32(R_DX, 7);
  emit_mov_r_imm32(R_10, 0x22);
  emit_mov_r_imm64(R_8, (uint64_t)-1);
  emit_xor_rr(R_9, R_9);
  emit_syscall();
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_L, ld_sfail);
  emit_mov_rr(R_12, R_AX); /* image base */
  /* copy file image into mapping */
  emit_mov_rr(R_DI, R_12);
  emit_mov_rr(R_SI, R_14);
  emit_mov_r_mem(R_CX, R_SP, 80);
  emit_cld();
  emit_rep_movsb();
  /* scan PT_DYNAMIC entries */
  emit_mov_r_mem(R_13, R_SP, 8);
  emit_test_rr(R_13, R_13);
  emit_jcc_label(CC_E, ld_sexit);
  emit_add_rr(R_13, R_12);
  emit_mov_r_mem(R_14, R_SP, 16);
  /* dynamic entry count is in R14 bytes; loop by pointer limit */
  emit_mov_rr(R_15, R_13);
  emit_add_rr(R_15, R_14);
  int st_dynloop = asm_new_label(), st_dynnext = asm_new_label(), st_dyndone = asm_new_label();
  asm_bind_code(st_dynloop);
  emit_cmp_rr(R_13, R_15);
  emit_jcc_label(CC_GE, st_dyndone);
  emit_mov_r_mem(R_AX, R_13, 0);
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_E, st_dyndone);
  emit_mov_r_mem(R_CX, R_13, 8);
  int st_t1 = asm_new_label(), st_t2 = asm_new_label(), st_t3 = asm_new_label();
  int st_t4 = asm_new_label(), st_t5 = asm_new_label(), st_t6 = asm_new_label();
  int st_t7 = asm_new_label(), st_saved = asm_new_label();
  emit_cmp_imm(R_AX, 7); emit_jcc_label(CC_E, st_t1);
  emit_cmp_imm(R_AX, 8); emit_jcc_label(CC_E, st_t2);
  emit_cmp_imm(R_AX, 9); emit_jcc_label(CC_E, st_t3);
  emit_cmp_imm(R_AX, 6); emit_jcc_label(CC_E, st_t4);
  emit_cmp_imm(R_AX, 5); emit_jcc_label(CC_E, st_t5);
  emit_cmp_imm(R_AX, 11); emit_jcc_label(CC_E, st_t6);
  emit_cmp_imm(R_AX, 4); emit_jcc_label(CC_E, st_t7);
  emit_jmp_label(st_dynnext);
  asm_bind_code(st_t1); emit_mov_mem_r(R_SP, 24, R_CX); emit_jmp_label(st_saved);
  asm_bind_code(st_t2); emit_mov_mem_r(R_SP, 32, R_CX); emit_jmp_label(st_saved);
  asm_bind_code(st_t3); emit_mov_mem_r(R_SP, 40, R_CX); emit_jmp_label(st_saved);
  asm_bind_code(st_t4); emit_mov_mem_r(R_SP, 48, R_CX); emit_jmp_label(st_saved);
  asm_bind_code(st_t5); emit_mov_mem_r(R_SP, 56, R_CX); emit_jmp_label(st_saved);
  asm_bind_code(st_t6); emit_mov_mem_r(R_SP, 64, R_CX); emit_jmp_label(st_saved);
  asm_bind_code(st_t7); emit_mov_mem_r(R_SP, 72, R_CX);
  asm_bind_code(st_saved);
  asm_bind_code(st_dynnext);
  emit_add_imm(R_13, 16);
  emit_jmp_label(st_dynloop);
  asm_bind_code(st_dyndone);
  /* apply DT_RELA relocations (R_X86_64_RELATIVE) */
  emit_mov_r_mem(R_13, R_SP, 24);
  emit_test_rr(R_13, R_13);
  emit_jcc_label(CC_E, ld_sexit);
  emit_add_rr(R_13, R_12); /* rela ptr */
  emit_mov_r_mem(R_14, R_SP, 32); /* byte size */
  emit_test_rr(R_14, R_14);
  emit_jcc_label(CC_LE, ld_sexit);
  emit_add_rr(R_14, R_13); /* end ptr */
  emit_mov_r_mem(R_15, R_SP, 40);
  emit_test_rr(R_15, R_15);
  int st_entok = asm_new_label();
  emit_jcc_label(CC_NE, st_entok);
  emit_mov_r_imm32(R_15, 24);
  asm_bind_code(st_entok);
  int st_relloop = asm_new_label(), st_relskip = asm_new_label(), st_reldone = asm_new_label();
  int st_badrel = asm_new_label();
  asm_bind_code(st_relloop);
  emit_cmp_rr(R_13, R_14);
  emit_jcc_label(CC_GE, st_reldone);
  emit_mov_r_mem(R_AX, R_13, 8); /* r_info */
  emit_mov_r_imm32(R_CX, 0xffffffff);
  emit_and_rr(R_AX, R_CX); /* r_type */
  emit_cmp_imm(R_AX, 8); /* R_X86_64_RELATIVE */
  emit_jcc_label(CC_NE, st_badrel);
  emit_mov_r_mem(R_CX, R_13, 0); /* r_offset */
  emit_add_rr(R_CX, R_12);
  emit_mov_r_mem(R_DX, R_13, 16); /* r_addend */
  emit_add_rr(R_DX, R_12);
  emit_mov_mem_r(R_CX, 0, R_DX);
  emit_jmp_label(st_relskip);
  asm_bind_code(st_badrel);
  emit_jmp_label(ld_sfail);
  asm_bind_code(st_relskip);
  emit_add_rr(R_13, R_15);
  emit_jmp_label(st_relloop);
  asm_bind_code(st_reldone);
  asm_bind_code(ld_sexit);
  emit_add_rsp(112);
  emit_mov_rr(R_AX, R_12);
  emit_jmp_label(ld_exit);
  asm_bind_code(ld_sfail);
  emit_add_rsp(112);
  asm_bind_code(ld_fail);
  emit_mov_r_imm64(R_AX, (uint64_t)-1);
  asm_bind_code(ld_exit);
  emit_pop(R_15); emit_pop(R_14); emit_pop(R_13); emit_pop(R_12); emit_pop(R_BX);
  emit_ret();

  /* library-symbol(rdi=base, rsi=Text name) -> Int address or 0 */
  asm_bind_code(g_lbl_library_symbol);
  emit_push(R_BX); emit_push(R_12); emit_push(R_13); emit_push(R_14); emit_push(R_15);
  emit_mov_rr(R_12, R_DI);
  emit_mov_rr(R_13, R_SI);
  emit_add_imm(R_13, 8);
  int ls_loop = asm_new_label(), ls_cmp = asm_new_label(), ls_found = asm_new_label();
  int ls_next = asm_new_label(), ls_none = asm_new_label(), ls_done = asm_new_label();
  int ls_std = asm_new_label();
  emit_test_rr(R_12, R_12);
  emit_jcc_label(CC_LE, ls_none);
  emit_mov_r_mem(R_AX, R_12, 0x100);
  emit_mov_r_imm64(R_CX, 0x54454d5350495243ULL);
  emit_cmp_rr(R_AX, R_CX);
  emit_jcc_label(CC_NE, ls_std);
  emit_mov_r_mem(R_14, R_12, 0x128);
  emit_add_rr(R_14, R_12);
  emit_mov_r_mem(R_BX, R_12, 0x130);
  emit_mov_r_mem(R_15, R_12, 0x138);
  emit_add_rr(R_15, R_12);
  asm_bind_code(ls_loop);
  emit_test_rr(R_BX, R_BX);
  emit_jcc_label(CC_LE, ls_none);
  emit_mov_r_mem(R_10, R_14, 0);
  emit_mov_r_imm64(R_9, 0xffffffffULL);
  emit_and_rr(R_10, R_9);
  emit_add_rr(R_10, R_15);
  emit_mov_rr(R_DX, R_10);
  emit_mov_rr(R_SI, R_13);
  asm_bind_code(ls_cmp);
  emit_movzx_r8(R_AX, R_DX, 0);
  emit_movzx_r8(R_CX, R_SI, 0);
  emit_cmp_rr(R_AX, R_CX);
  emit_jcc_label(CC_NE, ls_next);
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_E, ls_found);
  emit_add_imm(R_DX, 1);
  emit_add_imm(R_SI, 1);
  emit_jmp_label(ls_cmp);
  asm_bind_code(ls_found);
  emit_mov_r_mem(R_AX, R_14, 8);
  emit_add_rr(R_AX, R_12);
  emit_jmp_label(ls_done);
  asm_bind_code(ls_next);
  emit_add_imm(R_14, 24);
  emit_sub_imm(R_BX, 1);
  emit_jmp_label(ls_loop);
  asm_bind_code(ls_none);
  emit_xor_rr(R_AX, R_AX);
  asm_bind_code(ls_done);
  emit_pop(R_15); emit_pop(R_14); emit_pop(R_13); emit_pop(R_12); emit_pop(R_BX);
  emit_ret();

  /* Standard ELF dynamic symbol lookup via DT_SYMTAB/DT_STRTAB/DT_HASH. */
  asm_bind_code(ls_std);
  emit_sub_rsp(64);
  for (int off = 0; off < 48; off += 8) emit_mov_mem_imm32(R_SP, off, 0);
  /* find PT_DYNAMIC program header */
  emit_mov_r_mem(R_14, R_12, 32);
  emit_add_rr(R_14, R_12);
  emit_movzx_r16(R_15, R_12, 56);
  int ls_phloop = asm_new_label(), ls_phfound = asm_new_label();
  int ls_std_fail = asm_new_label(), ls_std_done = asm_new_label();
  int ls_dynloop = asm_new_label(), ls_dyndone = asm_new_label(), ls_dynnext = asm_new_label();
  int ls_t6 = asm_new_label(), ls_t5 = asm_new_label(), ls_t11 = asm_new_label(), ls_t4 = asm_new_label();
  int ls_dynsaved = asm_new_label();
  asm_bind_code(ls_phloop);
  emit_test_rr(R_15, R_15);
  emit_jcc_label(CC_LE, ls_std_fail);
  emit_mov_r_mem(R_AX, R_14, 0);
  emit_mov_r_imm32(R_CX, 0xffffffff);
  emit_and_rr(R_AX, R_CX);
  emit_cmp_imm(R_AX, 2);
  emit_jcc_label(CC_E, ls_phfound);
  emit_add_imm(R_14, 56);
  emit_sub_imm(R_15, 1);
  emit_jmp_label(ls_phloop);
  asm_bind_code(ls_phfound);
  emit_mov_r_mem(R_AX, R_14, 16); /* p_vaddr */
  emit_mov_r_mem(R_15, R_14, 32); /* p_filesz */
  emit_add_rr(R_AX, R_12);
  emit_mov_rr(R_14, R_AX);
  emit_add_rr(R_15, R_14); /* end */
  asm_bind_code(ls_dynloop);
  emit_cmp_rr(R_14, R_15);
  emit_jcc_label(CC_GE, ls_dyndone);
  emit_mov_r_mem(R_AX, R_14, 0);
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_E, ls_dyndone);
  emit_mov_r_mem(R_CX, R_14, 8);
  emit_cmp_imm(R_AX, 6); emit_jcc_label(CC_E, ls_t6);
  emit_cmp_imm(R_AX, 5); emit_jcc_label(CC_E, ls_t5);
  emit_cmp_imm(R_AX, 11); emit_jcc_label(CC_E, ls_t11);
  emit_cmp_imm(R_AX, 4); emit_jcc_label(CC_E, ls_t4);
  emit_jmp_label(ls_dynnext);
  asm_bind_code(ls_t6); emit_mov_mem_r(R_SP, 0, R_CX); emit_jmp_label(ls_dynsaved);
  asm_bind_code(ls_t5); emit_mov_mem_r(R_SP, 8, R_CX); emit_jmp_label(ls_dynsaved);
  asm_bind_code(ls_t11); emit_mov_mem_r(R_SP, 24, R_CX); emit_jmp_label(ls_dynsaved);
  asm_bind_code(ls_t4); emit_mov_mem_r(R_SP, 16, R_CX);
  asm_bind_code(ls_dynsaved);
  asm_bind_code(ls_dynnext);
  emit_add_imm(R_14, 16);
  emit_jmp_label(ls_dynloop);
  asm_bind_code(ls_dyndone);
  /* relocate table values by load base */
  emit_mov_r_mem(R_AX, R_SP, 0);
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_E, ls_std_fail);
  emit_add_rr(R_AX, R_12);
  emit_mov_mem_r(R_SP, 0, R_AX);
  emit_mov_r_mem(R_AX, R_SP, 8);
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_E, ls_std_fail);
  emit_add_rr(R_AX, R_12);
  emit_mov_mem_r(R_SP, 8, R_AX);
  emit_mov_r_mem(R_AX, R_SP, 16);
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_E, ls_std_fail);
  emit_add_rr(R_AX, R_12);
  emit_mov_mem_r(R_SP, 16, R_AX);
  emit_mov_r_mem(R_AX, R_SP, 24);
  emit_test_rr(R_AX, R_AX);
  int ls_syok = asm_new_label();
  emit_jcc_label(CC_NE, ls_syok);
  emit_mov_r_imm32(R_AX, 24);
  asm_bind_code(ls_syok);
  emit_mov_mem_r(R_SP, 24, R_AX);
  /* SysV ELF hash of requested name (R13) */
  emit_xor_rr(R_14, R_14);
  emit_mov_rr(R_8, R_13);
  int ls_hloop = asm_new_label(), ls_hdone = asm_new_label(), ls_hskip = asm_new_label();
  asm_bind_code(ls_hloop);
  emit_movzx_r8(R_AX, R_8, 0);
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_E, ls_hdone);
  emit_shl_imm(R_14, 4);
  emit_add_rr(R_14, R_AX);
  emit_mov_rr(R_9, R_14);
  emit_mov_r_imm64(R_10, 0xf0000000ULL);
  emit_and_rr(R_9, R_10);
  emit_test_rr(R_9, R_9);
  emit_jcc_label(CC_E, ls_hskip);
  emit_mov_rr(R_10, R_9);
  emit_shr_imm(R_10, 24);
  emit_xor_rr(R_14, R_10);
  asm_bind_code(ls_hskip);
  emit_mov_r_imm64(R_10, 0x0fffffffULL);
  emit_and_rr(R_14, R_10);
  emit_add_imm(R_8, 1);
  emit_jmp_label(ls_hloop);
  asm_bind_code(ls_hdone);
  emit_mov_mem_r(R_SP, 32, R_14);
  /* bucket = hash_table[hash % nbucket] */
  emit_mov_r_mem(R_BX, R_SP, 16); /* hash table */
  emit_mov_r_mem(R_AX, R_BX, 0);
  emit_mov_r_imm32(R_CX, 0xffffffff);
  emit_and_rr(R_AX, R_CX);
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_E, ls_std_fail);
  emit_mov_mem_r(R_SP, 40, R_AX); /* nbucket */
  emit_mov_rr(R_CX, R_AX);
  emit_mov_rr(R_AX, R_14);
  emit_xor_rr(R_DX, R_DX);
  emit_div_r(R_CX, 0);
  /* rdx = bucket index */
  emit_shl_imm(R_DX, 2);
  emit_add_imm(R_BX, 8);
  emit_add_rr(R_BX, R_DX);
  emit_mov_r_mem(R_AX, R_BX, 0);
  emit_mov_r_imm32(R_CX, 0xffffffff);
  emit_and_rr(R_AX, R_CX);
  emit_mov_rr(R_BX, R_AX); /* symbol index */
  int ls_lookup = asm_new_label(), ls_nextsym = asm_new_label();
  int ls_cmploop = asm_new_label(), ls_foundchk = asm_new_label();
  asm_bind_code(ls_lookup);
  emit_test_rr(R_BX, R_BX);
  emit_jcc_label(CC_E, ls_std_fail);
  emit_mov_rr(R_AX, R_BX);
  emit_mov_r_mem(R_CX, R_SP, 24);
  emit_imul_rr(R_AX, R_CX);
  emit_mov_r_mem(R_CX, R_SP, 0);
  emit_add_rr(R_AX, R_CX);
  emit_mov_rr(R_8, R_AX); /* symbol pointer */
  emit_mov_r_mem(R_AX, R_8, 0);
  emit_mov_r_imm32(R_CX, 0xffffffff);
  emit_and_rr(R_AX, R_CX);
  emit_mov_r_mem(R_CX, R_SP, 8);
  emit_add_rr(R_AX, R_CX);
  emit_mov_rr(R_9, R_AX);
  emit_mov_rr(R_10, R_13);
  asm_bind_code(ls_cmploop);
  emit_movzx_r8(R_AX, R_9, 0);
  emit_movzx_r8(R_CX, R_10, 0);
  emit_cmp_rr(R_AX, R_CX);
  emit_jcc_label(CC_NE, ls_nextsym);
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_E, ls_foundchk);
  emit_add_imm(R_9, 1);
  emit_add_imm(R_10, 1);
  emit_jmp_label(ls_cmploop);
  asm_bind_code(ls_foundchk);
  emit_movzx_r16(R_AX, R_8, 6);
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(CC_E, ls_nextsym);
  emit_mov_r_mem(R_AX, R_8, 8);
  emit_add_rr(R_AX, R_12);
  emit_jmp_label(ls_std_done);
  asm_bind_code(ls_nextsym);
  /* chains = hash + 8 + 4*nbucket */
  emit_mov_r_mem(R_AX, R_SP, 16);
  emit_add_imm(R_AX, 8);
  emit_mov_r_mem(R_CX, R_SP, 40);
  emit_shl_imm(R_CX, 2);
  emit_add_rr(R_AX, R_CX);
  emit_mov_rr(R_CX, R_BX);
  emit_shl_imm(R_CX, 2);
  emit_add_rr(R_AX, R_CX);
  emit_mov_r_mem(R_AX, R_AX, 0);
  emit_mov_r_imm32(R_CX, 0xffffffff);
  emit_and_rr(R_AX, R_CX);
  emit_mov_rr(R_BX, R_AX);
  emit_jmp_label(ls_lookup);
  asm_bind_code(ls_std_fail);
  emit_xor_rr(R_AX, R_AX);
  asm_bind_code(ls_std_done);
  emit_add_rsp(64);
  emit_jmp_label(ls_done);

  /* library-call1(rdi=fn address, rsi=Int arg) -> Int result */
  asm_bind_code(g_lbl_library_call1);
  emit_push(R_BP);
  emit_mov_rr(R_BP, R_SP);
  emit_push(R_SI);
  emit_xor_rr(R_AX, R_AX);
  emit_push(R_AX);
  emit_call_reg(R_DI);
  emit_add_rsp(16);
  emit_pop(R_BP);
  emit_ret();
}

static void emit_runtime_primitives(void) {
  emit_prim_platform();
  emit_prim_shared_loader();
  emit_prim_bytes();
  emit_prim_smart();
  emit_prim_sync();
  int hp = emit_host_parser_helper();
  emit_prim_net(hp);
  emit_prim_async();
}

typedef enum BuiltinId {
  B_NONE,
  B_ADD, B_SUB, B_MUL, B_DIV, B_MOD,
  B_LT, B_LE, B_GT, B_GE, B_EQ, B_NE,
  B_AND, B_OR, B_NOT,
  B_BITAND, B_BITOR, B_BITXOR, B_SHL, B_SHR,
  B_MIN, B_MAX, B_ABS,
  B_INT_TO_TEXT, B_FLOAT_TO_TEXT, B_PARSE_INT, B_PARSE_FLOAT, B_CHAR_CODE, B_TEXT_FROM_CHAR,
  B_TEXT_CONCAT, B_TEXT_LEN, B_TEXT_SLICE, B_TEXT_STARTS, B_TEXT_ENDS,
  B_TEXT_CONTAINS, B_TEXT_SPLIT, B_TEXT_TRIM, B_READ_TEXT_BANG,
  B_EMPTY, B_LIST_LITERAL, B_LIST_LEN, B_AT, B_PUSH, B_POP, B_CLEAR,
  B_CLONE, B_SET_AT, B_RANGE,
  B_FORMAT, B_PRINTLN, B_ASSERT, B_PANIC, B_WRITE_TEXT,
  B_READ_FILE, B_WRITE_FILE,
  B_SPAWN, B_AWAIT,
  B_PROBLEM, B_WITH_CONTEXT,
  B_TOKEN_NEW, B_TOKEN_CANCEL, B_TOKEN_CANCELLED,
  B_UNCHECKED_ADD, B_UNCHECKED_MUL,
  B_ARGS, B_SYSTEM, B_LIST_DIR, B_ENV_GET, B_MONOTONIC_MS, B_MONOTONIC_US, B_UNIX_MS, B_SLEEP_MS,
  B_LIBRARY_LOAD, B_LIBRARY_SYMBOL, B_LIBRARY_CALL1, B_LIBRARY_CALL,
  B_TEXT_FROM_BYTES, B_TEXT_TO_BYTES
} BuiltinId;

typedef enum EKind {
  E_INT, E_UINT, E_FLOAT, E_BOOL, E_CHAR, E_STR, E_UNIT, E_VAR,
  E_FUNC_VALUE, E_LET, E_DO, E_IF, E_WHILE, E_LOOP, E_BREAK, E_CONTINUE,
  E_RETURN, E_PANIC, E_CALL, E_CALL_CLOSURE, E_EXTERN, E_BUILTIN, E_MAKE_CLOSURE,
  E_RECORD, E_CHOICE, E_MATCH, E_FOR, E_GET, E_ADDR, E_DEREF,
  E_ASSIGN_VAR, E_SET_FIELD, E_TRY, E_UNSAFE, E_CONST, E_TO_TEXT
} EKind;

typedef enum PatKind {
  PK_WILD, PK_BIND, PK_BOOL, PK_INT, PK_OR, PK_VARIANT, PK_RECORD
} PatKind;

typedef struct Pat {
  PatKind kind;
  Loc loc;
  int ival;
  int bval;
  Var *var;
  struct Pat **kids;
  int nkids;
  int variant_tag;
  Type *type;
  int slot;
} Pat;

typedef struct MatchArm {
  Pat *pat;
  E *guard;
  E *body;
  Loc loc;
} MatchArm;

typedef struct E E;
struct E {
  EKind kind;
  Loc loc;
  Type *ty;
  int slot;
  int node_id;
  /* literals */
  int64_t ival;
  uint64_t uval;
  double fval;
  uint32_t ch;
  char *str;
  int slen;
  int bval;
  /* variable */
  Var *var;
  int is_mutable;
  /* children */
  E *a, *b, *c;
  E **args;
  int nargs;
  MatchArm *arms;
  int narms;
  Pat *pat;
  /* call */
  FuncInst *callee;
  /* builtin */
  BuiltinId builtin;
  /* closure */
  FuncInst *lambda;
  Var **captures;
  int ncaptures;
  /* record / choice */
  Type *ctype;
  int variant_tag;
  int nfields;
  /* loop / control */
  E *target_loop;
  Type *loop_result;
  /* try */
  Type *try_target_ret;
  /* const */
  ConstDecl *const_decl;
  /* edge: deref/address */
  int addr_mode; /* 0 view, 1 edit */
  int from_view;
  int asm_break_lbl;
  int asm_continue_lbl;
};

typedef enum VarMode { V_OWNED, V_TAKE, V_VIEW, V_EDIT } VarMode;

struct Var {
  int id;
  char *name;
  Type *type;      /* value type (often TY_VIEW / TY_EDIT) */
  Type *base;      /* underlying base type */
  VarMode mode;
  int is_mutable;
  int is_param;
  int is_global_const;
  FuncInst *owner;
  int slot;
  int is_captured;
  int capture_index;
  int is_local_decl;
  int decl_order;
  /* analysis: origins of a view/borrow value held by this variable */
  Var **origins;
  int norigins;
  /* analysis: origins of views returned when calling this closure variable */
  Var **ret_roots;
  int nret_roots;
  int ret_param_mask;
  int is_closure_var;
  /* temporary borrow/capture info */
  int is_view_root;
  /* codegen: assigned callee-saved register (-1 if in frame slot) */
  int reg;
  int addr_taken;
};

typedef struct WhereSpec {
  Contract *contract;
  Type *type;
  Loc loc;
} WhereSpec;

struct FuncInst {
  int id;
  char *label;
  char *name;
  Module *mod;
  FuncDecl *decl;
  Contract *method_contract;
  ContractMethod *method;
  Impl *impl;
  Type *self_type;
  char **tparams;
  int ntparams;
  Type **targs;
  ParamSpec *params;
  int nparams;
  Node *ret_node;
  Node **body;
  int nbody;
  Node **where_nodes;
  int nwhere;
  WhereSpec *wheres;
  int nwheres;
  ParamMode *param_modes;
  Type **param_types;
  Type *ret_type;
  Var **param_vars;
  Var **locals;
  int nlocals;
  Var **captures;
  int ncaptures;
  int is_closure;
  int is_method;
  int is_extern;
  char *extern_name;
  int sig_ready;
  int body_elaborating;
  int body_ready;
  E *body_expr;
  int n_slots;
  int scratch_next;
  FuncInst *parent;
  int code_label;
  int asm_code_label;
  int asm_fast_label;
  int asm_closure_label;
  int emitted;
  /* return origin summary */
  Var **ret_roots;
  int nret_roots;
  int ret_param_mask;
  int ret_local_escape;
  int ret_summary_ready;
  int ret_summary_busy;
  int origin_ready;
  int origin_busy;
  int checked;
  int checking;
};

static void inst_add_local(FuncInst *fn, Var *v) {
  fn->locals = xrealloc(fn->locals, sizeof(Var *) * (size_t)(fn->nlocals + 1));
  fn->locals[fn->nlocals++] = v;
  v->owner = fn;
  if (v->slot < 0) v->slot = fn->n_slots++;
}

static Var *var_new(FuncInst *fn, const char *name, Type *type, VarMode mode) {
  Var *v = xcalloc(1, sizeof(Var));
  static int next_var_id = 1;
  v->id = next_var_id++;
  v->name = xstrdup(name ? name : "_");
  v->type = type;
  v->base = type_base(type);
  v->mode = mode;
  v->slot = -1;
  v->capture_index = -1;
  v->reg = -1;
  v->decl_order = v->id;
  if (fn) inst_add_local(fn, v);
  return v;
}

static void inst_add_capture(FuncInst *fn, Var *v) {
  for (int i = 0; i < fn->ncaptures; i++) if (fn->captures[i] == v) return;
  fn->captures = xrealloc(fn->captures, sizeof(Var *) * (size_t)(fn->ncaptures + 1));
  fn->captures[fn->ncaptures++] = v;
}

static int inst_find_capture(FuncInst *fn, Var *v) {
  for (int i = 0; i < fn->ncaptures; i++) if (fn->captures[i] == v) return i;
  return -1;
}

static FuncInst *inst_new(Module *mod) {
  static int next_inst_id = 1;
  FuncInst *fn = xcalloc(1, sizeof(FuncInst));
  fn->id = next_inst_id++;
  fn->mod = mod;
  fn->code_label = fn->id;
  return fn;
}

static E *e_new(EKind k, Loc loc, Type *ty) {
  E *e = xcalloc(1, sizeof(E));
  e->kind = k;
  e->loc = loc;
  e->ty = ty;
  e->slot = -1;
  return e;
}

static E *e_unary(EKind k, Loc loc, E *a, Type *ty) {
  E *e = e_new(k, loc, ty);
  e->a = a;
  return e;
}
static E *e_bin(EKind k, Loc loc, E *a, E *b, Type *ty) {
  E *e = e_new(k, loc, ty);
  e->a = a; e->b = b;
  return e;
}
static E *e_builtin(BuiltinId bid, Loc loc, Type *ty, int nargs) {
  E *e = e_new(E_BUILTIN, loc, ty);
  e->builtin = bid;
  e->nargs = nargs;
  if (nargs) e->args = xcalloc((size_t)nargs, sizeof(E *));
  return e;
}
static E *e_builtin_add(E *e, E *arg) {
  e->args = xrealloc(e->args, sizeof(E *) * (size_t)(e->nargs + 1));
  e->args[e->nargs++] = arg;
  return e;
}

typedef struct Binding {
  char *name;
  Var *var;
  struct Binding *next;
} Binding;

typedef struct Scope {
  struct Scope *parent;
  Binding *bindings;
  FuncInst *fn;
  E *loop_break;
  E *loop_continue;
} Scope;

static void scope_add(Scope *sc, const char *name, Var *v) {
  Binding *b = xmalloc(sizeof(Binding));
  b->name = xstrdup(name);
  b->var = v;
  b->next = sc->bindings;
  sc->bindings = b;
}
static Var *scope_lookup_local(Scope *sc, const char *name) {
  for (Binding *b = sc->bindings; b; b = b->next)
    if (!strcmp(b->name, name)) return b->var;
  return NULL;
}
static Var *scope_lookup(Scope *sc, const char *name, FuncInst **out_owner_scope_fn) {
  for (Scope *s = sc; s; s = s->parent) {
    Var *v = scope_lookup_local(s, name);
    if (v) {
      if (out_owner_scope_fn) *out_owner_scope_fn = s->fn;
      return v;
    }
  }
  return NULL;
}

static Type *env_get(TypeEnv *env, const char *name) {
  if (!env) return NULL;
  for (int i = env->n - 1; i >= 0; i--)
    if (!strcmp(env->names[i], name)) return env->types[i];
  return NULL;
}
static void env_set(TypeEnv *env, const char *name, Type *t) {
  for (int i = 0; i < env->n; i++) {
    if (!strcmp(env->names[i], name)) { env->types[i] = t; return; }
  }
  env->names = xrealloc(env->names, sizeof(char *) * (size_t)(env->n + 1));
  env->types = xrealloc(env->types, sizeof(Type *) * (size_t)(env->n + 1));
  env->names[env->n] = xstrdup(name);
  env->types[env->n] = t;
  env->n++;
}
static int env_has(TypeEnv *env, const char *name) {
  if (!env) return 0;
  for (int i = env->n - 1; i >= 0; i--)
    if (!strcmp(env->names[i], name)) return 1;
  return 0;
}

static int type_same(Type *a, Type *b) {
  a = type_resolve(a); b = type_resolve(b);
  if (a == b) return 1;
  if (!a || !b) return 0;
  if (a->kind != b->kind) return 0;
  switch (a->kind) {
    case TY_LIST: case TY_VIEW: case TY_EDIT: case TY_TASK:
      return type_same(a->elem, b->elem);
    case TY_CLOSURE:
      if (a->ncparams != b->ncparams) return 0;
      for (int i = 0; i < a->ncparams; i++)
        if (!type_same(a->cparams[i], b->cparams[i])) return 0;
      return type_same(a->cret, b->cret);
    case TY_RECORD: case TY_CHOICE:
      if (a->bp != b->bp) return 0;
      for (int i = 0; i < a->ntargs && i < b->ntargs; i++)
        if (!type_same(a->targs[i], b->targs[i])) return 0;
      return a->ntargs == b->ntargs;
    default: return 1;
  }
}

static FuncInst **g_insts = NULL;
static int g_ninsts = 0;
static FuncInst **g_method_insts = NULL;
static int g_nmethod_insts = 0;

static void register_inst(FuncInst *fn) {
  g_insts = xrealloc(g_insts, sizeof(FuncInst *) * (size_t)(g_ninsts + 1));
  g_insts[g_ninsts++] = fn;
}

static Node *param_type_unwrap(Node *tn, ParamMode *explicit_mode, int *has_explicit) {
  *has_explicit = 0;
  *explicit_mode = PM_OWNED;
  if (tn && tn->kind == N_LIST && tn->nkids == 2 && tn->kids[0]->kind == N_SYM) {
    const char *h = tn->kids[0]->str;
    if (!strcmp(h, "view")) { *explicit_mode = PM_VIEW; *has_explicit = 1; return tn->kids[1]; }
    if (!strcmp(h, "edit")) { *explicit_mode = PM_EDIT; *has_explicit = 1; return tn->kids[1]; }
    if (!strcmp(h, "take")) { *explicit_mode = PM_TAKE; *has_explicit = 1; return tn->kids[1]; }
  }
  return tn;
}

static Type *resolve_param_type(Module *mod, Node *type_node, TypeEnv *env,
                                ParamMode *out_mode, Type **out_base) {
  ParamMode em; int has = 0;
  Node *inner = param_type_unwrap(type_node, &em, &has);
  Type *base = resolve_type_node(mod, inner, env);
  if (out_base) *out_base = base;
  ParamMode mode;
  if (has) mode = em;
  else mode = type_is_copy(base) ? PM_OWNED : PM_VIEW;
  /* Views of immutable Copy values are value reads (and closure types erase
     the redundant view mode); non-Copy values keep true borrow semantics. */
  if (mode == PM_VIEW && !type_is_viewish(base) && type_is_copy(base))
    mode = PM_OWNED;
  if (out_mode) *out_mode = mode;
  return base;
}

static VarMode var_mode_from_param(ParamMode m) {
  switch (m) {
    case PM_VIEW: return V_VIEW;
    case PM_EDIT: return V_EDIT;
    case PM_TAKE: return V_TAKE;
    default: return V_OWNED;
  }
}

static Type *var_value_type_for_param(ParamMode m, Type *base) {
  if (m == PM_VIEW) return type_view(base);
  if (m == PM_EDIT) return type_edit(base);
  return base;
}

static void fill_inst_from_cane(FuncInst *fn, Node *cane_node, Module *mod) {
  char *name = NULL; char **tp = NULL; int ntp = 0;
  ParamSpec *params = NULL; int nparams = 0; Node *ret = NULL; Node **body = NULL; int nbody = 0; Loc loc;
  parse_cane_node(cane_node, &name, &tp, &ntp, &params, &nparams, &ret, &body, &nbody, &loc, 0, NULL);
  fn->name = name ? name : xstrdup("<lambda>");
  fn->mod = mod;
  fn->params = params;
  fn->nparams = nparams;
  fn->ret_node = ret;
  fn->body = body;
  fn->nbody = nbody;
  if (tp) {
    fn->tparams = tp;
    fn->ntparams = ntp;
  }
}

static void resolve_func_sig_with_env(FuncInst *fn, TypeEnv *extra) {
  if (fn->sig_ready) return;
  fn->sig_ready = 1;
  TypeEnv env = {0};
  for (int i = 0; i < fn->ntparams; i++) {
    env_set(&env, fn->tparams[i], fn->targs && i < fn->ntparams ? fn->targs[i] : NULL);
  }
  if (extra) {
    for (int i = 0; i < extra->n; i++) env_set(&env, extra->names[i], extra->types[i]);
  }
  if (fn->self_type) env_set(&env, "Self", fn->self_type);
  fn->param_modes = xcalloc((size_t)(fn->nparams ? fn->nparams : 1), sizeof(ParamMode));
  fn->param_types = xcalloc((size_t)(fn->nparams ? fn->nparams : 1), sizeof(Type *));
  fn->param_vars = xcalloc((size_t)(fn->nparams ? fn->nparams : 1), sizeof(Var *));
  for (int i = 0; i < fn->nparams; i++) {
    ParamMode mode; Type *base;
    resolve_param_type(fn->mod, fn->params[i].type_node, &env, &mode, &base);
    fn->param_modes[i] = mode;
    fn->param_types[i] = base;
    Var *v = var_new(fn, fn->params[i].name, var_value_type_for_param(mode, base),
                     var_mode_from_param(mode));
    v->is_param = 1;
    v->is_mutable = (mode == PM_EDIT);
    if (mode == PM_VIEW || mode == PM_EDIT) v->is_view_root = 1;
    fn->param_vars[i] = v;
  }
  fn->ret_type = resolve_type_node(fn->mod, fn->ret_node, &env);
  free(env.names); free(env.types);
}

static void resolve_func_sig(FuncInst *fn) {
  resolve_func_sig_with_env(fn, NULL);
}

static FuncInst *get_func_instance(FuncDecl *decl, Type **targs, int ntargs, Loc loc) {
  for (int i = 0; i < decl->ninstances; i++) {
    FuncInst *fn = decl->instances[i];
    int same = 1;
    for (int j = 0; j < decl->ntparams; j++) {
      Type *a = j < fn->ntparams ? fn->targs[j] : NULL;
      Type *b = j < ntargs ? targs[j] : NULL;
      if (!type_same(a, b)) { same = 0; break; }
    }
    if (same) return fn;
  }
  FuncInst *fn = inst_new(decl->mod);
  fn->name = xstrdup(decl->name);
  fn->mod = decl->mod;
  fn->decl = decl;
  fn->tparams = decl->tparams;
  fn->ntparams = decl->ntparams;
  if (ntargs) {
    fn->targs = xmalloc(sizeof(Type *) * (size_t)ntargs);
    for (int i = 0; i < ntargs; i++) fn->targs[i] = targs[i];
  }
  fn->params = decl->params;
  fn->nparams = decl->nparams;
  fn->ret_node = decl->ret_node;
  fn->body = decl->body;
  fn->nbody = decl->nbody;
  fn->is_extern = decl->is_extern;
  fn->extern_name = decl->extern_name;
  decl->instances = xrealloc(decl->instances, sizeof(FuncInst *) * (size_t)(decl->ninstances + 1));
  decl->instances[decl->ninstances++] = fn;
  register_inst(fn);
  resolve_func_sig(fn);
  (void)loc;
  return fn;
}

/* Resolve an implementation target pattern against a concrete type. */
static void match_type_pattern(Module *mod, Node *pat, Type *concrete, TypeEnv *env,
                               char **tparams, int ntparams, Loc loc) {
  concrete = type_resolve(concrete);
  if (pat->kind == N_SYM) {
    const char *s = pat->str;
    if (sym_in_list(tparams, ntparams, s)) {
      Type *prev = env_get(env, s);
      if (prev) type_unify(prev, concrete, loc, "generic implementation");
      else env_set(env, s, concrete);
      return;
    }
    if (!strcmp(s, "Int")) { if (concrete->kind != TY_INT) die_loc(loc, "implementation type mismatch"); return; }
    if (!strcmp(s, "U64")) { if (concrete->kind != TY_U64) die_loc(loc, "implementation type mismatch"); return; }
    if (!strcmp(s, "Bool")) { if (concrete->kind != TY_BOOL) die_loc(loc, "implementation type mismatch"); return; }
    if (!strcmp(s, "Float")) { if (concrete->kind != TY_FLOAT) die_loc(loc, "implementation type mismatch"); return; }
    if (!strcmp(s, "Char")) { if (concrete->kind != TY_CHAR) die_loc(loc, "implementation type mismatch"); return; }
    if (!strcmp(s, "Text")) { if (concrete->kind != TY_TEXT) die_loc(loc, "implementation type mismatch"); return; }
    if (!strcmp(s, "()") || !strcmp(s, "Unit")) { if (concrete->kind != TY_UNIT) die_loc(loc, "implementation type mismatch"); return; }
    Blueprint *bp = module_find_bp(mod, s);
    if (!bp) bp = lookup_bp(mod, s, loc);
    if ((concrete->kind != TY_RECORD && concrete->kind != TY_CHOICE) || concrete->bp != bp)
      die_loc(loc, "implementation type mismatch");
    return;
  }
  if (pat->kind == N_LIST && pat->nkids == 0) {
    if (concrete->kind != TY_UNIT) die_loc(loc, "implementation type mismatch");
    return;
  }
  if (pat->kind != N_LIST || pat->nkids == 0 || pat->kids[0]->kind != N_SYM)
    die_loc(pat->loc, "malformed implementation type");
  const char *h = pat->kids[0]->str;
  if (!strcmp(h, "List")) {
    if (concrete->kind != TY_LIST || pat->nkids != 2) die_loc(loc, "implementation type mismatch");
    match_type_pattern(mod, pat->kids[1], concrete->elem, env, tparams, ntparams, loc);
    return;
  }
  if (!strcmp(h, "view") || !strcmp(h, "edit") || !strcmp(h, "take")) {
    if (pat->nkids != 2) die_loc(loc, "implementation type mismatch");
    match_type_pattern(mod, pat->kids[1], concrete, env, tparams, ntparams, loc);
    return;
  }
  Blueprint *bp = module_find_bp(mod, h);
  if (!bp) bp = lookup_bp(mod, h, loc);
  if ((concrete->kind != TY_RECORD && concrete->kind != TY_CHOICE) || concrete->bp != bp)
    die_loc(loc, "implementation type mismatch");
  int nargs = pat->nkids - 1;
  if (nargs != concrete->ntargs) die_loc(loc, "implementation type argument mismatch");
  for (int i = 0; i < nargs; i++)
    match_type_pattern(mod, pat->kids[1 + i], concrete->targs[i], env, tparams, ntparams, loc);
}

static void collect_impl_type_params(Module *mod, Node *n, char ***arr, int *cnt) {
  if (!n) return;
  if (n->kind == N_SYM) {
    const char *s = n->str;
    if (!strcmp(s, "Int") || !strcmp(s, "U64") || !strcmp(s, "Bool") ||
        !strcmp(s, "Float") || !strcmp(s, "Char") || !strcmp(s, "Text") ||
        !strcmp(s, "List") || !strcmp(s, "Cane") || !strcmp(s, "view") ||
        !strcmp(s, "edit") || !strcmp(s, "take") || !strcmp(s, "Self") ||
        !strcmp(s, "Unit") || strchr(s, '.')) return;
    if (try_lookup_bp(mod, s)) return;
    if (!sym_in_list(*arr, *cnt, s)) mod_add_name(arr, cnt, s);
    return;
  }
  if (n->kind == N_LIST)
    for (int i = 0; i < n->nkids; i++) collect_impl_type_params(mod, n->kids[i], arr, cnt);
}

static void validate_impl(Impl *im) {
  if (im->validated) return;
  im->validated = 1;
  if (!im->contract) {
    im->contract = lookup_contract(im->mod, im->contract_name, im->loc);
  }
}

static void program_prepare_impls(Program *prog) {
  /* First resolve contract pointers, infer generic impl parameters, and mark Copy targets. */
  for (int m = 0; m < prog->nmodules; m++) {
    Module *mod = prog->modules[m];
    for (int i = 0; i < mod->nimps; i++) {
      Impl *im = mod->impls[i];
      im->tparams = NULL;
      im->ntparams = 0;
      collect_impl_type_params(mod, im->target_node, &im->tparams, &im->ntparams);
      validate_impl(im);
      if (im->contract->builtin_kind == 1) {
        if (im->target_node->kind == N_SYM) {
          Blueprint *bp = module_find_bp(mod, im->target_node->str);
          if (!bp) bp = lookup_bp(mod, im->target_node->str, im->target_node->loc);
          bp->is_copy = 1;
        } else if (im->target_node->kind == N_LIST && im->target_node->nkids > 0 &&
                   im->target_node->kids[0]->kind == N_SYM) {
          Blueprint *bp = module_find_bp(mod, im->target_node->kids[0]->str);
          if (!bp) bp = lookup_bp(mod, im->target_node->kids[0]->str, im->target_node->kids[0]->loc);
          bp->is_copy = 1;
        }
      }
    }
  }
  /* Then validate Copy fields and required methods. */
  for (int m = 0; m < prog->nmodules; m++) {
    Module *mod = prog->modules[m];
    for (int i = 0; i < mod->nimps; i++) {
      Impl *im = mod->impls[i];
      if (im->contract->builtin_kind == 1) {
        if (im->ntparams == 0) {
          Type *tt = resolve_type_node(mod, im->target_node, NULL);
          if (tt->kind == TY_RECORD) {
            for (int f = 0; f < tt->nfields; f++) {
              if (!type_is_copy(tt->fields[f].type))
                die_loc(im->loc, "cannot implement Copy for %s: field '%s' is not Copy",
                        tt->bp->name, tt->fields[f].name);
            }
          } else if (tt->kind == TY_CHOICE) {
            for (int v = 0; v < tt->nvariants; v++)
              for (int f = 0; f < tt->variants[v].nfields; f++)
                if (!type_is_copy(tt->variants[v].fields[f].type))
                  die_loc(im->loc, "cannot implement Copy for %s: variant '%s' field '%s' is not Copy",
                          tt->bp->name, tt->variants[v].name, tt->variants[v].fields[f].name);
          }
        }
      } else {
        /* Check every required contract method is supplied. */
        for (int j = 0; j < im->contract->nmethods; j++) {
          ContractMethod *cm = &im->contract->methods[j];
          if (cm->has_default) continue;
          int found = 0;
          for (int k = 0; k < im->nmethods; k++) {
            Node *cn = im->methods[k].cane_node;
            /* method name is first symbol after cane */
            if (cn->nkids > 1 && cn->kids[1]->kind == N_SYM && !strcmp(cn->kids[1]->str, cm->name)) {
              found = 1; break;
            }
          }
          if (!found)
            die_loc(im->loc, "implementation of %s for type is missing required method '%s'",
                    im->contract->name, cm->name);
        }
      }
    }
  }
  /* Builtin prelude types */
  if (prog->prelude_mod) {
    prog->bp_problem = module_find_bp(prog->prelude_mod, "Problem");
    prog->bp_outcome = module_find_bp(prog->prelude_mod, "Outcome");
    prog->bp_maybe = module_find_bp(prog->prelude_mod, "Maybe");
    prog->bp_ordering = module_find_bp(prog->prelude_mod, "Ordering");
    if (prog->bp_problem) prog->problem_type = instantiate_bp(prog->bp_problem, NULL, 0);
  }
}

static ContractMethod *contract_find_method(Contract *c, const char *name) {
  for (int i = 0; i < c->nmethods; i++)
    if (!strcmp(c->methods[i].name, name)) return &c->methods[i];
  return NULL;
}

static int find_method_contract(Contract **out, ContractMethod **outm, Module *mod,
                                const char *name, Loc loc, int complain) {
  Module *mods[4];
  int nmods = 0;
  mods[nmods++] = mod;
  for (int i = 0; i < mod->nuses; i++) {
    Module *tm = program_find_module(g_prog, mod->uses[i].module_name);
    if (tm && tm != mod) mods[nmods < 4 ? nmods++ : 3] = tm;
    if (nmods >= 4) break;
  }
  if (g_prog->prelude_mod && nmods < 4) mods[nmods++] = g_prog->prelude_mod;
  for (int k = 0; k < nmods; k++) {
    for (int i = 0; i < mods[k]->ncontracts; i++) {
      ContractMethod *m = contract_find_method(mods[k]->contracts[i], name);
      if (m) { *out = mods[k]->contracts[i]; *outm = m; return 1; }
    }
  }
  for (int k = 0; k < g_prog->nmodules; k++) {
    for (int i = 0; i < g_prog->modules[k]->ncontracts; i++) {
      ContractMethod *m = contract_find_method(g_prog->modules[k]->contracts[i], name);
      if (m) { *out = g_prog->modules[k]->contracts[i]; *outm = m; return 1; }
    }
  }
  if (complain) die_loc(loc, "unknown function/contract method '%s'", name);
  return 0;
}

typedef struct ImplMatch {
  Impl *impl;
  TypeEnv env;
  Type *contract_arg_types[8];
  int ncontract_args;
} ImplMatch;

static int match_impl_for_contract(Contract *c, Type *target, ImplMatch *out, Loc loc) {
  target = type_resolve(target);
  for (int m = 0; m < g_prog->nmodules; m++) {
    Module *mod = g_prog->modules[m];
    for (int i = 0; i < mod->nimps; i++) {
      Impl *im = mod->impls[i];
      validate_impl(im);
      if (im->contract != c) continue;
      TypeEnv env = {0};
      /* quick structural test without fatal errors: use a probe by resolving pattern
         into a fresh TypeEnv and catching mismatch is hard; check blueprint/kind first. */
      int plausible = 1;
      Type *ct = target;
      Node *tn = im->target_node;
      if (tn->kind == N_SYM) {
        const char *s = tn->str;
        if (sym_in_list(im->tparams, im->ntparams, s)) plausible = 1;
        else if (!strcmp(s, "Int")) plausible = (ct->kind == TY_INT);
        else if (!strcmp(s, "U64")) plausible = (ct->kind == TY_U64);
        else if (!strcmp(s, "Bool")) plausible = (ct->kind == TY_BOOL);
        else if (!strcmp(s, "Float")) plausible = (ct->kind == TY_FLOAT);
        else if (!strcmp(s, "Char")) plausible = (ct->kind == TY_CHAR);
        else if (!strcmp(s, "Text")) plausible = (ct->kind == TY_TEXT);
        else {
          Blueprint *bp = module_find_bp(mod, s);
          if (!bp) { Contract *dummy; ContractMethod *dm; (void)dummy; (void)dm; }
          if (!bp) bp = module_find_bp(g_prog->prelude_mod, s);
          plausible = bp && (ct->kind == TY_RECORD || ct->kind == TY_CHOICE) && ct->bp == bp;
        }
      } else if (tn->kind == N_LIST && tn->nkids > 0 && tn->kids[0]->kind == N_SYM) {
        const char *h = tn->kids[0]->str;
        if (!strcmp(h, "List")) plausible = (ct->kind == TY_LIST);
        else {
          Blueprint *bp = module_find_bp(mod, h);
          if (!bp) bp = module_find_bp(g_prog->prelude_mod, h);
          plausible = bp && (ct->kind == TY_RECORD || ct->kind == TY_CHOICE) && ct->bp == bp &&
                      (tn->nkids - 1 == ct->ntargs);
        }
      }
      if (!plausible) continue;
      /* now perform the real matching; if it fails, skip this impl by using a nonfatal copy */
      match_type_pattern(mod, tn, ct, &env, im->tparams, im->ntparams, im->loc);
      /* contract type args, e.g. (Error-From Problem) */
      if (im->contract_node && im->contract_node->kind == N_LIST && im->contract_node->nkids > 1 && c->ntparams) {
        TypeEnv cenv = {0};
        for (int a = 0; a < c->ntparams && a + 1 < im->contract_node->nkids; a++) {
          Type *at = resolve_type_node(mod, im->contract_node->kids[a + 1], &env);
          env_set(&cenv, c->tparams[a], at);
          if (out && a < 8) out->contract_arg_types[a] = at;
        }
        if (out) out->ncontract_args = c->ntparams;
        free(cenv.names); free(cenv.types);
      }
      if (out) {
        out->impl = im;
        out->env = env;
      } else {
        free(env.names); free(env.types);
      }
      return 1;
    }
  }
  (void)loc;
  return 0;
}

static FuncInst *get_method_instance(Contract *c, ContractMethod *m, Impl *im,
                                     Type *self_type, TypeEnv *impl_env, Loc loc) {
  /* Find cached instance. */
  for (int i = 0; i < g_nmethod_insts; i++) {
    FuncInst *fi = g_method_insts[i];
    if (fi->method_contract == c && fi->method == m && fi->impl == im &&
        type_same(fi->self_type, self_type))
      return fi;
  }
  FuncInst *fn = inst_new(im ? im->mod : c->mod);
  fn->name = xstrdup(m->name);
  fn->method_contract = c;
  fn->method = m;
  fn->impl = im;
  fn->self_type = self_type;
  fn->is_method = 1;
  fn->parent = NULL;
  TypeEnv env = {0};
  if (impl_env) {
    for (int i = 0; i < impl_env->n; i++) env_set(&env, impl_env->names[i], impl_env->types[i]);
  }
  env_set(&env, "Self", self_type);
  if (im) {
    for (int i = 0; i < im->ntparams; i++) {
      Type *t = env_get(&env, im->tparams[i]);
      if (!t) t = impl_env ? env_get(impl_env, im->tparams[i]) : NULL;
      fn->tparams = xrealloc(fn->tparams, sizeof(char *) * (size_t)(fn->ntparams + 1));
      fn->targs = xrealloc(fn->targs, sizeof(Type *) * (size_t)(fn->ntparams + 1));
      fn->tparams[fn->ntparams] = im->tparams[i];
      fn->targs[fn->ntparams] = t ? t : type_var(im->tparams[i], NULL);
      fn->ntparams++;
    }
    /* find impl method */
    Node *cane = NULL;
    for (int i = 0; i < im->nmethods; i++) {
      Node *cn = im->methods[i].cane_node;
      if (cn->nkids > 1 && cn->kids[1]->kind == N_SYM && !strcmp(cn->kids[1]->str, m->name)) {
        cane = cn; break;
      }
    }
    if (cane) {
      fill_inst_from_cane(fn, cane, im->mod);
      fn->mod = im->mod;
    } else {
      /* use contract default */
      fn->mod = c->mod;
      fn->params = m->params;
      fn->nparams = m->nparams;
      fn->ret_node = m->ret_node;
      fn->body = m->body;
      fn->nbody = m->nbody;
    }
  } else {
    fn->mod = c->mod;
    fn->params = m->params;
    fn->nparams = m->nparams;
    fn->ret_node = m->ret_node;
    fn->body = m->body;
    fn->nbody = m->nbody;
  }
  /* fn->mod must be source module, but type names in impl method refer to impl's imports;
     env contains Self and impl tparams.  resolve_func_sig uses fn->mod. */
  fn->sig_ready = 0;
  resolve_func_sig_with_env(fn, &env);
  free(env.names); free(env.types);
  g_method_insts = xrealloc(g_method_insts, sizeof(FuncInst *) * (size_t)(g_nmethod_insts + 1));
  g_method_insts[g_nmethod_insts++] = fn;
  register_inst(fn);
  (void)loc;
  return fn;
}

/* ------------------------------------------------------------------ */
/* Soft name lookups                                                   */
/* ------------------------------------------------------------------ */

static Blueprint *try_lookup_bp(Module *ctx, const char *name) {
  Module *pm = NULL; const char *rest = NULL;
  if (split_module_alias(ctx, name, &pm, &rest)) {
    Blueprint *bp = module_find_bp(pm, rest);
    return (bp && module_exports(pm, rest)) ? bp : NULL;
  }
  Blueprint *bp = module_find_bp(ctx, name);
  if (bp) return bp;
  for (int i = 0; i < ctx->nuses; i++) {
    UseDecl *u = &ctx->uses[i];
    if (u->alias || !strcmp(u->module_name, "Prelude")) continue;
    for (int j = 0; j < u->nnames; j++) {
      if (!strcmp(u->names[j], name)) {
        Module *tm = program_find_module(g_prog, u->module_name);
        if (tm && module_exports(tm, name)) {
          Blueprint *b = module_find_bp(tm, name);
          if (b) return b;
        }
      }
    }
  }
  if (g_prog->prelude_mod && g_prog->prelude_mod != ctx &&
      module_exports(g_prog->prelude_mod, name)) {
    Blueprint *b = module_find_bp(g_prog->prelude_mod, name);
    if (b) return b;
  }
  return NULL;
}

static VariantRef *try_lookup_variant(Module *ctx, const char *name) {
  return lookup_variant(ctx, name, (Loc){ctx->path, 0, 0}, 0);
}

static FuncDecl *try_lookup_func(Module *ctx, const char *name) {
  return lookup_func(ctx, name, (Loc){ctx->path, 0, 0}, 0);
}

static int lookup_builtin_name(const char *name) {
  static const char *names[] = {
    "+", "-", "*", "/", "%", "<", "<=", ">", ">=", "==", "!=",
    "and", "or", "not", "&", "|", "^", "<<", ">>", "min", "max", "abs",
    "int->text", "float->text", "parse-int", "parse-float", "char-code", "text-from-char",
    "text-concat", "text-len", "text-slice", "text-starts-with",
    "text-ends-with", "text-contains", "text-split", "text-trim", "read-text!", "empty?",
    "list", "len", "at", "push!", "pop!", "clear!", "clone", "set-at!",
    "range", "format", "println", "assert", "panic", "write-text!",
    "read-file", "write-file", "spawn", "await", "problem", "with-context",
    "__token-new", "__token-cancel!", "__token-cancelled?",
    "unchecked-add", "unchecked-mul", "args", "system", "list-dir",
    "env-get", "monotonic-ms", "monotonic-us", "unix-ms", "sleep-ms",
    "library-load", "library-symbol", "library-call1", "library-call",
    "text-from-bytes", "text-to-bytes", NULL
  };
  for (int i = 0; names[i]; i++) if (!strcmp(names[i], name)) return 1;
  return 0;
}

static TypeEnv make_fn_env(FuncInst *fn) {
  TypeEnv env = {0};
  for (int i = 0; i < fn->ntparams; i++)
    env_set(&env, fn->tparams[i], fn->targs ? fn->targs[i] : NULL);
  if (fn->self_type) env_set(&env, "Self", fn->self_type);
  return env;
}

static void ensure_capture(FuncInst *current, Var *v) {
  if (!current || v->owner == current) return;
  inst_add_capture(current, v);
  if (current->parent && v->owner != current->parent) {
    /* Current is a closure nested inside current->parent; the parent also needs to capture v. */
    if (v->owner != current->parent)
      ensure_capture(current->parent, v);
  }
  v->is_captured = 1;
}

static int lvalue_is_mutable(E *e);
static E *make_addr_expr(E *inner, ParamMode mode, Loc loc, Type *base);

static E *coerce_expr(E *e, Type *expected, Loc loc, int allow_view_sink, const char *ctx) {
  if (!expected) return e;
  Type *et = type_resolve(e->ty);
  Type *xt = type_resolve(expected);
  if (!et || !xt) return e;
  if (et->kind == TY_NEVER) return e;
  if (xt->kind == TY_VAR) {
    type_unify(et, xt, loc, ctx);
    return e;
  }
  if (et->kind == TY_VAR) {
    type_unify(et, xt, loc, ctx);
    return e;
  }
  if (et->kind == TY_VIEW || et->kind == TY_EDIT) {
    Type *inner = type_resolve(et->elem);
    if (xt->kind == TY_VIEW || xt->kind == TY_EDIT) {
      type_unify(inner, type_resolve(xt->elem), loc, ctx);
      return e;
    }
    type_unify(inner, xt, loc, ctx);
    if (!type_is_copy(inner) && !allow_view_sink)
      die_loc(loc, "%s: cannot move a view into an owned value", ctx ? ctx : "ownership");
    E *d = e_unary(E_DEREF, loc, e, inner);
    return d;
  }
  if (xt->kind == TY_VIEW || xt->kind == TY_EDIT) {
    Type *inner = type_resolve(xt->elem);
    if (et->kind == TY_VIEW || et->kind == TY_EDIT) {
      type_unify(type_resolve(et->elem), inner, loc, ctx);
      return e;
    }
    type_unify(et, inner, loc, ctx);
    if (xt->kind == TY_VIEW)
      return make_addr_expr(e, PM_VIEW, loc, inner);
    if (lvalue_is_mutable(e)) {
      E *addr = e_unary(E_ADDR, loc, e, type_edit(inner));
      addr->addr_mode = 1;
      return addr;
    }
    die_loc(loc, "%s: edit value requires a mutable place", ctx ? ctx : "ownership");
  }
  type_unify(et, xt, loc, ctx);
  return e;
}

static int lvalue_is_mutable(E *e) {
  if (!e) return 0;
  if (e->kind == E_VAR) {
    Var *v = e->var;
    return v->is_mutable || v->mode == V_EDIT;
  }
  if (e->kind == E_GET) return lvalue_is_mutable(e->a);
  if (e->kind == E_DEREF) return lvalue_is_mutable(e->a);
  if (e->kind == E_ADDR) return e->addr_mode == 0 || lvalue_is_mutable(e->a);
  return 0;
}

static E *make_addr_expr(E *inner, ParamMode mode, Loc loc, Type *base) {
  E *addr = e_unary(E_ADDR, loc, inner, mode == PM_EDIT ? type_edit(base) : type_view(base));
  addr->addr_mode = mode == PM_EDIT ? 1 : 0;
  return addr;
}

/* Prepare arguments for a concrete call signature.  This inserts address/deref
   coercions and unifies the argument types. */
static void prepare_call_args(FuncInst *callee, E **args, int nargs, Loc loc) {
  if (nargs != callee->nparams)
    die_loc(loc, "call to %s expects %d arguments, got %d",
            callee->name ? callee->name : "<function>", callee->nparams, nargs);
  for (int i = 0; i < nargs; i++) {
    Type *base = type_resolve(callee->param_types[i]);
    ParamMode mode = callee->param_modes[i];
    E *arg = args[i];
    Type *at = type_resolve(arg->ty);
    if (mode == PM_VIEW || mode == PM_EDIT) {
      if (at->kind == TY_VIEW || at->kind == TY_EDIT) {
        type_unify(type_resolve(at->elem), base, loc, "argument type");
        /* keep pointer value; if mode mismatch edit/view on record/edit allowed for view from edit?
           treat as compatible pointer */
        if (mode == PM_EDIT && at->kind != TY_EDIT && !type_is_copy(base))
          die_loc(loc, "edit parameter requires a mutable place");
        if (mode == PM_EDIT && arg->kind == E_VAR && !lvalue_is_mutable(arg))
          die_loc(loc, "edit parameter requires a mutable place");
      } else {
        /* Need a place; rvalues are allowed for view parameters (stored in a temp slot),
           but edit requires an lvalue place. */
        if (mode == PM_EDIT) {
          if (!lvalue_is_mutable(arg))
            die_loc(loc, "edit parameter requires a mutable place");
        }
        type_unify(at, base, loc, "argument type");
        args[i] = make_addr_expr(arg, mode, loc, base);
      }
    } else {
      /* owned / take */
      if (at->kind == TY_VIEW || at->kind == TY_EDIT) {
        Type *inner = type_resolve(at->elem);
        type_unify(inner, base, loc, "argument type");
        if (!type_is_copy(inner))
          die_loc(loc, "cannot pass a view to a take/owned parameter");
        args[i] = e_unary(E_DEREF, loc, arg, inner);
      } else {
        type_unify(at, base, loc, "argument type");
      }
    }
  }
}

/* ------------------------------------------------------------------ */
/* Patterns and exhaustiveness                                         */
/* ------------------------------------------------------------------ */

static Pat *pat_new(PatKind k, Loc loc, Type *t) {
  Pat *p = xcalloc(1, sizeof(Pat));
  p->kind = k;
  p->loc = loc;
  p->type = t;
  p->slot = -1;
  return p;
}

static Pat *elab_pattern(FuncInst *fn, Node *n, Type *subject_ty, Scope *sc) {
  Type *st = type_resolve(type_base(subject_ty));
  if (!n) die_loc(fn->ret_node ? fn->ret_node->loc : (Loc){fn->mod->path, 0, 0}, "missing pattern");
  if (n->kind == N_SYM) {
    if (!strcmp(n->str, "_")) return pat_new(PK_WILD, n->loc, st);
    if (!strcmp(n->str, "true") || !strcmp(n->str, "false")) {
      if (st->kind != TY_BOOL) die_loc(n->loc, "boolean pattern for non-Bool match");
      Pat *p = pat_new(PK_BOOL, n->loc, st);
      p->bval = !strcmp(n->str, "true");
      return p;
    }
    /* bind */
    Var *v = var_new(fn, n->str, st, V_OWNED);
    v->is_mutable = 0;
    v->is_local_decl = 1;
    scope_add(sc, n->str, v);
    Pat *p = pat_new(PK_BIND, n->loc, st);
    p->var = v;
    return p;
  }
  if (n->kind == N_INT) {
    if (st->kind != TY_INT && st->kind != TY_U64)
      die_loc(n->loc, "integer pattern for non-integer match");
    Pat *p = pat_new(PK_INT, n->loc, st);
    p->ival = (int)n->ival;
    return p;
  }
  if (n->kind == N_UINT) {
    if (st->kind != TY_U64 && st->kind != TY_INT)
      die_loc(n->loc, "integer pattern for non-integer match");
    Pat *p = pat_new(PK_INT, n->loc, st);
    p->ival = (int)n->ival;
    return p;
  }
  if (n->kind != N_LIST || n->nkids == 0 || n->kids[0]->kind != N_SYM)
    die_loc(n->loc, "malformed pattern");
  const char *h = n->kids[0]->str;
  if (!strcmp(h, "or")) {
    Pat *p = pat_new(PK_OR, n->loc, st);
    p->nkids = n->nkids - 1;
    p->kids = xcalloc((size_t)(p->nkids ? p->nkids : 1), sizeof(Pat *));
    for (int i = 1; i < n->nkids; i++)
      p->kids[i - 1] = elab_pattern(fn, n->kids[i], st, sc);
    return p;
  }
  if (st->kind == TY_CHOICE) {
    for (int vi = 0; vi < st->nvariants; vi++) {
      Variant *v = &st->variants[vi];
      if (!strcmp(v->name, h)) {
        int nfields = n->nkids - 1;
        if (nfields != v->nfields)
          die_loc(n->loc, "pattern for %s expects %d fields, got %d", v->name, v->nfields, nfields);
        Pat *p = pat_new(PK_VARIANT, n->loc, st);
        p->variant_tag = vi;
        p->nkids = nfields;
        p->kids = xcalloc((size_t)(nfields ? nfields : 1), sizeof(Pat *));
        for (int i = 0; i < nfields; i++)
          p->kids[i] = elab_pattern(fn, n->kids[i + 1], type_resolve(v->fields[i].type), sc);
        return p;
      }
    }
  }
  if (st->kind == TY_RECORD) {
    Blueprint *bp = st->bp;
    if (bp && !strcmp(bp->name, h)) {
      int nfields = n->nkids - 1;
      if (nfields != st->nfields)
        die_loc(n->loc, "pattern for %s expects %d fields, got %d", bp->name, st->nfields, nfields);
      Pat *p = pat_new(PK_RECORD, n->loc, st);
      p->nkids = nfields;
      p->kids = xcalloc((size_t)(nfields ? nfields : 1), sizeof(Pat *));
      for (int i = 0; i < nfields; i++)
        p->kids[i] = elab_pattern(fn, n->kids[i + 1], type_resolve(st->fields[i].type), sc);
      return p;
    }
  }
  die_loc(n->loc, "pattern constructor '%s' does not match type %s", h, type_name(st));
  return NULL;
}

typedef struct PatList { Pat **items; int n; } PatList;

static void pat_flatten(Pat *p, PatList *out) {
  if (!p) return;
  if (p->kind == PK_OR) {
    for (int i = 0; i < p->nkids; i++) pat_flatten(p->kids[i], out);
    return;
  }
  out->items = xrealloc(out->items, sizeof(Pat *) * (size_t)(out->n + 1));
  out->items[out->n++] = p;
}

static int pats_cover_type(Pat **pats, int npats, Type *type, int depth);

static int pats_cover_type(Pat **pats, int npats, Type *type, int depth) {
  if (depth > 64) return 1;
  type = type_resolve(type);
  if (!type) return 1;
  for (int i = 0; i < npats; i++) {
    if (pats[i]->kind == PK_WILD || pats[i]->kind == PK_BIND) return 1;
  }
  if (npats == 0) return 0;
  if (type->kind == TY_BOOL) {
    int has_t = 0, has_f = 0;
    for (int i = 0; i < npats; i++) {
      if (pats[i]->kind == PK_BOOL) {
        if (pats[i]->bval) has_t = 1; else has_f = 1;
      }
    }
    return has_t && has_f;
  }
  if (type->kind == TY_UNIT) {
    for (int i = 0; i < npats; i++) {
      /* unit pattern is () which parser gives empty list; handle as variant? */
    }
    return 0;
  }
  if (type->kind == TY_CHOICE) {
    for (int vi = 0; vi < type->nvariants; vi++) {
      Variant *v = &type->variants[vi];
      int subn = v->nfields < 64 ? v->nfields : 64;
      PatList sub[64];
      for (int k = 0; k < subn; k++) { sub[k].items = NULL; sub[k].n = 0; }
      int found = 0;
      for (int i = 0; i < npats; i++) {
        if (pats[i]->kind == PK_VARIANT && pats[i]->variant_tag == vi) {
          found = 1;
          for (int k = 0; k < subn && k < pats[i]->nkids; k++) {
            PatList flat = {0};
            pat_flatten(pats[i]->kids[k], &flat);
            for (int f = 0; f < flat.n; f++) {
              sub[k].items = xrealloc(sub[k].items, sizeof(Pat *) * (size_t)(sub[k].n + 1));
              sub[k].items[sub[k].n++] = flat.items[f];
            }
            free(flat.items);
          }
        }
      }
      if (!found) {
        for (int k = 0; k < subn; k++) free(sub[k].items);
        return 0;
      }
      int all_ok = 1;
      for (int k = 0; k < subn; k++) {
        if (!pats_cover_type(sub[k].items, sub[k].n, v->fields[k].type, depth + 1)) all_ok = 0;
      }
      for (int k = 0; k < subn; k++) free(sub[k].items);
      if (!all_ok) return 0;
    }
    return 1;
  }
  if (type->kind == TY_RECORD) {
    int found_rec = 0;
    for (int i = 0; i < npats; i++) if (pats[i]->kind == PK_RECORD) found_rec = 1;
    if (!found_rec) return 0;
    int nf = type->nfields < 64 ? type->nfields : 64;
    PatList sub[64];
    for (int k = 0; k < nf; k++) { sub[k].items = NULL; sub[k].n = 0; }
    for (int i = 0; i < npats; i++) {
      if (pats[i]->kind != PK_RECORD) continue;
      for (int k = 0; k < nf && k < pats[i]->nkids; k++) {
        PatList flat = {0};
        pat_flatten(pats[i]->kids[k], &flat);
        for (int f = 0; f < flat.n; f++) {
          sub[k].items = xrealloc(sub[k].items, sizeof(Pat *) * (size_t)(sub[k].n + 1));
          sub[k].items[sub[k].n++] = flat.items[f];
        }
        free(flat.items);
      }
    }
    int all_ok = 1;
    for (int k = 0; k < nf; k++) {
      if (!pats_cover_type(sub[k].items, sub[k].n, type->fields[k].type, depth + 1)) all_ok = 0;
    }
    for (int k = 0; k < nf; k++) free(sub[k].items);
    if (!all_ok) return 0;
    return 1;
  }
  /* ints, text, char: only wildcard/binding can cover */
  (void)pats;
  return 0;
}

/* ------------------------------------------------------------------ */
/* Elaborator                                                          */
/* ------------------------------------------------------------------ */

static E *elab_lambda(FuncInst *outer, Node *n, Type *expected, Scope *scope);
static void elaborate_func(FuncInst *fn);
static void elaborate_consts(Program *prog);
static E *elab_expr(FuncInst *fn, Node *n, Type *expected, Scope *scope);
static E *elab_builtin(FuncInst *fn, const char *name, Node *n, Type *expected, Scope *scope);
static E *elab_function_call(FuncInst *fn, FuncDecl *decl, Node *n, Type *expected, Scope *scope);
static int result_view_mismatch(Type *ret, Type *expected);

static E *elab_do_sequence(FuncInst *fn, Node **items, int nitems, Type *expected, Scope *scope) {
  E *e = e_new(E_DO, nitems > 0 ? items[0]->loc : (Loc){fn->mod->path, 0, 0}, ty_unit);
  if (nitems <= 0) return e;
  e->nargs = nitems;
  e->args = xcalloc((size_t)nitems, sizeof(E *));
  for (int i = 0; i < nitems; i++) {
    Type *ex = (i == nitems - 1) ? expected : NULL;
    e->args[i] = elab_expr(fn, items[i], ex, scope);
  }
  e->ty = e->args[nitems - 1]->ty;
  return e;
}

static void elab_let(FuncInst *fn, Node *n, Scope *scope, E **out) {
  if (!(n->nkids == 3 || n->nkids == 4))
    die_loc(n->loc, "let/var expects (name [Type] value)");
  int is_var = node_is_sym(n->kids[0], "var");
  if (n->kids[1]->kind != N_SYM) die_loc(n->loc, "binding name must be a symbol");
  const char *name = n->kids[1]->str;
  Type *ann = NULL;
  Node *val_node = NULL;
  if (n->nkids == 4) {
    TypeEnv env = make_fn_env(fn);
    ann = resolve_type_node(fn->mod, n->kids[2], &env);
    free(env.names); free(env.types);
    val_node = n->kids[3];
  } else {
    val_node = n->kids[2];
  }
  E *val = elab_expr(fn, val_node, ann, scope);
  if (ann) {
    val = coerce_expr(val, ann, val_node->loc, 1, "binding");
  }
  Type *vt = ann ? ann : type_resolve(val->ty);
  if (vt->kind == TY_NEVER) vt = ann ? ann : ty_unit;
  Var *v = var_new(fn, name, vt, V_OWNED);
  v->is_mutable = is_var;
  v->is_local_decl = 1;
  scope_add(scope, name, v);
  E *e = e_bin(E_LET, n->loc, val, NULL, ty_unit);
  e->var = v;
  e->is_mutable = is_var;
  *out = e;
}

static E *elab_if(FuncInst *fn, Node *n, Type *expected, Scope *scope) {
  if (n->nkids != 4) die_loc(n->loc, "if expects condition, then, else");
  E *cond = elab_expr(fn, n->kids[1], ty_bool, scope);
  cond = coerce_expr(cond, ty_bool, n->kids[1]->loc, 0, "if condition");
  Scope ts = { scope, NULL, fn, scope->loop_break, scope->loop_continue };
  Scope es = { scope, NULL, fn, scope->loop_break, scope->loop_continue };
  E *th = elab_expr(fn, n->kids[2], expected, &ts);
  E *el = elab_expr(fn, n->kids[3], expected, &es);
  Type *tt = type_resolve(th->ty), *et = type_resolve(el->ty);
  Type *res;
  if (tt->kind == TY_NEVER) res = et;
  else if (et->kind == TY_NEVER) res = tt;
  else {
    type_unify(tt, et, n->loc, "if branches");
    res = type_resolve(th->ty);
  }
  if (expected) type_unify(res, expected, n->loc, "if result");
  E *e = e_new(E_IF, n->loc, res);
  e->a = cond; e->b = th; e->c = el;
  return e;
}

static int find_field_index(Type *rect, const char *name, Type **out_type) {
  rect = type_resolve(rect);
  if (!rect) return -1;
  if (rect->kind == TY_RECORD) {
    for (int i = 0; i < rect->nfields; i++) {
      if (!strcmp(rect->fields[i].name, name)) {
        if (out_type) *out_type = type_resolve(rect->fields[i].type);
        return i;
      }
    }
  }
  return -1;
}

static E *elab_get(FuncInst *fn, Node *n, Type *expected, Scope *scope) {
  if (n->nkids != 3) die_loc(n->loc, "get expects (get value field)");
  if (n->kids[2]->kind != N_SYM) die_loc(n->kids[2]->loc, "field name must be a symbol");
  E *base = elab_expr(fn, n->kids[1], NULL, scope);
  Type *bt = type_resolve(base->ty);
  Type *rt = bt;
  if (bt->kind == TY_VIEW || bt->kind == TY_EDIT) rt = type_resolve(bt->elem);
  Type *ft = NULL;
  int idx = find_field_index(rt, n->kids[2]->str, &ft);
  if (idx < 0) die_loc(n->loc, "type %s has no field '%s' (in %s)", type_name(rt), n->kids[2]->str, fn->name ? fn->name : "<lambda>");
  E *e = e_new(E_GET, n->loc, ft);
  e->a = base;
  e->ival = idx;
  e->from_view = (bt->kind == TY_VIEW || bt->kind == TY_EDIT);
  if (expected) e->ty = coerce_expr(e, expected, n->loc, 1, "field")->ty;
  return e;
}

static E *elab_put(FuncInst *fn, Node *n, Scope *scope) {
  if (n->nkids == 3) {
    /* whole variable assignment */
    if (n->kids[1]->kind != N_SYM) die_loc(n->loc, "put! target must be a variable or field");
    FuncInst *owner = NULL;
    Var *v = scope_lookup(scope, n->kids[1]->str, &owner);
    if (!v) {
      /* Maybe target is a field path like (put! (get ...) ...)? not supported here */
      die_loc(n->loc, "unknown variable '%s'", n->kids[1]->str);
    }
    if (owner != fn) ensure_capture(fn, v);
    if (!(v->is_mutable || v->mode == V_EDIT))
      die_loc(n->loc, "cannot mutate immutable binding '%s'", v->name);
    Type *target_base = v->mode == V_EDIT ? type_resolve(v->type->elem) : type_resolve(v->type);
    E *val = elab_expr(fn, n->kids[2], target_base, scope);
    val = coerce_expr(val, target_base, n->kids[2]->loc, 0, "assignment");
    E *e = e_unary(E_ASSIGN_VAR, n->loc, val, ty_unit);
    e->var = v;
    return e;
  }
  if (n->nkids == 4) {
    if (n->kids[2]->kind != N_SYM) die_loc(n->loc, "put! field name must be a symbol");
    E *base = elab_expr(fn, n->kids[1], NULL, scope);
    if (!lvalue_is_mutable(base))
      die_loc(n->loc, "put! target is not mutable");
    Type *bt = type_resolve(base->ty);
    Type *rt = (bt->kind == TY_VIEW || bt->kind == TY_EDIT) ? type_resolve(bt->elem) : bt;
    Type *ft = NULL;
    int idx = find_field_index(rt, n->kids[2]->str, &ft);
    if (idx < 0) die_loc(n->loc, "type %s has no field '%s'", type_name(rt), n->kids[2]->str);
    E *val = elab_expr(fn, n->kids[3], ft, scope);
    val = coerce_expr(val, ft, n->kids[3]->loc, 0, "field assignment");
    E *e = e_new(E_SET_FIELD, n->loc, ty_unit);
    e->a = base;
    e->b = val;
    e->ival = idx;
    e->from_view = (bt->kind == TY_VIEW || bt->kind == TY_EDIT);
    return e;
  }
  die_loc(n->loc, "malformed put!");
  return NULL;
}

static E *elab_match(FuncInst *fn, Node *n, Type *expected, Scope *scope) {
  if (n->nkids < 2) die_loc(n->loc, "match expects subject");
  E *subject = elab_expr(fn, n->kids[1], NULL, scope);
  Type *st = type_resolve(subject->ty);
  if (st->kind == TY_VIEW || st->kind == TY_EDIT) {
    subject = e_unary(E_DEREF, subject->loc, subject, type_resolve(st->elem));
    st = type_resolve(subject->ty);
  }
  Type *res = type_var("match", NULL);
  if (expected) type_unify(res, expected, n->loc, "match result");
  E *e = e_new(E_MATCH, n->loc, res);
  e->a = subject;
  e->narms = n->nkids - 2;
  e->arms = xcalloc((size_t)(e->narms ? e->narms : 1), sizeof(MatchArm));
  PatList unguarded = {0};
  for (int i = 2; i < n->nkids; i++) {
    Node *arm = n->kids[i];
    if (arm->kind != N_LIST || arm->nkids < 2)
      die_loc(arm->loc, "match arm must be (pattern [guard] body)");
    Scope as = { scope, NULL, fn, scope->loop_break, scope->loop_continue };
    Pat *p = elab_pattern(fn, arm->kids[0], st, &as);
    E *guard = NULL;
    int bi = 1;
    if (arm->nkids >= 3 && node_list_head(arm->kids[1], "when")) {
      Node *gn = arm->kids[1];
      if (gn->nkids != 2) die_loc(gn->loc, "when guard expects one expression");
      guard = elab_expr(fn, gn->kids[1], ty_bool, &as);
      guard = coerce_expr(guard, ty_bool, gn->loc, 0, "match guard");
      bi = 2;
    }
    E *body;
    if (bi == arm->nkids - 1) body = elab_expr(fn, arm->kids[bi], res, &as);
    else {
      int nb = arm->nkids - bi;
      Node **bits = &arm->kids[bi];
      E *seq = e_new(E_DO, arm->loc, ty_unit);
      seq->nargs = nb;
      seq->args = xcalloc((size_t)nb, sizeof(E *));
      for (int j = 0; j < nb; j++)
        seq->args[j] = elab_expr(fn, bits[j], j == nb - 1 ? res : NULL, &as);
      seq->ty = seq->args[nb - 1]->ty;
      body = seq;
    }
    type_unify(body->ty, res, arm->loc, "match arm");
    e->arms[i - 2].pat = p;
    e->arms[i - 2].guard = guard;
    e->arms[i - 2].body = body;
    e->arms[i - 2].loc = arm->loc;
    if (!guard) {
      PatList flat = {0};
      pat_flatten(p, &flat);
      for (int f = 0; f < flat.n; f++) {
        unguarded.items = xrealloc(unguarded.items, sizeof(Pat *) * (size_t)(unguarded.n + 1));
        unguarded.items[unguarded.n++] = flat.items[f];
      }
      free(flat.items);
    }
  }
  if (!pats_cover_type(unguarded.items, unguarded.n, st, 0)) {
    free(unguarded.items);
    die_loc(n->loc, "non-exhaustive match on %s", type_name(st));
  }
  free(unguarded.items);
  e->ty = type_resolve(res);
  return e;
}

static E *elab_for(FuncInst *fn, Node *n, Scope *scope) {
  if (n->nkids < 4) die_loc(n->loc, "for expects pattern, iterable, body");
  E *iter = elab_expr(fn, n->kids[2], NULL, scope);
  Type *it = type_resolve(iter->ty);
  Type *base_it = (it->kind == TY_VIEW || it->kind == TY_EDIT) ? type_resolve(it->elem) : it;
  if (base_it->kind != TY_LIST)
    die_loc(n->kids[2]->loc, "for expects a List, got %s", type_name(base_it));
  if (it->kind == TY_VIEW || it->kind == TY_EDIT)
    iter = e_unary(E_DEREF, iter->loc, iter, base_it);
  E *e = e_new(E_FOR, n->loc, ty_unit);
  e->a = iter;
  e->target_loop = e;
  e->loop_result = ty_unit;
  Scope fs = { scope, NULL, fn, e, e };
  e->pat = elab_pattern(fn, n->kids[1], type_resolve(base_it->elem), &fs);
  int nb = n->nkids - 3;
  if (nb == 1) e->b = elab_expr(fn, n->kids[3], NULL, &fs);
  else {
    E *seq = e_new(E_DO, n->loc, ty_unit);
    seq->nargs = nb;
    seq->args = xcalloc((size_t)nb, sizeof(E *));
    for (int i = 0; i < nb; i++)
      seq->args[i] = elab_expr(fn, n->kids[3 + i], NULL, &fs);
    seq->ty = ty_unit;
    e->b = seq;
  }
  return e;
}

static E *elab_loop(FuncInst *fn, Node *n, Type *expected, Scope *scope) {
  Type *res = type_var("loop", NULL);
  if (expected) type_unify(res, expected, n->loc, "loop result");
  E *e = e_new(E_LOOP, n->loc, res);
  e->loop_result = res;
  e->target_loop = e;
  Scope ls = { scope, NULL, fn, e, e };
  int nb = n->nkids - 1;
  if (nb == 1) e->b = elab_expr(fn, n->kids[1], NULL, &ls);
  else {
    E *seq = e_new(E_DO, n->loc, ty_unit);
    seq->nargs = nb;
    seq->args = xcalloc((size_t)nb, sizeof(E *));
    for (int i = 0; i < nb; i++)
      seq->args[i] = elab_expr(fn, n->kids[1 + i], NULL, &ls);
    seq->ty = nb > 0 ? seq->args[nb - 1]->ty : ty_unit;
    e->b = seq;
  }
  e->ty = type_resolve(res);
  return e;
}

static E *elab_while(FuncInst *fn, Node *n, Scope *scope) {
  if (n->nkids < 3) die_loc(n->loc, "while expects condition and body");
  E *e = e_new(E_WHILE, n->loc, ty_unit);
  e->target_loop = e;
  e->loop_result = ty_unit;
  Scope ws = { scope, NULL, fn, e, e };
  e->a = coerce_expr(elab_expr(fn, n->kids[1], ty_bool, scope), ty_bool, n->kids[1]->loc, 0, "while condition");
  int nb = n->nkids - 2;
  if (nb == 1) {
    e->b = elab_expr(fn, n->kids[2], NULL, &ws);
  } else {
    E *seq = e_new(E_DO, n->loc, ty_unit);
    seq->nargs = nb;
    seq->args = xcalloc((size_t)nb, sizeof(E *));
    for (int i = 0; i < nb; i++)
      seq->args[i] = elab_expr(fn, n->kids[2 + i], NULL, &ws);
    seq->ty = ty_unit;
    e->b = seq;
  }
  return e;
}

static E *elab_break_continue(FuncInst *fn, Node *n, Type *expected, Scope *scope) {
  int is_break = node_is_sym(n->kids[0], "break");
  E *loop = is_break ? scope->loop_break : scope->loop_continue;
  if (!loop) die_loc(n->loc, "%s outside of loop", is_break ? "break" : "continue");
  (void)expected;
  if (is_break) {
    E *e = e_new(E_BREAK, n->loc, ty_never);
    e->target_loop = loop;
    if (n->nkids > 2) die_loc(n->loc, "break expects zero or one value");
    if (n->nkids == 2) {
      E *v = elab_expr(fn, n->kids[1], loop->loop_result, scope);
      v = coerce_expr(v, loop->loop_result, n->kids[1]->loc, 0, "break value");
      e->a = v;
      type_unify(v->ty, loop->loop_result, n->loc, "break value");
    } else {
      if (loop->kind == E_LOOP) {
        type_unify(ty_unit, loop->loop_result, n->loc, "break value");
        e->a = e_new(E_UNIT, n->loc, ty_unit);
      } else {
        /* while/for break has no value; nothing else required */
      }
    }
    return e;
  }
  if (n->nkids != 1) die_loc(n->loc, "continue takes no value");
  E *e = e_new(E_CONTINUE, n->loc, ty_never);
  e->target_loop = loop;
  return e;
}

static E *elab_return(FuncInst *fn, Node *n, Scope *scope) {
  if (n->nkids > 2) die_loc(n->loc, "return expects zero or one value");
  E *e = e_new(E_RETURN, n->loc, ty_never);
  if (n->nkids == 2) {
    E *v = elab_expr(fn, n->kids[1], fn->ret_type, scope);
    v = coerce_expr(v, fn->ret_type, n->kids[1]->loc, 0, "return");
    e->a = v;
  } else {
    if (type_resolve(fn->ret_type)->kind != TY_UNIT)
      die_loc(n->loc, "return with no value in non-unit function");
    e->a = e_new(E_UNIT, n->loc, ty_unit);
  }
  return e;
}

static E *elab_try(FuncInst *fn, Node *n, Scope *scope) {
  if (n->nkids != 2) die_loc(n->loc, "? expects one expression");
  E *inner = elab_expr(fn, n->kids[1], NULL, scope);
  Type *it = type_resolve(inner->ty);
  if ((it->kind != TY_RECORD && it->kind != TY_CHOICE) || !it->bp ||
      strcmp(it->bp->name, "Outcome"))
    die_loc(n->loc, "? expects an Outcome");
  Type *ok_t = NULL, *err_t = NULL;
  if (it->kind != TY_CHOICE || it->nvariants < 2)
    die_loc(n->loc, "? expects Outcome choice");
  for (int i = 0; i < it->nvariants; i++) {
    if (!strcmp(it->variants[i].name, "Ok") && it->variants[i].nfields == 1)
      ok_t = type_resolve(it->variants[i].fields[0].type);
    if (!strcmp(it->variants[i].name, "Err") && it->variants[i].nfields == 1)
      err_t = type_resolve(it->variants[i].fields[0].type);
  }
  if (!ok_t || !err_t) die_loc(n->loc, "malformed Outcome type");
  Type *rt = type_resolve(fn->ret_type);
  if ((rt->kind != TY_CHOICE) || !rt->bp || strcmp(rt->bp->name, "Outcome"))
    die_loc(n->loc, "? used in function that does not return Outcome");
  E *e = e_new(E_TRY, n->loc, ok_t);
  e->a = inner;
  e->try_target_ret = rt;
  e->b = e_new(E_UNIT, n->loc, err_t);
  e->b->ty = err_t;
  return e;
}

static E *elab_expr(FuncInst *fn, Node *n, Type *expected, Scope *scope) {
  if (!n) die_loc((Loc){fn->mod->path, 0, 0}, "missing expression");
  switch (n->kind) {
    case N_INT: {
      E *e = e_new(E_INT, n->loc, ty_int);
      e->ival = n->ival;
      return e;
    }
    case N_UINT: {
      E *e = e_new(E_UINT, n->loc, ty_u64);
      e->uval = n->uval;
      return e;
    }
    case N_FLOAT: {
      E *e = e_new(E_FLOAT, n->loc, ty_float);
      e->fval = n->fval;
      return e;
    }
    case N_STR: {
      E *e = e_new(E_STR, n->loc, ty_text);
      e->str = xstrdup(n->str);
      e->slen = n->slen;
      return e;
    }
    case N_CHAR: {
      E *e = e_new(E_CHAR, n->loc, ty_char);
      e->ch = n->ch;
      return e;
    }
    case N_SYM: {
      const char *s = n->str;
      if (!strcmp(s, "true") || !strcmp(s, "false")) {
        E *e = e_new(E_BOOL, n->loc, ty_bool);
        e->bval = !strcmp(s, "true");
        return e;
      }
      FuncInst *owner = NULL;
      Var *v = scope_lookup(scope, s, &owner);
      if (v) {
        if (owner != fn) ensure_capture(fn, v);
        E *e = e_new(E_VAR, n->loc, v->type);
        e->var = v;
        return e;
      }
      ConstDecl *c = lookup_const(fn->mod, s, n->loc, 0);
      if (c) {
        if (!c->type) die_loc(n->loc, "constant '%s' has not been typed", c->name);
        E *e = e_new(E_CONST, n->loc, c->type);
        e->const_decl = c;
        return e;
      }
      FuncDecl *f = try_lookup_func(fn->mod, s);
      if (f) {
        /* Function value; infer generic args from expected closure type if possible. */
        FuncInst *fi;
        if (f->ntparams > 0) {
          Type **targs = xcalloc((size_t)f->ntparams, sizeof(Type *));
          TypeEnv env = {0};
          for (int i = 0; i < f->ntparams; i++) {
            targs[i] = type_var(f->tparams[i], NULL);
            env_set(&env, f->tparams[i], targs[i]);
          }
          Type **ptypes = xcalloc((size_t)f->nparams, sizeof(Type *));
          for (int i = 0; i < f->nparams; i++) {
            ParamMode m; Type *b;
            resolve_param_type(f->mod, f->params[i].type_node, &env, &m, &b);
            ptypes[i] = var_value_type_for_param(m, b);
          }
          Type *cret = resolve_type_node(f->mod, f->ret_node, &env);
          Type *cty = type_closure(ptypes, f->nparams, cret);
          if (expected) type_unify(cty, expected, n->loc, "function value");
          for (int i = 0; i < f->ntparams; i++) type_finalize_var(targs[i], n->loc, "function value");
          fi = get_func_instance(f, targs, f->ntparams, n->loc);
          free(targs); free(ptypes); free(env.names); free(env.types);
        } else {
          fi = get_func_instance(f, NULL, 0, n->loc);
        }
        Type **cp = xcalloc((size_t)(fi->nparams ? fi->nparams : 1), sizeof(Type *));
        for (int i = 0; i < fi->nparams; i++)
          cp[i] = var_value_type_for_param(fi->param_modes[i], fi->param_types[i]);
        Type *cty = type_closure(cp, fi->nparams, fi->ret_type);
        free(cp);
        if (expected) type_unify(cty, expected, n->loc, "function value");
        E *e = e_new(E_FUNC_VALUE, n->loc, cty);
        e->callee = fi;
        return e;
      }
      /* Maybe a zero-arg blueprint/variant? not supported as bare value */
      die_loc(n->loc, "unknown name '%s'", s);
    }
    case N_QUOTE:
    case N_UNQUOTE:
    case N_SPLICE:
      die_loc(n->loc, "quasiquote template used outside macro");
      break;
    case N_LIST:
      break;
    default:
      die_loc(n->loc, "unsupported expression");
  }
  if (n->nkids == 0) return e_new(E_UNIT, n->loc, ty_unit);
  Node *head = n->kids[0];
  if (head->kind == N_SYM) {
    const char *h = head->str;
    if (!strcmp(h, "do")) {
      Scope ds = { scope, NULL, fn, scope->loop_break, scope->loop_continue };
      int nb = n->nkids - 1;
      E *e = elab_do_sequence(fn, &n->kids[1], nb, expected, &ds);
      if (expected) e->ty = coerce_expr(e, expected, n->loc, 1, "do")->ty;
      return e;
    }
    if (!strcmp(h, "let") || !strcmp(h, "var")) {
      E *e = NULL;
      elab_let(fn, n, scope, &e);
      return e;
    }
    if (!strcmp(h, "if")) return elab_if(fn, n, expected, scope);
    if (!strcmp(h, "while")) return elab_while(fn, n, scope);
    if (!strcmp(h, "loop")) return elab_loop(fn, n, expected, scope);
    if (!strcmp(h, "for")) return elab_for(fn, n, scope);
    if (!strcmp(h, "break") || !strcmp(h, "continue")) return elab_break_continue(fn, n, expected, scope);
    if (!strcmp(h, "return")) return elab_return(fn, n, scope);
    if (!strcmp(h, "put!")) return elab_put(fn, n, scope);
    if (!strcmp(h, "get")) return elab_get(fn, n, expected, scope);
    if (!strcmp(h, "match")) return elab_match(fn, n, expected, scope);
    if (!strcmp(h, "cane")) return elab_lambda(fn, n, expected, scope);
    if (!strcmp(h, "unsafe")) {
      if (n->nkids != 2) die_loc(n->loc, "unsafe expects one expression");
      E *e = e_new(E_UNSAFE, n->loc, ty_unit);
      e->a = elab_expr(fn, n->kids[1], expected, scope);
      e->ty = e->a->ty;
      return e;
    }
    if (!strcmp(h, "?")) return elab_try(fn, n, scope);
    if (!strcmp(h, "where")) return e_new(E_UNIT, n->loc, ty_unit);
    /* local variable closure call */
    FuncInst *owner = NULL;
    Var *v = scope_lookup(scope, h, &owner);
    if (v) {
      if (owner != fn) ensure_capture(fn, v);
      Type *vt = type_resolve(v->type);
      if (vt->kind != TY_CLOSURE) die_loc(n->loc, "'%s' is not callable", h);
      E *callee = e_new(E_VAR, n->loc, v->type);
      callee->var = v;
      int nargs = n->nkids - 1;
      if (nargs != vt->ncparams) die_loc(n->loc, "closure '%s' expects %d arguments", h, vt->ncparams);
      E *call = e_new(E_CALL_CLOSURE, n->loc, vt->cret);
      call->a = callee;
      call->nargs = nargs;
      call->args = xcalloc((size_t)(nargs ? nargs : 1), sizeof(E *));
      for (int i = 0; i < nargs; i++) {
        Type *pt = type_resolve(vt->cparams[i]);
        ParamMode pm = PM_OWNED;
        Type *pbase = pt;
        if (pt->kind == TY_VIEW) { pm = PM_VIEW; pbase = type_resolve(pt->elem); }
        else if (pt->kind == TY_EDIT) { pm = PM_EDIT; pbase = type_resolve(pt->elem); }
        else if (!type_is_copy(pt)) pm = PM_VIEW;
        E *arg = elab_expr(fn, n->kids[i + 1], pbase, scope);
        Type *at = type_resolve(arg->ty);
        if (pm == PM_VIEW || pm == PM_EDIT) {
          if (at->kind == TY_VIEW || at->kind == TY_EDIT) {
            type_unify(type_resolve(at->elem), pbase, n->loc, "closure argument");
          } else {
            type_unify(at, pbase, n->loc, "closure argument");
            arg = make_addr_expr(arg, pm, n->loc, pbase);
          }
        } else {
          arg = coerce_expr(arg, pbase, n->loc, 0, "closure argument");
        }
        call->args[i] = arg;
      }
      if (expected && !result_view_mismatch(call->ty, expected))
        type_unify(call->ty, expected, n->loc, "closure result");
      return call;
    }
    if (lookup_builtin_name(h)) return elab_builtin(fn, h, n, expected, scope);
    /* variant constructor */
    VariantRef *vr = try_lookup_variant(fn->mod, h);
    if (vr) {
      Blueprint *bp = vr->bp;
      Type **fresh = NULL; int nfresh = 0;
      Type *ctype = bp_instantiate_fresh(bp, &fresh, &nfresh);
      if (expected) {
        Type *et = type_resolve(expected);
        if (et->kind == TY_CHOICE || et->kind == TY_RECORD)
          type_unify(ctype, et, n->loc, "constructor");
      }
      Variant *var = &ctype->variants[vr->variant_idx];
      int nargs = n->nkids - 1;
      if (nargs != var->nfields)
        die_loc(n->loc, "constructor %s expects %d arguments, got %d", h, var->nfields, nargs);
      E *e = e_new(E_CHOICE, n->loc, ctype);
      e->ctype = ctype;
      e->variant_tag = vr->variant_idx;
      e->nargs = nargs;
      e->args = xcalloc((size_t)(nargs ? nargs : 1), sizeof(E *));
      for (int i = 0; i < nargs; i++) {
        Type *ft = type_resolve(var->fields[i].type);
        E *arg = elab_expr(fn, n->kids[i + 1], ft, scope);
        arg = coerce_expr(arg, ft, n->kids[i + 1]->loc, 1, "constructor argument");
        e->args[i] = arg;
      }
      if (expected) type_unify(ctype, expected, n->loc, "constructor");
      for (int i = 0; i < nfresh; i++) type_finalize_var(fresh[i], n->loc, "constructor");
      e->ty = type_resolve(ctype);
      free(fresh);
      return e;
    }
    /* record blueprint constructor */
    Blueprint *bp = try_lookup_bp(fn->mod, h);
    if (bp && !bp->is_choice) {
      Type **fresh = NULL; int nfresh = 0;
      Type *ctype = bp_instantiate_fresh(bp, &fresh, &nfresh);
      if (expected) {
        Type *et = type_resolve(expected);
        if (et->kind == TY_RECORD || et->kind == TY_CHOICE)
          type_unify(ctype, et, n->loc, "constructor");
      }
      int nargs = n->nkids - 1;
      if (nargs != ctype->nfields)
        die_loc(n->loc, "type %s expects %d fields, got %d", bp->name, ctype->nfields, nargs);
      E *e = e_new(E_RECORD, n->loc, ctype);
      e->ctype = ctype;
      e->nargs = nargs;
      e->args = xcalloc((size_t)(nargs ? nargs : 1), sizeof(E *));
      for (int i = 0; i < nargs; i++) {
        Type *ft = type_resolve(ctype->fields[i].type);
        E *arg = elab_expr(fn, n->kids[i + 1], ft, scope);
        arg = coerce_expr(arg, ft, n->kids[i + 1]->loc, 1, "constructor argument");
        e->args[i] = arg;
      }
      if (expected) type_unify(ctype, expected, n->loc, "constructor");
      for (int i = 0; i < nfresh; i++) type_finalize_var(fresh[i], n->loc, "constructor");
      e->ty = type_resolve(ctype);
      free(fresh);
      return e;
    }
    /* function call */
    FuncDecl *f = try_lookup_func(fn->mod, h);
    if (f) return elab_function_call(fn, f, n, expected, scope);
    /* contract method call */
    Contract *c = NULL; ContractMethod *m = NULL;
    if (find_method_contract(&c, &m, fn->mod, h, n->loc, 0)) {
      if (n->nkids < 2) die_loc(n->loc, "contract method %s requires a receiver", h);
      int nargs = n->nkids - 1;
      E **args = xcalloc((size_t)(nargs ? nargs : 1), sizeof(E *));
      /* Elaborate first arg to determine Self type. */
      for (int i = 0; i < nargs; i++)
        args[i] = elab_expr(fn, n->kids[i + 1], NULL, scope);
      Type *self_type = type_base(args[0]->ty);
      ImplMatch im = {0};
      if (!match_impl_for_contract(c, self_type, &im, n->loc)) {
        die_loc(n->loc, "no implementation of contract %s for type %s",
                c->name, type_name(self_type));
      }
      TypeEnv menv = {0};
      for (int i = 0; i < im.env.n; i++) env_set(&menv, im.env.names[i], im.env.types[i]);
      if (im.ncontract_args && c->ntparams) {
        /* env already contains im tparams; contract args map via impl contract node */
      }
      /* find method in impl or default */
      FuncInst *mi = get_method_instance(c, m, im.impl, self_type, &menv, n->loc);
      free(menv.names); free(menv.types);
      free(im.env.names); free(im.env.types);
      if (nargs != mi->nparams)
        die_loc(n->loc, "method %s expects %d arguments, got %d", h, mi->nparams, nargs);
      /* re-elaborate args with proper expected types if any had unconstrained generic constructors?
         For simplicity coerce existing args through a synthetic prepare. */
      /* prepare arguments manually using method instance signature */
      for (int i = 0; i < nargs; i++) {
        Type *base = type_resolve(mi->param_types[i]);
        ParamMode mode = mi->param_modes[i];
        Type *at = type_resolve(args[i]->ty);
        if (mode == PM_VIEW || mode == PM_EDIT) {
          if (at->kind == TY_VIEW || at->kind == TY_EDIT) {
            type_unify(type_resolve(at->elem), base, n->loc, "method argument");
          } else {
            type_unify(at, base, n->loc, "method argument");
            if (mode == PM_EDIT && !lvalue_is_mutable(args[i]))
              die_loc(n->loc, "edit parameter requires a mutable place");
            args[i] = make_addr_expr(args[i], mode, n->loc, base);
          }
        } else {
          if (at->kind == TY_VIEW || at->kind == TY_EDIT) {
            Type *inner = type_resolve(at->elem);
            type_unify(inner, base, n->loc, "method argument");
            if (!type_is_copy(inner)) die_loc(n->loc, "cannot pass a view to owned method parameter");
            args[i] = e_unary(E_DEREF, n->loc, args[i], inner);
          } else {
            type_unify(at, base, n->loc, "method argument");
          }
        }
      }
      E *call = e_new(E_CALL, n->loc, mi->ret_type);
      call->callee = mi;
      call->nargs = nargs;
      call->args = args;
      if (expected && !result_view_mismatch(call->ty, expected))
        type_unify(call->ty, expected, n->loc, "method result");
      return call;
    }
    die_loc(n->loc, "unknown function or constructor '%s'", h);
  }
  /* expression in head position -> closure call */
  E *callee = elab_expr(fn, head, NULL, scope);
  Type *ct = type_resolve(callee->ty);
  if (ct->kind != TY_CLOSURE) die_loc(head->loc, "callee is not callable");
  int nargs = n->nkids - 1;
  if (nargs != ct->ncparams) die_loc(n->loc, "closure expects %d arguments", ct->ncparams);
  E *call = e_new(E_CALL_CLOSURE, n->loc, ct->cret);
  call->a = callee;
  call->nargs = nargs;
  call->args = xcalloc((size_t)(nargs ? nargs : 1), sizeof(E *));
  for (int i = 0; i < nargs; i++) {
    Type *pt = type_resolve(ct->cparams[i]);
    ParamMode pm = PM_OWNED; Type *pbase = pt;
    if (pt->kind == TY_VIEW) { pm = PM_VIEW; pbase = type_resolve(pt->elem); }
    else if (pt->kind == TY_EDIT) { pm = PM_EDIT; pbase = type_resolve(pt->elem); }
    else if (!type_is_copy(pt)) pm = PM_VIEW;
    E *arg = elab_expr(fn, n->kids[i + 1], pbase, scope);
    Type *at = type_resolve(arg->ty);
    if (pm == PM_VIEW || pm == PM_EDIT) {
      if (at->kind == TY_VIEW || at->kind == TY_EDIT) type_unify(type_resolve(at->elem), pbase, n->loc, "closure argument");
      else { type_unify(at, pbase, n->loc, "closure argument"); arg = make_addr_expr(arg, pm, n->loc, pbase); }
    } else arg = coerce_expr(arg, pbase, n->loc, 0, "closure argument");
    call->args[i] = arg;
  }
  if (expected && !result_view_mismatch(call->ty, expected))
    type_unify(call->ty, expected, n->loc, "closure result");
  return call;
}

static E *elab_to_text(FuncInst *fn, Node *node, Scope *scope) {
  E *arg = elab_expr(fn, node, NULL, scope);
  E *e = e_unary(E_TO_TEXT, node->loc, arg, ty_text);
  return e;
}

static E *elab_builtin(FuncInst *fn, const char *name, Node *n, Type *expected, Scope *scope) {
  int na = n->nkids - 1;
  Node **an = &n->kids[1];
  Loc loc = n->loc;
  (void)expected;
  /* helpers as macros via local functions are not available; inline pattern */
  if (!strcmp(name, "+") || !strcmp(name, "-") || !strcmp(name, "*") ||
      !strcmp(name, "/") || !strcmp(name, "%") ||
      !strcmp(name, "unchecked-add") || !strcmp(name, "unchecked-mul")) {
    if (na < 1) die_loc(loc, "%s expects arguments", name);
    if (!strcmp(name, "-") && na == 1) {
      E *a = elab_expr(fn, an[0], NULL, scope);
      Type *t = type_resolve(a->ty);
      if (t->kind != TY_INT && t->kind != TY_FLOAT && t->kind != TY_U64)
        die_loc(loc, "unary - expects numeric operand");
      BuiltinId bid = t->kind == TY_FLOAT ? B_SUB : B_SUB;
      E *e = e_builtin(bid, loc, t, 2);
      e->args[0] = e_new(E_INT, loc, ty_int);
      e->args[0]->ival = 0;
      e->args[1] = a;
      return e;
    }
    if (na < 2) die_loc(loc, "%s expects at least two operands", name);
    E *e = NULL;
    Type *t0 = NULL;
    BuiltinId bid = B_ADD;
    if (!strcmp(name, "+")) bid = B_ADD;
    else if (!strcmp(name, "unchecked-add")) bid = B_UNCHECKED_ADD;
    else if (!strcmp(name, "-")) bid = B_SUB;
    else if (!strcmp(name, "*")) bid = B_MUL;
    else if (!strcmp(name, "unchecked-mul")) bid = B_UNCHECKED_MUL;
    else if (!strcmp(name, "/")) bid = B_DIV;
    else if (!strcmp(name, "%")) bid = B_MOD;
    e = e_builtin(bid, loc, NULL, 0);
    for (int i = 0; i < na; i++) {
      E *a = elab_expr(fn, an[i], NULL, scope);
      a = coerce_expr(a, NULL, an[i]->loc, 1, "arithmetic");
      Type *t = type_resolve(a->ty);
      if (t->kind != TY_INT && t->kind != TY_U64 && t->kind != TY_FLOAT)
        die_loc(an[i]->loc, "arithmetic expects numeric values, got %s", type_name(t));
      if (!t0) t0 = t;
      else if (t0->kind != t->kind) {
        if ((t0->kind == TY_INT || t0->kind == TY_FLOAT) && (t->kind == TY_INT || t->kind == TY_FLOAT)) {
          /* allow mixed int/float by coercing? tests don't mix; promote */
          t0 = ty_float;
        } else type_unify(t0, t, an[i]->loc, "arithmetic");
      }
      e = e_builtin_add(e, a);
    }
    e->ty = type_resolve(t0);
    return e;
  }
  if (!strcmp(name, "<") || !strcmp(name, "<=") || !strcmp(name, ">") ||
      !strcmp(name, ">=") || !strcmp(name, "==") || !strcmp(name, "!=")) {
    if (na != 2) die_loc(loc, "%s expects two operands", name);
    E *a = elab_expr(fn, an[0], NULL, scope);
    E *b = elab_expr(fn, an[1], type_resolve(a->ty), scope);
    Type *at = type_resolve(a->ty), *bt = type_resolve(b->ty);
    if (at->kind == TY_VIEW || at->kind == TY_EDIT) { a = e_unary(E_DEREF, loc, a, type_resolve(at->elem)); at = type_resolve(a->ty); }
    if (bt->kind == TY_VIEW || bt->kind == TY_EDIT) { b = e_unary(E_DEREF, loc, b, type_resolve(bt->elem)); bt = type_resolve(b->ty); }
    type_unify(at, bt, loc, "comparison");
    if (!strcmp(name, "==") || !strcmp(name, "!=")) {
      if (at->kind == TY_RECORD || at->kind == TY_CHOICE || at->kind == TY_LIST)
        die_loc(loc, "cannot compare %s with %s", type_name(at), name);
    } else if (at->kind != TY_INT && at->kind != TY_U64 && at->kind != TY_FLOAT &&
               at->kind != TY_CHAR && at->kind != TY_TEXT)
      die_loc(loc, "ordering comparison requires ordered values");
    BuiltinId bid = B_EQ;
    if (!strcmp(name, "<")) bid = B_LT;
    else if (!strcmp(name, "<=")) bid = B_LE;
    else if (!strcmp(name, ">")) bid = B_GT;
    else if (!strcmp(name, ">=")) bid = B_GE;
    else if (!strcmp(name, "==")) bid = B_EQ;
    else bid = B_NE;
    E *e = e_builtin(bid, loc, ty_bool, 2);
    e->args[0] = a; e->args[1] = b;
    return e;
  }
  if (!strcmp(name, "and") || !strcmp(name, "or")) {
    if (na < 2) die_loc(loc, "%s expects at least two operands", name);
    E *e = e_builtin(!strcmp(name, "and") ? B_AND : B_OR, loc, ty_bool, 0);
    for (int i = 0; i < na; i++) {
      E *a = elab_expr(fn, an[i], ty_bool, scope);
      a = coerce_expr(a, ty_bool, an[i]->loc, 0, "logical operator");
      e = e_builtin_add(e, a);
    }
    return e;
  }
  if (!strcmp(name, "not")) {
    if (na != 1) die_loc(loc, "not expects one operand");
    E *a = coerce_expr(elab_expr(fn, an[0], ty_bool, scope), ty_bool, an[0]->loc, 0, "not");
    E *e = e_builtin(B_NOT, loc, ty_bool, 1);
    e->args[0] = a;
    return e;
  }
  if (!strcmp(name, "&") || !strcmp(name, "|") || !strcmp(name, "^") || !strcmp(name, "<<") || !strcmp(name, ">>")) {
    if (na != 2) die_loc(loc, "%s expects two operands", name);
    E *a = elab_expr(fn, an[0], NULL, scope);
    E *b = elab_expr(fn, an[1], NULL, scope);
    Type *at = type_resolve(a->ty);
    if (at->kind == TY_VIEW || at->kind == TY_EDIT) { a = e_unary(E_DEREF, loc, a, type_resolve(at->elem)); at = type_resolve(a->ty); }
    if (at->kind != TY_INT && at->kind != TY_U64)
      die_loc(loc, "bitwise operator expects integers");
    E *b2 = coerce_expr(b, ty_int, an[1]->loc, 1, "shift/bitwise");
    BuiltinId bid = B_BITAND;
    if (!strcmp(name, "|")) bid = B_BITOR;
    else if (!strcmp(name, "^")) bid = B_BITXOR;
    else if (!strcmp(name, "<<")) bid = B_SHL;
    else if (!strcmp(name, ">>")) bid = B_SHR;
    E *e = e_builtin(bid, loc, at, 2);
    e->args[0] = a; e->args[1] = b2;
    return e;
  }
  if (!strcmp(name, "min") || !strcmp(name, "max")) {
    if (na != 2) die_loc(loc, "%s expects two operands", name);
    E *a = elab_expr(fn, an[0], NULL, scope);
    Type *at = type_resolve(a->ty);
    if (at->kind == TY_VIEW || at->kind == TY_EDIT) { a = e_unary(E_DEREF, loc, a, type_resolve(at->elem)); at = type_resolve(a->ty); }
    E *b = coerce_expr(elab_expr(fn, an[1], at, scope), at, an[1]->loc, 1, name);
    E *e = e_builtin(!strcmp(name, "min") ? B_MIN : B_MAX, loc, at, 2);
    e->args[0] = a; e->args[1] = b;
    return e;
  }
  if (!strcmp(name, "abs")) {
    if (na != 1) die_loc(loc, "abs expects one operand");
    E *a = elab_expr(fn, an[0], NULL, scope);
    Type *at = type_resolve(a->ty);
    if (at->kind == TY_VIEW || at->kind == TY_EDIT) { a = e_unary(E_DEREF, loc, a, type_resolve(at->elem)); at = type_resolve(a->ty); }
    if (at->kind != TY_INT && at->kind != TY_FLOAT) die_loc(loc, "abs expects numeric value");
    E *e = e_builtin(B_ABS, loc, at, 1);
    e->args[0] = a;
    return e;
  }
  if (!strcmp(name, "int->text")) {
    if (na != 1) die_loc(loc, "int->text expects one operand");
    E *a = coerce_expr(elab_expr(fn, an[0], ty_int, scope), ty_int, an[0]->loc, 1, "int->text");
    E *e = e_builtin(B_INT_TO_TEXT, loc, ty_text, 1);
    e->args[0] = a;
    return e;
  }
  if (!strcmp(name, "float->text")) {
    if (na != 1) die_loc(loc, "float->text expects one operand");
    E *a = coerce_expr(elab_expr(fn, an[0], ty_float, scope), ty_float, an[0]->loc, 1, "float->text");
    E *e = e_builtin(B_FLOAT_TO_TEXT, loc, ty_text, 1);
    e->args[0] = a;
    return e;
  }
  if (!strcmp(name, "parse-int")) {
    if (na != 1) die_loc(loc, "parse-int expects one operand");
    E *a = coerce_expr(elab_expr(fn, an[0], ty_text, scope), ty_text, an[0]->loc, 1, "parse-int");
    Type *out = NULL;
    if (g_prog->bp_outcome && g_prog->problem_type) {
      Type *args2[2] = { ty_int, g_prog->problem_type };
      out = instantiate_bp(g_prog->bp_outcome, args2, 2);
    } else out = type_var("outcome", NULL);
    E *e = e_builtin(B_PARSE_INT, loc, out, 1);
    e->args[0] = a;
    return e;
  }
  if (!strcmp(name, "parse-float")) {
    if (na != 1) die_loc(loc, "parse-float expects one operand");
    E *a = coerce_expr(elab_expr(fn, an[0], ty_text, scope), ty_text, an[0]->loc, 1, "parse-float");
    Type *out = NULL;
    if (g_prog->bp_outcome && g_prog->problem_type) {
      Type *args2[2] = { ty_float, g_prog->problem_type };
      out = instantiate_bp(g_prog->bp_outcome, args2, 2);
    } else out = type_var("outcome", NULL);
    E *e = e_builtin(B_PARSE_FLOAT, loc, out, 1);
    e->args[0] = a;
    return e;
  }
  if (!strcmp(name, "text-trim")) {
    if (na != 1) die_loc(loc, "text-trim expects one operand");
    E *a = coerce_expr(elab_expr(fn, an[0], ty_text, scope), ty_text, an[0]->loc, 1, "text-trim");
    E *e = e_builtin(B_TEXT_TRIM, loc, ty_text, 1);
    e->args[0] = a;
    return e;
  }
  if (!strcmp(name, "read-text!")) {
    if (na != 1) die_loc(loc, "read-text! expects one operand");
    E *a = coerce_expr(elab_expr(fn, an[0], ty_text, scope), ty_text, an[0]->loc, 1, "read-text!");
    E *e = e_builtin(B_READ_TEXT_BANG, loc, ty_text, 1);
    e->args[0] = a;
    return e;
  }
  if (!strcmp(name, "char-code")) {
    if (na != 1) die_loc(loc, "char-code expects one operand");
    E *a = coerce_expr(elab_expr(fn, an[0], ty_char, scope), ty_char, an[0]->loc, 1, "char-code");
    E *e = e_builtin(B_CHAR_CODE, loc, ty_int, 1);
    e->args[0] = a;
    return e;
  }
  if (!strcmp(name, "text-from-char")) {
    if (na != 1) die_loc(loc, "text-from-char expects one operand");
    E *a = coerce_expr(elab_expr(fn, an[0], ty_char, scope), ty_char, an[0]->loc, 1, "text-from-char");
    E *e = e_builtin(B_TEXT_FROM_CHAR, loc, ty_text, 1);
    e->args[0] = a;
    return e;
  }
  if (!strcmp(name, "text-concat")) {
    E *e = e_builtin(B_TEXT_CONCAT, loc, ty_text, 0);
    if (na == 0) {
      E *s = e_new(E_STR, loc, ty_text);
      s->str = xstrdup(""); s->slen = 0;
      return s;
    }
    for (int i = 0; i < na; i++) {
      E *a = elab_expr(fn, an[i], ty_text, scope);
      a = coerce_expr(a, ty_text, an[i]->loc, 1, "text-concat");
      e = e_builtin_add(e, a);
    }
    return e;
  }
  if (!strcmp(name, "text-len") || !strcmp(name, "len")) {
    if (na != 1) die_loc(loc, "%s expects one operand", name);
    E *a = elab_expr(fn, an[0], NULL, scope);
    Type *at = type_resolve(a->ty);
    if (at->kind == TY_VIEW || at->kind == TY_EDIT) { a = e_unary(E_DEREF, loc, a, type_resolve(at->elem)); at = type_resolve(a->ty); }
    if (at->kind != TY_TEXT && at->kind != TY_LIST)
      die_loc(loc, "%s expects Text or List, got %s", name, type_name(at));
    E *e = e_builtin(!strcmp(name, "len") ? B_LIST_LEN : B_TEXT_LEN, loc, ty_int, 1);
    if (!strcmp(name, "len") && at->kind == TY_TEXT) e->builtin = B_TEXT_LEN;
    e->args[0] = a;
    return e;
  }
  if (!strcmp(name, "empty?")) {
    if (na != 1) die_loc(loc, "empty? expects one operand");
    E *a = elab_expr(fn, an[0], NULL, scope);
    Type *at = type_resolve(a->ty);
    if (at->kind == TY_VIEW || at->kind == TY_EDIT) { a = e_unary(E_DEREF, loc, a, type_resolve(at->elem)); at = type_resolve(a->ty); }
    if (at->kind != TY_TEXT && at->kind != TY_LIST)
      die_loc(loc, "empty? expects Text or List");
    E *e = e_builtin(B_EMPTY, loc, ty_bool, 1);
    e->args[0] = a;
    return e;
  }
  if (!strcmp(name, "text-slice")) {
    if (na != 3) die_loc(loc, "text-slice expects 3 arguments");
    E *a = coerce_expr(elab_expr(fn, an[0], ty_text, scope), ty_text, loc, 1, "text-slice");
    E *b = coerce_expr(elab_expr(fn, an[1], ty_int, scope), ty_int, loc, 1, "text-slice");
    E *c = coerce_expr(elab_expr(fn, an[2], ty_int, scope), ty_int, loc, 1, "text-slice");
    E *e = e_builtin(B_TEXT_SLICE, loc, ty_text, 3);
    e->args[0] = a; e->args[1] = b; e->args[2] = c;
    return e;
  }
  if (!strcmp(name, "text-starts-with") || !strcmp(name, "text-ends-with") ||
      !strcmp(name, "text-contains") || !strcmp(name, "text-split")) {
    if (na != 2) die_loc(loc, "%s expects 2 arguments", name);
    E *a = coerce_expr(elab_expr(fn, an[0], ty_text, scope), ty_text, loc, 1, name);
    E *b = coerce_expr(elab_expr(fn, an[1], ty_text, scope), ty_text, loc, 1, name);
    BuiltinId bid = B_TEXT_STARTS;
    Type *rt = ty_bool;
    if (!strcmp(name, "text-ends-with")) bid = B_TEXT_ENDS;
    else if (!strcmp(name, "text-contains")) bid = B_TEXT_CONTAINS;
    else if (!strcmp(name, "text-split")) { bid = B_TEXT_SPLIT; rt = type_list(ty_text); }
    E *e = e_builtin(bid, loc, rt, 2);
    e->args[0] = a; e->args[1] = b;
    return e;
  }
  if (!strcmp(name, "list")) {
    Type *elem = NULL;
    if (expected) {
      Type *et = type_resolve(expected);
      if (et->kind == TY_LIST) elem = type_resolve(et->elem);
    }
    if (!elem) elem = type_var("list-elem", NULL);
    E *e = e_builtin(B_LIST_LITERAL, loc, type_list(elem), 0);
    for (int i = 0; i < na; i++) {
      E *a = elab_expr(fn, an[i], elem, scope);
      a = coerce_expr(a, elem, an[i]->loc, 1, "list element");
      e = e_builtin_add(e, a);
    }
    if (expected) type_unify(e->ty, expected, loc, "list");
    return e;
  }
  if (!strcmp(name, "at")) {
    if (na != 2) die_loc(loc, "at expects 2 arguments");
    E *a = elab_expr(fn, an[0], NULL, scope);
    Type *at = type_resolve(a->ty);
    if (at->kind == TY_VIEW || at->kind == TY_EDIT) { a = e_unary(E_DEREF, loc, a, type_resolve(at->elem)); at = type_resolve(a->ty); }
    Type *rt = NULL;
    if (at->kind == TY_LIST) rt = type_resolve(at->elem);
    else if (at->kind == TY_TEXT) rt = ty_char;
    else die_loc(loc, "at expects List or Text, got %s", type_name(at));
    E *idx = coerce_expr(elab_expr(fn, an[1], ty_int, scope), ty_int, an[1]->loc, 1, "at index");
    E *e = e_builtin(B_AT, loc, rt, 2);
    e->args[0] = a; e->args[1] = idx;
    return e;
  }
  if (!strcmp(name, "push!")) {
    if (na != 2) die_loc(loc, "push! expects 2 arguments");
    E *lst = elab_expr(fn, an[0], NULL, scope);
    Type *lt = type_resolve(lst->ty);
    if (lt->kind == TY_VIEW || lt->kind == TY_EDIT) { lst = e_unary(E_DEREF, loc, lst, type_resolve(lt->elem)); lt = type_resolve(lst->ty); }
    if (lt->kind != TY_LIST) die_loc(loc, "push! expects List");
    Type *elem = type_resolve(lt->elem);
    E *v = elab_expr(fn, an[1], elem, scope);
    v = coerce_expr(v, elem, an[1]->loc, 1, "push! value");
    E *e = e_builtin(B_PUSH, loc, ty_unit, 2);
    e->args[0] = lst; e->args[1] = v;
    return e;
  }
  if (!strcmp(name, "pop!")) {
    if (na != 1) die_loc(loc, "pop! expects 1 argument");
    E *lst = elab_expr(fn, an[0], NULL, scope);
    Type *lt = type_resolve(lst->ty);
    if (lt->kind == TY_VIEW || lt->kind == TY_EDIT) { lst = e_unary(E_DEREF, loc, lst, type_resolve(lt->elem)); lt = type_resolve(lst->ty); }
    if (lt->kind != TY_LIST) die_loc(loc, "pop! expects List");
    E *e = e_builtin(B_POP, loc, type_resolve(lt->elem), 1);
    e->args[0] = lst;
    return e;
  }
  if (!strcmp(name, "clear!")) {
    if (na != 1) die_loc(loc, "clear! expects 1 argument");
    E *lst = elab_expr(fn, an[0], NULL, scope);
    Type *lt = type_resolve(lst->ty);
    if (lt->kind == TY_VIEW || lt->kind == TY_EDIT) { lst = e_unary(E_DEREF, loc, lst, type_resolve(lt->elem)); lt = type_resolve(lst->ty); }
    if (lt->kind != TY_LIST) die_loc(loc, "clear! expects List");
    E *e = e_builtin(B_CLEAR, loc, ty_bool, 1);
    e->args[0] = lst;
    return e;
  }
  if (!strcmp(name, "clone")) {
    if (na != 1) die_loc(loc, "clone expects 1 argument");
    E *lst = elab_expr(fn, an[0], NULL, scope);
    Type *lt = type_resolve(lst->ty);
    if (lt->kind == TY_VIEW || lt->kind == TY_EDIT) { lst = e_unary(E_DEREF, loc, lst, type_resolve(lt->elem)); lt = type_resolve(lst->ty); }
    if (lt->kind != TY_LIST) die_loc(loc, "clone expects List");
    E *e = e_builtin(B_CLONE, loc, lt, 1);
    e->args[0] = lst;
    return e;
  }
  if (!strcmp(name, "set-at!")) {
    if (na != 3) die_loc(loc, "set-at! expects 3 arguments");
    E *lst = elab_expr(fn, an[0], NULL, scope);
    Type *lt = type_resolve(lst->ty);
    if (lt->kind == TY_VIEW || lt->kind == TY_EDIT) { lst = e_unary(E_DEREF, loc, lst, type_resolve(lt->elem)); lt = type_resolve(lst->ty); }
    if (lt->kind != TY_LIST) die_loc(loc, "set-at! expects List");
    E *idx = coerce_expr(elab_expr(fn, an[1], ty_int, scope), ty_int, loc, 1, "set-at!");
    E *val = coerce_expr(elab_expr(fn, an[2], type_resolve(lt->elem), scope), type_resolve(lt->elem), loc, 1, "set-at!");
    E *e = e_builtin(B_SET_AT, loc, ty_unit, 3);
    e->args[0] = lst; e->args[1] = idx; e->args[2] = val;
    return e;
  }
  if (!strcmp(name, "range")) {
    if (na != 2) die_loc(loc, "range expects 2 arguments");
    E *a = coerce_expr(elab_expr(fn, an[0], ty_int, scope), ty_int, loc, 1, "range");
    E *b = coerce_expr(elab_expr(fn, an[1], ty_int, scope), ty_int, loc, 1, "range");
    E *e = e_builtin(B_RANGE, loc, type_list(ty_int), 2);
    e->args[0] = a; e->args[1] = b;
    return e;
  }
  if (!strcmp(name, "format")) {
    if (na < 1) die_loc(loc, "format expects a format string");
    if (an[0]->kind != N_STR) die_loc(an[0]->loc, "format string must be a string literal");
    const char *fs = an[0]->str;
    int fl = an[0]->slen;
    E *e = e_builtin(B_FORMAT, loc, ty_text, 0);
    Buf lit = {0};
    int argi = 1;
    for (int i = 0; i < fl; i++) {
      if (fs[i] == '~' && i + 1 < fl && fs[i + 1] == 'a') {
        if (lit.len) {
          E *s = e_new(E_STR, loc, ty_text);
          s->str = buf_take(&lit);
          s->slen = (int)strlen(s->str);
          e = e_builtin_add(e, s);
          lit.len = 0; lit.cap = 0; lit.data = NULL;
        }
        if (argi >= na) die_loc(loc, "format has fewer arguments than placeholders");
        E *part = elab_to_text(fn, an[argi++], scope);
        e = e_builtin_add(e, part);
        i++;
      } else if (fs[i] == '~' && i + 1 < fl && fs[i + 1] == '~') {
        buf_putc(&lit, '~');
        i++;
      } else {
        buf_putc(&lit, fs[i]);
      }
    }
    if (argi != na) die_loc(loc, "format has unused arguments");
    if (lit.len || e->nargs == 0) {
      E *s = e_new(E_STR, loc, ty_text);
      s->str = buf_take(&lit);
      s->slen = (int)strlen(s->str);
      e = e_builtin_add(e, s);
    }
    return e;
  }
  if (!strcmp(name, "println")) {
    if (na != 1) die_loc(loc, "println expects one argument");
    E *arg = elab_to_text(fn, an[0], scope);
    E *e = e_builtin(B_PRINTLN, loc, ty_unit, 1);
    e->args[0] = arg;
    return e;
  }
  if (!strcmp(name, "assert")) {
    if (na != 1) die_loc(loc, "assert expects one argument");
    E *a = coerce_expr(elab_expr(fn, an[0], ty_bool, scope), ty_bool, loc, 0, "assert");
    E *e = e_builtin(B_ASSERT, loc, ty_unit, 1);
    e->args[0] = a;
    return e;
  }
  if (!strcmp(name, "panic")) {
    if (na != 1) die_loc(loc, "panic expects one argument");
    E *a = elab_to_text(fn, an[0], scope);
    E *e = e_builtin(B_PANIC, loc, ty_never, 1);
    e->args[0] = a;
    return e;
  }
  if (!strcmp(name, "write-text!")) {
    if (na != 2) die_loc(loc, "write-text! expects 2 arguments");
    E *a = coerce_expr(elab_expr(fn, an[0], ty_text, scope), ty_text, loc, 1, "write-text!");
    E *b = coerce_expr(elab_expr(fn, an[1], ty_text, scope), ty_text, loc, 1, "write-text!");
    E *e = e_builtin(B_WRITE_TEXT, loc, ty_bool, 2);
    e->args[0] = a; e->args[1] = b;
    return e;
  }
  if (!strcmp(name, "read-file") || !strcmp(name, "write-file")) {
    Type *outcome = NULL;
    if (g_prog->bp_outcome && g_prog->problem_type) {
      Type *ok = !strcmp(name, "read-file") ? ty_text : ty_unit;
      Type *a2[2] = { ok, g_prog->problem_type };
      outcome = instantiate_bp(g_prog->bp_outcome, a2, 2);
    } else outcome = type_var("outcome", NULL);
    if (!strcmp(name, "read-file")) {
      if (na != 1) die_loc(loc, "read-file expects 1 argument");
      E *a = coerce_expr(elab_expr(fn, an[0], ty_text, scope), ty_text, loc, 1, "read-file");
      E *e = e_builtin(B_READ_FILE, loc, outcome, 1);
      e->args[0] = a;
      return e;
    }
    if (na != 2) die_loc(loc, "write-file expects 2 arguments");
    E *a = coerce_expr(elab_expr(fn, an[0], ty_text, scope), ty_text, loc, 1, "write-file");
    E *b = coerce_expr(elab_expr(fn, an[1], ty_text, scope), ty_text, loc, 1, "write-file");
    E *e = e_builtin(B_WRITE_FILE, loc, outcome, 2);
    e->args[0] = a; e->args[1] = b;
    return e;
  }
  if (!strcmp(name, "spawn")) {
    if (na != 1) die_loc(loc, "spawn expects one closure");
    E *cl = elab_expr(fn, an[0], NULL, scope);
    Type *ct = type_resolve(cl->ty);
    if (ct->kind == TY_VIEW || ct->kind == TY_EDIT) { cl = e_unary(E_DEREF, loc, cl, type_resolve(ct->elem)); ct = type_resolve(cl->ty); }
    if (ct->kind != TY_CLOSURE || ct->ncparams != 0)
      die_loc(loc, "spawn expects a closure taking no arguments");
    E *e = e_builtin(B_SPAWN, loc, type_task(ct->cret), 1);
    e->args[0] = cl;
    return e;
  }
  if (!strcmp(name, "await")) {
    if (na != 1) die_loc(loc, "await expects one task");
    E *t = elab_expr(fn, an[0], NULL, scope);
    Type *tt = type_resolve(t->ty);
    if (tt->kind == TY_VIEW || tt->kind == TY_EDIT) { t = e_unary(E_DEREF, loc, t, type_resolve(tt->elem)); tt = type_resolve(t->ty); }
    if (tt->kind != TY_TASK) die_loc(loc, "await expects a Task");
    E *e = e_builtin(B_AWAIT, loc, type_resolve(tt->elem), 1);
    e->args[0] = t;
    return e;
  }
  if (!strcmp(name, "problem")) {
    if (na < 1) die_loc(loc, "problem expects a message");
    E *e = e_builtin(B_PROBLEM, loc, g_prog->problem_type ? g_prog->problem_type : type_var("Problem", NULL), 0);
    E *msg = coerce_expr(elab_expr(fn, an[0], ty_text, scope), ty_text, loc, 1, "problem message");
    e = e_builtin_add(e, msg);
    for (int i = 1; i < na; i++) e = e_builtin_add(e, elab_to_text(fn, an[i], scope));
    return e;
  }
  if (!strcmp(name, "with-context")) {
    if (na != 2) die_loc(loc, "with-context expects 2 arguments");
    Type *pt = g_prog->problem_type ? g_prog->problem_type : type_var("Problem", NULL);
    E *p = coerce_expr(elab_expr(fn, an[0], pt, scope), pt, loc, 1, "with-context");
    E *c = coerce_expr(elab_expr(fn, an[1], ty_text, scope), ty_text, loc, 1, "with-context");
    E *e = e_builtin(B_WITH_CONTEXT, loc, pt, 2);
    e->args[0] = p; e->args[1] = c;
    return e;
  }
  if (!strcmp(name, "__token-new")) {
    if (na != 0) die_loc(loc, "__token-new takes no arguments");
    Blueprint *bp = try_lookup_bp(fn->mod, "CancellationToken");
    Type *tt = bp ? instantiate_bp(bp, NULL, 0) : type_var("token", NULL);
    E *e = e_builtin(B_TOKEN_NEW, loc, tt, 0);
    return e;
  }
  if (!strcmp(name, "__token-cancel!") || !strcmp(name, "__token-cancelled?")) {
    if (na != 1) die_loc(loc, "%s expects one argument", name);
    Blueprint *bp = try_lookup_bp(fn->mod, "CancellationToken");
    Type *tt = bp ? instantiate_bp(bp, NULL, 0) : NULL;
    E *a = elab_expr(fn, an[0], NULL, scope);
    Type *at = type_resolve(a->ty);
    if (at->kind == TY_VIEW || at->kind == TY_EDIT) a = e_unary(E_DEREF, loc, a, type_resolve(at->elem));
    else if (tt) type_unify(at, tt, loc, "token");
    E *e = e_builtin(!strcmp(name, "__token-cancel!") ? B_TOKEN_CANCEL : B_TOKEN_CANCELLED, loc, ty_bool, 1);
    e->args[0] = a;
    return e;
  }
  if (!strcmp(name, "args")) {
    if (na != 0) die_loc(loc, "args takes no arguments");
    E *e = e_builtin(B_ARGS, loc, type_list(ty_text), 0);
    return e;
  }
  if (!strcmp(name, "system")) {
    if (na != 1) die_loc(loc, "system expects one argument");
    E *a = coerce_expr(elab_expr(fn, an[0], ty_text, scope), ty_text, loc, 1, "system");
    E *e = e_builtin(B_SYSTEM, loc, ty_int, 1);
    e->args[0] = a;
    return e;
  }
  if (!strcmp(name, "list-dir")) {
    if (na != 1) die_loc(loc, "list-dir expects one argument");
    E *a = coerce_expr(elab_expr(fn, an[0], ty_text, scope), ty_text, loc, 1, "list-dir");
    E *e = e_builtin(B_LIST_DIR, loc, type_list(ty_text), 1);
    e->args[0] = a;
    return e;
  }
  if (!strcmp(name, "env-get")) {
    if (na != 1) die_loc(loc, "env-get expects one argument");
    E *a = coerce_expr(elab_expr(fn, an[0], ty_text, scope), ty_text, loc, 1, "env-get");
    E *e = e_builtin(B_ENV_GET, loc, ty_text, 1);
    e->args[0] = a;
    return e;
  }
  if (!strcmp(name, "monotonic-ms")) {
    if (na != 0) die_loc(loc, "monotonic-ms takes no arguments");
    return e_builtin(B_MONOTONIC_MS, loc, ty_int, 0);
  }
  if (!strcmp(name, "monotonic-us")) {
    if (na != 0) die_loc(loc, "monotonic-us takes no arguments");
    return e_builtin(B_MONOTONIC_US, loc, ty_int, 0);
  }
  if (!strcmp(name, "unix-ms")) {
    if (na != 0) die_loc(loc, "unix-ms takes no arguments");
    return e_builtin(B_UNIX_MS, loc, ty_int, 0);
  }
  if (!strcmp(name, "sleep-ms")) {
    if (na != 1) die_loc(loc, "sleep-ms expects one argument");
    E *a = coerce_expr(elab_expr(fn, an[0], ty_int, scope), ty_int, loc, 1, "sleep-ms");
    E *e = e_builtin(B_SLEEP_MS, loc, ty_unit, 1);
    e->args[0] = a;
    return e;
  }
  if (!strcmp(name, "library-load")) {
    if (na != 1) die_loc(loc, "library-load expects a path");
    E *a = coerce_expr(elab_expr(fn, an[0], ty_text, scope), ty_text, loc, 1, "library-load");
    E *e = e_builtin(B_LIBRARY_LOAD, loc, ty_int, 1);
    e->args[0] = a;
    return e;
  }
  if (!strcmp(name, "library-symbol")) {
    if (na != 2) die_loc(loc, "library-symbol expects a base and symbol name");
    E *a = coerce_expr(elab_expr(fn, an[0], ty_int, scope), ty_int, loc, 1, "library-symbol");
    E *b = coerce_expr(elab_expr(fn, an[1], ty_text, scope), ty_text, loc, 1, "library-symbol");
    E *e = e_builtin(B_LIBRARY_SYMBOL, loc, ty_int, 2);
    e->args[0] = a;
    e->args[1] = b;
    return e;
  }
  if (!strcmp(name, "library-call1")) {
    if (na != 2) die_loc(loc, "library-call1 expects a function address and one Int argument");
    E *a = coerce_expr(elab_expr(fn, an[0], ty_int, scope), ty_int, loc, 1, "library-call1");
    E *b = coerce_expr(elab_expr(fn, an[1], ty_int, scope), ty_int, loc, 1, "library-call1");
    E *e = e_builtin(B_LIBRARY_CALL1, loc, ty_int, 2);
    e->args[0] = a;
    e->args[1] = b;
    return e;
  }
  if (!strcmp(name, "library-call")) {
    if (na < 2) die_loc(loc, "library-call expects a function address and at least one Int argument");
    E *e = e_builtin(B_LIBRARY_CALL, loc, ty_int, 0);
    for (int i = 0; i < na; i++) {
      E *a = coerce_expr(elab_expr(fn, an[i], ty_int, scope), ty_int, loc, 1, "library-call");
      e = e_builtin_add(e, a);
    }
    return e;
  }
  if (!strcmp(name, "text-from-bytes")) {
    if (na != 1) die_loc(loc, "text-from-bytes expects one argument");
    Type *lt = type_list(ty_int);
    E *a = coerce_expr(elab_expr(fn, an[0], lt, scope), lt, loc, 1, "text-from-bytes");
    E *e = e_builtin(B_TEXT_FROM_BYTES, loc, ty_text, 1);
    e->args[0] = a;
    return e;
  }
  if (!strcmp(name, "text-to-bytes")) {
    if (na != 1) die_loc(loc, "text-to-bytes expects one argument");
    E *a = coerce_expr(elab_expr(fn, an[0], ty_text, scope), ty_text, loc, 1, "text-to-bytes");
    E *e = e_builtin(B_TEXT_TO_BYTES, loc, type_list(ty_int), 1);
    e->args[0] = a;
    return e;
  }
  die_loc(loc, "unknown builtin '%s'", name);
  return NULL;
}

static int result_view_mismatch(Type *ret, Type *expected) {
  ret = type_resolve(ret); expected = type_resolve(expected);
  if (!ret || !expected) return 0;
  if (ret->kind == TY_VAR || expected->kind == TY_VAR) return 0;
  int rv = (ret->kind == TY_VIEW || ret->kind == TY_EDIT);
  int ev = (expected->kind == TY_VIEW || expected->kind == TY_EDIT);
  return rv != ev;
}

static E *elab_function_call(FuncInst *fn, FuncDecl *decl, Node *n, Type *expected, Scope *scope) {
  Loc loc = n->loc;
  int na = n->nkids - 1;
  if (na != decl->nparams)
    die_loc(loc, "function %s expects %d arguments, got %d", decl->name, decl->nparams, na);
  if (decl->is_extern) {
    FuncInst *fi = get_func_instance(decl, NULL, 0, loc);
    E **args = xcalloc((size_t)(na ? na : 1), sizeof(E *));
    for (int i = 0; i < na; i++)
      args[i] = elab_expr(fn, n->kids[i + 1], fi->param_types[i], scope);
    prepare_call_args(fi, args, na, loc);
    if (expected && !result_view_mismatch(fi->ret_type, expected))
      type_unify(fi->ret_type, expected, loc, "primitive result");
    E *call = e_new(E_EXTERN, loc, fi->ret_type);
    call->callee = fi;
    call->nargs = na;
    call->args = args;
    return call;
  }
  if (decl->ntparams > 0) {
    Type **targs = xcalloc((size_t)decl->ntparams, sizeof(Type *));
    TypeEnv env = {0};
    for (int i = 0; i < decl->ntparams; i++) {
      targs[i] = type_var(decl->tparams[i], NULL);
      env_set(&env, decl->tparams[i], targs[i]);
    }
    ParamMode *modes = xcalloc((size_t)decl->nparams, sizeof(ParamMode));
    Type **bases = xcalloc((size_t)decl->nparams, sizeof(Type *));
    for (int i = 0; i < decl->nparams; i++) {
      ParamMode m; Type *b;
      resolve_param_type(decl->mod, decl->params[i].type_node, &env, &m, &b);
      modes[i] = m; bases[i] = b;
    }
    Type *ret = resolve_type_node(decl->mod, decl->ret_node, &env);
    E **args = xcalloc((size_t)(na ? na : 1), sizeof(E *));
    for (int i = 0; i < na; i++) {
      E *arg = elab_expr(fn, n->kids[i + 1], bases[i], scope);
      Type *at = type_resolve(arg->ty);
      Type *ub = at;
      if (ub->kind == TY_VIEW || ub->kind == TY_EDIT) ub = type_resolve(ub->elem);
      type_unify(ub, bases[i], loc, "function argument");
      args[i] = arg;
    }
    if (expected && !result_view_mismatch(ret, expected))
      type_unify(ret, expected, loc, "function result");
    for (int i = 0; i < decl->ntparams; i++)
      type_finalize_var(targs[i], loc, "generic function call");
    FuncInst *fi = get_func_instance(decl, targs, decl->ntparams, loc);
    prepare_call_args(fi, args, na, loc);
    free(targs); free(modes); free(bases); free(env.names); free(env.types);
    E *call = e_new(E_CALL, loc, fi->ret_type);
    call->callee = fi;
    call->nargs = na;
    call->args = args;
    elaborate_func(fi);
    return call;
  }
  FuncInst *fi = get_func_instance(decl, NULL, 0, loc);
  E **args = xcalloc((size_t)(na ? na : 1), sizeof(E *));
  for (int i = 0; i < na; i++) {
    E *arg = elab_expr(fn, n->kids[i + 1], fi->param_types[i], scope);
    args[i] = arg;
  }
  prepare_call_args(fi, args, na, loc);
  if (expected && !result_view_mismatch(fi->ret_type, expected)) {
    char cbuf[128];
    snprintf(cbuf, sizeof cbuf, "function result of %s (expected %s)", decl->name, type_name(expected));
    type_unify(fi->ret_type, expected, loc, cbuf);
  }
  E *call = e_new(E_CALL, loc, fi->ret_type);
  call->callee = fi;
  call->nargs = na;
  call->args = args;
  elaborate_func(fi);
  return call;
}

static E *elab_lambda(FuncInst *outer, Node *n, Type *expected, Scope *scope) {
  FuncInst *fn = inst_new(outer->mod);
  fn->is_closure = 1;
  fn->parent = outer;
  fill_inst_from_cane(fn, n, outer->mod);
  register_inst(fn);
  TypeEnv oenv = make_fn_env(outer);
  resolve_func_sig_with_env(fn, &oenv);
  free(oenv.names); free(oenv.types);
  Scope ls = { scope, NULL, fn, NULL, NULL };
  for (int i = 0; i < fn->nparams; i++) scope_add(&ls, fn->param_vars[i]->name, fn->param_vars[i]);
  if (fn->nbody == 0) {
    fn->body_expr = e_new(E_UNIT, n->loc, ty_unit);
    type_unify(fn->body_expr->ty, fn->ret_type, n->loc, "closure body");
  } else if (fn->nbody == 1) {
    E *b = elab_expr(fn, fn->body[0], fn->ret_type, &ls);
    b = coerce_expr(b, fn->ret_type, fn->body[0]->loc, 1, "closure result");
    fn->body_expr = b;
  } else {
    Node **items = fn->body;
    int nb = fn->nbody;
    for (int i = 0; i < nb; i++) {
      if (node_list_head(items[i], "where")) die_loc(items[i]->loc, "where not allowed in closure");
    }
    E *seq = elab_do_sequence(fn, items, nb, fn->ret_type, &ls);
    fn->body_expr = seq;
  }
  fn->body_ready = 1;
  Type **cps = xcalloc((size_t)(fn->nparams ? fn->nparams : 1), sizeof(Type *));
  for (int i = 0; i < fn->nparams; i++)
    cps[i] = var_value_type_for_param(fn->param_modes[i], fn->param_types[i]);
  Type *cty = type_closure(cps, fn->nparams, fn->ret_type);
  free(cps);
  E *e = e_new(E_MAKE_CLOSURE, n->loc, cty);
  e->lambda = fn;
  e->ncaptures = fn->ncaptures;
  if (fn->ncaptures) {
    e->captures = xmalloc(sizeof(Var *) * (size_t)fn->ncaptures);
    for (int i = 0; i < fn->ncaptures; i++) e->captures[i] = fn->captures[i];
  }
  if (expected) type_unify(cty, expected, n->loc, "closure");
  return e;
}

static void elaborate_func(FuncInst *fn) {
  if (fn->body_ready || fn->body_elaborating) return;
  if (fn->is_extern) { fn->body_ready = 1; return; }
  resolve_func_sig(fn);
  fn->body_elaborating = 1;
  Scope fs = { NULL, NULL, fn, NULL, NULL };
  for (int i = 0; i < fn->nparams; i++)
    scope_add(&fs, fn->param_vars[i]->name, fn->param_vars[i]);
  /* collect where clauses */
  TypeEnv env = make_fn_env(fn);
  Node **items = fn->body;
  int nb = fn->nbody;
  Node **exec = xcalloc((size_t)(nb ? nb : 1), sizeof(Node *));
  int ne = 0;
  for (int i = 0; i < nb; i++) {
    Node *b = items[i];
    if (node_list_head(b, "where")) {
      if (b->nkids < 2) die_loc(b->loc, "malformed where clause");
      Node *lst = b->kids[1];
      /* Accept (where (Contract T)) or (where (Contract T) (Contract2 U)) */
      Node *constraints[32];
      int ncons = 0;
      if (lst->kind == N_LIST && lst->nkids > 0 && lst->kids[0]->kind == N_SYM) {
        Contract *testc = module_find_contract(g_prog->prelude_mod, lst->kids[0]->str);
        if (!testc) testc = module_find_contract(fn->mod, lst->kids[0]->str);
        if (testc) { constraints[ncons++] = lst; }
        else {
          for (int j = 0; j < lst->nkids && ncons < 32; j++) constraints[ncons++] = lst->kids[j];
        }
      }
      for (int c = 0; c < ncons; c++) {
        Node *cl = constraints[c];
        if (cl->kind != N_LIST || cl->nkids != 2 || cl->kids[0]->kind != N_SYM)
          die_loc(cl->loc, "malformed where constraint");
        Contract *cobj = lookup_contract(fn->mod, cl->kids[0]->str, cl->loc);
        Type *ct = resolve_type_node(fn->mod, cl->kids[1], &env);
        ImplMatch im = {0};
        if (!match_impl_for_contract(cobj, ct, &im, cl->loc))
          die_loc(cl->loc, "no implementation of %s for %s", cobj->name, type_name(ct));
        free(im.env.names); free(im.env.types);
        fn->wheres = xrealloc(fn->wheres, sizeof(WhereSpec) * (size_t)(fn->nwheres + 1));
        fn->wheres[fn->nwheres].contract = cobj;
        fn->wheres[fn->nwheres].type = ct;
        fn->wheres[fn->nwheres].loc = cl->loc;
        fn->nwheres++;
      }
    } else {
      exec[ne++] = b;
    }
  }
  free(env.names); free(env.types);
  if (ne == 0) {
    E *u = e_new(E_UNIT, (Loc){fn->mod->path, 0, 0}, ty_unit);
    type_unify(u->ty, fn->ret_type, (Loc){fn->mod->path, 0, 0}, "function result");
    fn->body_expr = u;
  } else if (ne == 1) {
    E *b = elab_expr(fn, exec[0], fn->ret_type, &fs);
    b = coerce_expr(b, fn->ret_type, exec[0]->loc, 1, "function result");
    fn->body_expr = b;
  } else {
    E *b = elab_do_sequence(fn, exec, ne, fn->ret_type, &fs);
    b = coerce_expr(b, fn->ret_type, exec[ne - 1]->loc, 1, "function result");
    fn->body_expr = b;
  }
  free(exec);
  fn->body_ready = 1;
  fn->body_elaborating = 0;
}

static void const_fill(ConstDecl *c, ConstDecl *from);

static void const_resolve(ConstDecl *c) {
  if (c->const_ready) return;
  c->const_ready = 1;
  Node *v = c->value;
  if (!v) die_loc(c->loc, "constant %s has no value", c->name);
  if (v->kind == N_INT) {
    c->lit_kind = 1; c->lit_i = v->ival; c->type = ty_int;
  } else if (v->kind == N_UINT) {
    c->lit_kind = 2; c->lit_u = v->uval; c->type = ty_u64;
  } else if (v->kind == N_FLOAT) {
    c->lit_kind = 3; c->lit_f = v->fval; c->type = ty_float;
  } else if (v->kind == N_STR) {
    c->lit_kind = 4; c->lit_s = xstrdup(v->str); c->lit_slen = v->slen; c->type = ty_text;
  } else if (v->kind == N_CHAR) {
    c->lit_kind = 5; c->lit_ch = v->ch; c->type = ty_char;
  } else if (v->kind == N_SYM) {
    if (!strcmp(v->str, "true") || !strcmp(v->str, "false")) {
      c->lit_kind = 6; c->lit_b = !strcmp(v->str, "true"); c->type = ty_bool;
    } else {
      ConstDecl *other = lookup_const(c->mod, v->str, v->loc, 1);
      const_resolve(other);
      const_fill(c, other);
    }
  } else if (v->kind == N_LIST && v->nkids == 3 && v->kids[0]->kind == N_SYM &&
             (!strcmp(v->kids[0]->str, "-") || !strcmp(v->kids[0]->str, "+"))) {
    /* simple folded integer constant */
    ConstDecl tmp1 = {0}, tmp2 = {0};
    tmp1.mod = c->mod; tmp1.value = v->kids[1]; tmp1.loc = v->loc; tmp1.name = c->name;
    tmp2.mod = c->mod; tmp2.value = v->kids[2]; tmp2.loc = v->loc; tmp2.name = c->name;
    const_resolve(&tmp1); const_resolve(&tmp2);
    if (tmp1.type == ty_int && tmp2.type == ty_int && tmp1.lit_kind == 1 && tmp2.lit_kind == 1) {
      c->lit_kind = 1; c->type = ty_int;
      c->lit_i = !strcmp(v->kids[0]->str, "-") ? tmp1.lit_i - tmp2.lit_i : tmp1.lit_i + tmp2.lit_i;
    } else die_loc(c->loc, "constant %s is not a constant expression", c->name);
  } else {
    die_loc(c->loc, "constant %s is not a compile-time constant", c->name);
  }
}

static void const_fill(ConstDecl *c, ConstDecl *from) {
  c->type = from->type;
  c->lit_kind = from->lit_kind;
  c->lit_i = from->lit_i;
  c->lit_u = from->lit_u;
  c->lit_f = from->lit_f;
  c->lit_s = from->lit_s ? xstrdup(from->lit_s) : NULL;
  c->lit_slen = from->lit_slen;
  c->lit_ch = from->lit_ch;
  c->lit_b = from->lit_b;
}

static void elaborate_consts(Program *prog) {
  for (int m = 0; m < prog->nmodules; m++) {
    Module *mod = prog->modules[m];
    for (int i = 0; i < mod->nconsts; i++) const_resolve(&mod->consts[i]);
  }
}

/* ------------------------------------------------------------------ */
/* Ownership, move, view, and reachability checking                    */
/* ------------------------------------------------------------------ */

typedef struct VarSet {
  Var **v;
  int n;
} VarSet;

static void vs_add(VarSet *s, Var *v) {
  for (int i = 0; i < s->n; i++) if (s->v[i] == v) return;
  s->v = xrealloc(s->v, sizeof(Var *) * (size_t)(s->n + 1));
  s->v[s->n++] = v;
}
static int vs_has(VarSet *s, Var *v) {
  for (int i = 0; i < s->n; i++) if (s->v[i] == v) return 1;
  return 0;
}
static void vs_del(VarSet *s, Var *v) {
  for (int i = 0; i < s->n; i++) {
    if (s->v[i] == v) {
      s->v[i] = s->v[s->n - 1];
      s->n--;
      return;
    }
  }
}
static void vs_union(VarSet *into, VarSet *from) {
  for (int i = 0; i < from->n; i++) vs_add(into, from->v[i]);
}
static VarSet vs_clone(VarSet *s) {
  VarSet c = {0};
  vs_union(&c, s);
  return c;
}
static void vs_free(VarSet *s) { free(s->v); s->v = NULL; s->n = 0; }
static int vs_equal(VarSet *a, VarSet *b) {
  if (a->n != b->n) return 0;
  for (int i = 0; i < a->n; i++) if (!vs_has(b, a->v[i])) return 0;
  return 1;
}
static int var_origins_contains(Var *v, Var *root) {
  for (int i = 0; i < v->norigins; i++) if (v->origins[i] == root) return 1;
  return 0;
}
static void var_add_origin(Var *v, Var *root) {
  if (var_origins_contains(v, root)) return;
  v->origins = xrealloc(v->origins, sizeof(Var *) * (size_t)(v->norigins + 1));
  v->origins[v->norigins++] = root;
}
static void var_set_origins(Var *v, VarSet *roots) {
  for (int i = 0; i < roots->n; i++) var_add_origin(v, roots->v[i]);
}

static int type_carries_borrow(Type *t) {
  t = type_resolve(t);
  if (!t) return 0;
  switch (t->kind) {
    case TY_VIEW: case TY_EDIT: case TY_RECORD: case TY_CHOICE:
    case TY_LIST: case TY_CLOSURE: case TY_TASK:
      return 1;
    default: return 0;
  }
}

static void summarize_function_origins(FuncInst *fn);

static int closure_info_from_expr(FuncInst *fn, E *e, int *out_mask, Var ***out_roots, int *out_n);

static void closure_info_default(Type *t, int *mask, Var ***roots, int *n) {
  *mask = 0; *roots = NULL; *n = 0;
  t = type_resolve(t);
  if (!t || t->kind != TY_CLOSURE) return;
  Type *rt = type_resolve(t->cret);
  if (!rt || (rt->kind != TY_VIEW && rt->kind != TY_EDIT)) return;
  Type *rb = type_resolve(rt->elem);
  for (int i = 0; i < t->ncparams && i < 31; i++) {
    Type *pt = type_resolve(t->cparams[i]);
    if (!pt) continue;
    if (pt->kind == TY_VIEW || pt->kind == TY_EDIT) {
      if (type_same(type_resolve(pt->elem), rb)) *mask |= (1 << i);
    } else if (type_same(pt, rb)) {
      /* A view parameter written bare in a closure type: treat as a borrow. */
      *mask |= (1 << i);
    }
  }
}

static int closure_info_from_expr(FuncInst *fn, E *e, int *out_mask, Var ***out_roots, int *out_n) {
  (void)fn;
  *out_mask = 0; *out_roots = NULL; *out_n = 0;
  if (!e) return 0;
  if (e->kind == E_MAKE_CLOSURE) {
    FuncInst *l = e->lambda;
    *out_mask = l->ret_param_mask;
    *out_n = l->nret_roots;
    if (l->nret_roots) {
      *out_roots = xmalloc(sizeof(Var *) * (size_t)l->nret_roots);
      memcpy(*out_roots, l->ret_roots, sizeof(Var *) * (size_t)l->nret_roots);
    }
    return 1;
  }
  if (e->kind == E_FUNC_VALUE) {
    summarize_function_origins(e->callee);
    *out_mask = e->callee->ret_param_mask;
    *out_n = e->callee->nret_roots;
    if (e->callee->nret_roots) {
      *out_roots = xmalloc(sizeof(Var *) * (size_t)e->callee->nret_roots);
      memcpy(*out_roots, e->callee->ret_roots, sizeof(Var *) * (size_t)e->callee->nret_roots);
    }
    return 1;
  }
  if (e->kind == E_VAR) {
    Var *v = e->var;
    if (v->is_closure_var) {
      *out_mask = v->ret_param_mask;
      *out_n = v->nret_roots;
      if (v->nret_roots) {
        *out_roots = xmalloc(sizeof(Var *) * (size_t)v->nret_roots);
        memcpy(*out_roots, v->ret_roots, sizeof(Var *) * (size_t)v->nret_roots);
      }
      return 1;
    }
    closure_info_default(v->type, out_mask, out_roots, out_n);
    return 1;
  }
  if (e->kind == E_DO && e->nargs > 0)
    return closure_info_from_expr(fn, e->args[e->nargs - 1], out_mask, out_roots, out_n);
  if (e->kind == E_IF) {
    int m1, n1, m2, n2; Var **r1, **r2;
    closure_info_from_expr(fn, e->b, &m1, &r1, &n1);
    closure_info_from_expr(fn, e->c, &m2, &r2, &n2);
    *out_mask = m1 | m2;
    *out_n = 0; *out_roots = NULL;
    for (int i = 0; i < n1; i++) { *out_roots = xrealloc(*out_roots, sizeof(Var *) * (size_t)(*out_n + 1)); (*out_roots)[(*out_n)++] = r1[i]; }
    for (int i = 0; i < n2; i++) { *out_roots = xrealloc(*out_roots, sizeof(Var *) * (size_t)(*out_n + 1)); (*out_roots)[(*out_n)++] = r2[i]; }
    free(r1); free(r2);
    return 1;
  }
  closure_info_default(e->ty, out_mask, out_roots, out_n);
  return 1;
}

static VarSet lvalue_origins(E *e) {
  VarSet out = {0};
  if (!e) return out;
  if (e->kind == E_VAR) {
    Var *v = e->var;
    if (v->mode == V_VIEW || v->mode == V_EDIT) {
      if (v->norigins > 0) {
        for (int i = 0; i < v->norigins; i++) vs_add(&out, v->origins[i]);
      } else vs_add(&out, v);
    } else {
      vs_add(&out, v);
      for (int i = 0; i < v->norigins; i++) vs_add(&out, v->origins[i]);
    }
    return out;
  }
  if (e->kind == E_GET || e->kind == E_ADDR || e->kind == E_DEREF)
    return lvalue_origins(e->a);
  if (e->kind == E_DO && e->nargs > 0)
    return lvalue_origins(e->args[e->nargs - 1]);
  if (e->kind == E_IF) {
    VarSet b = lvalue_origins(e->b);
    VarSet c = lvalue_origins(e->c);
    vs_union(&b, &c);
    vs_free(&c);
    return b;
  }
  if (e->kind == E_UNSAFE || e->kind == E_TO_TEXT)
    return lvalue_origins(e->a);
  return out;
}

static VarSet analyze_origins_expr(FuncInst *fn, E *e, VarSet *ret_acc);

static void summarize_function_origins(FuncInst *fn) {
  if (!fn || fn->origin_ready || fn->origin_busy) return;
  fn->origin_busy = 1;
  for (int i = 0; i < fn->nparams; i++) {
    Var *v = fn->param_vars[i];
    if ((v->mode == V_VIEW || v->mode == V_EDIT) && v->norigins == 0)
      var_add_origin(v, v);
  }
  VarSet ret_acc = {0};
  if (fn->body_expr) {
    VarSet br = analyze_origins_expr(fn, fn->body_expr, &ret_acc);
    vs_union(&ret_acc, &br);
    vs_free(&br);
  }
  /* Classify return origins and validate lifetime rules. */
  fn->ret_param_mask = 0;
  for (int i = 0; i < ret_acc.n; i++) {
    Var *r = ret_acc.v[i];
    if (r->owner == fn && r->is_param) {
      int idx = -1;
      for (int p = 0; p < fn->nparams; p++) if (fn->param_vars[p] == r) { idx = p; break; }
      if (r->mode == V_VIEW) {
        if (idx >= 0 && idx < 31) fn->ret_param_mask |= (1 << idx);
        else if (idx >= 31) die_loc(fn->ret_node->loc, "too many parameters for view return");
      } else if (r->mode == V_TAKE) {
        die_loc(fn->ret_node->loc, "cannot return a view of taken parameter '%s' in %s", r->name, fn->name);
      } else if (r->mode == V_EDIT) {
        die_loc(fn->ret_node->loc, "cannot return a view of edit parameter '%s' in %s", r->name, fn->name);
      } else {
        die_loc(fn->ret_node->loc, "cannot return a view of owned parameter '%s' in %s", r->name, fn->name);
      }
    } else if (r->is_param && (r->mode == V_VIEW || (r->mode == V_EDIT && fn->is_closure))) {
      /* captured outer view/edit parameter flowing through a closure */
      int found = 0;
      for (int j = 0; j < fn->nret_roots; j++) if (fn->ret_roots[j] == r) { found = 1; break; }
      if (!found) {
        fn->ret_roots = xrealloc(fn->ret_roots, sizeof(Var *) * (size_t)(fn->nret_roots + 1));
        fn->ret_roots[fn->nret_roots++] = r;
      }
    } else {
      Loc rl = fn->ret_node ? fn->ret_node->loc : (Loc){fn->mod->path, 1, 1};
      die_loc(rl, "view escapes its region: value derived from local '%s' cannot be returned from %s",
              r->name, fn->name ? fn->name : "closure");
    }
  }
  vs_free(&ret_acc);
  fn->origin_ready = 1;
  fn->origin_busy = 0;
}

static VarSet analyze_origins_expr(FuncInst *fn, E *e, VarSet *ret_acc) {
  VarSet res = {0};
  if (!e) return res;
  switch (e->kind) {
    case E_INT: case E_UINT: case E_FLOAT: case E_BOOL: case E_CHAR:
    case E_STR: case E_UNIT: case E_CONST: case E_CONTINUE:
      return res;
    case E_VAR: {
      Var *v = e->var;
      for (int i = 0; i < v->norigins; i++) vs_add(&res, v->origins[i]);
      return res;
    }
    case E_FUNC_VALUE:
      summarize_function_origins(e->callee);
      return res;
    case E_LET: {
      VarSet rhs = analyze_origins_expr(fn, e->a, ret_acc);
      if (type_carries_borrow(e->var->type)) var_set_origins(e->var, &rhs);
      if (type_resolve(e->var->type)->kind == TY_CLOSURE) {
        int mask, nroots; Var **roots;
        closure_info_from_expr(fn, e->a, &mask, &roots, &nroots);
        e->var->is_closure_var = 1;
        e->var->ret_param_mask = mask;
        for (int i = 0; i < e->var->nret_roots; i++) {}
        free(e->var->ret_roots);
        e->var->ret_roots = roots;
        e->var->nret_roots = nroots;
      }
      vs_free(&rhs);
      return res;
    }
    case E_DO: {
      for (int i = 0; i < e->nargs; i++) {
        VarSet child = analyze_origins_expr(fn, e->args[i], ret_acc);
        vs_free(&res);
        res = child;
      }
      return res;
    }
    case E_IF: {
      analyze_origins_expr(fn, e->a, ret_acc);
      VarSet b = analyze_origins_expr(fn, e->b, ret_acc);
      VarSet c = analyze_origins_expr(fn, e->c, ret_acc);
      vs_union(&b, &c);
      vs_free(&c);
      return b;
    }
    case E_WHILE:
      analyze_origins_expr(fn, e->a, ret_acc);
      analyze_origins_expr(fn, e->b, ret_acc);
      return res;
    case E_LOOP:
      analyze_origins_expr(fn, e->b, ret_acc);
      return res;
    case E_FOR:
      analyze_origins_expr(fn, e->a, ret_acc);
      analyze_origins_expr(fn, e->b, ret_acc);
      return res;
    case E_BREAK:
      if (e->a) return analyze_origins_expr(fn, e->a, ret_acc);
      return res;
    case E_RETURN: {
      VarSet r = analyze_origins_expr(fn, e->a, ret_acc);
      vs_union(ret_acc, &r);
      vs_free(&r);
      return res;
    }
    case E_PANIC:
      analyze_origins_expr(fn, e->a, ret_acc);
      return res;
    case E_CALL: {
      int na = e->nargs;
      VarSet *argos = xcalloc((size_t)(na ? na : 1), sizeof(VarSet));
      for (int i = 0; i < na; i++) argos[i] = analyze_origins_expr(fn, e->args[i], ret_acc);
      summarize_function_origins(e->callee);
      FuncInst *cal = e->callee;
      for (int i = 0; i < cal->nparams && i < 31; i++) {
        if (cal->ret_param_mask & (1 << i)) {
          if (i < na) vs_union(&res, &argos[i]);
        }
      }
      for (int i = 0; i < cal->nret_roots; i++) vs_add(&res, cal->ret_roots[i]);
      for (int i = 0; i < na; i++) vs_free(&argos[i]);
      free(argos);
      return res;
    }
    case E_EXTERN: {
      for (int i = 0; i < e->nargs; i++) {
        VarSet child = analyze_origins_expr(fn, e->args[i], ret_acc);
        vs_free(&child);
      }
      return res;
    }
    case E_CALL_CLOSURE: {
      analyze_origins_expr(fn, e->a, ret_acc);
      int na = e->nargs;
      VarSet *argos = xcalloc((size_t)(na ? na : 1), sizeof(VarSet));
      for (int i = 0; i < na; i++) argos[i] = analyze_origins_expr(fn, e->args[i], ret_acc);
      int mask, nroots; Var **roots;
      closure_info_from_expr(fn, e->a, &mask, &roots, &nroots);
      for (int i = 0; i < na && i < 31; i++) {
        if (mask & (1 << i)) vs_union(&res, &argos[i]);
      }
      for (int i = 0; i < nroots; i++) vs_add(&res, roots[i]);
      free(roots);
      for (int i = 0; i < na; i++) vs_free(&argos[i]);
      free(argos);
      return res;
    }
    case E_MAKE_CLOSURE: {
      summarize_function_origins(e->lambda);
      for (int i = 0; i < e->ncaptures; i++) {
        Var *c = e->captures[i];
        if (c->mode == V_VIEW || c->mode == V_EDIT) {
          if (c->norigins > 0) for (int j = 0; j < c->norigins; j++) vs_add(&res, c->origins[j]);
          else vs_add(&res, c);
        } else if (c->norigins > 0) {
          for (int j = 0; j < c->norigins; j++) vs_add(&res, c->origins[j]);
        }
      }
      return res;
    }
    case E_RECORD:
    case E_CHOICE: {
      for (int i = 0; i < e->nargs; i++) {
        VarSet a = analyze_origins_expr(fn, e->args[i], ret_acc);
        vs_union(&res, &a);
        vs_free(&a);
      }
      return res;
    }
    case E_GET: {
      VarSet b = analyze_origins_expr(fn, e->a, ret_acc);
      if (type_carries_borrow(e->ty)) return b;
      vs_free(&b);
      return res;
    }
    case E_ADDR: {
      VarSet in = analyze_origins_expr(fn, e->a, ret_acc);
      VarSet lo = lvalue_origins(e->a);
      vs_union(&in, &lo);
      vs_free(&lo);
      return in;
    }
    case E_DEREF:
      return analyze_origins_expr(fn, e->a, ret_acc);
    case E_ASSIGN_VAR: {
      VarSet rhs = analyze_origins_expr(fn, e->a, ret_acc);
      if (type_carries_borrow(e->var->type)) var_set_origins(e->var, &rhs);
      vs_free(&rhs);
      return res;
    }
    case E_SET_FIELD:
      analyze_origins_expr(fn, e->a, ret_acc);
      analyze_origins_expr(fn, e->b, ret_acc);
      return res;
    case E_TRY:
      analyze_origins_expr(fn, e->a, ret_acc);
      return res;
    case E_UNSAFE:
      return analyze_origins_expr(fn, e->a, ret_acc);
    case E_TO_TEXT:
      analyze_origins_expr(fn, e->a, ret_acc);
      return res;
    case E_BUILTIN: {
      int na = e->nargs;
      VarSet *argos = xcalloc((size_t)(na ? na : 1), sizeof(VarSet));
      for (int i = 0; i < na; i++) argos[i] = analyze_origins_expr(fn, e->args[i], ret_acc);
      int carry = 0;
      switch (e->builtin) {
        case B_LIST_LITERAL: case B_SPAWN: case B_PUSH: case B_SET_AT:
        case B_CLONE: case B_AWAIT:
          carry = 1; break;
        default: break;
      }
      if (carry) for (int i = 0; i < na; i++) vs_union(&res, &argos[i]);
      for (int i = 0; i < na; i++) vs_free(&argos[i]);
      free(argos);
      return res;
    }
    case E_MATCH: {
      analyze_origins_expr(fn, e->a, ret_acc);
      VarSet arms = {0};
      for (int i = 0; i < e->narms; i++) {
        if (e->arms[i].guard) analyze_origins_expr(fn, e->arms[i].guard, ret_acc);
        VarSet b = analyze_origins_expr(fn, e->arms[i].body, ret_acc);
        vs_union(&arms, &b);
        vs_free(&b);
      }
      return arms;
    }
  }
  return res;
}

/* ---- liveness and borrow conflict checking ---- */

static void pat_collect_vars(Pat *p, VarSet *out) {
  if (!p) return;
  if (p->kind == PK_BIND) vs_add(out, p->var);
  for (int i = 0; i < p->nkids; i++) pat_collect_vars(p->kids[i], out);
}

static Var *root_var_of_expr(E *e) {
  if (!e) return NULL;
  switch (e->kind) {
    case E_VAR: return e->var;
    case E_GET: case E_DEREF: case E_ADDR: case E_TO_TEXT: case E_UNSAFE:
      return root_var_of_expr(e->a);
    default: return NULL;
  }
}

static void check_write_conflict(Var *target, VarSet *live_after, Loc loc, const char *action) {
  if (!target) return;
  for (int i = 0; i < live_after->n; i++) {
    Var *v = live_after->v[i];
    if (v == target) continue;
    if (var_origins_contains(v, target))
      die_loc(loc, "cannot %s '%s' while a live view or borrow of it exists", action, target->name);
  }
}

typedef struct LoopLive {
  E *loop;
  VarSet break_live;
  VarSet continue_live;
  struct LoopLive *prev;
} LoopLive;

static VarSet live_expr(FuncInst *fn, E *e, VarSet after, LoopLive *ctx, int report);

static VarSet live_expr(FuncInst *fn, E *e, VarSet after, LoopLive *ctx, int report) {
  if (!e) return after;
  switch (e->kind) {
    case E_INT: case E_UINT: case E_FLOAT: case E_BOOL: case E_CHAR:
    case E_STR: case E_UNIT: case E_CONST: case E_FUNC_VALUE:
      return after;
    case E_VAR:
      vs_add(&after, e->var);
      return after;
    case E_LET: {
      vs_del(&after, e->var);
      return live_expr(fn, e->a, after, ctx, report);
    }
    case E_DO: {
      VarSet live = after;
      for (int i = e->nargs - 1; i >= 0; i--)
        live = live_expr(fn, e->args[i], live, ctx, report);
      return live;
    }
    case E_IF: {
      VarSet tb = live_expr(fn, e->b, vs_clone(&after), ctx, report);
      VarSet eb = live_expr(fn, e->c, vs_clone(&after), ctx, report);
      vs_union(&tb, &eb);
      vs_free(&eb);
      return live_expr(fn, e->a, tb, ctx, report);
    }
    case E_WHILE: {
      VarSet header = vs_clone(&after);
      for (int iter = 0; iter < 200; iter++) {
        LoopLive ll = { e, after, header, ctx };
        VarSet body_live = live_expr(fn, e->b, vs_clone(&header), &ll, 0);
        VarSet cond_after = vs_clone(&body_live);
        vs_union(&cond_after, &after);
        vs_free(&body_live);
        VarSet newh = live_expr(fn, e->a, cond_after, &ll, 0);
        if (vs_equal(&newh, &header)) { vs_free(&newh); break; }
        vs_free(&header);
        header = newh;
      }
      LoopLive ll = { e, after, header, ctx };
      VarSet body_live = live_expr(fn, e->b, vs_clone(&header), &ll, report);
      VarSet cond_after = vs_clone(&body_live);
      vs_union(&cond_after, &after);
      vs_free(&body_live);
      VarSet res = live_expr(fn, e->a, cond_after, &ll, report);
      vs_free(&header);
      return res;
    }
    case E_LOOP: {
      VarSet header = vs_clone(&after);
      for (int iter = 0; iter < 200; iter++) {
        LoopLive ll = { e, after, header, ctx };
        VarSet newh = live_expr(fn, e->b, vs_clone(&header), &ll, 0);
        if (vs_equal(&newh, &header)) { vs_free(&newh); break; }
        vs_free(&header);
        header = newh;
      }
      LoopLive ll = { e, after, header, ctx };
      VarSet res = live_expr(fn, e->b, vs_clone(&header), &ll, report);
      vs_free(&header);
      return res;
    }
    case E_FOR: {
      VarSet pvs = {0};
      pat_collect_vars(e->pat, &pvs);
      VarSet header = vs_clone(&after);
      for (int iter = 0; iter < 200; iter++) {
        LoopLive ll = { e, after, header, ctx };
        VarSet body_live = live_expr(fn, e->b, vs_clone(&header), &ll, 0);
        for (int i = 0; i < pvs.n; i++) vs_del(&body_live, pvs.v[i]);
        vs_union(&body_live, &after);
        if (vs_equal(&body_live, &header)) { vs_free(&body_live); break; }
        vs_free(&header);
        header = body_live;
      }
      LoopLive ll = { e, after, header, ctx };
      VarSet body_live = live_expr(fn, e->b, vs_clone(&header), &ll, report);
      for (int i = 0; i < pvs.n; i++) vs_del(&body_live, pvs.v[i]);
      vs_union(&body_live, &header);
      VarSet res = live_expr(fn, e->a, body_live, ctx, report);
      vs_free(&header);
      vs_free(&pvs);
      return res;
    }
    case E_BREAK: {
      LoopLive *ll = ctx;
      while (ll && ll->loop != e->target_loop) ll = ll->prev;
      VarSet bl = ll ? vs_clone(&ll->break_live) : vs_clone(&after);
      if (e->a) {
        VarSet v = live_expr(fn, e->a, bl, ctx, report);
        return v;
      }
      return bl;
    }
    case E_CONTINUE: {
      LoopLive *ll = ctx;
      while (ll && ll->loop != e->target_loop) ll = ll->prev;
      if (ll) return vs_clone(&ll->continue_live);
      return after;
    }
    case E_RETURN: {
      VarSet empty = {0};
      if (e->a) return live_expr(fn, e->a, empty, ctx, report);
      return empty;
    }
    case E_PANIC: {
      VarSet empty = {0};
      return live_expr(fn, e->a, empty, ctx, report);
    }
    case E_CALL: {
      if (report && e->callee) {
        for (int i = 0; i < e->nargs; i++) {
          if (i < e->callee->nparams && e->callee->param_modes[i] == PM_EDIT) {
            Var *target = root_var_of_expr(e->args[i]);
            check_write_conflict(target, &after, e->loc, "mutate through edit borrow");
          }
        }
      }
      VarSet live = after;
      for (int i = e->nargs - 1; i >= 0; i--)
        live = live_expr(fn, e->args[i], live, ctx, report);
      return live;
    }
    case E_EXTERN: {
      VarSet live = after;
      for (int i = e->nargs - 1; i >= 0; i--)
        live = live_expr(fn, e->args[i], live, ctx, report);
      return live;
    }
    case E_CALL_CLOSURE: {
      if (report) {
        Type *ct = type_resolve(e->a->ty);
        if (ct->kind == TY_CLOSURE) {
          for (int i = 0; i < e->nargs && i < ct->ncparams; i++) {
            Type *pt = type_resolve(ct->cparams[i]);
            if (pt->kind == TY_EDIT) {
              Var *target = root_var_of_expr(e->args[i]);
              check_write_conflict(target, &after, e->loc, "mutate through edit borrow");
            }
          }
        }
      }
      VarSet live = after;
      for (int i = e->nargs - 1; i >= 0; i--)
        live = live_expr(fn, e->args[i], live, ctx, report);
      live = live_expr(fn, e->a, live, ctx, report);
      return live;
    }
    case E_BUILTIN: {
      if (e->builtin == B_PANIC) {
        VarSet empty = {0};
        if (e->nargs) return live_expr(fn, e->args[0], empty, ctx, report);
        return empty;
      }
      VarSet live = after;
      for (int i = e->nargs - 1; i >= 0; i--)
        live = live_expr(fn, e->args[i], live, ctx, report);
      return live;
    }
    case E_MAKE_CLOSURE:
      return after;
    case E_RECORD:
    case E_CHOICE: {
      VarSet live = after;
      for (int i = e->nargs - 1; i >= 0; i--)
        live = live_expr(fn, e->args[i], live, ctx, report);
      return live;
    }
    case E_GET:
      return live_expr(fn, e->a, after, ctx, report);
    case E_ADDR:
      return live_expr(fn, e->a, after, ctx, report);
    case E_DEREF:
      return live_expr(fn, e->a, after, ctx, report);
    case E_TO_TEXT:
      return live_expr(fn, e->a, after, ctx, report);
    case E_UNSAFE:
      return live_expr(fn, e->a, after, ctx, report);
    case E_TRY:
      return live_expr(fn, e->a, after, ctx, report);
    case E_ASSIGN_VAR: {
      if (report) {
        Var *target = e->var;
        check_write_conflict(target, &after, e->loc, "assign to");
      }
      vs_del(&after, e->var);
      return live_expr(fn, e->a, after, ctx, report);
    }
    case E_SET_FIELD: {
      if (report) {
        Var *target = root_var_of_expr(e->a);
        check_write_conflict(target, &after, e->loc, "mutate field of");
      }
      VarSet live_rhs = live_expr(fn, e->b, vs_clone(&after), ctx, report);
      return live_expr(fn, e->a, live_rhs, ctx, report);
    }
    case E_MATCH: {
      VarSet arms_live = {0};
      for (int i = 0; i < e->narms; i++) {
        VarSet pvs = {0};
        pat_collect_vars(e->arms[i].pat, &pvs);
        VarSet bl = live_expr(fn, e->arms[i].body, vs_clone(&after), ctx, report);
        if (e->arms[i].guard)
          bl = live_expr(fn, e->arms[i].guard, bl, ctx, report);
        for (int j = 0; j < pvs.n; j++) vs_del(&bl, pvs.v[j]);
        vs_union(&arms_live, &bl);
        vs_free(&bl);
        vs_free(&pvs);
      }
      return live_expr(fn, e->a, arms_live, ctx, report);
    }
  }
  return after;
}

/* ---- move / availability / reachability checking ---- */

typedef struct MoveCtx {
  E *loop;
  VarSet breaks;
  VarSet conts;
  int has_break;
  int has_continue;
  struct MoveCtx *prev;
} MoveCtx;

typedef struct Flow {
  int normal;
  VarSet moved;
} Flow;

static Flow flow_norm(VarSet m) { Flow f; f.normal = 1; f.moved = m; return f; }
static Flow flow_div(VarSet m) { Flow f; f.normal = 0; f.moved = m; return f; }

static void check_use_var(Var *v, VarSet *moved, Loc loc, int report) {
  if (!report) return;
  if (vs_has(moved, v))
    die_loc(loc, "use of moved value '%s'", v->name);
}

static void move_var(Var *v, VarSet *moved, Loc loc, int report, int forbid_move) {
  if (!v) return;
  if (type_is_copy(v->type)) return;
  if (v->mode == V_VIEW || v->mode == V_EDIT) return;
  if (forbid_move && report)
    die_loc(loc, "cannot move '%s' inside a match guard", v->name);
  vs_add(moved, v);
}

static Flow move_expr(FuncInst *fn, E *e, VarSet *state, MoveCtx *ctx, int report, int forbid_move);

static Flow move_expr(FuncInst *fn, E *e, VarSet *state, MoveCtx *ctx, int report, int forbid_move) {
  (void)fn;
  if (!e) return flow_norm(vs_clone(state));
  switch (e->kind) {
    case E_INT: case E_UINT: case E_FLOAT: case E_BOOL: case E_CHAR:
    case E_STR: case E_UNIT: case E_CONST: case E_FUNC_VALUE:
    case E_MAKE_CLOSURE:
      return flow_norm(vs_clone(state));
    case E_VAR:
      check_use_var(e->var, state, e->loc, report);
      return flow_norm(vs_clone(state));
    case E_LET: {
      Flow f = move_expr(fn, e->a, state, ctx, report, forbid_move);
      if (!f.normal) return f;
      if (e->a->kind == E_VAR && !type_is_copy(e->a->ty) && !type_is_viewish(e->a->ty)) {
        Var *src = e->a->var;
        if (!(src->mode == V_VIEW || src->mode == V_EDIT))
          move_var(src, &f.moved, e->loc, report, forbid_move);
      }
      vs_del(&f.moved, e->var);
      return f;
    }
    case E_DO: {
      VarSet cur = vs_clone(state);
      Flow f = flow_norm(cur);
      for (int i = 0; i < e->nargs; i++) {
        if (!f.normal) {
          if (report) die_loc(e->args[i]->loc, "unreachable code after return, break, or panic");
          return f;
        }
        VarSet in = f.moved;
        f = move_expr(fn, e->args[i], &in, ctx, report, forbid_move);
        vs_free(&in);
      }
      return f;
    }
    case E_IF: {
      Flow cf = move_expr(fn, e->a, state, ctx, report, forbid_move);
      if (!cf.normal) return cf;
      VarSet m1 = vs_clone(&cf.moved), m2 = vs_clone(&cf.moved);
      Flow tf = move_expr(fn, e->b, &m1, ctx, report, forbid_move);
      Flow ef = move_expr(fn, e->c, &m2, ctx, report, forbid_move);
      int normal = tf.normal || ef.normal;
      VarSet out = {0};
      if (tf.normal) vs_union(&out, &tf.moved);
      if (ef.normal) vs_union(&out, &ef.moved);
      vs_free(&tf.moved); vs_free(&ef.moved); vs_free(&cf.moved);
      return normal ? flow_norm(out) : flow_div(out);
    }
    case E_WHILE: {
      VarSet header = vs_clone(state);
      for (int iter = 0; iter < 200; iter++) {
        MoveCtx mc = { e, {0}, {0}, 0, 0, ctx };
        VarSet hs = vs_clone(&header);
        Flow cf = move_expr(fn, e->a, &hs, &mc, 0, forbid_move);
        VarSet back = {0};
        if (cf.normal) {
          Flow bf = move_expr(fn, e->b, &cf.moved, &mc, 0, forbid_move);
          if (bf.normal) vs_union(&back, &bf.moved);
          vs_union(&back, &mc.conts);
          vs_free(&bf.moved);
        }
        vs_free(&cf.moved);
        vs_union(&back, state);
        if (vs_equal(&back, &header)) { vs_free(&back); vs_free(&mc.breaks); vs_free(&mc.conts); break; }
        vs_free(&header);
        header = back;
        vs_free(&mc.breaks); vs_free(&mc.conts);
      }
      MoveCtx mc = { e, {0}, {0}, 0, 0, ctx };
      VarSet hs = vs_clone(&header);
      Flow cf = move_expr(fn, e->a, &hs, &mc, report, forbid_move);
      Flow bf = cf.normal ? move_expr(fn, e->b, &cf.moved, &mc, report, forbid_move) : flow_div((VarSet){0});
      VarSet out = {0};
      if (cf.normal) vs_union(&out, &cf.moved);
      if (mc.has_break) vs_union(&out, &mc.breaks);
      int normal = cf.normal || mc.has_break;
      vs_free(&cf.moved); vs_free(&bf.moved); vs_free(&mc.breaks); vs_free(&mc.conts); vs_free(&header);
      return normal ? flow_norm(out) : flow_div(out);
    }
    case E_LOOP: {
      VarSet header = vs_clone(state);
      for (int iter = 0; iter < 200; iter++) {
        MoveCtx mc = { e, {0}, {0}, 0, 0, ctx };
        VarSet hs = vs_clone(&header);
        Flow bf = move_expr(fn, e->b, &hs, &mc, 0, forbid_move);
        VarSet back = {0};
        if (bf.normal) vs_union(&back, &bf.moved);
        vs_union(&back, &mc.conts);
        vs_union(&back, state);
        vs_free(&bf.moved); vs_free(&mc.breaks); vs_free(&mc.conts);
        if (vs_equal(&back, &header)) { vs_free(&back); break; }
        vs_free(&header);
        header = back;
      }
      MoveCtx mc = { e, {0}, {0}, 0, 0, ctx };
      VarSet hs = vs_clone(&header);
      Flow bf = move_expr(fn, e->b, &hs, &mc, report, forbid_move);
      VarSet out = {0};
      if (mc.has_break) vs_union(&out, &mc.breaks);
      int normal = mc.has_break;
      vs_free(&bf.moved); vs_free(&mc.breaks); vs_free(&mc.conts); vs_free(&header);
      return normal ? flow_norm(out) : flow_div(out);
    }
    case E_FOR: {
      Flow itf = move_expr(fn, e->a, state, ctx, report, forbid_move);
      if (!itf.normal) return itf;
      VarSet pvs = {0};
      pat_collect_vars(e->pat, &pvs);
      VarSet header = vs_clone(&itf.moved);
      for (int iter = 0; iter < 200; iter++) {
        MoveCtx mc = { e, {0}, {0}, 0, 0, ctx };
        VarSet hs = vs_clone(&header);
        Flow bf = move_expr(fn, e->b, &hs, &mc, 0, forbid_move);
        VarSet back = {0};
        if (bf.normal) vs_union(&back, &bf.moved);
        vs_union(&back, &mc.conts);
        for (int i = 0; i < pvs.n; i++) vs_del(&back, pvs.v[i]);
        vs_union(&back, &itf.moved);
        vs_free(&bf.moved); vs_free(&mc.breaks); vs_free(&mc.conts);
        if (vs_equal(&back, &header)) { vs_free(&back); break; }
        vs_free(&header);
        header = back;
      }
      MoveCtx mc = { e, {0}, {0}, 0, 0, ctx };
      VarSet hs = vs_clone(&header);
      Flow bf = move_expr(fn, e->b, &hs, &mc, report, forbid_move);
      VarSet out = vs_clone(&header);
      if (mc.has_break) vs_union(&out, &mc.breaks);
      for (int i = 0; i < pvs.n; i++) vs_del(&out, pvs.v[i]);
      vs_free(&bf.moved); vs_free(&mc.breaks); vs_free(&mc.conts);
      vs_free(&header); vs_free(&pvs); vs_free(&itf.moved);
      return flow_norm(out);
    }
    case E_BREAK: {
      VarSet st = vs_clone(state);
      if (e->a) {
        Flow vf = move_expr(fn, e->a, &st, ctx, report, forbid_move);
        vs_free(&st);
        st = vs_clone(&vf.moved);
        vs_free(&vf.moved);
      }
      MoveCtx *mc = ctx;
      while (mc && mc->loop != e->target_loop) mc = mc->prev;
      if (mc) {
        vs_union(&mc->breaks, &st);
        mc->has_break = 1;
      }
      return flow_div(st);
    }
    case E_CONTINUE: {
      MoveCtx *mc = ctx;
      while (mc && mc->loop != e->target_loop) mc = mc->prev;
      if (mc) {
        vs_union(&mc->conts, state);
        mc->has_continue = 1;
      }
      return flow_div(vs_clone(state));
    }
    case E_RETURN: {
      VarSet st = vs_clone(state);
      if (e->a) {
        Flow vf = move_expr(fn, e->a, &st, ctx, report, forbid_move);
        vs_free(&st);
        st = vs_clone(&vf.moved);
        vs_free(&vf.moved);
      }
      return flow_div(st);
    }
    case E_PANIC: {
      VarSet st = vs_clone(state);
      Flow vf = move_expr(fn, e->a, &st, ctx, report, forbid_move);
      vs_free(&vf.moved);
      return flow_div((VarSet){0});
    }
    case E_CALL: {
      VarSet st = vs_clone(state);
      for (int i = 0; i < e->nargs; i++) {
        Flow af = move_expr(fn, e->args[i], &st, ctx, report, forbid_move);
        vs_free(&st);
        st = vs_clone(&af.moved);
        vs_free(&af.moved);
        if (!af.normal) return flow_div(st);
        if (e->callee && i < e->callee->nparams) {
          ParamMode m = e->callee->param_modes[i];
          if (m == PM_OWNED || m == PM_TAKE) {
            E *arg = e->args[i];
            if (arg->kind == E_VAR && !type_is_copy(arg->ty) && !type_is_viewish(arg->ty))
              move_var(arg->var, &st, arg->loc, report, forbid_move);
          }
        }
      }
      return flow_norm(st);
    }
    case E_EXTERN: {
      VarSet st = vs_clone(state);
      for (int i = 0; i < e->nargs; i++) {
        Flow af = move_expr(fn, e->args[i], &st, ctx, report, forbid_move);
        vs_free(&st);
        st = vs_clone(&af.moved);
        vs_free(&af.moved);
        if (!af.normal) return flow_div(st);
        if (e->callee && i < e->callee->nparams) {
          ParamMode m = e->callee->param_modes[i];
          if (m == PM_OWNED || m == PM_TAKE) {
            E *arg = e->args[i];
            if (arg->kind == E_VAR && !type_is_copy(arg->ty) && !type_is_viewish(arg->ty))
              move_var(arg->var, &st, arg->loc, report, forbid_move);
          }
        }
      }
      return flow_norm(st);
    }
    case E_CALL_CLOSURE: {
      VarSet st = vs_clone(state);
      for (int i = 0; i < e->nargs; i++) {
        Flow af = move_expr(fn, e->args[i], &st, ctx, report, forbid_move);
        vs_free(&st);
        st = vs_clone(&af.moved);
        vs_free(&af.moved);
        if (!af.normal) return flow_div(st);
      }
      Flow cf = move_expr(fn, e->a, &st, ctx, report, forbid_move);
      vs_free(&st);
      return cf;
    }
    case E_BUILTIN: {
      VarSet st = vs_clone(state);
      for (int i = 0; i < e->nargs; i++) {
        Flow af = move_expr(fn, e->args[i], &st, ctx, report, forbid_move);
        vs_free(&st);
        st = vs_clone(&af.moved);
        vs_free(&af.moved);
        if (!af.normal) return flow_div(st);
      }
      if (e->builtin == B_PANIC) return flow_div(st);
      if (e->builtin == B_LIST_LITERAL) {
        for (int i = 0; i < e->nargs; i++) {
          E *arg = e->args[i];
          if (arg->kind == E_VAR && !type_is_copy(arg->ty) && !type_is_viewish(arg->ty))
            move_var(arg->var, &st, arg->loc, report, forbid_move);
        }
      } else if (e->builtin == B_PUSH || e->builtin == B_SET_AT) {
        E *arg = e->args[e->nargs - 1];
        if (arg->kind == E_VAR && !type_is_copy(arg->ty) && !type_is_viewish(arg->ty))
          move_var(arg->var, &st, arg->loc, report, forbid_move);
      }
      return flow_norm(st);
    }
    case E_RECORD:
    case E_CHOICE: {
      VarSet st = vs_clone(state);
      Type *ct = type_resolve(e->ctype);
      for (int i = 0; i < e->nargs; i++) {
        Flow af = move_expr(fn, e->args[i], &st, ctx, report, forbid_move);
        vs_free(&st);
        st = vs_clone(&af.moved);
        vs_free(&af.moved);
        if (!af.normal) return flow_div(st);
        Type *ft = NULL;
        if (e->kind == E_RECORD && ct && i < ct->nfields) ft = type_resolve(ct->fields[i].type);
        if (e->kind == E_CHOICE && ct && e->variant_tag < ct->nvariants &&
            i < ct->variants[e->variant_tag].nfields)
          ft = type_resolve(ct->variants[e->variant_tag].fields[i].type);
        E *arg = e->args[i];
        if (ft && !type_is_copy(ft) && arg->kind == E_VAR &&
            !type_is_copy(arg->ty) && !type_is_viewish(arg->ty))
          move_var(arg->var, &st, arg->loc, report, forbid_move);
      }
      return flow_norm(st);
    }
    case E_GET: {
      Flow bf = move_expr(fn, e->a, state, ctx, report, forbid_move);
      return bf;
    }
    case E_ADDR: {
      Flow f = move_expr(fn, e->a, state, ctx, report, forbid_move);
      return f;
    }
    case E_DEREF:
    case E_TO_TEXT:
    case E_UNSAFE:
    case E_TRY:
      return move_expr(fn, e->a, state, ctx, report, forbid_move);
    case E_ASSIGN_VAR: {
      Flow f = move_expr(fn, e->a, state, ctx, report, forbid_move);
      if (!f.normal) return f;
      if (e->a->kind == E_VAR && e->a->var != e->var &&
          !type_is_copy(e->a->ty) && !type_is_viewish(e->a->ty))
        move_var(e->a->var, &f.moved, e->loc, report, forbid_move);
      vs_del(&f.moved, e->var);
      return f;
    }
    case E_SET_FIELD: {
      Flow bf = move_expr(fn, e->a, state, ctx, report, forbid_move);
      if (!bf.normal) return bf;
      Flow vf = move_expr(fn, e->b, &bf.moved, ctx, report, forbid_move);
      vs_free(&bf.moved);
      if (!vf.normal) return vf;
      if (e->b->kind == E_VAR && !type_is_copy(e->b->ty) && !type_is_viewish(e->b->ty))
        move_var(e->b->var, &vf.moved, e->loc, report, forbid_move);
      return vf;
    }
    case E_MATCH: {
      Flow sf = move_expr(fn, e->a, state, ctx, report, forbid_move);
      if (!sf.normal) return sf;
      VarSet out = {0};
      int any_normal = 0;
      for (int i = 0; i < e->narms; i++) {
        VarSet own = {0};
        pat_collect_vars(e->arms[i].pat, &own);
        VarSet st = vs_clone(&sf.moved);
        Flow gf = flow_norm(st);
        if (e->arms[i].guard) {
          Flow init = flow_norm(vs_clone(&sf.moved));
          gf = move_expr(fn, e->arms[i].guard, &st, ctx, report, 1);
          vs_free(&init.moved);
          if (!gf.normal) {
            vs_free(&gf.moved);
            vs_free(&own);
            continue;
          }
        }
        Flow bf = move_expr(fn, e->arms[i].body, &gf.moved, ctx, report, forbid_move);
        vs_free(&gf.moved);
        for (int j = 0; j < own.n; j++) vs_del(&bf.moved, own.v[j]);
        if (bf.normal) {
          any_normal = 1;
          vs_union(&out, &bf.moved);
        }
        vs_free(&bf.moved);
        vs_free(&own);
      }
      vs_free(&sf.moved);
      VarSet st = out;
      return any_normal ? flow_norm(st) : flow_div(st);
    }
  }
  return flow_norm(vs_clone(state));
}

static void check_function_ownership(FuncInst *fn) {
  if (!fn || fn->checked || fn->checking || !fn->body_expr) return;
  fn->checking = 1;
  VarSet initial = {0};
  Flow f = move_expr(fn, fn->body_expr, &initial, NULL, 1, 0);
  vs_free(&f.moved);
  vs_free(&initial);
  VarSet empty = {0};
  VarSet live = live_expr(fn, fn->body_expr, empty, NULL, 1);
  vs_free(&live);
  fn->checked = 1;
  fn->checking = 0;
}

/* ------------------------------------------------------------------ */
/* Native code generation                                              */
/* ------------------------------------------------------------------ */

static FuncInst *g_main_inst;
static FuncInst *g_cur_fn;
static int g_cur_epilogue;
static int g_cur_frameless;

static void emit_push_zero(void) { e8(0x6A); e8(0x00); }
static void emit_bool_normalize(void) {
  emit_test_rr(R_AX, R_AX);
  e8(0x0F); e8(0x95); e8(0xC0); /* setne al */
  emit_movzx_eax_al();
}

static int slot_disp(int slot) { return -8 * (slot + 1); }
static void emit_load_slot(int reg, int slot) {
  if (g_cur_frameless) die_fmt("internal: frame slot load in frameless function");
  emit_mov_r_mem(reg, R_BP, slot_disp(slot));
}
static void emit_store_slot(int slot, int reg) {
  if (g_cur_frameless) die_fmt("internal: frame slot store in frameless function");
  emit_mov_mem_r(R_BP, slot_disp(slot), reg);
}

static int func_code_label(FuncInst *fi) {
  if (!fi->asm_code_label) {
    fi->asm_code_label = asm_new_label();
    if (!fi->is_closure && fi->name && fi->mod) {
      Buf nb = {0};
      buf_printf(&nb, "%s.%s", fi->mod->name, fi->name);
      if (fi->self_type) {
        char *tn = type_name(fi->self_type);
        buf_putc(&nb, '@');
        for (const char *p = tn; *p; p++)
          buf_putc(&nb, (isalnum((unsigned char)*p) || *p == '_') ? *p : '_');
        free(tn);
      }
      if (fi->ntparams > 0 && fi->targs) {
        buf_putc(&nb, '#');
        for (int i = 0; i < fi->ntparams; i++) {
          if (i) buf_putc(&nb, '_');
          char *tn = fi->targs[i] ? type_name(fi->targs[i]) : xstrdup("any");
          for (const char *p = tn; *p; p++)
            buf_putc(&nb, (isalnum((unsigned char)*p) || *p == '_') ? *p : '_');
          free(tn);
        }
      }
      label_set_name(fi->asm_code_label, nb.data ? nb.data : "fn");
      free(nb.data);
    }
  }
  return fi->asm_code_label;
}
static int func_closure_label(FuncInst *fi) {
  if (fi->asm_closure_label) return fi->asm_closure_label;
  int cl = asm_new_label();
  fi->asm_closure_label = cl;
  d_align8();
  asm_bind_data(cl);
  size_t off = g_data.len;
  d_u64(0);
  add_fixup(2, off, func_code_label(fi), 0);
  return cl;
}
static const int g_call_arg_regs[6] = { R_DI, R_SI, R_DX, R_CX, R_8, R_9 };
static int func_fast_label(FuncInst *fi) {
  if (fi->asm_fast_label) return fi->asm_fast_label;
  int fl = asm_new_label();
  fi->asm_fast_label = fl;
  return fl;
}
static int func_can_fast_entry(FuncInst *fi) {
  if (!g_fast_entry_enabled) return 0;
  if (!fi || fi->is_closure || fi->is_extern || !fi->body_expr ||
      fi->nparams > 6) return 0;
  for (int i = 0; i < fi->nparams; i++) {
    Var *v = fi->param_vars ? fi->param_vars[i] : NULL;
    if (!v || v->is_captured || v->owner != fi) return 0;
  }
  return 1;
}
static int call_uses_fast_entry(FuncInst *caller, FuncInst *callee) {
  if (!caller || !callee || !func_can_fast_entry(callee)) return 0;
  if (!caller->mod || !callee->mod || caller->mod != callee->mod) return 0;
  if (caller->decl && callee->decl &&
      caller->decl->loc.file && callee->decl->loc.file &&
      strcmp(caller->decl->loc.file, callee->decl->loc.file) != 0)
    return 0;
  return 1;
}
static int int_const_i32(E *e, int32_t *out);
/* Recognize a 1-arg function whose body is `if (param <cmp> const) param else ...`.
   Call sites can answer that base case directly and avoid the call entirely. */
static int func_base_guard(FuncInst *callee, int *out_cc, int32_t *out_imm) {
  if (!callee || callee->nparams != 1 || !callee->param_vars ||
      !callee->param_vars[0] || !callee->body_expr ||
      callee->body_expr->kind != E_IF) return 0;
  Var *p = callee->param_vars[0];
  if (p->is_captured) return 0;
  Type *pt = type_resolve(p->type);
  if (!pt || (pt->kind != TY_INT && pt->kind != TY_U64)) return 0;
  E *cond = callee->body_expr->a;
  E *then = callee->body_expr->b;
  if (!cond || cond->kind != E_BUILTIN || cond->nargs != 2) return 0;
  if (cond->builtin < B_LT || cond->builtin > B_NE) return 0;
  E *left = cond->args[0], *right = cond->args[1];
  if (!left || left->kind != E_VAR || left->var != p) return 0;
  int32_t imm = 0;
  if (!int_const_i32(right, &imm)) return 0;
  if (!then || then->kind != E_VAR || then->var != p) return 0;
  int cc = CC_E;
  if (cond->builtin == B_LT) cc = CC_L;
  else if (cond->builtin == B_LE) cc = CC_LE;
  else if (cond->builtin == B_GT) cc = CC_G;
  else if (cond->builtin == B_GE) cc = CC_GE;
  else if (cond->builtin == B_EQ) cc = CC_E;
  else cc = CC_NE;
  *out_cc = cc;
  *out_imm = imm;
  return 1;
}

static void assign_slots_pat(FuncInst *fn, Pat *p);
static void assign_slots_e(FuncInst *fn, E *e);
static void assign_slots_pat(FuncInst *fn, Pat *p) {
  if (!p) return;
  if (p->slot < 0) p->slot = fn->n_slots++;
  for (int i = 0; i < p->nkids; i++) assign_slots_pat(fn, p->kids[i]);
}
static void assign_slots_e(FuncInst *fn, E *e) {
  if (!e) return;
  if (e->slot < 0) e->slot = fn->n_slots++;
  assign_slots_e(fn, e->a);
  assign_slots_e(fn, e->b);
  assign_slots_e(fn, e->c);
  for (int i = 0; i < e->nargs; i++) assign_slots_e(fn, e->args[i]);
  for (int i = 0; i < e->narms; i++) {
    assign_slots_pat(fn, e->arms[i].pat);
    assign_slots_e(fn, e->arms[i].guard);
    assign_slots_e(fn, e->arms[i].body);
  }
  if (e->pat) assign_slots_pat(fn, e->pat);
}

/* Callee-saved register pool for local variables in native codegen. */
static const int g_var_regs[] = { R_12, R_13, R_14, R_15, R_BX };
#define N_VAR_REGS ((int)(sizeof(g_var_regs) / sizeof(g_var_regs[0])))

static void mark_addr_taken_vars(E *e) {
  if (!e) return;
  if (e->kind == E_VAR) {
    if (e->var) e->var->addr_taken = 1;
    return;
  }
  mark_addr_taken_vars(e->a);
  mark_addr_taken_vars(e->b);
  mark_addr_taken_vars(e->c);
  for (int i = 0; i < e->nargs; i++) mark_addr_taken_vars(e->args[i]);
  for (int i = 0; i < e->narms; i++) {
    mark_addr_taken_vars(e->arms[i].guard);
    mark_addr_taken_vars(e->arms[i].body);
  }
}

static void scan_addr_taken_e(E *e) {
  if (!e) return;
  if (e->kind == E_ADDR) mark_addr_taken_vars(e->a);
  scan_addr_taken_e(e->a);
  scan_addr_taken_e(e->b);
  scan_addr_taken_e(e->c);
  for (int i = 0; i < e->nargs; i++) scan_addr_taken_e(e->args[i]);
  for (int i = 0; i < e->narms; i++) {
    scan_addr_taken_e(e->arms[i].guard);
    scan_addr_taken_e(e->arms[i].body);
  }
}

static void assign_regs(FuncInst *fn) {
  scan_addr_taken_e(fn->body_expr);
  int next = 0;
  for (int i = 0; i < fn->nlocals && next < N_VAR_REGS; i++) {
    Var *v = fn->locals[i];
    if (!v || v->owner != fn || v->is_captured || v->addr_taken) continue;
    if (v->is_global_const || v->is_closure_var || v->mode == V_EDIT) continue;
    if (v->slot < 0) continue;
    v->reg = g_var_regs[next++];
  }
}

static int var_reg_save_slot(FuncInst *fn, int reg) {
  for (int i = 0; i < N_VAR_REGS; i++)
    if (g_var_regs[i] == reg) return fn->n_slots + 256 + i;
  return -1;
}

static void emit_var_save_regs(FuncInst *fn, int save) {
  for (int i = 0; i < N_VAR_REGS; i++) {
    int used = 0;
    for (int j = 0; j < fn->nlocals; j++) {
      Var *v = fn->locals[j];
      if (v && v->owner == fn && v->reg == g_var_regs[i]) { used = 1; break; }
    }
    if (!used) continue;
    int slot = fn->n_slots + 256 + i;
    if (save) emit_store_slot(slot, g_var_regs[i]);
    else emit_load_slot(g_var_regs[i], slot);
  }
}

static void emit_expr(FuncInst *fn, E *e);
static void ensure_const_data(ConstDecl *c);
static void emit_to_text(FuncInst *fn, E *e);

static void emit_var_cell_ptr(FuncInst *fn, Var *v, int dst) {
  if (v->owner == fn) {
    emit_load_slot(dst, v->slot);
  } else {
    int idx = inst_find_capture(fn, v);
    if (idx < 0) die_fmt("internal: missing capture for '%s' in %s", v->name, fn->name ? fn->name : "?");
    emit_mov_r_mem(dst, R_BP, 16);
    emit_mov_r_mem(dst, dst, 8 + 8 * idx);
  }
}
static void emit_var_load_reg(FuncInst *fn, Var *v, int dst) {
  if (v->owner == fn && v->reg >= 0) {
    emit_mov_rr(dst, v->reg);
    return;
  }
  if (v->owner == fn && v->is_captured) {
    emit_load_slot(dst, v->slot);
    emit_mov_r_mem(dst, dst, 0);
  } else if (v->owner != fn) {
    int idx = inst_find_capture(fn, v);
    if (idx < 0) die_fmt("internal: missing capture for '%s' in %s", v->name, fn->name ? fn->name : "?");
    emit_mov_r_mem(dst, R_BP, 16);
    emit_mov_r_mem(dst, dst, 8 + 8 * idx);
    emit_mov_r_mem(dst, dst, 0);
  } else {
    emit_load_slot(dst, v->slot);
  }
}
static void emit_var_load(FuncInst *fn, Var *v) {
  emit_var_load_reg(fn, v, R_AX);
}
static void emit_var_store(FuncInst *fn, Var *v) {
  /* value in RAX */
  if (v->mode == V_EDIT) {
    if (v->owner == fn && v->reg >= 0) {
      emit_mov_rr(R_CX, v->reg);
      emit_mov_mem_r(R_CX, 0, R_AX);
      return;
    }
    emit_push(R_AX);
    emit_var_load(fn, v); /* stored edit pointer */
    emit_mov_rr(R_CX, R_AX);
    emit_pop(R_AX);
    emit_mov_mem_r(R_CX, 0, R_AX);
    return;
  }
  if (v->owner == fn && v->reg >= 0) {
    emit_mov_rr(v->reg, R_AX);
  } else if (v->owner == fn && v->is_captured) {
    emit_load_slot(R_CX, v->slot);
    emit_mov_mem_r(R_CX, 0, R_AX);
  } else if (v->owner != fn) {
    emit_var_cell_ptr(fn, v, R_CX);
    emit_mov_mem_r(R_CX, 0, R_AX);
  } else {
    emit_store_slot(v->slot, R_AX);
  }
}
static void emit_var_init(FuncInst *fn, Var *v) {
  /* value in RAX; allocates a fresh cell if captured in this function */
  if (v->owner == fn && v->reg >= 0) {
    emit_mov_rr(v->reg, R_AX);
  } else if (v->owner == fn && v->is_captured) {
    emit_push(R_AX);
    emit_mov_r_imm32(R_DI, 8);
    emit_call_label(RT.alloc);
    emit_pop(R_CX);
    emit_mov_mem_r(R_AX, 0, R_CX);
    emit_store_slot(v->slot, R_AX);
  } else if (v->owner != fn) {
    emit_var_store(fn, v);
  } else {
    emit_store_slot(v->slot, R_AX);
  }
}
static void emit_var_addr(FuncInst *fn, Var *v) {
  /* address of the value storage */
  if (v->owner == fn && v->reg >= 0)
    die_fmt("internal: address taken of register variable '%s'", v->name);
  if (v->owner == fn && v->is_captured) {
    emit_load_slot(R_AX, v->slot);
  } else if (v->owner != fn) {
    emit_var_cell_ptr(fn, v, R_AX);
  } else {
    emit_lea(R_AX, R_BP, slot_disp(v->slot));
  }
}

static void emit_mov_imm_reg(int dst, uint64_t v) {
  if (v <= 0xffffffffULL) emit_mov_r_imm32(dst, (uint32_t)v);
  else if (g_compact_imm && (int64_t)v >= INT32_MIN && (int64_t)v <= INT32_MAX)
    emit_mov_r_imm_sext32(dst, (int32_t)(int64_t)v);
  else emit_mov_r_imm64(dst, v);
}

static void emit_hardened_panic(int text_label) {
  emit_mov_r_label(R_DI, text_label, 0);
  emit_call_label(RT.panic);
  emit_hlt();
}

/* Branch over a panic when the flags from the just-emitted operation show no
   overflow (CC_NO for signed OF, CC_AE for unsigned CF carry/borrow). */
static void emit_hardened_flag_check(int no_overflow_cc) {
  if (!g_hardened) return;
  int ok = asm_new_label();
  emit_jcc_label(no_overflow_cc, ok);
  emit_hardened_panic(RT.lbl_overflow_err);
  asm_bind_code(ok);
}

static void emit_checked_add_rr(int dst, int src, int is_u64) {
  emit_add_rr(dst, src);
  emit_hardened_flag_check(is_u64 ? CC_AE : CC_NO);
}
static void emit_checked_sub_rr(int dst, int src, int is_u64) {
  emit_sub_rr(dst, src);
  emit_hardened_flag_check(is_u64 ? CC_AE : CC_NO);
}
static void emit_checked_add_imm(int dst, int32_t imm, int is_u64) {
  emit_add_imm(dst, imm);
  emit_hardened_flag_check(is_u64 ? CC_AE : CC_NO);
}
static void emit_checked_sub_imm(int dst, int32_t imm, int is_u64) {
  emit_sub_imm(dst, imm);
  emit_hardened_flag_check(is_u64 ? CC_AE : CC_NO);
}
static void emit_checked_mul_rr(int dst, int src, int is_u64) {
  if (!g_hardened || !is_u64) {
    emit_imul_rr(dst, src);
    emit_hardened_flag_check(CC_NO);
    return;
  }
  /* Unsigned multiply needs the high half: RDX:RAX = RAX * src. */
  emit_push(dst);
  emit_push(src);
  emit_pop(R_11);
  emit_pop(R_10);
  emit_mov_rr(R_AX, R_10);
  emit_mul_r(R_11);
  int ok = asm_new_label();
  emit_test_rr(R_DX, R_DX);
  emit_jcc_label(CC_E, ok);
  emit_hardened_panic(RT.lbl_overflow_err);
  asm_bind_code(ok);
  emit_mov_rr(dst, R_AX);
}

static void emit_add_op_rr(int dst, int src, int is_u64, int unchecked) {
  if (unchecked) emit_add_rr(dst, src);
  else emit_checked_add_rr(dst, src, is_u64);
}
static void emit_mul_op_rr(int dst, int src, int is_u64, int unchecked) {
  if (unchecked) emit_imul_rr(dst, src);
  else emit_checked_mul_rr(dst, src, is_u64);
}

/* Dividend is R_AX and divisor is R_CX at every hardened division site. */
static void emit_hardened_div_checks(int is_signed) {
  if (!g_hardened) return;
  int nonzero = asm_new_label();
  emit_test_rr(R_CX, R_CX);
  emit_jcc_label(CC_NE, nonzero);
  emit_hardened_panic(RT.lbl_divzero_err);
  asm_bind_code(nonzero);
  if (is_signed) {
    int ok = asm_new_label();
    emit_cmp_imm(R_CX, -1);
    emit_jcc_label(CC_NE, ok);
    emit_mov_r_imm64(R_11, (uint64_t)INT64_MIN);
    emit_cmp_rr(R_AX, R_11);
    emit_jcc_label(CC_NE, ok);
    emit_hardened_panic(RT.lbl_overflow_err);
    asm_bind_code(ok);
  }
}

static void emit_hardened_shift_check(int reg) {
  if (!g_hardened) return;
  int ok = asm_new_label(), bad = asm_new_label();
  emit_test_rr(reg, reg);
  emit_jcc_label(CC_L, bad);
  emit_cmp_imm(reg, 64);
  emit_jcc_label(CC_L, ok);
  asm_bind_code(bad);
  emit_hardened_panic(RT.lbl_shift_err);
  asm_bind_code(ok);
}

static int int_const_i32(E *e, int32_t *out);

static int expr_is_simple(E *e) {
  if (!e) return 0;
  switch (e->kind) {
    case E_INT: case E_UINT: case E_FLOAT: case E_BOOL: case E_CHAR:
    case E_STR: case E_UNIT: case E_CONST: case E_FUNC_VALUE: case E_VAR:
      return 1;
    case E_BUILTIN:
      if (e->nargs == 1 && (e->builtin == B_LIST_LEN || e->builtin == B_TEXT_LEN))
        return expr_is_simple(e->args[0]);
      if (e->nargs == 2 && (e->builtin == B_ADD || e->builtin == B_SUB)) {
        Type *ty = type_resolve(e->ty);
        int32_t iv = 0;
        if (ty && ty->kind != TY_FLOAT && int_const_i32(e->args[1], &iv) &&
            expr_is_simple(e->args[0]))
          return 1;
      }
      return 0;
    default:
      return 0;
  }
}

/* Emit a side-effect-free leaf expression into dst without clobbering other
   caller-saved registers. Returns 0 without emitting if unsupported. */
static int emit_simple_to_reg(FuncInst *fn, E *e, int dst) {
  if (!e) return 0;
  switch (e->kind) {
    case E_INT:
      emit_mov_imm_reg(dst, (uint64_t)e->ival);
      return 1;
    case E_UINT:
      emit_mov_imm_reg(dst, e->uval);
      return 1;
    case E_FLOAT: {
      uint64_t bits = 0;
      memcpy(&bits, &e->fval, 8);
      emit_mov_imm_reg(dst, bits);
      return 1;
    }
    case E_BOOL:
      emit_mov_r_imm32(dst, e->bval ? 1 : 0);
      return 1;
    case E_CHAR:
      emit_mov_r_imm32(dst, (uint32_t)e->ch);
      return 1;
    case E_UNIT:
      emit_xor_rr(dst, dst);
      return 1;
    case E_STR: {
      int l = intern_text_label(e->str, e->slen);
      emit_mov_r_label(dst, l, 0);
      return 1;
    }
    case E_FUNC_VALUE: {
      int cl = func_closure_label(e->callee);
      emit_mov_r_label(dst, cl, 0);
      return 1;
    }
    case E_CONST: {
      ConstDecl *c = e->const_decl;
      if (!c->data_label) ensure_const_data(c);
      if (!c->data_label) die_loc(e->loc, "internal: uninitialized constant %s", c->name);
      emit_mov_r_label(dst, c->data_label, 0);
      emit_mov_r_mem(dst, dst, 0);
      return 1;
    }
    case E_VAR:
      emit_var_load_reg(fn, e->var, dst);
      return 1;
    case E_BUILTIN:
      if (e->nargs == 1 && (e->builtin == B_LIST_LEN || e->builtin == B_TEXT_LEN)) {
        if (!expr_is_simple(e->args[0])) return 0;
        emit_simple_to_reg(fn, e->args[0], dst);
        emit_mov_r_mem(dst, dst, 0);
        return 1;
      }
      if (e->nargs == 2 && (e->builtin == B_ADD || e->builtin == B_SUB)) {
        Type *ty = type_resolve(e->ty);
        int32_t iv = 0;
        if ((!ty || ty->kind == TY_FLOAT) ||
            !int_const_i32(e->args[1], &iv) || !expr_is_simple(e->args[0]))
          return 0;
        int is_u64 = ty && ty->kind == TY_U64;
        E *left = e->args[0];
        if (e->builtin == B_ADD) {
          if (left->kind == E_VAR && left->var->owner == fn && left->var->reg >= 0) {
            if (g_hardened) {
              emit_mov_rr(dst, left->var->reg);
              emit_checked_add_imm(dst, iv, is_u64);
            } else {
              emit_lea(dst, left->var->reg, iv);
            }
          } else {
            emit_simple_to_reg(fn, left, dst);
            emit_checked_add_imm(dst, iv, is_u64);
          }
        } else {
          if (left->kind == E_VAR && left->var->owner == fn && left->var->reg >= 0) {
            if (!g_hardened && iv != INT32_MIN) {
              emit_lea(dst, left->var->reg, -iv);
            } else {
              emit_mov_rr(dst, left->var->reg);
              emit_checked_sub_imm(dst, iv, is_u64);
            }
          } else {
            emit_simple_to_reg(fn, left, dst);
            emit_checked_sub_imm(dst, iv, is_u64);
          }
        }
        return 1;
      }
      return 0;
    default:
      return 0;
  }
}

static int int_const_i32(E *e, int32_t *out) {
  if (!e) return 0;
  if (e->kind == E_INT && e->ival >= INT32_MIN && e->ival <= INT32_MAX) {
    *out = (int32_t)e->ival;
    return 1;
  }
  if (e->kind == E_UINT && e->uval <= (uint64_t)INT32_MAX) {
    *out = (int32_t)e->uval;
    return 1;
  }
  return 0;
}

static void emit_cmp_operands(FuncInst *fn, E *e, int allow_imm,
                              int *right_imm, int32_t *immval) {
  E *left = e->args[0];
  E *right = e->args[1];
  *right_imm = 0;
  if (expr_is_simple(right)) {
    if (expr_is_simple(left)) emit_simple_to_reg(fn, left, R_8);
    else {
      emit_expr(fn, left);
      emit_mov_rr(R_8, R_AX);
    }
    if (allow_imm && int_const_i32(right, immval)) {
      *right_imm = 1;
      return;
    }
    emit_simple_to_reg(fn, right, R_9);
    return;
  }
  if (expr_is_simple(left)) emit_simple_to_reg(fn, left, R_AX);
  else emit_expr(fn, left);
  emit_push(R_AX);
  emit_expr(fn, right);
  emit_mov_rr(R_9, R_AX);
  emit_pop(R_8);
}

static int cc_inverse(int cc) {
  if (cc == CC_L) return CC_GE;
  if (cc == CC_LE) return CC_G;
  if (cc == CC_G) return CC_LE;
  if (cc == CC_GE) return CC_L;
  if (cc == CC_E) return CC_NE;
  return CC_E;
}

static void emit_cond_jump(FuncInst *fn, E *cond, int lbl, int jump_true) {
  if (cond && cond->kind == E_BUILTIN &&
      cond->builtin >= B_LT && cond->builtin <= B_NE) {
    Type *ot = type_resolve(cond->args[0]->ty);
    if (ot->kind == TY_VIEW || ot->kind == TY_EDIT) ot = type_resolve(ot->elem);
    int is_text_eq = ot->kind == TY_TEXT &&
                     (cond->builtin == B_EQ || cond->builtin == B_NE);
    if (!is_text_eq && ot->kind != TY_FLOAT) {
      int cc = CC_E;
      if (cond->builtin == B_LT) cc = CC_L;
      else if (cond->builtin == B_LE) cc = CC_LE;
      else if (cond->builtin == B_GT) cc = CC_G;
      else if (cond->builtin == B_GE) cc = CC_GE;
      else if (cond->builtin == B_EQ) cc = CC_E;
      else cc = CC_NE;
      int jcc = jump_true ? cc : cc_inverse(cc);
      E *left = cond->args[0];
      E *right = cond->args[1];
      int lreg = (left->kind == E_VAR && left->var->owner == fn &&
                  left->var->reg >= 0) ? left->var->reg : -1;
      int32_t imm = 0;
      if (lreg >= 0 && int_const_i32(right, &imm)) {
        emit_cmp_imm(lreg, imm);
        emit_jcc_label(jcc, lbl);
        return;
      }
      if (lreg >= 0 && expr_is_simple(right)) {
        int rreg = (right->kind == E_VAR && right->var->owner == fn &&
                    right->var->reg >= 0) ? right->var->reg : -1;
        if (rreg >= 0) emit_cmp_rr(lreg, rreg);
        else {
          emit_simple_to_reg(fn, right, R_9);
          emit_cmp_rr(lreg, R_9);
        }
        emit_jcc_label(jcc, lbl);
        return;
      }
      int right_imm = 0;
      emit_cmp_operands(fn, cond, 1, &right_imm, &imm);
      if (right_imm) emit_cmp_imm(R_8, imm);
      else emit_cmp_rr(R_8, R_9);
      emit_jcc_label(jcc, lbl);
      return;
    }
  }
  emit_expr(fn, cond);
  emit_test_rr(R_AX, R_AX);
  emit_jcc_label(jump_true ? CC_NE : CC_E, lbl);
}

static int expr_writes_var(E *e, Var *v) {
  if (!e) return 0;
  if (e->kind == E_ASSIGN_VAR && e->var == v) return 1;
  if (expr_writes_var(e->a, v) || expr_writes_var(e->b, v) ||
      expr_writes_var(e->c, v)) return 1;
  for (int i = 0; i < e->nargs; i++)
    if (expr_writes_var(e->args[i], v)) return 1;
  for (int i = 0; i < e->narms; i++)
    if (expr_writes_var(e->arms[i].guard, v) ||
        expr_writes_var(e->arms[i].body, v)) return 1;
  return 0;
}

static void emit_list_push_inline(int list_reg, int val_reg) {
  int slow = asm_new_label(), done = asm_new_label();
  emit_mov_r_mem(R_AX, list_reg, 0);
  emit_mov_r_mem(R_CX, list_reg, 8);
  emit_cmp_rr(R_AX, R_CX);
  emit_jcc_label(CC_GE, slow);
  emit_mov_r_mem(R_DX, list_reg, 16);
  emit_mov_mem_index_r(R_DX, R_AX, 3, 0, val_reg);
  emit_add_imm(R_AX, 1);
  emit_mov_mem_r(list_reg, 0, R_AX);
  emit_jmp_label(done);
  asm_bind_code(slow);
  emit_mov_rr(R_DI, list_reg);
  emit_mov_rr(R_SI, val_reg);
  emit_call_label(RT.list_push);
  asm_bind_code(done);
}

static void emit_builtin_push(FuncInst *fn, E *e) {
  if (expr_is_simple(e->args[0]) && expr_is_simple(e->args[1])) {
    int lreg = R_DI, vreg = R_SI;
    if (e->args[0]->kind == E_VAR && e->args[0]->var->owner == fn &&
        e->args[0]->var->reg >= 0)
      lreg = e->args[0]->var->reg;
    else
      emit_simple_to_reg(fn, e->args[0], R_DI);
    if (e->args[1]->kind == E_VAR && e->args[1]->var->owner == fn &&
        e->args[1]->var->reg >= 0)
      vreg = e->args[1]->var->reg;
    else
      emit_simple_to_reg(fn, e->args[1], R_SI);
    emit_list_push_inline(lreg, vreg);
    return;
  }
  emit_expr(fn, e->args[0]);
  emit_push(R_AX);
  emit_expr(fn, e->args[1]);
  emit_mov_rr(R_SI, R_AX);
  emit_pop(R_DI);
  emit_list_push_inline(R_DI, R_SI);
}

static void emit_expr_stmt(FuncInst *fn, E *e) {
  if (!e) return;
  if (e->kind == E_DO) {
    for (int i = 0; i < e->nargs; i++) emit_expr_stmt(fn, e->args[i]);
    return;
  }
  if (e->kind == E_BUILTIN && e->builtin == B_PUSH) {
    emit_builtin_push(fn, e);
    return;
  }
  if (e->kind == E_ASSIGN_VAR) {
    Var *v = e->var;
    E *rhs = e->a;
    if (v->owner == fn && v->reg >= 0 && rhs && rhs->kind == E_BUILTIN &&
        rhs->nargs == 2 && rhs->args[0]->kind == E_VAR &&
        rhs->args[0]->var == v &&
        (rhs->builtin == B_ADD || rhs->builtin == B_SUB ||
         rhs->builtin == B_MUL || rhs->builtin == B_DIV ||
         rhs->builtin == B_MOD)) {
      E *right = rhs->args[1];
      Type *rty = type_resolve(rhs->ty);
      int is_u64 = rty && rty->kind == TY_U64;
      if (expr_is_simple(right)) {
        int32_t iv = 0;
        if ((rhs->builtin == B_ADD || rhs->builtin == B_SUB) &&
            int_const_i32(right, &iv)) {
          if (rhs->builtin == B_ADD) emit_checked_add_imm(v->reg, iv, is_u64);
          else emit_checked_sub_imm(v->reg, iv, is_u64);
          return;
        }
        if (rhs->builtin == B_ADD) {
          if (right->kind == E_VAR && right->var->owner == fn && right->var->reg >= 0)
            emit_checked_add_rr(v->reg, right->var->reg, is_u64);
          else {
            emit_simple_to_reg(fn, right, R_9);
            emit_checked_add_rr(v->reg, R_9, is_u64);
          }
          return;
        }
        if (rhs->builtin == B_SUB) {
          if (right->kind == E_VAR && right->var->owner == fn && right->var->reg >= 0)
            emit_checked_sub_rr(v->reg, right->var->reg, is_u64);
          else {
            emit_simple_to_reg(fn, right, R_9);
            emit_checked_sub_rr(v->reg, R_9, is_u64);
          }
          return;
        }
        if (rhs->builtin == B_MUL) {
          if (right->kind == E_VAR && right->var->owner == fn && right->var->reg >= 0)
            emit_checked_mul_rr(v->reg, right->var->reg, is_u64);
          else {
            emit_simple_to_reg(fn, right, R_9);
            emit_checked_mul_rr(v->reg, R_9, is_u64);
          }
          return;
        }
        if (rhs->builtin == B_DIV || rhs->builtin == B_MOD) {
          emit_mov_rr(R_AX, v->reg);
          emit_simple_to_reg(fn, right, R_CX);
          emit_hardened_div_checks(!is_u64);
          emit_div_r(R_CX, !is_u64);
          emit_mov_rr(v->reg, rhs->builtin == B_MOD ? R_DX : R_AX);
          return;
        }
      } else if (!expr_writes_var(right, v)) {
        emit_expr(fn, right);
        if (rhs->builtin == B_ADD) {
          emit_checked_add_rr(R_AX, v->reg, is_u64);
          emit_mov_rr(v->reg, R_AX);
          return;
        }
        if (rhs->builtin == B_MUL) {
          emit_checked_mul_rr(R_AX, v->reg, is_u64);
          emit_mov_rr(v->reg, R_AX);
          return;
        }
        if (rhs->builtin == B_SUB) {
          emit_mov_rr(R_9, R_AX);
          emit_mov_rr(R_AX, v->reg);
          emit_checked_sub_rr(R_AX, R_9, is_u64);
          emit_mov_rr(v->reg, R_AX);
          return;
        }
        if (rhs->builtin == B_DIV || rhs->builtin == B_MOD) {
          emit_mov_rr(R_CX, R_AX);
          emit_mov_rr(R_AX, v->reg);
          emit_hardened_div_checks(!is_u64);
          emit_div_r(R_CX, !is_u64);
          emit_mov_rr(v->reg, rhs->builtin == B_MOD ? R_DX : R_AX);
          return;
        }
      }
    }
    emit_expr(fn, e->a);
    emit_var_store(fn, v);
    return;
  }
  if (e->kind == E_LET) {
    emit_expr(fn, e->a);
    emit_var_init(fn, e->var);
    return;
  }
  emit_expr(fn, e);
}

static void emit_lvalue_addr(FuncInst *fn, E *e) {
  if (e->kind == E_VAR) {
    emit_var_addr(fn, e->var);
    return;
  }
  if (e->kind == E_GET) {
    Type *bt = type_resolve(e->a->ty);
    emit_expr(fn, e->a);
    if (bt->kind == TY_VIEW || bt->kind == TY_EDIT) emit_mov_r_mem(R_AX, R_AX, 0);
    emit_lea(R_AX, R_AX, 8 * (int)e->ival);
    return;
  }
  if (e->kind == E_DEREF) {
    emit_expr(fn, e->a);
    return;
  }
  /* rvalue: materialize in its own frame slot */
  emit_expr(fn, e);
  emit_store_slot(e->slot, R_AX);
  emit_lea(R_AX, R_BP, slot_disp(e->slot));
}
static void emit_record_ptr(FuncInst *fn, E *base) {
  Type *bt = type_resolve(base->ty);
  emit_expr(fn, base);
  if (bt->kind == TY_VIEW || bt->kind == TY_EDIT) emit_mov_r_mem(R_AX, R_AX, 0);
}
static void emit_value_base(FuncInst *fn, E *e) {
  /* Evaluate e and load the underlying value if it is a view/edit. */
  emit_expr(fn, e);
  Type *t = type_resolve(e->ty);
  if (t->kind == TY_VIEW || t->kind == TY_EDIT) emit_mov_r_mem(R_AX, R_AX, 0);
}

static void emit_pattern_check(FuncInst *fn, Pat *p, int fail_lbl) {
  switch (p->kind) {
    case PK_WILD:
      return;
    case PK_BIND:
      emit_load_slot(R_AX, p->slot);
      emit_var_init(fn, p->var);
      return;
    case PK_BOOL: {
      emit_load_slot(R_AX, p->slot);
      emit_cmp_imm(R_AX, p->bval ? 1 : 0);
      emit_jcc_label(CC_NE, fail_lbl);
      return;
    }
    case PK_INT: {
      emit_load_slot(R_AX, p->slot);
      emit_mov_r_imm64(R_CX, (uint64_t)(int64_t)p->ival);
      emit_cmp_rr(R_AX, R_CX);
      emit_jcc_label(CC_NE, fail_lbl);
      return;
    }
    case PK_OR: {
      int end = asm_new_label();
      for (int i = 0; i < p->nkids; i++) {
        int next = (i == p->nkids - 1) ? fail_lbl : asm_new_label();
        emit_load_slot(R_AX, p->slot);
        emit_store_slot(p->kids[i]->slot, R_AX);
        emit_pattern_check(fn, p->kids[i], next);
        emit_jmp_label(end);
        if (i != p->nkids - 1) asm_bind_code(next);
      }
      asm_bind_code(end);
      return;
    }
    case PK_VARIANT: {
      emit_load_slot(R_AX, p->slot); /* choice ptr */
      emit_mov_r_mem(R_CX, R_AX, 0);
      emit_cmp_imm(R_CX, p->variant_tag);
      emit_jcc_label(CC_NE, fail_lbl);
      for (int i = 0; i < p->nkids; i++) {
        emit_load_slot(R_AX, p->slot);
        emit_mov_r_mem(R_AX, R_AX, 8 + 8 * i);
        emit_store_slot(p->kids[i]->slot, R_AX);
        emit_pattern_check(fn, p->kids[i], fail_lbl);
      }
      return;
    }
    case PK_RECORD: {
      for (int i = 0; i < p->nkids; i++) {
        emit_load_slot(R_AX, p->slot);
        emit_mov_r_mem(R_AX, R_AX, 8 * i);
        emit_store_slot(p->kids[i]->slot, R_AX);
        emit_pattern_check(fn, p->kids[i], fail_lbl);
      }
      return;
    }
  }
}

static void emit_binary_int_prep(FuncInst *fn, E *e, int *left_reg, int *right_reg) {
  emit_expr(fn, e->args[0]);
  emit_push(R_AX);
  emit_expr(fn, e->args[1]);
  emit_mov_rr(R_9, R_AX);
  emit_pop(R_8);
  *left_reg = R_8; *right_reg = R_9;
}

static void emit_float_bin(FuncInst *fn, E *e, int op) {
  emit_expr(fn, e->args[0]);
  emit_push(R_AX);
  emit_expr(fn, e->args[1]);
  emit_mov_rr(R_9, R_AX);
  emit_pop(R_8);
  emit_mov_rr(R_AX, R_8);
  emit_movq_xmm0_rax();
  emit_mov_rr(R_AX, R_9);
  emit_movq_xmm1_rax();
  if (op == 0) emit_addsd();
  else if (op == 1) emit_subsd();
  else if (op == 2) emit_mulsd();
  else emit_divsd();
  emit_movq_rax_xmm0();
}

static int scratch_new(FuncInst *fn) {
  if (fn->scratch_next >= 256) die_fmt("internal: formatting scratch space exhausted");
  return fn->n_slots + fn->scratch_next++;
}
static int scratch_new_many(FuncInst *fn, int n) {
  int base = scratch_new(fn);
  fn->scratch_next += n - 1;
  if (fn->scratch_next > 256) die_fmt("internal: formatting scratch space exhausted");
  return base;
}

static void emit_concat_piece_range(FuncInst *fn, int pbase, int np) {
  (void)fn;
  for (int i = np - 1; i >= 0; i--) {
    emit_load_slot(R_AX, pbase + i);
    emit_push(R_AX);
  }
  emit_mov_r_imm32(R_DI, np);
  emit_mov_rr(R_SI, R_SP);
  emit_call_label(RT.text_concat_n);
  emit_add_rsp(8 * np);
}

static void emit_value_to_text_slot(FuncInst *fn, Type *t, int slot);

static void emit_value_to_text_slot(FuncInst *fn, Type *t, int slot) {
  t = type_resolve(t);
  int saved_scratch = fn->scratch_next;
  if (t->kind == TY_VIEW || t->kind == TY_EDIT) {
    emit_load_slot(R_AX, slot);
    emit_mov_r_mem(R_AX, R_AX, 0);
    int ns = scratch_new(fn);
    emit_store_slot(ns, R_AX);
    t = type_resolve(t->elem);
    slot = ns;
    saved_scratch = fn->scratch_next;
  }
  switch (t->kind) {
    case TY_TEXT:
      emit_load_slot(R_AX, slot);
      break;
    case TY_INT: case TY_U64:
      emit_load_slot(R_DI, slot);
      emit_call_label(RT.int_to_text);
      break;
    case TY_FLOAT:
      emit_load_slot(R_DI, slot);
      emit_call_label(RT.float_to_text);
      break;
    case TY_BOOL: {
      int lfalse = asm_new_label(), ldone = asm_new_label();
      emit_load_slot(R_AX, slot);
      emit_test_rr(R_AX, R_AX);
      emit_jcc_label(CC_E, lfalse);
      emit_mov_r_label(R_AX, RT.lbl_true, 0);
      emit_jmp_label(ldone);
      asm_bind_code(lfalse);
      emit_mov_r_label(R_AX, RT.lbl_false, 0);
      asm_bind_code(ldone);
      break;
    }
    case TY_CHAR:
      emit_load_slot(R_DI, slot);
      emit_call_label(RT.text_from_char);
      break;
    case TY_UNIT:
      emit_mov_r_label(R_AX, RT.lbl_unit, 0);
      break;
    case TY_RECORD: {
      int nf = t->nfields;
      int np = 3 + 2 * nf;
      int pbase = scratch_new_many(fn, np);
      int lparen = intern_text_label("(", 1);
      int rparen = intern_text_label(")", 1);
      int space = intern_text_label(" ", 1);
      emit_mov_r_label(R_AX, lparen, 0);
      emit_store_slot(pbase + 0, R_AX);
      int namel = intern_text_label(t->bp->name, (int)strlen(t->bp->name));
      emit_mov_r_label(R_AX, namel, 0);
      emit_store_slot(pbase + 1, R_AX);
      for (int i = 0; i < nf; i++) {
        emit_mov_r_label(R_AX, space, 0);
        emit_store_slot(pbase + 2 + 2 * i, R_AX);
        int fs = scratch_new(fn);
        emit_load_slot(R_AX, slot);
        emit_mov_r_mem(R_AX, R_AX, 8 * i);
        emit_store_slot(fs, R_AX);
        emit_value_to_text_slot(fn, t->fields[i].type, fs);
        emit_store_slot(pbase + 3 + 2 * i, R_AX);
        fn->scratch_next = fs - fn->n_slots;
      }
      emit_mov_r_label(R_AX, rparen, 0);
      emit_store_slot(pbase + 2 + 2 * nf, R_AX);
      emit_concat_piece_range(fn, pbase, np);
      break;
    }
    case TY_CHOICE: {
      int ndone = asm_new_label();
      int lparen = intern_text_label("(", 1);
      int rparen = intern_text_label(")", 1);
      int space = intern_text_label(" ", 1);
      for (int vi = 0; vi < t->nvariants; vi++) {
        Variant *v = &t->variants[vi];
        int lnext = asm_new_label();
        emit_load_slot(R_AX, slot);
        emit_mov_r_mem(R_CX, R_AX, 0);
        emit_cmp_imm(R_CX, vi);
        emit_jcc_label(CC_NE, lnext);
        int nf = v->nfields;
        int np = 3 + 2 * nf;
        int pbase = scratch_new_many(fn, np);
        emit_mov_r_label(R_AX, lparen, 0);
        emit_store_slot(pbase + 0, R_AX);
        int namel = intern_text_label(v->name, (int)strlen(v->name));
        emit_mov_r_label(R_AX, namel, 0);
        emit_store_slot(pbase + 1, R_AX);
        for (int i = 0; i < nf; i++) {
          emit_mov_r_label(R_AX, space, 0);
          emit_store_slot(pbase + 2 + 2 * i, R_AX);
          int fs = scratch_new(fn);
          emit_load_slot(R_AX, slot);
          emit_mov_r_mem(R_AX, R_AX, 8 + 8 * i);
          emit_store_slot(fs, R_AX);
          emit_value_to_text_slot(fn, v->fields[i].type, fs);
          emit_store_slot(pbase + 3 + 2 * i, R_AX);
          fn->scratch_next = fs - fn->n_slots;
        }
        emit_mov_r_label(R_AX, rparen, 0);
        emit_store_slot(pbase + 2 + 2 * nf, R_AX);
        emit_concat_piece_range(fn, pbase, np);
        emit_jmp_label(ndone);
        asm_bind_code(lnext);
        fn->scratch_next = pbase - fn->n_slots;
      }
      emit_mov_r_label(R_AX, RT.lbl_unit, 0);
      asm_bind_code(ndone);
      break;
    }
    case TY_LIST: {
      int lp = slot;
      int result_slot = scratch_new(fn);
      int idx_slot = scratch_new(fn);
      int part_slot = scratch_new(fn);
      int lb = intern_text_label("[", 1);
      int rb = intern_text_label("]", 1);
      int comma = intern_text_label(", ", 2);
      emit_mov_r_label(R_AX, lb, 0);
      emit_store_slot(result_slot, R_AX);
      emit_mov_mem_imm32(R_BP, slot_disp(idx_slot), 0);
      int lstart = asm_new_label(), lend = asm_new_label(), lno_comma = asm_new_label();
      asm_bind_code(lstart);
      emit_load_slot(R_AX, lp);
      emit_mov_r_mem(R_CX, R_AX, 0);
      emit_load_slot(R_DX, idx_slot);
      emit_cmp_rr(R_DX, R_CX);
      emit_jcc_label(CC_GE, lend);
      emit_load_slot(R_AX, idx_slot);
      emit_test_rr(R_AX, R_AX);
      emit_jcc_label(CC_E, lno_comma);
      emit_mov_r_label(R_AX, comma, 0);
      emit_push(R_AX);
      emit_load_slot(R_AX, result_slot);
      emit_push(R_AX);
      emit_mov_r_imm32(R_DI, 2);
      emit_mov_rr(R_SI, R_SP);
      emit_call_label(RT.text_concat_n);
      emit_add_rsp(16);
      emit_store_slot(result_slot, R_AX);
      asm_bind_code(lno_comma);
      emit_load_slot(R_AX, lp);
      emit_mov_r_mem(R_AX, R_AX, 16);
      emit_load_slot(R_CX, idx_slot);
      emit_shl_imm(R_CX, 3);
      emit_add_rr(R_AX, R_CX);
      emit_mov_r_mem(R_AX, R_AX, 0);
      emit_store_slot(part_slot, R_AX);
      emit_value_to_text_slot(fn, t->elem, part_slot);
      emit_store_slot(part_slot, R_AX);
      emit_load_slot(R_AX, part_slot);
      emit_push(R_AX);
      emit_load_slot(R_AX, result_slot);
      emit_push(R_AX);
      emit_mov_r_imm32(R_DI, 2);
      emit_mov_rr(R_SI, R_SP);
      emit_call_label(RT.text_concat_n);
      emit_add_rsp(16);
      emit_store_slot(result_slot, R_AX);
      emit_load_slot(R_AX, idx_slot);
      emit_add_imm(R_AX, 1);
      emit_store_slot(idx_slot, R_AX);
      emit_jmp_label(lstart);
      asm_bind_code(lend);
      emit_mov_r_label(R_AX, rb, 0);
      emit_push(R_AX);
      emit_load_slot(R_AX, result_slot);
      emit_push(R_AX);
      emit_mov_r_imm32(R_DI, 2);
      emit_mov_rr(R_SI, R_SP);
      emit_call_label(RT.text_concat_n);
      emit_add_rsp(16);
      break;
    }
    default: {
      int l = intern_text_label("<value>", 7);
      emit_mov_r_label(R_AX, l, 0);
      break;
    }
  }
  fn->scratch_next = saved_scratch;
}

static void emit_to_text(FuncInst *fn, E *e) {
  if (e->kind == E_TO_TEXT) { emit_to_text(fn, e->a); return; }
  Type *t = type_resolve(e->ty);
  emit_expr(fn, e);
  if (t->kind == TY_VIEW || t->kind == TY_EDIT) {
    emit_mov_r_mem(R_AX, R_AX, 0);
    t = type_resolve(t->elem);
  }
  if (t->kind == TY_TEXT) return;
  int prev = fn->scratch_next;
  int slot = scratch_new(fn);
  emit_store_slot(slot, R_AX);
  emit_value_to_text_slot(fn, t, slot);
  fn->scratch_next = prev;
}

static void emit_make_closure(FuncInst *fn, E *e) {
  FuncInst *l = e->lambda;
  int ncap = e->ncaptures;
  emit_mov_r_imm32(R_DI, 8 * (1 + ncap));
  emit_call_label(RT.alloc);
  emit_mov_rr(R_10, R_AX);
  emit_mov_r_label(R_AX, func_code_label(l), 0);
  emit_mov_mem_r(R_10, 0, R_AX);
  for (int i = 0; i < ncap; i++) {
    emit_var_cell_ptr(fn, e->captures[i], R_AX);
    emit_mov_mem_r(R_10, 8 + 8 * i, R_AX);
  }
  emit_mov_rr(R_AX, R_10);
}

static void emit_args_ltr_slots(FuncInst *fn, E **args, int n) {
  for (int i = 0; i < n; i++) {
    emit_expr(fn, args[i]);
    emit_store_slot(args[i]->slot, R_AX);
  }
}
static void emit_push_args_reverse(E **args, int n) {
  for (int i = n - 1; i >= 0; i--) {
    emit_load_slot(R_AX, args[i]->slot);
    emit_push(R_AX);
  }
}

static Type *outcome_err_type(Type *ot) {
  ot = type_resolve(ot);
  if (!ot || ot->kind != TY_CHOICE) return NULL;
  for (int i = 0; i < ot->nvariants; i++) {
    if (!strcmp(ot->variants[i].name, "Err") && ot->variants[i].nfields == 1)
      return type_resolve(ot->variants[i].fields[0].type);
  }
  return NULL;
}

static void emit_expr(FuncInst *fn, E *e) {
  if (!e) { emit_xor_eax_eax(); return; }
  if (g_debug_symbols && e->loc.file && e->loc.line > 0)
    record_line(g_code.len, e->loc);
  switch (e->kind) {
    case E_INT:
      if (g_compact_imm) emit_mov_imm_reg(R_AX, (uint64_t)e->ival);
      else emit_mov_r_imm64(R_AX, (uint64_t)e->ival);
      return;
    case E_UINT:
      if (g_compact_imm) emit_mov_imm_reg(R_AX, e->uval);
      else emit_mov_r_imm64(R_AX, e->uval);
      return;
    case E_FLOAT: {
      uint64_t bits = 0;
      memcpy(&bits, &e->fval, 8);
      if (g_compact_imm) emit_mov_imm_reg(R_AX, bits);
      else emit_mov_r_imm64(R_AX, bits);
      return;
    }
    case E_BOOL:
      emit_mov_r_imm32(R_AX, e->bval ? 1 : 0);
      return;
    case E_CHAR:
      emit_mov_r_imm32(R_AX, e->ch);
      return;
    case E_STR: {
      int l = intern_text_label(e->str, e->slen);
      emit_mov_r_label(R_AX, l, 0);
      return;
    }
    case E_UNIT:
      emit_xor_eax_eax();
      return;
    case E_CONST: {
      ConstDecl *c = e->const_decl;
      if (!c->data_label) ensure_const_data(c);
      if (!c->data_label) die_loc(e->loc, "internal: uninitialized constant %s", c->name);
      emit_mov_r_label(R_AX, c->data_label, 0);
      emit_mov_r_mem(R_AX, R_AX, 0);
      return;
    }
    case E_VAR:
      emit_var_load(fn, e->var);
      return;
    case E_FUNC_VALUE: {
      int cl = func_closure_label(e->callee);
      emit_mov_r_label(R_AX, cl, 0);
      return;
    }
    case E_LET:
      emit_expr(fn, e->a);
      emit_var_init(fn, e->var);
      emit_xor_eax_eax();
      return;
    case E_DO:
      if (e->nargs == 0) { emit_xor_eax_eax(); return; }
      for (int i = 0; i < e->nargs - 1; i++) emit_expr_stmt(fn, e->args[i]);
      emit_expr(fn, e->args[e->nargs - 1]);
      return;
    case E_IF: {
      int lelse = asm_new_label(), lend = asm_new_label();
      emit_cond_jump(fn, e->a, lelse, 0);
      emit_expr(fn, e->b);
      emit_jmp_label(lend);
      asm_bind_code(lelse);
      emit_expr(fn, e->c);
      asm_bind_code(lend);
      return;
    }
    case E_WHILE: {
      int lcheck = asm_new_label(), lbody = asm_new_label(), lend = asm_new_label();
      e->asm_break_lbl = lend;
      e->asm_continue_lbl = lcheck;
      emit_jmp_label(lcheck);
      asm_bind_code(lbody);
      emit_expr_stmt(fn, e->b);
      asm_bind_code(lcheck);
      emit_cond_jump(fn, e->a, lbody, 1);
      asm_bind_code(lend);
      emit_xor_eax_eax();
      return;
    }
    case E_LOOP: {
      int lstart = asm_new_label(), lend = asm_new_label();
      e->asm_break_lbl = lend;
      e->asm_continue_lbl = lstart;
      asm_bind_code(lstart);
      emit_expr(fn, e->b);
      emit_jmp_label(lstart);
      asm_bind_code(lend);
      return;
    }
    case E_BREAK: {
      if (e->a) emit_expr(fn, e->a);
      else emit_xor_eax_eax();
      emit_jmp_label(e->target_loop->asm_break_lbl);
      return;
    }
    case E_CONTINUE:
      emit_jmp_label(e->target_loop->asm_continue_lbl);
      return;
    case E_RETURN: {
      if (e->a) emit_expr(fn, e->a);
      else emit_xor_eax_eax();
      emit_jmp_label(g_cur_epilogue);
      return;
    }
    case E_PANIC:
      emit_expr(fn, e->a);
      emit_mov_rr(R_DI, R_AX);
      emit_call_label(RT.panic);
      return;
    case E_CALL: {
      if (call_uses_fast_entry(fn, e->callee)) {
        int fl = func_fast_label(e->callee);
        if (e->nargs == 0) {
          emit_call_label(fl);
          return;
        }
        if (e->nargs == 1) {
          if (expr_is_simple(e->args[0])) emit_simple_to_reg(fn, e->args[0], R_DI);
          else {
            emit_expr(fn, e->args[0]);
            emit_mov_rr(R_DI, R_AX);
          }
          int gcc = 0; int32_t gimm = 0;
          if (func_base_guard(e->callee, &gcc, &gimm)) {
            int lcall = asm_new_label(), ldone = asm_new_label();
            emit_cmp_imm(R_DI, gimm);
            emit_jcc_label(cc_inverse(gcc), lcall);
            emit_mov_rr(R_AX, R_DI);
            emit_jmp_label(ldone);
            asm_bind_code(lcall);
            emit_call_label(fl);
            asm_bind_code(ldone);
            return;
          }
          emit_call_label(fl);
          return;
        }
        emit_args_ltr_slots(fn, e->args, e->nargs);
        for (int i = 0; i < e->nargs && i < 6; i++)
          emit_load_slot(g_call_arg_regs[i], e->args[i]->slot);
        emit_call_label(fl);
        return;
      }
      if (e->nargs == 1) {
        emit_expr(fn, e->args[0]);
        emit_push(R_AX);
        emit_push_zero();
        emit_call_label(func_code_label(e->callee));
        emit_add_rsp(16);
        return;
      }
      emit_args_ltr_slots(fn, e->args, e->nargs);
      emit_push_args_reverse(e->args, e->nargs);
      emit_push_zero();
      emit_call_label(func_code_label(e->callee));
      emit_add_rsp(8 * (e->nargs + 1));
      return;
    }
    case E_CALL_CLOSURE: {
      emit_expr(fn, e->a);
      emit_store_slot(e->a->slot, R_AX);
      emit_args_ltr_slots(fn, e->args, e->nargs);
      emit_push_args_reverse(e->args, e->nargs);
      emit_load_slot(R_AX, e->a->slot);
      emit_push(R_AX); /* hidden closure/env pointer */
      emit_mov_r_mem(R_AX, R_SP, 0);
      emit_mov_r_mem(R_AX, R_AX, 0);
      emit_call_reg(R_AX);
      emit_add_rsp(8 * (e->nargs + 1));
      return;
    }
    case E_EXTERN: {
      emit_args_ltr_slots(fn, e->args, e->nargs);
      static const int argregs[6] = { R_DI, R_SI, R_DX, R_CX, R_8, R_9 };
      for (int i = 0; i < e->nargs && i < 6; i++)
        emit_load_slot(argregs[i], e->args[i]->slot);
      int lbl = prim_find(e->callee->extern_name);
      if (lbl < 0) die_loc(e->loc, "unsupported external primitive '%s'", e->callee->extern_name);
      emit_call_label(lbl);
      return;
    }
    case E_GET:
      emit_record_ptr(fn, e->a);
      emit_mov_r_mem(R_AX, R_AX, 8 * (int)e->ival);
      return;
    case E_ADDR:
      emit_lvalue_addr(fn, e->a);
      return;
    case E_DEREF:
      emit_expr(fn, e->a);
      emit_mov_r_mem(R_AX, R_AX, 0);
      return;
    case E_ASSIGN_VAR:
      emit_expr(fn, e->a);
      emit_var_store(fn, e->var);
      emit_xor_eax_eax();
      return;
    case E_SET_FIELD:
      emit_record_ptr(fn, e->a);
      emit_store_slot(e->slot, R_AX);
      emit_expr(fn, e->b);
      emit_load_slot(R_CX, e->slot);
      emit_mov_mem_r(R_CX, 8 * (int)e->ival, R_AX);
      emit_xor_eax_eax();
      return;
    case E_TO_TEXT:
      emit_to_text(fn, e->a);
      return;
    case E_UNSAFE:
      emit_expr(fn, e->a);
      return;
    case E_RECORD: {
      int nf = e->nargs;
      emit_args_ltr_slots(fn, e->args, nf);
      emit_push_args_reverse(e->args, nf);
      emit_mov_r_imm32(R_DI, 8 * (nf ? nf : 1));
      emit_call_label(RT.alloc);
      emit_mov_rr(R_10, R_AX);
      for (int i = 0; i < nf; i++) {
        emit_pop(R_CX);
        emit_mov_mem_r(R_10, 8 * i, R_CX);
      }
      emit_mov_rr(R_AX, R_10);
      return;
    }
    case E_CHOICE: {
      int nf = e->nargs;
      emit_args_ltr_slots(fn, e->args, nf);
      emit_push_args_reverse(e->args, nf);
      emit_mov_r_imm32(R_DI, 8 * (1 + nf));
      emit_call_label(RT.alloc);
      emit_mov_rr(R_10, R_AX);
      emit_mov_r_imm32(R_AX, e->variant_tag);
      emit_mov_mem_r(R_10, 0, R_AX);
      for (int i = 0; i < nf; i++) {
        emit_pop(R_CX);
        emit_mov_mem_r(R_10, 8 + 8 * i, R_CX);
      }
      emit_mov_rr(R_AX, R_10);
      return;
    }
    case E_MAKE_CLOSURE:
      emit_make_closure(fn, e);
      return;
    case E_TRY: {
      Type *src_err = outcome_err_type(e->a->ty);
      Type *dst_err = outcome_err_type(e->try_target_ret);
      int same_err = type_same(src_err, dst_err);
      int need_problem = 0;
      if (!same_err) {
        if (dst_err && dst_err->kind == TY_RECORD && dst_err->bp &&
            !strcmp(dst_err->bp->name, "Problem") && src_err && src_err->kind == TY_TEXT)
          need_problem = 1;
        else
          die_loc(e->loc, "cannot convert error type in '?' expression");
      }
      emit_expr(fn, e->a);
      emit_store_slot(e->slot, R_AX);
      emit_mov_r_mem(R_CX, R_AX, 0);
      int lerr = asm_new_label(), lend = asm_new_label();
      emit_test_rr(R_CX, R_CX);
      emit_jcc_label(CC_NE, lerr);
      emit_load_slot(R_AX, e->slot);
      emit_mov_r_mem(R_AX, R_AX, 8);
      emit_jmp_label(lend);
      asm_bind_code(lerr);
      if (same_err) {
        emit_load_slot(R_AX, e->slot);
        emit_jmp_label(g_cur_epilogue);
      } else {
        emit_load_slot(R_AX, e->slot);
        emit_mov_r_mem(R_AX, R_AX, 8);
        if (need_problem) {
          emit_mov_rr(R_DI, R_AX);
          emit_call_label(RT.problem_from_text);
        }
        emit_push(R_AX);
        emit_mov_r_imm32(R_DI, 16);
        emit_call_label(RT.alloc);
        emit_pop(R_CX);
        emit_mov_mem_imm32(R_AX, 0, 1);
        emit_mov_mem_r(R_AX, 8, R_CX);
        emit_jmp_label(g_cur_epilogue);
      }
      asm_bind_code(lend);
      return;
    }
    case E_MATCH: {
      emit_expr(fn, e->a);
      emit_store_slot(e->slot, R_AX);
      int lend = asm_new_label();
      for (int i = 0; i < e->narms; i++) {
        int lnext = asm_new_label();
        emit_load_slot(R_AX, e->slot);
        emit_store_slot(e->arms[i].pat->slot, R_AX);
        emit_pattern_check(fn, e->arms[i].pat, lnext);
        if (e->arms[i].guard) {
          emit_expr(fn, e->arms[i].guard);
          emit_test_rr(R_AX, R_AX);
          emit_jcc_label(CC_E, lnext);
        }
        emit_expr(fn, e->arms[i].body);
        emit_jmp_label(lend);
        asm_bind_code(lnext);
      }
      /* should be unreachable after exhaustiveness check */
      emit_xor_eax_eax();
      asm_bind_code(lend);
      return;
    }
    case E_FOR: {
      emit_expr(fn, e->a);
      emit_store_slot(e->a->slot, R_AX); /* list ptr */
      emit_mov_mem_imm32(R_BP, slot_disp(e->slot), 0); /* index */
      int lstart = asm_new_label(), lcont = asm_new_label(), lend = asm_new_label();
      e->asm_break_lbl = lend;
      e->asm_continue_lbl = lcont;
      asm_bind_code(lstart);
      emit_load_slot(R_CX, e->a->slot);
      emit_mov_r_mem(R_DX, R_CX, 0); /* len */
      emit_load_slot(R_AX, e->slot);
      emit_cmp_rr(R_AX, R_DX);
      emit_jcc_label(CC_GE, lend);
      emit_mov_r_mem(R_CX, R_CX, 16); /* data */
      emit_shl_imm(R_AX, 3);
      emit_add_rr(R_AX, R_CX);
      emit_mov_r_mem(R_AX, R_AX, 0);
      emit_store_slot(e->pat->slot, R_AX);
      emit_pattern_check(fn, e->pat, lend);
      emit_expr(fn, e->b);
      asm_bind_code(lcont);
      emit_load_slot(R_AX, e->slot);
      emit_add_imm(R_AX, 1);
      emit_store_slot(e->slot, R_AX);
      emit_jmp_label(lstart);
      asm_bind_code(lend);
      emit_xor_eax_eax();
      return;
    }
    case E_BUILTIN:
      break;
  }
  /* Builtins */
  E *args = NULL;
  (void)args;
  switch (e->builtin) {
    case B_ADD: case B_SUB: case B_MUL: case B_DIV: case B_MOD:
    case B_UNCHECKED_ADD: case B_UNCHECKED_MUL: {
      Type *ty = type_resolve(e->ty);
      int is_float = ty && ty->kind == TY_FLOAT;
      int is_u64 = ty && ty->kind == TY_U64;
      int unchecked = (e->builtin == B_UNCHECKED_ADD ||
                       e->builtin == B_UNCHECKED_MUL);
      int is_add = (e->builtin == B_ADD || e->builtin == B_UNCHECKED_ADD);
      int is_mul = (e->builtin == B_MUL || e->builtin == B_UNCHECKED_MUL);
      if (is_float) {
        int op = is_add ? 0 : (e->builtin == B_SUB) ? 1 : is_mul ? 2 : 3;
        emit_float_bin(fn, e, op);
        return;
      }
      if (e->nargs == 2) {
        E *left = e->args[0];
        E *right = e->args[1];
        int32_t iv = 0;
        if ((is_add || e->builtin == B_SUB) && int_const_i32(right, &iv)) {
          if (left->kind == E_VAR && left->var->owner == fn && left->var->reg >= 0) {
            if (is_add) {
              if (g_hardened && !unchecked) {
                emit_mov_rr(R_AX, left->var->reg);
                emit_checked_add_imm(R_AX, iv, is_u64);
              } else {
                emit_lea(R_AX, left->var->reg, iv);
              }
            } else if (!g_hardened && iv != INT32_MIN) {
              emit_lea(R_AX, left->var->reg, -iv);
            } else {
              emit_mov_rr(R_AX, left->var->reg);
              emit_checked_sub_imm(R_AX, iv, is_u64);
            }
            return;
          }
          if (expr_is_simple(left)) emit_simple_to_reg(fn, left, R_AX);
          else emit_expr(fn, left);
          if (is_add) {
            if (unchecked) emit_add_imm(R_AX, iv);
            else emit_checked_add_imm(R_AX, iv, is_u64);
          } else {
            emit_checked_sub_imm(R_AX, iv, is_u64);
          }
          return;
        }
        if (expr_is_simple(right)) {
          if (expr_is_simple(left)) emit_simple_to_reg(fn, left, R_AX);
          else emit_expr(fn, left);
          if (e->builtin == B_DIV || e->builtin == B_MOD) {
            emit_simple_to_reg(fn, right, R_CX);
            emit_hardened_div_checks(!is_u64);
            emit_div_r(R_CX, !is_u64);
            if (e->builtin == B_MOD) emit_mov_rr(R_AX, R_DX);
            return;
          }
          emit_simple_to_reg(fn, right, R_9);
          if (is_add) emit_add_op_rr(R_AX, R_9, is_u64, unchecked);
          else if (e->builtin == B_SUB) emit_checked_sub_rr(R_AX, R_9, is_u64);
          else emit_mul_op_rr(R_AX, R_9, is_u64, unchecked);
          return;
        }
        if (expr_is_simple(left)) emit_simple_to_reg(fn, left, R_AX);
        else emit_expr(fn, left);
        emit_push(R_AX);
        emit_expr(fn, right);
        if (is_add || is_mul) {
          emit_pop(R_8);
          if (is_add) emit_add_op_rr(R_AX, R_8, is_u64, unchecked);
          else emit_mul_op_rr(R_AX, R_8, is_u64, unchecked);
          return;
        }
        emit_mov_rr(R_9, R_AX);
        emit_pop(R_8);
        emit_mov_rr(R_AX, R_8);
        if (e->builtin == B_SUB) emit_checked_sub_rr(R_AX, R_9, is_u64);
        else {
          emit_mov_rr(R_CX, R_9);
          emit_hardened_div_checks(!is_u64);
          emit_div_r(R_CX, !is_u64);
          if (e->builtin == B_MOD) emit_mov_rr(R_AX, R_DX);
        }
        return;
      }
      emit_expr(fn, e->args[0]);
      for (int i = 1; i < e->nargs; i++) {
        emit_push(R_AX);
        emit_expr(fn, e->args[i]);
        emit_mov_rr(R_9, R_AX);
        emit_pop(R_8);
        emit_mov_rr(R_AX, R_8);
        if (is_add) emit_add_op_rr(R_AX, R_9, is_u64, unchecked);
        else if (e->builtin == B_SUB) emit_checked_sub_rr(R_AX, R_9, is_u64);
        else if (is_mul) emit_mul_op_rr(R_AX, R_9, is_u64, unchecked);
        else {
          emit_mov_rr(R_CX, R_9);
          emit_hardened_div_checks(!is_u64);
          emit_div_r(R_CX, !is_u64);
          if (e->builtin == B_MOD) emit_mov_rr(R_AX, R_DX);
        }
      }
      return;
    }
    case B_LT: case B_LE: case B_GT: case B_GE: case B_EQ: case B_NE: {
      Type *ot = type_resolve(e->args[0]->ty);
      if (ot->kind == TY_VIEW || ot->kind == TY_EDIT) ot = type_resolve(ot->elem);
      int is_text_eq = ot->kind == TY_TEXT && (e->builtin == B_EQ || e->builtin == B_NE);
      int allow_imm = !is_text_eq && ot->kind != TY_FLOAT;
      int right_imm = 0; int32_t imm = 0;
      emit_cmp_operands(fn, e, allow_imm, &right_imm, &imm);
      if (is_text_eq) {
        emit_mov_rr(R_DI, R_8);
        emit_mov_rr(R_SI, R_9);
        emit_call_label(RT.text_eq);
        if (e->builtin == B_NE) {
          emit_mov_rr(R_CX, R_AX);
          emit_mov_r_imm32(R_AX, 1);
          emit_xor_rr(R_AX, R_CX);
        }
        return;
      }
      if (ot->kind == TY_FLOAT) {
        emit_mov_rr(R_AX, R_8);
        emit_movq_xmm0_rax();
        emit_mov_rr(R_AX, R_9);
        emit_movq_xmm1_rax();
        emit_ucomisd();
        int cc = CC_E;
        if (e->builtin == B_LT) cc = CC_B;
        else if (e->builtin == B_LE) cc = CC_BE;
        else if (e->builtin == B_GT) cc = CC_A;
        else if (e->builtin == B_GE) cc = CC_AE;
        else if (e->builtin == B_EQ) cc = CC_E;
        else cc = CC_NE;
        emit_setcc_al(cc);
        emit_movzx_eax_al();
        return;
      }
      int cc = CC_E;
      if (e->builtin == B_LT) cc = CC_L;
      else if (e->builtin == B_LE) cc = CC_LE;
      else if (e->builtin == B_GT) cc = CC_G;
      else if (e->builtin == B_GE) cc = CC_GE;
      else if (e->builtin == B_EQ) cc = CC_E;
      else cc = CC_NE;
      if (right_imm) emit_cmp_imm(R_8, imm);
      else emit_cmp_rr(R_8, R_9);
      emit_setcc_al(cc);
      emit_movzx_eax_al();
      return;
    }
    case B_AND: case B_OR: {
      int lshort = asm_new_label(), lend = asm_new_label();
      for (int i = 0; i < e->nargs; i++) {
        emit_expr(fn, e->args[i]);
        emit_bool_normalize();
        if (i < e->nargs - 1) {
          emit_test_rr(R_AX, R_AX);
          if (e->builtin == B_AND) emit_jcc_label(CC_E, lshort);
          else emit_jcc_label(CC_NE, lshort);
        }
      }
      emit_jmp_label(lend);
      asm_bind_code(lshort);
      if (e->builtin == B_AND) emit_xor_eax_eax();
      else emit_mov_r_imm32(R_AX, 1);
      asm_bind_code(lend);
      return;
    }
    case B_NOT:
      emit_expr(fn, e->args[0]);
      emit_bool_normalize();
      emit_mov_r_imm32(R_CX, 1);
      emit_xor_rr(R_AX, R_CX);
      return;
    case B_BITAND: case B_BITOR: case B_BITXOR: case B_SHL: case B_SHR: {
      int l, r;
      emit_binary_int_prep(fn, e, &l, &r);
      emit_mov_rr(R_AX, l);
      if (e->builtin == B_BITAND) emit_and_rr(R_AX, r);
      else if (e->builtin == B_BITOR) emit_or_rr(R_AX, r);
      else if (e->builtin == B_BITXOR) emit_xor_rr(R_AX, r);
      else {
        emit_hardened_shift_check(r);
        emit_mov_rr(R_CX, r);
        if (e->builtin == B_SHL) emit_shl_cl(R_AX);
        else emit_shr_cl(R_AX);
      }
      return;
    }
    case B_MIN: case B_MAX: {
      int l, r;
      emit_binary_int_prep(fn, e, &l, &r);
      emit_mov_rr(R_AX, l);
      emit_cmp_rr(l, r);
      int keep = asm_new_label();
      if (e->builtin == B_MIN) emit_jcc_label(CC_LE, keep);
      else emit_jcc_label(CC_GE, keep);
      emit_mov_rr(R_AX, r);
      asm_bind_code(keep);
      return;
    }
    case B_ABS: {
      Type *at = type_resolve(e->ty);
      emit_expr(fn, e->args[0]);
      emit_test_rr(R_AX, R_AX);
      int done = asm_new_label();
      emit_jcc_label(CC_GE, done);
      emit_neg_r(R_AX);
      if (g_hardened && at && at->kind == TY_INT)
        emit_hardened_flag_check(CC_NO);
      asm_bind_code(done);
      return;
    }
    case B_INT_TO_TEXT:
      emit_expr(fn, e->args[0]);
      emit_mov_rr(R_DI, R_AX);
      emit_call_label(RT.int_to_text);
      return;
    case B_FLOAT_TO_TEXT:
      emit_expr(fn, e->args[0]);
      emit_mov_rr(R_DI, R_AX);
      emit_call_label(RT.float_to_text);
      return;
    case B_PARSE_INT:
      emit_expr(fn, e->args[0]);
      emit_mov_rr(R_DI, R_AX);
      emit_call_label(RT.parse_int);
      return;
    case B_PARSE_FLOAT:
      emit_expr(fn, e->args[0]);
      emit_mov_rr(R_DI, R_AX);
      emit_call_label(RT.parse_float);
      return;
    case B_TEXT_TRIM:
      emit_expr(fn, e->args[0]);
      emit_mov_rr(R_DI, R_AX);
      emit_call_label(RT.text_trim);
      return;
    case B_READ_TEXT_BANG: {
      emit_expr(fn, e->args[0]);
      emit_mov_rr(R_DI, R_AX);
      emit_call_label(RT.read_file);
      int lbad = asm_new_label(), ldone = asm_new_label();
      emit_mov_r_mem(R_CX, R_AX, 0);
      emit_test_rr(R_CX, R_CX);
      emit_jcc_label(CC_NE, lbad);
      emit_mov_r_mem(R_AX, R_AX, 8);
      emit_jmp_label(ldone);
      asm_bind_code(lbad);
      emit_mov_r_mem(R_AX, R_AX, 8); /* Problem */
      emit_mov_r_mem(R_DI, R_AX, 8); /* message */
      emit_call_label(RT.panic);
      asm_bind_code(ldone);
      return;
    }
    case B_CHAR_CODE:
      emit_expr(fn, e->args[0]);
      return;
    case B_TEXT_FROM_CHAR:
      emit_expr(fn, e->args[0]);
      emit_mov_rr(R_DI, R_AX);
      emit_call_label(RT.text_from_char);
      return;
    case B_TEXT_CONCAT:
    case B_FORMAT: {
      int na = e->nargs;
      emit_args_ltr_slots(fn, e->args, na);
      emit_push_args_reverse(e->args, na);
      emit_mov_r_imm32(R_DI, na);
      emit_mov_rr(R_SI, R_SP);
      emit_call_label(RT.text_concat_n);
      emit_add_rsp(8 * na);
      return;
    }
    case B_TEXT_LEN:
    case B_LIST_LEN:
      emit_expr(fn, e->args[0]);
      emit_mov_r_mem(R_AX, R_AX, 0);
      return;
    case B_TEXT_SLICE:
      emit_args_ltr_slots(fn, e->args, 3);
      emit_load_slot(R_DI, e->args[0]->slot);
      emit_load_slot(R_SI, e->args[1]->slot);
      emit_load_slot(R_DX, e->args[2]->slot);
      emit_call_label(RT.text_slice);
      return;
    case B_TEXT_STARTS: case B_TEXT_ENDS: case B_TEXT_CONTAINS: case B_TEXT_SPLIT: {
      emit_args_ltr_slots(fn, e->args, 2);
      emit_load_slot(R_DI, e->args[0]->slot);
      emit_load_slot(R_SI, e->args[1]->slot);
      if (e->builtin == B_TEXT_STARTS) emit_call_label(RT.text_starts);
      else if (e->builtin == B_TEXT_ENDS) emit_call_label(RT.text_ends);
      else if (e->builtin == B_TEXT_CONTAINS) emit_call_label(RT.text_contains);
      else emit_call_label(RT.text_split);
      return;
    }
    case B_EMPTY:
      emit_expr(fn, e->args[0]);
      emit_mov_r_mem(R_AX, R_AX, 0);
      emit_test_rr(R_AX, R_AX);
      emit_setcc_al(CC_E);
      emit_movzx_eax_al();
      return;
    case B_AT: {
      Type *ct = type_resolve(e->args[0]->ty);
      if (ct->kind == TY_VIEW || ct->kind == TY_EDIT) ct = type_resolve(ct->elem);
      if (!g_hardened && ct->kind != TY_TEXT &&
          expr_is_simple(e->args[0]) && expr_is_simple(e->args[1])) {
        emit_simple_to_reg(fn, e->args[0], R_AX);
        emit_simple_to_reg(fn, e->args[1], R_9);
        emit_mov_r_mem(R_AX, R_AX, 16);
        emit_mov_r_mem_index(R_AX, R_AX, R_9, 3, 0);
        return;
      }
      if (expr_is_simple(e->args[0]) && expr_is_simple(e->args[1])) {
        emit_simple_to_reg(fn, e->args[0], R_DI);
        emit_simple_to_reg(fn, e->args[1], R_SI);
      } else {
        emit_expr(fn, e->args[0]);
        emit_push(R_AX);
        emit_expr(fn, e->args[1]);
        emit_mov_rr(R_SI, R_AX);
        emit_pop(R_DI);
      }
      if (ct->kind == TY_TEXT) emit_call_label(RT.text_at);
      else emit_call_label(RT.list_at);
      return;
    }
    case B_LIST_LITERAL: {
      emit_args_ltr_slots(fn, e->args, e->nargs);
      emit_push_args_reverse(e->args, e->nargs);
      emit_call_label(RT.list_new);
      emit_store_slot(e->slot, R_AX);
      for (int i = 0; i < e->nargs; i++) {
        emit_pop(R_SI);
        emit_load_slot(R_DI, e->slot);
        emit_call_label(RT.list_push);
      }
      emit_load_slot(R_AX, e->slot);
      return;
    }
    case B_PUSH:
      emit_builtin_push(fn, e);
      emit_xor_eax_eax();
      return;
    case B_POP:
      emit_expr(fn, e->args[0]);
      emit_mov_rr(R_DI, R_AX);
      emit_call_label(RT.list_pop);
      return;
    case B_CLEAR:
      emit_expr(fn, e->args[0]);
      emit_mov_rr(R_DI, R_AX);
      emit_call_label(RT.list_clear);
      return;
    case B_CLONE:
      emit_expr(fn, e->args[0]);
      emit_mov_rr(R_DI, R_AX);
      emit_call_label(RT.list_clone);
      return;
    case B_SET_AT:
      emit_args_ltr_slots(fn, e->args, 3);
      emit_load_slot(R_DI, e->args[0]->slot);
      emit_load_slot(R_SI, e->args[1]->slot);
      emit_load_slot(R_DX, e->args[2]->slot);
      emit_call_label(RT.list_set);
      emit_xor_eax_eax();
      return;
    case B_RANGE:
      emit_expr(fn, e->args[0]);
      emit_push(R_AX);
      emit_expr(fn, e->args[1]);
      emit_mov_rr(R_SI, R_AX);
      emit_pop(R_DI);
      emit_call_label(RT.range);
      return;
    case B_PRINTLN:
      emit_to_text(fn, e->args[0]);
      emit_mov_rr(R_DI, R_AX);
      emit_call_label(RT.println);
      emit_xor_eax_eax();
      return;
    case B_ASSERT: {
      int ok = asm_new_label();
      emit_expr(fn, e->args[0]);
      emit_test_rr(R_AX, R_AX);
      emit_jcc_label(CC_NE, ok);
      emit_call_label(RT.assert_fail);
      asm_bind_code(ok);
      emit_xor_eax_eax();
      return;
    }
    case B_PANIC:
      emit_to_text(fn, e->args[0]);
      emit_mov_rr(R_DI, R_AX);
      emit_call_label(RT.panic);
      return;
    case B_WRITE_TEXT:
      emit_expr(fn, e->args[0]);
      emit_push(R_AX);
      emit_expr(fn, e->args[1]);
      emit_mov_rr(R_SI, R_AX);
      emit_pop(R_DI);
      emit_call_label(RT.write_text);
      return;
    case B_READ_FILE:
      emit_expr(fn, e->args[0]);
      emit_mov_rr(R_DI, R_AX);
      emit_call_label(RT.read_file);
      return;
    case B_WRITE_FILE:
      emit_expr(fn, e->args[0]);
      emit_push(R_AX);
      emit_expr(fn, e->args[1]);
      emit_mov_rr(R_SI, R_AX);
      emit_pop(R_DI);
      emit_call_label(RT.write_file);
      return;
    case B_SPAWN:
      emit_expr(fn, e->args[0]);
      emit_mov_rr(R_DI, R_AX);
      emit_call_label(RT.spawn);
      return;
    case B_AWAIT:
      emit_expr(fn, e->args[0]);
      emit_mov_rr(R_DI, R_AX);
      emit_call_label(RT.await_task);
      return;
    case B_PROBLEM: {
      int na = e->nargs;
      emit_args_ltr_slots(fn, e->args, na);
      emit_push_args_reverse(e->args, na);
      emit_mov_r_imm32(R_DI, na);
      emit_mov_rr(R_SI, R_SP);
      emit_call_label(RT.problem_new);
      emit_add_rsp(8 * na);
      return;
    }
    case B_WITH_CONTEXT:
      emit_expr(fn, e->args[0]);
      emit_push(R_AX);
      emit_expr(fn, e->args[1]);
      emit_mov_rr(R_SI, R_AX);
      emit_pop(R_DI);
      emit_call_label(RT.problem_context);
      return;
    case B_TOKEN_NEW:
      emit_call_label(RT.token_new);
      return;
    case B_TOKEN_CANCEL:
      emit_expr(fn, e->args[0]);
      emit_mov_rr(R_DI, R_AX);
      emit_call_label(RT.token_cancel);
      return;
    case B_TOKEN_CANCELLED:
      emit_expr(fn, e->args[0]);
      emit_mov_rr(R_DI, R_AX);
      emit_call_label(RT.token_cancelled);
      return;
    case B_ARGS:
      emit_call_label(RT.args);
      return;
    case B_LIST_DIR:
      emit_expr(fn, e->args[0]);
      emit_mov_rr(R_DI, R_AX);
      emit_call_label(RT.list_dir);
      return;
    case B_ENV_GET:
      emit_expr(fn, e->args[0]);
      emit_mov_rr(R_DI, R_AX);
      emit_call_label(g_lbl_env_get);
      return;
    case B_MONOTONIC_MS:
      emit_call_label(g_lbl_monotonic_ms);
      return;
    case B_MONOTONIC_US:
      emit_call_label(g_lbl_monotonic_us);
      return;
    case B_UNIX_MS:
      emit_call_label(g_lbl_unix_ms);
      return;
    case B_SLEEP_MS:
      emit_expr(fn, e->args[0]);
      emit_mov_rr(R_DI, R_AX);
      emit_call_label(g_lbl_sleep_ms);
      emit_xor_eax_eax();
      return;
    case B_LIBRARY_LOAD:
      emit_expr(fn, e->args[0]);
      emit_mov_rr(R_DI, R_AX);
      emit_call_label(g_lbl_library_load);
      return;
    case B_LIBRARY_SYMBOL:
      emit_expr(fn, e->args[0]);
      emit_push(R_AX);
      emit_expr(fn, e->args[1]);
      emit_mov_rr(R_SI, R_AX);
      emit_pop(R_DI);
      emit_call_label(g_lbl_library_symbol);
      return;
    case B_LIBRARY_CALL1:
      emit_expr(fn, e->args[0]);
      emit_push(R_AX);
      emit_expr(fn, e->args[1]);
      emit_mov_rr(R_SI, R_AX);
      emit_pop(R_DI);
      emit_call_label(g_lbl_library_call1);
      return;
    case B_LIBRARY_CALL: {
      int n = e->nargs - 1;
      emit_args_ltr_slots(fn, e->args, e->nargs);
      for (int i = n; i >= 1; i--) {
        emit_load_slot(R_AX, e->args[i]->slot);
        emit_push(R_AX);
      }
      emit_push_zero();
      emit_load_slot(R_AX, e->args[0]->slot);
      emit_call_reg(R_AX);
      emit_add_rsp(8 * (n + 1));
      return;
    }
    case B_TEXT_FROM_BYTES:
      emit_expr(fn, e->args[0]);
      emit_mov_rr(R_DI, R_AX);
      emit_call_label(g_lbl_text_from_bytes);
      return;
    case B_TEXT_TO_BYTES:
      emit_expr(fn, e->args[0]);
      emit_mov_rr(R_DI, R_AX);
      emit_call_label(g_lbl_text_to_bytes);
      return;
    case B_SYSTEM:
      emit_expr(fn, e->args[0]);
      emit_mov_rr(R_DI, R_AX);
      emit_call_label(RT.system_exec);
      return;
    default:
      emit_xor_eax_eax();
      return;
  }
}

typedef struct OptEnv {
  Var *vars[64];
  int64_t vals[64];
  int n;
} OptEnv;

static int opt_env_get(OptEnv *env, Var *v, int64_t *out) {
  for (int i = 0; i < env->n; i++) {
    if (env->vars[i] == v) { *out = env->vals[i]; return 1; }
  }
  return 0;
}
static void opt_env_set(OptEnv *env, Var *v, int64_t val) {
  for (int i = 0; i < env->n; i++) {
    if (env->vars[i] == v) { env->vals[i] = val; return; }
  }
  if (env->n < 64) {
    env->vars[env->n] = v;
    env->vals[env->n] = val;
    env->n++;
  }
}
static void opt_env_del(OptEnv *env, Var *v) {
  for (int i = 0; i < env->n; i++) {
    if (env->vars[i] == v) {
      env->vars[i] = env->vars[env->n - 1];
      env->vals[i] = env->vals[env->n - 1];
      env->n--;
      return;
    }
  }
}
static int opt_var_safe(Var *v) {
  if (!v || v->is_captured || v->addr_taken || v->is_global_const ||
      v->is_closure_var || v->mode == V_EDIT || v->mode == V_VIEW) return 0;
  Type *t = type_resolve(v->type);
  return t && t->kind == TY_INT;
}
static int opt_const_eval(E *e, OptEnv *env, int64_t *out) {
  if (!e) return 0;
  if (e->kind == E_INT) { *out = e->ival; return 1; }
  if (e->kind == E_UINT && e->uval <= (uint64_t)INT64_MAX) {
    *out = (int64_t)e->uval;
    return 1;
  }
  if (e->kind == E_VAR && opt_var_safe(e->var))
    return opt_env_get(env, e->var, out);
  return 0;
}
static int opt_int_literal(E *e, int64_t *out) {
  if (!e) return 0;
  if (e->kind == E_INT) { *out = e->ival; return 1; }
  if (e->kind == E_UINT && e->uval <= (uint64_t)INT64_MAX) {
    *out = (int64_t)e->uval;
    return 1;
  }
  return 0;
}
static void opt_collect_stmts(E *e, E **st, int *ns, int max) {
  if (!e || *ns >= max) return;
  if (e->kind == E_DO) {
    for (int i = 0; i < e->nargs; i++) opt_collect_stmts(e->args[i], st, ns, max);
  } else {
    st[(*ns)++] = e;
  }
}
static int opt_range_sum(int64_t first, int64_t last, uint64_t count, uint64_t *out) {
  if (first < 0 || last < first) return 0;
  uint64_t a = count;
  uint64_t b = (uint64_t)first + (uint64_t)last;
  if ((uint64_t)last > UINT64_MAX - (uint64_t)first) return 0;
  if ((a & 1) == 0) a >>= 1;
  else if ((b & 1) == 0) b >>= 1;
  else return 0;
  if (a != 0 && b > UINT64_MAX / a) return 0;
  *out = a * b;
  return 1;
}
static int try_fold_while(FuncInst *fn, E *e, OptEnv *env) {
  if (!e || e->kind != E_WHILE || !e->a || e->a->kind != E_BUILTIN ||
      e->a->builtin != B_LT || e->a->nargs != 2) return 0;
  E *lv = e->a->args[0];
  if (!lv || lv->kind != E_VAR || !lv->var) return 0;
  Var *iv = lv->var;
  if (iv->owner != fn || !opt_var_safe(iv)) return 0;
  Type *it = type_resolve(iv->type);
  if (!it || it->kind != TY_INT) return 0;
  int64_t bound = 0;
  if (!opt_int_literal(e->a->args[1], &bound) || bound < 0) return 0;
  int64_t start = 0;
  if (!opt_env_get(env, iv, &start) || start < 0 || start >= bound) return 0;
  E *st[4];
  int ns = 0;
  opt_collect_stmts(e->b, st, &ns, 4);
  if (ns != 2) return 0;
  E *inc_stmt = NULL, *acc_stmt = NULL;
  int inc_idx = -1, acc_idx = -1;
  for (int i = 0; i < 2; i++) {
    E *s = st[i];
    if (!s || s->kind != E_ASSIGN_VAR || !s->var || !s->a ||
        s->a->kind != E_BUILTIN || s->a->builtin != B_ADD || s->a->nargs != 2)
      return 0;
  }
  for (int i = 0; i < 2; i++) {
    E *s = st[i];
    E *a0 = s->a->args[0], *a1 = s->a->args[1];
    int64_t one = 0;
    int is_inc = 0;
    if (a0 && a0->kind == E_VAR && a0->var == s->var &&
        opt_int_literal(a1, &one) && one == 1) is_inc = 1;
    if (a1 && a1->kind == E_VAR && a1->var == s->var &&
        opt_int_literal(a0, &one) && one == 1) is_inc = 1;
    if (is_inc) {
      if (inc_stmt) return 0;
      inc_stmt = s;
      inc_idx = i;
    }
  }
  if (!inc_stmt) return 0;
  Var *inc_var = inc_stmt->var;
  for (int i = 0; i < 2; i++) {
    if (i == inc_idx) continue;
    E *s = st[i];
    if (!s->var || s->var == inc_var || !opt_var_safe(s->var)) return 0;
    Type *at = type_resolve(s->var->type);
    if (!at || at->kind != TY_INT) return 0;
    E *a0 = s->a->args[0], *a1 = s->a->args[1];
    int ok = 0;
    if (a0 && a0->kind == E_VAR && a0->var == s->var &&
        a1 && a1->kind == E_VAR && a1->var == inc_var) ok = 1;
    if (a1 && a1->kind == E_VAR && a1->var == s->var &&
        a0 && a0->kind == E_VAR && a0->var == inc_var) ok = 1;
    if (!ok) return 0;
    acc_stmt = s;
    acc_idx = i;
  }
  if (!acc_stmt) return 0;
  Var *acc = acc_stmt->var;
  int64_t acc0 = 0;
  if (!opt_env_get(env, acc, &acc0) || acc0 < 0) return 0;
  uint64_t count = (uint64_t)bound - (uint64_t)start;
  int acc_first = acc_idx < inc_idx;
  int64_t first = acc_first ? start : start + 1;
  int64_t last = acc_first ? bound - 1 : bound;
  uint64_t sum = 0;
  if (!opt_range_sum(first, last, count, &sum)) return 0;
  if (sum > (uint64_t)INT64_MAX || (uint64_t)acc0 > (uint64_t)INT64_MAX - sum)
    return 0;
  int64_t final_acc = acc0 + (int64_t)sum;
  int64_t final_iv = bound;
  E *nacc = e_new(E_ASSIGN_VAR, e->loc, ty_unit);
  nacc->var = acc;
  E *vacc = e_new(E_INT, e->loc, acc->type);
  vacc->ival = final_acc;
  nacc->a = vacc;
  E *niv = e_new(E_ASSIGN_VAR, e->loc, ty_unit);
  niv->var = inc_var;
  E *viv = e_new(E_INT, e->loc, inc_var->type);
  viv->ival = final_iv;
  niv->a = viv;
  e->kind = E_DO;
  e->a = NULL;
  e->b = NULL;
  e->c = NULL;
  e->pat = NULL;
  e->nargs = 2;
  e->args = xmalloc(sizeof(E *) * 2);
  e->args[0] = nacc;
  e->args[1] = niv;
  opt_env_set(env, acc, final_acc);
  opt_env_set(env, inc_var, final_iv);
  return 1;
}

static void opt_expr(FuncInst *fn, E *e, OptEnv *env);

static void opt_leaf_update(FuncInst *fn, E *e, OptEnv *env) {
  if (!e) return;
  if (e->kind == E_LET) {
    E *rhs = e->a;
    if (rhs && (rhs->kind == E_INT || rhs->kind == E_UINT)) {
      if (opt_var_safe(e->var)) {
        int64_t v = 0;
        if (opt_const_eval(rhs, env, &v)) opt_env_set(env, e->var, v);
        else opt_env_del(env, e->var);
      }
    } else if (rhs && rhs->kind == E_VAR) {
      OptEnv tmp = *env;
      opt_expr(fn, rhs, &tmp);
      int64_t v = 0;
      if (opt_var_safe(e->var) && opt_const_eval(rhs, &tmp, &v))
        opt_env_set(env, e->var, v);
      else if (e->var) opt_env_del(env, e->var);
    } else {
      OptEnv tmp = *env;
      opt_expr(fn, rhs, &tmp);
      env->n = 0;
      int64_t v = 0;
      if (opt_var_safe(e->var) && opt_const_eval(rhs, env, &v))
        opt_env_set(env, e->var, v);
    }
  } else if (e->kind == E_ASSIGN_VAR) {
    E *rhs = e->a;
    if (rhs && (rhs->kind == E_INT || rhs->kind == E_UINT)) {
      if (opt_var_safe(e->var)) {
        int64_t v = 0;
        if (opt_const_eval(rhs, env, &v)) opt_env_set(env, e->var, v);
        else opt_env_del(env, e->var);
      }
    } else if (rhs && rhs->kind == E_VAR) {
      int64_t v = 0;
      if (opt_var_safe(e->var) && opt_const_eval(rhs, env, &v))
        opt_env_set(env, e->var, v);
      else if (e->var) opt_env_del(env, e->var);
    } else {
      OptEnv tmp = *env;
      opt_expr(fn, rhs, &tmp);
      env->n = 0;
      int64_t v = 0;
      if (opt_var_safe(e->var) && opt_const_eval(rhs, env, &v))
        opt_env_set(env, e->var, v);
    }
  }
}

static void opt_expr(FuncInst *fn, E *e, OptEnv *env) {
  if (!e) return;
  switch (e->kind) {
    case E_DO:
      for (int i = 0; i < e->nargs; i++) opt_expr(fn, e->args[i], env);
      return;
    case E_LET:
    case E_ASSIGN_VAR:
      opt_leaf_update(fn, e, env);
      return;
    case E_WHILE:
      if (!try_fold_while(fn, e, env)) {
        OptEnv ce = *env;
        opt_expr(fn, e->a, &ce);
        OptEnv be = *env;
        opt_expr(fn, e->b, &be);
        env->n = 0;
      }
      return;
    case E_IF:
      opt_expr(fn, e->a, env);
      {
        OptEnv e1 = *env, e2 = *env;
        opt_expr(fn, e->b, &e1);
        opt_expr(fn, e->c, &e2);
      }
      env->n = 0;
      return;
    case E_LOOP:
      {
        OptEnv be = *env;
        opt_expr(fn, e->b, &be);
      }
      env->n = 0;
      return;
    case E_FOR:
      {
        OptEnv ce = *env, be = *env;
        opt_expr(fn, e->a, &ce);
        opt_expr(fn, e->b, &be);
      }
      env->n = 0;
      return;
    case E_MATCH:
      opt_expr(fn, e->a, env);
      for (int i = 0; i < e->narms; i++) {
        OptEnv ae = *env;
        opt_expr(fn, e->arms[i].guard, &ae);
        opt_expr(fn, e->arms[i].body, &ae);
      }
      env->n = 0;
      return;
    case E_TRY:
      {
        OptEnv te = *env;
        opt_expr(fn, e->a, &te);
      }
      env->n = 0;
      return;
    case E_RETURN:
    case E_PANIC:
    case E_BREAK:
    case E_CONTINUE:
      if (e->a) {
        OptEnv te = *env;
        opt_expr(fn, e->a, &te);
      }
      return;
    default: {
      OptEnv te = *env;
      opt_expr(fn, e->a, &te);
      opt_expr(fn, e->b, &te);
      opt_expr(fn, e->c, &te);
      for (int i = 0; i < e->nargs; i++) opt_expr(fn, e->args[i], &te);
      for (int i = 0; i < e->narms; i++) {
        opt_expr(fn, e->arms[i].guard, &te);
        opt_expr(fn, e->arms[i].body, &te);
      }
      return;
    }
  }
}

static int fold_int_literal(E *e, int64_t *out) {
  if (!e || e->kind != E_INT) return 0;
  *out = e->ival;
  return 1;
}

static void fold_const_expr(E *e) {
  if (!e) return;
  fold_const_expr(e->a);
  fold_const_expr(e->b);
  fold_const_expr(e->c);
  for (int i = 0; i < e->nargs; i++) fold_const_expr(e->args[i]);
  for (int i = 0; i < e->narms; i++) {
    fold_const_expr(e->arms[i].guard);
    fold_const_expr(e->arms[i].body);
  }
  if (e->kind != E_BUILTIN) return;
  if (e->builtin == B_NOT && e->nargs == 1 && e->args[0] &&
      e->args[0]->kind == E_BOOL) {
    int v = e->args[0]->bval;
    e->kind = E_BOOL;
    e->bval = !v;
    e->nargs = 0;
    return;
  }
  if (e->nargs != 2) return;
  int64_t a = 0, b = 0;
  if (!fold_int_literal(e->args[0], &a) || !fold_int_literal(e->args[1], &b))
    return;
  Type *ty = type_resolve(e->ty);
  if (ty && ty->kind == TY_INT) {
    int ok = 0;
    __int128 r = 0;
    switch (e->builtin) {
      case B_ADD: r = (__int128)a + (__int128)b; ok = 1; break;
      case B_SUB: r = (__int128)a - (__int128)b; ok = 1; break;
      case B_MUL: r = (__int128)a * (__int128)b; ok = 1; break;
      case B_DIV:
        if (b != 0 && !(a == INT64_MIN && b == -1)) { r = a / b; ok = 1; }
        break;
      case B_MOD:
        if (b != 0 && !(a == INT64_MIN && b == -1)) { r = a % b; ok = 1; }
        break;
      default: break;
    }
    if (ok && r >= (__int128)INT64_MIN && r <= (__int128)INT64_MAX) {
      e->kind = E_INT;
      e->ival = (int64_t)r;
      e->nargs = 0;
      return;
    }
  }
  Type *at = type_resolve(e->args[0]->ty);
  if (at && at->kind == TY_INT) {
    int res = 0;
    switch (e->builtin) {
      case B_LT: res = a < b; break;
      case B_LE: res = a <= b; break;
      case B_GT: res = a > b; break;
      case B_GE: res = a >= b; break;
      case B_EQ: res = a == b; break;
      case B_NE: res = a != b; break;
      default: return;
    }
    e->kind = E_BOOL;
    e->bval = res;
    e->nargs = 0;
  }
}

static void optimize_function(FuncInst *fn) {
  if (!fn || !fn->body_expr) return;
  scan_addr_taken_e(fn->body_expr);
  if (g_opt_level >= 2) fold_const_expr(fn->body_expr);
  if (g_opt_level <= 0) return;
  OptEnv env;
  env.n = 0;
  opt_expr(fn, fn->body_expr, &env);
}

static int to_text_is_slot_free(E *e) {
  while (e && e->kind == E_TO_TEXT) e = e->a;
  if (!e) return 0;
  Type *t = type_resolve(e->ty);
  if (!t) return 0;
  if (t->kind == TY_VIEW || t->kind == TY_EDIT) t = type_resolve(t->elem);
  return t && t->kind == TY_TEXT;
}

static int expr_fits_frameless(FuncInst *fn, E *e) {
  if (!e) return 1;
  switch (e->kind) {
    case E_CALL:
      if (e->nargs > 1) return 0;
      break;
    case E_CALL_CLOSURE: case E_EXTERN: case E_RECORD: case E_CHOICE:
    case E_TRY: case E_MATCH: case E_FOR: case E_MAKE_CLOSURE:
    case E_SET_FIELD: case E_ADDR:
      return 0;
    case E_TO_TEXT:
      if (!to_text_is_slot_free(e)) return 0;
      break;
    default:
      break;
  }
  if (e->kind == E_BUILTIN) {
    switch (e->builtin) {
      case B_FORMAT: case B_TEXT_CONCAT: case B_TEXT_SLICE:
      case B_TEXT_STARTS: case B_TEXT_ENDS: case B_TEXT_CONTAINS:
      case B_TEXT_SPLIT: case B_SET_AT: case B_LIST_LITERAL:
      case B_PROBLEM: case B_LIBRARY_CALL:
        return 0;
      case B_PRINTLN: case B_PANIC:
        if (!e->nargs || !to_text_is_slot_free(e->args[0])) return 0;
        break;
      default:
        break;
    }
  }
  if (!expr_fits_frameless(fn, e->a) ||
      !expr_fits_frameless(fn, e->b) ||
      !expr_fits_frameless(fn, e->c)) return 0;
  for (int i = 0; i < e->nargs; i++)
    if (!expr_fits_frameless(fn, e->args[i])) return 0;
  for (int i = 0; i < e->narms; i++)
    if (!expr_fits_frameless(fn, e->arms[i].guard) ||
        !expr_fits_frameless(fn, e->arms[i].body)) return 0;
  return 1;
}

static int fn_fits_frameless(FuncInst *fn) {
  if (!g_frameless_enabled) return 0;
  if (!fn || fn->is_closure || fn->ncaptures > 0 || fn->is_extern) return 0;
  for (int i = 0; i < fn->nlocals; i++) {
    Var *v = fn->locals[i];
    if (v && v->owner == fn && v->reg < 0) return 0;
  }
  for (int i = 0; i < fn->nparams; i++) {
    Var *v = fn->param_vars[i];
    if (!v || v->owner != fn || v->reg < 0) return 0;
  }
  return expr_fits_frameless(fn, fn->body_expr);
}

static void emit_func(FuncInst *fn) {
  if (!fn || fn->emitted || !fn->body_expr || fn->is_extern) return;
  fn->emitted = 1;
  optimize_function(fn);
  assign_slots_e(fn, fn->body_expr);
  assign_regs(fn);
  fn->scratch_next = 0;
  int frame_bytes = 8 * (fn->n_slots + 256 + N_VAR_REGS);
  frame_bytes = (frame_bytes + 15) & ~15;
  if (frame_bytes < 16) frame_bytes = 16;
  int code_lbl = func_code_label(fn);
  asm_bind_code(code_lbl);
  if (g_debug_symbols && fn->decl && fn->decl->loc.file)
    record_line(g_code.len, fn->decl->loc);
  if (g_debug_symbols) {
    char sym_name[512];
    snprintf(sym_name, sizeof(sym_name), "%s.%s",
             fn->mod ? fn->mod->name : "?",
             fn->name ? fn->name : "fn");
    sym_record(code_lbl, sym_name);
    debug_record_func(code_lbl, fn);
  }
  int frameless = fn_fits_frameless(fn);
  int used_regs[N_VAR_REGS];
  int nused_regs = 0;
  for (int i = 0; i < N_VAR_REGS; i++) {
    used_regs[i] = 0;
    if (!frameless) continue;
    for (int j = 0; j < fn->nlocals; j++) {
      Var *v = fn->locals[j];
      if (v && v->owner == fn && v->reg == g_var_regs[i]) {
        used_regs[i] = 1;
        nused_regs++;
        break;
      }
    }
  }
  FuncInst *prev_fn = g_cur_fn;
  int prev_epi = g_cur_epilogue;
  int prev_frameless = g_cur_frameless;
  g_cur_fn = fn;
  g_cur_epilogue = asm_new_label();
  int fast_entry = func_can_fast_entry(fn);
  int body_lbl = -1;
  if (fast_entry) body_lbl = asm_new_label();
  if (frameless) {
    for (int i = 0; i < N_VAR_REGS; i++)
      if (used_regs[i]) emit_push(g_var_regs[i]);
    int pad = 0;
    if (nused_regs % 2 == 0) {
      emit_sub_rsp(8);
      pad = 8;
    }
    int off = 8 * nused_regs + pad + 16;
    for (int i = 0; i < fn->nparams; i++) {
      Var *v = fn->param_vars[i];
      if (!v || v->reg < 0) die_fmt("internal: frameless parameter without register");
      emit_mov_r_mem(v->reg, R_SP, off + 8 * i);
    }
    if (fast_entry) {
      emit_jmp_label(body_lbl);
      asm_bind_code(func_fast_label(fn));
      for (int i = 0; i < N_VAR_REGS; i++)
        if (used_regs[i]) emit_push(g_var_regs[i]);
      if (nused_regs % 2 == 0) emit_sub_rsp(8);
      for (int i = 0; i < fn->nparams; i++) {
        Var *v = fn->param_vars[i];
        if (!v || v->reg < 0) die_fmt("internal: frameless fast parameter without register");
        emit_mov_rr(v->reg, g_call_arg_regs[i]);
      }
      asm_bind_code(body_lbl);
    }
  } else {
    emit_push(R_BP);
    emit_mov_rr(R_BP, R_SP);
    emit_sub_rsp(frame_bytes);
    emit_var_save_regs(fn, 1);
    for (int i = 0; i < fn->nparams; i++) {
      Var *v = fn->param_vars[i];
      if (v->owner == fn && v->reg >= 0) {
        emit_mov_r_mem(v->reg, R_BP, 24 + 8 * i);
      } else {
        emit_mov_r_mem(R_AX, R_BP, 24 + 8 * i);
        emit_var_init(fn, v);
      }
    }
    if (fast_entry) {
      emit_jmp_label(body_lbl);
      asm_bind_code(func_fast_label(fn));
      emit_push(R_BP);
      emit_mov_rr(R_BP, R_SP);
      emit_sub_rsp(frame_bytes);
      emit_var_save_regs(fn, 1);
      for (int i = 0; i < fn->nparams; i++) {
        Var *v = fn->param_vars[i];
        if (v->owner == fn && v->reg >= 0) emit_mov_rr(v->reg, g_call_arg_regs[i]);
        else emit_store_slot(v->slot, g_call_arg_regs[i]);
      }
      asm_bind_code(body_lbl);
    }
  }
  g_cur_frameless = frameless;
  emit_expr(fn, fn->body_expr);
  g_cur_frameless = prev_frameless;
  asm_bind_code(g_cur_epilogue);
  if (frameless) {
    if (nused_regs % 2 == 0) emit_add_rsp(8);
    for (int i = N_VAR_REGS - 1; i >= 0; i--)
      if (used_regs[i]) emit_pop(g_var_regs[i]);
    emit_ret();
  } else {
    emit_var_save_regs(fn, 0);
    emit_leave_ret();
  }
  g_cur_fn = prev_fn;
  g_cur_epilogue = prev_epi;
}

static void ensure_const_data(ConstDecl *c) {
  if (c->data_label) return;
  int lbl = asm_new_label();
  c->data_label = lbl;
  char sym[512];
  snprintf(sym, sizeof(sym), "%s.%s",
           c->mod ? c->mod->name : "?",
           c->name ? c->name : "const");
  label_set_name(lbl, sym);
  if (g_emit_module && c->mod != g_emit_module) {
    /* External constant from another object: leave undefined for linker. */
    g_labels[lbl].kind = -2;
    return;
  }
  if (c->lit_kind == 4) {
    int sl = intern_text_label(c->lit_s ? c->lit_s : "", c->lit_slen);
    d_align8();
    asm_bind_data(lbl);
    size_t off = g_data.len;
    d_u64(0);
    add_fixup(2, off, sl, 0);
  } else {
    d_align8();
    asm_bind_data(lbl);
    uint64_t v = 0;
    if (c->lit_kind == 1) v = (uint64_t)c->lit_i;
    else if (c->lit_kind == 2) v = c->lit_u;
    else if (c->lit_kind == 3) memcpy(&v, &c->lit_f, 8);
    else if (c->lit_kind == 5) v = c->lit_ch;
    else if (c->lit_kind == 6) v = (uint64_t)c->lit_b;
    d_u64(v);
  }
}

static void emit_start_code(void) {
  asm_bind_code(RT.start_label);
  if (g_windows_target) {
    if (!g_main_inst) die_fmt("internal: no main function");
    emit_sub_rsp(8);
    emit_mov_mem_imm32(R_SP, 0, 0);
    emit_call_label(func_code_label(g_main_inst));
    emit_add_rsp(8);
    emit_call_label(RT.wait_all);
    int iexit = pe_import("ExitProcess");
    emit_win_begin(0);
    emit_xor_rr(R_CX, R_CX);
    emit_win_call(iexit);
    emit_hlt();
    return;
  }
  /* Save the initial argv stack pointer before using the stack. */
  emit_mov_rr(R_AX, R_SP);
  emit_mov_r_label(R_10, RT.argv_ptr, 0);
  emit_mov_mem_r(R_10, 0, R_AX);
  /* envp = rsp + 8 * (argc + 2) */
  emit_mov_r_mem(R_DX, R_AX, 0);
  emit_add_imm(R_DX, 2);
  emit_shl_imm(R_DX, 3);
  emit_add_rr(R_AX, R_DX);
  emit_mov_r_label(R_10, RT.envp_ptr, 0);
  emit_mov_mem_r(R_10, 0, R_AX);
  /* mmap heap arena: 1 GiB */
  emit_mov_r_imm32(R_AX, 9);
  emit_mov_r_imm32(R_DI, 0);
  emit_mov_r_imm32(R_SI, 1073741824);
  emit_mov_r_imm32(R_DX, 3);
  emit_mov_r_imm32(R_10, 0x22);
  emit_mov_r_imm64(R_8, (uint64_t)-1);
  emit_mov_r_imm32(R_9, 0);
  emit_syscall();
  emit_mov_r_label(R_11, RT.heap_cur, 0);
  emit_mov_mem_r(R_11, 0, R_AX);
  emit_mov_rr(R_DX, R_SI);
  emit_add_rr(R_AX, R_DX);
  emit_mov_r_label(R_11, RT.heap_end, 0);
  emit_mov_mem_r(R_11, 0, R_AX);
  /* create the shared epoll instance before threads can race to initialize it */
  emit_mov_r_imm32(R_AX, 291);
  emit_xor_rr(R_DI, R_DI);
  emit_syscall();
  emit_mov_r_label(R_10, g_lbl_epfd, 0);
  emit_mov_mem_r(R_10, 0, R_AX);
  /* call main with a null closure environment */
  if (!g_main_inst) die_fmt("internal: no main function");
  emit_sub_rsp(8);
  emit_mov_mem_imm32(R_SP, 0, 0);
  emit_call_label(func_code_label(g_main_inst));
  emit_add_rsp(8);
  emit_call_label(RT.wait_all);
  emit_mov_r_imm32(R_AX, 60);
  emit_xor_rr(R_DI, R_DI);
  emit_syscall();
  emit_hlt();
}

static void emit_program_code(Program *prog) {
  if (g_emit_shared || g_emit_dll) {
    g_pic_mode = 1;
    g_emit_module = NULL;
    emit_runtime();
    emit_runtime_primitives();
    for (int m = 0; m < prog->nmodules; m++) {
      Module *mod = prog->modules[m];
      for (int i = 0; i < mod->nconsts; i++) ensure_const_data(&mod->consts[i]);
    }
    for (int i = 0; i < g_ninsts; i++) emit_func(g_insts[i]);
    return;
  }
  int module_mode = (g_emit_object && g_object_module_name && g_object_module_name[0]);
  Module *selected = NULL;
  if (module_mode) {
    selected = program_find_module(prog, g_object_module_name);
    if (!selected) die_fmt("module '%s' not found for object emission", g_object_module_name);
    g_emit_module = selected;
  }
  emit_runtime();
  emit_runtime_primitives();
  int runtime_labels = g_nlabels;
  int library_object = module_mode && !g_main_inst;
  /* Give every runtime label a stable cross-object name on first setup. */
  for (int i = 0; i < runtime_labels; i++) {
    if (library_object && i == RT.start_label) continue;
    if (!label_get_name(i)) {
      char rn[64];
      if (i == RT.start_label) snprintf(rn, sizeof(rn), "_start");
      else snprintf(rn, sizeof(rn), "__rt_L%d", i);
      label_set_name(i, rn);
    }
  }
  if (library_object) {
    /* Library objects reference runtime symbols supplied by the app object. */
    for (int i = 0; i < runtime_labels; i++) {
      g_labels[i].kind = -2;
      g_labels[i].off = 0;
    }
    g_code.len = 0;
    g_data.len = 0;
    g_bss_size = 0;
    g_nfixups = 0;
  }
  if (module_mode) {
    for (int i = 0; i < selected->nconsts; i++) ensure_const_data(&selected->consts[i]);
  } else {
    for (int m = 0; m < prog->nmodules; m++) {
      Module *mod = prog->modules[m];
      for (int i = 0; i < mod->nconsts; i++) ensure_const_data(&mod->consts[i]);
    }
  }
  /* Emit selected or all functions; generic instantiations are emitted in the
     consuming object because they are generated at the call site. */
  for (int i = 0; i < g_ninsts; i++) {
    FuncInst *fi = g_insts[i];
    if (module_mode && fi->mod != selected) {
      int generic_related = 0;
      for (FuncInst *p = fi; p; p = p->parent) {
        if (p->ntparams > 0 || (p->decl && p->decl->ntparams > 0)) {
          generic_related = 1;
          break;
        }
      }
      if (!generic_related) continue;
    }
    emit_func(fi);
  }
  if (g_main_inst) emit_start_code();
}

/* ------------------------------------------------------------------ */
/* ELF64 writer                                                        */
/* ------------------------------------------------------------------ */

static void put_le16(uint8_t *p, uint16_t v) { memcpy(p, &v, 2); }
static void put_le32(uint8_t *p, uint32_t v) { memcpy(p, &v, 4); }
static void put_le64(uint8_t *p, uint64_t v) { memcpy(p, &v, 8); }

static void buf_uleb(Buf *b, uint64_t v) {
  do {
    uint8_t byte = (uint8_t)(v & 0x7f);
    v >>= 7;
    if (v) byte |= 0x80;
    buf_putc(b, (char)byte);
  } while (v);
}
static void buf_sleb(Buf *b, int64_t v) {
  int more = 1;
  while (more) {
    uint8_t byte = (uint8_t)(v & 0x7f);
    v >>= 7;
    if ((v == 0 && !(byte & 0x40)) || (v == -1 && (byte & 0x40))) more = 0;
    else byte |= 0x80;
    buf_putc(b, (char)byte);
  }
}
static void buf_u16(Buf *b, uint16_t v) {
  uint8_t t[2];
  put_le16(t, v);
  buf_putn(b, (char *)t, 2);
}
static void buf_u32(Buf *b, uint32_t v) {
  uint8_t t[4];
  put_le32(t, v);
  buf_putn(b, (char *)t, 4);
}
static void buf_u64(Buf *b, uint64_t v) {
  uint8_t t[8];
  put_le64(t, v);
  buf_putn(b, (char *)t, 8);
}

static void append_shdr(Buf *b, uint32_t name, uint32_t type, uint64_t flags,
                        uint64_t addr, uint64_t off, uint64_t size,
                        uint32_t link, uint32_t info,
                        uint64_t addralign, uint64_t entsize) {
  uint8_t h[64];
  memset(h, 0, sizeof(h));
  put_le32(h + 0, name);
  put_le32(h + 4, type);
  put_le64(h + 8, flags);
  put_le64(h + 16, addr);
  put_le64(h + 24, off);
  put_le64(h + 32, size);
  put_le32(h + 40, link);
  put_le32(h + 44, info);
  put_le64(h + 48, addralign);
  put_le64(h + 56, entsize);
  buf_putn(b, (char *)h, 64);
}

typedef struct DbgReloc {
  int section; /* 0 = .debug_info, 1 = .debug_line */
  size_t off;
  size_t addend;
} DbgReloc;

typedef struct DwType {
  Type *t;
  char *name;
  TypeKind kind;
  int off;
} DwType;

static DwType *g_dw_types;
static int g_dw_ntypes;

typedef struct DwPatch {
  size_t off;
  int tid;
  uint32_t raw;
  int has_raw;
} DwPatch;

typedef struct DwCtx {
  Buf *die;
  int object;
  uint64_t base_addr;
  DbgReloc *relocs;
  int nrelocs;
  DwPatch *patches;
  int npatches;
} DwCtx;

static void dw_put_string(Buf *b, const char *s) {
  buf_puts(b, s ? s : "");
  buf_putc(b, 0);
}

static int dw_type_id(Type *t) {
  t = type_resolve(t);
  if (!t) return -1;
  for (int i = 0; i < g_dw_ntypes; i++)
    if (g_dw_types[i].t == t) return i;
  g_dw_types = xrealloc(g_dw_types, sizeof(DwType) * (size_t)(g_dw_ntypes + 1));
  int id = g_dw_ntypes++;
  g_dw_types[id].t = t;
  g_dw_types[id].name = type_name(t);
  g_dw_types[id].kind = t->kind;
  g_dw_types[id].off = -1;
  if (t->kind == TY_TEXT) dw_type_id(ty_char);
  else if (t->kind == TY_LIST || t->kind == TY_VIEW || t->kind == TY_EDIT ||
           t->kind == TY_TASK) {
    if (t->elem) dw_type_id(t->elem);
  } else if (t->kind == TY_CLOSURE) {
    if (t->cret) dw_type_id(t->cret);
  } else if (t->kind == TY_RECORD) {
    for (int i = 0; i < t->nfields; i++) dw_type_id(t->fields[i].type);
  }
  return id;
}

static void dw_add_patch(DwCtx *c, size_t off, int tid, uint32_t raw, int has_raw) {
  c->patches = xrealloc(c->patches, sizeof(DwPatch) * (size_t)(c->npatches + 1));
  c->patches[c->npatches].off = off;
  c->patches[c->npatches].tid = tid;
  c->patches[c->npatches].raw = raw;
  c->patches[c->npatches].has_raw = has_raw;
  c->npatches++;
}

static void dw_add_reloc(DwCtx *c, int section, size_t off, size_t addend) {
  c->relocs = xrealloc(c->relocs, sizeof(DbgReloc) * (size_t)(c->nrelocs + 1));
  c->relocs[c->nrelocs].section = section;
  c->relocs[c->nrelocs].off = off;
  c->relocs[c->nrelocs].addend = addend;
  c->nrelocs++;
}

static void dw_emit_typeref(DwCtx *c, Type *t) {
  int id = dw_type_id(t);
  size_t off = c->die->len;
  buf_u32(c->die, 0);
  if (id < 0) return;
  if (g_dw_types[id].off >= 0)
    put_le32((uint8_t *)c->die->data + off, (uint32_t)(11 + g_dw_types[id].off));
  else
    dw_add_patch(c, off, id, 0, 0);
}

static Type *dw_pointer_target(Type *t) {
  if (t->kind == TY_TEXT) return ty_char;
  if (t->kind == TY_LIST || t->kind == TY_VIEW || t->kind == TY_EDIT || t->kind == TY_TASK)
    return t->elem ? t->elem : ty_unit;
  if (t->kind == TY_CLOSURE) return t->cret ? t->cret : ty_unit;
  return ty_unit;
}

static void dw_emit_exprloc_fbreg(Buf *b, int slot) {
  Buf e = {0};
  buf_putc(&e, 0x91); /* DW_OP_fbreg */
  buf_sleb(&e, slot_disp(slot));
  buf_uleb(b, (uint64_t)e.len);
  buf_putn(b, e.data, e.len);
  free(e.data);
}

static void dw_emit_exprloc_rbp(Buf *b) {
  buf_uleb(b, 1);
  buf_putc(b, 0x56); /* DW_OP_reg6 (rbp) */
}

static const char *dw_sym_name_for_label(int label) {
  for (int i = 0; i < g_nsyms; i++)
    if (g_sym_labels[i] == label) return g_sym_names[i];
  return NULL;
}

static void build_dwarf(Program *prog, int object, uint64_t base_addr,
                        Buf *out_abbrev, Buf *out_info, Buf *out_line,
                        DbgReloc **out_relocs, int *out_nrelocs) {
  for (int i = 0; i < g_dw_ntypes; i++) free(g_dw_types[i].name);
  free(g_dw_types);
  g_dw_types = NULL;
  g_dw_ntypes = 0;
  for (int i = 0; i < g_ndbg_funcs; i++) {
    FuncInst *fn = g_dbg_funcs[i].fn;
    if (!fn) continue;
    if (fn->ret_type) dw_type_id(fn->ret_type);
    for (int p = 0; p < fn->nparams; p++)
      if (fn->param_vars && fn->param_vars[p]) dw_type_id(fn->param_vars[p]->type);
    for (int j = 0; j < fn->nlocals; j++)
      if (fn->locals[j]) dw_type_id(fn->locals[j]->type);
  }
  Buf abbrev = {0};
  struct { int code, tag, children; } units[] = {
    {1, 0x11, 1}, /* compile_unit */
    {2, 0x2e, 1}, /* subprogram */
    {3, 0x05, 0}, /* formal_parameter */
    {4, 0x34, 0}, /* variable */
    {5, 0x24, 0}, /* base_type */
    {6, 0x0f, 0}, /* pointer_type */
    {7, 0x13, 1}, /* structure_type */
    {8, 0x0d, 0}, /* member */
    {9, 0x3b, 0}, /* unspecified_type */
    {10, 0x16, 0}, /* typedef */
  };
  static const uint8_t attrs_cu[] = {
    0x25,0x08, 0x13,0x05, 0x03,0x08, 0x1b,0x08,
    0x11,0x01, 0x12,0x07, 0x10,0x17, 0,0
  };
  static const uint8_t attrs_sub[] = {
    0x03,0x08, 0x11,0x01, 0x12,0x07, 0x40,0x18, 0,0
  };
  static const uint8_t attrs_var[] = {
    0x03,0x08, 0x49,0x13, 0x02,0x18, 0,0
  };
  static const uint8_t attrs_base[] = {
    0x03,0x08, 0x3e,0x0b, 0x0b,0x0b, 0,0
  };
  static const uint8_t attrs_ptr[] = {
    0x49,0x13, 0x0b,0x0b, 0,0
  };
  static const uint8_t attrs_struct[] = {
    0x03,0x08, 0x0b,0x0b, 0,0
  };
  static const uint8_t attrs_member[] = {
    0x03,0x08, 0x49,0x13, 0x38,0x0b, 0,0
  };
  static const uint8_t attrs_unspec[] = { 0x03,0x08, 0,0 };
  static const uint8_t attrs_typedef[] = { 0x03,0x08, 0x49,0x13, 0,0 };
  for (size_t ui = 0; ui < sizeof(units)/sizeof(units[0]); ui++) {
    buf_uleb(&abbrev, (uint64_t)units[ui].code);
    buf_uleb(&abbrev, (uint64_t)units[ui].tag);
    buf_putc(&abbrev, (char)units[ui].children);
    const uint8_t *at = NULL;
    size_t alen = 0;
    switch (units[ui].code) {
      case 1: at = attrs_cu; alen = sizeof(attrs_cu); break;
      case 2: at = attrs_sub; alen = sizeof(attrs_sub); break;
      case 3: case 4: at = attrs_var; alen = sizeof(attrs_var); break;
      case 5: at = attrs_base; alen = sizeof(attrs_base); break;
      case 6: at = attrs_ptr; alen = sizeof(attrs_ptr); break;
      case 7: at = attrs_struct; alen = sizeof(attrs_struct); break;
      case 8: at = attrs_member; alen = sizeof(attrs_member); break;
      case 9: at = attrs_unspec; alen = sizeof(attrs_unspec); break;
      case 10: at = attrs_typedef; alen = sizeof(attrs_typedef); break;
    }
    if (at) buf_putn(&abbrev, (const char *)at, alen);
  }
  buf_putc(&abbrev, 0);

  Buf die = {0};
  DwCtx c = {0};
  c.die = &die;
  c.object = object;
  c.base_addr = base_addr;
  /* compile unit DIE (children follow immediately) */
  buf_uleb(&die, 1);
  dw_put_string(&die, "crips 0.1.0");
  buf_u16(&die, 0x000c);
  dw_put_string(&die, (prog && prog->main_path) ? prog->main_path : "crips");
  dw_put_string(&die, ".");
  if (object) {
    dw_add_reloc(&c, 0, 11 + die.len, 0);
    buf_u64(&die, 0);
  } else {
    buf_u64(&die, base_addr);
  }
  buf_u64(&die, g_code.len);
  buf_u32(&die, 0); /* stmt_list */
  /* type DIEs */
  for (int id = 0; id < g_dw_ntypes; id++) {
    DwType *dt = &g_dw_types[id];
    Type *t = dt->t;
    dt->off = (int)die.len;
    if (t->kind == TY_UNIT || t->kind == TY_NEVER) {
      buf_uleb(&die, 9);
      dw_put_string(&die, dt->name);
    } else if (t->kind == TY_INT || t->kind == TY_U64 || t->kind == TY_BOOL ||
               t->kind == TY_FLOAT || t->kind == TY_CHAR) {
      buf_uleb(&die, 5);
      dw_put_string(&die, dt->name);
      uint8_t enc = 5;
      uint8_t size = 8;
      if (t->kind == TY_U64) enc = 7;
      else if (t->kind == TY_BOOL) { enc = 2; size = 1; }
      else if (t->kind == TY_FLOAT) enc = 4;
      else if (t->kind == TY_CHAR) { enc = 8; size = 4; }
      buf_putc(&die, (char)enc);
      buf_putc(&die, (char)size);
    } else if (t->kind == TY_RECORD || t->kind == TY_CHOICE) {
      buf_uleb(&die, 7);
      dw_put_string(&die, dt->name);
      buf_putc(&die, (char)(t->kind == TY_RECORD ? 8 * (t->nfields ? t->nfields : 1) : 8));
      if (t->kind == TY_RECORD) {
        for (int f = 0; f < t->nfields; f++) {
          buf_uleb(&die, 8);
          dw_put_string(&die, t->fields[f].name);
          dw_emit_typeref(&c, t->fields[f].type);
          buf_putc(&die, (char)(8 * f));
        }
      }
      buf_putc(&die, 0); /* end of structure children */
    } else {
      /* pointer-like types: emit typedef name -> pointer DIE */
      const char *nm = dt->name ? dt->name : "ref";
      size_t ptr_off = die.len + 1 + strlen(nm) + 1 + 4;
      buf_uleb(&die, 10);
      dw_put_string(&die, nm);
      size_t ref_off = die.len;
      buf_u32(&die, 0);
      dw_add_patch(&c, ref_off, -1, (uint32_t)(11 + ptr_off), 1);
      buf_uleb(&die, 6);
      dw_emit_typeref(&c, dw_pointer_target(t));
      buf_putc(&die, 8);
    }
  }
  /* function DIEs */
  for (int i = 0; i < g_ndbg_funcs; i++) {
    FuncInst *fn = g_dbg_funcs[i].fn;
    int label = g_dbg_funcs[i].label;
    if (!fn) continue;
    uint64_t start = (g_labels[label].kind == 0) ? (uint64_t)g_labels[label].off : 0;
    uint64_t end = g_code.len;
    for (int j = 0; j < g_ndbg_funcs; j++) {
      int l2 = g_dbg_funcs[j].label;
      if (g_labels[l2].kind != 0) continue;
      uint64_t o2 = (uint64_t)g_labels[l2].off;
      if (o2 > start && o2 < end) end = o2;
    }
    if (end < start) end = start;
    const char *nm = dw_sym_name_for_label(label);
    char fallback[512];
    if (!nm) {
      snprintf(fallback, sizeof(fallback), "%s.%s",
               fn->mod ? fn->mod->name : "?", fn->name ? fn->name : "fn");
      nm = fallback;
    }
    buf_uleb(&die, 2);
    dw_put_string(&die, nm);
    if (object) {
      dw_add_reloc(&c, 0, 11 + die.len, (size_t)start);
      buf_u64(&die, 0);
    } else {
      buf_u64(&die, base_addr + start);
    }
    buf_u64(&die, end - start);
    dw_emit_exprloc_rbp(&die);
    for (int p = 0; p < fn->nparams; p++) {
      Var *v = fn->param_vars ? fn->param_vars[p] : NULL;
      if (!v || !v->name || v->slot < 0) continue;
      buf_uleb(&die, 3);
      dw_put_string(&die, v->name);
      dw_emit_typeref(&c, v->type);
      dw_emit_exprloc_fbreg(&die, v->slot);
    }
    for (int j = 0; j < fn->nlocals; j++) {
      Var *v = fn->locals[j];
      if (!v || !v->name || v->slot < 0) continue;
      int is_param = 0;
      for (int p = 0; p < fn->nparams; p++)
        if (fn->param_vars && fn->param_vars[p] == v) { is_param = 1; break; }
      if (is_param) continue;
      buf_uleb(&die, 4);
      dw_put_string(&die, v->name);
      dw_emit_typeref(&c, v->type);
      dw_emit_exprloc_fbreg(&die, v->slot);
    }
    buf_putc(&die, 0); /* end of subprogram children */
  }
  buf_putc(&die, 0); /* end of CU children */
  for (int i = 0; i < c.npatches; i++) {
    uint32_t val;
    if (c.patches[i].has_raw) val = c.patches[i].raw;
    else if (c.patches[i].tid >= 0 && g_dw_types[c.patches[i].tid].off >= 0)
      val = (uint32_t)(11 + g_dw_types[c.patches[i].tid].off);
    else val = 0;
    put_le32((uint8_t *)die.data + c.patches[i].off, val);
  }
  /* line table */
  const char **files = NULL;
  int nfiles = 0;
  for (int i = 0; i < g_nline_recs; i++) {
    const char *f = g_line_recs[i].file;
    if (!f) continue;
    int found = 0;
    for (int j = 0; j < nfiles; j++) if (!strcmp(files[j], f)) { found = 1; break; }
    if (!found) {
      files = xrealloc(files, sizeof(char *) * (size_t)(nfiles + 1));
      files[nfiles++] = f;
    }
  }
  if (nfiles == 0) {
    files = xrealloc(files, sizeof(char *));
    files[0] = (prog && prog->main_path) ? prog->main_path : "crips";
    nfiles = 1;
  }
  Buf line_hdr = {0};
  buf_putc(&line_hdr, 1);
  buf_putc(&line_hdr, 1);
  buf_putc(&line_hdr, 1);
  buf_putc(&line_hdr, (char)251);
  buf_putc(&line_hdr, 14);
  buf_putc(&line_hdr, 13);
  static const uint8_t std_lens[12] = {0,1,1,1,1,0,0,0,1,0,0,1};
  buf_putn(&line_hdr, (const char *)std_lens, 12);
  buf_putc(&line_hdr, 0);
  for (int i = 0; i < nfiles; i++) {
    buf_puts(&line_hdr, files[i]);
    buf_putc(&line_hdr, 0);
    buf_uleb(&line_hdr, 0);
    buf_uleb(&line_hdr, 0);
    buf_uleb(&line_hdr, 0);
  }
  buf_putc(&line_hdr, 0);
  Buf line_prog = {0};
  uint64_t cur_line = 1;
  for (int i = 0; i < g_nline_recs; i++) {
    if (g_line_recs[i].off >= g_code.len) continue;
    buf_putc(&line_prog, 0);
    buf_uleb(&line_prog, 9);
    buf_putc(&line_prog, 2);
    size_t addr_at = line_prog.len;
    if (object) {
      dw_add_reloc(&c, 1, 10 + line_hdr.len + addr_at, g_line_recs[i].off);
      buf_u64(&line_prog, 0);
    } else {
      buf_u64(&line_prog, base_addr + g_line_recs[i].off);
    }
    int fidx = 1;
    for (int j = 0; j < nfiles; j++) {
      if (g_line_recs[i].file && !strcmp(files[j], g_line_recs[i].file)) {
        fidx = j + 1;
        break;
      }
    }
    buf_putc(&line_prog, 4);
    buf_uleb(&line_prog, (uint64_t)fidx);
    int64_t delta = (int64_t)g_line_recs[i].line - (int64_t)cur_line;
    if (delta) {
      buf_putc(&line_prog, 3);
      buf_sleb(&line_prog, delta);
      cur_line = (uint64_t)g_line_recs[i].line;
    }
    buf_putc(&line_prog, 1);
  }
  buf_putc(&line_prog, 0);
  buf_putc(&line_prog, 1);
  buf_putc(&line_prog, 1);
  Buf d_line = {0};
  buf_u32(&d_line, (uint32_t)(2 + 4 + line_hdr.len + line_prog.len));
  buf_u16(&d_line, 4);
  buf_u32(&d_line, (uint32_t)line_hdr.len);
  if (line_hdr.len) buf_putn(&d_line, line_hdr.data, line_hdr.len);
  if (line_prog.len) buf_putn(&d_line, line_prog.data, line_prog.len);

  Buf d_info = {0};
  buf_u32(&d_info, (uint32_t)(2 + 4 + 1 + die.len));
  buf_u16(&d_info, 4);
  buf_u32(&d_info, 0);
  buf_putc(&d_info, 8);
  if (die.len) buf_putn(&d_info, die.data, die.len);
  *out_abbrev = abbrev;
  *out_info = d_info;
  *out_line = d_line;
  *out_relocs = c.relocs;
  *out_nrelocs = c.nrelocs;
  free(c.patches);
  free(die.data);
  free(files);
  free(line_hdr.data);
  free(line_prog.data);
}

static void write_elf64(const char *out_path, Program *prog) {
  const uint64_t BASE = 0x400000;
  const size_t hdr_size = 64 + 56;
  size_t code_off = hdr_size;
  size_t data_off = code_off + g_code.len;
  data_off = (data_off + 7) & ~(size_t)7;
  size_t file_size = data_off + g_data.len;
  size_t bss_vaddr_base = (size_t)BASE + file_size;

  /* Resolve labels to virtual addresses. */
  uint64_t *lv = xcalloc((size_t)(g_nlabels ? g_nlabels : 1), sizeof(uint64_t));
  for (int i = 0; i < g_nlabels; i++) {
    if (g_labels[i].kind < 0) {
      const char *pn = "?";
      for (int j = 0; j < g_nprim_entries; j++)
        if (g_prim_entries[j].label == i) pn = g_prim_entries[j].name;
      die_fmt("internal: unbound label %d (prim=%s line=%d)", i, pn, g_label_lines[i]);
    }
    if (g_labels[i].kind == 0) lv[i] = BASE + code_off + g_labels[i].off;
    else if (g_labels[i].kind == 1) lv[i] = BASE + data_off + g_labels[i].off;
    else lv[i] = bss_vaddr_base + g_labels[i].off;
  }
  for (int i = 0; i < g_nfixups; i++) {
    Fixup *f = &g_fixups[i];
    uint64_t target = lv[f->label] + (uint64_t)f->addend;
    if (f->kind == 0) {
      memcpy(g_code.data + f->off, &target, 8);
    } else if (f->kind == 1) {
      int64_t next = (int64_t)(BASE + code_off + f->off + 4);
      int64_t rel = (int64_t)target - next;
      if (rel < INT32_MIN || rel > INT32_MAX) die_fmt("internal: relocation overflow");
      int32_t r32 = (int32_t)rel;
      memcpy(g_code.data + f->off, &r32, 4);
    } else {
      memcpy(g_data.data + f->off, &target, 8);
    }
  }
  size_t entry_addr = lv[RT.start_label];
  uint64_t shoff = 0;
  uint16_t shnum = 0, shstrndx = 0;
  Buf sec = {0};
  if (g_debug_symbols) {
    Buf strtab = {0};
    Buf symtab = {0};
    buf_putc(&strtab, 0);
    for (int i = 0; i < 24; i++) buf_putc(&symtab, 0);
    for (int i = 0; i < g_nsyms; i++) {
      int lbl = g_sym_labels[i];
      uint32_t noff = (uint32_t)strtab.len;
      buf_puts(&strtab, g_sym_names[i]);
      buf_putc(&strtab, 0);
      uint64_t val = lv[lbl];
      uint64_t size = 0;
      if (g_labels[lbl].kind == 0) {
        size_t off = g_labels[lbl].off;
        size_t next = g_code.len;
        for (int j = 0; j < i; j++) {
          int l2 = g_sym_labels[j];
          if (g_labels[l2].kind == 0 && g_labels[l2].off > off && g_labels[l2].off < next)
            next = g_labels[l2].off;
        }
        for (int j = i + 1; j < g_nsyms; j++) {
          int l2 = g_sym_labels[j];
          if (g_labels[l2].kind == 0 && g_labels[l2].off > off && g_labels[l2].off < next)
            next = g_labels[l2].off;
        }
        if (next < off) next = off;
        size = next - off;
      }
      uint8_t ent[24];
      memset(ent, 0, sizeof(ent));
      put_le32(ent + 0, noff);
      ent[4] = 0x12;
      put_le16(ent + 6, 1);
      put_le64(ent + 8, val);
      put_le64(ent + 16, size);
      buf_putn(&symtab, (char *)ent, 24);
    }
    uint32_t start_noff = (uint32_t)strtab.len;
    buf_puts(&strtab, "_start");
    buf_putc(&strtab, 0);
    uint8_t sent[24];
    memset(sent, 0, sizeof(sent));
    put_le32(sent + 0, start_noff);
    sent[4] = 0x12;
    put_le16(sent + 6, 1);
    put_le64(sent + 8, entry_addr);
    put_le64(sent + 16, 0);
    buf_putn(&symtab, (char *)sent, 24);
    Buf d_abbrev = {0}, d_info = {0}, d_line = {0};
    DbgReloc *ignored_relocs = NULL;
    int n_ignored_relocs = 0;
    build_dwarf(prog, 0, BASE + code_off, &d_abbrev, &d_info, &d_line,
                &ignored_relocs, &n_ignored_relocs);
    free(ignored_relocs);
    Buf shstr = {0};
    buf_putc(&shstr, 0);
    uint32_t name_text = (uint32_t)shstr.len;
    buf_puts(&shstr, ".text"); buf_putc(&shstr, 0);
    uint32_t name_strtab = (uint32_t)shstr.len;
    buf_puts(&shstr, ".strtab"); buf_putc(&shstr, 0);
    uint32_t name_symtab = (uint32_t)shstr.len;
    buf_puts(&shstr, ".symtab"); buf_putc(&shstr, 0);
    uint32_t name_dabbrev = (uint32_t)shstr.len;
    buf_puts(&shstr, ".debug_abbrev"); buf_putc(&shstr, 0);
    uint32_t name_dinfo = (uint32_t)shstr.len;
    buf_puts(&shstr, ".debug_info"); buf_putc(&shstr, 0);
    uint32_t name_dline = (uint32_t)shstr.len;
    buf_puts(&shstr, ".debug_line"); buf_putc(&shstr, 0);
    uint32_t name_shstr = (uint32_t)shstr.len;
    buf_puts(&shstr, ".shstrtab"); buf_putc(&shstr, 0);
    while ((file_size + sec.len) % 8) buf_putc(&sec, 0);
    size_t strtab_off = file_size + sec.len;
    buf_putn(&sec, strtab.data, strtab.len);
    while ((file_size + sec.len) % 8) buf_putc(&sec, 0);
    size_t symtab_off = file_size + sec.len;
    buf_putn(&sec, symtab.data, symtab.len);
    while ((file_size + sec.len) % 8) buf_putc(&sec, 0);
    size_t dabbrev_off = file_size + sec.len;
    buf_putn(&sec, d_abbrev.data, d_abbrev.len);
    while ((file_size + sec.len) % 8) buf_putc(&sec, 0);
    size_t dinfo_off = file_size + sec.len;
    buf_putn(&sec, d_info.data, d_info.len);
    while ((file_size + sec.len) % 8) buf_putc(&sec, 0);
    size_t dline_off = file_size + sec.len;
    buf_putn(&sec, d_line.data, d_line.len);
    while ((file_size + sec.len) % 8) buf_putc(&sec, 0);
    size_t shstr_off = file_size + sec.len;
    buf_putn(&sec, shstr.data, shstr.len);
    while ((file_size + sec.len) % 8) buf_putc(&sec, 0);
    shoff = file_size + sec.len;
    append_shdr(&sec, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0);
    append_shdr(&sec, name_text, 1, 6, BASE + code_off, code_off, g_code.len, 0, 0, 16, 0);
    append_shdr(&sec, name_strtab, 3, 0, 0, strtab_off, strtab.len, 0, 0, 1, 0);
    append_shdr(&sec, name_symtab, 2, 0, 0, symtab_off, symtab.len, 2, (uint32_t)(symtab.len / 24), 8, 24);
    append_shdr(&sec, name_dabbrev, 1, 0, 0, dabbrev_off, d_abbrev.len, 0, 0, 1, 0);
    append_shdr(&sec, name_dinfo, 1, 0, 0, dinfo_off, d_info.len, 0, 0, 1, 0);
    append_shdr(&sec, name_dline, 1, 0, 0, dline_off, d_line.len, 0, 0, 1, 0);
    append_shdr(&sec, name_shstr, 3, 0, 0, shstr_off, shstr.len, 0, 0, 1, 0);
    shnum = 8;
    shstrndx = 7;
    free(d_abbrev.data);
    free(d_info.data);
    free(d_line.data);
    free(strtab.data);
    free(symtab.data);
    free(shstr.data);
  }
  Buf out = {0};
  buf_grow(&out, file_size);
  for (size_t zi = 0; zi < file_size; zi++) out.data[zi] = 0;
  uint8_t *eh = (uint8_t *)out.data;
  eh[0] = 0x7f; eh[1] = 'E'; eh[2] = 'L'; eh[3] = 'F';
  eh[4] = 2; eh[5] = 1; eh[6] = 1; eh[7] = 0;
  eh[16] = 2; eh[17] = 0;        /* ET_EXEC */
  eh[18] = 62; eh[19] = 0;       /* EM_X86_64 */
  put_le32(eh + 20, 1);          /* version */
  put_le64(eh + 24, entry_addr); /* entry */
  put_le64(eh + 32, 64);         /* phoff */
  put_le64(eh + 40, shoff);      /* shoff */
  put_le32(eh + 48, 0);          /* flags */
  eh[52] = 64; eh[53] = 0;       /* ehsize */
  eh[54] = 56; eh[55] = 0;       /* phentsize */
  eh[56] = 1; eh[57] = 0;        /* phnum */
  put_le16(eh + 58, g_debug_symbols ? 64 : 0); /* shentsize */
  put_le16(eh + 60, shnum);      /* shnum */
  put_le16(eh + 62, shstrndx);   /* shstrndx */
  /* Program header */
  uint8_t *ph = eh + 64;
  put_le32(ph + 0, 1);           /* PT_LOAD */
  put_le32(ph + 4, 7);           /* PF_R|PF_W|PF_X */
  put_le64(ph + 8, 0);           /* offset */
  put_le64(ph + 16, BASE);       /* vaddr */
  put_le64(ph + 24, BASE);       /* paddr */
  put_le64(ph + 32, file_size);  /* filesz */
  put_le64(ph + 40, file_size + g_bss_size); /* memsz */
  put_le64(ph + 48, 0x1000);     /* align */
  memcpy(out.data + code_off, g_code.data, g_code.len);
  if (g_data.data && g_data.len) memcpy(out.data + data_off, g_data.data, g_data.len);
  FILE *f = fopen(out_path, "wb");
  if (!f) die_fmt("cannot write '%s': %s", out_path, strerror(errno));
  if (fwrite(out.data, 1, file_size, f) != file_size) {
    fclose(f);
    die_fmt("failed to write '%s'", out_path);
  }
  if (sec.data && sec.len) {
    if (fwrite(sec.data, 1, sec.len, f) != sec.len) {
      fclose(f);
      die_fmt("failed to write '%s'", out_path);
    }
  }
  fclose(f);
  chmod(out_path, 0755);
  free(sec.data);
  free(out.data);
  free(lv);
}

static uint32_t crips_elf_hash(const char *s) {
  uint32_t h = 0, g;
  for (const unsigned char *p = (const unsigned char *)s; *p; p++) {
    h = (h << 4) + *p;
    g = h & 0xf0000000u;
    if (g) h ^= g >> 24;
    h &= ~g;
  }
  return h;
}

static void write_elf64_shared(const char *out_path, Program *prog) {
  (void)prog;
  /* ELF header + 2 program headers end at 0xb0; Crips metadata lives at
     0x100 and code starts at 0x200.  Standard dynamic sections are emitted
     alongside the CRIPSMET record so system loaders (dlopen) and the Crips
     loader can both open the image. */
  const size_t code_off = 0x200;
  size_t data_off = (code_off + g_code.len + 7) & ~(size_t)7;
  int *sym_order = NULL;
  int nsyms = 0, nlocals = 0;
  for (int pass = 0; pass < 2; pass++) {
    for (int i = 0; i < g_nlabels; i++) {
      if (g_labels[i].kind < 0) continue;
      int is_global = label_get_name(i) != NULL;
      if ((pass == 0 && is_global) || (pass == 1 && !is_global)) continue;
      sym_order = xrealloc(sym_order, sizeof(int) * (size_t)(nsyms + 1));
      sym_order[nsyms++] = i;
      if (!is_global) nlocals++;
    }
  }
  Buf strtab = {0};
  buf_putc(&strtab, 0);
  uint32_t *name_off = xcalloc((size_t)(g_nlabels ? g_nlabels : 1), sizeof(uint32_t));
  for (int k = 0; k < nsyms; k++) {
    int i = sym_order[k];
    const char *nm = label_get_name(i);
    char tmp[64];
    if (!nm) {
      snprintf(tmp, sizeof(tmp), ".L%d", i);
      nm = tmp;
    }
    name_off[i] = (uint32_t)strtab.len;
    buf_puts(&strtab, nm);
    buf_putc(&strtab, 0);
  }
  /* Dynamic export table (global definitions only). */
  Buf dynstr = {0};
  buf_putc(&dynstr, 0);
  int *dyn_lbl = NULL;
  uint32_t *dyn_noff = NULL;
  int ndyn = 1; /* index 0 is the null symbol */
  for (int i = 0; i < g_nlabels; i++) {
    const char *nm = label_get_name(i);
    if (!nm || g_labels[i].kind < 0) continue;
    dyn_lbl = xrealloc(dyn_lbl, sizeof(int) * (size_t)ndyn);
    dyn_noff = xrealloc(dyn_noff, sizeof(uint32_t) * (size_t)ndyn);
    dyn_lbl[ndyn - 1] = i;
    dyn_noff[ndyn - 1] = (uint32_t)dynstr.len;
    buf_puts(&dynstr, nm);
    buf_putc(&dynstr, 0);
    ndyn++;
  }
  Buf shstr = {0};
  buf_putc(&shstr, 0);
  uint32_t n_text = (uint32_t)shstr.len; buf_puts(&shstr, ".text"); buf_putc(&shstr, 0);
  uint32_t n_data = (uint32_t)shstr.len; buf_puts(&shstr, ".data"); buf_putc(&shstr, 0);
  uint32_t n_bss = (uint32_t)shstr.len; buf_puts(&shstr, ".bss"); buf_putc(&shstr, 0);
  uint32_t n_rela = (uint32_t)shstr.len; buf_puts(&shstr, ".rela.dyn"); buf_putc(&shstr, 0);
  uint32_t n_symtab = (uint32_t)shstr.len; buf_puts(&shstr, ".symtab"); buf_putc(&shstr, 0);
  uint32_t n_strtab = (uint32_t)shstr.len; buf_puts(&shstr, ".strtab"); buf_putc(&shstr, 0);
  uint32_t n_dynsym = (uint32_t)shstr.len; buf_puts(&shstr, ".dynsym"); buf_putc(&shstr, 0);
  uint32_t n_dynstr = (uint32_t)shstr.len; buf_puts(&shstr, ".dynstr"); buf_putc(&shstr, 0);
  uint32_t n_hash = (uint32_t)shstr.len; buf_puts(&shstr, ".hash"); buf_putc(&shstr, 0);
  uint32_t n_dynamic = (uint32_t)shstr.len; buf_puts(&shstr, ".dynamic"); buf_putc(&shstr, 0);
  uint32_t n_shstr = (uint32_t)shstr.len; buf_puts(&shstr, ".shstrtab"); buf_putc(&shstr, 0);
  int nrel = 0;
  for (int i = 0; i < g_nfixups; i++) {
    if (g_fixups[i].kind == 0)
      die_fmt("internal: non-PIC absolute code relocation in shared library");
    if (g_fixups[i].kind == 2) nrel++;
  }
  size_t symtab_size = 24 * (size_t)(nsyms + 1);
  size_t dynsym_size = 24 * (size_t)ndyn;
  size_t rela_size = 24 * (size_t)nrel;
  const uint32_t nbucket = 64;
  size_t hash_size = 4 * (2 + nbucket + (size_t)ndyn);
  const size_t dyn_entries = 9;
  size_t dynamic_size = 16 * dyn_entries;
  size_t rela_off = (data_off + g_data.len + 7) & ~(size_t)7;
  size_t symtab_off = (rela_off + rela_size + 7) & ~(size_t)7;
  size_t strtab_off = (symtab_off + symtab_size + 7) & ~(size_t)7;
  size_t dynsym_off = (strtab_off + strtab.len + 7) & ~(size_t)7;
  size_t dynstr_off = (dynsym_off + dynsym_size + 7) & ~(size_t)7;
  size_t hash_off = (dynstr_off + dynstr.len + 7) & ~(size_t)7;
  size_t dynamic_off = (hash_off + hash_size + 7) & ~(size_t)7;
  size_t shstr_off = (dynamic_off + dynamic_size + 7) & ~(size_t)7;
  size_t shoff = (shstr_off + shstr.len + 7) & ~(size_t)7;
  size_t elf_size = shoff + 12 * 64;
  size_t bss_base = elf_size;
  size_t memsz = elf_size + g_bss_size;
  uint64_t *lv = xcalloc((size_t)(g_nlabels ? g_nlabels : 1), sizeof(uint64_t));
  for (int i = 0; i < g_nlabels; i++) {
    if (g_labels[i].kind == 0) lv[i] = code_off + g_labels[i].off;
    else if (g_labels[i].kind == 1) lv[i] = data_off + g_labels[i].off;
    else if (g_labels[i].kind == 2) lv[i] = bss_base + g_labels[i].off;
  }
  uint8_t *img = xcalloc(elf_size, 1);
  if (g_code.len) memcpy(img + code_off, g_code.data, g_code.len);
  if (g_data.len) memcpy(img + data_off, g_data.data, g_data.len);
  Buf rela = {0};
  for (int i = 0; i < g_nfixups; i++) {
    Fixup *f = &g_fixups[i];
    if (g_labels[f->label].kind < 0)
      die_fmt("internal: shared library has unresolved label %d", f->label);
    uint64_t target = lv[f->label] + (uint64_t)f->addend;
    if (f->kind == 1) {
      uint64_t next = code_off + f->off + 4;
      int64_t rel = (int64_t)target - (int64_t)next;
      if (rel < INT32_MIN || rel > INT32_MAX)
        die_fmt("internal: shared-library relocation overflow");
      uint8_t tmp[4];
      put_le32(tmp, (uint32_t)(int32_t)rel);
      memcpy(img + code_off + f->off, tmp, 4);
    } else if (f->kind == 2) {
      uint8_t tmp[8];
      put_le64(tmp, target);
      memcpy(img + data_off + f->off, tmp, 8);
      uint8_t ent[24];
      memset(ent, 0, sizeof(ent));
      put_le64(ent + 0, data_off + f->off);
      put_le64(ent + 8, 8); /* R_X86_64_RELATIVE */
      put_le64(ent + 16, target);
      buf_putn(&rela, (const char *)ent, 24);
    }
  }
  Buf symtab = {0};
  for (int i = 0; i < 24; i++) buf_putc(&symtab, 0);
  for (int k = 0; k < nsyms; k++) {
    int i = sym_order[k];
    uint8_t ent[24];
    memset(ent, 0, sizeof(ent));
    put_le32(ent + 0, name_off[i]);
    ent[4] = (uint8_t)((label_get_name(i) ? 1 : 0) << 4);
    put_le16(ent + 6, g_labels[i].kind == 0 ? 1 : (g_labels[i].kind == 1 ? 2 : 3));
    put_le64(ent + 8, lv[i]);
    put_le64(ent + 16, 0);
    buf_putn(&symtab, (const char *)ent, 24);
  }
  Buf dynsym = {0};
  for (int i = 0; i < 24; i++) buf_putc(&dynsym, 0);
  for (int k = 1; k < ndyn; k++) {
    int i = dyn_lbl[k - 1];
    uint8_t ent[24];
    memset(ent, 0, sizeof(ent));
    put_le32(ent + 0, dyn_noff[k - 1]);
    uint8_t stype = g_labels[i].kind == 0 ? 2 : 1; /* STT_FUNC / STT_OBJECT */
    ent[4] = (uint8_t)((1 << 4) | stype);
    put_le16(ent + 6, g_labels[i].kind == 0 ? 1 : (g_labels[i].kind == 1 ? 2 : 3));
    put_le64(ent + 8, lv[i]);
    put_le64(ent + 16, 0);
    buf_putn(&dynsym, (const char *)ent, 24);
  }
  Buf hash = {0};
  buf_u32(&hash, nbucket);
  buf_u32(&hash, (uint32_t)ndyn);
  uint32_t *buckets = xcalloc(nbucket, sizeof(uint32_t));
  uint32_t *chains = xcalloc((size_t)ndyn, sizeof(uint32_t));
  for (int k = 1; k < ndyn; k++) {
    const char *nm = label_get_name(dyn_lbl[k - 1]);
    uint32_t b = crips_elf_hash(nm) % nbucket;
    chains[k] = buckets[b];
    buckets[b] = (uint32_t)k;
  }
  for (uint32_t i = 0; i < nbucket; i++) buf_u32(&hash, buckets[i]);
  for (int i = 0; i < ndyn; i++) buf_u32(&hash, chains[i]);
  free(buckets);
  free(chains);
  Buf dynamic = {0};
  struct { uint64_t tag, val; } dyn_ents[9] = {
    {4, hash_off},          /* DT_HASH */
    {5, dynstr_off},        /* DT_STRTAB */
    {6, dynsym_off},        /* DT_SYMTAB */
    {7, rela_off},          /* DT_RELA */
    {8, rela.len},          /* DT_RELASZ */
    {9, 24},                /* DT_RELAENT */
    {10, dynstr.len},       /* DT_STRSZ */
    {11, 24},               /* DT_SYMENT */
    {0, 0},                 /* DT_NULL */
  };
  for (size_t i = 0; i < dyn_entries; i++) {
    buf_u64(&dynamic, dyn_ents[i].tag);
    buf_u64(&dynamic, dyn_ents[i].val);
  }
  uint8_t meta[64];
  memset(meta, 0, sizeof(meta));
  memcpy(meta, "CRIPSMET", 8);
  put_le64(meta + 8, elf_size);
  put_le64(meta + 16, memsz);
  put_le64(meta + 24, rela_off);
  put_le64(meta + 32, (uint64_t)nrel);
  put_le64(meta + 40, symtab_off);
  put_le64(meta + 48, (uint64_t)(nsyms + 1));
  put_le64(meta + 56, strtab_off);
  memcpy(img + 0x100, meta, 64);
  if (rela.len) memcpy(img + rela_off, rela.data, rela.len);
  if (symtab.len) memcpy(img + symtab_off, symtab.data, symtab.len);
  if (strtab.len) memcpy(img + strtab_off, strtab.data, strtab.len);
  if (dynsym.len) memcpy(img + dynsym_off, dynsym.data, dynsym.len);
  if (dynstr.len) memcpy(img + dynstr_off, dynstr.data, dynstr.len);
  if (hash.len) memcpy(img + hash_off, hash.data, hash.len);
  if (dynamic.len) memcpy(img + dynamic_off, dynamic.data, dynamic.len);
  if (shstr.len) memcpy(img + shstr_off, shstr.data, shstr.len);
  Buf shdrs = {0};
  append_shdr(&shdrs, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0);
  append_shdr(&shdrs, n_text, 1, 6, code_off, code_off, g_code.len, 0, 0, 16, 0);
  append_shdr(&shdrs, n_data, 1, 3, data_off, data_off, g_data.len, 0, 0, 16, 0);
  append_shdr(&shdrs, n_bss, 8, 3, bss_base, data_off + g_data.len, g_bss_size, 0, 0, 16, 0);
  append_shdr(&shdrs, n_rela, 4, 2, rela_off, rela_off, rela.len, 7, 0, 8, 24);
  append_shdr(&shdrs, n_symtab, 2, 0, 0, symtab_off, symtab.len, 6, (uint32_t)(1 + nlocals), 8, 24);
  append_shdr(&shdrs, n_strtab, 3, 0, 0, strtab_off, strtab.len, 0, 0, 1, 0);
  append_shdr(&shdrs, n_dynsym, 11, 2, dynsym_off, dynsym_off, dynsym.len, 8, 1, 8, 24);
  append_shdr(&shdrs, n_dynstr, 3, 2, dynstr_off, dynstr_off, dynstr.len, 0, 0, 1, 0);
  append_shdr(&shdrs, n_hash, 5, 2, hash_off, hash_off, hash.len, 7, 0, 4, 4);
  append_shdr(&shdrs, n_dynamic, 6, 3, dynamic_off, dynamic_off, dynamic.len, 8, 0, 8, 16);
  append_shdr(&shdrs, n_shstr, 3, 0, 0, shstr_off, shstr.len, 0, 0, 1, 0);
  if (shdrs.len) memcpy(img + shoff, shdrs.data, shdrs.len);
  img[0] = 0x7f; img[1] = 'E'; img[2] = 'L'; img[3] = 'F';
  img[4] = 2; img[5] = 1; img[6] = 1; img[7] = 0;
  put_le16(img + 16, 3); /* ET_DYN */
  put_le16(img + 18, 62);
  put_le32(img + 20, 1);
  put_le64(img + 24, 0);
  put_le64(img + 32, 64);
  put_le64(img + 40, shoff);
  put_le32(img + 48, 0);
  put_le16(img + 52, 64);
  put_le16(img + 54, 56);
  put_le16(img + 56, 3);
  put_le16(img + 58, 64);
  put_le16(img + 60, 12);
  put_le16(img + 62, 11);
  uint8_t *ph = img + 64;
  put_le32(ph + 0, 1); /* PT_LOAD */
  put_le32(ph + 4, 7);
  put_le64(ph + 8, 0);
  put_le64(ph + 16, 0);
  put_le64(ph + 24, 0);
  put_le64(ph + 32, elf_size);
  put_le64(ph + 40, memsz);
  put_le64(ph + 48, 0x1000);
  uint8_t *ph2 = img + 64 + 56;
  put_le32(ph2 + 0, 2); /* PT_DYNAMIC */
  put_le32(ph2 + 4, 6);
  put_le64(ph2 + 8, dynamic_off);
  put_le64(ph2 + 16, dynamic_off);
  put_le64(ph2 + 24, dynamic_off);
  put_le64(ph2 + 32, dynamic.len);
  put_le64(ph2 + 40, dynamic.len);
  put_le64(ph2 + 48, 8);
  uint8_t *ph3 = img + 64 + 112;
  put_le32(ph3 + 0, 0x6474e551); /* PT_GNU_STACK */
  put_le32(ph3 + 4, 6);          /* PF_R|PF_W (non-executable stack) */
  put_le64(ph3 + 8, 0);
  put_le64(ph3 + 16, 0);
  put_le64(ph3 + 24, 0);
  put_le64(ph3 + 32, 0);
  put_le64(ph3 + 40, 0);
  put_le64(ph3 + 48, 16);
  FILE *f = fopen(out_path, "wb");
  if (!f) die_fmt("cannot write '%s': %s", out_path, strerror(errno));
  if (fwrite(img, 1, elf_size, f) != elf_size) {
    fclose(f);
    die_fmt("failed to write '%s'", out_path);
  }
  fclose(f);
  free(sym_order);
  free(name_off);
  free(lv);
  free(img);
  free(dyn_lbl);
  free(dyn_noff);
  free(strtab.data);
  free(shstr.data);
  free(rela.data);
  free(symtab.data);
  free(dynsym.data);
  free(dynstr.data);
  free(hash.data);
  free(dynamic.data);
  free(shdrs.data);
}

/* ------------------------------------------------------------------ */
/* ELF64 relocatable object writer and Crips object linker             */
/* ------------------------------------------------------------------ */

static uint16_t get_le16(const uint8_t *p) { uint16_t v; memcpy(&v, p, 2); return v; }
static uint32_t get_le32(const uint8_t *p) { uint32_t v; memcpy(&v, p, 4); return v; }
static uint64_t get_le64(const uint8_t *p) { uint64_t v; memcpy(&v, p, 8); return v; }

static void write_elf64_object(const char *out_path, Program *prog) {
  (void)prog;
  unsigned char *needed = xcalloc((size_t)(g_nlabels ? g_nlabels : 1), 1);
  for (int i = 0; i < g_nfixups; i++) {
    int l = g_fixups[i].label;
    if (l < 0 || l >= g_nlabels) die_fmt("internal: invalid fixup label %d", l);
    needed[l] = 1;
  }
  for (int i = 0; i < g_nlabels; i++)
    if (g_labels[i].kind >= 0 || label_get_name(i)) needed[i] = 1;
  uint32_t *label_sym = xcalloc((size_t)(g_nlabels ? g_nlabels : 1), sizeof(uint32_t));
  for (int i = 0; i < g_nlabels; i++) label_sym[i] = 0xffffffffu;
  Buf strtab = {0};
  buf_putc(&strtab, 0);
  Buf symtab = {0};
  for (int i = 0; i < 24; i++) buf_putc(&symtab, 0);
  uint32_t next_sym = 1;
  int nlocals = 0;
  uint32_t text_sec_sym = 0;
  if (g_debug_symbols) {
    uint8_t sent[24];
    memset(sent, 0, sizeof(sent));
    sent[4] = 3; /* STB_LOCAL | STT_SECTION */
    put_le16(sent + 6, 1);
    buf_putn(&symtab, (char *)sent, 24);
    text_sec_sym = next_sym++;
    nlocals++;
  }
  for (int pass = 0; pass < 2; pass++) {
    for (int i = 0; i < g_nlabels; i++) {
      if (!needed[i]) continue;
      const char *given = label_get_name(i);
      int is_def = g_labels[i].kind >= 0;
      int is_global = given ? 1 : !is_def;
      if (pass == 0 && is_global) continue;
      if (pass == 1 && !is_global) continue;
      char local_name[64];
      const char *nm = given;
      if (!nm) {
        if (i == RT.start_label) nm = "_start";
        else {
          snprintf(local_name, sizeof(local_name), ".L%d", i);
          nm = local_name;
        }
      }
      if (!is_def && !given) {
        const char *pn = "?";
        for (int j = 0; j < g_nprim_entries; j++)
          if (g_prim_entries[j].label == i) pn = g_prim_entries[j].name;
        die_fmt("internal: undefined unnamed label %d (prim=%s line=%d)",
                i, pn, g_label_lines[i]);
      }
      uint32_t noff = (uint32_t)strtab.len;
      buf_puts(&strtab, nm);
      buf_putc(&strtab, 0);
      uint8_t ent[24];
      memset(ent, 0, sizeof(ent));
      put_le32(ent + 0, noff);
      int bind = is_global ? (given && strchr(given, '#') ? 2 : 1) : 0;
      ent[4] = (uint8_t)(bind << 4); /* STB_LOCAL/STB_GLOBAL/STB_WEAK; generic insts are weak */
      uint16_t shndx = 0;
      uint64_t val = 0;
      if (is_def) {
        shndx = g_labels[i].kind == 0 ? 1 : (g_labels[i].kind == 1 ? 2 : 3);
        val = (uint64_t)g_labels[i].off;
      }
      put_le16(ent + 6, shndx);
      put_le64(ent + 8, val);
      put_le64(ent + 16, 0);
      buf_putn(&symtab, (char *)ent, 24);
      label_sym[i] = next_sym++;
      if (!is_global) nlocals++;
    }
  }
  Buf rela_text = {0}, rela_data = {0};
  for (int i = 0; i < g_nfixups; i++) {
    Fixup *f = &g_fixups[i];
    uint32_t sym = label_sym[f->label];
    if (sym == 0xffffffffu) die_fmt("internal: relocation label has no symbol");
    uint8_t ent[24];
    memset(ent, 0, sizeof(ent));
    put_le64(ent + 0, (uint64_t)f->off);
    uint32_t rtype = f->kind == 1 ? 2u : 1u; /* R_X86_64_PC32 / R_X86_64_64 */
    put_le64(ent + 8, ((uint64_t)sym << 32) | rtype);
    int64_t addend = f->kind == 1 ? (int64_t)f->addend - 4 : (int64_t)f->addend;
    put_le64(ent + 16, (uint64_t)addend);
    if (f->kind == 2) buf_putn(&rela_data, (char *)ent, 24);
    else buf_putn(&rela_text, (char *)ent, 24);
  }
  Buf d_abbrev = {0}, d_info = {0}, d_line = {0};
  DbgReloc *dbg_relocs = NULL;
  int ndbg_relocs = 0;
  if (g_debug_symbols)
    build_dwarf(prog, 1, 0, &d_abbrev, &d_info, &d_line, &dbg_relocs, &ndbg_relocs);
  Buf rela_dinfo = {0}, rela_dline = {0};
  for (int i = 0; i < ndbg_relocs; i++) {
    uint8_t ent[24];
    memset(ent, 0, sizeof(ent));
    put_le64(ent + 0, (uint64_t)dbg_relocs[i].off);
    put_le64(ent + 8, ((uint64_t)text_sec_sym << 32) | 1u); /* R_X86_64_64 */
    put_le64(ent + 16, (uint64_t)dbg_relocs[i].addend);
    if (dbg_relocs[i].section == 1) buf_putn(&rela_dline, (char *)ent, 24);
    else buf_putn(&rela_dinfo, (char *)ent, 24);
  }
  Buf shstr = {0};
  buf_putc(&shstr, 0);
  uint32_t n_text = (uint32_t)shstr.len; buf_puts(&shstr, ".text"); buf_putc(&shstr, 0);
  uint32_t n_data = (uint32_t)shstr.len; buf_puts(&shstr, ".data"); buf_putc(&shstr, 0);
  uint32_t n_bss = (uint32_t)shstr.len; buf_puts(&shstr, ".bss"); buf_putc(&shstr, 0);
  uint32_t n_rela_text = (uint32_t)shstr.len; buf_puts(&shstr, ".rela.text"); buf_putc(&shstr, 0);
  uint32_t n_rela_data = (uint32_t)shstr.len; buf_puts(&shstr, ".rela.data"); buf_putc(&shstr, 0);
  uint32_t n_symtab = (uint32_t)shstr.len; buf_puts(&shstr, ".symtab"); buf_putc(&shstr, 0);
  uint32_t n_strtab = (uint32_t)shstr.len; buf_puts(&shstr, ".strtab"); buf_putc(&shstr, 0);
  uint32_t n_shstr = (uint32_t)shstr.len; buf_puts(&shstr, ".shstrtab"); buf_putc(&shstr, 0);
  uint32_t n_dabbrev = 0, n_dinfo = 0, n_dline = 0, n_rdinfo = 0, n_rdline = 0;
  if (g_debug_symbols) {
    n_dabbrev = (uint32_t)shstr.len; buf_puts(&shstr, ".debug_abbrev"); buf_putc(&shstr, 0);
    n_dinfo = (uint32_t)shstr.len; buf_puts(&shstr, ".debug_info"); buf_putc(&shstr, 0);
    n_dline = (uint32_t)shstr.len; buf_puts(&shstr, ".debug_line"); buf_putc(&shstr, 0);
    n_rdinfo = (uint32_t)shstr.len; buf_puts(&shstr, ".rela.debug_info"); buf_putc(&shstr, 0);
    n_rdline = (uint32_t)shstr.len; buf_puts(&shstr, ".rela.debug_line"); buf_putc(&shstr, 0);
  }

  Buf out = {0};
  for (int i = 0; i < 64; i++) buf_putc(&out, 0);
  while (out.len % 8) buf_putc(&out, 0);
  size_t text_off = out.len;
  if (g_code.data && g_code.len) buf_putn(&out, g_code.data, g_code.len);
  while (out.len % 8) buf_putc(&out, 0);
  size_t data_off = out.len;
  if (g_data.data && g_data.len) buf_putn(&out, g_data.data, g_data.len);
  while (out.len % 8) buf_putc(&out, 0);
  size_t rela_text_off = out.len;
  if (rela_text.data) buf_putn(&out, rela_text.data, rela_text.len);
  while (out.len % 8) buf_putc(&out, 0);
  size_t rela_data_off = out.len;
  if (rela_data.data) buf_putn(&out, rela_data.data, rela_data.len);
  while (out.len % 8) buf_putc(&out, 0);
  size_t symtab_off = out.len;
  buf_putn(&out, symtab.data, symtab.len);
  while (out.len % 8) buf_putc(&out, 0);
  size_t strtab_off = out.len;
  buf_putn(&out, strtab.data, strtab.len);
  while (out.len % 8) buf_putc(&out, 0);
  size_t shstr_off = out.len;
  buf_putn(&out, shstr.data, shstr.len);
  while (out.len % 8) buf_putc(&out, 0);
  size_t dabbrev_off = 0, dinfo_off = 0, dline_off = 0, rdinfo_off = 0, rdline_off = 0;
  if (g_debug_symbols) {
    dabbrev_off = out.len; if (d_abbrev.len) buf_putn(&out, d_abbrev.data, d_abbrev.len);
    while (out.len % 8) buf_putc(&out, 0);
    dinfo_off = out.len; if (d_info.len) buf_putn(&out, d_info.data, d_info.len);
    while (out.len % 8) buf_putc(&out, 0);
    dline_off = out.len; if (d_line.len) buf_putn(&out, d_line.data, d_line.len);
    while (out.len % 8) buf_putc(&out, 0);
    rdinfo_off = out.len; if (rela_dinfo.len) buf_putn(&out, rela_dinfo.data, rela_dinfo.len);
    while (out.len % 8) buf_putc(&out, 0);
    rdline_off = out.len; if (rela_dline.len) buf_putn(&out, rela_dline.data, rela_dline.len);
    while (out.len % 8) buf_putc(&out, 0);
  }
  size_t shoff = out.len;
  append_shdr(&out, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0);
  append_shdr(&out, n_text, 1, 6, 0, text_off, g_code.len, 0, 0, 16, 0);
  append_shdr(&out, n_data, 1, 3, 0, data_off, g_data.len, 0, 0, 16, 0);
  append_shdr(&out, n_bss, 8, 3, 0, data_off + g_data.len, g_bss_size, 0, 0, 16, 0);
  append_shdr(&out, n_rela_text, 4, 0, 0, rela_text_off, rela_text.len, 6, 1, 8, 24);
  append_shdr(&out, n_rela_data, 4, 0, 0, rela_data_off, rela_data.len, 6, 2, 8, 24);
  append_shdr(&out, n_symtab, 2, 0, 0, symtab_off, symtab.len, 7, (uint32_t)(1 + nlocals), 8, 24);
  append_shdr(&out, n_strtab, 3, 0, 0, strtab_off, strtab.len, 0, 0, 1, 0);
  append_shdr(&out, n_shstr, 3, 0, 0, shstr_off, shstr.len, 0, 0, 1, 0);
  if (g_debug_symbols) {
    append_shdr(&out, n_dabbrev, 1, 0, 0, dabbrev_off, d_abbrev.len, 0, 0, 1, 0);
    append_shdr(&out, n_dinfo, 1, 0, 0, dinfo_off, d_info.len, 0, 0, 1, 0);
    append_shdr(&out, n_dline, 1, 0, 0, dline_off, d_line.len, 0, 0, 1, 0);
    append_shdr(&out, n_rdinfo, 4, 0, 0, rdinfo_off, rela_dinfo.len, 6, 10, 8, 24);
    append_shdr(&out, n_rdline, 4, 0, 0, rdline_off, rela_dline.len, 6, 11, 8, 24);
  }
  uint8_t *eh = (uint8_t *)out.data;
  eh[0] = 0x7f; eh[1] = 'E'; eh[2] = 'L'; eh[3] = 'F';
  eh[4] = 2; eh[5] = 1; eh[6] = 1; eh[7] = 0;
  eh[16] = 1; eh[17] = 0; /* ET_REL */
  eh[18] = 62; eh[19] = 0;
  put_le32(eh + 20, 1);
  put_le64(eh + 24, 0);
  put_le64(eh + 32, 0);
  put_le64(eh + 40, shoff);
  put_le32(eh + 48, 0);
  put_le16(eh + 52, 64);
  put_le16(eh + 54, 0);
  put_le16(eh + 56, 0);
  put_le16(eh + 58, 64);
  put_le16(eh + 60, (uint16_t)(g_debug_symbols ? 14 : 9));
  put_le16(eh + 62, 8);
  FILE *f = fopen(out_path, "wb");
  if (!f) die_fmt("cannot write '%s': %s", out_path, strerror(errno));
  if (fwrite(out.data, 1, out.len, f) != out.len) {
    fclose(f);
    die_fmt("failed to write '%s'", out_path);
  }
  fclose(f);
  free(needed);
  free(label_sym);
  free(out.data);
  free(strtab.data);
  free(symtab.data);
  free(rela_text.data);
  free(rela_data.data);
  free(shstr.data);
  free(d_abbrev.data);
  free(d_info.data);
  free(d_line.data);
  free(rela_dinfo.data);
  free(rela_dline.data);
  free(dbg_relocs);
}

typedef struct LinkSec {
  uint32_t name_off;
  uint32_t type;
  uint64_t flags, addr, off, size;
  uint32_t link, info;
  uint64_t align, entsize;
} LinkSec;

typedef struct LinkObject {
  const char *path;
  uint8_t *buf;
  size_t len;
  LinkSec *secs;
  int nsecs;
  int shstrndx;
  int text_i, data_i, bss_i, symtab_i, strtab_i, rela_text_i, rela_data_i;
  int dbg_abbrev_i, dbg_info_i, dbg_line_i, rela_dinfo_i, rela_dline_i;
  uint64_t text_off, data_off, bss_off;
  uint64_t dbg_abbrev_off, dbg_info_off, dbg_line_off;
} LinkObject;

static void link_object_free(LinkObject *o) {
  free(o->secs);
  free(o->buf);
}

static const char *link_sec_name(const LinkObject *o, uint32_t name_off) {
  if (o->shstrndx < 0 || o->shstrndx >= o->nsecs) return "";
  LinkSec *sh = &o->secs[o->shstrndx];
  if ((uint64_t)name_off >= sh->size) return "";
  return (const char *)(o->buf + sh->off + name_off);
}

static uint64_t link_symbol_va(const LinkObject *o, uint32_t sym_idx,
                               uint64_t text_va, uint64_t data_va, uint64_t bss_va) {
  LinkSec *symtab = &o->secs[o->symtab_i];
  if ((uint64_t)sym_idx * 24 + 24 > symtab->size)
    die_fmt("link: symbol index %u out of range in '%s'", sym_idx, o->path);
  const uint8_t *ent = o->buf + symtab->off + (size_t)sym_idx * 24;
  uint16_t shndx = get_le16(ent + 6);
  uint64_t value = get_le64(ent + 8);
  if (shndx == 0) {
    LinkSec *strtab = &o->secs[o->strtab_i];
    uint32_t noff = get_le32(ent + 0);
    const char *name = (noff < strtab->size) ? (const char *)(o->buf + strtab->off + noff) : "?";
    die_fmt("link: undefined symbol '%s' in '%s'", name, o->path);
  }
  if (shndx == 0xfff1) return value; /* SHN_ABS */
  if ((int)shndx == o->text_i) return text_va + o->text_off + value;
  if ((int)shndx == o->data_i) return data_va + o->data_off + value;
  if ((int)shndx == o->bss_i) return bss_va + o->bss_off + value;
  die_fmt("link: symbol in unsupported section %u in '%s'", shndx, o->path);
  return 0;
}

static void link_apply_rela(const LinkObject *o, int rela_i, int target_i,
                            uint8_t *target_buf, uint64_t target_va,
                            bool is_text, uint64_t text_va, uint64_t data_va, uint64_t bss_va) {
  if (rela_i < 0) return;
  LinkSec *rela = &o->secs[rela_i];
  LinkSec *target = &o->secs[target_i];
  if ((int)rela->link != o->symtab_i)
    die_fmt("link: relocation section link mismatch in '%s'", o->path);
  size_t count = (size_t)(rela->size / 24);
  if ((size_t)(rela->size % 24) != 0)
    die_fmt("link: malformed relocation section in '%s'", o->path);
  uint64_t obj_off = is_text ? o->text_off : o->data_off;
  for (size_t i = 0; i < count; i++) {
    const uint8_t *ent = o->buf + rela->off + i * 24;
    uint64_t r_off = get_le64(ent + 0);
    uint64_t r_info = get_le64(ent + 8);
    int64_t addend = (int64_t)get_le64(ent + 16);
    uint32_t sym_idx = (uint32_t)(r_info >> 32);
    uint32_t rtype = (uint32_t)r_info;
    if (r_off > target->size || (uint64_t)target->size - r_off < 4)
      die_fmt("link: relocation offset out of range in '%s'", o->path);
    uint64_t S = link_symbol_va(o, sym_idx, text_va, data_va, bss_va);
    size_t at = (size_t)(obj_off + r_off);
    uint64_t P = target_va + obj_off + r_off;
    if (rtype == 1) {
      if (r_off + 8 > target->size)
        die_fmt("link: 64-bit relocation past section end in '%s'", o->path);
      uint64_t val = (uint64_t)((int64_t)S + addend);
      uint8_t tmp[8];
      put_le64(tmp, val);
      memcpy(target_buf + at, tmp, 8);
    } else if (rtype == 2) {
      int64_t rel = (int64_t)S + addend - (int64_t)P;
      if (rel < INT32_MIN || rel > INT32_MAX)
        die_fmt("link: PC32 relocation overflow in '%s'", o->path);
      uint8_t tmp[4];
      put_le32(tmp, (uint32_t)(int32_t)rel);
      memcpy(target_buf + at, tmp, 4);
    } else {
      die_fmt("link: unsupported relocation type %u in '%s'", rtype, o->path);
    }
  }
}

static void link_objects_legacy(const char **paths, int npaths, const char *out_path) {
  if (npaths <= 0) die_fmt("link expects at least one object file");
  LinkObject *objs = xcalloc((size_t)npaths, sizeof(LinkObject));
  uint64_t total_text = 0, total_data = 0, total_bss = 0;
  for (int oi = 0; oi < npaths; oi++) {
    LinkObject *o = &objs[oi];
    o->path = paths[oi];
    struct stat st;
    if (stat(paths[oi], &st) != 0 || !S_ISREG(st.st_mode))
      die_fmt("link: cannot read '%s'", paths[oi]);
    o->len = (size_t)st.st_size;
    char *raw = read_whole_file(paths[oi]);
    if (!raw) die_fmt("link: cannot read '%s'", paths[oi]);
    o->buf = (uint8_t *)raw;
    if (o->len < 64 || memcmp(o->buf, "\x7f""ELF", 4) != 0 ||
        o->buf[4] != 2 || get_le16(o->buf + 16) != 1 ||
        get_le16(o->buf + 18) != 62)
      die_fmt("link: '%s' is not a Crips ELF64 relocatable object", paths[oi]);
    uint64_t shoff = get_le64(o->buf + 40);
    uint16_t shentsize = get_le16(o->buf + 58);
    uint16_t shnum = get_le16(o->buf + 60);
    uint16_t shstrndx = get_le16(o->buf + 62);
    if (shentsize != 64 || shnum == 0 || shstrndx >= shnum ||
        shoff + (uint64_t)shnum * 64 > o->len)
      die_fmt("link: malformed section table in '%s'", paths[oi]);
    o->nsecs = shnum;
    o->shstrndx = shstrndx;
    o->secs = xcalloc(shnum, sizeof(LinkSec));
    for (int i = 0; i < shnum; i++) {
      const uint8_t *p = o->buf + shoff + (size_t)i * 64;
      LinkSec *s = &o->secs[i];
      s->name_off = get_le32(p + 0);
      s->type = get_le32(p + 4);
      s->flags = get_le64(p + 8);
      s->addr = get_le64(p + 16);
      s->off = get_le64(p + 24);
      s->size = get_le64(p + 32);
      s->link = get_le32(p + 40);
      s->info = get_le32(p + 44);
      s->align = get_le64(p + 48);
      s->entsize = get_le64(p + 56);
    }
    o->text_i = o->data_i = o->bss_i = o->symtab_i = o->strtab_i = -1;
    o->rela_text_i = o->rela_data_i = -1;
    for (int i = 0; i < shnum; i++) {
      const char *nm = link_sec_name(o, o->secs[i].name_off);
      if (!strcmp(nm, ".text")) o->text_i = i;
      else if (!strcmp(nm, ".data")) o->data_i = i;
      else if (!strcmp(nm, ".bss")) o->bss_i = i;
      else if (!strcmp(nm, ".symtab")) o->symtab_i = i;
      else if (!strcmp(nm, ".strtab")) o->strtab_i = i;
      else if (!strcmp(nm, ".rela.text")) o->rela_text_i = i;
      else if (!strcmp(nm, ".rela.data")) o->rela_data_i = i;
    }
    if (o->text_i < 0 || o->symtab_i < 0 || o->strtab_i < 0)
      die_fmt("link: object '%s' is missing required sections", paths[oi]);
    if (o->secs[o->text_i].off + o->secs[o->text_i].size > o->len ||
        (o->data_i >= 0 && o->secs[o->data_i].off + o->secs[o->data_i].size > o->len))
      die_fmt("link: broken section bounds in '%s'", paths[oi]);
    o->text_off = total_text;
    total_text += o->secs[o->text_i].size;
    if (o->data_i >= 0) {
      o->data_off = total_data;
      total_data += o->secs[o->data_i].size;
    }
    if (o->bss_i >= 0) {
      o->bss_off = total_bss;
      total_bss += o->secs[o->bss_i].size;
    }
  }
  uint8_t *text = xcalloc((size_t)(total_text ? total_text : 1), 1);
  uint8_t *data = xcalloc((size_t)(total_data ? total_data : 1), 1);
  for (int oi = 0; oi < npaths; oi++) {
    LinkObject *o = &objs[oi];
    LinkSec *ts = &o->secs[o->text_i];
    if (ts->size) memcpy(text + o->text_off, o->buf + ts->off, (size_t)ts->size);
    if (o->data_i >= 0) {
      LinkSec *ds = &o->secs[o->data_i];
      if (ds->size) memcpy(data + o->data_off, o->buf + ds->off, (size_t)ds->size);
    }
  }
  const uint64_t BASE = 0x400000;
  size_t hdr_size = 64 + 56;
  size_t code_off = hdr_size;
  size_t data_off = (code_off + total_text + 7) & ~(size_t)7;
  size_t file_size = data_off + total_data;
  uint64_t text_va = BASE + code_off;
  uint64_t data_va = BASE + data_off;
  uint64_t bss_va = BASE + file_size;
  for (int oi = 0; oi < npaths; oi++) {
    LinkObject *o = &objs[oi];
    link_apply_rela(o, o->rela_text_i, o->text_i, text, text_va, true,
                    text_va, data_va, bss_va);
    if (o->rela_data_i >= 0 && o->data_i >= 0)
      link_apply_rela(o, o->rela_data_i, o->data_i, data, data_va, false,
                      text_va, data_va, bss_va);
  }
  uint64_t entry = 0;
  int found_entry = 0;
  for (int oi = 0; oi < npaths && !found_entry; oi++) {
    LinkObject *o = &objs[oi];
    LinkSec *symtab = &o->secs[o->symtab_i];
    LinkSec *strtab = &o->secs[o->strtab_i];
    size_t nsyms = (size_t)(symtab->size / 24);
    for (size_t i = 0; i < nsyms; i++) {
      const uint8_t *ent = o->buf + symtab->off + i * 24;
      uint32_t noff = get_le32(ent + 0);
      if (noff >= strtab->size) continue;
      const char *nm = (const char *)(o->buf + strtab->off + noff);
      if (!strcmp(nm, "_start")) {
        entry = link_symbol_va(o, (uint32_t)i, text_va, data_va, bss_va);
        found_entry = 1;
        break;
      }
    }
  }
  if (!found_entry) die_fmt("link: no _start symbol found in object files");
  Buf out = {0};
  buf_grow(&out, file_size);
  for (size_t i = 0; i < file_size; i++) out.data[i] = 0;
  uint8_t *eh = (uint8_t *)out.data;
  eh[0] = 0x7f; eh[1] = 'E'; eh[2] = 'L'; eh[3] = 'F';
  eh[4] = 2; eh[5] = 1; eh[6] = 1; eh[7] = 0;
  put_le16(eh + 16, 2);
  put_le16(eh + 18, 62);
  put_le32(eh + 20, 1);
  put_le64(eh + 24, entry);
  put_le64(eh + 32, 64);
  put_le64(eh + 40, 0);
  put_le32(eh + 48, 0);
  put_le16(eh + 52, 64);
  put_le16(eh + 54, 56);
  put_le16(eh + 56, 1);
  put_le16(eh + 58, 0);
  put_le16(eh + 60, 0);
  put_le16(eh + 62, 0);
  uint8_t *ph = eh + 64;
  put_le32(ph + 0, 1);
  put_le32(ph + 4, 7);
  put_le64(ph + 8, 0);
  put_le64(ph + 16, BASE);
  put_le64(ph + 24, BASE);
  put_le64(ph + 32, file_size);
  put_le64(ph + 40, file_size + total_bss);
  put_le64(ph + 48, 0x1000);
  if (total_text) memcpy(out.data + code_off, text, (size_t)total_text);
  if (total_data) memcpy(out.data + data_off, data, (size_t)total_data);
  FILE *f = fopen(out_path, "wb");
  if (!f) die_fmt("cannot write '%s': %s", out_path, strerror(errno));
  if (fwrite(out.data, 1, file_size, f) != file_size) {
    fclose(f);
    die_fmt("failed to write '%s'", out_path);
  }
  fclose(f);
  chmod(out_path, 0755);
  free(out.data);
  free(text);
  free(data);
  for (int oi = 0; oi < npaths; oi++) link_object_free(&objs[oi]);
  free(objs);
}

/* ------------------------------------------------------------------ */
/* Multi-object / static-archive ELF64 linker                          */
/* ------------------------------------------------------------------ */

typedef struct GlobalSym {
  char *name;
  uint64_t va;
  int weak;
} GlobalSym;

static const char *link2_sym_name(const LinkObject *o, const uint8_t *ent) {
  LinkSec *strtab = &o->secs[o->strtab_i];
  uint32_t noff = get_le32(ent + 0);
  if (noff >= strtab->size) return "";
  return (const char *)(o->buf + strtab->off + noff);
}

static uint64_t link2_section_va(const LinkObject *o, uint16_t shndx, uint64_t value,
                                 uint64_t text_va, uint64_t data_va, uint64_t bss_va) {
  if (shndx == 0xfff1) return value; /* SHN_ABS */
  if ((int)shndx == o->text_i) return text_va + o->text_off + value;
  if ((int)shndx == o->data_i) return data_va + o->data_off + value;
  if ((int)shndx == o->bss_i) return bss_va + o->bss_off + value;
  die_fmt("link: symbol in unsupported section %u in '%s'", shndx, o->path);
  return 0;
}

static uint64_t link2_lookup_global(const GlobalSym *gsyms, int ngsyms, const char *name) {
  for (int i = 0; i < ngsyms; i++)
    if (!strcmp(gsyms[i].name, name)) return gsyms[i].va;
  return 0;
}

static uint64_t link2_symbol_va(const LinkObject *o, uint32_t sym_idx,
                                uint64_t text_va, uint64_t data_va, uint64_t bss_va,
                                const GlobalSym *gsyms, int ngsyms) {
  LinkSec *symtab = &o->secs[o->symtab_i];
  if ((uint64_t)sym_idx * 24 + 24 > symtab->size)
    die_fmt("link: symbol index %u out of range in '%s'", sym_idx, o->path);
  const uint8_t *ent = o->buf + symtab->off + (size_t)sym_idx * 24;
  uint16_t shndx = get_le16(ent + 6);
  uint64_t value = get_le64(ent + 8);
  if (shndx == 0) {
    const char *name = link2_sym_name(o, ent);
    uint64_t va = link2_lookup_global(gsyms, ngsyms, name);
    if (!va) {
      if ((ent[4] >> 4) == 2) return 0; /* unresolved weak reference */
      die_fmt("link: undefined symbol '%s' referenced by '%s'", name, o->path);
    }
    return va;
  }
  return link2_section_va(o, shndx, value, text_va, data_va, bss_va);
}

static void link2_apply_rela(const LinkObject *o, int rela_i, int target_i,
                             uint8_t *target_buf, uint64_t target_va,
                             bool is_text, uint64_t text_va, uint64_t data_va, uint64_t bss_va,
                             const GlobalSym *gsyms, int ngsyms) {
  if (rela_i < 0) return;
  LinkSec *rela = &o->secs[rela_i];
  LinkSec *target = &o->secs[target_i];
  if ((int)rela->link != o->symtab_i)
    die_fmt("link: relocation section link mismatch in '%s'", o->path);
  size_t count = (size_t)(rela->size / 24);
  if ((rela->size % 24) != 0)
    die_fmt("link: malformed relocation section in '%s'", o->path);
  uint64_t obj_off = is_text ? o->text_off : o->data_off;
  for (size_t i = 0; i < count; i++) {
    const uint8_t *ent = o->buf + rela->off + i * 24;
    uint64_t r_off = get_le64(ent + 0);
    uint64_t r_info = get_le64(ent + 8);
    int64_t addend = (int64_t)get_le64(ent + 16);
    uint32_t sym_idx = (uint32_t)(r_info >> 32);
    uint32_t rtype = (uint32_t)r_info;
    if (r_off > target->size || (uint64_t)target->size - r_off < 4)
      die_fmt("link: relocation offset out of range in '%s'", o->path);
    uint64_t S = link2_symbol_va(o, sym_idx, text_va, data_va, bss_va, gsyms, ngsyms);
    size_t at = (size_t)(obj_off + r_off);
    uint64_t P = target_va + obj_off + r_off;
    if (rtype == 1) {
      if (r_off + 8 > target->size)
        die_fmt("link: 64-bit relocation past section end in '%s'", o->path);
      uint64_t val = (uint64_t)((int64_t)S + addend);
      uint8_t tmp[8];
      put_le64(tmp, val);
      memcpy(target_buf + at, tmp, 8);
    } else if (rtype == 2) {
      int64_t rel = (int64_t)S + addend - (int64_t)P;
      if (rel < INT32_MIN || rel > INT32_MAX)
        die_fmt("link: PC32 relocation overflow in '%s'", o->path);
      uint8_t tmp[4];
      put_le32(tmp, (uint32_t)(int32_t)rel);
      memcpy(target_buf + at, tmp, 4);
    } else {
      die_fmt("link: unsupported relocation type %u in '%s'", rtype, o->path);
    }
  }
}

static void link2_parse_object(LinkObject *o, const char *display, uint8_t *buf, size_t len) {
  memset(o, 0, sizeof(*o));
  o->path = display;
  o->buf = buf;
  o->len = len;
  if (len < 64 || memcmp(buf, "\x7f""ELF", 4) != 0 ||
      buf[4] != 2 || get_le16(buf + 16) != 1 ||
      get_le16(buf + 18) != 62)
    die_fmt("link: '%s' is not a Crips ELF64 relocatable object", display);
  uint64_t shoff = get_le64(buf + 40);
  uint16_t shentsize = get_le16(buf + 58);
  uint16_t shnum = get_le16(buf + 60);
  uint16_t shstrndx = get_le16(buf + 62);
  if (shentsize != 64 || shnum == 0 || shstrndx >= shnum ||
      shoff + (uint64_t)shnum * 64 > len)
    die_fmt("link: malformed section table in '%s'", display);
  o->nsecs = shnum;
  o->shstrndx = shstrndx;
  o->secs = xcalloc(shnum, sizeof(LinkSec));
  for (int i = 0; i < shnum; i++) {
    const uint8_t *p = buf + shoff + (size_t)i * 64;
    LinkSec *s = &o->secs[i];
    s->name_off = get_le32(p + 0);
    s->type = get_le32(p + 4);
    s->flags = get_le64(p + 8);
    s->addr = get_le64(p + 16);
    s->off = get_le64(p + 24);
    s->size = get_le64(p + 32);
    s->link = get_le32(p + 40);
    s->info = get_le32(p + 44);
    s->align = get_le64(p + 48);
    s->entsize = get_le64(p + 56);
  }
  o->text_i = o->data_i = o->bss_i = o->symtab_i = o->strtab_i = -1;
  o->rela_text_i = o->rela_data_i = -1;
  o->dbg_abbrev_i = o->dbg_info_i = o->dbg_line_i = -1;
  o->rela_dinfo_i = o->rela_dline_i = -1;
  for (int i = 0; i < shnum; i++) {
    const char *nm = link_sec_name(o, o->secs[i].name_off);
    if (!strcmp(nm, ".text")) o->text_i = i;
    else if (!strcmp(nm, ".data")) o->data_i = i;
    else if (!strcmp(nm, ".bss")) o->bss_i = i;
    else if (!strcmp(nm, ".symtab")) o->symtab_i = i;
    else if (!strcmp(nm, ".strtab")) o->strtab_i = i;
    else if (!strcmp(nm, ".rela.text")) o->rela_text_i = i;
    else if (!strcmp(nm, ".rela.data")) o->rela_data_i = i;
    else if (!strcmp(nm, ".debug_abbrev")) o->dbg_abbrev_i = i;
    else if (!strcmp(nm, ".debug_info")) o->dbg_info_i = i;
    else if (!strcmp(nm, ".debug_line")) o->dbg_line_i = i;
    else if (!strcmp(nm, ".rela.debug_info")) o->rela_dinfo_i = i;
    else if (!strcmp(nm, ".rela.debug_line")) o->rela_dline_i = i;
  }
  if (o->text_i < 0 || o->symtab_i < 0 || o->strtab_i < 0)
    die_fmt("link: object '%s' is missing required sections", display);
  if (o->secs[o->text_i].off + o->secs[o->text_i].size > len ||
      (o->data_i >= 0 && o->secs[o->data_i].off + o->secs[o->data_i].size > len))
    die_fmt("link: broken section bounds in '%s'", display);
}

static void link2_add_object(LinkObject **objs, int *nobjs, int *cap,
                             const char *display, uint8_t *buf, size_t len) {
  if (*nobjs >= *cap) {
    *cap = *cap ? *cap * 2 : 4;
    *objs = xrealloc(*objs, sizeof(LinkObject) * (size_t)(*cap));
  }
  link2_parse_object(&(*objs)[*nobjs], display, buf, len);
  (*nobjs)++;
}

static void link2_load_archive(const char *path, uint8_t *buf, size_t len,
                               LinkObject **objs, int *nobjs, int *cap) {
  if (len < 8 || memcmp(buf, "!<arch>\n", 8) != 0)
    die_fmt("link: malformed archive '%s'", path);
  size_t pos = 8;
  while (pos + 60 <= len) {
    const char *hdr = (const char *)buf + pos;
    if (hdr[58] != '`' || hdr[59] != '\n')
      die_fmt("link: malformed archive header in '%s'", path);
    char name[17];
    memcpy(name, hdr, 16);
    name[16] = 0;
    int nl = 15;
    while (nl > 0 && name[nl - 1] == ' ') name[--nl] = 0;
    if (nl > 0 && name[nl - 1] == '/') name[--nl] = 0;
    char sz[11];
    memcpy(sz, hdr + 48, 10);
    sz[10] = 0;
    size_t msize = (size_t)strtoul(sz, NULL, 10);
    pos += 60;
    if (pos + msize > len) die_fmt("link: truncated archive '%s'", path);
    if (name[0] != '/') {
      if (msize < 4 || memcmp(buf + pos, "\x7f""ELF", 4) != 0)
        die_fmt("link: archive '%s' member '%s' is not an ELF object", path, name);
      uint8_t *copy = xmalloc(msize);
      memcpy(copy, buf + pos, msize);
      Buf disp = {0};
      buf_printf(&disp, "%s(%s)", path, name);
      link2_add_object(objs, nobjs, cap, disp.data, copy, msize);
    }
    pos += msize;
    if (pos % 2) pos++;
  }
}

static void link2_load_input(const char *path, LinkObject **objs, int *nobjs, int *cap) {
  struct stat st;
  if (stat(path, &st) != 0 || !S_ISREG(st.st_mode))
    die_fmt("link: cannot read '%s'", path);
  size_t len = (size_t)st.st_size;
  char *raw = read_whole_file(path);
  if (!raw) die_fmt("link: cannot read '%s'", path);
  if (len >= 8 && memcmp(raw, "!<arch>\n", 8) == 0) {
    link2_load_archive(path, (uint8_t *)raw, len, objs, nobjs, cap);
    free(raw);
  } else {
    link2_add_object(objs, nobjs, cap, path, (uint8_t *)raw, len);
  }
}

static void write_ar_archive(const char *out_path, const char **inputs, int ninputs) {
  if (ninputs <= 0) die_fmt("ar expects at least one object file");
  Buf out = {0};
  buf_puts(&out, "!<arch>\n");
  for (int i = 0; i < ninputs; i++) {
    struct stat st;
    if (stat(inputs[i], &st) != 0 || !S_ISREG(st.st_mode))
      die_fmt("ar: cannot read '%s'", inputs[i]);
    size_t len = (size_t)st.st_size;
    char *data = read_whole_file(inputs[i]);
    if (!data) die_fmt("ar: cannot read '%s'", inputs[i]);
    const char *base = strrchr(inputs[i], '/');
    base = base ? base + 1 : inputs[i];
    char nb[64];
    if (strlen(base) + 1 > 16)
      die_fmt("ar: member name '%s' is too long for short archive name", base);
    snprintf(nb, sizeof(nb), "%s/", base);
    char hdr[60];
    memset(hdr, ' ', 60);
    memcpy(hdr + 0, nb, strlen(nb));
    memcpy(hdr + 16, "0", 1);
    memcpy(hdr + 28, "0", 1);
    memcpy(hdr + 34, "0", 1);
    memcpy(hdr + 40, "100644", 6);
    char szbuf[16];
    snprintf(szbuf, sizeof(szbuf), "%zu", len);
    memcpy(hdr + 48, szbuf, strlen(szbuf));
    hdr[58] = '`';
    hdr[59] = '\n';
    buf_putn(&out, hdr, 60);
    buf_putn(&out, data, len);
    if (len % 2) buf_putc(&out, '\n');
    free(data);
  }
  FILE *f = fopen(out_path, "wb");
  if (!f) die_fmt("cannot write '%s': %s", out_path, strerror(errno));
  if (fwrite(out.data, 1, out.len, f) != out.len) {
    fclose(f);
    die_fmt("failed to write '%s'", out_path);
  }
  fclose(f);
  free(out.data);
}

typedef struct StrSet {
  char **items;
  int n;
} StrSet;

static int strset_has(const StrSet *s, const char *name) {
  for (int i = 0; i < s->n; i++) if (!strcmp(s->items[i], name)) return 1;
  return 0;
}
static void strset_add(StrSet *s, const char *name) {
  if (strset_has(s, name)) return;
  s->items = xrealloc(s->items, sizeof(char *) * (size_t)(s->n + 1));
  s->items[s->n++] = xstrdup(name);
}
static void strset_remove(StrSet *s, const char *name) {
  for (int i = 0; i < s->n; i++) {
    if (!strcmp(s->items[i], name)) {
      free(s->items[i]);
      s->items[i] = s->items[s->n - 1];
      s->n--;
      return;
    }
  }
}
static void strset_free(StrSet *s) {
  for (int i = 0; i < s->n; i++) free(s->items[i]);
  free(s->items);
}

typedef struct ArchiveMem {
  LinkObject *obj;
  int included;
} ArchiveMem;
typedef struct ArchiveFile {
  ArchiveMem *mems;
  int nmem;
} ArchiveFile;

static void link2_load_explicit_obj(const char *path, LinkObject ***list, int *n, int *cap) {
  struct stat st;
  if (stat(path, &st) != 0 || !S_ISREG(st.st_mode))
    die_fmt("link: cannot read '%s'", path);
  size_t len = (size_t)st.st_size;
  char *raw = read_whole_file(path);
  if (!raw) die_fmt("link: cannot read '%s'", path);
  LinkObject *o = xmalloc(sizeof(LinkObject));
  link2_parse_object(o, path, (uint8_t *)raw, len);
  if (*n >= *cap) {
    *cap = *cap ? *cap * 2 : 4;
    *list = xrealloc(*list, sizeof(LinkObject *) * (size_t)(*cap));
  }
  (*list)[(*n)++] = o;
}

static void link2_parse_archive_entries(const char *path, uint8_t *buf, size_t len,
                                        ArchiveFile *af) {
  memset(af, 0, sizeof(*af));
  if (len < 8 || memcmp(buf, "!<arch>\n", 8) != 0)
    die_fmt("link: malformed archive '%s'", path);
  size_t pos = 8;
  while (pos + 60 <= len) {
    const char *hdr = (const char *)buf + pos;
    if (hdr[58] != '`' || hdr[59] != '\n')
      die_fmt("link: malformed archive header in '%s'", path);
    char name[17];
    memcpy(name, hdr, 16);
    name[16] = 0;
    int nl = 15;
    while (nl > 0 && name[nl - 1] == ' ') name[--nl] = 0;
    if (nl > 0 && name[nl - 1] == '/') name[--nl] = 0;
    char sz[11];
    memcpy(sz, hdr + 48, 10);
    sz[10] = 0;
    size_t msize = (size_t)strtoul(sz, NULL, 10);
    pos += 60;
    if (pos + msize > len) die_fmt("link: truncated archive '%s'", path);
    if (name[0] != '/') {
      if (msize < 4 || memcmp(buf + pos, "\x7f""ELF", 4) != 0)
        die_fmt("link: archive '%s' member '%s' is not an ELF object", path, name);
      uint8_t *copy = xmalloc(msize);
      memcpy(copy, buf + pos, msize);
      LinkObject *o = xmalloc(sizeof(LinkObject));
      Buf disp = {0};
      buf_printf(&disp, "%s(%s)", path, name);
      link2_parse_object(o, disp.data, copy, msize);
      af->mems = xrealloc(af->mems, sizeof(ArchiveMem) * (size_t)(af->nmem + 1));
      af->mems[af->nmem].obj = o;
      af->mems[af->nmem].included = 0;
      af->nmem++;
    }
    pos += msize;
    if (pos % 2) pos++;
  }
}

static void link2_collect_symbols(const LinkObject *o, StrSet *defined, StrSet *undefined) {
  LinkSec *symtab = &o->secs[o->symtab_i];
  size_t nsyms = (size_t)(symtab->size / 24);
  for (size_t i = 1; i < nsyms; i++) {
    const uint8_t *ent = o->buf + symtab->off + i * 24;
    int bind = ent[4] >> 4;
    if (bind != 1 && bind != 2) continue; /* STB_GLOBAL / STB_WEAK */
    const char *name = link2_sym_name(o, ent);
    if (!name || !*name) continue;
    uint16_t shndx = get_le16(ent + 6);
    if (shndx == 0) {
      if (bind == 1 && !strset_has(defined, name)) strset_add(undefined, name);
    } else {
      strset_add(defined, name);
      strset_remove(undefined, name);
    }
  }
}

static int link2_needs_object(const LinkObject *o, const StrSet *undefined) {
  LinkSec *symtab = &o->secs[o->symtab_i];
  size_t nsyms = (size_t)(symtab->size / 24);
  for (size_t i = 1; i < nsyms; i++) {
    const uint8_t *ent = o->buf + symtab->off + i * 24;
    int bind = ent[4] >> 4;
    if (bind != 1 && bind != 2) continue;
    if (get_le16(ent + 6) == 0) continue;
    const char *name = link2_sym_name(o, ent);
    if (name && *name && strset_has(undefined, name)) return 1;
  }
  return 0;
}

static void link2_apply_rela_dbg(const LinkObject *o, int rela_i,
                                 uint8_t *buf, uint64_t obj_off, size_t target_size,
                                 uint64_t text_va, uint64_t data_va, uint64_t bss_va,
                                 const GlobalSym *gsyms, int ngsyms) {
  if (rela_i < 0) return;
  LinkSec *rela = &o->secs[rela_i];
  if ((int)rela->link != o->symtab_i)
    die_fmt("link: debug relocation link mismatch in '%s'", o->path);
  if ((rela->size % 24) != 0)
    die_fmt("link: malformed debug relocation section in '%s'", o->path);
  size_t count = (size_t)(rela->size / 24);
  for (size_t i = 0; i < count; i++) {
    const uint8_t *ent = o->buf + rela->off + i * 24;
    uint64_t r_off = get_le64(ent + 0);
    uint64_t r_info = get_le64(ent + 8);
    int64_t addend = (int64_t)get_le64(ent + 16);
    uint32_t sym_idx = (uint32_t)(r_info >> 32);
    uint32_t rtype = (uint32_t)r_info;
    if (rtype != 1)
      die_fmt("link: unsupported debug relocation type %u in '%s'", rtype, o->path);
    if (r_off + 8 > target_size)
      die_fmt("link: debug relocation out of range in '%s'", o->path);
    uint64_t S = link2_symbol_va(o, sym_idx, text_va, data_va, bss_va, gsyms, ngsyms);
    uint8_t tmp[8];
    put_le64(tmp, (uint64_t)((int64_t)S + addend));
    memcpy(buf + obj_off + r_off, tmp, 8);
  }
}

static int link_dbg_find_stmt_list_off(const uint8_t *p, size_t len, size_t *out) {
  if (len < 11) return 0;
  size_t pos = 11;
  while (pos < len && (p[pos] & 0x80)) pos++;
  if (pos >= len) return 0;
  pos++; /* abbrev code */
  while (pos < len && p[pos]) pos++;
  if (pos >= len) return 0;
  pos++; /* producer */
  if (pos + 2 > len) return 0;
  pos += 2; /* language */
  while (pos < len && p[pos]) pos++;
  if (pos >= len) return 0;
  pos++; /* name */
  while (pos < len && p[pos]) pos++;
  if (pos >= len) return 0;
  pos++; /* comp_dir */
  if (pos + 16 + 4 > len) return 0;
  pos += 16; /* low_pc, high_pc */
  *out = pos;
  return 1;
}

static void link_objects(const char **paths, int npaths, const char *out_path) {
  if (npaths <= 0) die_fmt("link expects at least one object file");
  LinkObject **linked = NULL;
  int nlinked = 0, cap_linked = 0;
  LinkObject **explicit_objs = NULL;
  int nexplicit = 0, cap_explicit = 0;
  ArchiveFile *archives = NULL;
  int narchives = 0;
  for (int i = 0; i < npaths; i++) {
    struct stat st;
    if (stat(paths[i], &st) != 0 || !S_ISREG(st.st_mode))
      die_fmt("link: cannot read '%s'", paths[i]);
    size_t len = (size_t)st.st_size;
    char *raw = read_whole_file(paths[i]);
    if (!raw) die_fmt("link: cannot read '%s'", paths[i]);
    if (len >= 8 && memcmp(raw, "!<arch>\n", 8) == 0) {
      archives = xrealloc(archives, sizeof(ArchiveFile) * (size_t)(narchives + 1));
      link2_parse_archive_entries(paths[i], (uint8_t *)raw, len, &archives[narchives]);
      narchives++;
      free(raw);
    } else {
      link2_load_explicit_obj(paths[i], &explicit_objs, &nexplicit, &cap_explicit);
      free(raw);
    }
  }
  for (int i = 0; i < nexplicit; i++) {
    if (nlinked >= cap_linked) {
      cap_linked = cap_linked ? cap_linked * 2 : 4;
      linked = xrealloc(linked, sizeof(LinkObject *) * (size_t)cap_linked);
    }
    linked[nlinked++] = explicit_objs[i];
  }
  StrSet defined = {0}, undefined = {0};
  for (int i = 0; i < nexplicit; i++)
    link2_collect_symbols(explicit_objs[i], &defined, &undefined);
  int changed = 1;
  while (changed) {
    changed = 0;
    for (int a = 0; a < narchives; a++) {
      ArchiveFile *af = &archives[a];
      for (int m = 0; m < af->nmem; m++) {
        if (af->mems[m].included) continue;
        if (!link2_needs_object(af->mems[m].obj, &undefined)) continue;
        af->mems[m].included = 1;
        link2_collect_symbols(af->mems[m].obj, &defined, &undefined);
        if (nlinked >= cap_linked) {
          cap_linked = cap_linked ? cap_linked * 2 : 4;
          linked = xrealloc(linked, sizeof(LinkObject *) * (size_t)cap_linked);
        }
        linked[nlinked++] = af->mems[m].obj;
        changed = 1;
      }
    }
  }
  if (undefined.n > 0)
    die_fmt("link: undefined symbol '%s'", undefined.items[0]);
  strset_free(&defined);
  strset_free(&undefined);
  if (nlinked == 0) die_fmt("link: no object files found");
  int nobjs = nlinked;
  LinkObject **objs = linked;
  uint64_t total_text = 0, total_data = 0, total_bss = 0;
  uint64_t total_dab = 0, total_di = 0, total_dl = 0;
  for (int oi = 0; oi < nobjs; oi++) {
    LinkObject *o = objs[oi];
    o->text_off = total_text;
    total_text += o->secs[o->text_i].size;
    if (o->data_i >= 0) {
      o->data_off = total_data;
      total_data += o->secs[o->data_i].size;
    }
    if (o->bss_i >= 0) {
      o->bss_off = total_bss;
      total_bss += o->secs[o->bss_i].size;
    }
    if (o->dbg_abbrev_i >= 0) {
      o->dbg_abbrev_off = total_dab;
      total_dab += o->secs[o->dbg_abbrev_i].size;
    }
    if (o->dbg_info_i >= 0) {
      o->dbg_info_off = total_di;
      total_di += o->secs[o->dbg_info_i].size;
    }
    if (o->dbg_line_i >= 0) {
      o->dbg_line_off = total_dl;
      total_dl += o->secs[o->dbg_line_i].size;
    }
  }
  uint8_t *text = xcalloc((size_t)(total_text ? total_text : 1), 1);
  uint8_t *data = xcalloc((size_t)(total_data ? total_data : 1), 1);
  uint8_t *dab = xcalloc((size_t)(total_dab ? total_dab : 1), 1);
  uint8_t *di = xcalloc((size_t)(total_di ? total_di : 1), 1);
  uint8_t *dl = xcalloc((size_t)(total_dl ? total_dl : 1), 1);
  for (int oi = 0; oi < nobjs; oi++) {
    LinkObject *o = objs[oi];
    LinkSec *ts = &o->secs[o->text_i];
    if (ts->size) memcpy(text + o->text_off, o->buf + ts->off, (size_t)ts->size);
    if (o->data_i >= 0) {
      LinkSec *ds = &o->secs[o->data_i];
      if (ds->size) memcpy(data + o->data_off, o->buf + ds->off, (size_t)ds->size);
    }
    if (o->dbg_abbrev_i >= 0) {
      LinkSec *s = &o->secs[o->dbg_abbrev_i];
      if (s->size) memcpy(dab + o->dbg_abbrev_off, o->buf + s->off, (size_t)s->size);
    }
    if (o->dbg_info_i >= 0) {
      LinkSec *s = &o->secs[o->dbg_info_i];
      if (s->size) memcpy(di + o->dbg_info_off, o->buf + s->off, (size_t)s->size);
    }
    if (o->dbg_line_i >= 0) {
      LinkSec *s = &o->secs[o->dbg_line_i];
      if (s->size) memcpy(dl + o->dbg_line_off, o->buf + s->off, (size_t)s->size);
    }
  }
  for (int oi = 0; oi < nobjs; oi++) {
    LinkObject *o = objs[oi];
    if (o->dbg_info_i < 0) continue;
    LinkSec *is = &o->secs[o->dbg_info_i];
    if (is->size >= 10) {
      uint32_t v = get_le32(di + o->dbg_info_off + 6);
      put_le32(di + o->dbg_info_off + 6, v + (uint32_t)o->dbg_abbrev_off);
    }
    size_t sloff = 0;
    if (o->dbg_line_i >= 0 && link_dbg_find_stmt_list_off(o->buf + is->off, (size_t)is->size, &sloff)) {
      uint32_t v = get_le32(di + o->dbg_info_off + sloff);
      put_le32(di + o->dbg_info_off + sloff, v + (uint32_t)o->dbg_line_off);
    }
  }
  const uint64_t BASE = 0x400000;
  size_t hdr_size = 64 + 56;
  size_t code_off = hdr_size;
  size_t data_off = (code_off + total_text + 7) & ~(size_t)7;
  size_t file_size = data_off + total_data;
  uint64_t text_va = BASE + code_off;
  uint64_t data_va = BASE + data_off;
  uint64_t bss_va = BASE + file_size;
  GlobalSym *gsyms = NULL;
  int ngsyms = 0;
  for (int oi = 0; oi < nobjs; oi++) {
    LinkObject *o = objs[oi];
    LinkSec *symtab = &o->secs[o->symtab_i];
    size_t nsyms = (size_t)(symtab->size / 24);
    for (size_t i = 1; i < nsyms; i++) {
      const uint8_t *ent = o->buf + symtab->off + i * 24;
      int bind = ent[4] >> 4;
      if (bind != 1 && bind != 2) continue; /* STB_GLOBAL / STB_WEAK */
      uint16_t shndx = get_le16(ent + 6);
      if (shndx == 0) continue;
      const char *name = link2_sym_name(o, ent);
      if (!name || !*name) continue;
      uint64_t val = get_le64(ent + 8);
      uint64_t va = link2_section_va(o, shndx, val, text_va, data_va, bss_va);
      /* Strong definitions always win over weak definitions.  Duplicate
         generic instantiations from separate compilation units coalesce to
         the first definition (weak wins only when no strong copy exists). */
      int found = -1;
      for (int gi = 0; gi < ngsyms; gi++)
        if (!strcmp(gsyms[gi].name, name)) { found = gi; break; }
      if (found >= 0) {
        if (gsyms[found].weak && bind == 1) {
          gsyms[found].va = va;
          gsyms[found].weak = 0;
        }
        continue;
      }
      gsyms = xrealloc(gsyms, sizeof(GlobalSym) * (size_t)(ngsyms + 1));
      gsyms[ngsyms].name = xstrdup(name);
      gsyms[ngsyms].va = va;
      gsyms[ngsyms].weak = bind == 2;
      ngsyms++;
    }
  }
  for (int oi = 0; oi < nobjs; oi++) {
    LinkObject *o = objs[oi];
    link2_apply_rela(o, o->rela_text_i, o->text_i, text, text_va, true,
                     text_va, data_va, bss_va, gsyms, ngsyms);
    if (o->rela_data_i >= 0 && o->data_i >= 0)
      link2_apply_rela(o, o->rela_data_i, o->data_i, data, data_va, false,
                       text_va, data_va, bss_va, gsyms, ngsyms);
    if (o->rela_dinfo_i >= 0 && o->dbg_info_i >= 0)
      link2_apply_rela_dbg(o, o->rela_dinfo_i, di, o->dbg_info_off,
                           (size_t)o->secs[o->dbg_info_i].size,
                           text_va, data_va, bss_va, gsyms, ngsyms);
    if (o->rela_dline_i >= 0 && o->dbg_line_i >= 0)
      link2_apply_rela_dbg(o, o->rela_dline_i, dl, o->dbg_line_off,
                           (size_t)o->secs[o->dbg_line_i].size,
                           text_va, data_va, bss_va, gsyms, ngsyms);
  }
  uint64_t entry = link2_lookup_global(gsyms, ngsyms, "_start");
  if (!entry) die_fmt("link: no _start symbol found in object files");
  int have_dbg = total_dab || total_di || total_dl;
  Buf shstr = {0};
  Buf tail = {0};
  size_t shoff = 0;
  uint16_t shnum = 0, shstrndx = 0;
  if (have_dbg) {
    buf_putc(&shstr, 0);
    uint32_t n_text = (uint32_t)shstr.len; buf_puts(&shstr, ".text"); buf_putc(&shstr, 0);
    uint32_t n_data = (uint32_t)shstr.len; buf_puts(&shstr, ".data"); buf_putc(&shstr, 0);
    uint32_t n_bss = (uint32_t)shstr.len; buf_puts(&shstr, ".bss"); buf_putc(&shstr, 0);
    uint32_t n_dab = (uint32_t)shstr.len; buf_puts(&shstr, ".debug_abbrev"); buf_putc(&shstr, 0);
    uint32_t n_di = (uint32_t)shstr.len; buf_puts(&shstr, ".debug_info"); buf_putc(&shstr, 0);
    uint32_t n_dl = (uint32_t)shstr.len; buf_puts(&shstr, ".debug_line"); buf_putc(&shstr, 0);
    uint32_t n_sh = (uint32_t)shstr.len; buf_puts(&shstr, ".shstrtab"); buf_putc(&shstr, 0);
    while ((file_size + tail.len) % 8) buf_putc(&tail, 0);
    size_t dab_off = file_size + tail.len;
    if (total_dab) buf_putn(&tail, (const char *)dab, (size_t)total_dab);
    while ((file_size + tail.len) % 8) buf_putc(&tail, 0);
    size_t di_off = file_size + tail.len;
    if (total_di) buf_putn(&tail, (const char *)di, (size_t)total_di);
    while ((file_size + tail.len) % 8) buf_putc(&tail, 0);
    size_t dl_off = file_size + tail.len;
    if (total_dl) buf_putn(&tail, (const char *)dl, (size_t)total_dl);
    while ((file_size + tail.len) % 8) buf_putc(&tail, 0);
    size_t sh_str_off = file_size + tail.len;
    if (shstr.len) buf_putn(&tail, shstr.data, shstr.len);
    while ((file_size + tail.len) % 8) buf_putc(&tail, 0);
    shoff = file_size + tail.len;
    append_shdr(&tail, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0);
    append_shdr(&tail, n_text, 1, 6, text_va, code_off, total_text, 0, 0, 16, 0);
    append_shdr(&tail, n_data, 1, 3, data_va, data_off, total_data, 0, 0, 16, 0);
    append_shdr(&tail, n_bss, 8, 3, bss_va, data_off + total_data, total_bss, 0, 0, 16, 0);
    append_shdr(&tail, n_dab, 1, 0, 0, dab_off, total_dab, 0, 0, 1, 0);
    append_shdr(&tail, n_di, 1, 0, 0, di_off, total_di, 0, 0, 1, 0);
    append_shdr(&tail, n_dl, 1, 0, 0, dl_off, total_dl, 0, 0, 1, 0);
    append_shdr(&tail, n_sh, 3, 0, 0, sh_str_off, shstr.len, 0, 0, 1, 0);
    shnum = 8;
    shstrndx = 7;
  }
  Buf out = {0};
  buf_grow(&out, file_size);
  for (size_t i = 0; i < file_size; i++) out.data[i] = 0;
  uint8_t *eh = (uint8_t *)out.data;
  eh[0] = 0x7f; eh[1] = 'E'; eh[2] = 'L'; eh[3] = 'F';
  eh[4] = 2; eh[5] = 1; eh[6] = 1; eh[7] = 0;
  put_le16(eh + 16, 2);
  put_le16(eh + 18, 62);
  put_le32(eh + 20, 1);
  put_le64(eh + 24, entry);
  put_le64(eh + 32, 64);
  put_le64(eh + 40, shoff);
  put_le32(eh + 48, 0);
  put_le16(eh + 52, 64);
  put_le16(eh + 54, 56);
  put_le16(eh + 56, 1);
  put_le16(eh + 58, have_dbg ? 64 : 0);
  put_le16(eh + 60, shnum);
  put_le16(eh + 62, shstrndx);
  uint8_t *ph = eh + 64;
  put_le32(ph + 0, 1);
  put_le32(ph + 4, 7);
  put_le64(ph + 8, 0);
  put_le64(ph + 16, BASE);
  put_le64(ph + 24, BASE);
  put_le64(ph + 32, file_size);
  put_le64(ph + 40, file_size + total_bss);
  put_le64(ph + 48, 0x1000);
  if (total_text) memcpy(out.data + code_off, text, (size_t)total_text);
  if (total_data) memcpy(out.data + data_off, data, (size_t)total_data);
  FILE *f = fopen(out_path, "wb");
  if (!f) die_fmt("cannot write '%s': %s", out_path, strerror(errno));
  if (fwrite(out.data, 1, file_size, f) != file_size) {
    fclose(f);
    die_fmt("failed to write '%s'", out_path);
  }
  if (tail.len && fwrite(tail.data, 1, tail.len, f) != tail.len) {
    fclose(f);
    die_fmt("failed to write '%s'", out_path);
  }
  fclose(f);
  chmod(out_path, 0755);
  free(out.data);
  free(shstr.data);
  free(tail.data);
  free(text);
  free(data);
  free(dab);
  free(di);
  free(dl);
  for (int i = 0; i < ngsyms; i++) free(gsyms[i].name);
  free(gsyms);
  for (int i = 0; i < nexplicit; i++) {
    link_object_free(explicit_objs[i]);
    free(explicit_objs[i]);
  }
  free(explicit_objs);
  for (int a = 0; a < narchives; a++) {
    ArchiveFile *af = &archives[a];
    for (int m = 0; m < af->nmem; m++) {
      link_object_free(af->mems[m].obj);
      free(af->mems[m].obj);
    }
    free(af->mems);
  }
  free(archives);
  free(linked);
}

/* ------------------------------------------------------------------ */
/* PE/COFF64 writer (Windows target, unverified without Windows runner) */
/* ------------------------------------------------------------------ */

static void data_zeros(size_t n) {
  for (size_t i = 0; i < n; i++) buf_putc(&g_data, 0);
}

static void build_pe_imports(uint32_t data_rva, uint32_t *out_imp_rva, uint32_t *out_imp_size,
                             uint32_t *out_iat_rva, uint32_t *out_iat_size) {
  int n = g_pe_nimports;
  if (n == 0) {
    *out_imp_rva = *out_imp_size = *out_iat_rva = *out_iat_size = 0;
    return;
  }
  const char *dll = "kernel32.dll";
  size_t dll_len = strlen(dll) + 1;
  uint32_t desc_size = 40;
  uint32_t dll_off = desc_size;
  uint32_t cursor = desc_size + (uint32_t)dll_len;
  cursor = (cursor + 1) & ~1u;
  uint32_t *hn_off = xcalloc((size_t)n, sizeof(uint32_t));
  for (int i = 0; i < n; i++) {
    hn_off[i] = cursor;
    cursor += 2 + (uint32_t)strlen(g_pe_imports[i].name) + 1;
    cursor = (cursor + 1) & ~1u;
  }
  uint32_t ilt_off = (cursor + 7) & ~7u;
  uint32_t ilt_size = (uint32_t)(n + 1) * 8;
  uint32_t iat_off = ilt_off + ilt_size;
  uint32_t iat_size = (uint32_t)(n + 1) * 8;
  uint32_t total = iat_off + iat_size;
  size_t import_start = (g_data.len + 7) & ~(size_t)7;
  data_zeros(import_start - g_data.len);
  uint32_t start_rva = data_rva + (uint32_t)import_start;
  uint8_t *ib = xcalloc(1, total);
  put_le32(ib + 0, start_rva + ilt_off);
  put_le32(ib + 12, start_rva + dll_off);
  put_le32(ib + 16, start_rva + iat_off);
  memcpy(ib + dll_off, dll, dll_len);
  for (int i = 0; i < n; i++) {
    uint8_t *p = ib + hn_off[i];
    put_le16(p, 0);
    memcpy(p + 2, g_pe_imports[i].name, strlen(g_pe_imports[i].name) + 1);
    put_le64(ib + ilt_off + 8 * i, (uint64_t)(start_rva + hn_off[i]));
    put_le64(ib + iat_off + 8 * i, (uint64_t)(start_rva + hn_off[i]));
    g_labels[g_pe_imports[i].iat].kind = 1;
    g_labels[g_pe_imports[i].iat].off = import_start + iat_off + 8 * (size_t)i;
  }
  buf_putn(&g_data, (char *)ib, total);
  free(ib);
  free(hn_off);
  *out_imp_rva = start_rva;
  *out_imp_size = desc_size;
  *out_iat_rva = start_rva + iat_off;
  *out_iat_size = iat_size;
}

typedef struct PeExport {
  const char *name;
  int label;
} PeExport;

static int pe_export_cmp(const void *a, const void *b) {
  return strcmp(((const PeExport *)a)->name, ((const PeExport *)b)->name);
}

static void build_pe_exports(uint32_t data_rva, uint32_t *out_rva, uint32_t *out_size) {
  PeExport *exports = NULL;
  int nexp = 0;
  for (int i = 0; i < g_nlabels; i++) {
    if (g_labels[i].kind != 0) continue;
    const char *nm = label_get_name(i);
    if (!nm || !strchr(nm, '.') || strchr(nm, '#')) continue;
    exports = xrealloc(exports, sizeof(PeExport) * (size_t)(nexp + 1));
    exports[nexp].name = nm;
    exports[nexp].label = i;
    nexp++;
  }
  if (nexp == 0) {
    *out_rva = 0;
    *out_size = 0;
    free(exports);
    return;
  }
  qsort(exports, (size_t)nexp, sizeof(PeExport), pe_export_cmp);
  uint32_t func_off = 40;
  uint32_t name_off = func_off + 4u * (uint32_t)nexp;
  uint32_t ord_off = name_off + 4u * (uint32_t)nexp;
  uint32_t names_start = ord_off + 2u * (uint32_t)nexp;
  uint32_t *rel_off = xcalloc((size_t)nexp, sizeof(uint32_t));
  uint32_t cursor = names_start;
  for (int i = 0; i < nexp; i++) {
    rel_off[i] = cursor;
    cursor += (uint32_t)strlen(exports[i].name) + 1;
  }
  uint32_t dll_off = cursor;
  const char *dll_name = "crips.dll";
  cursor += (uint32_t)strlen(dll_name) + 1;
  size_t start = (g_data.len + 7) & ~(size_t)7;
  data_zeros(start - g_data.len);
  uint32_t export_rva = data_rva + (uint32_t)start;
  uint8_t *blob = xcalloc(1, cursor);
  put_le32(blob + 12, export_rva + dll_off);
  put_le32(blob + 16, 1);
  put_le32(blob + 20, (uint32_t)nexp);
  put_le32(blob + 24, (uint32_t)nexp);
  put_le32(blob + 28, export_rva + func_off);
  put_le32(blob + 32, export_rva + name_off);
  put_le32(blob + 36, export_rva + ord_off);
  for (int i = 0; i < nexp; i++) {
    put_le32(blob + func_off + 4u * (uint32_t)i,
             0x1000u + (uint32_t)g_labels[exports[i].label].off);
    put_le32(blob + name_off + 4u * (uint32_t)i, export_rva + rel_off[i]);
    put_le16(blob + ord_off + 2u * (uint32_t)i, (uint16_t)i);
    memcpy(blob + rel_off[i], exports[i].name, strlen(exports[i].name) + 1);
  }
  memcpy(blob + dll_off, dll_name, strlen(dll_name) + 1);
  buf_putn(&g_data, (char *)blob, cursor);
  *out_rva = export_rva;
  *out_size = cursor;
  free(blob);
  free(rel_off);
  free(exports);
}

static void write_pe64(const char *out_path, Program *prog) {
  (void)prog;
  const uint64_t BASE = 0x140000000ULL;
  uint32_t data_rva = 0x1000 + (uint32_t)((g_code.len + 15) & ~(size_t)15);
  uint32_t imp_rva = 0, imp_size = 0, iat_rva = 0, iat_size = 0;
  build_pe_imports(data_rva, &imp_rva, &imp_size, &iat_rva, &iat_size);
  uint32_t exp_rva = 0, exp_size = 0;
  if (g_emit_dll) build_pe_exports(data_rva, &exp_rva, &exp_size);
  size_t bss_off = (g_data.len + 7) & ~(size_t)7;
  size_t file_size = g_code.len;
  size_t data_section_off = data_rva - 0x1000;
  size_t raw_size = data_section_off + g_data.len;
  raw_size = (raw_size + 0x1ff) & ~(size_t)0x1ff;
  uint32_t virtual_size = (uint32_t)(data_section_off + bss_off + g_bss_size);
  uint32_t size_of_image = (uint32_t)((0x1000 + (size_t)virtual_size + 0xfff) & ~(size_t)0xfff);
  size_t headers_size = 0x200;
  size_t total_file = headers_size + raw_size;
  (void)file_size;

  uint64_t *lv = xcalloc((size_t)(g_nlabels ? g_nlabels : 1), sizeof(uint64_t));
  for (int i = 0; i < g_nlabels; i++) {
    if (g_labels[i].kind < 0) {
      if (g_emit_dll) { lv[i] = 0; continue; }
      die_fmt("internal: unbound label %d", i);
    }
    if (g_labels[i].kind == 0) lv[i] = BASE + 0x1000 + g_labels[i].off;
    else if (g_labels[i].kind == 1) lv[i] = BASE + data_rva + g_labels[i].off;
    else lv[i] = BASE + data_rva + bss_off + g_labels[i].off;
  }
  for (int i = 0; i < g_nfixups; i++) {
    Fixup *f = &g_fixups[i];
    if (g_labels[f->label].kind < 0)
      die_fmt("internal: unbound fixup label %d", f->label);
    uint64_t target = lv[f->label] + (uint64_t)f->addend;
    if (f->kind == 0) {
      memcpy(g_code.data + f->off, &target, 8);
    } else if (f->kind == 1) {
      int64_t next = (int64_t)(BASE + 0x1000 + f->off + 4);
      int64_t rel = (int64_t)target - next;
      if (rel < INT32_MIN || rel > INT32_MAX) die_fmt("internal: relocation overflow");
      int32_t r32 = (int32_t)rel;
      memcpy(g_code.data + f->off, &r32, 4);
    } else {
      memcpy(g_data.data + f->off, &target, 8);
    }
  }
  uint32_t entry_rva = g_emit_dll ? 0u : (0x1000u + (uint32_t)g_labels[RT.start_label].off);
  Buf out = {0};
  buf_grow(&out, total_file);
  memset(out.data, 0, total_file);
  uint8_t *b = (uint8_t *)out.data;
  b[0] = 'M'; b[1] = 'Z';
  put_le32(b + 0x3c, 0x40);
  memcpy(b + 0x40, "PE\0\0", 4);
  uint8_t *coff = b + 0x44;
  put_le16(coff + 0, 0x8664); /* AMD64 */
  put_le16(coff + 2, 1);      /* sections */
  put_le32(coff + 4, 0);
  put_le32(coff + 8, 0);
  put_le32(coff + 12, 0);
  put_le16(coff + 16, 0xF0);
  put_le16(coff + 18, g_emit_dll ? 0x2023 : 0x0023); /* + IMAGE_FILE_DLL for DLLs */
  uint8_t *opt = b + 0x58;
  put_le16(opt + 0, 0x20b);    /* PE32+ */
  opt[2] = 1; opt[3] = 0;
  put_le32(opt + 4, (uint32_t)g_code.len);
  put_le32(opt + 8, (uint32_t)g_data.len);
  put_le32(opt + 12, 0);
  put_le32(opt + 16, entry_rva);
  put_le32(opt + 20, 0x1000);
  put_le64(opt + 24, BASE);
  put_le32(opt + 32, 0x1000);
  put_le32(opt + 36, 0x200);
  put_le16(opt + 40, 6);
  put_le16(opt + 42, 0);
  put_le16(opt + 44, 0);
  put_le16(opt + 46, 0);
  put_le16(opt + 48, 6);
  put_le16(opt + 50, 0);
  put_le32(opt + 52, 0);
  put_le32(opt + 56, size_of_image);
  put_le32(opt + 60, (uint32_t)headers_size);
  put_le32(opt + 64, 0);
  put_le16(opt + 68, 3); /* console */
  put_le16(opt + 70, 0);
  put_le64(opt + 72, 0x100000);
  put_le64(opt + 80, 0x1000);
  put_le64(opt + 88, 0x100000);
  put_le64(opt + 96, 0x1000);
  put_le32(opt + 104, 0);
  put_le32(opt + 108, 16);
  put_le32(opt + 112 + 0, exp_rva);
  put_le32(opt + 112 + 4, exp_size);
  put_le32(opt + 112 + 8, imp_rva);
  put_le32(opt + 112 + 12, imp_size);
  put_le32(opt + 112 + 96, iat_rva);
  put_le32(opt + 112 + 100, iat_size);
  uint8_t *sec = b + 0x148;
  memcpy(sec, ".crips", 6);
  put_le32(sec + 8, virtual_size);
  put_le32(sec + 12, 0x1000);
  put_le32(sec + 16, (uint32_t)raw_size);
  put_le32(sec + 20, (uint32_t)headers_size);
  put_le32(sec + 24, 0);
  put_le32(sec + 28, 0);
  put_le16(sec + 32, 0);
  put_le16(sec + 34, 0);
  put_le32(sec + 36, 0xE0000060);
  memcpy(b + headers_size, g_code.data, g_code.len);
  if (g_data.data && g_data.len) memcpy(b + headers_size + data_section_off, g_data.data, g_data.len);
  FILE *f = fopen(out_path, "wb");
  if (!f) die_fmt("cannot write '%s': %s", out_path, strerror(errno));
  if (fwrite(out.data, 1, total_file, f) != total_file) {
    fclose(f);
    die_fmt("failed to write '%s'", out_path);
  }
  fclose(f);
  free(out.data);
  free(lv);
}

/* ------------------------------------------------------------------ */
/* Driver                                                              */
/* ------------------------------------------------------------------ */

static Module *load_main_module(Program *prog, const char *path) {
  Node *set = parse_file(path);
  if (!node_list_head(set, "set") || set->nkids < 2 || set->kids[1]->kind != N_SYM)
    die_loc(set->loc, "file must contain a single (set Module ...) form");
  const char *name = set->kids[1]->str;
  Module *existing = program_find_module(prog, name);
  if (existing) return existing;
  Module *mod = xcalloc(1, sizeof(Module));
  mod->name = xstrdup(name);
  mod->path = xstrdup(path);
  mod->set_node = set;
  mod->loading = 1;
  prog->modules = xrealloc(prog->modules, sizeof(Module *) * (size_t)(prog->nmodules + 1));
  prog->modules[prog->nmodules++] = mod;
  prog->main_mod = mod;
  int ndecls = 0;
  Node **decls = flatten_module_decls(mod, &ndecls);
  for (int i = 0; i < ndecls; i++) {
    Node *d = decls[i];
    if (node_list_head(d, "use")) parse_use_decl(mod, d);
    if (node_list_head(d, "export")) {
      for (int j = 1; j < d->nkids; j++) {
        if (d->kids[j]->kind != N_SYM) die_loc(d->kids[j]->loc, "export item must be a name");
        mod_add_name(&mod->exports, &mod->nexports, d->kids[j]->str);
      }
    }
  }
  free(decls);
  for (int i = 0; i < mod->nuses; i++)
    load_module(prog, mod->uses[i].module_name, mod->path, 0);
  mod->loading = 0;
  return mod;
}

static void pack_library(const char *out_path, const char **inputs, int ninputs) {
  if (ninputs <= 0) die_fmt("lib expects at least one module source file");
  Buf out = {0};
  buf_puts(&out, "CRIPSLIB1");
  uint8_t u32[4];
  put_le32(u32, (uint32_t)ninputs);
  buf_putn(&out, (char *)u32, 4);
  for (int i = 0; i < ninputs; i++) {
    char *src = read_whole_file(inputs[i]);
    if (!src) die_fmt("cannot read '%s': %s", inputs[i], strerror(errno));
    Node *set = parse_file(inputs[i]);
    if (!node_list_head(set, "set") || set->nkids < 2 || set->kids[1]->kind != N_SYM)
      die_loc(set->loc, "file must contain a single (set Module ...) form");
    const char *name = set->kids[1]->str;
    size_t nlen = strlen(name), slen = strlen(src);
    put_le32(u32, (uint32_t)nlen);
    buf_putn(&out, (char *)u32, 4);
    buf_putn(&out, name, nlen);
    put_le32(u32, (uint32_t)slen);
    buf_putn(&out, (char *)u32, 4);
    buf_putn(&out, src, slen);
    free(src);
  }
  FILE *f = fopen(out_path, "wb");
  if (!f) die_fmt("cannot write '%s': %s", out_path, strerror(errno));
  if (fwrite(out.data, 1, out.len, f) != out.len) {
    fclose(f);
    die_fmt("failed to write '%s'", out_path);
  }
  fclose(f);
  free(out.data);
}

static void load_library_archive_bytes(Program *prog, const char *raw, size_t len,
                                       const char *label, int embedded) {
  if (len < 13 || memcmp(raw, "CRIPSLIB1", 9) != 0)
    die_fmt("'%s' is not a Crips library archive", label);
  const uint8_t *b = (const uint8_t *)raw;
  size_t pos = 9;
  uint32_t count = get_le32(b + pos);
  pos += 4;
  LibModule **mods = embedded ? &prog->stdlibmods : &prog->libmods;
  int *nmods = embedded ? &prog->nstdlibmods : &prog->nlibmods;
  for (uint32_t i = 0; i < count; i++) {
    if (pos + 4 > len) die_fmt("truncated library archive '%s'", label);
    uint32_t nlen = get_le32(b + pos);
    pos += 4;
    if (pos + nlen + 4 > len) die_fmt("truncated library archive '%s'", label);
    char *name = xstrndup(raw + pos, nlen);
    pos += nlen;
    uint32_t slen = get_le32(b + pos);
    pos += 4;
    if (pos + slen > len) die_fmt("truncated library archive '%s'", label);
    char *source = xmalloc((size_t)slen + 1);
    memcpy(source, raw + pos, slen);
    source[slen] = 0;
    pos += slen;
    *mods = xrealloc(*mods, sizeof(LibModule) * (size_t)(*nmods + 1));
    (*mods)[*nmods].name = name;
    (*mods)[*nmods].source = source;
    (*nmods)++;
  }
}

static void load_library_archive(Program *prog, const char *path) {
  struct stat st;
  if (stat(path, &st) != 0 || !S_ISREG(st.st_mode))
    die_fmt("cannot read library archive '%s'", path);
  size_t len = (size_t)st.st_size;
  char *raw = read_whole_file(path);
  if (!raw) die_fmt("cannot read library archive '%s'", path);
  load_library_archive_bytes(prog, raw, len, path, 0);
  free(raw);
}

#ifndef CRIPS_NO_EMBEDDED_STDLIB
static int b64_decode_char(unsigned char c) {
  if (c >= 'A' && c <= 'Z') return c - 'A';
  if (c >= 'a' && c <= 'z') return c - 'a' + 26;
  if (c >= '0' && c <= '9') return c - '0' + 52;
  if (c == '+') return 62;
  if (c == '/') return 63;
  return -1;
}

static char *decode_embedded_stdlib(size_t *out_len) {
  const char *s = crips_stdlib_archive_b64;
  size_t n = strlen(s);
  char *out = xmalloc((n / 4 + 1) * 3 + 1);
  size_t o = 0;
  uint32_t acc = 0;
  int bits = 0;
  for (size_t i = 0; i < n; i++) {
    unsigned char c = (unsigned char)s[i];
    if (c == '=') break;
    int v = b64_decode_char(c);
    if (v < 0) continue;
    acc = (acc << 6) | (uint32_t)v;
    bits += 6;
    if (bits >= 8) {
      bits -= 8;
      out[o++] = (char)((acc >> bits) & 0xFF);
    }
  }
  out[o] = 0;
  *out_len = o;
  return out;
}
#endif

static void load_embedded_stdlib(Program *prog) {
#ifdef CRIPS_NO_EMBEDDED_STDLIB
  (void)prog;
#else
  size_t len = 0;
  char *raw = decode_embedded_stdlib(&len);
  load_library_archive_bytes(prog, raw, len, "<embedded standard library>", 1);
  free(raw);
#endif
}

static void write_stdlib_embed_include(const char *archive_path, const char *out_path) {
  static const char b64tab[] = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
  struct stat st;
  if (stat(archive_path, &st) != 0 || !S_ISREG(st.st_mode))
    die_fmt("cannot read library archive '%s'", archive_path);
  size_t len = (size_t)st.st_size;
  char *raw = read_whole_file(archive_path);
  if (!raw) die_fmt("cannot read library archive '%s'", archive_path);
  FILE *f = fopen(out_path, "wb");
  if (!f) die_fmt("cannot write '%s': %s", out_path, strerror(errno));
  fputs("/* Generated from the lib directory by `crips embed-stdlib`. Do not edit. */\n"
        "static const char crips_stdlib_archive_b64[] =\n", f);
  size_t col = 0;
  for (size_t i = 0; i < len; i += 3) {
    uint32_t v = (uint32_t)(uint8_t)raw[i] << 16;
    size_t n = 1;
    if (i + 1 < len) { v |= (uint32_t)(uint8_t)raw[i + 1] << 8; n++; }
    if (i + 2 < len) { v |= (uint32_t)(uint8_t)raw[i + 2]; n++; }
    char quad[4];
    quad[0] = b64tab[(v >> 18) & 63];
    quad[1] = b64tab[(v >> 12) & 63];
    quad[2] = n > 1 ? b64tab[(v >> 6) & 63] : '=';
    quad[3] = n > 2 ? b64tab[v & 63] : '=';
    if (col == 0) fputc('"', f);
    fwrite(quad, 1, 4, f);
    col += 4;
    if (col >= 96) { fputs("\"\n", f); col = 0; }
  }
  if (col) fputs("\"\n", f);
  fputs(";\n", f);
  if (ferror(f) || fclose(f) != 0) die_fmt("failed to write '%s'", out_path);
  free(raw);
}

static char **g_cli_lib_dirs;
static int g_n_cli_lib_dirs;
static const char *g_cli_libraries[64];
static int g_n_cli_libraries;

static int compile_program(const char *input, const char *output, int check_only) {
  types_init();
  g_prog = xcalloc(1, sizeof(Program));
  Program *prog = g_prog;
  prog->main_path = input;
  prog->lib_dirs = g_cli_lib_dirs;
  prog->nlib_dirs = g_n_cli_lib_dirs;
  for (int i = 0; i < g_n_cli_libraries; i++)
    load_library_archive(prog, g_cli_libraries[i]);
  load_embedded_stdlib(prog);
  load_main_module(prog, input);
  if (!prog->prelude_mod) {
    if (program_find_module(prog, "Prelude")) prog->prelude_mod = program_find_module(prog, "Prelude");
    else load_module(prog, "Prelude", input, 1);
  }
  if (!prog->prelude_mod) die_fmt("Prelude module not found (looked for lib/Prelude.crips)");
  /* Collect declarations, Prelude first. */
  if (prog->prelude_mod) collect_module_decls(prog, prog->prelude_mod);
  for (int i = 0; i < prog->nmodules; i++)
    if (prog->modules[i] != prog->prelude_mod) collect_module_decls(prog, prog->modules[i]);
  for (int i = 0; i < prog->nmodules; i++) expand_module_macros(prog->modules[i]);
  program_prepare_impls(prog);
  elaborate_consts(prog);
  FuncDecl *mainf = module_find_func(prog->main_mod, "main");
  if (!mainf && !check_only && !(g_emit_object && g_object_module_name) &&
      !g_emit_shared && !g_emit_dll)
    die_fmt("module %s has no main function", prog->main_mod->name);
  FuncInst *main_inst = mainf ? get_func_instance(mainf, NULL, 0, mainf->loc) : NULL;
  g_main_inst = main_inst;
  for (int m = 0; m < prog->nmodules; m++) {
    Module *mod = prog->modules[m];
    for (int i = 0; i < mod->nfuncs; i++) {
      FuncDecl *f = mod->funcs[i];
      if (f->is_extern || f->ntparams > 0) continue;
      get_func_instance(f, NULL, 0, f->loc);
    }
  }
  if (main_inst) elaborate_func(main_inst);
  for (int i = 0; i < g_ninsts; i++) elaborate_func(g_insts[i]);
  for (int i = 0; i < g_ninsts; i++) summarize_function_origins(g_insts[i]);
  for (int i = 0; i < g_ninsts; i++) check_function_ownership(g_insts[i]);
  if (check_only) return 0;
  emit_program_code(prog);
  if (g_emit_shared) write_elf64_shared(output, prog);
  else if (g_emit_object) write_elf64_object(output, prog);
  else if (g_windows_target) write_pe64(output, prog);
  else write_elf64(output, prog);
  return 0;
}

static void ensure_parent_dirs(const char *path) {
  char *tmp = xstrdup(path);
  for (char *p = tmp + 1; *p; p++) {
    if (*p == '/') {
      *p = 0;
      mkdir(tmp, 0755);
      *p = '/';
    }
  }
  free(tmp);
}

static void apply_build_mode(const char *name, int *opt_level, int *frameless,
                             int *fast_entry, int *compact_imm, int *hardened) {
  if (!strcmp(name, "default")) {
    /* Standard optimized output. */
  } else if (!strcmp(name, "dev")) {
    g_debug_symbols = 1;
    *opt_level = 0;
    *frameless = 0;
    *fast_entry = 0;
  } else if (!strcmp(name, "fast")) {
    *opt_level = 2;
    *fast_entry = 1;
  } else if (!strcmp(name, "small")) {
    *opt_level = 2;
    *fast_entry = 0;
    *compact_imm = 1;
  } else if (!strcmp(name, "hardened")) {
    *hardened = 1;
    *opt_level = 1;
  } else {
    die_fmt("unknown build mode '%s' (expected dev, fast, small, or hardened)", name);
  }
  g_opt_level = *opt_level;
  g_frameless_enabled = *frameless;
  g_fast_entry_enabled = *fast_entry;
  g_compact_imm = *compact_imm;
  g_hardened = *hardened;
}

static void usage(FILE *f) {
  fprintf(f,
    "crips - the Crips native compiler\n"
    "usage: crips [build|check|run|link] [options] <file.crips>\n"
    "options:\n"
    "  -o <path>        write executable/object to <path>\n"
    "  --lib <dir>      add a module search directory\n"
    "  --library <file> add a Crips library archive (.cripslib)\n"
    "  --target <os>    target platform: linux (default) or windows (PE/COFF64, unverified)\n"
    "  --emit-elf       emit a native ELF executable (default on Linux)\n"
    "  --emit-object    emit a relocatable ELF64 object instead of an executable\n"
    "  --emit-shared    emit a Linux ELF64 shared library (.so) with Crips metadata\n"
    "  --emit-dll       with --target windows, emit a PE32+ DLL with Crips exports\n"
    "  --module <name>  with --emit-object, emit only this module (runtime in main object)\n"
    "  --mode <name>    build mode: dev, fast, small, or hardened (default: default)\n"
    "                   dev: debug symbols, frame pointers, optimizer off\n"
    "                   fast: optimizer level 2 with constant folding\n"
    "                   small: constant folding, compact immediates, no fast-entry clones\n"
    "                   hardened: runtime bounds and arithmetic checks\n"
    "  --debug          emit function symbol table debug information (ELF)\n"
    "  link <objs...>   link Crips ELF64 relocatable objects/static archives into an executable\n"
    "  ar <objs...>     create a native static archive (.a) from ELF objects\n"
    "  lib <mods...>    package Crips module sources into a .cripslib archive\n"
    "  embed-stdlib <archive>  emit a C include embedding a .cripslib archive\n"
    "  -h, --help       show this help\n"
    "  --version        show version\n");
}

int main(int argc, char **argv) {
  if (argc < 2) { usage(stderr); return 2; }
  const char *mode = "build";
  const char *input = NULL;
  const char *output = NULL;
  const char *target = "linux";
  const char *build_mode = "default";
  const char *link_inputs[256];
  int nlink_inputs = 0;
  const char *lib_inputs[256];
  int nlib_inputs = 0;
  char *lib_dirs[32];
  int nlib_dirs = 0;
  int i = 1;
  if (!strcmp(argv[i], "build") || !strcmp(argv[i], "check") ||
      !strcmp(argv[i], "run") || !strcmp(argv[i], "link") ||
      !strcmp(argv[i], "ar") || !strcmp(argv[i], "lib") ||
      !strcmp(argv[i], "embed-stdlib")) {
    mode = argv[i++];
  }
  for (; i < argc; i++) {
    const char *a = argv[i];
    if (!strcmp(a, "-h") || !strcmp(a, "--help")) { usage(stdout); return 0; }
    if (!strcmp(a, "--version")) { printf("crips 0.1.0\n"); return 0; }
    if (!strcmp(a, "-o")) {
      if (i + 1 >= argc) die_fmt("-o expects a path");
      output = argv[++i];
      continue;
    }
    if (!strcmp(a, "--lib")) {
      if (i + 1 >= argc) die_fmt("--lib expects a directory");
      if (nlib_dirs < 32) lib_dirs[nlib_dirs++] = (char *)argv[++i];
      else i++;
      continue;
    }
    if (!strcmp(a, "--library")) {
      if (i + 1 >= argc) die_fmt("--library expects a file");
      if (g_n_cli_libraries < 64) g_cli_libraries[g_n_cli_libraries++] = argv[++i];
      else i++;
      continue;
    }
    if (!strcmp(a, "--target")) {
      if (i + 1 >= argc) die_fmt("--target expects an OS");
      target = argv[++i];
      continue;
    }
    if (!strcmp(a, "--emit-elf")) continue;
    if (!strcmp(a, "--emit-object")) { g_emit_object = 1; continue; }
    if (!strcmp(a, "--emit-shared")) { g_emit_shared = 1; continue; }
    if (!strcmp(a, "--emit-dll")) { g_emit_dll = 1; continue; }
    if (!strcmp(a, "--module")) {
      if (i + 1 >= argc) die_fmt("--module expects a module name");
      g_object_module_name = xstrdup(argv[++i]);
      continue;
    }
    if (!strncmp(a, "--module=", 9)) {
      g_object_module_name = xstrdup(a + 9);
      continue;
    }
    if (!strcmp(a, "--mode")) {
      if (i + 1 >= argc) die_fmt("--mode expects dev, fast, small, or hardened");
      build_mode = argv[++i];
      continue;
    }
    if (!strncmp(a, "--mode=", 7)) { build_mode = a + 7; continue; }
    if (!strcmp(a, "--debug")) { g_debug_symbols = 1; continue; }
    if (!strcmp(a, "--start-group") || !strcmp(a, "--end-group") ||
        !strcmp(a, "(") || !strcmp(a, ")")) continue; /* archives rescanned to fixed point */
    if (a[0] == '-' && a[1]) die_fmt("unknown option '%s'", a);
    if (!strcmp(mode, "link") || !strcmp(mode, "ar")) {
      if (nlink_inputs >= 256) die_fmt("too many input object files");
      link_inputs[nlink_inputs++] = a;
      continue;
    }
    if (!strcmp(mode, "lib")) {
      if (nlib_inputs >= 256) die_fmt("too many library module files");
      lib_inputs[nlib_inputs++] = a;
      continue;
    }
    if (input) die_fmt("multiple input files given");
    input = a;
  }
  int mode_opt = g_opt_level;
  int mode_frameless = g_frameless_enabled;
  int mode_fast_entry = g_fast_entry_enabled;
  int mode_compact = g_compact_imm;
  int mode_hardened = g_hardened;
  apply_build_mode(build_mode, &mode_opt, &mode_frameless, &mode_fast_entry,
                   &mode_compact, &mode_hardened);
  if (!strcmp(target, "windows")) {
    g_windows_target = 1;
  } else if (strcmp(target, "linux") != 0) {
    die_fmt("unsupported target '%s' (supported: linux, windows)", target);
  }
  if (g_emit_object && g_windows_target)
    die_fmt("--emit-object is only supported for the linux ELF target");
  if ((g_emit_shared + g_emit_object + g_emit_dll) > 1)
    die_fmt("--emit-object, --emit-shared, and --emit-dll are mutually exclusive");
  if (g_emit_shared && g_windows_target)
    die_fmt("--emit-shared currently emits Linux ELF64 shared objects only");
  if (g_emit_dll && !g_windows_target)
    die_fmt("--emit-dll requires --target windows");
  if (g_object_module_name && !g_emit_object)
    die_fmt("--module requires --emit-object");
  if (strcmp(mode, "link") == 0) {
    if (nlink_inputs == 0) die_fmt("link expects at least one object file");
    const char *link_out = output ? output : "a.out";
    ensure_parent_dirs(link_out);
    link_objects(link_inputs, nlink_inputs, link_out);
    return 0;
  }
  if (strcmp(mode, "ar") == 0) {
    if (nlink_inputs == 0) die_fmt("ar expects at least one object file");
    const char *ar_out = output ? output : "lib.a";
    ensure_parent_dirs(ar_out);
    write_ar_archive(ar_out, link_inputs, nlink_inputs);
    return 0;
  }
  if (strcmp(mode, "lib") == 0) {
    if (nlib_inputs == 0) die_fmt("lib expects at least one module source file");
    const char *lib_out = output ? output : "library.cripslib";
    ensure_parent_dirs(lib_out);
    pack_library(lib_out, lib_inputs, nlib_inputs);
    return 0;
  }
  if (strcmp(mode, "embed-stdlib") == 0) {
    if (!input) die_fmt("embed-stdlib expects a library archive");
    const char *inc_out = output ? output : "stdlib_embed.inc";
    ensure_parent_dirs(inc_out);
    write_stdlib_embed_include(input, inc_out);
    return 0;
  }
  if (!input) { usage(stderr); return 2; }
  if (g_windows_target && strcmp(mode, "run") == 0)
    die_fmt("run mode is not available for cross-compiled Windows output");
  g_cli_lib_dirs = lib_dirs;
  g_n_cli_lib_dirs = nlib_dirs;
  if (strcmp(mode, "check") == 0) {
    /* load lib dirs via hack: set after g_prog? handled below by compile_program? */
  }
  char *default_out = NULL;
  if (strcmp(mode, "check") == 0) {
    return compile_program(input, NULL, 1);
  }
  if (!output) {
    size_t n = strlen(input);
    if (n > 6 && !strcmp(input + n - 6, ".crips")) {
      default_out = xstrndup(input, n - 6);
      if (g_windows_target || g_emit_object || g_emit_shared) {
        Buf wb = {0};
        buf_puts(&wb, default_out);
        buf_puts(&wb, g_emit_dll ? ".dll" :
                        (g_emit_shared ? ".so" : (g_emit_object ? ".o" : ".exe")));
        free(default_out);
        default_out = buf_take(&wb);
      }
      output = default_out;
    } else {
      default_out = xstrdup(input);
      Buf b = {0};
      buf_puts(&b, default_out);
      buf_puts(&b, ".out");
      free(default_out);
      default_out = buf_take(&b);
      output = default_out;
    }
  }
  if (strcmp(mode, "run") == 0) {
    Buf b = {0};
    const char *base = strrchr(input, '/');
    base = base ? base + 1 : input;
    mkdir(".crips-build", 0755);
    buf_puts(&b, ".crips-build/");
    buf_puts(&b, base);
    size_t l = b.len;
    if (l > 6 && !strcmp(b.data + l - 6, ".crips")) b.len -= 6;
    ensure_parent_dirs(b.data);
    char *run_path = buf_take(&b);
    /* Pass --lib before compiling (currently lib dirs resolved from cwd). */
    compile_program(input, run_path, 0);
    pid_t pid = fork();
    if (pid < 0) die_fmt("fork failed");
    if (pid == 0) {
      char *args2[2];
      args2[0] = run_path;
      args2[1] = NULL;
      execv(run_path, args2);
      _exit(127);
    }
    int status = 0;
    waitpid(pid, &status, 0);
    free(run_path);
    if (WIFEXITED(status)) return WEXITSTATUS(status);
    return 1;
  }
  ensure_parent_dirs(output);
  int rc = compile_program(input, output, 0);
  free(default_out);
  (void)lib_dirs; (void)nlib_dirs;
  return rc;
}
