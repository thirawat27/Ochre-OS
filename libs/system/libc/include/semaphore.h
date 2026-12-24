/* Semaphores between the threads of a program (POSIX); there are none with names. */
#ifndef _SEMAPHORE_H
#define _SEMAPHORE_H
#include <_ochre.h>
#include <time.h>
_OCHRE_BEGIN
typedef struct { unsigned _value; } sem_t;
#define SEM_VALUE_MAX 2147483647
int sem_init(sem_t *s, int shared, unsigned value);
static inline int sem_destroy(sem_t *s) { (void)s; return 0; }
int sem_wait(sem_t *s);
int sem_trywait(sem_t *s);
int sem_timedwait(sem_t *restrict s, const struct timespec *restrict until);
int sem_post(sem_t *s);
int sem_getvalue(sem_t *restrict s, int *restrict value);
_OCHRE_END
#endif
