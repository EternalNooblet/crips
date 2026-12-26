#include <stdint.h>
#include <stddef.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdbool.h>
#include <errno.h>
#include <math.h>
#include <pthread.h>
#include <stdatomic.h>
#include <time.h>
#include <unistd.h>
#include <sys/socket.h>
#include <netdb.h>
#include <netinet/in.h>
#include <arpa/inet.h>
#include <fcntl.h>
#include <poll.h>
#include <sys/stat.h>

typedef struct crips_task crips_task;
typedef float crips_F32x4 __attribute__((vector_size(16)));
typedef double crips_F64x2 __attribute__((vector_size(16)));
typedef int32_t crips_I32x4 __attribute__((vector_size(16)));
typedef int64_t crips_I64x2 __attribute__((vector_size(16)));
typedef uint8_t crips_U8x16 __attribute__((vector_size(16)));
typedef float crips_F32x8 __attribute__((vector_size(32)));
typedef double crips_F64x4 __attribute__((vector_size(32)));
typedef int32_t crips_I32x8 __attribute__((vector_size(32)));
typedef int64_t crips_I64x4 __attribute__((vector_size(32)));
typedef uint8_t crips_U8x32 __attribute__((vector_size(32)));
typedef struct { const char* p; size_t len; int ascii; } crips_str;
typedef struct { uint8_t* p; size_t len; } crips_bytes;
typedef struct { int64_t start; int64_t end; } crips_range;
typedef struct { void* data; size_t len; size_t cap; size_t esz; } CL_List;
typedef struct { void* fn; void* env; } crips_cl;
typedef struct { int64_t tag; void* data; void* origin; } crips_any;

/* ---- tracked allocation registry: all runtime/temporary allocations are
   released by runtime cleanup at exit, while early releases unlink/free. ---- */
typedef struct crips_mem_node {
    struct crips_mem_node* prev;
    struct crips_mem_node* next;
} crips_mem_node;

static crips_mem_node* crips_mem_head = NULL;
static pthread_mutex_t crips_mem_mu = PTHREAD_MUTEX_INITIALIZER;
static pthread_once_t crips_cleanup_once = PTHREAD_ONCE_INIT;

static void crips_sched_shutdown(void);

static void crips_runtime_cleanup(void) {
    crips_sched_shutdown();
    for (;;) {
        pthread_mutex_lock(&crips_mem_mu);
        crips_mem_node* node = crips_mem_head;
        if (node) crips_mem_head = node->next;
        pthread_mutex_unlock(&crips_mem_mu);
        if (!node) break;
        free(node);
    }
}

static void crips_cleanup_init(void) {
    atexit(crips_runtime_cleanup);
}

static void* crips_xmalloc(size_t n) {
    pthread_once(&crips_cleanup_once, crips_cleanup_init);
    crips_mem_node* node = (crips_mem_node*)malloc(sizeof(crips_mem_node) + n);
    if (!node) {
        fprintf(stderr, "panic: out of memory\n");
        fflush(stderr);
        abort();
    }
    pthread_mutex_lock(&crips_mem_mu);
    node->prev = NULL;
    node->next = crips_mem_head;
    if (crips_mem_head) crips_mem_head->prev = node;
    crips_mem_head = node;
    pthread_mutex_unlock(&crips_mem_mu);
    return (void*)(node + 1);
}

static void* crips_xcalloc(size_t count, size_t n) {
    size_t total = count * n;
    if (n && count > ((size_t)-1) / n) {
        fprintf(stderr, "panic: out of memory\n");
        abort();
    }
    void* p = crips_xmalloc(total);
    if (total) memset(p, 0, total);
    return p;
}

static void* crips_xrealloc(void* p, size_t n) {
    if (!p) return crips_xmalloc(n);
    pthread_mutex_lock(&crips_mem_mu);
    crips_mem_node* node = ((crips_mem_node*)p) - 1;
    crips_mem_node* nn = (crips_mem_node*)realloc(node, sizeof(crips_mem_node) + n);
    if (!nn) {
        pthread_mutex_unlock(&crips_mem_mu);
        fprintf(stderr, "panic: out of memory\n");
        abort();
    }
    if (nn->prev) nn->prev->next = nn;
    else crips_mem_head = nn;
    if (nn->next) nn->next->prev = nn;
    pthread_mutex_unlock(&crips_mem_mu);
    return (void*)(nn + 1);
}

static void crips_xfree(void* p) {
    if (!p) return;
    crips_mem_node* node = ((crips_mem_node*)p) - 1;
    pthread_mutex_lock(&crips_mem_mu);
    if (node->prev) node->prev->next = node->next;
    else crips_mem_head = node->next;
    if (node->next) node->next->prev = node->prev;
    pthread_mutex_unlock(&crips_mem_mu);
    free(node);
}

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

/* ---- cancellation tokens ---- */
typedef struct crips_cancel_token {
    _Atomic int64_t refs;
    _Atomic int cancelled;
    struct crips_cancel_token* parent;
} crips_cancel_token;

static crips_cancel_token* crips_token_new(crips_cancel_token* parent) {
    crips_cancel_token* t = (crips_cancel_token*)crips_xcalloc(1, sizeof(crips_cancel_token));
    atomic_init(&t->refs, 1);
    atomic_init(&t->cancelled, 0);
    t->parent = parent;
    if (parent) atomic_fetch_add(&parent->refs, 1);
    return t;
}
static void crips_token_retain(crips_cancel_token* t) {
    if (t) atomic_fetch_add(&t->refs, 1);
}
static void crips_token_release(crips_cancel_token* t) {
    while (t) {
        if (atomic_fetch_sub(&t->refs, 1) != 1) return;
        crips_cancel_token* p = t->parent;
        crips_xfree(t);
        t = p;
    }
}
static bool crips_token_request(crips_cancel_token* t) {
    if (t) atomic_store(&t->cancelled, 1);
    return true;
}
static bool crips_token_is_cancelled(crips_cancel_token* t) {
    for (crips_cancel_token* cur = t; cur; cur = cur->parent) {
        if (atomic_load(&cur->cancelled)) return true;
    }
    return false;
}
static crips_cancel_token* crips_root_token_impl = NULL;
static pthread_mutex_t crips_root_token_mu = PTHREAD_MUTEX_INITIALIZER;
static crips_cancel_token* crips_root_token(void) {
    pthread_mutex_lock(&crips_root_token_mu);
    if (!crips_root_token_impl) crips_root_token_impl = crips_token_new(NULL);
    crips_cancel_token* t = crips_root_token_impl;
    pthread_mutex_unlock(&crips_root_token_mu);
    return t;
}
static void crips_reset_test_state(void) {
    pthread_mutex_lock(&crips_root_token_mu);
    crips_root_token_impl = crips_token_new(NULL);
    pthread_mutex_unlock(&crips_root_token_mu);
}

/* ---- work-stealing task pool ---- */
#define CRIPS_MAX_WORKERS 16

struct crips_task {
    void* (*fn)(void*);
    void* arg;
    void (*arg_drop)(void*);
    void* result;
    crips_cancel_token* token;
    int done;
    int joined;
    pthread_mutex_t mu;
    pthread_cond_t cv;
};

typedef struct {
    crips_task** items;
    size_t head;
    size_t len;
    size_t cap;
} crips_deque;

typedef struct {
    pthread_t th;
    int id;
    crips_deque dq;
    pthread_mutex_t mu;
} crips_worker;

static crips_worker crips_workers[CRIPS_MAX_WORKERS];
static int crips_worker_count = 0;
static int crips_sched_started = 0;
static _Atomic int crips_sched_stopping = 0;
static _Atomic int crips_pending_tasks = 0;
static crips_deque crips_injector;
static pthread_mutex_t crips_injector_mu = PTHREAD_MUTEX_INITIALIZER;
static pthread_mutex_t crips_sched_mu = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t crips_sched_cv = PTHREAD_COND_INITIALIZER;
static pthread_once_t crips_sched_once = PTHREAD_ONCE_INIT;
static __thread int crips_tls_worker = -1;
static __thread crips_task* crips_tls_task = NULL;

static crips_cancel_token* crips_task_current_token(void) {
    if (crips_tls_task && crips_tls_task->token) return crips_tls_task->token;
    return crips_root_token();
}

static void crips_deque_grow(crips_deque* d) {
    if (d->head > 0) {
        if (d->len) memmove(d->items, d->items + d->head, d->len * sizeof(crips_task*));
        d->head = 0;
    }
    if (d->len < d->cap) return;
    size_t nc = d->cap ? d->cap * 2 : 8;
    d->items = (crips_task**)crips_xrealloc(d->items, nc * sizeof(crips_task*));
    d->cap = nc;
}

static void crips_deque_push_tail(crips_deque* d, crips_task* t) {
    crips_deque_grow(d);
    d->items[d->head + d->len] = t;
    d->len++;
}

static crips_task* crips_deque_pop_tail(crips_deque* d) {
    if (d->len == 0) return NULL;
    d->len--;
    crips_task* t = d->items[d->head + d->len];
    if (d->len == 0) d->head = 0;
    return t;
}

static crips_task* crips_deque_pop_head(crips_deque* d) {
    if (d->len == 0) return NULL;
    crips_task* t = d->items[d->head];
    d->head++;
    d->len--;
    if (d->len == 0) d->head = 0;
    return t;
}

