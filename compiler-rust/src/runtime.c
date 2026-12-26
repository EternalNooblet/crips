#include <stdint.h>
#include <stddef.h>
#include <stdio.h>
#include <stdlib.h>
#include <math.h>
#include <string.h>
#include <stdbool.h>
#include <stdatomic.h>
#include <errno.h>
#include <pthread.h>
#include <time.h>
#include <unistd.h>
#include <ucontext.h>
#ifdef CRIPS_USE_CONCURRENCY
#include <sys/socket.h>
#include <netdb.h>
#include <netinet/in.h>
#include <arpa/inet.h>
#include <unistd.h>
#include <fcntl.h>
#include <poll.h>
#include <sys/stat.h>
#ifndef MSG_NOSIGNAL
#define MSG_NOSIGNAL 0
#endif
#ifndef MSG_DONTWAIT
#define MSG_DONTWAIT 0
#endif
#endif

/* ---- Allocation registry: deterministic local cleanup handles owned values;
   any remaining temporary/closure allocations are reclaimed at runtime exit. ---- */
typedef struct crips_mem_node {
    struct crips_mem_node* prev;
    struct crips_mem_node* next;
    size_t size;
    size_t pad;
} crips_mem_node;

typedef struct crips_env_hdr {
    int refs;
    void (*dtor)(void*);
} crips_env_hdr;

static crips_mem_node* crips_mem_head = NULL;
static pthread_mutex_t crips_alloc_mu = PTHREAD_MUTEX_INITIALIZER;
static pthread_once_t crips_cleanup_once = PTHREAD_ONCE_INIT;

static void crips_runtime_cleanup(void);
static void crips_sched_shutdown(void);
static void crips_blocking_shutdown(void);
#ifdef CRIPS_USE_CONCURRENCY
static void crips_async_shutdown(void);
#endif

static void crips_init_cleanup(void) {
    atexit(crips_runtime_cleanup);
}

static void crips_register_cleanup(void) {
    pthread_once(&crips_cleanup_once, crips_init_cleanup);
}

static void* crips_xmalloc(size_t n) __attribute__((malloc, alloc_size(1), returns_nonnull));
static void* crips_xcalloc(size_t count, size_t n) __attribute__((malloc, alloc_size(1, 2), returns_nonnull));
static void* crips_xrealloc(void* p, size_t n) __attribute__((malloc, alloc_size(2), returns_nonnull));

static void* crips_xmalloc(size_t n) {
    crips_register_cleanup();
    crips_mem_node* node = (crips_mem_node*)malloc(sizeof(crips_mem_node) + n);
    if (!node) {
        fprintf(stderr, "panic: out of memory\n");
        abort();
    }
    pthread_mutex_lock(&crips_alloc_mu);
    node->prev = NULL;
    node->next = crips_mem_head;
    if (crips_mem_head) crips_mem_head->prev = node;
    crips_mem_head = node;
    node->size = n;
    pthread_mutex_unlock(&crips_alloc_mu);
    return (void*)(node + 1);
}

static void* crips_xcalloc(size_t count, size_t n) {
    size_t total = count * n;
    void* p = crips_xmalloc(total);
    if (total) memset(p, 0, total);
    return p;
}

static void* crips_xrealloc(void* p, size_t n) {
    if (!p) return crips_xmalloc(n);
    pthread_mutex_lock(&crips_alloc_mu);
    crips_mem_node* node = ((crips_mem_node*)p) - 1;
    size_t oldn = node->size;
    crips_mem_node* nn = (crips_mem_node*)realloc(node, sizeof(crips_mem_node) + n);
    if (!nn) {
        pthread_mutex_unlock(&crips_alloc_mu);
        fprintf(stderr, "panic: out of memory\n");
        abort();
    }
    if (nn->prev) nn->prev->next = nn;
    else crips_mem_head = nn;
    if (nn->next) nn->next->prev = nn;
    nn->size = n;
    pthread_mutex_unlock(&crips_alloc_mu);
    if (n > oldn) memset((char*)(nn + 1) + oldn, 0, n - oldn);
    return (void*)(nn + 1);
}

static void crips_xfree(void* p) {
    if (!p) return;
    crips_mem_node* node = ((crips_mem_node*)p) - 1;
    pthread_mutex_lock(&crips_alloc_mu);
    if (node->prev) node->prev->next = node->next;
    else crips_mem_head = node->next;
    if (node->next) node->next->prev = node->prev;
    pthread_mutex_unlock(&crips_alloc_mu);
    free(node);
}

static void* crips_env_alloc(size_t n, void (*dtor)(void*)) {
    crips_env_hdr* h = (crips_env_hdr*)crips_xmalloc(sizeof(crips_env_hdr) + n);
    h->refs = 1;
    h->dtor = dtor;
    void* p = (void*)(h + 1);
    memset(p, 0, n);
    return p;
}

static void crips_env_retain(void* p) {
    if (!p) return;
    crips_env_hdr* h = ((crips_env_hdr*)p) - 1;
    h->refs++;
}

static void crips_env_release(void* p) {
    if (!p) return;
    crips_env_hdr* h = ((crips_env_hdr*)p) - 1;
    if (h->refs > 1) {
        h->refs--;
        return;
    }
    h->refs = 0;
    if (h->dtor) h->dtor(p);
    crips_xfree(h);
}

/* ---- Shared mutable capture cells: atomic refcount + recursive mutex ---- */
typedef struct crips_cell_hdr {
    _Atomic long refs;
    void (*drop)(void*);
    pthread_mutex_t mu;
} crips_cell_hdr;

static void* crips_cell_alloc(size_t n, void (*drop)(void*)) {
    crips_cell_hdr* h = (crips_cell_hdr*)crips_xcalloc(1, sizeof(crips_cell_hdr) + n);
    atomic_init(&h->refs, 1);
    h->drop = drop;
    pthread_mutexattr_t attr;
    pthread_mutexattr_init(&attr);
    pthread_mutexattr_settype(&attr, PTHREAD_MUTEX_RECURSIVE);
    pthread_mutex_init(&h->mu, &attr);
    pthread_mutexattr_destroy(&attr);
    return (void*)(h + 1);
}

