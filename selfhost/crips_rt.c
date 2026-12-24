#include <stdint.h>
#include <stddef.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdbool.h>
#include <errno.h>
#include <pthread.h>
#include <stdatomic.h>
#include <time.h>
#include <unistd.h>

typedef struct crips_task crips_task;
typedef struct { const char* p; size_t len; } crips_str;
typedef struct { uint8_t* p; size_t len; } crips_bytes;
typedef struct { int64_t start; int64_t end; } crips_range;
typedef struct { void* data; size_t len; size_t cap; size_t esz; } CL_List;
typedef struct { void* fn; void* env; } crips_cl;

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

/* ---- work-stealing task pool ---- */
#define CRIPS_MAX_WORKERS 16

struct crips_task {
    void* (*fn)(void*);
    void* arg;
    void (*arg_drop)(void*);
    void* result;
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
    if (t->fn) r = t->fn(t->arg);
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

static CL_List CL_List_new(size_t esz) {
    CL_List l;
    l.data = NULL;
    l.len = 0;
    l.cap = 0;
    l.esz = esz;
    return l;
}

static void CL_List_push(CL_List* l, const void* v) {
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

static void* CL_List_at(CL_List l, int64_t i) {
    if (i < 0 || (size_t)i >= l.len) crips_panic("list index out of bounds");
    return (char*)l.data + (size_t)i * l.esz;
}

static void CL_List_set(CL_List* l, int64_t i, const void* v) {
    if (i < 0 || (size_t)i >= l->len) crips_panic("list index out of bounds");
    memcpy((char*)l->data + (size_t)i * l->esz, v, l->esz);
}

static void* CL_List_pop(CL_List* l) {
    if (l->len == 0) crips_panic("pop on empty list");
    l->len--;
    return (char*)l->data + l->len * l->esz;
}

static void CL_List_clear(CL_List* l) { l->len = 0; }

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

static crips_str crips_str_lit(const char* p, size_t len) {
    crips_str s = { p, len };
    return s;
}

static crips_str crips_str_empty(void) {
    crips_str s = { "", 0 };
    return s;
}

static crips_str crips_str_concat(crips_str a, crips_str b) {
    char* p = (char*)crips_xmalloc(a.len + b.len + 1);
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
    char* p = (char*)crips_xmalloc(total + 1);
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
