/* Threads (POSIX). There is no pthread_cancel, and locks work inside one program only. */
#ifndef _PTHREAD_H
#define _PTHREAD_H
#include <_ochre.h>
#include <limits.h>
#include <sched.h>
#include <signal.h>
#include <time.h>
_OCHRE_BEGIN
typedef struct _OchreThread *pthread_t;
typedef struct { size_t _stack; int _detached; } pthread_attr_t;
typedef struct { unsigned _word; int _kind; unsigned _times; void *_owner; } pthread_mutex_t;
typedef int pthread_mutexattr_t;
typedef struct { unsigned _seq; int _clock; } pthread_cond_t;
typedef int pthread_condattr_t;
typedef unsigned pthread_rwlock_t;
typedef int pthread_rwlockattr_t;
typedef struct { unsigned _word, _round, _waiting, _count; } pthread_barrier_t;
typedef int pthread_barrierattr_t;
typedef unsigned pthread_spinlock_t;
typedef unsigned pthread_once_t;
typedef unsigned pthread_key_t;
#define PTHREAD_MUTEX_NORMAL 0
#define PTHREAD_MUTEX_DEFAULT PTHREAD_MUTEX_NORMAL
#define PTHREAD_MUTEX_RECURSIVE 1
#define PTHREAD_MUTEX_ERRORCHECK 2
#define PTHREAD_MUTEX_INITIALIZER {0, PTHREAD_MUTEX_NORMAL, 0, 0}
#define PTHREAD_COND_INITIALIZER {0, CLOCK_REALTIME}
#define PTHREAD_RWLOCK_INITIALIZER 0
#define PTHREAD_ONCE_INIT 0
#define PTHREAD_CREATE_JOINABLE 0
#define PTHREAD_CREATE_DETACHED 1
#define PTHREAD_PROCESS_PRIVATE 0
#define PTHREAD_PROCESS_SHARED 1
#define PTHREAD_BARRIER_SERIAL_THREAD (-1)
#define PTHREAD_KEYS_MAX 128
#define PTHREAD_DESTRUCTOR_ITERATIONS 4
#define PTHREAD_STACK_MIN 16384

int pthread_create(pthread_t *restrict t, const pthread_attr_t *restrict a, void *(*f)(void *), void *restrict arg);
int pthread_join(pthread_t t, void **result);
int pthread_detach(pthread_t t);
_OCHRE_NORETURN void pthread_exit(void *result);
pthread_t pthread_self(void);
static inline int pthread_equal(pthread_t a, pthread_t b) { return a == b; }
int pthread_attr_init(pthread_attr_t *a);
int pthread_attr_setstacksize(pthread_attr_t *a, size_t n);
static inline int pthread_attr_destroy(pthread_attr_t *a) { (void)a; return 0; }
static inline int pthread_attr_getstacksize(const pthread_attr_t *a, size_t *n) { *n = a->_stack; return 0; }
static inline int pthread_attr_getdetachstate(const pthread_attr_t *a, int *d) { *d = a->_detached; return 0; }
static inline int pthread_attr_setdetachstate(pthread_attr_t *a, int d) { if (d != 0 && d != 1) return 22; a->_detached = d; return 0; }

int pthread_mutex_init(pthread_mutex_t *restrict m, const pthread_mutexattr_t *restrict a);
int pthread_mutex_destroy(pthread_mutex_t *m);
int pthread_mutex_lock(pthread_mutex_t *m);
int pthread_mutex_trylock(pthread_mutex_t *m);
int pthread_mutex_timedlock(pthread_mutex_t *restrict m, const struct timespec *restrict until);
int pthread_mutex_unlock(pthread_mutex_t *m);
static inline int pthread_mutexattr_init(pthread_mutexattr_t *a) { *a = PTHREAD_MUTEX_DEFAULT; return 0; }
static inline int pthread_mutexattr_destroy(pthread_mutexattr_t *a) { (void)a; return 0; }
static inline int pthread_mutexattr_gettype(const pthread_mutexattr_t *a, int *kind) { *kind = *a; return 0; }
static inline int pthread_mutexattr_settype(pthread_mutexattr_t *a, int kind) { if (kind < 0 || kind > 2) return 22; *a = kind; return 0; }