static int crips_sched_has_work(void) {
    pthread_mutex_lock(&crips_injector_mu);
    int has = crips_injector.len > 0;
    pthread_mutex_unlock(&crips_injector_mu);
    if (has) return 1;
    for (int i = 0; i < crips_worker_count; i++) {
        pthread_mutex_lock(&crips_workers[i].mu);
        has = crips_workers[i].dq.len > 0;
        pthread_mutex_unlock(&crips_workers[i].mu);
        if (has) return 1;
    }
    return 0;
}

static crips_task* crips_sched_take(int me) {
    if (me >= 0 && me < crips_worker_count) {
        pthread_mutex_lock(&crips_workers[me].mu);
        crips_task* t = crips_deque_pop_tail(&crips_workers[me].dq);
        pthread_mutex_unlock(&crips_workers[me].mu);
        if (t) return t;
    }
    if (crips_worker_count > 0) {
        int start = me >= 0 ? me : 0;
        for (int off = 1; off < crips_worker_count; off++) {
            int victim = (start + off) % crips_worker_count;
            pthread_mutex_lock(&crips_workers[victim].mu);
            crips_task* t = crips_deque_pop_head(&crips_workers[victim].dq);
            pthread_mutex_unlock(&crips_workers[victim].mu);
            if (t) return t;
        }
        if (me >= 0 && me < crips_worker_count) {
            pthread_mutex_lock(&crips_workers[me].mu);
            crips_task* t = crips_deque_pop_head(&crips_workers[me].dq);
            pthread_mutex_unlock(&crips_workers[me].mu);
            if (t) return t;
        }
    }
    pthread_mutex_lock(&crips_injector_mu);
    crips_task* t = crips_deque_pop_head(&crips_injector);
    pthread_mutex_unlock(&crips_injector_mu);
    return t;
}

static void crips_task_run(crips_task* t) {
    void* r = NULL;
    crips_task* prev_task = crips_tls_task;
    crips_tls_task = t;
    if (t->fn) r = t->fn(t->arg);
    crips_tls_task = prev_task;
    if (t->arg_drop && t->arg) {
        void* a = t->arg;
        t->arg = NULL;
        t->arg_drop(a);
    }
    pthread_mutex_lock(&t->mu);
    t->result = r;
    t->done = 1;
    pthread_cond_broadcast(&t->cv);
    pthread_mutex_unlock(&t->mu);
    atomic_fetch_sub(&crips_pending_tasks, 1);
    pthread_mutex_lock(&crips_sched_mu);
    pthread_cond_broadcast(&crips_sched_cv);
    pthread_mutex_unlock(&crips_sched_mu);
}

static void* crips_worker_main(void* arg) {
    crips_worker* w = (crips_worker*)arg;
    crips_tls_worker = w->id;
    for (;;) {
        crips_task* t = crips_sched_take(w->id);
        if (t) {
            crips_task_run(t);
            continue;
        }
        pthread_mutex_lock(&crips_sched_mu);
        if (atomic_load(&crips_sched_stopping)) {
            pthread_mutex_unlock(&crips_sched_mu);
            return NULL;
        }
        if (crips_sched_has_work()) {
            pthread_mutex_unlock(&crips_sched_mu);
            continue;
        }
        pthread_cond_wait(&crips_sched_cv, &crips_sched_mu);
        pthread_mutex_unlock(&crips_sched_mu);
    }
}

static void crips_sched_init(void) {
    int n = 0;
    const char* env = getenv("CRIPS_WORKERS");
    if (env && *env) {
        char* end = NULL;
        long v = strtol(env, &end, 10);
        if (end && *end == 0 && v >= 1 && v <= CRIPS_MAX_WORKERS) n = (int)v;
    }
    if (n <= 0) {
        long c = sysconf(_SC_NPROCESSORS_ONLN);
        if (c < 1) c = 1;
        if (c > CRIPS_MAX_WORKERS) c = CRIPS_MAX_WORKERS;
        n = (int)c;
    }
    crips_worker_count = n;
    atomic_store(&crips_sched_stopping, 0);
    atomic_store(&crips_pending_tasks, 0);
    for (int i = 0; i < n; i++) {
        crips_workers[i].id = i;
        pthread_mutex_init(&crips_workers[i].mu, NULL);
    }
    for (int i = 0; i < n; i++) {
        if (pthread_create(&crips_workers[i].th, NULL, crips_worker_main, &crips_workers[i]) != 0)
            crips_panic("failed to start scheduler worker");
    }
    pthread_mutex_lock(&crips_sched_mu);
    crips_sched_started = 1;
    pthread_mutex_unlock(&crips_sched_mu);
}

static void crips_sched_ensure(void) {
    pthread_once(&crips_sched_once, crips_sched_init);
}

static crips_task* crips_task_spawn(void* (*fn)(void*), void* arg, void (*arg_drop)(void*)) {
    crips_sched_ensure();
    crips_task* t = (crips_task*)crips_xcalloc(1, sizeof(crips_task));
    t->fn = fn;
    t->arg = arg;
    t->arg_drop = arg_drop;
    t->result = NULL;
    t->token = crips_token_new(crips_task_current_token());
    t->done = 0;
    t->joined = 0;
    pthread_mutex_init(&t->mu, NULL);
    pthread_cond_init(&t->cv, NULL);
    atomic_fetch_add(&crips_pending_tasks, 1);
    int me = crips_tls_worker;
    if (me >= 0 && me < crips_worker_count) {
        pthread_mutex_lock(&crips_workers[me].mu);
        crips_deque_push_tail(&crips_workers[me].dq, t);
        pthread_mutex_unlock(&crips_workers[me].mu);
    } else {
        pthread_mutex_lock(&crips_injector_mu);
        crips_deque_push_tail(&crips_injector, t);
        pthread_mutex_unlock(&crips_injector_mu);
    }
    pthread_mutex_lock(&crips_sched_mu);
    pthread_cond_broadcast(&crips_sched_cv);
    pthread_mutex_unlock(&crips_sched_mu);
    return t;
}

static void* crips_task_await(crips_task* t) {
    if (!t) return NULL;
    for (;;) {
        pthread_mutex_lock(&t->mu);
        if (t->done) {
            if (t->joined) {
                t->result = NULL;
                pthread_mutex_unlock(&t->mu);
                return NULL;
            }
            t->joined = 1;
            void* r = t->result;
            t->result = NULL;
            pthread_mutex_unlock(&t->mu);
            return r;
        }
        int me = crips_tls_worker;
        pthread_mutex_unlock(&t->mu);
        if (me >= 0) {
            crips_task* w = crips_sched_take(me);
            if (w) {
                crips_task_run(w);
                continue;
            }
        }
        pthread_mutex_lock(&t->mu);
        if (!t->done) {
            if (me >= 0) {
                struct timespec ts;
                clock_gettime(CLOCK_REALTIME, &ts);
                ts.tv_nsec += 1000000L;
                if (ts.tv_nsec >= 1000000000L) {
                    ts.tv_sec++;
                    ts.tv_nsec -= 1000000000L;
                }
                pthread_cond_timedwait(&t->cv, &t->mu, &ts);
            } else {
                pthread_cond_wait(&t->cv, &t->mu);
            }
        }
        pthread_mutex_unlock(&t->mu);
    }
}

typedef struct { crips_task* t; int active; } crips_task_guard;
static void crips_task_guard_cleanup(crips_task_guard* g) {
    if (!g || !g->active || !g->t) return;
    g->active = 0;
    crips_task* t = g->t;
    g->t = NULL;
    void* r = crips_task_await(t);
    if (r) crips_xfree(r);
}

static void crips_sched_shutdown(void) {
    if (!crips_sched_started) return;
    pthread_mutex_lock(&crips_sched_mu);
    if (!crips_sched_started || atomic_load(&crips_sched_stopping)) {
        pthread_mutex_unlock(&crips_sched_mu);
        return;
    }
    pthread_mutex_unlock(&crips_sched_mu);
    for (;;) {
        if (atomic_load(&crips_pending_tasks) == 0) break;
        crips_task* t = crips_sched_take(-1);
        if (t) {
            crips_task_run(t);
            continue;
        }
        pthread_mutex_lock(&crips_sched_mu);
        if (atomic_load(&crips_pending_tasks) == 0) {
            pthread_mutex_unlock(&crips_sched_mu);
            break;
        }
        if (crips_sched_has_work()) {
            pthread_mutex_unlock(&crips_sched_mu);
            continue;
        }
        pthread_cond_wait(&crips_sched_cv, &crips_sched_mu);
        pthread_mutex_unlock(&crips_sched_mu);
    }
    pthread_mutex_lock(&crips_sched_mu);
    atomic_store(&crips_sched_stopping, 1);
    pthread_cond_broadcast(&crips_sched_cv);
    pthread_mutex_unlock(&crips_sched_mu);
    for (int i = 0; i < crips_worker_count; i++) pthread_join(crips_workers[i].th, NULL);
    for (int i = 0; i < crips_worker_count; i++) {
        if (crips_workers[i].dq.items) {
            crips_xfree(crips_workers[i].dq.items);
            crips_workers[i].dq.items = NULL;
        }
        crips_workers[i].dq.head = 0;
        crips_workers[i].dq.len = 0;
        crips_workers[i].dq.cap = 0;
        pthread_mutex_destroy(&crips_workers[i].mu);
    }
    if (crips_injector.items) {
        crips_xfree(crips_injector.items);
        crips_injector.items = NULL;
    }
    crips_injector.head = 0;
    crips_injector.len = 0;
    crips_injector.cap = 0;
}