static void* crips_cell_retain(void* p) {
    if (!p) return p;
    crips_cell_hdr* h = ((crips_cell_hdr*)p) - 1;
    atomic_fetch_add_explicit(&h->refs, 1, memory_order_relaxed);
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
    long old = atomic_fetch_sub_explicit(&h->refs, 1, memory_order_acq_rel);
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

static void crips_runtime_cleanup(void) {
#ifdef CRIPS_USE_CONCURRENCY
    crips_async_shutdown();
#endif
    crips_sched_shutdown();
    crips_blocking_shutdown();
    while (crips_mem_head) {
        crips_mem_node* node = crips_mem_head;
        crips_mem_head = node->next;
        free(node);
    }
}

#define CRIPS_TASK_STACK_SIZE (256 * 1024)

typedef struct crips_tmp_frame crips_tmp_frame;
static __thread crips_tmp_frame* crips_tmp_top = NULL;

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

typedef struct crips_task_core {
    void* (*fn)(void*);
    void* arg;
    crips_cancel_token* token;
    void* result;
    _Atomic int done;
    _Atomic int joined;
    pthread_mutex_t mu;
    pthread_cond_t cv;
    /* User-level stackful coroutine state. A started task stays on one worker
       thread; yielding swaps back to that worker's scheduler context. Fields
       inspected/woken by other workers are atomic to avoid C data races. */
    ucontext_t ctx;
    void* stack;
    int started;
    _Atomic int state; /* 0 new, 1 running, 2 suspended, 3 done */
    _Atomic int worker;
    _Atomic int ready_queued;
    int sleeping;
    int64_t wake_at_ms;
    struct crips_task_core* waiters;
    struct crips_task_core* wait_next;
    struct crips_task_core* ready_next;
    struct crips_task_core* sleep_next;
    crips_tmp_frame* tmp_top;
} crips_task_core;

typedef struct {
    crips_task_core** items;
    size_t len;
    size_t cap;
} crips_tasklist;

/* ---- Stackful work-stealing task scheduler ----
   Tasks are user-level coroutines on a persistent worker pool.  Each worker
   owns a double-ended deque of unstarted tasks (push/pop at the tail); idle
   workers steal unstarted tasks from the head of other workers' deques before
   consuming the shared injector queue.  Once started, a coroutine stays on its
   worker thread and resumed tasks are placed on that worker's ready list.
   await/async-wait suspend the coroutine instead of blocking the worker. */
#define CRIPS_MAX_WORKERS 16

typedef struct {
    crips_task_core** items;
    size_t head;
    size_t len;
    size_t cap;
} crips_deque;

typedef struct {
    pthread_t th;
    int id;
    crips_deque deque;
    crips_task_core* ready_head;
    crips_task_core* ready_tail;
    ucontext_t sched_ctx;
} crips_worker;

static crips_worker crips_workers[CRIPS_MAX_WORKERS];
static int crips_worker_count = 0;
static _Atomic int crips_sched_started = 0;
static _Atomic int crips_sched_stopping = 0;
static pthread_mutex_t crips_sched_mu = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t crips_sched_cv = PTHREAD_COND_INITIALIZER;
static pthread_once_t crips_sched_once = PTHREAD_ONCE_INIT;
static crips_deque crips_injector;
static crips_task_core* crips_sleepers = NULL;
static __thread int crips_tls_worker = -1;
static __thread crips_task_core* crips_tls_task = NULL;

static crips_cancel_token* crips_task_current_token(void) {
    if (crips_tls_task && crips_tls_task->token) return crips_tls_task->token;
    return crips_root_token();
}

static int64_t crips_sched_now_ms(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (int64_t)ts.tv_sec * 1000 + (int64_t)(ts.tv_nsec / 1000000L);
}

static void crips_task_abort(const char* msg) {
    fprintf(stderr, "panic: %s\n", msg);
    fflush(stderr);
    abort();
}

static void crips_deque_push_tail(crips_deque* d, crips_task_core* t) {
    if (d->head + d->len == d->cap) {
        if (d->head > 0) {
            if (d->len) memmove(d->items, d->items + d->head, d->len * sizeof(crips_task_core*));
            d->head = 0;
        }
        if (d->len == d->cap) {
            size_t nc = d->cap ? d->cap * 2 : 16;
            d->items = (crips_task_core**)crips_xrealloc(d->items, nc * sizeof(crips_task_core*));
            d->cap = nc;
        }
    }
    d->items[d->head + d->len] = t;
    d->len++;
}

static crips_task_core* crips_deque_pop_tail(crips_deque* d) {
    if (d->len == 0) return NULL;
    d->len--;
    crips_task_core* t = d->items[d->head + d->len];
    if (d->len == 0) d->head = 0;
    return t;
}

static crips_task_core* crips_deque_pop_head(crips_deque* d) {
    if (d->len == 0) return NULL;
    crips_task_core* t = d->items[d->head];
    d->head++;
    d->len--;
    if (d->len == 0) d->head = 0;
    return t;
}

static void crips_coro_wake_locked(crips_task_core* t) {
    if (!t || t->done || t->state != 2 || t->ready_queued) return;
    t->ready_queued = 1;
    t->ready_next = NULL;
    int w = t->worker;
    if (w < 0 || w >= crips_worker_count) w = 0;
    t->worker = w;
    crips_worker* worker = &crips_workers[w];
    if (worker->ready_tail) worker->ready_tail->ready_next = t;
    else worker->ready_head = t;
    worker->ready_tail = t;
    pthread_cond_broadcast(&crips_sched_cv);
}

static void crips_coro_entry(void) {
    crips_task_core* t = crips_tls_task;
    void* res = t->fn(t->arg);
    pthread_mutex_lock(&t->mu);
    t->result = res;
    t->done = 1;
    t->state = 3;
    crips_task_core* ws = t->waiters;
    t->waiters = NULL;
    pthread_cond_broadcast(&t->cv);
    pthread_mutex_unlock(&t->mu);
    if (ws) {
        pthread_mutex_lock(&crips_sched_mu);
        for (crips_task_core* w = ws; w;) {
            crips_task_core* nx = w->wait_next;
            w->wait_next = NULL;
            crips_coro_wake_locked(w);
            w = nx;
        }
        pthread_mutex_unlock(&crips_sched_mu);
    }
    crips_worker* w = &crips_workers[t->worker];
    swapcontext(&t->ctx, &w->sched_ctx);
    abort();
}

static void crips_coro_swap_out(crips_task_core* t) {
    int w = t->worker;
    if (w < 0 || w >= crips_worker_count) w = 0;
    swapcontext(&t->ctx, &crips_workers[w].sched_ctx);
}

static void crips_coro_sleep(crips_task_core* t, int64_t ms) {
    if (ms < 1) ms = 1;
    t->state = 2;
    pthread_mutex_lock(&crips_sched_mu);
    t->wake_at_ms = crips_sched_now_ms() + ms;
    t->sleeping = 1;
    t->sleep_next = crips_sleepers;
    crips_sleepers = t;
    pthread_mutex_unlock(&crips_sched_mu);
    crips_coro_swap_out(t);
}

static void crips_sched_poke_sleepers(void) {
    if (!atomic_load(&crips_sched_started)) return;
    pthread_mutex_lock(&crips_sched_mu);
    int64_t now = crips_sched_now_ms();
    for (crips_task_core* s = crips_sleepers; s; s = s->sleep_next) s->wake_at_ms = now;
    pthread_cond_broadcast(&crips_sched_cv);
    pthread_mutex_unlock(&crips_sched_mu);
}

static crips_task_core* crips_sched_take_locked(int me) {
    if (me >= 0 && me < crips_worker_count) {
        crips_task_core* t = crips_deque_pop_tail(&crips_workers[me].deque);
        if (t) return t;
    }
    if (crips_worker_count > 0) {
        int start = me >= 0 ? me : 0;
        for (int off = 1; off < crips_worker_count; off++) {
            int victim = (start + off) % crips_worker_count;
            crips_task_core* t = crips_deque_pop_head(&crips_workers[victim].deque);
            if (t) return t;
        }
        if (me >= 0) {
            crips_task_core* t = crips_deque_pop_head(&crips_workers[me].deque);
            if (t) return t;
        }
    }
    return crips_deque_pop_head(&crips_injector);
}

static void* crips_worker_main(void* arg) {
    crips_worker* w = (crips_worker*)arg;
    crips_tls_worker = w->id;
    for (;;) {
        pthread_mutex_lock(&crips_sched_mu);
        crips_task_core* t = NULL;
        for (;;) {
            if (w->ready_head) {
                t = w->ready_head;
                w->ready_head = t->ready_next;
                if (!w->ready_head) w->ready_tail = NULL;
                t->ready_next = NULL;
                break;
            }
            int has_sleepers = 0;
            int64_t now = crips_sched_now_ms();
            crips_task_core** pp = &crips_sleepers;
            while (*pp) {
                crips_task_core* s = *pp;
                if (now >= s->wake_at_ms) {
                    *pp = s->sleep_next;
                    s->sleep_next = NULL;
                    s->sleeping = 0;
                    crips_coro_wake_locked(s);
                } else {
                    has_sleepers = 1;
                    pp = &s->sleep_next;
                }
            }
            if (w->ready_head) continue;
            t = crips_sched_take_locked(w->id);
            if (t) break;
            if (atomic_load(&crips_sched_stopping)) {
                pthread_mutex_unlock(&crips_sched_mu);
                return NULL;
            }
            if (has_sleepers) {
                struct timespec ts;
                clock_gettime(CLOCK_REALTIME, &ts);
                ts.tv_nsec += 1000000L;
                if (ts.tv_nsec >= 1000000000L) {
                    ts.tv_sec++;
                    ts.tv_nsec -= 1000000000L;
                }
                pthread_cond_timedwait(&crips_sched_cv, &crips_sched_mu, &ts);
            } else {
                pthread_cond_wait(&crips_sched_cv, &crips_sched_mu);
            }
        }
        pthread_mutex_unlock(&crips_sched_mu);
        if (!t->started) {
            t->started = 1;
            t->worker = w->id;
            t->stack = malloc(CRIPS_TASK_STACK_SIZE);
            if (!t->stack) crips_task_abort("failed to allocate task stack");
            getcontext(&t->ctx);
            t->ctx.uc_stack.ss_sp = t->stack;
            t->ctx.uc_stack.ss_size = CRIPS_TASK_STACK_SIZE;
            t->ctx.uc_link = &w->sched_ctx;
            makecontext(&t->ctx, crips_coro_entry, 0);
        }
        t->state = 1;
        t->ready_queued = 0;
        crips_tls_task = t;
        crips_tmp_top = t->tmp_top;
        swapcontext(&w->sched_ctx, &t->ctx);
        t->tmp_top = crips_tmp_top;
        crips_tmp_top = NULL;
        crips_tls_task = NULL;
        if (t->state == 3 && t->stack) {
            free(t->stack);
            t->stack = NULL;
        }
    }
}

static void crips_sched_init(void) {
    long n = sysconf(_SC_NPROCESSORS_ONLN);
    if (n < 2) n = 2;
    if (n > CRIPS_MAX_WORKERS) n = CRIPS_MAX_WORKERS;
    const char* env = getenv("CRIPS_WORKERS");
    if (env && *env) {
        char* end = NULL;
        long v = strtol(env, &end, 10);
        if (end && *end == 0 && v >= 1 && v <= CRIPS_MAX_WORKERS) n = v;
    }
    crips_worker_count = (int)n;
    for (int i = 0; i < crips_worker_count; i++) {
        crips_workers[i].id = i;
        if (pthread_create(&crips_workers[i].th, NULL, crips_worker_main, &crips_workers[i]) != 0)
            crips_task_abort("failed to start scheduler worker");
    }
    atomic_store(&crips_sched_started, 1);
}

static void crips_sched_ensure(void) {
    if (!atomic_load(&crips_sched_started)) pthread_once(&crips_sched_once, crips_sched_init);
}

static crips_task_core* crips_sched_try_take(int me) {
    pthread_mutex_lock(&crips_sched_mu);
    crips_task_core* t = crips_sched_take_locked(me);
    pthread_mutex_unlock(&crips_sched_mu);
    return t;
}

/* Kept for compatibility with older runtime helpers; suspension uses coroutines. */
static void crips_task_run(crips_task_core* t) {
    void* res = t->fn(t->arg);
    pthread_mutex_lock(&t->mu);
    t->result = res;
    t->done = 1;
    pthread_cond_broadcast(&t->cv);
    pthread_mutex_unlock(&t->mu);
}

static void crips_sched_shutdown(void) {
    if (!atomic_load(&crips_sched_started) || atomic_load(&crips_sched_stopping)) return;
    pthread_mutex_lock(&crips_sched_mu);
    atomic_store(&crips_sched_stopping, 1);
    pthread_cond_broadcast(&crips_sched_cv);
    pthread_mutex_unlock(&crips_sched_mu);
    for (int i = 0; i < crips_worker_count; i++) pthread_join(crips_workers[i].th, NULL);
    for (int i = 0; i < crips_worker_count; i++) {
        if (crips_workers[i].deque.items) {
            crips_xfree(crips_workers[i].deque.items);
            crips_workers[i].deque.items = NULL;
        }
        crips_workers[i].deque.head = crips_workers[i].deque.len = crips_workers[i].deque.cap = 0;
        crips_workers[i].ready_head = crips_workers[i].ready_tail = NULL;
    }
    crips_sleepers = NULL;
    if (crips_injector.items) {
        crips_xfree(crips_injector.items);
        crips_injector.items = NULL;
    }
    crips_injector.head = crips_injector.len = crips_injector.cap = 0;
}

static crips_task_core* crips_task_spawn(void* (*tramp)(void*), void* arg) {
    crips_sched_ensure();
    crips_task_core* t = (crips_task_core*)crips_xcalloc(1, sizeof(crips_task_core));
    t->fn = tramp;
    t->arg = arg;
    t->token = crips_token_new(crips_task_current_token());
    t->result = NULL;
    atomic_init(&t->done, 0);
    atomic_init(&t->joined, 0);
    atomic_init(&t->state, 0);
    atomic_init(&t->worker, -1);
    atomic_init(&t->ready_queued, 0);
    pthread_mutex_init(&t->mu, NULL);
    pthread_cond_init(&t->cv, NULL);
    pthread_mutex_lock(&crips_sched_mu);
    int me = crips_tls_worker;
    atomic_store(&t->worker, -1);
    if (me >= 0 && me < crips_worker_count)
        crips_deque_push_tail(&crips_workers[me].deque, t);
    else
        crips_deque_push_tail(&crips_injector, t);
    pthread_cond_broadcast(&crips_sched_cv);
    pthread_mutex_unlock(&crips_sched_mu);
    return t;
}

static void crips_task_join(crips_task_core* t) {
    if (!t || t->joined) return;
    crips_task_core* me = crips_tls_task;
    if (me && me != t) {
        me->state = 2;
        pthread_mutex_lock(&t->mu);
        if (t->done) {
            pthread_mutex_unlock(&t->mu);
            me->state = 1;
        } else {
            me->wait_next = t->waiters;
            t->waiters = me;
            pthread_mutex_unlock(&t->mu);
            crips_coro_swap_out(me);
        }
        t->joined = 1;
        return;
    }
    pthread_mutex_lock(&t->mu);
    while (!t->done) pthread_cond_wait(&t->cv, &t->mu);
    pthread_mutex_unlock(&t->mu);
    t->joined = 1;
}

static void crips_tasklist_add(crips_tasklist* l, crips_task_core* t) {
    if (l->len == l->cap) {
        size_t nc = l->cap ? l->cap * 2 : 4;
        l->items = (crips_task_core**)crips_xrealloc(l->items, nc * sizeof(crips_task_core*));
        l->cap = nc;
    }
    l->items[l->len++] = t;
}

/* Structured concurrency: a territory cannot finish until all tasks it spawned
   have completed.  This cleanup helper runs automatically at block/function exit. */
static void crips_tasklist_cleanup(crips_tasklist* l) {
    for (size_t i = 0; i < l->len; i++) crips_task_join(l->items[i]);
    crips_xfree(l->items);
    l->items = NULL;
    l->len = 0;
    l->cap = 0;
}

/* ---- Dedicated blocking-syscall pool ----
   Synchronous file/network/stdio operations are executed here. When called
   from a task coroutine the task suspends while the blocking pool thread runs
   the syscall, so scheduler workers are never blocked by blocking I/O. */
#define CRIPS_BLOCK_MAX_WORKERS 16
typedef struct crips_block_job {
    void (*fn)(void*);
    void* arg;
    _Atomic int done;
    pthread_mutex_t mu;
    pthread_cond_t cv;
    struct crips_block_job* next;
} crips_block_job;

static pthread_mutex_t crips_block_mu = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t crips_block_cv = PTHREAD_COND_INITIALIZER;
static pthread_once_t crips_block_once = PTHREAD_ONCE_INIT;
static pthread_t crips_block_threads[CRIPS_BLOCK_MAX_WORKERS];
static int crips_block_worker_count = 0;
static int crips_block_started = 0;
static int crips_block_stopping = 0;
static crips_block_job* crips_block_head = NULL;
static crips_block_job* crips_block_tail = NULL;

static void* crips_block_worker_main(void* unused) {
    (void)unused;
    for (;;) {
        pthread_mutex_lock(&crips_block_mu);
        while (!crips_block_head && !crips_block_stopping)
            pthread_cond_wait(&crips_block_cv, &crips_block_mu);
        if (crips_block_stopping && !crips_block_head) {
            pthread_mutex_unlock(&crips_block_mu);
            return NULL;
        }
        crips_block_job* job = crips_block_head;
        crips_block_head = job->next;
        if (!crips_block_head) crips_block_tail = NULL;
        job->next = NULL;
        pthread_mutex_unlock(&crips_block_mu);
        job->fn(job->arg);
        pthread_mutex_lock(&job->mu);
        atomic_store_explicit(&job->done, 1, memory_order_release);
        pthread_cond_broadcast(&job->cv);
        pthread_mutex_unlock(&job->mu);
        if (atomic_load(&crips_sched_started)) crips_sched_poke_sleepers();
    }
}

static void crips_blocking_init(void) {
    long n = 4;
    const char* env = getenv("CRIPS_BLOCK_WORKERS");
    if (env && *env) {
        char* end = NULL;
        long v = strtol(env, &end, 10);
        if (end && *end == 0 && v >= 1 && v <= CRIPS_BLOCK_MAX_WORKERS) n = v;
    }
    if (n > CRIPS_BLOCK_MAX_WORKERS) n = CRIPS_BLOCK_MAX_WORKERS;
    for (long i = 0; i < n; i++) {
        if (pthread_create(&crips_block_threads[i], NULL, crips_block_worker_main, NULL) != 0)
            crips_task_abort("failed to start blocking pool worker");
        crips_block_worker_count++;
    }
    crips_block_started = 1;
}

static void crips_block_ensure(void) {
    pthread_once(&crips_block_once, crips_blocking_init);
}

static void crips_block_run(void (*fn)(void*), void* arg) {
    crips_block_ensure();
    crips_block_job job;
    memset(&job, 0, sizeof(job));
    job.fn = fn;
    job.arg = arg;
    atomic_init(&job.done, 0);
    pthread_mutex_init(&job.mu, NULL);
    pthread_cond_init(&job.cv, NULL);
    pthread_mutex_lock(&crips_block_mu);
    if (crips_block_tail) crips_block_tail->next = &job;
    else crips_block_head = &job;
    crips_block_tail = &job;
    pthread_cond_signal(&crips_block_cv);
    pthread_mutex_unlock(&crips_block_mu);
    crips_task_core* task = crips_tls_task;
    if (task) {
        while (!atomic_load_explicit(&job.done, memory_order_acquire)) crips_coro_sleep(task, 1);
        /* The worker's last access to this stack-allocated job is its unlock of
           job.mu after signalling done; synchronize on it before destroying. */
        pthread_mutex_lock(&job.mu);
        pthread_mutex_unlock(&job.mu);
    } else {
        pthread_mutex_lock(&job.mu);
        while (!atomic_load_explicit(&job.done, memory_order_acquire)) pthread_cond_wait(&job.cv, &job.mu);
        pthread_mutex_unlock(&job.mu);
    }
    pthread_mutex_destroy(&job.mu);
    pthread_cond_destroy(&job.cv);
}

static void crips_blocking_shutdown(void) {
    if (!crips_block_started) return;
    pthread_mutex_lock(&crips_block_mu);
    if (crips_block_stopping) {
        pthread_mutex_unlock(&crips_block_mu);
        return;
    }
    crips_block_stopping = 1;
    pthread_cond_broadcast(&crips_block_cv);
    pthread_mutex_unlock(&crips_block_mu);
    for (int i = 0; i < crips_block_worker_count; i++) pthread_join(crips_block_threads[i], NULL);
    crips_block_worker_count = 0;
    crips_block_started = 0;
}

typedef struct crips_str_alloc {
    struct crips_str_alloc* prev_frame;
    struct crips_str_alloc* next_frame;
    crips_tmp_frame* frame;
    size_t len;
    char data[];
} crips_str_alloc;

struct crips_tmp_frame {
    crips_str_alloc* head;
    crips_tmp_frame* prev;
    int is_function;
};

typedef struct { const char* p; size_t len; void* owner; int ascii; } crips_str;
typedef struct { uint8_t* p; size_t len; } crips_bytes;
typedef struct { int64_t start; int64_t end; } crips_range;

/* ---- Structural hashing used by native Map/Set tables; equal keys hash equally. ---- */
static inline uint64_t crips_h_u64(uint64_t x) {
    x ^= x >> 30;
    x *= 0xbf58476d1ce4e5b9ULL;
    x ^= x >> 27;
    x *= 0x94d049bb133111ebULL;
    x ^= x >> 31;
    return x;
}

static inline uint64_t crips_h_mix(uint64_t h, uint64_t v) {
    h ^= crips_h_u64(v) + 0x9e3779b97f4a7c15ULL + (h << 6) + (h >> 2);
    return h;
}

static inline uint64_t crips_h_bytes(const uint8_t* p, size_t n) {
    uint64_t h = 0xcbf29ce484222325ULL;
    for (size_t i = 0; i < n; i++) {
        h ^= (uint64_t)p[i];
        h *= 0x100000001b3ULL;
    }
    return h;
}

static inline uint64_t crips_h_str(crips_str s) {
    return crips_h_bytes((const uint8_t*)s.p, s.len);
}

static inline uint64_t crips_h_f64(double d) {
    if (d == 0.0) d = 0.0;
    uint64_t bits = 0;
    memcpy(&bits, &d, sizeof(bits));
    return crips_h_u64(bits);
}

static inline uint64_t crips_h_f32(float f) {
    if (f == 0.0f) f = 0.0f;
    uint32_t bits = 0;
    memcpy(&bits, &f, sizeof(bits));
    return crips_h_u64((uint64_t)bits);
}

static crips_bytes crips_read_file(crips_str path, int* ok);
static int crips_write_file(crips_str path, crips_str content);

/* ---- Scope-exact Text ownership and temporary frames ----
   Owned Text values carry an allocation owner. Literals and borrowed slices
   have a NULL owner. The compiler pushes a cleanup temp frame for each body
   scope; unadopted temporaries free at scope exit. Guards adopt owned values
   into the binding and release them at scope exit. */
static void crips_tmp_attach(crips_str_alloc* a) {
    crips_tmp_frame* f = crips_tmp_top;
    a->frame = f;
    if (!f) {
        a->prev_frame = NULL;
        a->next_frame = NULL;
        return;
    }
    a->prev_frame = NULL;
    a->next_frame = f->head;
    if (f->head) f->head->prev_frame = a;
    f->head = a;
}

static void crips_tmp_detach(crips_str_alloc* a) {
    if (!a || !a->frame) return;
    crips_tmp_frame* f = a->frame;
    if (a->prev_frame) a->prev_frame->next_frame = a->next_frame;
    else f->head = a->next_frame;
    if (a->next_frame) a->next_frame->prev_frame = a->prev_frame;
    a->prev_frame = NULL;
    a->next_frame = NULL;
    a->frame = NULL;
}

static void crips_tmp_push(crips_tmp_frame* f, int is_function) {
    f->head = NULL;
    f->prev = crips_tmp_top;
    f->is_function = is_function;
    crips_tmp_top = f;
}

static void crips_tmp_pop(crips_tmp_frame* f) {
    if (!f) return;
    if (crips_tmp_top == f) {
        while (f->head) {
            crips_str_alloc* a = f->head;
            crips_tmp_detach(a);
            crips_xfree(a);
        }
        crips_tmp_top = f->prev;
        f->head = NULL;
    } else {
        /* Defensive: unwind nested frames until f is reached. */
        while (crips_tmp_top && crips_tmp_top != f) {
            crips_tmp_frame* inner = crips_tmp_top;
            while (inner->head) {
                crips_str_alloc* a = inner->head;
                crips_tmp_detach(a);
                crips_xfree(a);
            }
            crips_tmp_top = inner->prev;
            inner->head = NULL;
        }
        if (crips_tmp_top == f) {
            while (f->head) {
                crips_str_alloc* a = f->head;
                crips_tmp_detach(a);
                crips_xfree(a);
            }
            crips_tmp_top = f->prev;
            f->head = NULL;
        }
    }
}

static void crips_tmp_frame_cleanup(crips_tmp_frame* f) {
    if (crips_tmp_top == f) crips_tmp_pop(f);
}

/* Detach every allocation from a static-initializer frame and restore the
   previous frame without freeing them. Static values live for process
   lifetime; the allocation registry still frees them at runtime cleanup. */
static void crips_tmp_park_and_pop(crips_tmp_frame* f) {
    if (!f) return;
    while (crips_tmp_top && crips_tmp_top != f) {
        crips_tmp_frame* inner = crips_tmp_top;
        while (inner->head) {
            crips_str_alloc* a = inner->head;
            crips_tmp_detach(a);
        }
        crips_tmp_top = inner->prev;
        inner->head = NULL;
    }
    if (crips_tmp_top == f) {
        while (f->head) {
            crips_str_alloc* a = f->head;
            crips_tmp_detach(a);
        }
        crips_tmp_top = f->prev;
        f->head = NULL;
    }
}

static crips_str crips_str_alloc_owned(size_t len) {
    crips_str_alloc* a = (crips_str_alloc*)crips_xmalloc(sizeof(crips_str_alloc) + len + 1);
    a->prev_frame = NULL;
    a->next_frame = NULL;
    a->frame = NULL;
    a->len = len;
    a->data[len] = 0;
    crips_tmp_attach(a);
    crips_str s = { a->data, len, a, 0 };
    return s;
}

static crips_str crips_str_from_raw_owned(char* raw, size_t len) {
    crips_str s = crips_str_alloc_owned(len);
    if (len && raw) memcpy((char*)s.p, raw, len);
    if (raw) crips_xfree(raw);
    return s;
}

static crips_str crips_str_clone(crips_str s) {
    crips_str r = crips_str_alloc_owned(s.len);
    if (s.len && s.p) memcpy((char*)r.p, s.p, s.len);
    r.ascii = s.ascii;
    return r;
}

static void crips_text_adopt(crips_str s) {
    if (s.owner) crips_tmp_detach((crips_str_alloc*)s.owner);
}

static void crips_text_attach_temp(crips_str s) {
    if (!s.owner) return;
    crips_str_alloc* a = (crips_str_alloc*)s.owner;
    if (!a->frame && crips_tmp_top) crips_tmp_attach(a);
}

static crips_str crips_text_adopt_val(crips_str s) {
    crips_text_adopt(s);
    return s;
}

static void crips_text_release(crips_str* s) {
    if (!s) return;
    if (s->owner) {
        crips_str_alloc* a = (crips_str_alloc*)s->owner;
        crips_tmp_detach(a);
        crips_xfree(a);
    }
    s->p = "";
    s->len = 0;
    s->owner = NULL;
}

static crips_str crips_text_escape_val(crips_str s, int to_caller) {
    if (!s.owner) return s;
    crips_str_alloc* a = (crips_str_alloc*)s.owner;
    crips_tmp_detach(a);
    crips_tmp_frame* target = NULL;
    if (crips_tmp_top) {
        if (to_caller) {
            crips_tmp_frame* f = crips_tmp_top;
            while (f && !f->is_function) f = f->prev;
            target = f ? f->prev : NULL;
        } else {
            target = crips_tmp_top->prev;
        }
    }
    if (target) {
        a->frame = target;
        a->prev_frame = NULL;
        a->next_frame = target->head;
        if (target->head) target->head->prev_frame = a;
        target->head = a;
    }
    return s;
}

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

static int crips_str_is_ascii(const char* p, size_t len) {
    for (size_t i = 0; i < len; i++) if ((unsigned char)p[i] >= 0x80) return 0;
    return 1;
}

static crips_str crips_str_lit(const char* p, size_t len) {
    crips_str s = { p, len, NULL, crips_str_is_ascii(p, len) };
    return s;
}

static crips_str crips_str_empty(void) {
    crips_str s = { "", 0, NULL, 1 };
    return s;
}

static crips_str crips_str_concat(crips_str a, crips_str b) {
    crips_str s = crips_str_alloc_owned(a.len + b.len);
    char* p = (char*)s.p;
    if (a.len) memcpy(p, a.p, a.len);
    if (b.len) memcpy(p + a.len, b.p, b.len);
    p[a.len + b.len] = 0;
    s.ascii = a.ascii && b.ascii;
    return s;
}

static void crips_str_append(crips_str* acc, crips_str part) {
    crips_str next = crips_str_concat(*acc, part);
    if (acc->owner) crips_text_release(acc);
    *acc = next;
}

static crips_str crips_str_concat_many(const crips_str* arr, size_t n) {
    size_t total = 0;
    int ascii = 1;
    for (size_t i = 0; i < n; i++) {
        total += arr[i].len;
        if (!arr[i].ascii) ascii = 0;
    }
    crips_str s = crips_str_alloc_owned(total);
    char* p = (char*)s.p;
    size_t at = 0;
    for (size_t i = 0; i < n; i++) {
        if (arr[i].len) memcpy(p + at, arr[i].p, arr[i].len);
        at += arr[i].len;
    }
    p[total] = 0;
    s.ascii = ascii;
    return s;
}

static crips_str crips_read_text_panic(crips_str path) {
    int ok = 0;
    crips_bytes b = crips_read_file(path, &ok);
    if (!ok) crips_panic("cannot read file");
    crips_str s = crips_str_from_raw_owned((char*)b.p, b.len);
    s.ascii = crips_str_is_ascii(s.p, s.len);
    return s;
}

static int crips_write_text(crips_str path, crips_str content) {
    return crips_write_file(path, content);
}

typedef struct { crips_str cmd; int64_t result; } crips_system_ctx;
static void crips_system_work(void* arg) {
    crips_system_ctx* c = (crips_system_ctx*)arg;
    char* p = (char*)malloc(c->cmd.len + 1);
    if (!p) crips_panic("out of memory");
    memcpy(p, c->cmd.p, c->cmd.len);
    p[c->cmd.len] = 0;
    c->result = (int64_t)system(p);
    free(p);
}
static int64_t crips_system(crips_str cmd) {
    crips_system_ctx ctx;
    ctx.cmd = cmd;
    ctx.result = 0;
    crips_block_run(crips_system_work, &ctx);
    return ctx.result;
}

static crips_str crips_str_from_cstr(const char* c) {
    crips_str s = { c, strlen(c), NULL };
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
    char buf[32];
    int n = snprintf(buf, sizeof(buf), "%lld", (long long)x);
    if (n < 0) n = 0;
    crips_str s = crips_str_alloc_owned((size_t)n);
    memcpy((char*)s.p, buf, (size_t)n + 1);
    return s;
}

static crips_str crips_u64_to_str(uint64_t x) {
    char buf[32];
    int n = snprintf(buf, sizeof(buf), "%llu", (unsigned long long)x);
    if (n < 0) n = 0;
    crips_str s = crips_str_alloc_owned((size_t)n);
    memcpy((char*)s.p, buf, (size_t)n + 1);
    return s;
}

static crips_str crips_f64_to_str(double x) {
    char buf[64];
    int n = snprintf(buf, sizeof(buf), "%.15g", x);
    if (n < 0) n = 0;
    crips_str s = crips_str_alloc_owned((size_t)n);
    memcpy((char*)s.p, buf, (size_t)n + 1);
    return s;
}

static crips_str crips_bool_to_str(bool b) {
    return b ? crips_str_lit("true", 4) : crips_str_lit("false", 5);
}

static crips_str crips_char_to_str(uint32_t c) {
    char buf[8];
    size_t n = 0;
    if (c < 0x80) { buf[n++] = (char)c; }
    else if (c < 0x800) { buf[n++] = (char)(0xC0 | (c >> 6)); buf[n++] = (char)(0x80 | (c & 0x3F)); }
    else if (c < 0x10000) { buf[n++] = (char)(0xE0 | (c >> 12)); buf[n++] = (char)(0x80 | ((c >> 6) & 0x3F)); buf[n++] = (char)(0x80 | (c & 0x3F)); }
    else { buf[n++] = (char)(0xF0 | (c >> 18)); buf[n++] = (char)(0x80 | ((c >> 12) & 0x3F)); buf[n++] = (char)(0x80 | ((c >> 6) & 0x3F)); buf[n++] = (char)(0x80 | (c & 0x3F)); }
    buf[n] = 0;
    crips_str s = crips_str_alloc_owned(n);
    memcpy((char*)s.p, buf, n + 1);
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
    crips_str r = crips_str_alloc_owned(b - a);
    if (b > a) memcpy((char*)r.p, s.p + a, b - a);
    r.ascii = s.ascii;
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
    crips_str r = crips_str_alloc_owned(e - s);
    if (e > s) memcpy((char*)r.p, a.p + s, e - s);
    return r;
}

/* byte buffers */
static crips_bytes crips_bytes_zeros(int64_t n) {
    if (n < 0) crips_panic("negative bytes length");
    uint8_t* p = (uint8_t*)crips_xcalloc((size_t)(n > 0 ? n : 1), 1);
    crips_bytes b = { p, (size_t)n };
    return b;
}

static crips_bytes crips_bytes_filled(int64_t n, uint8_t v) {
    if (n < 0) crips_panic("negative bytes length");
    uint8_t* p = (uint8_t*)crips_xmalloc((size_t)(n > 0 ? n : 1));
    if (n > 0) memset(p, v, (size_t)n);
    crips_bytes b = { p, (size_t)n };
    return b;
}

static crips_bytes crips_bytes_from_lit(const uint8_t* p, size_t len) {
    uint8_t* q = (uint8_t*)crips_xmalloc(len ? len : 1);
    if (len) memcpy(q, p, len);
    crips_bytes b = { q, len };
    return b;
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

typedef struct { crips_str path; int ok; crips_bytes result; } crips_read_file_ctx;
static void crips_read_file_work(void* arg) {
    crips_read_file_ctx* c = (crips_read_file_ctx*)arg;
    crips_str path = c->path;
    c->ok = 0;
    c->result.p = NULL;
    c->result.len = 0;
    char* p = (char*)malloc(path.len + 1);
    if (!p) crips_panic("out of memory");
    memcpy(p, path.p, path.len);
    p[path.len] = 0;
    FILE* f = fopen(p, "rb");
    free(p);
    if (!f) return;
    fseek(f, 0, SEEK_END);
    long n = ftell(f);
    fseek(f, 0, SEEK_SET);
    if (n < 0) n = 0;
    uint8_t* buf = (uint8_t*)crips_xmalloc((size_t)n + 1);
    size_t got = fread(buf, 1, (size_t)n, f);
    fclose(f);
    buf[got] = 0;
    c->ok = 1;
    c->result.p = buf;
    c->result.len = got;
}
static crips_bytes crips_read_file(crips_str path, int* ok) {
    crips_read_file_ctx ctx;
    ctx.path = path;
    ctx.ok = 0;
    ctx.result.p = NULL;
    ctx.result.len = 0;
    crips_block_run(crips_read_file_work, &ctx);
    *ok = ctx.ok;
    return ctx.result;
}

typedef struct { crips_str path; crips_str content; int result; } crips_write_file_ctx;
static void crips_write_file_work(void* arg) {
    crips_write_file_ctx* c = (crips_write_file_ctx*)arg;
    crips_str path = c->path;
    char* p = (char*)malloc(path.len + 1);
    if (!p) crips_panic("out of memory");
    memcpy(p, path.p, path.len);
    p[path.len] = 0;
    FILE* f = fopen(p, "wb");
    free(p);
    if (!f) { c->result = 0; return; }
    size_t w = fwrite(c->content.p, 1, c->content.len, f);
    int cl = fclose(f);
    c->result = w == c->content.len && cl == 0;
}
static int crips_write_file(crips_str path, crips_str content) {
    crips_write_file_ctx ctx;
    ctx.path = path;
    ctx.content = content;
    ctx.result = 0;
    crips_block_run(crips_write_file_work, &ctx);
    return ctx.result;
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

static crips_str crips_str_copy_range(const char* p, size_t n) {
    crips_str r = crips_str_alloc_owned(n);
    if (n) memcpy((char*)r.p, p, n);
    return r;
}

static crips_str* crips_text_split_arr(crips_str s, crips_str sep, size_t* out_n) {
    size_t cap = 8, n = 0;
    crips_str* arr = (crips_str*)crips_xmalloc(cap * sizeof(crips_str));
    if (sep.len == 0) {
        size_t i = 0;
        while (i < s.len) {
            unsigned char c = (unsigned char)s.p[i];
            size_t l = (c < 0x80) ? 1 : (c < 0xE0) ? 2 : (c < 0xF0) ? 3 : 4;
            if (i + l > s.len) l = 1;
            if (n == cap) { cap *= 2; arr = (crips_str*)crips_xrealloc(arr, cap * sizeof(crips_str)); }
            arr[n] = crips_str_copy_range(s.p + i, l); n++;
            i += l;
        }
    } else {
        size_t start = 0, i = 0;
        while (i + sep.len <= s.len) {
            if (memcmp(s.p + i, sep.p, sep.len) == 0) {
                if (n == cap) { cap *= 2; arr = (crips_str*)crips_xrealloc(arr, cap * sizeof(crips_str)); }
                arr[n] = crips_str_copy_range(s.p + start, i - start); n++;
                i += sep.len;
                start = i;
            } else {
                i++;
            }
        }
        if (n == cap) { cap *= 2; arr = (crips_str*)crips_xrealloc(arr, cap * sizeof(crips_str)); }
        arr[n] = crips_str_copy_range(s.p + start, s.len - start); n++;
    }
    *out_n = n;
    return arr;
}

/* Cooperative blocking primitives: when called from a stackful task, contended
   lock acquisition suspends the task instead of blocking a scheduler worker. */
static void crips_mutex_lock_blocking(pthread_mutex_t* mu) {
    if (!mu) crips_panic("mutex lock failed");
    if (crips_tls_task) {
        for (;;) {
            int rc = pthread_mutex_trylock(mu);
            if (rc == 0) return;
            if (rc != EBUSY) crips_panic("mutex lock failed");
            crips_coro_sleep(crips_tls_task, 1);
        }
    }
    if (pthread_mutex_lock(mu) != 0) crips_panic("mutex lock failed");
}

static void crips_rwlock_read_lock_blocking(pthread_rwlock_t* rw) {
    if (!rw) crips_panic("rwlock read lock failed");
    if (crips_tls_task) {
        for (;;) {
            int rc = pthread_rwlock_tryrdlock(rw);
            if (rc == 0) return;
            if (rc != EBUSY) crips_panic("rwlock read lock failed");
            crips_coro_sleep(crips_tls_task, 1);
        }
    }
    if (pthread_rwlock_rdlock(rw) != 0) crips_panic("rwlock read lock failed");
}

static void crips_rwlock_write_lock_blocking(pthread_rwlock_t* rw) {
    if (!rw) crips_panic("rwlock write lock failed");
    if (crips_tls_task) {
        for (;;) {
            int rc = pthread_rwlock_trywrlock(rw);
            if (rc == 0) return;
            if (rc != EBUSY) crips_panic("rwlock write lock failed");
            crips_coro_sleep(crips_tls_task, 1);
        }
    }
    if (pthread_rwlock_wrlock(rw) != 0) crips_panic("rwlock write lock failed");
}

/* ---- Runtime primitives exposed to crips library sets ---- */
#ifdef CRIPS_USE_CONCURRENCY
typedef struct {
    pthread_mutex_t mu;
    pthread_cond_t cv;
    int64_t* values;
    size_t head, tail, len, cap;
} crips_int_queue;
typedef struct {
    pthread_mutex_t mu;
    pthread_cond_t cv;
    crips_str* values;
    size_t head, tail, len, cap;
} crips_text_queue;

_Atomic int64_t* crips_as_atomic(int64_t handle) {
    return (_Atomic int64_t*)(intptr_t)handle;
}

int64_t crips_mutex_new(void) {
    pthread_mutex_t* m = (pthread_mutex_t*)crips_xmalloc(sizeof(pthread_mutex_t));
    if (pthread_mutex_init(m, NULL) != 0) crips_panic("mutex init failed");
    return (int64_t)(intptr_t)m;
}
bool crips_mutex_lock(int64_t handle) {
    crips_mutex_lock_blocking((pthread_mutex_t*)(intptr_t)handle);
    return true;
}
bool crips_mutex_unlock(int64_t handle) {
    return pthread_mutex_unlock((pthread_mutex_t*)(intptr_t)handle) == 0;
}
#endif

typedef struct crips_guard {
    void* owner;
    pthread_mutex_t* mu;
    pthread_rwlock_t* rw;
    int kind; /* 0 mutex, 1 rw-read, 2 rw-write */
    int released;
} crips_guard;

static void crips_guard_release(crips_guard* g) {
    if (!g || g->released) return;
    g->released = 1;
    if (g->kind == 0 && g->mu) pthread_mutex_unlock(g->mu);
    else if ((g->kind == 1 || g->kind == 2) && g->rw) pthread_rwlock_unlock(g->rw);
}

static crips_guard crips_guard_lock_mutex(void* owner, pthread_mutex_t* mu) {
    crips_guard g = { owner, mu, NULL, 0, 0 };
    crips_mutex_lock_blocking(mu);
    return g;
}

static int crips_guard_try_mutex(void* owner, pthread_mutex_t* mu, crips_guard* out) {
    int rc = pthread_mutex_trylock(mu);
    if (rc == 0) {
        out->owner = owner;
        out->mu = mu;
        out->rw = NULL;
        out->kind = 0;
        out->released = 0;
        return 1;
    }
    if (rc == EBUSY) return 0;
    crips_panic("mutex try-lock failed");
    return 0;
}

static crips_guard crips_guard_lock_rwread(void* owner, pthread_rwlock_t* rw) {
    crips_guard g = { owner, NULL, rw, 1, 0 };
    crips_rwlock_read_lock_blocking(rw);
    return g;
}

static int crips_guard_try_rwread(void* owner, pthread_rwlock_t* rw, crips_guard* out) {
    int rc = pthread_rwlock_tryrdlock(rw);
    if (rc == 0) {
        out->owner = owner;
        out->mu = NULL;
        out->rw = rw;
        out->kind = 1;
        out->released = 0;
        return 1;
    }
    if (rc == EBUSY) return 0;
    crips_panic("rwlock try-read-lock failed");
    return 0;
}

static crips_guard crips_guard_lock_rwwrite(void* owner, pthread_rwlock_t* rw) {
    crips_guard g = { owner, NULL, rw, 2, 0 };
    crips_rwlock_write_lock_blocking(rw);
    return g;
}

static int crips_guard_try_rwwrite(void* owner, pthread_rwlock_t* rw, crips_guard* out) {
    int rc = pthread_rwlock_trywrlock(rw);
    if (rc == 0) {
        out->owner = owner;
        out->mu = NULL;
        out->rw = rw;
        out->kind = 2;
        out->released = 0;
        return 1;
    }
    if (rc == EBUSY) return 0;
    crips_panic("rwlock try-write-lock failed");
    return 0;
}

static pthread_mutex_t* crips_mutex_init(void) {
    pthread_mutex_t* m = (pthread_mutex_t*)crips_xmalloc(sizeof(pthread_mutex_t));
    if (pthread_mutex_init(m, NULL) != 0) crips_panic("mutex init failed");
    return m;
}

static pthread_rwlock_t* crips_rwlock_init(void) {
    pthread_rwlock_t* l = (pthread_rwlock_t*)crips_xmalloc(sizeof(pthread_rwlock_t));
    if (pthread_rwlock_init(l, NULL) != 0) crips_panic("rwlock init failed");
    return l;
}

#ifdef CRIPS_USE_CONCURRENCY

int64_t crips_rwlock_new(void) {
    pthread_rwlock_t* l = (pthread_rwlock_t*)crips_xmalloc(sizeof(pthread_rwlock_t));
    if (pthread_rwlock_init(l, NULL) != 0) crips_panic("rwlock init failed");
    return (int64_t)(intptr_t)l;
}
bool crips_rwlock_read_lock(int64_t h) { crips_rwlock_read_lock_blocking((pthread_rwlock_t*)(intptr_t)h); return true; }
bool crips_rwlock_read_unlock(int64_t h) { return pthread_rwlock_unlock((pthread_rwlock_t*)(intptr_t)h) == 0; }
bool crips_rwlock_write_lock(int64_t h) { crips_rwlock_write_lock_blocking((pthread_rwlock_t*)(intptr_t)h); return true; }
bool crips_rwlock_write_unlock(int64_t h) { return pthread_rwlock_unlock((pthread_rwlock_t*)(intptr_t)h) == 0; }

int64_t crips_atomic_new(int64_t value) {
    _Atomic int64_t* p = (_Atomic int64_t*)crips_xmalloc(sizeof(_Atomic int64_t));
    atomic_init(p, value);
    return (int64_t)(intptr_t)p;
}
int64_t crips_atomic_load(int64_t h) { return atomic_load(crips_as_atomic(h)); }
bool crips_atomic_store(int64_t h, int64_t v) { atomic_store(crips_as_atomic(h), v); return true; }
int64_t crips_atomic_add(int64_t h, int64_t v) { return atomic_fetch_add(crips_as_atomic(h), v) + v; }
bool crips_atomic_cas(int64_t h, int64_t expected, int64_t desired) {
    int64_t exp = expected;
    return atomic_compare_exchange_strong(crips_as_atomic(h), &exp, desired);
}

static memory_order crips_atomic_order(int64_t order) {
    switch (order) {
        case 0: return memory_order_relaxed;
        case 1: return memory_order_acquire;
        case 2: return memory_order_release;
        case 3: return memory_order_acq_rel;
        default: return memory_order_seq_cst;
    }
}
static memory_order crips_atomic_fail_order(int64_t order) {
    switch (order) {
        case 0: return memory_order_relaxed;
        case 1: return memory_order_acquire;
        case 2: return memory_order_relaxed;
        case 3: return memory_order_acquire;
        default: return memory_order_seq_cst;
    }
}
int64_t crips_atomic_load_ex(int64_t h, int64_t order) {
    return atomic_load_explicit(crips_as_atomic(h), crips_atomic_order(order));
}
bool crips_atomic_store_ex(int64_t h, int64_t v, int64_t order) {
    atomic_store_explicit(crips_as_atomic(h), v, crips_atomic_order(order));
    return true;
}
int64_t crips_atomic_add_ex(int64_t h, int64_t v, int64_t order) {
    return atomic_fetch_add_explicit(crips_as_atomic(h), v, crips_atomic_order(order)) + v;
}
bool crips_atomic_cas_ex(int64_t h, int64_t expected, int64_t desired, int64_t order) {
    int64_t exp = expected;
    return atomic_compare_exchange_strong_explicit(
        crips_as_atomic(h), &exp, desired,
        crips_atomic_order(order), crips_atomic_fail_order(order));
}
int64_t crips_atomic_exchange_ex(int64_t h, int64_t v, int64_t order) {
    return atomic_exchange_explicit(crips_as_atomic(h), v, crips_atomic_order(order));
}
bool crips_atomic_fence(int64_t order) {
    atomic_thread_fence(crips_atomic_order(order));
    return true;
}

int64_t crips_cond_new(void) {
    pthread_cond_t* c = (pthread_cond_t*)crips_xmalloc(sizeof(pthread_cond_t));
    if (pthread_cond_init(c, NULL) != 0) crips_panic("condvar init failed");
    return (int64_t)(intptr_t)c;
}
bool crips_cond_wait(int64_t ch, int64_t mh) {
    pthread_cond_t* c = (pthread_cond_t*)(intptr_t)ch;
    pthread_mutex_t* m = (pthread_mutex_t*)(intptr_t)mh;
    return pthread_cond_wait(c, m) == 0;
}
bool crips_cond_wait_timeout(int64_t ch, int64_t mh, int64_t timeout_ms) {
    pthread_cond_t* c = (pthread_cond_t*)(intptr_t)ch;
    pthread_mutex_t* m = (pthread_mutex_t*)(intptr_t)mh;
    if (timeout_ms < 0) timeout_ms = 0;
    struct timespec ts;
    clock_gettime(CLOCK_REALTIME, &ts);
    int64_t add_ns = (timeout_ms % 1000) * 1000000L;
    ts.tv_sec += timeout_ms / 1000 + (ts.tv_nsec + add_ns) / 1000000000L;
    ts.tv_nsec = (ts.tv_nsec + add_ns) % 1000000000L;
    return pthread_cond_timedwait(c, m, &ts) == 0;
}
bool crips_cond_notify(int64_t ch) {
    return pthread_cond_signal((pthread_cond_t*)(intptr_t)ch) == 0;
}
bool crips_cond_notify_all(int64_t ch) {
    return pthread_cond_broadcast((pthread_cond_t*)(intptr_t)ch) == 0;
}

typedef struct {
    pthread_mutex_t mu;
    pthread_cond_t cv;
    int64_t count;
    int64_t waiting;
    int64_t generation;
} crips_barrier;
int64_t crips_barrier_new(int64_t count) {
    if (count < 1) count = 1;
    crips_barrier* b = (crips_barrier*)crips_xcalloc(1, sizeof(crips_barrier));
    pthread_mutex_init(&b->mu, NULL);
    pthread_cond_init(&b->cv, NULL);
    b->count = count;
    return (int64_t)(intptr_t)b;
}
bool crips_barrier_wait(int64_t h) {
    crips_barrier* b = (crips_barrier*)(intptr_t)h;
    if (!b) return false;
    pthread_mutex_lock(&b->mu);
    int64_t gen = b->generation;
    b->waiting++;
    if (b->waiting >= b->count) {
        b->waiting = 0;
        b->generation++;
        pthread_cond_broadcast(&b->cv);
    } else {
        while (gen == b->generation) pthread_cond_wait(&b->cv, &b->mu);
    }
    pthread_mutex_unlock(&b->mu);
    return true;
}

int64_t crips_cancel_new(void) {
    _Atomic bool* p = (_Atomic bool*)crips_xmalloc(sizeof(_Atomic bool));
    atomic_init(p, false);
    return (int64_t)(intptr_t)p;
}
bool crips_cancel_request(int64_t h) { atomic_store((_Atomic bool*)(intptr_t)h, true); return true; }
bool crips_cancel_is_cancelled(int64_t h) { return atomic_load((_Atomic bool*)(intptr_t)h); }

int64_t crips_chan_int_new(void) {
    crips_int_queue* q = (crips_int_queue*)crips_xcalloc(1, sizeof(crips_int_queue));
    pthread_mutex_init(&q->mu, NULL);
    pthread_cond_init(&q->cv, NULL);
    return (int64_t)(intptr_t)q;
}
bool crips_chan_int_send(int64_t h, int64_t value) {
    crips_int_queue* q = (crips_int_queue*)(intptr_t)h;
    pthread_mutex_lock(&q->mu);
    if (q->len == q->cap) {
        size_t nc = q->cap ? q->cap * 2 : 16;
        int64_t* nv = (int64_t*)crips_xmalloc(nc * sizeof(int64_t));
        for (size_t i = 0; i < q->len; i++) nv[i] = q->values[(q->head + i) % q->cap];
        if (q->values) crips_xfree(q->values);
        q->values = nv; q->cap = nc; q->head = 0; q->tail = q->len;
    }
    q->values[q->tail] = value;
    q->tail = (q->tail + 1) % q->cap;
    q->len++;
    pthread_cond_signal(&q->cv);
    pthread_mutex_unlock(&q->mu);
    return true;
}
int64_t crips_chan_int_recv(int64_t h) {
    crips_int_queue* q = (crips_int_queue*)(intptr_t)h;
    pthread_mutex_lock(&q->mu);
    while (q->len == 0) pthread_cond_wait(&q->cv, &q->mu);
    int64_t v = q->values[q->head];
    q->head = (q->head + 1) % q->cap;
    q->len--;
    pthread_mutex_unlock(&q->mu);
    return v;
}

int64_t crips_chan_text_new(void) {
    crips_text_queue* q = (crips_text_queue*)crips_xcalloc(1, sizeof(crips_text_queue));
    pthread_mutex_init(&q->mu, NULL);
    pthread_cond_init(&q->cv, NULL);
    return (int64_t)(intptr_t)q;
}
bool crips_chan_text_send(int64_t h, crips_str value) {
    crips_text_queue* q = (crips_text_queue*)(intptr_t)h;
    pthread_mutex_lock(&q->mu);
    if (q->len == q->cap) {
        size_t nc = q->cap ? q->cap * 2 : 8;
        crips_str* nv = (crips_str*)crips_xmalloc(nc * sizeof(crips_str));
        for (size_t i = 0; i < q->len; i++) nv[i] = q->values[(q->head + i) % q->cap];
        if (q->values) crips_xfree(q->values);
        q->values = nv; q->cap = nc; q->head = 0; q->tail = q->len;
    }
    crips_str stored = crips_str_clone(value);
    crips_text_adopt(stored);
    q->values[q->tail] = stored;
    q->tail = (q->tail + 1) % q->cap;
    q->len++;
    pthread_cond_signal(&q->cv);
    pthread_mutex_unlock(&q->mu);
    return true;
}
crips_str crips_chan_text_recv(int64_t h) {
    crips_text_queue* q = (crips_text_queue*)(intptr_t)h;
    pthread_mutex_lock(&q->mu);
    while (q->len == 0) pthread_cond_wait(&q->cv, &q->mu);
    crips_str v = q->values[q->head];
    q->head = (q->head + 1) % q->cap;
    q->len--;
    pthread_mutex_unlock(&q->mu);
    crips_text_attach_temp(v);
    return v;
}

int64_t crips_tcp_listen(int64_t port) {
    int fd = socket(AF_INET, SOCK_STREAM, 0);
    if (fd < 0) return -1;
    int yes = 1;
    setsockopt(fd, SOL_SOCKET, SO_REUSEADDR, &yes, sizeof(yes));
    struct sockaddr_in addr;
    memset(&addr, 0, sizeof(addr));
    addr.sin_family = AF_INET;
    addr.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    addr.sin_port = htons((uint16_t)port);
    if (bind(fd, (struct sockaddr*)&addr, sizeof(addr)) != 0) { close(fd); return -1; }
    if (listen(fd, 16) != 0) { close(fd); return -1; }
    return (int64_t)fd;
}
int64_t crips_tcp_local_port(int64_t fd) {
    struct sockaddr_in addr;
    socklen_t len = sizeof(addr);
    if (getsockname((int)fd, (struct sockaddr*)&addr, &len) != 0) return -1;
    return (int64_t)ntohs(addr.sin_port);
}
typedef struct { int64_t fd; int64_t result; } crips_tcp_accept_ctx;
static void crips_tcp_accept_work(void* arg) {
    crips_tcp_accept_ctx* c = (crips_tcp_accept_ctx*)arg;
    int fd = (int)c->fd;
    int cfd = accept(fd, NULL, NULL);
    c->result = cfd < 0 ? -1 : (int64_t)cfd;
}
int64_t crips_tcp_accept(int64_t fd) {
    crips_tcp_accept_ctx ctx;
    ctx.fd = fd;
    ctx.result = -1;
    crips_block_run(crips_tcp_accept_work, &ctx);
    return ctx.result;
}
typedef struct { crips_str host; int64_t port; int64_t result; } crips_tcp_connect_ctx;
static void crips_tcp_connect_work(void* arg) {
    crips_tcp_connect_ctx* c = (crips_tcp_connect_ctx*)arg;
    crips_str host = c->host;
    int64_t port = c->port;
    char buf[1024];
    size_t n = host.len < sizeof(buf) - 1 ? host.len : sizeof(buf) - 1;
    memcpy(buf, host.p, n);
    buf[n] = 0;
    struct addrinfo hints, *res = NULL;
    memset(&hints, 0, sizeof(hints));
    hints.ai_family = AF_UNSPEC;
    hints.ai_socktype = SOCK_STREAM;
    char pstr[32];
    snprintf(pstr, sizeof(pstr), "%lld", (long long)port);
    if (getaddrinfo(host.len ? buf : "127.0.0.1", pstr, &hints, &res) != 0 || !res) { c->result = -1; return; }
    int fd = -1;
    for (struct addrinfo* ai = res; ai; ai = ai->ai_next) {
        fd = socket(ai->ai_family, ai->ai_socktype, ai->ai_protocol);
        if (fd < 0) continue;
        if (connect(fd, ai->ai_addr, ai->ai_addrlen) == 0) break;
        close(fd);
        fd = -1;
    }
    freeaddrinfo(res);
    c->result = fd;
}
int64_t crips_tcp_connect(crips_str host, int64_t port) {
    crips_tcp_connect_ctx ctx;
    ctx.host = host;
    ctx.port = port;
    ctx.result = -1;
    crips_block_run(crips_tcp_connect_work, &ctx);
    return ctx.result;
}
typedef struct { int64_t fd; crips_str data; bool result; } crips_tcp_send_ctx;
static void crips_tcp_send_work(void* arg) {
    crips_tcp_send_ctx* c = (crips_tcp_send_ctx*)arg;
    size_t sent = 0;
    c->result = true;
    while (sent < c->data.len) {
        ssize_t n = send((int)c->fd, c->data.p + sent, c->data.len - sent, 0);
        if (n <= 0) { c->result = false; return; }
        sent += (size_t)n;
    }
}
bool crips_tcp_send(int64_t fd, crips_str data) {
    crips_tcp_send_ctx ctx;
    ctx.fd = fd;
    ctx.data = data;
    ctx.result = false;
    crips_block_run(crips_tcp_send_work, &ctx);
    return ctx.result;
}
typedef struct { int64_t fd; int64_t max_bytes; crips_str result; } crips_tcp_recv_ctx;
static void crips_tcp_recv_work(void* arg) {
    crips_tcp_recv_ctx* c = (crips_tcp_recv_ctx*)arg;
    int64_t max_bytes = c->max_bytes;
    if (max_bytes <= 0) max_bytes = 4096;
    char* buf = (char*)crips_xmalloc((size_t)max_bytes + 1);
    ssize_t n = recv((int)c->fd, buf, (size_t)max_bytes, 0);
    if (n < 0) n = 0;
    buf[n] = 0;
    c->result = crips_str_from_raw_owned(buf, (size_t)n);
}
crips_str crips_tcp_recv(int64_t fd, int64_t max_bytes) {
    crips_tcp_recv_ctx ctx;
    ctx.fd = fd;
    ctx.max_bytes = max_bytes;
    ctx.result = crips_str_empty();
    crips_block_run(crips_tcp_recv_work, &ctx);
    return ctx.result;
}
bool crips_tcp_close(int64_t fd) {
    return close((int)fd) == 0;
}

/* ---- Async I/O jobs on a dedicated helper pool ----
   Jobs run off the work-stealing scheduler's worker threads.  Awaiting a job
   from a scheduler worker helps execute queued crips tasks (so a single worker
   cannot deadlock when another task is needed to make I/O progress) and polls
   for helper completion. */
#define CRIPS_ASYNC_DEFAULT_WORKERS 4
#define CRIPS_ASYNC_MAX_HELPERS 16
#define CRIPS_ASYNC_MAX_RECV (64 * 1024 * 1024)
#define CRIPS_ASYNC_POLL_SLICE_MS 20

enum {
    CRIPS_ASYNC_READ_FILE = 1,
    CRIPS_ASYNC_WRITE_FILE = 2,
    CRIPS_ASYNC_TCP_CONNECT = 3,
    CRIPS_ASYNC_TCP_ACCEPT = 4,
    CRIPS_ASYNC_TCP_SEND = 5,
    CRIPS_ASYNC_TCP_RECV = 6,
    CRIPS_ASYNC_UDP_SEND = 7,
    CRIPS_ASYNC_UDP_RECV = 8,
    CRIPS_ASYNC_DNS_RESOLVE = 9
};

enum {
    CRIPS_ASYNC_WAIT_READY = 1,
    CRIPS_ASYNC_WAIT_ERROR = -1,
    CRIPS_ASYNC_WAIT_STOPPED = -2,
    CRIPS_ASYNC_WAIT_CANCELLED = -3,
    CRIPS_ASYNC_WAIT_TIMED_OUT = -4
};

typedef struct crips_async_job {
    int kind;
    pthread_mutex_t mu;
    pthread_cond_t cv;
    int done;
    int ok;
    int64_t result_fd;
    crips_str result_text;
    int result_text_owned;
    char error[256];
    _Atomic int cancelled;
    _Atomic int refs;
    crips_cancel_token* owner_token;
    int64_t deadline_ms;
    int64_t handle;
    crips_str arg_text;
    crips_str arg_text2;
    int64_t arg1;
    int64_t arg2;
    struct crips_async_job* q_next;
} crips_async_job;

typedef struct {
    uint32_t generation;
    int in_use;
    int next_free;
    crips_async_job* job;
} crips_async_slot;

static pthread_mutex_t crips_async_mu = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t crips_async_cv = PTHREAD_COND_INITIALIZER;
static pthread_once_t crips_async_once = PTHREAD_ONCE_INIT;
static pthread_t crips_async_threads[CRIPS_ASYNC_MAX_HELPERS];
static int crips_async_helper_count = 0;
static int crips_async_busy_count = 0;
static int crips_async_queue_len = 0;
static int crips_async_started = 0;
static int crips_async_stopping = 0;
static crips_async_job* crips_async_q_head = NULL;
static crips_async_job* crips_async_q_tail = NULL;
static crips_async_slot* crips_async_slots = NULL;
static size_t crips_async_slot_count = 0;
static size_t crips_async_slot_cap = 0;
static int crips_async_free_head = -1;

static crips_str crips_async_copy_str(crips_str s) {
    crips_str r = crips_str_clone(s);
    crips_text_adopt(r);
    return r;
}

static void crips_async_complete_impl(crips_async_job* j, int ok, int64_t fd, crips_str text, int owns_text, const char* err) {
    pthread_mutex_lock(&j->mu);
    if (j->done) {
        pthread_mutex_unlock(&j->mu);
        if (fd >= 0) close((int)fd);
        if (owns_text) crips_text_release(&text);
        return;
    }
    if (owns_text) crips_text_adopt(text);
    j->ok = ok ? 1 : 0;
    j->result_fd = fd;
    j->result_text = text;
    j->result_text_owned = owns_text ? 1 : 0;
    if (!ok) {
        if (err && *err) snprintf(j->error, sizeof(j->error), "%s", err);
        else if (!j->error[0]) snprintf(j->error, sizeof(j->error), "async operation failed");
    } else {
        j->error[0] = 0;
    }
    j->done = 1;
    pthread_cond_broadcast(&j->cv);
    pthread_mutex_unlock(&j->mu);
    crips_sched_poke_sleepers();
}

static void crips_async_complete(crips_async_job* j, int ok, int64_t fd, crips_str text, const char* err) {
    crips_async_complete_impl(j, ok, fd, text, 0, err);
}

static void crips_async_complete_owned(crips_async_job* j, int64_t fd, crips_str text) {
    crips_async_complete_impl(j, 1, fd, text, 1, NULL);
}

static void crips_async_retain(crips_async_job* j) {
    atomic_fetch_add(&j->refs, 1);
}

static void crips_async_unref(crips_async_job* j) {
    if (!j) return;
    if (atomic_fetch_sub(&j->refs, 1) != 1) return;
    pthread_mutex_lock(&j->mu);
    if (j->result_fd >= 0) {
        close((int)j->result_fd);
        j->result_fd = -1;
    }
    crips_text_release(&j->result_text);
    j->result_text_owned = 0;
    crips_text_release(&j->arg_text);
    crips_text_release(&j->arg_text2);
    pthread_mutex_unlock(&j->mu);
    pthread_mutex_destroy(&j->mu);
    pthread_cond_destroy(&j->cv);
    crips_xfree(j);
}

static int crips_async_is_stopping(void) {
    pthread_mutex_lock(&crips_async_mu);
    int stopping = crips_async_stopping;
    pthread_mutex_unlock(&crips_async_mu);
    return stopping;
}

static int64_t crips_async_now_ms(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (int64_t)ts.tv_sec * 1000 + (int64_t)(ts.tv_nsec / 1000000L);
}

static int crips_async_job_expired(crips_async_job* j) {
    int64_t deadline = j->deadline_ms;
    if (deadline == 0) return 0;
    if (deadline < 0) return 1;
    return crips_async_now_ms() >= deadline;
}

static int crips_async_fail_pending(crips_async_job* j, const char* msg) {
    pthread_mutex_lock(&j->mu);
    if (j->done) {
        pthread_mutex_unlock(&j->mu);
        return 0;
    }
    j->ok = 0;
    j->result_fd = -1;
    snprintf(j->error, sizeof(j->error), "%s", msg);
    j->done = 1;
    atomic_store(&j->cancelled, 1);
    pthread_cond_broadcast(&j->cv);
    pthread_mutex_unlock(&j->mu);
    crips_sched_poke_sleepers();
    return 1;
}

static void crips_async_apply_deadline(crips_async_job* j) {
    if (crips_async_job_expired(j)) crips_async_fail_pending(j, "async operation timed out");
}

static const char* crips_async_abort_reason(crips_async_job* j) {
    if (crips_async_is_stopping()) return "async runtime shutting down";
    if (atomic_load(&j->cancelled)) return "async operation cancelled";
    if (j->owner_token && crips_token_is_cancelled(j->owner_token)) return "async operation cancelled";
    if (crips_async_job_expired(j)) return "async operation timed out";
    return NULL;
}

static int crips_async_wait_fd_events(crips_async_job* j, int fd, short events, short* revents_out) {
    if (revents_out) *revents_out = 0;
    for (;;) {
        if (crips_async_is_stopping()) return CRIPS_ASYNC_WAIT_STOPPED;
        if (atomic_load(&j->cancelled)) return CRIPS_ASYNC_WAIT_CANCELLED;
        int slice = CRIPS_ASYNC_POLL_SLICE_MS;
        if (j->deadline_ms != 0) {
            if (j->deadline_ms < 0) return CRIPS_ASYNC_WAIT_TIMED_OUT;
            int64_t remaining = j->deadline_ms - crips_async_now_ms();
            if (remaining <= 0) return CRIPS_ASYNC_WAIT_TIMED_OUT;
            if (remaining < slice) slice = (int)remaining;
            if (slice < 1) slice = 1;
        }
        struct pollfd pfd;
        pfd.fd = fd;
        pfd.events = events;
        pfd.revents = 0;
        int r = poll(&pfd, 1, slice);
        if (r > 0) {
            if (revents_out) *revents_out = pfd.revents;
            if (pfd.revents & POLLNVAL) { errno = EBADF; return CRIPS_ASYNC_WAIT_ERROR; }
            return CRIPS_ASYNC_WAIT_READY;
        }
        if (r < 0 && errno != EINTR) return CRIPS_ASYNC_WAIT_ERROR;
    }
}

static int crips_async_wait_fd(crips_async_job* j, int fd, short events) {
    return crips_async_wait_fd_events(j, fd, events, NULL);
}

static void crips_async_delay_slice(crips_async_job* j) {
    int slice = CRIPS_ASYNC_POLL_SLICE_MS;
    if (j->deadline_ms != 0) {
        if (j->deadline_ms < 0) {
            slice = 1;
        } else {
            int64_t remaining = j->deadline_ms - crips_async_now_ms();
            if (remaining <= 0) slice = 1;
            else if (remaining < slice) slice = (int)remaining;
        }
    }
    if (slice < 1) slice = 1;
    poll(NULL, 0, slice);
}

static void crips_async_wait_message(int wait, const char* prefix, char* msg, size_t msgcap) {
    if (wait == CRIPS_ASYNC_WAIT_STOPPED) snprintf(msg, msgcap, "async runtime shutting down");
    else if (wait == CRIPS_ASYNC_WAIT_CANCELLED) snprintf(msg, msgcap, "async operation cancelled");
    else if (wait == CRIPS_ASYNC_WAIT_TIMED_OUT) snprintf(msg, msgcap, "async operation timed out");
    else snprintf(msg, msgcap, "%s: %s", prefix, strerror(errno));
}

/* ---- Owned resolver pool for async DNS and hostname-based I/O ----
   getaddrinfo() itself is an uninterruptible system call.  Async helpers never
   call it directly: they submit a refcounted request to this owned pool and
   wait cooperatively for completion, cancellation, or their deadline.  A
   cancelled/timed-out helper marks the request abandoned and returns at once;
   the resolver worker discards the result when getaddrinfo returns, releases
   the request, and is joined by runtime shutdown.  Requests are never
   detached, and numeric hosts bypass the pool entirely. */
#define CRIPS_DNS_DEFAULT_WORKERS 4
#define CRIPS_DNS_MAX_WORKERS 16

typedef struct crips_dns_request {
    _Atomic int refs;
    pthread_mutex_t mu;
    pthread_cond_t cv;
    int done;
    int abandoned;
    int gai;
    struct addrinfo* res;
    char* host;
    char* service;
    struct addrinfo hints;
    struct crips_dns_request* q_next;
} crips_dns_request;

static pthread_mutex_t crips_dns_mu = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t crips_dns_cv = PTHREAD_COND_INITIALIZER;
static pthread_once_t crips_dns_once = PTHREAD_ONCE_INIT;
static pthread_t crips_dns_threads[CRIPS_DNS_MAX_WORKERS];
static int crips_dns_worker_count = 0;
static int crips_dns_started = 0;
static int crips_dns_stopping = 0;
static int crips_dns_busy_count = 0;
static int crips_dns_queue_len = 0;
static crips_dns_request* crips_dns_head = NULL;
static crips_dns_request* crips_dns_tail = NULL;

static char* crips_dns_copy_cstr(const char* s) {
    if (!s) return NULL;
    size_t n = strlen(s);
    char* p = (char*)crips_xmalloc(n + 1);
    memcpy(p, s, n + 1);
    return p;
}

static crips_dns_request* crips_dns_request_new(const char* host, const char* service, const struct addrinfo* hints) {
    crips_dns_request* req = (crips_dns_request*)crips_xcalloc(1, sizeof(crips_dns_request));
    atomic_init(&req->refs, 1);
    pthread_mutex_init(&req->mu, NULL);
    pthread_cond_init(&req->cv, NULL);
    req->host = crips_dns_copy_cstr(host);
    req->service = crips_dns_copy_cstr(service);
    req->hints = *hints;
    return req;
}

static void crips_dns_request_retain(crips_dns_request* req) {
    atomic_fetch_add(&req->refs, 1);
}

static void crips_dns_request_release(crips_dns_request* req) {
    if (!req) return;
    if (atomic_fetch_sub(&req->refs, 1) != 1) return;
    if (req->res) freeaddrinfo(req->res);
    if (req->host) crips_xfree(req->host);
    if (req->service) crips_xfree(req->service);
    pthread_mutex_destroy(&req->mu);
    pthread_cond_destroy(&req->cv);
    crips_xfree(req);
}

static int crips_dns_env_workers(void) {
    const char* env = getenv("CRIPS_DNS_WORKERS");
    if (env && *env) {
        char* end = NULL;
        long v = strtol(env, &end, 10);
        if (end && *end == 0 && v >= 1 && v <= CRIPS_DNS_MAX_WORKERS) return (int)v;
    }
    return CRIPS_DNS_DEFAULT_WORKERS;
}

static void* crips_dns_worker_main(void* arg) {
    (void)arg;
    for (;;) {
        pthread_mutex_lock(&crips_dns_mu);
        while (!crips_dns_head && !crips_dns_stopping)
            pthread_cond_wait(&crips_dns_cv, &crips_dns_mu);
        if (!crips_dns_head && crips_dns_stopping) {
            pthread_mutex_unlock(&crips_dns_mu);
            return NULL;
        }
        crips_dns_request* req = crips_dns_head;
        crips_dns_head = req->q_next;
        if (!crips_dns_head) crips_dns_tail = NULL;
        req->q_next = NULL;
        crips_dns_queue_len--;
        crips_dns_busy_count++;
        pthread_mutex_unlock(&crips_dns_mu);

        pthread_mutex_lock(&req->mu);
        int abandoned = req->abandoned;
        pthread_mutex_unlock(&req->mu);
        struct addrinfo* res = NULL;
        int gai = EAI_AGAIN;
        if (!abandoned) {
            gai = getaddrinfo(req->host, req->service, &req->hints, &res);
        }
        pthread_mutex_lock(&req->mu);
        if (req->abandoned) {
            if (res) freeaddrinfo(res);
            req->res = NULL;
            req->gai = gai;
        } else {
            req->res = res;
            req->gai = gai;
        }
        req->done = 1;
        pthread_cond_broadcast(&req->cv);
        pthread_mutex_unlock(&req->mu);
        crips_dns_request_release(req);

        pthread_mutex_lock(&crips_dns_mu);
        crips_dns_busy_count--;
        pthread_mutex_unlock(&crips_dns_mu);
    }
}

static void crips_dns_start_worker_locked(void) {
    if (crips_dns_worker_count >= CRIPS_DNS_MAX_WORKERS) return;
    int idx = crips_dns_worker_count;
    if (pthread_create(&crips_dns_threads[idx], NULL, crips_dns_worker_main, NULL) != 0)
        crips_task_abort("failed to start async resolver worker");
    crips_dns_worker_count++;
}

static void crips_dns_init(void) {
    int configured = crips_dns_env_workers();
    pthread_mutex_lock(&crips_dns_mu);
    for (int i = 0; i < configured; i++) crips_dns_start_worker_locked();
    crips_dns_started = 1;
    pthread_mutex_unlock(&crips_dns_mu);
}

static void crips_dns_ensure(void) {
    pthread_once(&crips_dns_once, crips_dns_init);
}

static int crips_dns_submit(crips_dns_request* req) {
    pthread_mutex_lock(&crips_dns_mu);
    if (!crips_dns_started || crips_dns_stopping) {
        pthread_mutex_unlock(&crips_dns_mu);
        return 0;
    }
    crips_dns_request_retain(req);
    req->q_next = NULL;
    if (crips_dns_tail) crips_dns_tail->q_next = req;
    else crips_dns_head = req;
    crips_dns_tail = req;
    crips_dns_queue_len++;
    int desired = crips_dns_busy_count + crips_dns_queue_len;
    if (desired > CRIPS_DNS_MAX_WORKERS) desired = CRIPS_DNS_MAX_WORKERS;
    while (crips_dns_worker_count < desired) crips_dns_start_worker_locked();
    pthread_cond_broadcast(&crips_dns_cv);
    pthread_mutex_unlock(&crips_dns_mu);
    return 1;
}

/* Returns 1 when the lookup completed (even with a resolver error in *out_gai),
   0 when cancelled/timed out/stopping (msg receives the reason). */
static int crips_dns_lookup(crips_async_job* j, const char* host, const char* service,
                            const struct addrinfo* hints, struct addrinfo** out_res,
                            int* out_gai, char* msg, size_t msgcap) {
    *out_res = NULL;
    *out_gai = 0;
    if (host && *host) {
        struct addrinfo numeric_hints = *hints;
        numeric_hints.ai_flags |= AI_NUMERICHOST;
        struct addrinfo* numeric = NULL;
        int ng = getaddrinfo(host, service, &numeric_hints, &numeric);
        if (ng == 0 && numeric) {
            *out_res = numeric;
            return 1;
        }
    }
    const char* aborted = crips_async_abort_reason(j);
    if (aborted) {
        snprintf(msg, msgcap, "%s", aborted);
        return 0;
    }
    crips_dns_ensure();
    crips_dns_request* req = crips_dns_request_new(host, service, hints);
    if (!crips_dns_submit(req)) {
        crips_dns_request_release(req);
        snprintf(msg, msgcap, "%s",
                 crips_async_is_stopping() ? "async runtime shutting down" : "async resolver unavailable");
        return 0;
    }
    for (;;) {
        aborted = crips_async_abort_reason(j);
        pthread_mutex_lock(&req->mu);
        if (req->done) {
            if (aborted) {
                if (req->res) {
                    freeaddrinfo(req->res);
                    req->res = NULL;
                }
                req->abandoned = 1;
                pthread_mutex_unlock(&req->mu);
                crips_dns_request_release(req);
                snprintf(msg, msgcap, "%s", aborted);
                return 0;
            }
            *out_res = req->res;
            req->res = NULL;
            *out_gai = req->gai;
            pthread_mutex_unlock(&req->mu);
            crips_dns_request_release(req);
            return 1;
        }
        if (aborted) {
            req->abandoned = 1;
            pthread_mutex_unlock(&req->mu);
            crips_dns_request_release(req);
            snprintf(msg, msgcap, "%s", aborted);
            return 0;
        }
        int wait_ms = CRIPS_ASYNC_POLL_SLICE_MS;
        if (j->deadline_ms != 0) {
            if (j->deadline_ms < 0) {
                wait_ms = 1;
            } else {
                int64_t rem = j->deadline_ms - crips_async_now_ms();
                if (rem <= 0) wait_ms = 1;
                else if (rem < wait_ms) wait_ms = (int)rem;
            }
        }
        if (wait_ms < 1) wait_ms = 1;
        struct timespec ts;
        clock_gettime(CLOCK_REALTIME, &ts);
        ts.tv_sec += (time_t)(wait_ms / 1000);
        ts.tv_nsec += (long)((wait_ms % 1000) * 1000000L);
        if (ts.tv_nsec >= 1000000000L) {
            ts.tv_sec++;
            ts.tv_nsec -= 1000000000L;
        }
        pthread_cond_timedwait(&req->cv, &req->mu, &ts);
        pthread_mutex_unlock(&req->mu);
    }
}

static void crips_dns_shutdown(void) {
    pthread_mutex_lock(&crips_dns_mu);
    if (!crips_dns_started || crips_dns_stopping) {
        pthread_mutex_unlock(&crips_dns_mu);
        return;
    }
    crips_dns_stopping = 1;
    int workers = crips_dns_worker_count;
    crips_dns_request* queued = crips_dns_head;
    crips_dns_head = NULL;
    crips_dns_tail = NULL;
    crips_dns_queue_len = 0;
    pthread_cond_broadcast(&crips_dns_cv);
    pthread_mutex_unlock(&crips_dns_mu);
    while (queued) {
        crips_dns_request* next = queued->q_next;
        queued->q_next = NULL;
        pthread_mutex_lock(&queued->mu);
        if (queued->res) {
            freeaddrinfo(queued->res);
            queued->res = NULL;
        }
        queued->abandoned = 1;
        queued->done = 1;
        queued->gai = EAI_AGAIN;
        pthread_cond_broadcast(&queued->cv);
        pthread_mutex_unlock(&queued->mu);
        crips_dns_request_release(queued);
        queued = next;
    }
    for (int i = 0; i < workers; i++) pthread_join(crips_dns_threads[i], NULL);
    pthread_mutex_lock(&crips_dns_mu);
    crips_dns_worker_count = 0;
    crips_dns_busy_count = 0;
    crips_dns_started = 0;
    pthread_mutex_unlock(&crips_dns_mu);
}

static void crips_async_exec_read_file(crips_async_job* j) {
    char msg[256];
    const char* aborted = crips_async_abort_reason(j);
    if (aborted) {
        crips_async_complete(j, 0, -1, crips_str_empty(), aborted);
        return;
    }
    int fd = open(j->arg_text.p, O_RDONLY | O_NONBLOCK | O_CLOEXEC);
    if (fd < 0) {
        snprintf(msg, sizeof(msg), "cannot read file: %s", strerror(errno));
        crips_async_complete(j, 0, -1, crips_str_empty(), msg);
        return;
    }
    size_t cap = 4096;
    struct stat st;
    int is_fifo = 0;
    if (fstat(fd, &st) == 0) {
        is_fifo = S_ISFIFO(st.st_mode) ? 1 : 0;
        if (S_ISREG(st.st_mode) && st.st_size > 0 &&
            (uint64_t)st.st_size < (uint64_t)SIZE_MAX - 1) {
            cap = (size_t)st.st_size + 1;
        }
    }
    char* buf = (char*)crips_xmalloc(cap);
    size_t len = 0;
    for (;;) {
        aborted = crips_async_abort_reason(j);
        if (aborted) {
            close(fd);
            crips_xfree(buf);
            crips_async_complete(j, 0, -1, crips_str_empty(), aborted);
            return;
        }
        if (len + 1 >= cap) {
            if (cap > SIZE_MAX / 2) {
                close(fd);
                crips_xfree(buf);
                crips_async_complete(j, 0, -1, crips_str_empty(), "file too large");
                return;
            }
            cap *= 2;
            buf = (char*)crips_xrealloc(buf, cap);
        }
        ssize_t n = read(fd, buf + len, cap - len - 1);
        if (n < 0) {
            int e = errno;
            if (e == EINTR) continue;
            if (e == EAGAIN || e == EWOULDBLOCK) {
                int wr = crips_async_wait_fd(j, fd, POLLIN);
                if (wr == CRIPS_ASYNC_WAIT_READY) continue;
                if (wr == CRIPS_ASYNC_WAIT_ERROR)
                    snprintf(msg, sizeof(msg), "read poll failed: %s", strerror(errno));
                else
                    crips_async_wait_message(wr, "read poll failed", msg, sizeof(msg));
                close(fd);
                crips_xfree(buf);
                crips_async_complete(j, 0, -1, crips_str_empty(), msg);
                return;
            }
            snprintf(msg, sizeof(msg), "cannot read file: %s", strerror(e));
            close(fd);
            crips_xfree(buf);
            crips_async_complete(j, 0, -1, crips_str_empty(), msg);
            return;
        }
        if (n == 0) {
            if (!is_fifo) break;
            /* A nonblocking FIFO read returns 0 while no writer is attached;
               wait cooperatively for data or writer-close instead of treating
               that as EOF, matching blocking open/read semantics. */
            short revents = 0;
            int wr = crips_async_wait_fd_events(j, fd, POLLIN, &revents);
            if (wr == CRIPS_ASYNC_WAIT_READY) {
                if (revents & POLLIN) continue;
                break;
            }
            if (wr == CRIPS_ASYNC_WAIT_ERROR)
                snprintf(msg, sizeof(msg), "read poll failed: %s", strerror(errno));
            else
                crips_async_wait_message(wr, "read poll failed", msg, sizeof(msg));
            close(fd);
            crips_xfree(buf);
            crips_async_complete(j, 0, -1, crips_str_empty(), msg);
            return;
        }
        len += (size_t)n;
    }
    close(fd);
    aborted = crips_async_abort_reason(j);
    if (aborted) {
        crips_xfree(buf);
        crips_async_complete(j, 0, -1, crips_str_empty(), aborted);
        return;
    }
    buf[len] = 0;
    crips_str out = crips_str_from_raw_owned(buf, len);
    crips_async_complete_owned(j, -1, out);
}

static void crips_async_exec_write_file(crips_async_job* j) {
    char msg[256];
    const char* aborted = crips_async_abort_reason(j);
    if (aborted) {
        crips_async_complete(j, 0, -1, crips_str_empty(), aborted);
        return;
    }
    struct stat pst;
    int target_fifo = stat(j->arg_text.p, &pst) == 0 && S_ISFIFO(pst.st_mode);
    int fd = -1;
    for (;;) {
        aborted = crips_async_abort_reason(j);
        if (aborted) {
            crips_async_complete(j, 0, -1, crips_str_empty(), aborted);
            return;
        }
        fd = open(j->arg_text.p, O_WRONLY | O_CREAT | O_TRUNC | O_NONBLOCK | O_CLOEXEC, 0666);
        if (fd >= 0) break;
        int open_err = errno;
        if (target_fifo && open_err == ENXIO) {
            /* Nonblocking FIFO write open fails until a reader attaches;
               wait in cancellation-aware slices like a blocking open. */
            crips_async_delay_slice(j);
            continue;
        }
        snprintf(msg, sizeof(msg), "cannot write file: %s", strerror(open_err));
        crips_async_complete(j, 0, -1, crips_str_empty(), msg);
        return;
    }
    size_t want = j->arg_text2.len;
    size_t sent = 0;
    while (sent < want) {
        aborted = crips_async_abort_reason(j);
        if (aborted) {
            close(fd);
            crips_async_complete(j, 0, -1, crips_str_empty(), aborted);
            return;
        }
        ssize_t n = write(fd, j->arg_text2.p + sent, want - sent);
        if (n < 0) {
            int e = errno;
            if (e == EINTR) continue;
            if (e == EAGAIN || e == EWOULDBLOCK) {
                int wr = crips_async_wait_fd(j, fd, POLLOUT);
                if (wr == CRIPS_ASYNC_WAIT_READY) continue;
                if (wr == CRIPS_ASYNC_WAIT_ERROR)
                    snprintf(msg, sizeof(msg), "write poll failed: %s", strerror(errno));
                else
                    crips_async_wait_message(wr, "write poll failed", msg, sizeof(msg));
            } else {
                snprintf(msg, sizeof(msg), "cannot write file: %s", strerror(e));
            }
            close(fd);
            crips_async_complete(j, 0, -1, crips_str_empty(), msg);
            return;
        }
        if (n == 0) {
            close(fd);
            crips_async_complete(j, 0, -1, crips_str_empty(), "cannot write file: short write");
            return;
        }
        sent += (size_t)n;
    }
    int close_rc = close(fd);
    int close_err = close_rc != 0 ? errno : 0;
    aborted = crips_async_abort_reason(j);
    if (aborted) {
        crips_async_complete(j, 0, -1, crips_str_empty(), aborted);
        return;
    }
    if (close_rc != 0) {
        snprintf(msg, sizeof(msg), "cannot close file: %s", strerror(close_err));
        crips_async_complete(j, 0, -1, crips_str_empty(), msg);
        return;
    }
    crips_async_complete(j, 1, -1, crips_str_empty(), NULL);
}

static int crips_async_do_connect(crips_async_job* j, const char* host, int64_t port, char* msg, size_t msgcap) {
    const char* aborted = crips_async_abort_reason(j);
    if (aborted) {
        snprintf(msg, msgcap, "%s", aborted);
        return -1;
    }
    if (port <= 0 || port > 65535) {
        snprintf(msg, msgcap, "invalid port");
        return -1;
    }
    struct addrinfo hints, *res = NULL;
    memset(&hints, 0, sizeof(hints));
    hints.ai_family = AF_UNSPEC;
    hints.ai_socktype = SOCK_STREAM;
    char pstr[32];
    snprintf(pstr, sizeof(pstr), "%lld", (long long)port);
    int gai = 0;
    if (!crips_dns_lookup(j, (host && *host) ? host : "127.0.0.1", pstr, &hints,
                          &res, &gai, msg, msgcap)) {
        return -1;
    }
    if (gai != 0 || !res) {
        if (gai != 0) snprintf(msg, msgcap, "resolve failed: %s", gai_strerror(gai));
        else snprintf(msg, msgcap, "resolve failed: no addresses");
        return -1;
    }
    aborted = crips_async_abort_reason(j);
    if (aborted) {
        freeaddrinfo(res);
        snprintf(msg, msgcap, "%s", aborted);
        return -1;
    }
    int fd = -1;
    int last_err = 0;
    int msg_set = 0;
    for (struct addrinfo* ai = res; ai; ai = ai->ai_next) {
        aborted = crips_async_abort_reason(j);
        if (aborted) {
            snprintf(msg, msgcap, "%s", aborted);
            msg_set = 1;
            break;
        }
        int s = socket(ai->ai_family, ai->ai_socktype, ai->ai_protocol);
        if (s < 0) { last_err = errno; continue; }
        int flags = fcntl(s, F_GETFL, 0);
        if (flags >= 0) fcntl(s, F_SETFL, flags | O_NONBLOCK);
        int r = connect(s, ai->ai_addr, ai->ai_addrlen);
        if (r == 0) {
            if (flags >= 0) fcntl(s, F_SETFL, flags);
            fd = s;
            break;
        }
        int ce = errno;
        if (ce == EINPROGRESS) {
            int wr = crips_async_wait_fd(j, s, POLLOUT);
            if (wr == CRIPS_ASYNC_WAIT_READY) {
                int soerr = 0;
                socklen_t sl = sizeof(soerr);
                if (getsockopt(s, SOL_SOCKET, SO_ERROR, &soerr, &sl) == 0 && soerr == 0) {
                    if (flags >= 0) fcntl(s, F_SETFL, flags);
                    fd = s;
                    break;
                }
                last_err = soerr ? soerr : errno;
            } else if (wr == CRIPS_ASYNC_WAIT_ERROR) {
                last_err = errno;
            } else {
                crips_async_wait_message(wr, "connect poll failed", msg, msgcap);
                msg_set = 1;
                close(s);
                break;
            }
        } else {
            last_err = ce;
        }
        close(s);
    }
    freeaddrinfo(res);
    if (fd >= 0) {
        aborted = crips_async_abort_reason(j);
        if (aborted) {
            close(fd);
            fd = -1;
            snprintf(msg, msgcap, "%s", aborted);
            msg_set = 1;
        }
    }
    if (fd < 0 && !msg_set) {
        if (last_err == 0) last_err = ECONNREFUSED;
        snprintf(msg, msgcap, "connect failed: %s", strerror(last_err));
    }
    return fd;
}

static void crips_async_exec_tcp_connect(crips_async_job* j) {
    char msg[256];
    msg[0] = 0;
    int fd = crips_async_do_connect(j, j->arg_text.p, j->arg1, msg, sizeof(msg));
    if (fd < 0) crips_async_complete(j, 0, -1, crips_str_empty(), msg);
    else crips_async_complete(j, 1, (int64_t)fd, crips_str_empty(), NULL);
}

static void crips_async_exec_tcp_accept(crips_async_job* j) {
    char msg[256];
    if (j->arg1 < 0) {
        crips_async_complete(j, 0, -1, crips_str_empty(), "invalid listener handle");
        return;
    }
    int lfd = (int)j->arg1;
    int fd = -1;
    for (;;) {
        int wr = crips_async_wait_fd(j, lfd, POLLIN);
        if (wr != CRIPS_ASYNC_WAIT_READY) {
            if (wr == CRIPS_ASYNC_WAIT_ERROR)
                snprintf(msg, sizeof(msg), "accept poll failed: %s", strerror(errno));
            else
                crips_async_wait_message(wr, "accept poll failed", msg, sizeof(msg));
            break;
        }
        int c = accept(lfd, NULL, NULL);
        if (c >= 0) {
            const char* aborted = crips_async_abort_reason(j);
            if (aborted) {
                close(c);
                snprintf(msg, sizeof(msg), "%s", aborted);
                break;
            }
            fd = c;
            break;
        }
        int e = errno;
        if (e == EINTR || e == EAGAIN || e == EWOULDBLOCK) continue;
        snprintf(msg, sizeof(msg), "accept failed: %s", strerror(e));
        break;
    }
    if (fd < 0) crips_async_complete(j, 0, -1, crips_str_empty(), msg);
    else crips_async_complete(j, 1, (int64_t)fd, crips_str_empty(), NULL);
}

static void crips_async_exec_tcp_send(crips_async_job* j) {
    char msg[256];
    if (j->arg1 < 0) {
        crips_async_complete(j, 0, -1, crips_str_empty(), "invalid stream handle");
        return;
    }
    int fd = (int)j->arg1;
    size_t sent = 0;
    int failed = 0;
    while (sent < j->arg_text.len) {
        int wr = crips_async_wait_fd(j, fd, POLLOUT);
        if (wr != CRIPS_ASYNC_WAIT_READY) {
            if (wr == CRIPS_ASYNC_WAIT_ERROR)
                snprintf(msg, sizeof(msg), "send poll failed: %s", strerror(errno));
            else
                crips_async_wait_message(wr, "send poll failed", msg, sizeof(msg));
            failed = 1;
            break;
        }
        ssize_t n = send(fd, j->arg_text.p + sent, j->arg_text.len - sent, MSG_NOSIGNAL | MSG_DONTWAIT);
        if (n < 0) {
            int e = errno;
            if (e == EINTR || e == EAGAIN || e == EWOULDBLOCK) continue;
            snprintf(msg, sizeof(msg), "send failed: %s", strerror(e));
            failed = 1;
            break;
        }
        if (n == 0) {
            snprintf(msg, sizeof(msg), "send failed: connection closed");
            failed = 1;
            break;
        }
        sent += (size_t)n;
        const char* aborted = crips_async_abort_reason(j);
        if (aborted) {
            snprintf(msg, sizeof(msg), "%s", aborted);
            failed = 1;
            break;
        }
    }
    if (failed) crips_async_complete(j, 0, -1, crips_str_empty(), msg);
    else crips_async_complete(j, 1, -1, crips_str_empty(), NULL);
}

static void crips_async_exec_tcp_recv(crips_async_job* j) {
    char msg[256];
    if (j->arg1 < 0) {
        crips_async_complete(j, 0, -1, crips_str_empty(), "invalid stream handle");
        return;
    }
    int fd = (int)j->arg1;
    int64_t max_bytes = j->arg2;
    if (max_bytes <= 0) max_bytes = 4096;
    if (max_bytes > CRIPS_ASYNC_MAX_RECV) {
        crips_async_complete(j, 0, -1, crips_str_empty(), "max-bytes too large");
        return;
    }
    char* buf = (char*)crips_xmalloc((size_t)max_bytes + 1);
    for (;;) {
        int wr = crips_async_wait_fd(j, fd, POLLIN);
        if (wr != CRIPS_ASYNC_WAIT_READY) {
            if (wr == CRIPS_ASYNC_WAIT_ERROR)
                snprintf(msg, sizeof(msg), "recv poll failed: %s", strerror(errno));
            else
                crips_async_wait_message(wr, "recv poll failed", msg, sizeof(msg));
            crips_xfree(buf);
            crips_async_complete(j, 0, -1, crips_str_empty(), msg);
            return;
        }
        ssize_t n = recv(fd, buf, (size_t)max_bytes, MSG_DONTWAIT);
        if (n < 0) {
            int e = errno;
            if (e == EINTR || e == EAGAIN || e == EWOULDBLOCK) continue;
            snprintf(msg, sizeof(msg), "recv failed: %s", strerror(e));
            crips_xfree(buf);
            crips_async_complete(j, 0, -1, crips_str_empty(), msg);
            return;
        }
        const char* aborted = crips_async_abort_reason(j);
        if (aborted) {
            crips_xfree(buf);
            crips_async_complete(j, 0, -1, crips_str_empty(), aborted);
            return;
        }
        buf[n] = 0;
        crips_str out = crips_str_from_raw_owned(buf, (size_t)n);
        crips_async_complete_owned(j, -1, out);
        return;
    }
}

static void crips_async_exec_udp_send(crips_async_job* j) {
    char msg[256];
    const char* aborted = crips_async_abort_reason(j);
    if (aborted) {
        crips_async_complete(j, 0, -1, crips_str_empty(), aborted);
        return;
    }
    if (j->arg1 < 0) {
        crips_async_complete(j, 0, -1, crips_str_empty(), "invalid UDP socket handle");
        return;
    }
    int64_t port = j->arg2;
    if (port <= 0 || port > 65535) {
        crips_async_complete(j, 0, -1, crips_str_empty(), "invalid UDP port");
        return;
    }
    struct addrinfo hints, *res = NULL;
    memset(&hints, 0, sizeof(hints));
    hints.ai_family = AF_INET;
    hints.ai_socktype = SOCK_DGRAM;
    char pstr[32];
    snprintf(pstr, sizeof(pstr), "%lld", (long long)port);
    const char* host = (j->arg_text.p && j->arg_text.len) ? j->arg_text.p : "127.0.0.1";
    int gai = 0;
    if (!crips_dns_lookup(j, host, pstr, &hints, &res, &gai, msg, sizeof(msg))) {
        crips_async_complete(j, 0, -1, crips_str_empty(), msg);
        return;
    }
    if (gai != 0 || !res) {
        if (gai != 0) snprintf(msg, sizeof(msg), "resolve failed: %s", gai_strerror(gai));
        else snprintf(msg, sizeof(msg), "resolve failed: no addresses");
        crips_async_complete(j, 0, -1, crips_str_empty(), msg);
        return;
    }
    int fd = (int)j->arg1;
    int sent_ok = 0;
    int last_err = 0;
    for (struct addrinfo* ai = res; ai; ai = ai->ai_next) {
        for (;;) {
            aborted = crips_async_abort_reason(j);
            if (aborted) break;
            ssize_t n = sendto(fd, j->arg_text2.p, j->arg_text2.len, MSG_DONTWAIT, ai->ai_addr, ai->ai_addrlen);
            if (n >= 0) {
                if ((size_t)n == j->arg_text2.len) {
                    sent_ok = 1;
                    break;
                }
                last_err = EIO;
                break;
            }
            int e = errno;
            if (e == EINTR) continue;
            if (e == EAGAIN || e == EWOULDBLOCK) {
                int wr = crips_async_wait_fd(j, fd, POLLOUT);
                if (wr == CRIPS_ASYNC_WAIT_READY) continue;
                if (wr == CRIPS_ASYNC_WAIT_CANCELLED) aborted = "async operation cancelled";
                else if (wr == CRIPS_ASYNC_WAIT_TIMED_OUT) aborted = "async operation timed out";
                else if (wr == CRIPS_ASYNC_WAIT_STOPPED) aborted = "async runtime shutting down";
                else last_err = errno;
                break;
            }
            last_err = e;
            break;
        }
        if (aborted || sent_ok) break;
    }
    freeaddrinfo(res);
    if (aborted) {
        crips_async_complete(j, 0, -1, crips_str_empty(), aborted);
        return;
    }
    if (sent_ok) {
        crips_async_complete(j, 1, -1, crips_str_empty(), NULL);
    } else {
        if (last_err == 0) last_err = EIO;
        snprintf(msg, sizeof(msg), "udp send failed: %s", strerror(last_err));
        crips_async_complete(j, 0, -1, crips_str_empty(), msg);
    }
}

static void crips_async_exec_udp_recv(crips_async_job* j) {
    char msg[256];
    if (j->arg1 < 0) {
        crips_async_complete(j, 0, -1, crips_str_empty(), "invalid UDP socket handle");
        return;
    }
    int fd = (int)j->arg1;
    int64_t max_bytes = j->arg2;
    if (max_bytes <= 0) max_bytes = 4096;
    if (max_bytes > CRIPS_ASYNC_MAX_RECV) {
        crips_async_complete(j, 0, -1, crips_str_empty(), "max-bytes too large");
        return;
    }
    char* buf = (char*)crips_xmalloc((size_t)max_bytes + 1);
    for (;;) {
        int wr = crips_async_wait_fd(j, fd, POLLIN);
        if (wr != CRIPS_ASYNC_WAIT_READY) {
            if (wr == CRIPS_ASYNC_WAIT_ERROR)
                snprintf(msg, sizeof(msg), "udp recv poll failed: %s", strerror(errno));
            else
                crips_async_wait_message(wr, "udp recv poll failed", msg, sizeof(msg));
            crips_xfree(buf);
            crips_async_complete(j, 0, -1, crips_str_empty(), msg);
            return;
        }
        struct sockaddr_storage peer;
        socklen_t plen = sizeof(peer);
        ssize_t n = recvfrom(fd, buf, (size_t)max_bytes, MSG_DONTWAIT, (struct sockaddr*)&peer, &plen);
        if (n < 0) {
            int e = errno;
            if (e == EINTR || e == EAGAIN || e == EWOULDBLOCK) continue;
            snprintf(msg, sizeof(msg), "udp recv failed: %s", strerror(e));
            crips_xfree(buf);
            crips_async_complete(j, 0, -1, crips_str_empty(), msg);
            return;
        }
        const char* aborted = crips_async_abort_reason(j);
        if (aborted) {
            crips_xfree(buf);
            crips_async_complete(j, 0, -1, crips_str_empty(), aborted);
            return;
        }
        buf[n] = 0;
        crips_str out = crips_str_from_raw_owned(buf, (size_t)n);
        crips_async_complete_owned(j, -1, out);
        return;
    }
}

static void crips_async_exec_dns_resolve(crips_async_job* j) {
    char msg[256];
    const char* aborted = crips_async_abort_reason(j);
    if (aborted) {
        crips_async_complete(j, 0, -1, crips_str_empty(), aborted);
        return;
    }
    if (!j->arg_text.p || j->arg_text.len == 0) {
        crips_async_complete(j, 0, -1, crips_str_empty(), "empty host");
        return;
    }
    struct addrinfo hints, *res = NULL;
    memset(&hints, 0, sizeof(hints));
    hints.ai_family = AF_UNSPEC;
    hints.ai_socktype = SOCK_STREAM;
    int gai = 0;
    if (!crips_dns_lookup(j, j->arg_text.p, NULL, &hints, &res, &gai, msg, sizeof(msg))) {
        crips_async_complete(j, 0, -1, crips_str_empty(), msg);
        return;
    }
    if (gai != 0 || !res) {
        if (gai != 0) snprintf(msg, sizeof(msg), "resolve failed: %s", gai_strerror(gai));
        else snprintf(msg, sizeof(msg), "resolve failed: no addresses");
        crips_async_complete(j, 0, -1, crips_str_empty(), msg);
        return;
    }
    aborted = crips_async_abort_reason(j);
    if (aborted) {
        freeaddrinfo(res);
        crips_async_complete(j, 0, -1, crips_str_empty(), aborted);
        return;
    }
    char addr[128];
    int found = 0;
    for (int pass = 0; pass < 2 && !found && !aborted; pass++) {
        for (struct addrinfo* ai = res; ai; ai = ai->ai_next) {
            if (pass == 0 && ai->ai_family != AF_INET) continue;
            aborted = crips_async_abort_reason(j);
            if (aborted) break;
            addr[0] = 0;
            if (getnameinfo(ai->ai_addr, ai->ai_addrlen, addr, sizeof(addr), NULL, 0, NI_NUMERICHOST) == 0 && addr[0]) {
                found = 1;
                break;
            }
        }
    }
    freeaddrinfo(res);
    if (aborted) {
        crips_async_complete(j, 0, -1, crips_str_empty(), aborted);
        return;
    }
    if (!found) {
        crips_async_complete(j, 0, -1, crips_str_empty(), "resolve produced no address");
        return;
    }
    size_t len = strlen(addr);
    crips_str out = crips_str_alloc_owned(len);
    memcpy((char*)out.p, addr, len + 1);
    crips_async_complete_owned(j, -1, out);
}

static void crips_async_execute(crips_async_job* j) {
    const char* aborted = crips_async_abort_reason(j);
    if (aborted) {
        crips_async_complete(j, 0, -1, crips_str_empty(), aborted);
        return;
    }
    switch (j->kind) {
        case CRIPS_ASYNC_READ_FILE: crips_async_exec_read_file(j); break;
        case CRIPS_ASYNC_WRITE_FILE: crips_async_exec_write_file(j); break;
        case CRIPS_ASYNC_TCP_CONNECT: crips_async_exec_tcp_connect(j); break;
        case CRIPS_ASYNC_TCP_ACCEPT: crips_async_exec_tcp_accept(j); break;
        case CRIPS_ASYNC_TCP_SEND: crips_async_exec_tcp_send(j); break;
        case CRIPS_ASYNC_TCP_RECV: crips_async_exec_tcp_recv(j); break;
        case CRIPS_ASYNC_UDP_SEND: crips_async_exec_udp_send(j); break;
        case CRIPS_ASYNC_UDP_RECV: crips_async_exec_udp_recv(j); break;
        case CRIPS_ASYNC_DNS_RESOLVE: crips_async_exec_dns_resolve(j); break;
        default: crips_async_complete(j, 0, -1, crips_str_empty(), "unknown async operation"); break;
    }
}

static void* crips_async_worker_main(void* arg) {
    (void)arg;
    pthread_mutex_lock(&crips_async_mu);
    for (;;) {
        while (!crips_async_q_head && !crips_async_stopping) {
            pthread_cond_wait(&crips_async_cv, &crips_async_mu);
        }
        if (crips_async_stopping) {
            pthread_mutex_unlock(&crips_async_mu);
            return NULL;
        }
        crips_async_job* j = crips_async_q_head;
        crips_async_q_head = j->q_next;
        if (!crips_async_q_head) crips_async_q_tail = NULL;
        j->q_next = NULL;
        crips_async_queue_len--;
        crips_async_busy_count++;
        pthread_mutex_unlock(&crips_async_mu);
        crips_async_execute(j);
        crips_async_unref(j);
        pthread_mutex_lock(&crips_async_mu);
        crips_async_busy_count--;
    }
}

static void crips_async_start_worker_locked(void) {
    if (crips_async_helper_count >= CRIPS_ASYNC_MAX_HELPERS) return;
    int idx = crips_async_helper_count;
    if (pthread_create(&crips_async_threads[idx], NULL, crips_async_worker_main, NULL) != 0)
        crips_task_abort("failed to start async I/O helper");
    crips_async_helper_count++;
}

static int crips_async_env_workers(void) {
    const char* env = getenv("CRIPS_IO_WORKERS");
    if (env && *env) {
        char* end = NULL;
        long v = strtol(env, &end, 10);
        if (end && *end == 0 && v >= 1 && v <= CRIPS_ASYNC_MAX_HELPERS) return (int)v;
    }
    return CRIPS_ASYNC_DEFAULT_WORKERS;
}

static void crips_async_init(void) {
    int configured = crips_async_env_workers();
    pthread_mutex_lock(&crips_async_mu);
    for (int i = 0; i < configured; i++) crips_async_start_worker_locked();
    crips_async_started = 1;
    pthread_mutex_unlock(&crips_async_mu);
}

static void crips_async_ensure(void) {
    pthread_once(&crips_async_once, crips_async_init);
}

static int64_t crips_async_slot_acquire_locked(crips_async_job* j) {
    size_t idx;
    if (crips_async_free_head >= 0) {
        idx = (size_t)crips_async_free_head;
        crips_async_free_head = crips_async_slots[idx].next_free;
        crips_async_slots[idx].next_free = -1;
    } else {
        if (crips_async_slot_count == crips_async_slot_cap) {
            size_t newcap = crips_async_slot_cap ? crips_async_slot_cap * 2 : 64;
            crips_async_slots = (crips_async_slot*)crips_xrealloc(
                crips_async_slots, newcap * sizeof(crips_async_slot));
            crips_async_slot_cap = newcap;
        }
        idx = crips_async_slot_count++;
        crips_async_slots[idx].generation = 1;
        crips_async_slots[idx].in_use = 0;
        crips_async_slots[idx].next_free = -1;
        crips_async_slots[idx].job = NULL;
    }
    crips_async_slots[idx].in_use = 1;
    crips_async_slots[idx].job = j;
    uint32_t gen = crips_async_slots[idx].generation;
    if (gen == 0) {
        gen = 1;
        crips_async_slots[idx].generation = gen;
    }
    int64_t handle = ((int64_t)gen << 32) | (int64_t)(idx + 1);
    j->handle = handle;
    return handle;
}

static crips_async_job* crips_async_new(int kind) {
    crips_async_ensure();
    crips_async_job* j = (crips_async_job*)crips_xcalloc(1, sizeof(crips_async_job));
    j->kind = kind;
    j->result_fd = -1;
    j->result_text_owned = 0;
    atomic_init(&j->cancelled, 0);
    atomic_init(&j->refs, 1);
    j->owner_token = crips_task_current_token();
    j->deadline_ms = 0;
    pthread_mutex_init(&j->mu, NULL);
    pthread_cond_init(&j->cv, NULL);
    pthread_mutex_lock(&crips_async_mu);
    crips_async_slot_acquire_locked(j);
    pthread_mutex_unlock(&crips_async_mu);
    return j;
}

static crips_async_job* crips_async_new_timeout(int kind, int64_t timeout_ms) {
    crips_async_job* j = crips_async_new(kind);
    int64_t now = crips_async_now_ms();
    if (timeout_ms <= 0) {
        j->deadline_ms = -1;
    } else if (timeout_ms > INT64_MAX - now) {
        j->deadline_ms = INT64_MAX;
    } else {
        j->deadline_ms = now + timeout_ms;
    }
    return j;
}

static int64_t crips_async_submit(crips_async_job* j) {
    int stopping;
    int64_t handle = j->handle;
    pthread_mutex_lock(&crips_async_mu);
    stopping = crips_async_stopping;
    if (!stopping) {
        crips_async_retain(j);
        j->q_next = NULL;
        if (crips_async_q_tail) crips_async_q_tail->q_next = j;
        else crips_async_q_head = j;
        crips_async_q_tail = j;
        crips_async_queue_len++;
        int desired = crips_async_busy_count + crips_async_queue_len;
        if (desired > CRIPS_ASYNC_MAX_HELPERS) desired = CRIPS_ASYNC_MAX_HELPERS;
        while (crips_async_helper_count < desired) crips_async_start_worker_locked();
        pthread_cond_broadcast(&crips_async_cv);
    }
    pthread_mutex_unlock(&crips_async_mu);
    if (stopping)
        crips_async_complete(j, 0, -1, crips_str_empty(), "async runtime shutting down");
    return handle;
}

static int crips_async_decode_handle(int64_t handle, size_t* idx, uint32_t* gen) {
    if (handle <= 0) return 0;
    uint64_t u = (uint64_t)handle;
    uint32_t low = (uint32_t)(u & 0xffffffffu);
    uint32_t high = (uint32_t)(u >> 32);
    if (low == 0) return 0;
    *idx = (size_t)(low - 1);
    *gen = high;
    return 1;
}

static crips_async_job* crips_async_lookup_ref(int64_t handle) {
    size_t idx;
    uint32_t gen;
    if (!crips_async_decode_handle(handle, &idx, &gen)) return NULL;
    pthread_mutex_lock(&crips_async_mu);
    crips_async_job* found = NULL;
    if (idx < crips_async_slot_count) {
        crips_async_slot* slot = &crips_async_slots[idx];
        if (slot->in_use && slot->job && slot->generation == gen) {
            found = slot->job;
            crips_async_retain(found);
        }
    }
    pthread_mutex_unlock(&crips_async_mu);
    return found;
}

int64_t crips_async_read_file(crips_str path) {
    crips_async_job* j = crips_async_new(CRIPS_ASYNC_READ_FILE);
    j->arg_text = crips_async_copy_str(path);
    return crips_async_submit(j);
}

int64_t crips_async_write_file(crips_str path, crips_str content) {
    crips_async_job* j = crips_async_new(CRIPS_ASYNC_WRITE_FILE);
    j->arg_text = crips_async_copy_str(path);
    j->arg_text2 = crips_async_copy_str(content);
    return crips_async_submit(j);
}

int64_t crips_async_tcp_connect(crips_str host, int64_t port) {
    crips_async_job* j = crips_async_new(CRIPS_ASYNC_TCP_CONNECT);
    j->arg_text = crips_async_copy_str(host);
    j->arg1 = port;
    return crips_async_submit(j);
}

int64_t crips_async_tcp_accept(int64_t listener_fd) {
    crips_async_job* j = crips_async_new(CRIPS_ASYNC_TCP_ACCEPT);
    j->arg1 = listener_fd;
    return crips_async_submit(j);
}

int64_t crips_async_tcp_send(int64_t fd, crips_str data) {
    crips_async_job* j = crips_async_new(CRIPS_ASYNC_TCP_SEND);
    j->arg1 = fd;
    j->arg_text = crips_async_copy_str(data);
    return crips_async_submit(j);
}

int64_t crips_async_tcp_recv(int64_t fd, int64_t max_bytes) {
    crips_async_job* j = crips_async_new(CRIPS_ASYNC_TCP_RECV);
    j->arg1 = fd;
    j->arg2 = max_bytes;
    return crips_async_submit(j);
}

int64_t crips_async_read_file_timeout(crips_str path, int64_t timeout_ms) {
    crips_async_job* j = crips_async_new_timeout(CRIPS_ASYNC_READ_FILE, timeout_ms);
    j->arg_text = crips_async_copy_str(path);
    return crips_async_submit(j);
}

int64_t crips_async_write_file_timeout(crips_str path, crips_str content, int64_t timeout_ms) {
    crips_async_job* j = crips_async_new_timeout(CRIPS_ASYNC_WRITE_FILE, timeout_ms);
    j->arg_text = crips_async_copy_str(path);
    j->arg_text2 = crips_async_copy_str(content);
    return crips_async_submit(j);
}

int64_t crips_async_tcp_connect_timeout(crips_str host, int64_t port, int64_t timeout_ms) {
    crips_async_job* j = crips_async_new_timeout(CRIPS_ASYNC_TCP_CONNECT, timeout_ms);
    j->arg_text = crips_async_copy_str(host);
    j->arg1 = port;
    return crips_async_submit(j);
}

int64_t crips_async_tcp_accept_timeout(int64_t listener_fd, int64_t timeout_ms) {
    crips_async_job* j = crips_async_new_timeout(CRIPS_ASYNC_TCP_ACCEPT, timeout_ms);
    j->arg1 = listener_fd;
    return crips_async_submit(j);
}

int64_t crips_async_tcp_send_timeout(int64_t fd, crips_str data, int64_t timeout_ms) {
    crips_async_job* j = crips_async_new_timeout(CRIPS_ASYNC_TCP_SEND, timeout_ms);
    j->arg1 = fd;
    j->arg_text = crips_async_copy_str(data);
    return crips_async_submit(j);
}

int64_t crips_async_tcp_recv_timeout(int64_t fd, int64_t max_bytes, int64_t timeout_ms) {
    crips_async_job* j = crips_async_new_timeout(CRIPS_ASYNC_TCP_RECV, timeout_ms);
    j->arg1 = fd;
    j->arg2 = max_bytes;
    return crips_async_submit(j);
}

int64_t crips_async_udp_bind(int64_t port) {
    if (port < 0 || port > 65535) return -1;
    int fd = socket(AF_INET, SOCK_DGRAM, 0);
    if (fd < 0) return -1;
    struct sockaddr_in addr;
    memset(&addr, 0, sizeof(addr));
    addr.sin_family = AF_INET;
    addr.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    addr.sin_port = htons((uint16_t)port);
    if (bind(fd, (struct sockaddr*)&addr, sizeof(addr)) != 0) {
        close(fd);
        return -1;
    }
    return (int64_t)fd;
}

int64_t crips_async_udp_local_port(int64_t fd) {
    if (fd < 0) return -1;
    struct sockaddr_in addr;
    socklen_t len = sizeof(addr);
    if (getsockname((int)fd, (struct sockaddr*)&addr, &len) != 0) return -1;
    return (int64_t)ntohs(addr.sin_port);
}

crips_str crips_async_udp_local_addr(int64_t fd) {
    if (fd < 0) return crips_str_empty();
    struct sockaddr_in addr;
    socklen_t len = sizeof(addr);
    if (getsockname((int)fd, (struct sockaddr*)&addr, &len) != 0) return crips_str_empty();
    char buf[64];
    if (!inet_ntop(AF_INET, &addr.sin_addr, buf, sizeof(buf))) return crips_str_empty();
    size_t n = strlen(buf);
    crips_str out = crips_str_alloc_owned(n);
    memcpy((char*)out.p, buf, n + 1);
    return out;
}

bool crips_async_udp_close(int64_t fd) {
    if (fd < 0) return false;
    return close((int)fd) == 0;
}

int64_t crips_async_udp_send_to(int64_t fd, crips_str host, int64_t port, crips_str data) {
    crips_async_job* j = crips_async_new(CRIPS_ASYNC_UDP_SEND);
    j->arg1 = fd;
    j->arg_text = crips_async_copy_str(host);
    j->arg2 = port;
    j->arg_text2 = crips_async_copy_str(data);
    return crips_async_submit(j);
}

int64_t crips_async_udp_send_to_timeout(int64_t fd, crips_str host, int64_t port, crips_str data, int64_t timeout_ms) {
    crips_async_job* j = crips_async_new_timeout(CRIPS_ASYNC_UDP_SEND, timeout_ms);
    j->arg1 = fd;
    j->arg_text = crips_async_copy_str(host);
    j->arg2 = port;
    j->arg_text2 = crips_async_copy_str(data);
    return crips_async_submit(j);
}

int64_t crips_async_udp_recv_from(int64_t fd, int64_t max_bytes) {
    crips_async_job* j = crips_async_new(CRIPS_ASYNC_UDP_RECV);
    j->arg1 = fd;
    j->arg2 = max_bytes;
    return crips_async_submit(j);
}

int64_t crips_async_udp_recv_from_timeout(int64_t fd, int64_t max_bytes, int64_t timeout_ms) {
    crips_async_job* j = crips_async_new_timeout(CRIPS_ASYNC_UDP_RECV, timeout_ms);
    j->arg1 = fd;
    j->arg2 = max_bytes;
    return crips_async_submit(j);
}

int64_t crips_async_dns_resolve(crips_str host) {
    crips_async_job* j = crips_async_new(CRIPS_ASYNC_DNS_RESOLVE);
    j->arg_text = crips_async_copy_str(host);
    return crips_async_submit(j);
}

int64_t crips_async_dns_resolve_timeout(crips_str host, int64_t timeout_ms) {
    crips_async_job* j = crips_async_new_timeout(CRIPS_ASYNC_DNS_RESOLVE, timeout_ms);
    j->arg_text = crips_async_copy_str(host);
    return crips_async_submit(j);
}

static int64_t crips_async_wait_handle(crips_async_job* j, int has_timeout, int64_t timeout_ms) {
    int64_t wait_deadline = 0;
    if (has_timeout) {
        if (timeout_ms <= 0) {
            wait_deadline = -1;
        } else {
            int64_t now = crips_async_now_ms();
            if (timeout_ms > INT64_MAX - now) wait_deadline = INT64_MAX;
            else wait_deadline = now + timeout_ms;
        }
    }
    crips_task_core* task = crips_tls_task;
    if (task) {
        /* Language-level suspension: yield the stackful task instead of
           blocking the worker thread; it is re-checked when I/O completes
           or the timeout expires. */
        for (;;) {
            pthread_mutex_lock(&j->mu);
            if (j->done) {
                int64_t rc = j->ok ? 0 : 1;
                pthread_mutex_unlock(&j->mu);
                return rc;
            }
            if (j->owner_token && crips_token_is_cancelled(j->owner_token)) {
                pthread_mutex_unlock(&j->mu);
                crips_async_fail_pending(j, "async operation cancelled");
                return 1;
            }
            int64_t now = crips_async_now_ms();
            int timed_out = 0;
            if (j->deadline_ms < 0) timed_out = 1;
            else if (j->deadline_ms > 0 && now >= j->deadline_ms) timed_out = 1;
            if (wait_deadline < 0) timed_out = 1;
            else if (wait_deadline > 0 && now >= wait_deadline) timed_out = 1;
            pthread_mutex_unlock(&j->mu);
            if (timed_out) {
                crips_async_fail_pending(j, "async operation timed out");
                return 1;
            }
            int64_t poll_ms = 2;
            if (j->deadline_ms > 0) {
                int64_t rem = j->deadline_ms - now;
                if (rem > 0 && rem < poll_ms) poll_ms = rem;
            }
            if (wait_deadline > 0) {
                int64_t rem = wait_deadline - now;
                if (rem > 0 && rem < poll_ms) poll_ms = rem;
            }
            if (poll_ms < 1) poll_ms = 1;
            crips_coro_sleep(task, poll_ms);
        }
    }
    for (;;) {
        pthread_mutex_lock(&j->mu);
        if (j->done) {
            int64_t rc = j->ok ? 0 : 1;
            pthread_mutex_unlock(&j->mu);
            return rc;
        }
        if (j->owner_token && crips_token_is_cancelled(j->owner_token)) {
            pthread_mutex_unlock(&j->mu);
            crips_async_fail_pending(j, "async operation cancelled");
            return 1;
        }
        int64_t now = crips_async_now_ms();
        int timed_out = 0;
        if (j->deadline_ms < 0) timed_out = 1;
        else if (j->deadline_ms > 0 && now >= j->deadline_ms) timed_out = 1;
        if (wait_deadline < 0) timed_out = 1;
        else if (wait_deadline > 0 && now >= wait_deadline) timed_out = 1;
        if (timed_out) {
            pthread_mutex_unlock(&j->mu);
            crips_async_fail_pending(j, "async operation timed out");
            return 1;
        }
        int64_t wait_ms = 20;
        int64_t next_deadline = 0;
        if (j->deadline_ms > 0) next_deadline = j->deadline_ms;
        if (wait_deadline > 0 && (next_deadline == 0 || wait_deadline < next_deadline))
            next_deadline = wait_deadline;
        if (next_deadline > 0) {
            int64_t rem = next_deadline - now;
            if (rem <= 0) wait_ms = 1;
            else if (rem < wait_ms) wait_ms = rem;
        }
        if (wait_ms < 1) wait_ms = 1;
        struct timespec ts;
        clock_gettime(CLOCK_REALTIME, &ts);
        ts.tv_sec += (time_t)(wait_ms / 1000);
        ts.tv_nsec += (long)((wait_ms % 1000) * 1000000L);
        if (ts.tv_nsec >= 1000000000L) {
            ts.tv_sec++;
            ts.tv_nsec -= 1000000000L;
        }
        pthread_cond_timedwait(&j->cv, &j->mu, &ts);
        pthread_mutex_unlock(&j->mu);
    }
}

int64_t crips_async_status(int64_t handle) {
    crips_async_job* j = crips_async_lookup_ref(handle);
    if (!j) return -1;
    crips_async_apply_deadline(j);
    pthread_mutex_lock(&j->mu);
    int64_t status = !j->done ? 0 : (j->ok ? 1 : 2);
    pthread_mutex_unlock(&j->mu);
    crips_async_unref(j);
    return status;
}

bool crips_async_is_done(int64_t handle) {
    crips_async_job* j = crips_async_lookup_ref(handle);
    if (!j) return false;
    crips_async_apply_deadline(j);
    pthread_mutex_lock(&j->mu);
    bool done = j->done != 0;
    pthread_mutex_unlock(&j->mu);
    crips_async_unref(j);
    return done;
}

int64_t crips_async_try_await(int64_t handle) {
    crips_async_job* j = crips_async_lookup_ref(handle);
    if (!j) return -1;
    crips_async_apply_deadline(j);
    pthread_mutex_lock(&j->mu);
    int64_t rc = !j->done ? 0 : (j->ok ? 1 : 2);
    pthread_mutex_unlock(&j->mu);
    crips_async_unref(j);
    return rc;
}

int64_t crips_async_await(int64_t handle) {
    crips_async_job* j = crips_async_lookup_ref(handle);
    if (!j) return -1;
    int64_t rc = crips_async_wait_handle(j, 0, 0);
    crips_async_unref(j);
    return rc;
}

int64_t crips_async_await_timeout(int64_t handle, int64_t timeout_ms) {
    crips_async_job* j = crips_async_lookup_ref(handle);
    if (!j) return -1;
    int64_t rc = crips_async_wait_handle(j, 1, timeout_ms);
    crips_async_unref(j);
    return rc;
}

bool crips_async_cancel(int64_t handle) {
    crips_async_job* j = crips_async_lookup_ref(handle);
    if (!j) return false;
    crips_async_apply_deadline(j);
    bool ok = crips_async_fail_pending(j, "async operation cancelled") != 0;
    crips_async_unref(j);
    return ok;
}

crips_str crips_async_error(int64_t handle) {
    crips_async_job* j = crips_async_lookup_ref(handle);
    if (!j) return crips_str_lit("invalid async job handle", 24);
    crips_async_apply_deadline(j);
    pthread_mutex_lock(&j->mu);
    if (j->done && !j->ok) {
        const char* msg = j->error[0] ? j->error : "async operation failed";
        size_t n = strlen(msg);
        crips_str out = crips_str_alloc_owned(n);
        memcpy((char*)out.p, msg, n + 1);
        pthread_mutex_unlock(&j->mu);
        crips_async_unref(j);
        return out;
    }
    pthread_mutex_unlock(&j->mu);
    crips_async_unref(j);
    return crips_str_empty();
}

crips_str crips_async_result_text(int64_t handle) {
    crips_async_job* j = crips_async_lookup_ref(handle);
    if (!j) return crips_str_empty();
    crips_async_apply_deadline(j);
    pthread_mutex_lock(&j->mu);
    if (j->done && j->ok && j->result_text.p) {
        crips_str out = j->result_text;
        j->result_text = crips_str_empty();
        j->result_text_owned = 0;
        pthread_mutex_unlock(&j->mu);
        crips_async_unref(j);
        crips_text_attach_temp(out);
        return out;
    }
    pthread_mutex_unlock(&j->mu);
    crips_async_unref(j);
    return crips_str_empty();
}

int64_t crips_async_take_fd(int64_t handle) {
    crips_async_job* j = crips_async_lookup_ref(handle);
    if (!j) return -1;
    crips_async_apply_deadline(j);
    pthread_mutex_lock(&j->mu);
    int64_t fd = -1;
    if (j->done && j->ok && j->result_fd >= 0) {
        fd = j->result_fd;
        j->result_fd = -1;
    }
    pthread_mutex_unlock(&j->mu);
    crips_async_unref(j);
    return fd;
}

bool crips_async_release(int64_t handle) {
    size_t idx;
    uint32_t gen;
    if (!crips_async_decode_handle(handle, &idx, &gen)) return false;
    pthread_mutex_lock(&crips_async_mu);
    if (idx >= crips_async_slot_count) {
        pthread_mutex_unlock(&crips_async_mu);
        return false;
    }
    crips_async_slot* slot = &crips_async_slots[idx];
    if (!slot->in_use || !slot->job || slot->generation != gen) {
        pthread_mutex_unlock(&crips_async_mu);
        return false;
    }
    crips_async_job* j = slot->job;
    pthread_mutex_lock(&j->mu);
    if (!j->done) {
        pthread_mutex_unlock(&j->mu);
        pthread_mutex_unlock(&crips_async_mu);
        return false;
    }
    if (j->result_fd >= 0) {
        close((int)j->result_fd);
        j->result_fd = -1;
    }
    crips_text_release(&j->result_text);
    j->result_text_owned = 0;
    slot->in_use = 0;
    slot->job = NULL;
    slot->generation++;
    if (slot->generation == 0) slot->generation = 1;
    slot->next_free = crips_async_free_head;
    crips_async_free_head = (int)idx;
    pthread_mutex_unlock(&j->mu);
    /* Shrink the slot table: drop trailing free slots, rebuild the free list,
       and release the backing array once every slot is free. */
    while (crips_async_slot_count > 0 && !crips_async_slots[crips_async_slot_count - 1].in_use) {
        crips_async_slot_count--;
    }
    if (crips_async_slot_count == 0) {
        if (crips_async_slots) crips_xfree(crips_async_slots);
        crips_async_slots = NULL;
        crips_async_slot_cap = 0;
        crips_async_free_head = -1;
    } else {
        crips_async_free_head = -1;
        for (size_t i = crips_async_slot_count; i > 0; i--) {
            size_t si = i - 1;
            if (!crips_async_slots[si].in_use) {
                crips_async_slots[si].next_free = crips_async_free_head;
                crips_async_free_head = (int)si;
            }
        }
        size_t min_cap = 64;
        while (min_cap < crips_async_slot_count) min_cap *= 2;
        if (crips_async_slot_cap > min_cap * 2) {
            crips_async_slots = (crips_async_slot*)crips_xrealloc(
                crips_async_slots, min_cap * sizeof(crips_async_slot));
            crips_async_slot_cap = min_cap;
        }
    }
    pthread_mutex_unlock(&crips_async_mu);
    crips_async_unref(j);
    return true;
}

int64_t crips_async_table_capacity(void) {
    pthread_mutex_lock(&crips_async_mu);
    int64_t cap = (int64_t)crips_async_slot_cap;
    pthread_mutex_unlock(&crips_async_mu);
    return cap;
}
int64_t crips_async_table_used(void) {
    pthread_mutex_lock(&crips_async_mu);
    int64_t n = (int64_t)crips_async_slot_count;
    pthread_mutex_unlock(&crips_async_mu);
    return n;
}

static void crips_async_shutdown(void) {
    pthread_mutex_lock(&crips_async_mu);
    if (!crips_async_started || crips_async_stopping) {
        pthread_mutex_unlock(&crips_async_mu);
        return;
    }
    crips_async_stopping = 1;
    int helpers = crips_async_helper_count;
    pthread_cond_broadcast(&crips_async_cv);
    pthread_mutex_unlock(&crips_async_mu);
    for (int i = 0; i < helpers; i++) pthread_join(crips_async_threads[i], NULL);
    crips_dns_shutdown();
    pthread_mutex_lock(&crips_async_mu);
    for (size_t i = 0; i < crips_async_slot_count; i++) {
        crips_async_slot* slot = &crips_async_slots[i];
        if (!slot->in_use || !slot->job) continue;
        crips_async_job* j = slot->job;
        pthread_mutex_lock(&j->mu);
        if (!j->done) {
            j->ok = 0;
            snprintf(j->error, sizeof(j->error), "async runtime shutting down");
            j->done = 1;
            pthread_cond_broadcast(&j->cv);
        }
        if (j->result_fd >= 0) {
            close((int)j->result_fd);
            j->result_fd = -1;
        }
        pthread_mutex_unlock(&j->mu);
        slot->in_use = 0;
        slot->job = NULL;
        slot->generation++;
        if (slot->generation == 0) slot->generation = 1;
        slot->next_free = -1;
        crips_async_unref(j);
    }
    crips_async_free_head = -1;
    crips_async_job* j = crips_async_q_head;
    crips_async_q_head = NULL;
    crips_async_q_tail = NULL;
    crips_async_queue_len = 0;
    while (j) {
        crips_async_job* next = j->q_next;
        j->q_next = NULL;
        crips_async_unref(j);
        j = next;
    }
    crips_async_busy_count = 0;
    pthread_mutex_unlock(&crips_async_mu);
}

/* ---- Smart-pointer / arena primitive families ---- */
typedef struct { _Atomic int64_t value; } crips_cell_i64;
typedef struct { _Atomic int64_t value; _Atomic int32_t borrowing; _Atomic int32_t writing; } crips_refcell_i64;
typedef struct { _Atomic int64_t strong; _Atomic int64_t weak; int64_t value; } crips_shared_i64;
typedef struct { int64_t* data; size_t len; size_t cap; } crips_arena_i64;

int64_t crips_cell_new(int64_t v) {
    crips_cell_i64* c = (crips_cell_i64*)crips_xmalloc(sizeof(crips_cell_i64));
    atomic_init(&c->value, v);
    return (int64_t)(intptr_t)c;
}
int64_t crips_cell_get(int64_t h) { return atomic_load(&((crips_cell_i64*)(intptr_t)h)->value); }
bool crips_cell_set(int64_t h, int64_t v) { atomic_store(&((crips_cell_i64*)(intptr_t)h)->value, v); return true; }

int64_t crips_refcell_new(int64_t v) {
    crips_refcell_i64* c = (crips_refcell_i64*)crips_xmalloc(sizeof(crips_refcell_i64));
    atomic_init(&c->value, v); atomic_init(&c->borrowing, 0); atomic_init(&c->writing, 0);
    return (int64_t)(intptr_t)c;
}
int64_t crips_refcell_get(int64_t h) { return atomic_load(&((crips_refcell_i64*)(intptr_t)h)->value); }
bool crips_refcell_set(int64_t h, int64_t v) {
    crips_refcell_i64* c = (crips_refcell_i64*)(intptr_t)h;
    if (atomic_load(&c->borrowing) != 0 || atomic_load(&c->writing) != 0) return false;
    atomic_store(&c->value, v); return true;
}
bool crips_refcell_borrow_read(int64_t h) {
    crips_refcell_i64* c = (crips_refcell_i64*)(intptr_t)h;
    if (atomic_load(&c->writing) != 0) return false;
    atomic_fetch_add(&c->borrowing, 1); return true;
}
bool crips_refcell_borrow_write(int64_t h) {
    crips_refcell_i64* c = (crips_refcell_i64*)(intptr_t)h;
    if (atomic_load(&c->writing) != 0 || atomic_load(&c->borrowing) != 0) return false;
    atomic_store(&c->writing, 1); return true;
}
bool crips_refcell_release_read(int64_t h) {
    crips_refcell_i64* c = (crips_refcell_i64*)(intptr_t)h;
    int32_t cur = atomic_load(&c->borrowing);
    if (cur <= 0) return false;
    atomic_fetch_sub(&c->borrowing, 1); return true;
}
bool crips_refcell_release_write(int64_t h) {
    crips_refcell_i64* c = (crips_refcell_i64*)(intptr_t)h;
    if (atomic_load(&c->writing) == 0) return false;
    atomic_store(&c->writing, 0); return true;
}

int64_t crips_shared_i64_new(int64_t v) {
    crips_shared_i64* p = (crips_shared_i64*)crips_xmalloc(sizeof(crips_shared_i64));
    atomic_init(&p->strong, 1); atomic_init(&p->weak, 0); p->value = v;
    return (int64_t)(intptr_t)p;
}
int64_t crips_shared_i64_clone(int64_t h) {
    crips_shared_i64* p = (crips_shared_i64*)(intptr_t)h;
    if (atomic_load(&p->strong) <= 0) crips_panic("use of dropped shared pointer");
    atomic_fetch_add(&p->strong, 1);
    return h;
}
int64_t crips_shared_i64_get(int64_t h) {
    crips_shared_i64* p = (crips_shared_i64*)(intptr_t)h;
    if (atomic_load(&p->strong) <= 0) crips_panic("use of dropped shared pointer");
    return p->value;
}
int64_t crips_shared_i64_strong(int64_t h) { return atomic_load(&((crips_shared_i64*)(intptr_t)h)->strong); }
bool crips_shared_i64_drop(int64_t h) {
    crips_shared_i64* p = (crips_shared_i64*)(intptr_t)h;
    int64_t cur = atomic_load(&p->strong);
    if (cur <= 0) crips_panic("double drop of shared pointer");
    if (atomic_fetch_sub(&p->strong, 1) == 1) return true;
    return false;
}
int64_t crips_shared_i64_downgrade(int64_t h) {
    crips_shared_i64* p = (crips_shared_i64*)(intptr_t)h;
    if (atomic_load(&p->strong) <= 0) crips_panic("downgrade of dropped shared pointer");
    atomic_fetch_add(&p->weak, 1);
    return h;
}
int64_t crips_shared_i64_upgrade(int64_t h) {
    if (h == 0) return 0;
    crips_shared_i64* p = (crips_shared_i64*)(intptr_t)h;
    if (atomic_load(&p->weak) <= 0) return 0;
    int64_t cur = atomic_load(&p->strong);
    while (cur > 0) {
        if (atomic_compare_exchange_weak(&p->strong, &cur, cur + 1)) return h;
    }
    return 0;
}
int64_t crips_shared_i64_weak_count(int64_t h) {
    if (h == 0) return 0;
    return atomic_load(&((crips_shared_i64*)(intptr_t)h)->weak);
}
bool crips_shared_i64_weak_drop(int64_t h) {
    if (h == 0) return false;
    crips_shared_i64* p = (crips_shared_i64*)(intptr_t)h;
    int64_t cur = atomic_load(&p->weak);
    if (cur <= 0) return false;
    if (atomic_fetch_sub(&p->weak, 1) == 1) return atomic_load(&p->strong) == 0;
    return false;
}

int64_t crips_arena_new(void) {
    crips_arena_i64* a = (crips_arena_i64*)crips_xcalloc(1, sizeof(crips_arena_i64));
    return (int64_t)(intptr_t)a;
}
int64_t crips_arena_push(int64_t h, int64_t v) {
    crips_arena_i64* a = (crips_arena_i64*)(intptr_t)h;
    if (a->len == a->cap) {
        size_t nc = a->cap ? a->cap * 2 : 8;
        int64_t* nd = (int64_t*)crips_xmalloc(nc * sizeof(int64_t));
        for (size_t i = 0; i < a->len; i++) nd[i] = a->data[i];
        if (a->data) crips_xfree(a->data);
        a->data = nd; a->cap = nc;
    }
    a->data[a->len] = v;
    return (int64_t)(a->len++);
}
int64_t crips_arena_get(int64_t h, int64_t idx) {
    crips_arena_i64* a = (crips_arena_i64*)(intptr_t)h;
    if (idx < 0 || (size_t)idx >= a->len) crips_panic("arena index out of bounds");
    return a->data[idx];
}
bool crips_arena_set(int64_t h, int64_t idx, int64_t v) {
    crips_arena_i64* a = (crips_arena_i64*)(intptr_t)h;
    if (idx < 0 || (size_t)idx >= a->len) return false;
    a->data[idx] = v; return true;
}
int64_t crips_arena_len(int64_t h) { return (int64_t)((crips_arena_i64*)(intptr_t)h)->len; }
bool crips_arena_clear(int64_t h) {
    crips_arena_i64* a = (crips_arena_i64*)(intptr_t)h;
    a->len = 0; return true;
}
#endif
