/* Threads as in C11 (7.26), on top of pthread.h. */
#ifndef _THREADS_H
#define _THREADS_H
#include <pthread.h>
_OCHRE_BEGIN
#ifndef __cplusplus
#define thread_local _Thread_local
#endif
#define ONCE_FLAG_INIT PTHREAD_ONCE_INIT
#define TSS_DTOR_ITERATIONS PTHREAD_DESTRUCTOR_ITERATIONS
typedef pthread_t thrd_t;
typedef int (*thrd_start_t)(void *);
typedef pthread_mutex_t mtx_t;
typedef pthread_cond_t cnd_t;
typedef pthread_key_t tss_t;
typedef void (*tss_dtor_t)(void *);
typedef pthread_once_t once_flag;
enum { mtx_plain = 0, mtx_recursive = 1, mtx_timed = 2 };
enum { thrd_success, thrd_busy, thrd_error, thrd_nomem, thrd_timedout };
static inline int _thrd(int e) { return e == 0 ? thrd_success : e == 16 ? thrd_busy : e == 110 ? thrd_timedout : e == 12 || e == 11 ? thrd_nomem : thrd_error; }

/* Who joins looks only at the part of the result that an int has. */
static inline int thrd_create(thrd_t *t, thrd_start_t f, void *arg) { return _thrd(pthread_create(t, 0, (void *(*)(void *))(void *)f, arg)); }
static inline int thrd_join(thrd_t t, int *result) { void *r; int e = pthread_join(t, &r); if (e == 0 && result) *result = (int)(long)r; return _thrd(e); }
static inline int thrd_detach(thrd_t t) { return _thrd(pthread_detach(t)); }
_OCHRE_NORETURN static inline void thrd_exit(int result) { pthread_exit((void *)(long)result); }
static inline thrd_t thrd_current(void) { return pthread_self(); }
static inline int thrd_equal(thrd_t a, thrd_t b) { return a == b; }
static inline void thrd_yield(void) { sched_yield(); }
static inline int thrd_sleep(const struct timespec *t, struct timespec *left) { return nanosleep(t, left); }

static inline int mtx_init(mtx_t *m, int kind) { int recursive = kind & mtx_recursive; return _thrd(pthread_mutex_init(m, &recursive)); }
static inline void mtx_destroy(mtx_t *m) { pthread_mutex_destroy(m); }
static inline int mtx_lock(mtx_t *m) { return _thrd(pthread_mutex_lock(m)); }
static inline int mtx_trylock(mtx_t *m) { return _thrd(pthread_mutex_trylock(m)); }
static inline int mtx_timedlock(mtx_t *restrict m, const struct timespec *restrict until) { return _thrd(pthread_mutex_timedlock(m, until)); }
static inline int mtx_unlock(mtx_t *m) { return _thrd(pthread_mutex_unlock(m)); }

static inline int cnd_init(cnd_t *c) { return _thrd(pthread_cond_init(c, 0)); }
static inline void cnd_destroy(cnd_t *c) { pthread_cond_destroy(c); }
static inline int cnd_wait(cnd_t *c, mtx_t *m) { return _thrd(pthread_cond_wait(c, m)); }
static inline int cnd_timedwait(cnd_t *restrict c, mtx_t *restrict m, const struct timespec *restrict until) { return _thrd(pthread_cond_timedwait(c, m, until)); }
static inline int cnd_signal(cnd_t *c) { return _thrd(pthread_cond_signal(c)); }
static inline int cnd_broadcast(cnd_t *c) { return _thrd(pthread_cond_broadcast(c)); }

static inline int tss_create(tss_t *k, tss_dtor_t f) { return _thrd(pthread_key_create(k, f)); }
static inline void tss_delete(tss_t k) { pthread_key_delete(k); }
static inline void *tss_get(tss_t k) { return pthread_getspecific(k); }
static inline int tss_set(tss_t k, void *v) { return _thrd(pthread_setspecific(k, v)); }
static inline void call_once(once_flag *once, void (*f)(void)) { pthread_once(once, f); }
_OCHRE_END
#endif