/* ---- shared mutable cells: atomic refcount + recursive mutex for value R/W ---- */
typedef struct {
    _Atomic long rc;
    pthread_mutex_t mu;
    void (*drop)(void*);
} crips_cell_hdr;

static void* crips_cell_alloc_drop(size_t sz, void (*drop)(void*)) {
    crips_cell_hdr* h = (crips_cell_hdr*)crips_xcalloc(1, sizeof(crips_cell_hdr) + sz);
    atomic_init(&h->rc, 1);
    h->drop = drop;
    pthread_mutexattr_t attr;
    pthread_mutexattr_init(&attr);
    pthread_mutexattr_settype(&attr, PTHREAD_MUTEX_RECURSIVE);
    pthread_mutex_init(&h->mu, &attr);
    pthread_mutexattr_destroy(&attr);
    return (void*)(h + 1);
}

static void* crips_cell_alloc(size_t sz) {
    return crips_cell_alloc_drop(sz, NULL);
}

static void* crips_cell_retain(void* p) {
    if (!p) return p;
    crips_cell_hdr* h = ((crips_cell_hdr*)p) - 1;
    atomic_fetch_add_explicit(&h->rc, 1, memory_order_relaxed);
    return p;
}

static void crips_cell_lock(void* p) {
    if (!p) return;
    crips_cell_hdr* h = ((crips_cell_hdr*)p) - 1;
    pthread_mutex_lock(&h->mu);
}

static void crips_cell_unlock(void* p) {
    if (!p) return;
    crips_cell_hdr* h = ((crips_cell_hdr*)p) - 1;
    pthread_mutex_unlock(&h->mu);
}

static void crips_cell_release(void* p) {
    if (!p) return;
    crips_cell_hdr* h = ((crips_cell_hdr*)p) - 1;
    long old = atomic_fetch_sub_explicit(&h->rc, 1, memory_order_acq_rel);
    if (old == 1) {
        if (h->drop) h->drop(p);
        pthread_mutex_destroy(&h->mu);
        crips_xfree(h);
    }
}

typedef struct { void** slot; } crips_cell_guard;
static void crips_cell_guard_cleanup(crips_cell_guard* g) {
    if (g && g->slot && *g->slot) {
        void* p = *g->slot;
        *g->slot = NULL;
        crips_cell_release(p);
    }
}

/* ---- refcounted closure environments ---- */
typedef struct {
    _Atomic long rc;
    void (*drop)(void*);
} crips_cl_hdr;

static void* crips_cl_env_alloc(size_t sz, void (*drop)(void*)) {
    crips_cl_hdr* h = (crips_cl_hdr*)crips_xcalloc(1, sizeof(crips_cl_hdr) + sz);
    atomic_init(&h->rc, 1);
    h->drop = drop;
    return (void*)(h + 1);
}

static crips_cl crips_cl_retain(crips_cl c) {
    if (c.env) {
        crips_cl_hdr* h = ((crips_cl_hdr*)c.env) - 1;
        atomic_fetch_add_explicit(&h->rc, 1, memory_order_relaxed);
    }
    return c;
}

static void crips_cl_release(crips_cl c) {
    if (!c.env) return;
    crips_cl_hdr* h = ((crips_cl_hdr*)c.env) - 1;
    long old = atomic_fetch_sub_explicit(&h->rc, 1, memory_order_acq_rel);
    if (old == 1) {
        if (h->drop) h->drop(c.env);
        crips_xfree(h);
    }
}

static void crips_cl_local_release(crips_cl* c) {
    if (!c) return;
    crips_cl v = *c;
    c->fn = NULL;
    c->env = NULL;
    crips_cl_release(v);
}

static void crips_cell_drop_cl(void* p) {
    if (!p) return;
    crips_cl_release(*(crips_cl*)p);
}

static void* crips_cell_alloc_cl(size_t sz) {
    return crips_cell_alloc_drop(sz, crips_cell_drop_cl);
}

static inline __attribute__((always_inline)) CL_List CL_List_new(size_t esz) {
    CL_List l;
    l.data = NULL;
    l.len = 0;
    l.cap = 0;
    l.esz = esz;
    return l;
}

static inline __attribute__((always_inline)) void CL_List_push(CL_List* l, const void* v) {
    if (l->len == l->cap) {
        size_t nc = l->cap ? l->cap * 2 : 8;
        void* nd = crips_xrealloc(l->data, nc * l->esz);
        if (!nd) crips_panic("out of memory");
        l->data = nd;
        l->cap = nc;
    }
    memcpy((char*)l->data + l->len * l->esz, v, l->esz);
    l->len++;
}

static inline __attribute__((always_inline)) void* CL_List_at(CL_List l, int64_t i) {
    if (i < 0 || (size_t)i >= l.len) crips_panic("list index out of bounds");
    return (char*)l.data + (size_t)i * l.esz;
}

static inline __attribute__((always_inline)) void CL_List_set(CL_List* l, int64_t i, const void* v) {
    if (i < 0 || (size_t)i >= l->len) crips_panic("list index out of bounds");
    memcpy((char*)l->data + (size_t)i * l->esz, v, l->esz);
}

static inline __attribute__((always_inline)) void* CL_List_pop(CL_List* l) {
    if (l->len == 0) crips_panic("pop on empty list");
    l->len--;
    return (char*)l->data + l->len * l->esz;
}

static inline __attribute__((always_inline)) void CL_List_clear(CL_List* l) { l->len = 0; }

static CL_List CL_List_clone(CL_List l) {
    CL_List r = CL_List_new(l.esz);
    if (l.len) {
        r.data = crips_xmalloc(l.len * l.esz);
        if (!r.data) crips_panic("out of memory");
        memcpy(r.data, l.data, l.len * l.esz);
        r.len = l.len;
        r.cap = l.len;
    }
    return r;
}

static crips_cl crips_cl_list_at(CL_List l, int64_t i) {
    crips_cl c = *(crips_cl*)CL_List_at(l, i);
    return crips_cl_retain(c);
}

static void crips_cl_list_push(CL_List* l, crips_cl c) {
    CL_List_push(l, &c);
}

static crips_cl crips_cl_list_pop(CL_List* l) {
    crips_cl* p = (crips_cl*)CL_List_pop(l);
    return *p;
}

static void crips_cl_list_set(CL_List* l, int64_t i, crips_cl c) {
    crips_cl* slot = (crips_cl*)CL_List_at(*l, i);
    crips_cl_release(*slot);
    *slot = c;
}

static void crips_cl_list_clear(CL_List* l) {
    for (size_t i = 0; i < l->len; i++) {
        crips_cl_release(*(crips_cl*)CL_List_at(*l, (int64_t)i));
    }
    CL_List_clear(l);
}

static CL_List crips_cl_list_clone(CL_List l) {
    CL_List r = CL_List_new(sizeof(crips_cl));
    for (size_t i = 0; i < l.len; i++) {
        crips_cl c = crips_cl_retain(*(crips_cl*)CL_List_at(l, (int64_t)i));
        CL_List_push(&r, &c);
    }
    return r;
}

static int crips_str_is_ascii(const char* p, size_t len) {
    for (size_t i = 0; i < len; i++) if ((unsigned char)p[i] >= 0x80) return 0;
    return 1;
}

static crips_str crips_str_lit(const char* p, size_t len) {
    crips_str s = { p, len, crips_str_is_ascii(p, len) };
    return s;
}

static crips_str crips_str_empty(void) {
    crips_str s = { "", 0, 1 };
    return s;
}

static crips_str crips_str_concat(crips_str a, crips_str b) {
    char* p = (char*)crips_xmalloc(a.len + b.len + 1);
    if (!p) crips_panic("out of memory");
    if (a.len) memcpy(p, a.p, a.len);
    if (b.len) memcpy(p + a.len, b.p, b.len);
    p[a.len + b.len] = 0;
    crips_str s = { p, a.len + b.len, a.ascii && b.ascii };
    return s;
}

static crips_str crips_str_concat_many(const crips_str* arr, size_t n) {
    size_t total = 0;
    int ascii = 1;
    for (size_t i = 0; i < n; i++) {
        total += arr[i].len;
        if (!arr[i].ascii) ascii = 0;
    }
    char* p = (char*)crips_xmalloc(total + 1);
    if (!p) crips_panic("out of memory");
    size_t at = 0;
    for (size_t i = 0; i < n; i++) {
        if (arr[i].len) memcpy(p + at, arr[i].p, arr[i].len);
        at += arr[i].len;
    }
    p[total] = 0;
    crips_str s = { p, total, ascii };
    return s;
}

static crips_str crips_read_text_panic(crips_str path) {
    int ok = 0;
    crips_bytes b = crips_read_file(path, &ok);
    if (!ok) crips_panic("cannot read file");
    crips_str s = { (const char*)b.p, b.len, crips_str_is_ascii((const char*)b.p, b.len) };
    return s;
}

static int crips_write_text(crips_str path, crips_str content) {
    return crips_write_file(path, content);
}