int pthread_cond_init(pthread_cond_t *restrict c, const pthread_condattr_t *restrict a);
static inline int pthread_cond_destroy(pthread_cond_t *c) { (void)c; return 0; }
int pthread_cond_wait(pthread_cond_t *restrict c, pthread_mutex_t *restrict m);
int pthread_cond_timedwait(pthread_cond_t *restrict c, pthread_mutex_t *restrict m, const struct timespec *restrict until);
int pthread_cond_signal(pthread_cond_t *c);
int pthread_cond_broadcast(pthread_cond_t *c);
static inline int pthread_condattr_init(pthread_condattr_t *a) { *a = CLOCK_REALTIME; return 0; }
static inline int pthread_condattr_destroy(pthread_condattr_t *a) { (void)a; return 0; }
static inline int pthread_condattr_getclock(const pthread_condattr_t *a, clockid_t *c) { *c = *a; return 0; }
static inline int pthread_condattr_setclock(pthread_condattr_t *a, clockid_t c) { if (c != CLOCK_REALTIME && c != CLOCK_MONOTONIC) return 22; *a = c; return 0; }

static inline int pthread_rwlock_init(pthread_rwlock_t *restrict l, const pthread_rwlockattr_t *restrict a) { (void)a; *l = 0; return 0; }
static inline int pthread_rwlock_destroy(pthread_rwlock_t *l) { return *l ? 16 : 0; }
int pthread_rwlock_rdlock(pthread_rwlock_t *l);
int pthread_rwlock_tryrdlock(pthread_rwlock_t *l);
int pthread_rwlock_wrlock(pthread_rwlock_t *l);
int pthread_rwlock_trywrlock(pthread_rwlock_t *l);
int pthread_rwlock_unlock(pthread_rwlock_t *l);

/* A spin lock sleeps like any other here. */
static inline int pthread_spin_init(pthread_spinlock_t *l, int shared) { (void)shared; *l = 0; return 0; }
static inline int pthread_spin_destroy(pthread_spinlock_t *l) { (void)l; return 0; }
static inline int pthread_spin_lock(pthread_spinlock_t *l) { return pthread_rwlock_wrlock(l); }
static inline int pthread_spin_trylock(pthread_spinlock_t *l) { return pthread_rwlock_trywrlock(l); }
static inline int pthread_spin_unlock(pthread_spinlock_t *l) { return pthread_rwlock_unlock(l); }

int pthread_barrier_init(pthread_barrier_t *restrict b, const pthread_barrierattr_t *restrict a, unsigned count);
static inline int pthread_barrier_destroy(pthread_barrier_t *b) { (void)b; return 0; }
int pthread_barrier_wait(pthread_barrier_t *b);

int pthread_once(pthread_once_t *once, void (*f)(void));
int pthread_key_create(pthread_key_t *key, void (*destructor)(void *));
int pthread_key_delete(pthread_key_t key);
void *pthread_getspecific(pthread_key_t key);
int pthread_setspecific(pthread_key_t key, const void *value);

struct _ochre_cleanup { void (*f)(void *); void *arg; struct _ochre_cleanup *next; };
void _ochre_cleanup_push(struct _ochre_cleanup *c);
void _ochre_cleanup_pop(struct _ochre_cleanup *c, int run);
#define pthread_cleanup_push(f, arg) { struct _ochre_cleanup _c = {(f), (arg), 0}; _ochre_cleanup_push(&_c);
#define pthread_cleanup_pop(run) _ochre_cleanup_pop(&_c, (run)); }
_OCHRE_END
#endif
