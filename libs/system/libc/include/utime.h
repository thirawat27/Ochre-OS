/* File times in whole seconds (POSIX); utimensat of sys/stat.h is the newer call. */
#ifndef _UTIME_H
#define _UTIME_H
#include <_ochre.h>
#include <sys/types.h>
_OCHRE_BEGIN
struct utimbuf { time_t actime, modtime; };
int utime(const char *path, const struct utimbuf *times);
_OCHRE_END
#endif