static int64_t crips_system(crips_str cmd) {
    char* p = (char*)crips_xmalloc(cmd.len + 1);
    if (!p) crips_panic("out of memory");
    memcpy(p, cmd.p, cmd.len);
    p[cmd.len] = 0;
    int r = system(p);
    crips_xfree(p);
    return (int64_t)r;
}

static crips_str crips_str_from_cstr(const char* c) {
    crips_str s = { c, strlen(c) };
    return s;
}

static crips_str crips_str_from_cstr_opt(const char* c) {
    if (!c) return crips_str_lit("", 0);
    crips_str s = { c, strlen(c) };
    return s;
}

static char* crips_to_cstr(crips_str s) {
    char* p = (char*)crips_xmalloc(s.len + 1);
    if (!p) crips_panic("out of memory");
    if (s.len) memcpy(p, s.p, s.len);
    p[s.len] = 0;
    return p;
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
    char* p = (char*)crips_xmalloc(32);
    if (!p) crips_panic("out of memory");
    int n = snprintf(p, 32, "%lld", (long long)x);
    crips_str s = { p, (size_t)n };
    return s;
}

static crips_str crips_u64_to_str(uint64_t x) {
    char* p = (char*)crips_xmalloc(32);
    if (!p) crips_panic("out of memory");
    int n = snprintf(p, 32, "%llu", (unsigned long long)x);
    crips_str s = { p, (size_t)n };
    return s;
}

static crips_str crips_f64_to_str(double x) {
    char* p = (char*)crips_xmalloc(64);
    if (!p) crips_panic("out of memory");
    int n = snprintf(p, 64, "%.15g", x);
    crips_str s = { p, (size_t)n };
    return s;
}

static crips_str crips_bool_to_str(bool b) {
    return b ? crips_str_lit("true", 4) : crips_str_lit("false", 5);
}

static crips_str crips_char_to_str(uint32_t c) {
    char* p = (char*)crips_xmalloc(8);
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
    if (s.ascii) return (int64_t)s.len;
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
    if (s.ascii) {
        if ((size_t)idx > s.len) crips_panic("text index out of bounds");
        return (size_t)idx;
    }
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
    crips_str r = { s.p + a, b - a, s.ascii };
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
    uint8_t* p = (uint8_t*)crips_xcalloc((size_t)(n > 0 ? n : 1), 1);
    if (!p) crips_panic("out of memory");
    crips_bytes b = { p, (size_t)n };
    return b;
}

static crips_bytes crips_bytes_filled(int64_t n, uint8_t v) {
    if (n < 0) crips_panic("negative bytes length");
    uint8_t* p = (uint8_t*)crips_xmalloc((size_t)(n > 0 ? n : 1));
    if (!p) crips_panic("out of memory");
    if (n > 0) memset(p, v, (size_t)n);
    crips_bytes b = { p, (size_t)n };
    return b;
}

static crips_bytes crips_bytes_from_lit(const uint8_t* p, size_t len) {
    uint8_t* q = (uint8_t*)crips_xmalloc(len ? len : 1);
    if (!q) crips_panic("out of memory");
    if (len) memcpy(q, p, len);
    crips_bytes b = { q, len };
    return b;
}

static crips_str crips_bytes_to_text(crips_bytes b) {
    crips_str s = { (const char*)b.p, b.len };
    return s;
}

typedef struct CL_Arr {
    void* data;
    size_t len;
    size_t esz;
    void (*elem_drop)(void*);
} CL_Arr;

static CL_Arr* crips_arr_new(size_t len, size_t esz, void (*drop)(void*)) {
    CL_Arr* a = (CL_Arr*)crips_xcalloc(1, sizeof(CL_Arr));
    a->len = len;
    a->esz = esz;
    a->elem_drop = drop;
    a->data = crips_xcalloc(len ? len : 1, esz ? esz : 1);
    return a;
}

static void* crips_arr_at(CL_Arr* a, int64_t i) {
    if (!a || i < 0 || (size_t)i >= a->len) crips_panic("array index out of bounds");
    return (char*)a->data + (size_t)i * a->esz;
}

static CL_Arr* crips_arr_clone(CL_Arr* a) {
    if (!a) return NULL;
    CL_Arr* n = crips_arr_new(a->len, a->esz, a->elem_drop);
    if (a->len) memcpy(n->data, a->data, a->len * a->esz);
    return n;
}

static void crips_arr_release(CL_Arr** pp) {
    if (!pp || !*pp) return;
    CL_Arr* a = *pp;
    *pp = NULL;
    if (a->elem_drop) {
        for (size_t i = 0; i < a->len; i++)
            a->elem_drop((char*)a->data + i * a->esz);
    }
    crips_xfree(a->data);
    crips_xfree(a);
}

/* ---- generic compiler-native smart pointers and boxes ---- */
typedef struct CL_Shared {
    _Atomic int64_t strong;
    _Atomic int64_t weak;
    void* value;
    void (*drop)(void*);
} CL_Shared;
typedef struct CL_Cell {
    _Atomic int64_t refs;
    int64_t borrowing;
    int64_t writing;
    void* value;
    void (*drop)(void*);
} CL_Cell;
typedef struct CL_Arena {
    void* data;
    size_t len;
    size_t cap;
    size_t esz;
    void (*drop)(void*);
} CL_Arena;
typedef struct CL_Box {
    void* ptr;
    void (*drop)(void*);
} CL_Box;

static CL_Shared* crips_shared_new_raw(void* value, void (*drop)(void*)) {
    CL_Shared* p = (CL_Shared*)crips_xcalloc(1, sizeof(CL_Shared));
    atomic_init(&p->strong, 1);
    atomic_init(&p->weak, 0);
    p->value = value;
    p->drop = drop;
    return p;
}
static CL_Shared* crips_shared_retain(CL_Shared* p) {
    if (p) atomic_fetch_add(&p->strong, 1);
    return p;
}
static CL_Shared* crips_weak_retain(CL_Shared* p) {
    if (p) atomic_fetch_add(&p->weak, 1);
    return p;
}
static int crips_shared_try_upgrade(CL_Shared* p) {
    if (!p) return 0;
    int64_t cur = atomic_load(&p->strong);
    while (cur > 0) {
        if (atomic_compare_exchange_weak(&p->strong, &cur, cur + 1)) return 1;
    }
    return 0;
}
static void crips_shared_drop_ptr(CL_Shared** pp) {
    if (!pp || !*pp) return;
    CL_Shared* p = *pp;
    *pp = NULL;
    if (atomic_fetch_sub(&p->strong, 1) == 1) {
        if (p->drop && p->value) p->drop(p->value);
        if (p->value) { crips_xfree(p->value); p->value = NULL; }
        if (atomic_load(&p->weak) == 0) crips_xfree(p);
    }
}
static void crips_weak_drop_ptr(CL_Shared** pp) {
    if (!pp || !*pp) return;
    CL_Shared* p = *pp;
    *pp = NULL;
    if (atomic_fetch_sub(&p->weak, 1) == 1 && atomic_load(&p->strong) == 0) crips_xfree(p);
}
static int64_t crips_shared_strong(CL_Shared* p) { return p ? atomic_load(&p->strong) : 0; }
static int64_t crips_shared_weak(CL_Shared* p) { return p ? atomic_load(&p->weak) : 0; }

static CL_Cell* crips_cell_new_raw(void* value, void (*drop)(void*)) {
    CL_Cell* p = (CL_Cell*)crips_xcalloc(1, sizeof(CL_Cell));
    atomic_init(&p->refs, 1);
    p->borrowing = 0;
    p->writing = 0;
    p->value = value;
    p->drop = drop;
    return p;
}
static CL_Cell* crips_clcell_retain(CL_Cell* p) {
    if (p) atomic_fetch_add(&p->refs, 1);
    return p;
}
static void crips_cell_drop_ptr(CL_Cell** pp) {
    if (!pp || !*pp) return;
    CL_Cell* p = *pp;
    *pp = NULL;
    if (atomic_fetch_sub(&p->refs, 1) == 1) {
        if (p->drop && p->value) p->drop(p->value);
        if (p->value) crips_xfree(p->value);
        crips_xfree(p);
    }
}

static CL_Arena* crips_arena_new_raw(size_t esz, void (*drop)(void*)) {
    CL_Arena* a = (CL_Arena*)crips_xcalloc(1, sizeof(CL_Arena));
    a->esz = esz;
    a->drop = drop;
    return a;
}
static int64_t crips_arena_push_raw(CL_Arena* a, void* val, size_t esz, void (*drop)(void*)) {
    if (!a) crips_panic("null Arena");
    if (a->esz == 0) a->esz = esz;
    if (!a->drop) a->drop = drop;
    if (a->len == a->cap) {
        size_t nc = a->cap ? a->cap * 2 : 8;
        a->data = crips_xrealloc(a->data, nc * a->esz);
        a->cap = nc;
    }
    memcpy((char*)a->data + a->len * a->esz, val, a->esz);
    return (int64_t)(a->len++);
}
static void* crips_arena_at_raw(CL_Arena* a, int64_t idx) {
    if (!a || idx < 0 || (size_t)idx >= a->len) crips_panic("arena index out of bounds");
    return (char*)a->data + (size_t)idx * a->esz;
}
static void crips_arena_clear_raw(CL_Arena* a) {
    if (!a) return;
    if (a->drop) {
        for (size_t i = 0; i < a->len; i++) a->drop((char*)a->data + i * a->esz);
    }
    a->len = 0;
}
static void crips_arena_drop_ptr(CL_Arena** pp) {
    if (!pp || !*pp) return;
    CL_Arena* a = *pp;
    *pp = NULL;
    if (a->drop) {
        for (size_t i = 0; i < a->len; i++) a->drop((char*)a->data + i * a->esz);
    }
    if (a->data) crips_xfree(a->data);
    crips_xfree(a);
}

