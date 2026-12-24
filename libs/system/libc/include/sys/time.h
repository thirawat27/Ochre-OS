#ifndef _SYS_TIME_H
#define _SYS_TIME_H
#include <_ochre.h>
#include <sys/types.h>
_OCHRE_BEGIN
struct timeval { time_t tv_sec; suseconds_t tv_usec; };
struct timezone { int tz_minuteswest; int tz_dsttime; };
int gettimeofday(struct timeval *restrict tv, void *restrict tz);
int utimes(const char *path, const struct timeval times[2]);
/* One timer for each program, the same as alarm's; at least 1 ms. */
#define ITIMER_REAL 0
struct itimerval { struct timeval it_interval, it_value; };
int setitimer(int which, const struct itimerval *restrict value, struct itimerval *restrict old);
int getitimer(int which, struct itimerval *value);
_OCHRE_END
#endif
