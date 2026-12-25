/* ---- Concurrency, networking, and async I/O primitives for the
   self-hosted runtime. Included from crips_rt.c. ---- */

#ifndef MSG_NOSIGNAL
#define MSG_NOSIGNAL 0
#endif
#ifndef MSG_DONTWAIT
#define MSG_DONTWAIT 0
#endif

static void crips_task_abort(const char* msg) {
    fprintf(stderr, "panic: %s\n", msg);
    fflush(stderr);
    abort();
}

static void crips_sched_poke_sleepers(void) { }

static crips_str crips_str_alloc_owned(size_t len) {
    char* p = (char*)crips_xmalloc(len + 1);
    if (!p) crips_panic("out of memory");
    p[len] = 0;
    crips_str s = { p, len };
    return s;
}

static crips_str crips_str_clone(crips_str s) {
    crips_str r = crips_str_alloc_owned(s.len);
    if (s.len && s.p) memcpy((char*)r.p, s.p, s.len);
    return r;
}

static crips_str crips_str_from_raw_owned(char* raw, size_t len) {
    crips_str s = crips_str_alloc_owned(len);
    if (len && raw) memcpy((char*)s.p, raw, len);
    if (raw) crips_xfree(raw);
    return s;
}

static void crips_text_adopt(crips_str s) { (void)s; }
static void crips_text_attach_temp(crips_str s) { (void)s; }
static void crips_text_release(crips_str* s) { (void)s; }

static crips_str crips_cstr_str(const char* s) {
    crips_str v = { s ? s : "", s ? strlen(s) : 0 };
    return v;
}
static char* crips_str_cstr(crips_str s) {
    char* p = (char*)crips_xmalloc(s.len + 1);
    if (!p) crips_panic("out of memory");
    if (s.len && s.p) memcpy(p, s.p, s.len);
    p[s.len] = 0;
    return p;
}

static void crips_block_run(void (*fn)(void*), void* arg) { fn(arg); }

/* ---- Library concurrency externs ---- */
static int64_t crips_mutex_new(void) {
    pthread_mutex_t* m = (pthread_mutex_t*)crips_xmalloc(sizeof(pthread_mutex_t));
    if (pthread_mutex_init(m, NULL) != 0) crips_panic("mutex init failed");
    return (int64_t)(intptr_t)m;
}
static bool crips_mutex_lock(int64_t h) {
    if (pthread_mutex_lock((pthread_mutex_t*)(intptr_t)h) != 0) return false;
    return true;
}
static bool crips_mutex_unlock(int64_t h) {
    return pthread_mutex_unlock((pthread_mutex_t*)(intptr_t)h) == 0;
}
static int64_t crips_rwlock_new(void) {
    pthread_rwlock_t* l = (pthread_rwlock_t*)crips_xmalloc(sizeof(pthread_rwlock_t));
    if (pthread_rwlock_init(l, NULL) != 0) crips_panic("rwlock init failed");
    return (int64_t)(intptr_t)l;
}
static bool crips_rwlock_read_lock(int64_t h) {
    return pthread_rwlock_rdlock((pthread_rwlock_t*)(intptr_t)h) == 0;
}
static bool crips_rwlock_read_unlock(int64_t h) {
    return pthread_rwlock_unlock((pthread_rwlock_t*)(intptr_t)h) == 0;
}
static bool crips_rwlock_write_lock(int64_t h) {
    return pthread_rwlock_wrlock((pthread_rwlock_t*)(intptr_t)h) == 0;
}
static bool crips_rwlock_write_unlock(int64_t h) {
    return pthread_rwlock_unlock((pthread_rwlock_t*)(intptr_t)h) == 0;
}