static CL_Box* crips_box_new_raw(void* ptr, void (*drop)(void*)) {
    CL_Box* b = (CL_Box*)crips_xcalloc(1, sizeof(CL_Box));
    b->ptr = ptr;
    b->drop = drop;
    return b;
}
static void crips_box_drop_ptr(CL_Box** pp) {
    if (!pp || !*pp) return;
    CL_Box* b = *pp;
    *pp = NULL;
    if (b->drop && b->ptr) b->drop(b->ptr);
    if (b->ptr) crips_xfree(b->ptr);
    crips_xfree(b);
}

static void crips_dropcb_shared(void* p) { crips_shared_drop_ptr((CL_Shared**)p); }
static void crips_dropcb_weak(void* p) { crips_weak_drop_ptr((CL_Shared**)p); }
static void crips_dropcb_cell(void* p) { crips_cell_drop_ptr((CL_Cell**)p); }
static void crips_dropcb_arena(void* p) { crips_arena_drop_ptr((CL_Arena**)p); }
static void crips_dropcb_box(void* p) { crips_box_drop_ptr((CL_Box**)p); }
static void crips_dropcb_closure(void* p) { crips_cl_release(*((crips_cl*)p)); *((crips_cl*)p) = (crips_cl){0}; }
static void crips_dropcb_array(void* p) { crips_arr_release((CL_Arr**)p); }

typedef struct CL_SharedGuard { CL_Shared* value; int alive; } CL_SharedGuard;
static void crips_shared_guard_cleanup(CL_SharedGuard* g) {
    if (g && g->alive) { g->alive = 0; crips_shared_drop_ptr(&g->value); }
}
typedef struct CL_WeakGuard { CL_Shared* value; int alive; } CL_WeakGuard;
static void crips_weak_guard_cleanup(CL_WeakGuard* g) {
    if (g && g->alive) { g->alive = 0; crips_weak_drop_ptr(&g->value); }
}
typedef struct CL_CellGuard { CL_Cell* value; int alive; } CL_CellGuard;
static void crips_clcell_guard_cleanup(CL_CellGuard* g) {
    if (g && g->alive) { g->alive = 0; crips_cell_drop_ptr(&g->value); }
}
typedef struct CL_ArenaGuard { CL_Arena* value; int alive; } CL_ArenaGuard;
static void crips_arena_guard_cleanup(CL_ArenaGuard* g) {
    if (g && g->alive) { g->alive = 0; crips_arena_drop_ptr(&g->value); }
}
typedef struct CL_BoxGuard { CL_Box* value; int alive; } CL_BoxGuard;
static void crips_box_guard_cleanup(CL_BoxGuard* g) {
    if (g && g->alive) { g->alive = 0; crips_box_drop_ptr(&g->value); }
}

/* ---- generic Map / Set / Deque containers ---- */
typedef struct CL_Map {
    void* data;
    size_t len;
    size_t cap;
    size_t ksz;
    size_t vsz;
    int (*eq)(const void*, const void*);
    void (*key_drop)(void*);
    void (*val_drop)(void*);
} CL_Map;
typedef struct CL_Set {
    void* data;
    size_t len;
    size_t cap;
    size_t esz;
    int (*eq)(const void*, const void*);
    void (*drop)(void*);
} CL_Set;
typedef struct CL_Deque {
    void* data;
    size_t len;
    size_t cap;
    size_t head;
    size_t esz;
    void (*drop)(void*);
} CL_Deque;

static CL_Map* crips_map_new_raw(size_t ksz, size_t vsz, int (*eq)(const void*, const void*), void (*kd)(void*), void (*vd)(void*)) {
    CL_Map* m = (CL_Map*)crips_xcalloc(1, sizeof(CL_Map));
    m->ksz = ksz;
    m->vsz = vsz;
    m->eq = eq;
    m->key_drop = kd;
    m->val_drop = vd;
    return m;
}
static char* crips_map_kptr(CL_Map* m, size_t i) {
    return (char*)m->data + i * (m->ksz + m->vsz);
}
static char* crips_map_vptr(CL_Map* m, size_t i) {
    return (char*)m->data + i * (m->ksz + m->vsz) + m->ksz;
}
static int crips_map_find_idx(CL_Map* m, const void* key) {
    if (!m || !m->eq) return -1;
    for (size_t i = 0; i < m->len; i++) {
        if (m->eq(crips_map_kptr(m, i), key)) return (int)i;
    }
    return -1;
}
static int crips_map_put_raw(CL_Map* m, const void* key, const void* val, size_t ksz, size_t vsz, int (*eq)(const void*, const void*), void (*kd)(void*), void (*vd)(void*)) {
    if (!m) crips_panic("null Map");
    if (m->ksz == 0) {
        m->ksz = ksz;
        m->vsz = vsz;
        m->eq = eq;
        m->key_drop = kd;
        m->val_drop = vd;
    }
    int idx = crips_map_find_idx(m, key);
    if (idx >= 0) {
        if (m->val_drop) m->val_drop(crips_map_vptr(m, (size_t)idx));
        if (m->key_drop) m->key_drop((void*)key);
        memcpy(crips_map_vptr(m, (size_t)idx), val, m->vsz);
        return 1;
    }
    if (m->len == m->cap) {
        size_t nc = m->cap ? m->cap * 2 : 8;
        m->data = crips_xrealloc(m->data, nc * (m->ksz + m->vsz));
        m->cap = nc;
    }
    memcpy(crips_map_kptr(m, m->len), key, m->ksz);
    memcpy(crips_map_vptr(m, m->len), val, m->vsz);
    m->len++;
    return 0;
}
static void* crips_map_key_at_ptr(CL_Map* m, int64_t idx) {
    if (!m || idx < 0 || (size_t)idx >= m->len) crips_panic("map index out of bounds");
    return crips_map_kptr(m, (size_t)idx);
}
static void* crips_map_val_at_ptr(CL_Map* m, int64_t idx) {
    if (!m || idx < 0 || (size_t)idx >= m->len) crips_panic("map index out of bounds");
    return crips_map_vptr(m, (size_t)idx);
}
static void* crips_map_find_val_ptr(CL_Map* m, const void* key) {
    int idx = crips_map_find_idx(m, key);
    return idx >= 0 ? crips_map_vptr(m, (size_t)idx) : NULL;
}
static int crips_map_remove_raw(CL_Map* m, const void* key) {
    if (!m) return 0;
    int idx = crips_map_find_idx(m, key);
    if (idx < 0) return 0;
    if (m->key_drop) m->key_drop(crips_map_kptr(m, (size_t)idx));
    if (m->val_drop) m->val_drop(crips_map_vptr(m, (size_t)idx));
    size_t stride = m->ksz + m->vsz;
    if ((size_t)idx + 1 < m->len) {
        memmove((char*)m->data + (size_t)idx * stride, (char*)m->data + ((size_t)idx + 1) * stride, (m->len - (size_t)idx - 1) * stride);
    }
    m->len--;
    return 1;
}
static void crips_map_clear_raw(CL_Map* m) {
    if (!m) return;
    if (m->key_drop || m->val_drop) {
        for (size_t i = 0; i < m->len; i++) {
            if (m->key_drop) m->key_drop(crips_map_kptr(m, i));
            if (m->val_drop) m->val_drop(crips_map_vptr(m, i));
        }
    }
    m->len = 0;
}
static void crips_map_drop_ptr(CL_Map** pp) {
    if (!pp || !*pp) return;
    CL_Map* m = *pp;
    *pp = NULL;
    crips_map_clear_raw(m);
    if (m->data) crips_xfree(m->data);
    crips_xfree(m);
}

