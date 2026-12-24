/* SQLite, unchanged, with the settings for Ochre.
 *
 * There is no mmap, so there is no write-ahead log. There are no record locks:
 * a folder "FILE.lock" beside the database keeps other programs out. */
#define SQLITE_THREADSAFE 0
#define SQLITE_OMIT_LOAD_EXTENSION 1
#define SQLITE_OMIT_DEPRECATED 1
#define SQLITE_DEFAULT_MEMSTATUS 0
#define SQLITE_DQS 0
/* Temporary tables stay in memory. */
#define SQLITE_TEMP_STORE 3
#define SQLITE_ENABLE_FTS5 1
#define SQLITE_ENABLE_RTREE 1
#define SQLITE_ENABLE_MATH_FUNCTIONS 1
#ifdef __ochre__
#include <sys/time.h>
#define SQLITE_OS_UNIX 1
#define SQLITE_OMIT_WAL 1
#define SQLITE_MAX_MMAP_SIZE 0
#define SQLITE_DEFAULT_UNIX_VFS "unix-dotfile"
#define HAVE_LOCALTIME_R 1
#define HAVE_FDATASYNC 1
#define HAVE_USLEEP 1
/* Only freshens the time of the lock, which nothing reads. */
static inline int utimes(const char *path, const struct timeval *times) {
    (void)path, (void)times;
    return 0;
}
/* Only root uses it, to give a journal to the owner of the database. */
static inline int fchown(int fd, uid_t uid, gid_t gid) {
    (void)fd, (void)uid, (void)gid;
    return 0;
}
#endif
#include "sqlite/sqlite3.c"
