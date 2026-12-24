/* flock: a lock of a whole file for an open file, which its copies share and
 * which is gone with the last of them. Record locks (fcntl.h) do not see it. */
#ifndef _SYS_FILE_H
#define _SYS_FILE_H
#include <_ochre.h>
#include <fcntl.h>
_OCHRE_BEGIN
#define LOCK_SH 1
#define LOCK_EX 2
#define LOCK_NB 4
#define LOCK_UN 8
int flock(int fd, int how);
_OCHRE_END
#endif