static CL_Set* crips_set_new_raw(size_t esz, int (*eq)(const void*, const void*), void (*drop)(void*)) {
    CL_Set* s = (CL_Set*)crips_xcalloc(1, sizeof(CL_Set));
    s->esz = esz;
    s->eq = eq;
    s->drop = drop;
    return s;
}
static char* crips_set_eptr(CL_Set* s, size_t i) {
    return (char*)s->data + i * s->esz;
}
static int crips_set_find_idx(CL_Set* s, const void* elem) {
    if (!s || !s->eq) return -1;
    for (size_t i = 0; i < s->len; i++) {
        if (s->eq(crips_set_eptr(s, i), elem)) return (int)i;
    }
    return -1;
}
static int crips_set_insert_raw(CL_Set* s, const void* elem, size_t esz, int (*eq)(const void*, const void*), void (*drop)(void*)) {
    if (!s) crips_panic("null Set");
    if (s->esz == 0) {
        s->esz = esz;
        s->eq = eq;
        s->drop = drop;
    }
    int idx = crips_set_find_idx(s, elem);
    if (idx >= 0) {
        if (s->drop) s->drop((void*)elem);
        return 1;
    }
    if (s->len == s->cap) {
        size_t nc = s->cap ? s->cap * 2 : 8;
        s->data = crips_xrealloc(s->data, nc * s->esz);
        s->cap = nc;
    }
    memcpy(crips_set_eptr(s, s->len), elem, s->esz);
    s->len++;
    return 0;
}
static void* crips_set_at_ptr(CL_Set* s, int64_t idx) {
    if (!s || idx < 0 || (size_t)idx >= s->len) crips_panic("set index out of bounds");
    return crips_set_eptr(s, (size_t)idx);
}
static int crips_set_remove_raw(CL_Set* s, const void* elem) {
    if (!s) return 0;
    int idx = crips_set_find_idx(s, elem);
    if (idx < 0) return 0;
    if (s->drop) s->drop(crips_set_eptr(s, (size_t)idx));
    if ((size_t)idx + 1 < s->len) {
        memmove(crips_set_eptr(s, (size_t)idx), crips_set_eptr(s, (size_t)idx + 1), (s->len - (size_t)idx - 1) * s->esz);
    }
    s->len--;
    return 1;
}
static void crips_set_clear_raw(CL_Set* s) {
    if (!s) return;
    if (s->drop) {
        for (size_t i = 0; i < s->len; i++) s->drop(crips_set_eptr(s, i));
    }
    s->len = 0;
}
static void crips_set_drop_ptr(CL_Set** pp) {
    if (!pp || !*pp) return;
    CL_Set* s = *pp;
    *pp = NULL;
    crips_set_clear_raw(s);
    if (s->data) crips_xfree(s->data);
    crips_xfree(s);
}

static CL_Deque* crips_deque_new_raw(size_t esz, void (*drop)(void*)) {
    CL_Deque* d = (CL_Deque*)crips_xcalloc(1, sizeof(CL_Deque));
    d->esz = esz;
    d->drop = drop;
    return d;
}
static void crips_cldeque_grow(CL_Deque* d) {
    size_t oldcap = d->cap;
    size_t nc = oldcap ? oldcap * 2 : 8;
    void* nd = crips_xmalloc(nc * (d->esz ? d->esz : 1));
    for (size_t i = 0; i < d->len; i++) {
        size_t si = (d->head + i) % (oldcap ? oldcap : 1);
        memcpy((char*)nd + i * d->esz, (char*)d->data + si * d->esz, d->esz);
    }
    if (d->data) crips_xfree(d->data);
    d->data = nd;
    d->cap = nc;
    d->head = 0;
}
static int64_t crips_deque_push_raw(CL_Deque* d, const void* elem, size_t esz, void (*drop)(void*), int front) {
    if (!d) crips_panic("null Deque");
    if (d->esz == 0) {
        d->esz = esz;
        d->drop = drop;
    }
    if (d->len == d->cap) crips_cldeque_grow(d);
    if (front) {
        d->head = (d->head + d->cap - 1) % d->cap;
        memcpy((char*)d->data + d->head * d->esz, elem, d->esz);
    } else {
        size_t bi = (d->head + d->len) % d->cap;
        memcpy((char*)d->data + bi * d->esz, elem, d->esz);
    }
    d->len++;
    return 0;
}
static void* crips_deque_at_ptr(CL_Deque* d, int64_t idx) {
    if (!d || idx < 0 || (size_t)idx >= d->len) crips_panic("deque index out of bounds");
    size_t pi = (d->head + (size_t)idx) % (d->cap ? d->cap : 1);
    return (char*)d->data + pi * d->esz;
}
static int crips_deque_pop_raw(CL_Deque* d, void* out, int back) {
    if (!d || d->len == 0) return 0;
    if (back) {
        size_t pi = (d->head + d->len - 1) % (d->cap ? d->cap : 1);
        memcpy(out, (char*)d->data + pi * d->esz, d->esz);
        d->len--;
    } else {
        memcpy(out, (char*)d->data + d->head * d->esz, d->esz);
        d->head = (d->head + 1) % (d->cap ? d->cap : 1);
        d->len--;
    }
    return 1;
}
static void crips_deque_clear_raw(CL_Deque* d) {
    if (!d) return;
    if (d->drop) {
        for (size_t i = 0; i < d->len; i++) {
            size_t pi = (d->head + i) % (d->cap ? d->cap : 1);
            d->drop((char*)d->data + pi * d->esz);
        }
    }
    d->len = 0;
    d->head = 0;
}
static void crips_deque_drop_ptr(CL_Deque** pp) {
    if (!pp || !*pp) return;
    CL_Deque* d = *pp;
    *pp = NULL;
    crips_deque_clear_raw(d);
    if (d->data) crips_xfree(d->data);
    crips_xfree(d);
}

static void crips_dropcb_map(void* p) { crips_map_drop_ptr((CL_Map**)p); }
static void crips_dropcb_set(void* p) { crips_set_drop_ptr((CL_Set**)p); }
static void crips_dropcb_deque(void* p) { crips_deque_drop_ptr((CL_Deque**)p); }

typedef struct CL_MapGuard { CL_Map* value; int alive; } CL_MapGuard;
static void crips_map_guard_cleanup(CL_MapGuard* g) {
    if (g && g->alive) { g->alive = 0; crips_map_drop_ptr(&g->value); }
}
typedef struct CL_SetGuard { CL_Set* value; int alive; } CL_SetGuard;
static void crips_set_guard_cleanup(CL_SetGuard* g) {
    if (g && g->alive) { g->alive = 0; crips_set_drop_ptr(&g->value); }
}
typedef struct CL_DequeGuard { CL_Deque* value; int alive; } CL_DequeGuard;
static void crips_deque_guard_cleanup(CL_DequeGuard* g) {
    if (g && g->alive) { g->alive = 0; crips_deque_drop_ptr(&g->value); }
}

/* ---- generic compiler-native locks and guards ---- */
typedef struct CL_Mutex {
    pthread_mutex_t mu;
    void* value;
    size_t size;
    void (*drop)(void*);
} CL_Mutex;
typedef struct CL_RwLock {
    pthread_rwlock_t rw;
    void* value;
    size_t size;
    void (*drop)(void*);
} CL_RwLock;
typedef struct CL_Guard {
    void* owner;
    int kind; /* 0 mutex, 1 rw-read, 2 rw-write */
    int released;
} CL_Guard;

