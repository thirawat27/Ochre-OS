#ifndef _SYS_SELECT_H
#define _SYS_SELECT_H
#include <_ochre.h>
#include <sys/time.h>
_OCHRE_BEGIN
#define FD_SETSIZE 256
typedef struct { long _bits[FD_SETSIZE / 64]; } fd_set;
#define FD_ZERO(s) ((void)(*(s) = (fd_set){{0}}))
#define FD_SET(fd, s) ((void)((s)->_bits[(fd) / 64] |= 1L << ((fd) % 64)))
#define FD_CLR(fd, s) ((void)((s)->_bits[(fd) / 64] &= ~(1L << ((fd) % 64))))
#define FD_ISSET(fd, s) ((int)((s)->_bits[(fd) / 64] >> ((fd) % 64) & 1))
int select(int n, fd_set *restrict r, fd_set *restrict w, fd_set *restrict e, struct timeval *restrict limit);
_OCHRE_END
#endif