static _Atomic int64_t* crips_as_atomic(int64_t h) {
    return (_Atomic int64_t*)(intptr_t)h;
}
static int64_t crips_atomic_new(int64_t value) {
    _Atomic int64_t* p = (_Atomic int64_t*)crips_xmalloc(sizeof(_Atomic int64_t));
    atomic_init(p, value);
    return (int64_t)(intptr_t)p;
}
static int64_t crips_atomic_load(int64_t h) { return atomic_load(crips_as_atomic(h)); }
static bool crips_atomic_store(int64_t h, int64_t v) { atomic_store(crips_as_atomic(h), v); return true; }
static int64_t crips_atomic_add(int64_t h, int64_t v) { return atomic_fetch_add(crips_as_atomic(h), v) + v; }
static bool crips_atomic_cas(int64_t h, int64_t expected, int64_t desired) {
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
static int64_t crips_atomic_load_ex(int64_t h, int64_t order) {
    return atomic_load_explicit(crips_as_atomic(h), crips_atomic_order(order));
}
static bool crips_atomic_store_ex(int64_t h, int64_t v, int64_t order) {
    atomic_store_explicit(crips_as_atomic(h), v, crips_atomic_order(order));
    return true;
}
static int64_t crips_atomic_add_ex(int64_t h, int64_t v, int64_t order) {
    return atomic_fetch_add_explicit(crips_as_atomic(h), v, crips_atomic_order(order)) + v;
}
static bool crips_atomic_cas_ex(int64_t h, int64_t expected, int64_t desired, int64_t order) {
    int64_t exp = expected;
    return atomic_compare_exchange_strong_explicit(
        crips_as_atomic(h), &exp, desired,
        crips_atomic_order(order), crips_atomic_fail_order(order));
}
static int64_t crips_atomic_exchange_ex(int64_t h, int64_t v, int64_t order) {
    return atomic_exchange_explicit(crips_as_atomic(h), v, crips_atomic_order(order));
}
static bool crips_atomic_fence(int64_t order) {
    atomic_thread_fence(crips_atomic_order(order));
    return true;
}

static int64_t crips_cond_new(void) {
    pthread_cond_t* c = (pthread_cond_t*)crips_xmalloc(sizeof(pthread_cond_t));
    if (pthread_cond_init(c, NULL) != 0) crips_panic("condvar init failed");
    return (int64_t)(intptr_t)c;
}
static bool crips_cond_wait(int64_t ch, int64_t mh) {
    return pthread_cond_wait((pthread_cond_t*)(intptr_t)ch, (pthread_mutex_t*)(intptr_t)mh) == 0;
}
static bool crips_cond_wait_timeout(int64_t ch, int64_t mh, int64_t timeout_ms) {
    pthread_cond_t* c = (pthread_cond_t*)(intptr_t)ch;
    pthread_mutex_t* m = (pthread_mutex_t*)(intptr_t)mh;
    if (timeout_ms < 0) timeout_ms = 0;
    struct timespec ts;
    clock_gettime(CLOCK_REALTIME, &ts);
    int64_t add_ns = (timeout_ms % 1000) * 1000000L;
    ts.tv_sec += (time_t)(timeout_ms / 1000 + (ts.tv_nsec + add_ns) / 1000000000L);
    ts.tv_nsec = (ts.tv_nsec + add_ns) % 1000000000L;
    return pthread_cond_timedwait(c, m, &ts) == 0;
}
static bool crips_cond_notify(int64_t ch) {
    return pthread_cond_signal((pthread_cond_t*)(intptr_t)ch) == 0;
}
static bool crips_cond_notify_all(int64_t ch) {
    return pthread_cond_broadcast((pthread_cond_t*)(intptr_t)ch) == 0;
}

typedef struct {
    pthread_mutex_t mu;
    pthread_cond_t cv;
    int64_t count;
    int64_t waiting;
    int64_t generation;
} crips_barrier;
static int64_t crips_barrier_new(int64_t count) {
    if (count < 1) count = 1;
    crips_barrier* b = (crips_barrier*)crips_xcalloc(1, sizeof(crips_barrier));
    pthread_mutex_init(&b->mu, NULL);
    pthread_cond_init(&b->cv, NULL);
    b->count = count;
    return (int64_t)(intptr_t)b;
}
static bool crips_barrier_wait(int64_t h) {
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

static int64_t crips_cancel_new(void) {
    _Atomic bool* p = (_Atomic bool*)crips_xmalloc(sizeof(_Atomic bool));
    atomic_init(p, false);
    return (int64_t)(intptr_t)p;
}
static bool crips_cancel_request(int64_t h) {
    atomic_store((_Atomic bool*)(intptr_t)h, true);
    return true;
}
static bool crips_cancel_is_cancelled(int64_t h) {
    return atomic_load((_Atomic bool*)(intptr_t)h);
}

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

static int64_t crips_chan_int_new(void) {
    crips_int_queue* q = (crips_int_queue*)crips_xcalloc(1, sizeof(crips_int_queue));
    pthread_mutex_init(&q->mu, NULL);
    pthread_cond_init(&q->cv, NULL);
    return (int64_t)(intptr_t)q;
}
static bool crips_chan_int_send(int64_t h, int64_t value) {
    crips_int_queue* q = (crips_int_queue*)(intptr_t)h;
    pthread_mutex_lock(&q->mu);
    if (q->len == q->cap) {
        size_t nc = q->cap ? q->cap * 2 : 16;
        int64_t* nv = (int64_t*)crips_xmalloc(nc * sizeof(int64_t));
        for (size_t i = 0; i < q->len; i++) nv[i] = q->values[(q->head + i) % q->cap];
        if (q->values) crips_xfree(q->values);
        q->values = nv;
        q->cap = nc;
        q->head = 0;
        q->tail = q->len;
    }
    q->values[q->tail] = value;
    q->tail = (q->tail + 1) % q->cap;
    q->len++;
    pthread_cond_signal(&q->cv);
    pthread_mutex_unlock(&q->mu);
    return true;
}
static int64_t crips_chan_int_recv(int64_t h) {
    crips_int_queue* q = (crips_int_queue*)(intptr_t)h;
    pthread_mutex_lock(&q->mu);
    while (q->len == 0) pthread_cond_wait(&q->cv, &q->mu);
    int64_t v = q->values[q->head];
    q->head = (q->head + 1) % q->cap;
    q->len--;
    pthread_mutex_unlock(&q->mu);
    return v;
}
static int64_t crips_chan_text_new(void) {
    crips_text_queue* q = (crips_text_queue*)crips_xcalloc(1, sizeof(crips_text_queue));
    pthread_mutex_init(&q->mu, NULL);
    pthread_cond_init(&q->cv, NULL);
    return (int64_t)(intptr_t)q;
}
static bool crips_chan_text_send(int64_t h, const char* value) {
    crips_text_queue* q = (crips_text_queue*)(intptr_t)h;
    crips_str v = crips_cstr_str(value);
    pthread_mutex_lock(&q->mu);
    if (q->len == q->cap) {
        size_t nc = q->cap ? q->cap * 2 : 8;
        crips_str* nv = (crips_str*)crips_xmalloc(nc * sizeof(crips_str));
        for (size_t i = 0; i < q->len; i++) nv[i] = q->values[(q->head + i) % q->cap];
        if (q->values) crips_xfree(q->values);
        q->values = nv;
        q->cap = nc;
        q->head = 0;
        q->tail = q->len;
    }
    q->values[q->tail] = crips_str_clone(v);
    q->tail = (q->tail + 1) % q->cap;
    q->len++;
    pthread_cond_signal(&q->cv);
    pthread_mutex_unlock(&q->mu);
    return true;
}
static char* crips_chan_text_recv(int64_t h) {
    crips_text_queue* q = (crips_text_queue*)(intptr_t)h;
    pthread_mutex_lock(&q->mu);
    while (q->len == 0) pthread_cond_wait(&q->cv, &q->mu);
    crips_str v = q->values[q->head];
    q->head = (q->head + 1) % q->cap;
    q->len--;
    pthread_mutex_unlock(&q->mu);
    return crips_str_cstr(v);
}

/* ---- Synchronous TCP helpers ---- */
static int64_t crips_tcp_listen(int64_t port) {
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
static int64_t crips_tcp_local_port(int64_t fd) {
    struct sockaddr_in addr;
    socklen_t len = sizeof(addr);
    if (getsockname((int)fd, (struct sockaddr*)&addr, &len) != 0) return -1;
    return (int64_t)ntohs(addr.sin_port);
}
static int64_t crips_tcp_accept(int64_t fd) {
    int cfd = accept((int)fd, NULL, NULL);
    return cfd < 0 ? -1 : (int64_t)cfd;
}
static int64_t crips_tcp_connect(const char* host, int64_t port) {
    char hbuf[1024];
    size_t n = host ? strlen(host) : 0;
    if (n > sizeof(hbuf) - 1) n = sizeof(hbuf) - 1;
    if (n) memcpy(hbuf, host, n);
    hbuf[n] = 0;
    struct addrinfo hints, *res = NULL;
    memset(&hints, 0, sizeof(hints));
    hints.ai_family = AF_UNSPEC;
    hints.ai_socktype = SOCK_STREAM;
    char pstr[32];
    snprintf(pstr, sizeof(pstr), "%lld", (long long)port);
    if (getaddrinfo(hbuf[0] ? hbuf : "127.0.0.1", pstr, &hints, &res) != 0 || !res) return -1;
    int fd = -1;
    for (struct addrinfo* ai = res; ai; ai = ai->ai_next) {
        fd = socket(ai->ai_family, ai->ai_socktype, ai->ai_protocol);
        if (fd < 0) continue;
        if (connect(fd, ai->ai_addr, ai->ai_addrlen) == 0) break;
        close(fd);
        fd = -1;
    }
    freeaddrinfo(res);
    return fd;
}
static bool crips_tcp_send(int64_t fd, const char* data) {
    size_t len = data ? strlen(data) : 0;
    size_t sent = 0;
    while (sent < len) {
        ssize_t n = send((int)fd, data + sent, len - sent, MSG_NOSIGNAL);
        if (n <= 0) return false;
        sent += (size_t)n;
    }
    return true;
}
static char* crips_tcp_recv(int64_t fd, int64_t max_bytes) {
    if (max_bytes <= 0) max_bytes = 4096;
    char* buf = (char*)crips_xmalloc((size_t)max_bytes + 1);
    ssize_t n = recv((int)fd, buf, (size_t)max_bytes, 0);
    if (n < 0) n = 0;
    buf[n] = 0;
    return buf;
}
static bool crips_tcp_close(int64_t fd) { return close((int)fd) == 0; }

/* ---- Async jobs ---- */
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
} crips_async_job;

typedef struct {
    uint32_t generation;
    int in_use;
    crips_async_job* job;
} crips_async_slot;

static pthread_mutex_t crips_async_mu = PTHREAD_MUTEX_INITIALIZER;
static crips_async_slot* crips_async_slots = NULL;
static size_t crips_async_slot_count = 0;
static size_t crips_async_slot_cap = 0;
static int crips_async_stopping = 0;

static crips_str crips_async_copy_str(crips_str s) { return crips_str_clone(s); }

static int64_t crips_async_now_ms(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (int64_t)ts.tv_sec * 1000 + (int64_t)(ts.tv_nsec / 1000000L);
}

static void crips_async_retain(crips_async_job* j) {
    atomic_fetch_add(&j->refs, 1);
}
static void crips_async_unref(crips_async_job* j) {
    if (!j) return;
    if (atomic_fetch_sub(&j->refs, 1) != 1) return;
    if (j->result_fd >= 0) {
        close((int)j->result_fd);
        j->result_fd = -1;
    }
    pthread_mutex_destroy(&j->mu);
    pthread_cond_destroy(&j->cv);
    crips_xfree(j);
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
    if (!crips_async_job_expired(j)) return;
    pthread_mutex_lock(&j->mu);
    if (j->done) {
        if (j->ok) {
            j->ok = 0;
            if (j->result_fd >= 0) { close((int)j->result_fd); j->result_fd = -1; }
            j->result_text = crips_str_empty();
            snprintf(j->error, sizeof(j->error), "async operation timed out");
            pthread_cond_broadcast(&j->cv);
        }
        pthread_mutex_unlock(&j->mu);
        return;
    }
    pthread_mutex_unlock(&j->mu);
    crips_async_fail_pending(j, "async operation timed out");
}

static const char* crips_async_abort_reason(crips_async_job* j) {
    if (crips_async_stopping) return "async runtime shutting down";
    if (atomic_load(&j->cancelled)) return "async operation cancelled";
    if (j->owner_token && crips_token_is_cancelled(j->owner_token)) return "async operation cancelled";
    if (crips_async_job_expired(j)) return "async operation timed out";
    return NULL;
}

static void crips_async_complete_impl(crips_async_job* j, int ok, int64_t fd, crips_str text, const char* err) {
    pthread_mutex_lock(&j->mu);
    if (j->done) {
        pthread_mutex_unlock(&j->mu);
        if (fd >= 0) close((int)fd);
        return;
    }
    j->ok = ok ? 1 : 0;
    j->result_fd = fd;
    j->result_text = text;
    if (!ok) {
        if (err && *err) snprintf(j->error, sizeof(j->error), "%s", err);
        else snprintf(j->error, sizeof(j->error), "async operation failed");
    } else {
        j->error[0] = 0;
    }
    j->done = 1;
    pthread_cond_broadcast(&j->cv);
    pthread_mutex_unlock(&j->mu);
    crips_sched_poke_sleepers();
}
static void crips_async_complete(crips_async_job* j, int ok, int64_t fd, crips_str text, const char* err) {
    crips_async_complete_impl(j, ok, fd, text, err);
}
static void crips_async_complete_owned(crips_async_job* j, int64_t fd, crips_str text) {
    crips_async_complete_impl(j, 1, fd, text, NULL);
}

static int crips_async_wait_fd_events(crips_async_job* j, int fd, short events, short* revents_out) {
    if (revents_out) *revents_out = 0;
    for (;;) {
        if (crips_async_stopping) return CRIPS_ASYNC_WAIT_STOPPED;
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
        if (j->deadline_ms < 0) slice = 1;
        else {
            int64_t remaining = j->deadline_ms - crips_async_now_ms();
            if (remaining <= 0) slice = 1;
            else if (remaining < slice) slice = (int)remaining;
        }
    }
    if (slice < 1) slice = 1;
    poll(NULL, 0, slice);
}
static void crips_async_wait_message(int wait, const char* prefix, char* msg, size_t msgcap) {
    const char* reason = wait == CRIPS_ASYNC_WAIT_CANCELLED ? "async operation cancelled"
        : wait == CRIPS_ASYNC_WAIT_TIMED_OUT ? "async operation timed out"
        : wait == CRIPS_ASYNC_WAIT_STOPPED ? "async runtime shutting down"
        : "async poll failed";
    snprintf(msg, msgcap, "%s: %s", prefix, reason);
}

static void crips_async_exec_read_file(crips_async_job* j) {
    char msg[256];
    const char* aborted = crips_async_abort_reason(j);
    if (aborted) { crips_async_complete(j, 0, -1, crips_str_empty(), aborted); return; }
    char pbuf[1024];
    size_t pn = j->arg_text.len < sizeof(pbuf) - 1 ? j->arg_text.len : sizeof(pbuf) - 1;
    memcpy(pbuf, j->arg_text.p, pn);
    pbuf[pn] = 0;
    int fd = open(pbuf, O_RDONLY | O_NONBLOCK | O_CLOEXEC);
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
        if (S_ISREG(st.st_mode) && st.st_size > 0 && (uint64_t)st.st_size < (uint64_t)SIZE_MAX - 1)
            cap = (size_t)st.st_size + 1;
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
    if (aborted) { crips_async_complete(j, 0, -1, crips_str_empty(), aborted); return; }
    char pbuf[1024];
    size_t pn = j->arg_text.len < sizeof(pbuf) - 1 ? j->arg_text.len : sizeof(pbuf) - 1;
    memcpy(pbuf, j->arg_text.p, pn);
    pbuf[pn] = 0;
    struct stat pst;
    int target_fifo = stat(pbuf, &pst) == 0 && S_ISFIFO(pst.st_mode);
    int fd = -1;
    for (;;) {
        aborted = crips_async_abort_reason(j);
        if (aborted) { crips_async_complete(j, 0, -1, crips_str_empty(), aborted); return; }
        fd = open(pbuf, O_WRONLY | O_CREAT | O_TRUNC | O_NONBLOCK | O_CLOEXEC, 0666);
        if (fd >= 0) break;
        int open_err = errno;
        if (target_fifo && open_err == ENXIO) {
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
    if (close_rc != 0) {
        snprintf(msg, sizeof(msg), "cannot close file: %s", strerror(errno));
        crips_async_complete(j, 0, -1, crips_str_empty(), msg);
        return;
    }
    crips_async_complete(j, 1, -1, crips_str_empty(), NULL);
}

static int crips_async_do_connect(crips_async_job* j, const char* host, int64_t port, char* msg, size_t msgcap) {
    const char* aborted = crips_async_abort_reason(j);
    if (aborted) { snprintf(msg, msgcap, "%s", aborted); return -1; }
    if (port <= 0 || port > 65535) { snprintf(msg, msgcap, "invalid port"); return -1; }
    struct addrinfo hints, *res = NULL;
    memset(&hints, 0, sizeof(hints));
    hints.ai_family = AF_UNSPEC;
    hints.ai_socktype = SOCK_STREAM;
    char pstr[32];
    snprintf(pstr, sizeof(pstr), "%lld", (long long)port);
    int gai = getaddrinfo((host && *host) ? host : "127.0.0.1", pstr, &hints, &res);
    if (gai != 0 || !res) {
        if (gai != 0) snprintf(msg, msgcap, "resolve failed: %s", gai_strerror(gai));
        else snprintf(msg, msgcap, "resolve failed: no addresses");
        return -1;
    }
    aborted = crips_async_abort_reason(j);
    if (aborted) { freeaddrinfo(res); snprintf(msg, msgcap, "%s", aborted); return -1; }
    int fd = -1;
    int last_err = 0;
    int msg_set = 0;
    for (struct addrinfo* ai = res; ai; ai = ai->ai_next) {
        aborted = crips_async_abort_reason(j);
        if (aborted) { snprintf(msg, msgcap, "%s", aborted); msg_set = 1; break; }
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
        if (aborted) { close(fd); fd = -1; snprintf(msg, msgcap, "%s", aborted); msg_set = 1; }
    }
    if (fd < 0 && !msg_set) {
        if (last_err == 0) last_err = ECONNREFUSED;
        snprintf(msg, msgcap, "connect failed: %s", strerror(last_err));
    }
    return fd;
}

static void crips_async_exec_tcp_connect(crips_async_job* j) {
    char hbuf[1024];
    size_t n = j->arg_text.len < sizeof(hbuf) - 1 ? j->arg_text.len : sizeof(hbuf) - 1;
    memcpy(hbuf, j->arg_text.p, n);
    hbuf[n] = 0;
    char msg[256];
    msg[0] = 0;
    int fd = crips_async_do_connect(j, hbuf, j->arg1, msg, sizeof(msg));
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
            if (aborted) { close(c); snprintf(msg, sizeof(msg), "%s", aborted); break; }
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
        if (aborted) { snprintf(msg, sizeof(msg), "%s", aborted); failed = 1; break; }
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
    if (aborted) { crips_async_complete(j, 0, -1, crips_str_empty(), aborted); return; }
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
    char hbuf[1024];
    size_t hn = j->arg_text.len < sizeof(hbuf) - 1 ? j->arg_text.len : sizeof(hbuf) - 1;
    memcpy(hbuf, j->arg_text.p, hn);
    hbuf[hn] = 0;
    const char* host = hbuf[0] ? hbuf : "127.0.0.1";
    int gai = getaddrinfo(host, pstr, &hints, &res);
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
                if ((size_t)n == j->arg_text2.len) sent_ok = 1;
                else last_err = EIO;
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
    if (aborted) { crips_async_complete(j, 0, -1, crips_str_empty(), aborted); return; }
    if (sent_ok) crips_async_complete(j, 1, -1, crips_str_empty(), NULL);
    else {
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
    if (aborted) { crips_async_complete(j, 0, -1, crips_str_empty(), aborted); return; }
    if (!j->arg_text.p || j->arg_text.len == 0) {
        crips_async_complete(j, 0, -1, crips_str_empty(), "empty host");
        return;
    }
    char hbuf[1024];
    size_t hn = j->arg_text.len < sizeof(hbuf) - 1 ? j->arg_text.len : sizeof(hbuf) - 1;
    memcpy(hbuf, j->arg_text.p, hn);
    hbuf[hn] = 0;
    struct addrinfo hints, *res = NULL;
    memset(&hints, 0, sizeof(hints));
    hints.ai_family = AF_UNSPEC;
    hints.ai_socktype = SOCK_STREAM;
    int gai = getaddrinfo(hbuf, NULL, &hints, &res);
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
    for (struct addrinfo* ai = res; ai; ai = ai->ai_next) {
        if (ai->ai_family != AF_INET) continue;
        addr[0] = 0;
        if (getnameinfo(ai->ai_addr, ai->ai_addrlen, addr, sizeof(addr), NULL, 0, NI_NUMERICHOST) == 0 && addr[0]) {
            found = 1;
            break;
        }
    }
    freeaddrinfo(res);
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
    if (aborted) { crips_async_complete(j, 0, -1, crips_str_empty(), aborted); return; }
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

static void* crips_async_worker(void* arg) {
    crips_async_job* j = (crips_async_job*)arg;
    struct timespec delay = { 0, 2000000L };
    nanosleep(&delay, NULL);
    crips_async_execute(j);
    crips_async_unref(j);
    return NULL;
}

static int64_t crips_async_slot_acquire_locked(crips_async_job* j) {
    size_t idx = (size_t)-1;
    for (size_t i = 0; i < crips_async_slot_count; i++) {
        if (!crips_async_slots[i].in_use) { idx = i; break; }
    }
    if (idx == (size_t)-1) {
        if (crips_async_slot_count == crips_async_slot_cap) {
            size_t newcap = crips_async_slot_cap ? crips_async_slot_cap * 2 : 64;
            crips_async_slots = (crips_async_slot*)crips_xrealloc(
                crips_async_slots, newcap * sizeof(crips_async_slot));
            memset(crips_async_slots + crips_async_slot_cap, 0,
                   (newcap - crips_async_slot_cap) * sizeof(crips_async_slot));
            crips_async_slot_cap = newcap;
        }
        idx = crips_async_slot_count++;
        crips_async_slots[idx].generation = 1;
        crips_async_slots[idx].in_use = 0;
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
    crips_async_job* j = (crips_async_job*)crips_xcalloc(1, sizeof(crips_async_job));
    j->kind = kind;
    j->result_fd = -1;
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
    if (timeout_ms <= 0) j->deadline_ms = -1;
    else if (timeout_ms > INT64_MAX - now) j->deadline_ms = INT64_MAX;
    else j->deadline_ms = now + timeout_ms;
    return j;
}

static int64_t crips_async_submit(crips_async_job* j) {
    j->handle = j->handle;
    int64_t handle = j->handle;
    crips_async_retain(j);
    pthread_t th;
    pthread_attr_t attr;
    pthread_attr_init(&attr);
    pthread_attr_setdetachstate(&attr, PTHREAD_CREATE_DETACHED);
    if (pthread_create(&th, &attr, crips_async_worker, j) != 0) {
        pthread_attr_destroy(&attr);
        crips_async_complete(j, 0, -1, crips_str_empty(), "failed to start async worker");
        crips_async_unref(j);
        return handle;
    }
    pthread_attr_destroy(&attr);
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

static int64_t crips_async_read_file(const char* path) {
    crips_async_job* j = crips_async_new(CRIPS_ASYNC_READ_FILE);
    j->arg_text = crips_async_copy_str(crips_cstr_str(path));
    return crips_async_submit(j);
}
static int64_t crips_async_write_file(const char* path, const char* content) {
    crips_async_job* j = crips_async_new(CRIPS_ASYNC_WRITE_FILE);
    j->arg_text = crips_async_copy_str(crips_cstr_str(path));
    j->arg_text2 = crips_async_copy_str(crips_cstr_str(content));
    return crips_async_submit(j);
}
static int64_t crips_async_tcp_connect(const char* host, int64_t port) {
    crips_async_job* j = crips_async_new(CRIPS_ASYNC_TCP_CONNECT);
    j->arg_text = crips_async_copy_str(crips_cstr_str(host));
    j->arg1 = port;
    return crips_async_submit(j);
}
static int64_t crips_async_tcp_accept(int64_t listener_fd) {
    crips_async_job* j = crips_async_new(CRIPS_ASYNC_TCP_ACCEPT);
    j->arg1 = listener_fd;
    return crips_async_submit(j);
}
static int64_t crips_async_tcp_send(int64_t fd, const char* data) {
    crips_async_job* j = crips_async_new(CRIPS_ASYNC_TCP_SEND);
    j->arg1 = fd;
    j->arg_text = crips_async_copy_str(crips_cstr_str(data));
    return crips_async_submit(j);
}
static int64_t crips_async_tcp_recv(int64_t fd, int64_t max_bytes) {
    crips_async_job* j = crips_async_new(CRIPS_ASYNC_TCP_RECV);
    j->arg1 = fd;
    j->arg2 = max_bytes;
    return crips_async_submit(j);
}
static int64_t crips_async_read_file_timeout(const char* path, int64_t timeout_ms) {
    crips_async_job* j = crips_async_new_timeout(CRIPS_ASYNC_READ_FILE, timeout_ms);
    j->arg_text = crips_async_copy_str(crips_cstr_str(path));
    return crips_async_submit(j);
}
static int64_t crips_async_write_file_timeout(const char* path, const char* content, int64_t timeout_ms) {
    crips_async_job* j = crips_async_new_timeout(CRIPS_ASYNC_WRITE_FILE, timeout_ms);
    j->arg_text = crips_async_copy_str(crips_cstr_str(path));
    j->arg_text2 = crips_async_copy_str(crips_cstr_str(content));
    return crips_async_submit(j);
}
static int64_t crips_async_tcp_connect_timeout(const char* host, int64_t port, int64_t timeout_ms) {
    crips_async_job* j = crips_async_new_timeout(CRIPS_ASYNC_TCP_CONNECT, timeout_ms);
    j->arg_text = crips_async_copy_str(crips_cstr_str(host));
    j->arg1 = port;
    return crips_async_submit(j);
}
static int64_t crips_async_tcp_accept_timeout(int64_t listener_fd, int64_t timeout_ms) {
    crips_async_job* j = crips_async_new_timeout(CRIPS_ASYNC_TCP_ACCEPT, timeout_ms);
    j->arg1 = listener_fd;
    return crips_async_submit(j);
}
static int64_t crips_async_tcp_send_timeout(int64_t fd, const char* data, int64_t timeout_ms) {
    crips_async_job* j = crips_async_new_timeout(CRIPS_ASYNC_TCP_SEND, timeout_ms);
    j->arg1 = fd;
    j->arg_text = crips_async_copy_str(crips_cstr_str(data));
    return crips_async_submit(j);
}
static int64_t crips_async_tcp_recv_timeout(int64_t fd, int64_t max_bytes, int64_t timeout_ms) {
    crips_async_job* j = crips_async_new_timeout(CRIPS_ASYNC_TCP_RECV, timeout_ms);
    j->arg1 = fd;
    j->arg2 = max_bytes;
    return crips_async_submit(j);
}

static int64_t crips_async_udp_bind(int64_t port) {
    if (port < 0 || port > 65535) return -1;
    int fd = socket(AF_INET, SOCK_DGRAM, 0);
    if (fd < 0) return -1;
    struct sockaddr_in addr;
    memset(&addr, 0, sizeof(addr));
    addr.sin_family = AF_INET;
    addr.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    addr.sin_port = htons((uint16_t)port);
    if (bind(fd, (struct sockaddr*)&addr, sizeof(addr)) != 0) { close(fd); return -1; }
    return (int64_t)fd;
}
static int64_t crips_async_udp_local_port(int64_t fd) {
    if (fd < 0) return -1;
    struct sockaddr_in addr;
    socklen_t len = sizeof(addr);
    if (getsockname((int)fd, (struct sockaddr*)&addr, &len) != 0) return -1;
    return (int64_t)ntohs(addr.sin_port);
}
static char* crips_async_udp_local_addr(int64_t fd) {
    if (fd < 0) return NULL;
    struct sockaddr_in addr;
    socklen_t len = sizeof(addr);
    if (getsockname((int)fd, (struct sockaddr*)&addr, &len) != 0) return NULL;
    char buf[64];
    if (!inet_ntop(AF_INET, &addr.sin_addr, buf, sizeof(buf))) return NULL;
    size_t n = strlen(buf);
    char* out = (char*)crips_xmalloc(n + 1);
    memcpy(out, buf, n + 1);
    return out;
}
static bool crips_async_udp_close(int64_t fd) {
    if (fd < 0) return false;
    return close((int)fd) == 0;
}
static int64_t crips_async_udp_send_to(int64_t fd, const char* host, int64_t port, const char* data) {
    crips_async_job* j = crips_async_new(CRIPS_ASYNC_UDP_SEND);
    j->arg1 = fd;
    j->arg_text = crips_async_copy_str(crips_cstr_str(host));
    j->arg2 = port;
    j->arg_text2 = crips_async_copy_str(crips_cstr_str(data));
    return crips_async_submit(j);
}
static int64_t crips_async_udp_send_to_timeout(int64_t fd, const char* host, int64_t port, const char* data, int64_t timeout_ms) {
    crips_async_job* j = crips_async_new_timeout(CRIPS_ASYNC_UDP_SEND, timeout_ms);
    j->arg1 = fd;
    j->arg_text = crips_async_copy_str(crips_cstr_str(host));
    j->arg2 = port;
    j->arg_text2 = crips_async_copy_str(crips_cstr_str(data));
    return crips_async_submit(j);
}
static int64_t crips_async_udp_recv_from(int64_t fd, int64_t max_bytes) {
    crips_async_job* j = crips_async_new(CRIPS_ASYNC_UDP_RECV);
    j->arg1 = fd;
    j->arg2 = max_bytes;
    return crips_async_submit(j);
}
static int64_t crips_async_udp_recv_from_timeout(int64_t fd, int64_t max_bytes, int64_t timeout_ms) {
    crips_async_job* j = crips_async_new_timeout(CRIPS_ASYNC_UDP_RECV, timeout_ms);
    j->arg1 = fd;
    j->arg2 = max_bytes;
    return crips_async_submit(j);
}
static int64_t crips_async_dns_resolve(const char* host) {
    crips_async_job* j = crips_async_new(CRIPS_ASYNC_DNS_RESOLVE);
    j->arg_text = crips_async_copy_str(crips_cstr_str(host));
    return crips_async_submit(j);
}
static int64_t crips_async_dns_resolve_timeout(const char* host, int64_t timeout_ms) {
    crips_async_job* j = crips_async_new_timeout(CRIPS_ASYNC_DNS_RESOLVE, timeout_ms);
    j->arg_text = crips_async_copy_str(crips_cstr_str(host));
    return crips_async_submit(j);
}

static int64_t crips_async_wait_handle(crips_async_job* j, int has_timeout, int64_t timeout_ms) {
    int64_t wait_deadline = 0;
    if (has_timeout) {
        if (timeout_ms <= 0) wait_deadline = -1;
        else {
            int64_t now = crips_async_now_ms();
            if (timeout_ms > INT64_MAX - now) wait_deadline = INT64_MAX;
            else wait_deadline = now + timeout_ms;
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
        if (crips_tls_worker >= 0) {
            crips_task* w = crips_sched_take(crips_tls_worker);
            if (w) crips_task_run(w);
        }
    }
}

static int64_t crips_async_status(int64_t handle) {
    crips_async_job* j = crips_async_lookup_ref(handle);
    if (!j) return -1;
    crips_async_apply_deadline(j);
    pthread_mutex_lock(&j->mu);
    int64_t status = !j->done ? 0 : (j->ok ? 1 : 2);
    pthread_mutex_unlock(&j->mu);
    crips_async_unref(j);
    return status;
}
static bool crips_async_is_done(int64_t handle) {
    crips_async_job* j = crips_async_lookup_ref(handle);
    if (!j) return false;
    crips_async_apply_deadline(j);
    pthread_mutex_lock(&j->mu);
    bool done = j->done != 0;
    pthread_mutex_unlock(&j->mu);
    crips_async_unref(j);
    return done;
}
static int64_t crips_async_try_await(int64_t handle) {
    crips_async_job* j = crips_async_lookup_ref(handle);
    if (!j) return -1;
    crips_async_apply_deadline(j);
    pthread_mutex_lock(&j->mu);
    int64_t rc = !j->done ? 0 : (j->ok ? 1 : 2);
    pthread_mutex_unlock(&j->mu);
    crips_async_unref(j);
    return rc;
}
static int64_t crips_async_await(int64_t handle) {
    crips_async_job* j = crips_async_lookup_ref(handle);
    if (!j) return -1;
    int64_t rc = crips_async_wait_handle(j, 0, 0);
    crips_async_unref(j);
    return rc;
}
static int64_t crips_async_await_timeout(int64_t handle, int64_t timeout_ms) {
    crips_async_job* j = crips_async_lookup_ref(handle);
    if (!j) return -1;
    int64_t rc = crips_async_wait_handle(j, 1, timeout_ms);
    crips_async_unref(j);
    return rc;
}
static bool crips_async_cancel(int64_t handle) {
    crips_async_job* j = crips_async_lookup_ref(handle);
    if (!j) return false;
    crips_async_apply_deadline(j);
    bool ok = crips_async_fail_pending(j, "async operation cancelled") != 0;
    crips_async_unref(j);
    return ok;
}
static char* crips_async_error(int64_t handle) {
    crips_async_job* j = crips_async_lookup_ref(handle);
    if (!j) {
        char* out = (char*)crips_xmalloc(25);
        memcpy(out, "invalid async job handle", 25);
        return out;
    }
    crips_async_apply_deadline(j);
    pthread_mutex_lock(&j->mu);
    if (j->done && !j->ok) {
        const char* msg = j->error[0] ? j->error : "async operation failed";
        size_t n = strlen(msg);
        char* out = (char*)crips_xmalloc(n + 1);
        memcpy(out, msg, n + 1);
        pthread_mutex_unlock(&j->mu);
        crips_async_unref(j);
        return out;
    }
    pthread_mutex_unlock(&j->mu);
    crips_async_unref(j);
    return NULL;
}
static char* crips_async_result_text(int64_t handle) {
    crips_async_job* j = crips_async_lookup_ref(handle);
    if (!j) return NULL;
    crips_async_apply_deadline(j);
    pthread_mutex_lock(&j->mu);
    if (j->done && j->ok && j->result_text.p) {
        crips_str out = j->result_text;
        j->result_text = crips_str_empty();
        char* c = crips_str_cstr(out);
        pthread_mutex_unlock(&j->mu);
        crips_async_unref(j);
        return c;
    }
    pthread_mutex_unlock(&j->mu);
    crips_async_unref(j);
    return NULL;
}
static int64_t crips_async_take_fd(int64_t handle) {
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
static bool crips_async_release(int64_t handle) {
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
    slot->in_use = 0;
    slot->job = NULL;
    slot->generation++;
    if (slot->generation == 0) slot->generation = 1;
    pthread_mutex_unlock(&j->mu);
    pthread_mutex_unlock(&crips_async_mu);
    crips_async_unref(j);
    return true;
}
static int64_t crips_async_table_capacity(void) {
    pthread_mutex_lock(&crips_async_mu);
    int64_t used = 0;
    for (size_t i = 0; i < crips_async_slot_count; i++) {
        if (crips_async_slots[i].in_use) used++;
    }
    int64_t cap = used > 0 ? (int64_t)crips_async_slot_cap : 0;
    pthread_mutex_unlock(&crips_async_mu);
    return cap;
}
static int64_t crips_async_table_used(void) {
    pthread_mutex_lock(&crips_async_mu);
    int64_t n = 0;
    for (size_t i = 0; i < crips_async_slot_count; i++) {
        if (crips_async_slots[i].in_use) n++;
    }
    pthread_mutex_unlock(&crips_async_mu);
    return n;
}