static CL_Mutex* crips_mutex_new_raw(size_t size, void (*drop)(void*)) {
    CL_Mutex* m = (CL_Mutex*)crips_xcalloc(1, sizeof(CL_Mutex));
    if (pthread_mutex_init(&m->mu, NULL) != 0) crips_panic("mutex init failed");
    m->size = size;
    m->drop = drop;
    m->value = crips_xcalloc(1, size ? size : 1);
    return m;
}
static CL_RwLock* crips_rwlock_new_raw(size_t size, void (*drop)(void*)) {
    CL_RwLock* l = (CL_RwLock*)crips_xcalloc(1, sizeof(CL_RwLock));
    if (pthread_rwlock_init(&l->rw, NULL) != 0) crips_panic("rwlock init failed");
    l->size = size;
    l->drop = drop;
    l->value = crips_xcalloc(1, size ? size : 1);
    return l;
}
static void crips_mutex_drop_ptr(CL_Mutex** pp) {
    if (!pp || !*pp) return;
    CL_Mutex* m = *pp;
    *pp = NULL;
    if (m->drop && m->value) m->drop(m->value);
    if (m->value) crips_xfree(m->value);
    pthread_mutex_destroy(&m->mu);
    crips_xfree(m);
}
static void crips_rwlock_drop_ptr(CL_RwLock** pp) {
    if (!pp || !*pp) return;
    CL_RwLock* l = *pp;
    *pp = NULL;
    if (l->drop && l->value) l->drop(l->value);
    if (l->value) crips_xfree(l->value);
    pthread_rwlock_destroy(&l->rw);
    crips_xfree(l);
}
static void crips_cl_mutex_lock(CL_Mutex* m) {
    if (!m) crips_panic("null Mutex");
    if (pthread_mutex_lock(&m->mu) != 0) crips_panic("mutex lock failed");
}
static void crips_cl_mutex_unlock(CL_Mutex* m) {
    if (m) pthread_mutex_unlock(&m->mu);
}
static void crips_cl_rwlock_rlock(CL_RwLock* l) {
    if (!l) crips_panic("null RwLock");
    if (pthread_rwlock_rdlock(&l->rw) != 0) crips_panic("rwlock read lock failed");
}
static void crips_cl_rwlock_wlock(CL_RwLock* l) {
    if (!l) crips_panic("null RwLock");
    if (pthread_rwlock_wrlock(&l->rw) != 0) crips_panic("rwlock write lock failed");
}
static void crips_cl_rwlock_unlock(CL_RwLock* l) {
    if (l) pthread_rwlock_unlock(&l->rw);
}
static CL_Guard* crips_guard_new_mutex(CL_Mutex* m) {
    crips_cl_mutex_lock(m);
    CL_Guard* g = (CL_Guard*)crips_xcalloc(1, sizeof(CL_Guard));
    g->owner = m;
    g->kind = 0;
    return g;
}
static CL_Guard* crips_guard_try_mutex(CL_Mutex* m) {
    if (!m) crips_panic("null Mutex");
    int rc = pthread_mutex_trylock(&m->mu);
    if (rc == 0) {
        CL_Guard* g = (CL_Guard*)crips_xcalloc(1, sizeof(CL_Guard));
        g->owner = m;
        g->kind = 0;
        return g;
    }
    if (rc == EBUSY) return NULL;
    crips_panic("mutex try-lock failed");
    return NULL;
}
static CL_Guard* crips_guard_new_rwread(CL_RwLock* l) {
    crips_cl_rwlock_rlock(l);
    CL_Guard* g = (CL_Guard*)crips_xcalloc(1, sizeof(CL_Guard));
    g->owner = l;
    g->kind = 1;
    return g;
}
static CL_Guard* crips_guard_try_rwread(CL_RwLock* l) {
    if (!l) crips_panic("null RwLock");
    int rc = pthread_rwlock_tryrdlock(&l->rw);
    if (rc == 0) {
        CL_Guard* g = (CL_Guard*)crips_xcalloc(1, sizeof(CL_Guard));
        g->owner = l;
        g->kind = 1;
        return g;
    }
    if (rc == EBUSY) return NULL;
    crips_panic("rwlock try-read-lock failed");
    return NULL;
}
static CL_Guard* crips_guard_new_rwwrite(CL_RwLock* l) {
    crips_cl_rwlock_wlock(l);
    CL_Guard* g = (CL_Guard*)crips_xcalloc(1, sizeof(CL_Guard));
    g->owner = l;
    g->kind = 2;
    return g;
}
static CL_Guard* crips_guard_try_rwwrite(CL_RwLock* l) {
    if (!l) crips_panic("null RwLock");
    int rc = pthread_rwlock_trywrlock(&l->rw);
    if (rc == 0) {
        CL_Guard* g = (CL_Guard*)crips_xcalloc(1, sizeof(CL_Guard));
        g->owner = l;
        g->kind = 2;
        return g;
    }
    if (rc == EBUSY) return NULL;
    crips_panic("rwlock try-write-lock failed");
    return NULL;
}
static void crips_guard_release_ptr(CL_Guard* g) {
    if (!g || g->released) return;
    g->released = 1;
    if (g->kind == 0 && g->owner) pthread_mutex_unlock(&((CL_Mutex*)g->owner)->mu);
    else if ((g->kind == 1 || g->kind == 2) && g->owner) pthread_rwlock_unlock(&((CL_RwLock*)g->owner)->rw);
}
static void crips_guard_drop_ptr(CL_Guard** pp) {
    if (!pp || !*pp) return;
    CL_Guard* g = *pp;
    *pp = NULL;
    crips_guard_release_ptr(g);
    crips_xfree(g);
}
static void crips_dropcb_mutex(void* p) { crips_mutex_drop_ptr((CL_Mutex**)p); }
static void crips_dropcb_rwlock(void* p) { crips_rwlock_drop_ptr((CL_RwLock**)p); }
static void crips_dropcb_guard(void* p) { crips_guard_drop_ptr((CL_Guard**)p); }
typedef struct CL_MutexLocalGuard { CL_Mutex* value; int alive; } CL_MutexLocalGuard;
static void crips_mutex_local_guard_cleanup(CL_MutexLocalGuard* g) {
    if (g && g->alive) { g->alive = 0; crips_mutex_drop_ptr(&g->value); }
}
typedef struct CL_RwLockLocalGuard { CL_RwLock* value; int alive; } CL_RwLockLocalGuard;
static void crips_rwlock_local_guard_cleanup(CL_RwLockLocalGuard* g) {
    if (g && g->alive) { g->alive = 0; crips_rwlock_drop_ptr(&g->value); }
}
typedef struct CL_GuardGuard { CL_Guard* value; int alive; } CL_GuardGuard;
static void crips_cl_guard_guard_cleanup(CL_GuardGuard* g) {
    if (g && g->alive) { g->alive = 0; crips_guard_drop_ptr(&g->value); }
}

static bool crips_bytes_eq(crips_bytes a, crips_bytes b) {
    if (a.len != b.len) return false;
    return a.len == 0 || memcmp(a.p, b.p, a.len) == 0;
}
static bool crips_list_eq_raw(CL_List a, CL_List b, int (*eq)(const void*, const void*)) {
    if (a.len != b.len) return false;
    if (!eq) return false;
    for (size_t i = 0; i < a.len; i++) {
        if (!eq((char*)a.data + i * a.esz, (char*)b.data + i * b.esz)) return false;
    }
    return true;
}

static inline __attribute__((always_inline)) uint8_t crips_bytes_at(crips_bytes b, int64_t i) {
    if (i < 0 || (size_t)i >= b.len) crips_panic("bytes index out of bounds");
    return b.p[i];
}

static inline __attribute__((always_inline)) void crips_bytes_set(crips_bytes b, int64_t i, uint8_t v) {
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

static uint64_t crips_f64_to_int_bits(double v, int bits, int is_signed) {
    if (!isfinite(v)) crips_panic("float-to-integer conversion out of range");
    double t = trunc(v);
    if (is_signed) {
        double bound = ldexp(1.0, bits - 1);
        if (t < -bound || t >= bound) crips_panic("float-to-integer conversion out of range");
        int64_t x = (int64_t)t;
        return (uint64_t)x;
    }
    double bound = ldexp(1.0, bits);
    if (t < 0.0 || t >= bound) crips_panic("float-to-integer conversion out of range");
    return (uint64_t)t;
}

static uint32_t crips_conv_to_char(uint64_t v) {
    if (v > 0x10FFFFULL || (v >= 0xD800ULL && v <= 0xDFFFULL))
        crips_panic("char conversion out of range");
    return (uint32_t)v;
}

static crips_bytes crips_read_file(crips_str path, int* ok) {
    char* p = (char*)crips_xmalloc(path.len + 1);
    if (!p) crips_panic("out of memory");
    memcpy(p, path.p, path.len);
    p[path.len] = 0;
    FILE* f = fopen(p, "rb");
    crips_xfree(p);
    if (!f) { *ok = 0; crips_bytes b = { NULL, 0 }; return b; }
    fseek(f, 0, SEEK_END);
    long n = ftell(f);
    fseek(f, 0, SEEK_SET);
    if (n < 0) n = 0;
    uint8_t* buf = (uint8_t*)crips_xmalloc((size_t)n + 1);
    if (!buf) { fclose(f); *ok = 0; crips_bytes b = { NULL, 0 }; return b; }
    size_t got = fread(buf, 1, (size_t)n, f);
    fclose(f);
    buf[got] = 0;
    *ok = 1;
    crips_bytes b = { buf, got };
    return b;
}

static int crips_write_file(crips_str path, crips_str content) {
    char* p = (char*)crips_xmalloc(path.len + 1);
    if (!p) crips_panic("out of memory");
    memcpy(p, path.p, path.len);
    p[path.len] = 0;
    FILE* f = fopen(p, "wb");
    crips_xfree(p);
    if (!f) return 0;
    size_t w = fwrite(content.p, 1, content.len, f);
    fclose(f);
    return w == content.len;
}

static int crips_parse_i64(crips_str s, int64_t* out) {
    crips_str t = crips_text_trim(s);
    char* p = (char*)crips_xmalloc(t.len + 1);
    if (!p) crips_panic("out of memory");
    memcpy(p, t.p, t.len);
    p[t.len] = 0;
    char* end = NULL;
    errno = 0;
    long long v = strtoll(p, &end, 10);
    int ok = (end && end != p && *end == 0 && errno == 0);
    crips_xfree(p);
    if (ok) *out = (int64_t)v;
    return ok;
}

static int crips_parse_f64(crips_str s, double* out) {
    crips_str t = crips_text_trim(s);
    char* p = (char*)crips_xmalloc(t.len + 1);
    if (!p) crips_panic("out of memory");
    memcpy(p, t.p, t.len);
    p[t.len] = 0;
    char* end = NULL;
    errno = 0;
    double v = strtod(p, &end);
    int ok = (end && end != p && *end == 0 && errno == 0);
    crips_xfree(p);
    if (ok) *out = v;
    return ok;
}

static crips_str* crips_text_split_arr(crips_str s, crips_str sep, size_t* out_n) {
    size_t cap = 8, n = 0;
    crips_str* arr = (crips_str*)crips_xmalloc(cap * sizeof(crips_str));
    if (!arr) crips_panic("out of memory");
    if (sep.len == 0) {
        size_t i = 0;
        while (i < s.len) {
            unsigned char c = (unsigned char)s.p[i];
            size_t l = (c < 0x80) ? 1 : (c < 0xE0) ? 2 : (c < 0xF0) ? 3 : 4;
            if (i + l > s.len) l = 1;
            if (n == cap) { cap *= 2; arr = (crips_str*)crips_xrealloc(arr, cap * sizeof(crips_str)); if (!arr) crips_panic("out of memory"); }
            arr[n].p = s.p + i; arr[n].len = l; n++;
            i += l;
        }
    } else {
        size_t start = 0, i = 0;
        while (i + sep.len <= s.len) {
            if (memcmp(s.p + i, sep.p, sep.len) == 0) {
                if (n == cap) { cap *= 2; arr = (crips_str*)crips_xrealloc(arr, cap * sizeof(crips_str)); if (!arr) crips_panic("out of memory"); }
                arr[n].p = s.p + start; arr[n].len = i - start; n++;
                i += sep.len;
                start = i;
            } else {
                i++;
            }
        }
        if (n == cap) { cap *= 2; arr = (crips_str*)crips_xrealloc(arr, cap * sizeof(crips_str)); if (!arr) crips_panic("out of memory"); }
        arr[n].p = s.p + start; arr[n].len = s.len - start; n++;
    }
    *out_n = n;
    return arr;
}

static CL_List crips_text_split_list(crips_str s, crips_str sep) {
    size_t n = 0;
    crips_str* arr = crips_text_split_arr(s, sep, &n);
    CL_List l = CL_List_new(sizeof(crips_str));
    for (size_t i = 0; i < n; i++) CL_List_push(&l, &arr[i]);
    crips_xfree(arr);
    return l;
}

static crips_str crips_format_vals(crips_str fmt, const crips_str* vals, size_t n) {
    size_t total = fmt.len;
    for (size_t i = 0; i < n; i++) total += vals[i].len;
    char* p = (char*)crips_xmalloc(total + 1);
    if (!p) crips_panic("out of memory");
    size_t at = 0;
    size_t vi = 0;
    for (size_t i = 0; i < fmt.len; ) {
        if (fmt.p[i] == '~' && i + 1 < fmt.len && fmt.p[i + 1] == 'a') {
            if (vi < n) {
                crips_str v = vals[vi++];
                if (v.len) memcpy(p + at, v.p, v.len);
                at += v.len;
            } else {
                p[at++] = '~';
                p[at++] = 'a';
            }
            i += 2;
        } else if (fmt.p[i] == '~' && i + 1 < fmt.len && fmt.p[i + 1] == '~') {
            p[at++] = '~';
            i += 2;
        } else {
            p[at++] = fmt.p[i++];
        }
    }
    p[at] = 0;
    crips_str r = { p, at };
    return r;
}

/* ---- SmartPointers / Allocator extern "c" primitive families ---- */
typedef struct { _Atomic int64_t value; } crips_cell_i64;
typedef struct { _Atomic int64_t value; _Atomic int32_t borrowing; _Atomic int32_t writing; } crips_refcell_i64;
typedef struct { _Atomic int64_t strong; _Atomic int64_t weak; int64_t value; } crips_shared_i64;
typedef struct { int64_t* data; size_t len; size_t cap; } crips_arena_i64;

static int64_t crips_cell_new(int64_t v) {
    crips_cell_i64* c = (crips_cell_i64*)crips_xmalloc(sizeof(crips_cell_i64));
    atomic_init(&c->value, v);
    return (int64_t)(intptr_t)c;
}
static int64_t crips_cell_get(int64_t h) { return atomic_load(&((crips_cell_i64*)(intptr_t)h)->value); }
static bool crips_cell_set(int64_t h, int64_t v) { atomic_store(&((crips_cell_i64*)(intptr_t)h)->value, v); return true; }

static int64_t crips_refcell_new(int64_t v) {
    crips_refcell_i64* c = (crips_refcell_i64*)crips_xmalloc(sizeof(crips_refcell_i64));
    atomic_init(&c->value, v);
    atomic_init(&c->borrowing, 0);
    atomic_init(&c->writing, 0);
    return (int64_t)(intptr_t)c;
}
static int64_t crips_refcell_get(int64_t h) { return atomic_load(&((crips_refcell_i64*)(intptr_t)h)->value); }
static bool crips_refcell_set(int64_t h, int64_t v) {
    crips_refcell_i64* c = (crips_refcell_i64*)(intptr_t)h;
    if (atomic_load(&c->borrowing) != 0 || atomic_load(&c->writing) != 0) return false;
    atomic_store(&c->value, v);
    return true;
}
static bool crips_refcell_borrow_read(int64_t h) {
    crips_refcell_i64* c = (crips_refcell_i64*)(intptr_t)h;
    if (atomic_load(&c->writing) != 0) return false;
    atomic_fetch_add(&c->borrowing, 1);
    return true;
}
static bool crips_refcell_borrow_write(int64_t h) {
    crips_refcell_i64* c = (crips_refcell_i64*)(intptr_t)h;
    if (atomic_load(&c->writing) != 0 || atomic_load(&c->borrowing) != 0) return false;
    atomic_store(&c->writing, 1);
    return true;
}
static bool crips_refcell_release_read(int64_t h) {
    crips_refcell_i64* c = (crips_refcell_i64*)(intptr_t)h;
    int32_t cur = atomic_load(&c->borrowing);
    if (cur <= 0) return false;
    atomic_fetch_sub(&c->borrowing, 1);
    return true;
}
static bool crips_refcell_release_write(int64_t h) {
    crips_refcell_i64* c = (crips_refcell_i64*)(intptr_t)h;
    if (atomic_load(&c->writing) == 0) return false;
    atomic_store(&c->writing, 0);
    return true;
}

static int64_t crips_shared_i64_new(int64_t v) {
    crips_shared_i64* p = (crips_shared_i64*)crips_xmalloc(sizeof(crips_shared_i64));
    atomic_init(&p->strong, 1);
    atomic_init(&p->weak, 0);
    p->value = v;
    return (int64_t)(intptr_t)p;
}
static int64_t crips_shared_i64_clone(int64_t h) {
    crips_shared_i64* p = (crips_shared_i64*)(intptr_t)h;
    if (atomic_load(&p->strong) <= 0) crips_panic("use of dropped shared pointer");
    atomic_fetch_add(&p->strong, 1);
    return h;
}
static int64_t crips_shared_i64_get(int64_t h) {
    crips_shared_i64* p = (crips_shared_i64*)(intptr_t)h;
    if (atomic_load(&p->strong) <= 0) crips_panic("use of dropped shared pointer");
    return p->value;
}
static int64_t crips_shared_i64_strong(int64_t h) { return atomic_load(&((crips_shared_i64*)(intptr_t)h)->strong); }
static bool crips_shared_i64_drop(int64_t h) {
    crips_shared_i64* p = (crips_shared_i64*)(intptr_t)h;
    int64_t cur = atomic_load(&p->strong);
    if (cur <= 0) crips_panic("double drop of shared pointer");
    if (atomic_fetch_sub(&p->strong, 1) == 1) return true;
    return false;
}
static int64_t crips_shared_i64_downgrade(int64_t h) {
    crips_shared_i64* p = (crips_shared_i64*)(intptr_t)h;
    if (atomic_load(&p->strong) <= 0) crips_panic("downgrade of dropped shared pointer");
    atomic_fetch_add(&p->weak, 1);
    return h;
}
static int64_t crips_shared_i64_upgrade(int64_t h) {
    if (h == 0) return 0;
    crips_shared_i64* p = (crips_shared_i64*)(intptr_t)h;
    if (atomic_load(&p->weak) <= 0) return 0;
    int64_t cur = atomic_load(&p->strong);
    while (cur > 0) {
        if (atomic_compare_exchange_weak(&p->strong, &cur, cur + 1)) return h;
    }
    return 0;
}
static int64_t crips_shared_i64_weak_count(int64_t h) {
    if (h == 0) return 0;
    return atomic_load(&((crips_shared_i64*)(intptr_t)h)->weak);
}
static bool crips_shared_i64_weak_drop(int64_t h) {
    if (h == 0) return false;
    crips_shared_i64* p = (crips_shared_i64*)(intptr_t)h;
    int64_t cur = atomic_load(&p->weak);
    if (cur <= 0) return false;
    if (atomic_fetch_sub(&p->weak, 1) == 1) return atomic_load(&p->strong) == 0;
    return false;
}

static int64_t crips_arena_new(void) {
    crips_arena_i64* a = (crips_arena_i64*)crips_xcalloc(1, sizeof(crips_arena_i64));
    return (int64_t)(intptr_t)a;
}
static int64_t crips_arena_push(int64_t h, int64_t v) {
    crips_arena_i64* a = (crips_arena_i64*)(intptr_t)h;
    if (a->len == a->cap) {
        size_t nc = a->cap ? a->cap * 2 : 8;
        int64_t* nd = (int64_t*)crips_xmalloc(nc * sizeof(int64_t));
        for (size_t i = 0; i < a->len; i++) nd[i] = a->data[i];
        if (a->data) crips_xfree(a->data);
        a->data = nd;
        a->cap = nc;
    }
    a->data[a->len] = v;
    return (int64_t)(a->len++);
}
static int64_t crips_arena_get(int64_t h, int64_t idx) {
    crips_arena_i64* a = (crips_arena_i64*)(intptr_t)h;
    if (idx < 0 || (size_t)idx >= a->len) crips_panic("arena index out of bounds");
    return a->data[idx];
}
static bool crips_arena_set(int64_t h, int64_t idx, int64_t v) {
    crips_arena_i64* a = (crips_arena_i64*)(intptr_t)h;
    if (idx < 0 || (size_t)idx >= a->len) return false;
    a->data[idx] = v;
    return true;
}
static int64_t crips_arena_len(int64_t h) { return (int64_t)((crips_arena_i64*)(intptr_t)h)->len; }
static bool crips_arena_clear(int64_t h) {
    crips_arena_i64* a = (crips_arena_i64*)(intptr_t)h;
    a->len = 0;
    return true;
}

#include "crips_rt_async.c"
