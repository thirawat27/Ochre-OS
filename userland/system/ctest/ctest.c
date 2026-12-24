/* Test of Ochre's C library, run by the boot self-test (selftest spawns it
 * and expects exit status 0). Every area has refusals too: bad input must
 * give an error and errno, never a crash or a hang.
 *
 * Children (started by this program itself): "child N" exits with N,
 * "echo" writes a line to stdout, "crash" writes through a null pointer,
 * "abort" calls abort, "assert" fails an assertion. "tty" (run from the
 * Terminal by tests/cases/libc.test) asks for a word on its terminal and
 * reports through syslog what it saw, and "window" shows a window until it is
 * closed. */
/* The refusals below pass bad formats and sizes on purpose. */
#pragma clang diagnostic ignored "-Wformat"
#pragma clang diagnostic ignored "-Wformat-truncation"
#pragma clang diagnostic ignored "-Wnon-power-of-two-alignment"
#include <arpa/inet.h>
#include <assert.h>
#include <complex.h>
#include <ctype.h>
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <fenv.h>
#include <inttypes.h>
#include <langinfo.h>
#include <limits.h>
#include <locale.h>
#include <math.h>
#include <netdb.h>
#include <semaphore.h>
#include <setjmp.h>
#include <signal.h>
#include <spawn.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/file.h>
#include <sys/ioctl.h>
#include <sys/select.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <syslog.h>
#include <sys/time.h>
#include <sys/utsname.h>
#include <sys/wait.h>
#include <termios.h>
#include <threads.h>
#include <time.h>
#include <uchar.h>
#include <unistd.h>
#include <utime.h>
#include <wchar.h>
#include <wctype.h>
#include <libgen.h>
#include <ochre.h>

static int checks, fails;
static const char *self;

#define CHECK(cond)                                                              \
    do {                                                                         \
        checks++;                                                                \
        if (!(cond)) {                                                           \
            fails++;                                                             \
            printf("ctest: FAILED line %d: %s (errno %d)\n", __LINE__, #cond, errno); \
        }                                                                        \
    } while (0)

/* An error with errno e. */
#define REFUSED(expr, bad, e) (errno = 0, (expr) == (bad) && errno == (e))

static int str_is(const char *a, const char *b) { return a && strcmp(a, b) == 0; }

static int fmt_is(const char *want, const char *fmt, ...) {
    char buf[256];
    va_list ap;
    va_start(ap, fmt);
    int n = vsnprintf(buf, sizeof buf, fmt, ap);
    va_end(ap);
    if (strcmp(buf, want) != 0 || n != (int)strlen(want)) {
        printf("ctest: format \"%s\" gave \"%s\" (%d), wanted \"%s\"\n", fmt, buf, n, want);
        return 0;
    }
    return 1;
}

/* A value the compiler cannot see through. */
static double v(double x) {
    volatile double y = x;
    return y;
}

static int near(double a, double b) { return fabs(a - b) <= 1e-15 * fabs(b) + 1e-300; }

static void strings(void) {
    char b[64];
    CHECK(strlen("") == 0 && strlen("abc") == 3);
    CHECK(strcmp("abc", "abd") < 0 && strcmp("b", "a") > 0 && strcmp("x", "x") == 0);
    CHECK(strncmp("abcdef", "abcxyz", 3) == 0);
    CHECK(strcasecmp("HeLLo", "hello") == 0);
    strcpy(b, "foo");
    strcat(b, "bar");
    CHECK(str_is(b, "foobar"));
    CHECK(strchr(b, 'b') == b + 3 && strrchr(b, 'o') == b + 2 && strchr(b, 'z') == NULL);
    CHECK(strchr(b, '\0') == b + 6);
    CHECK(strstr(b, "oba") == b + 2 && strstr(b, "") == b && strstr(b, "xyz") == NULL);
    CHECK(strspn("aabbc", "ab") == 4 && strcspn("hello", "lo") == 2);
    CHECK(strpbrk("hello", "xyl") != NULL && *strpbrk("hello", "xyl") == 'l');
    memset(b, 'x', 10);
    strncpy(b, "ab", 5);
    CHECK(b[0] == 'a' && b[2] == 0 && b[4] == 0 && b[5] == 'x');
    CHECK(strlcpy(b, "truncated text", 5) == 14 && str_is(b, "trun"));
    char t[] = "a,b,,c";
    char *save, *tok = strtok_r(t, ",", &save);
    CHECK(str_is(tok, "a"));
    CHECK(str_is(strtok_r(NULL, ",", &save), "b") && str_is(strtok_r(NULL, ",", &save), "c"));
    CHECK(strtok_r(NULL, ",", &save) == NULL);
    char *d = strdup("copy");
    CHECK(str_is(d, "copy"));
    free(d);
    d = strndup("abcdef", 3);
    CHECK(str_is(d, "abc"));
    free(d);
    CHECK(memcmp("abc", "abd", 2) == 0 && memchr("abc", 'c', 3) != NULL && memchr("abc", 'c', 2) == NULL);
    CHECK(str_is(strerror(ENOENT), "No such file or directory"));
    CHECK(strncmp(strerror(9999), "Unknown error", 13) == 0);
    CHECK(strerror_r(ENOENT, b, 4) == ERANGE && strlen(b) == 3);
    CHECK(isalpha('a') && !isalpha('1') && isdigit('7') && isspace('\t') && !isspace('x'));
    CHECK(toupper('q') == 'Q' && tolower('Q') == 'q' && toupper('1') == '1');
    /* Outside unsigned char and EOF: no class, no crash. */
    CHECK(!isalpha(1000) && !isdigit(-5) && toupper(-1) == -1 && !isalpha(EOF));
    char path[] = "/usr/lib/";
    CHECK(str_is(basename(path), "lib"));
    char path2[] = "/usr/lib/";
    CHECK(str_is(dirname(path2), "/usr"));
    CHECK(str_is(basename(NULL), "."));
}

static void conversions(void) {
    char *end;
    errno = 0;
    CHECK(strtol("  -42xyz", &end, 10) == -42 && *end == 'x' && errno == 0);
    CHECK(strtol("0x1F", NULL, 16) == 31 && strtol("0x1F", NULL, 0) == 31 && strtol("017", NULL, 0) == 15);
    CHECK(strtol("zz", NULL, 36) == 35 * 36 + 35);
    CHECK(strtoul("-1", NULL, 10) == ULONG_MAX);
    /* Overflow: clamped, ERANGE. */
    CHECK(REFUSED(strtol("99999999999999999999", &end, 10), LONG_MAX, ERANGE) && *end == 0);
    CHECK(REFUSED(strtol("-99999999999999999999", NULL, 10), LONG_MIN, ERANGE));
    CHECK(REFUSED(strtoull("999999999999999999999", NULL, 10), ULLONG_MAX, ERANGE));
    /* No number: 0 and end at the start. */
    const char *junk = "  junk";
    CHECK(strtol(junk, &end, 10) == 0 && end == junk);
    CHECK(strtol("0x", &end, 16) == 0 && *end == 'x');
    /* Bad base. */
    CHECK(REFUSED(strtol("10", &end, 1), 0, EINVAL) && REFUSED(strtol("10", NULL, 37), 0, EINVAL));
    CHECK(atoi("123abc") == 123 && atoi("junk") == 0 && atol("-7") == -7);
    CHECK(strtod("1.5e3", &end) == 1500.0 && *end == 0);
    CHECK(strtod("  -0.25", NULL) == -0.25 && strtod(".5", NULL) == 0.5);
    CHECK(strtod("0x1.8p1", NULL) == 3.0 && strtod("0x10", NULL) == 16.0 && strtod("0xAp-2", NULL) == 2.5);
    CHECK(isinf(strtod("inf", NULL)) && isinf(strtod("-Infinity", NULL)) && isnan(strtod("nan", NULL)));
    CHECK(strtod("0.1", NULL) == 0.1 && strtod("2.2250738585072014e-308", NULL) == 2.2250738585072014e-308);
    CHECK(REFUSED(strtod("1e999", NULL), HUGE_VAL, ERANGE));
    CHECK(REFUSED(strtod("1e-999", NULL), 0.0, ERANGE));
    CHECK(strtod("1e", &end) == 1.0 && *end == 'e');
    CHECK(strtod("junk", &end) == 0.0 && *end == 'j');
    CHECK(strtof("3.5", NULL) == 3.5f && REFUSED(strtof("1e40", NULL), HUGE_VALF, ERANGE));
    CHECK(abs(-3) == 3 && labs(-4L) == 4 && div(7, 2).quot == 3 && div(7, 2).rem == 1 && ldiv(-7, 2).rem == -1);
}

static int cmp_int(const void *a, const void *b) { return *(const int *)a - *(const int *)b; }

static void memory(void) {
    char *p = malloc(100);
    CHECK(p != NULL);
    memset(p, 7, 100);
    p = realloc(p, 100000);
    CHECK(p != NULL && p[99] == 7);
    p = realloc(p, 10);
    CHECK(p != NULL && p[9] == 7);
    free(p);
    free(NULL);
    int *z = calloc(1000, sizeof(int));
    int zero = 1;
    for (int i = 0; i < 1000; i++) zero &= z[i] == 0;
    CHECK(z && zero);
    free(z);
    void *a = aligned_alloc(4096, 100);
    CHECK(a && ((uintptr_t)a & 4095) == 0);
    free(a);
    void *m = NULL;
    CHECK(posix_memalign(&m, 64, 10) == 0 && ((uintptr_t)m & 63) == 0);
    free(m);
    /* Refusals: impossible sizes and alignments give NULL and an error.
     * (Called through pointers: the compiler may assume a malloc it can
     * see succeeds when its result is only compared.) */
    void *(*volatile m_alloc)(size_t) = malloc;
    void *(*volatile c_alloc)(size_t, size_t) = calloc;
    CHECK(REFUSED(m_alloc(SIZE_MAX), NULL, ENOMEM) && REFUSED(m_alloc(SIZE_MAX / 2), NULL, ENOMEM));
    CHECK(REFUSED(c_alloc(SIZE_MAX / 2, 4), NULL, ENOMEM));
    CHECK(posix_memalign(&m, 3, 10) == EINVAL && REFUSED(aligned_alloc(3, 8), NULL, EINVAL));
    char *keep = malloc(8);
    strcpy(keep, "kept");
    CHECK(REFUSED(realloc(keep, SIZE_MAX), NULL, ENOMEM) && str_is(keep, "kept"));
    free(keep);
    int v[] = {5, 3, 9, 1, 7, 3, 0, 8};
    qsort(v, 8, sizeof(int), cmp_int);
    int sorted = 1;
    for (int i = 1; i < 8; i++) sorted &= v[i - 1] <= v[i];
    CHECK(sorted);
    int key = 7, missing = 4;
    CHECK(bsearch(&key, v, 8, sizeof(int), cmp_int) != NULL && bsearch(&missing, v, 8, sizeof(int), cmp_int) == NULL);
    qsort(v, 0, sizeof(int), cmp_int);
    srand(1);
    int r1 = rand();
    srand(1);
    CHECK(rand() == r1 && r1 >= 0 && r1 <= RAND_MAX);
}

static void formatting(void) {
    char b[16];
    int n = -1;
    CHECK(fmt_is("42|-42|+42| 42|00042|42   |   42", "%d|%i|%+d|% d|%05d|%-5d|%5d", 42, -42, 42, 42, 42, 42, 42));
    CHECK(fmt_is("ff|FF|0xff|377|0377|4294967295", "%x|%X|%#x|%o|%#o|%u", 255, 255, 255, 255, 255, -1));
    CHECK(fmt_is("-9223372036854775808|18446744073709551615", "%lld|%llu", LLONG_MIN, ULLONG_MAX));
    CHECK(fmt_is("12|-1|255|65535", "%hhd|%hhd|%hhu|%hu", 12, 255, 255, 65535));
    CHECK(fmt_is("00042|  042", "%.5d|%5.3d", 42, 42));
    CHECK(fmt_is("|", "%.0d|", 0));
    CHECK(fmt_is("abc|  abc|abc  |ab", "%s|%5s|%-5s|%.2s", "abc", "abc", "abc", "abc"));
    CHECK(fmt_is("(null)", "%s", (char *)NULL));
    CHECK(fmt_is("x|%|A", "%c|%%|%c", 'x', 65));
    CHECK(fmt_is("3.141593|3.14|3|3.|  3.1", "%f|%.2f|%.0f|%#.0f|%5.1f", M_PI, M_PI, M_PI, M_PI, M_PI));
    CHECK(fmt_is("1.500000e+00|1.5E-10|1e+100", "%e|%.1E|%.0e", 1.5, 1.5e-10, 1e100));
    CHECK(fmt_is("0.0001|1e-05|100000|1e+06|1.5|3.14159", "%g|%g|%g|%g|%g|%g", 1e-4, 1e-5, 1e5, 1e6, 1.5, M_PI));
    CHECK(fmt_is("2.50000|0.000", "%#g|%.3f", 2.5, 0.0004));
    CHECK(fmt_is("0x1p+0|0x1.8p+1|-0x0.0000000000001p-1022|0x0p+0", "%a|%a|%a|%a", 1.0, 3.0, -4.9406564584124654e-324, 0.0));
    CHECK(fmt_is("inf|-inf|nan|INF", "%f|%f|%f|%F", INFINITY, -INFINITY, NAN, INFINITY));
    CHECK(fmt_is("-0.000000|0.1000000000000000055511151231257827", "%f|%.34f", -0.0, 0.1));
    CHECK(fmt_is("1.500000|2.5", "%Lf|%Lg", 1.5L, 2.5L));
    CHECK(fmt_is("   7|7   ", "%*d|%-*d", 4, 7, 4, 7));
    CHECK(fmt_is("0x1234", "%p", (void *)0x1234));
    CHECK(fmt_is("ab%y", "ab%y"));
    CHECK(fmt_is("abc", "abc%n", &n) && n == 3);
    /* Truncation: the length the whole output would have. */
    CHECK(snprintf(b, 4, "hello") == 5 && str_is(b, "hel"));
    CHECK(snprintf(NULL, 0, "%d", 12345) == 5);
    CHECK(REFUSED(snprintf(b, sizeof b, "%99999999d", 1), -1, EOVERFLOW));
    CHECK(REFUSED(snprintf(b, sizeof b, NULL), -1, EINVAL));
    char *s = NULL;
    CHECK(asprintf(&s, "%s-%d", "a", 1) == 3 && str_is(s, "a-1"));
    free(s);
}

static void scanning(void) {
    int a = 0, b = 0, n = 0;
    unsigned u = 0;
    double d = 0;
    long double ld = 0;
    char w[16] = "", set[16] = "";
    float f = 0;
    CHECK(sscanf("12 -7 0x1f", "%d %d %x", &a, &b, &u) == 3 && a == 12 && b == -7 && u == 31);
    CHECK(sscanf("3.25e1 2.5 1.5", "%lf %f %Lf", &d, &f, &ld) == 3 && d == 32.5 && f == 2.5f && ld == 1.5L);
    CHECK(sscanf("hello world", "%15s %n", w, &n) == 1 && str_is(w, "hello") && n == 6);
    CHECK(sscanf("abc123", "%[a-z]%d", set, &a) == 2 && str_is(set, "abc") && a == 123);
    CHECK(sscanf("key=value", "%[^=]=%s", set, w) == 2 && str_is(set, "key") && str_is(w, "value"));
    CHECK(sscanf("12345", "%3d%d", &a, &b) == 2 && a == 123 && b == 45);
    CHECK(sscanf("x:5", "x:%d", &a) == 1 && a == 5);
    CHECK(sscanf("10 20", "%*d %d", &a) == 1 && a == 20);
    CHECK(sscanf("0x10 010 10", "%i %i %i", &a, &b, &n) == 3 && a == 16 && b == 8 && n == 10);
    CHECK(sscanf("ab", "%c%c", &w[0], &w[1]) == 2 && w[0] == 'a' && w[1] == 'b');
    /* Failures: no match gives the count so far, no input gives EOF. */
    CHECK(sscanf("abc", "%d", &a) == 0);
    CHECK(sscanf("5 abc", "%d %d", &a, &b) == 1);
    CHECK(sscanf("", "%d", &a) == EOF && sscanf("   ", "%d", &a) == EOF);
    CHECK(sscanf("y:5", "x:%d", &a) == 0);
    CHECK(sscanf("12", "%d%", &a) == 1);
    CHECK(REFUSED(sscanf(NULL, "%d", &a), EOF, EINVAL));
}

static void files(void) {
    const char *p = "/tmp/ctest.txt";
    FILE *f = fopen(p, "w");
    CHECK(f != NULL);
    CHECK(fprintf(f, "line one\nline %d\n", 2) == 16 && fputs("third", f) >= 0 && fputc('\n', f) == '\n');
    CHECK(fclose(f) == 0);
    f = fopen(p, "r");
    char buf[64];
    CHECK(f && fgets(buf, sizeof buf, f) && str_is(buf, "line one\n"));
    CHECK(fgetc(f) == 'l' && ungetc('L', f) == 'L' && fgetc(f) == 'L');
    CHECK(fgets(buf, 5, f) && str_is(buf, "ine "));
    long pos = ftell(f);
    CHECK(pos == 14);
    char *line = NULL;
    size_t cap = 0;
    CHECK(getline(&line, &cap, f) == 2 && str_is(line, "2\n"));
    CHECK(getline(&line, &cap, f) == 6 && str_is(line, "third\n"));
    CHECK(getline(&line, &cap, f) == -1 && feof(f));
    free(line);
    CHECK(fseek(f, 5, SEEK_SET) == 0 && fread(buf, 1, 3, f) == 3 && memcmp(buf, "one", 3) == 0);
    CHECK(fseek(f, -6, SEEK_END) == 0 && fgets(buf, sizeof buf, f) && str_is(buf, "third\n"));
    rewind(f);
    CHECK(fread(buf, 1, 1000, f) == 22 && feof(f) && !ferror(f));
    /* Writing to a stream opened for reading fails and marks the error. */
    CHECK(fputc('x', f) == EOF && ferror(f));
    clearerr(f);
    CHECK(!ferror(f) && !feof(f));
    CHECK(fclose(f) == 0);
    f = fopen(p, "a+");
    CHECK(f && fputs("more\n", f) >= 0 && fseek(f, 0, SEEK_SET) == 0 && fgets(buf, sizeof buf, f) && str_is(buf, "line one\n"));
    fclose(f);
    struct stat st;
    CHECK(stat(p, &st) == 0 && S_ISREG(st.st_mode) && st.st_size == 27);
    CHECK(REFUSED(fopen(p, "wx"), NULL, EEXIST));
    CHECK(rename(p, "/tmp/ctest2.txt") == 0 && REFUSED(fopen(p, "r"), NULL, ENOENT));
    CHECK(remove("/tmp/ctest2.txt") == 0 && REFUSED(remove("/tmp/ctest2.txt"), -1, ENOENT));
    /* Bad modes and names. */
    CHECK(REFUSED(fopen(p, "z"), NULL, EINVAL) && REFUSED(fopen(p, ""), NULL, EINVAL) && REFUSED(fopen(p, "rw+q"), NULL, EINVAL));
    CHECK(REFUSED(fopen("", "r"), NULL, ENOENT) && REFUSED(fopen("/no/such/dir/x", "w"), NULL, ENOENT));
    CHECK(REFUSED(fopen("/tmp/ctest-missing", "r"), NULL, ENOENT));
    CHECK(REFUSED(fclose(NULL), EOF, EBADF) && REFUSED(fgetc(NULL), EOF, EBADF) && REFUSED(fflush((FILE *)buf), EOF, EBADF));
    FILE *t = tmpfile();
    CHECK(t && fputs("temp", t) >= 0 && fseek(t, 0, SEEK_SET) == 0 && fgets(buf, sizeof buf, t) && str_is(buf, "temp"));
    fclose(t);
    CHECK(fflush(NULL) == 0);
}

static void posix_files(void) {
    const char *p = "/tmp/ctest.bin";
    char buf[32];
    int fd = open(p, O_WRONLY | O_CREAT | O_TRUNC, 0640);
    CHECK(fd >= 0 && write(fd, "0123456789", 10) == 10);
    CHECK(lseek(fd, 0, SEEK_CUR) == 10 && close(fd) == 0);
    CHECK(REFUSED(open(p, O_WRONLY | O_CREAT | O_EXCL, 0600), -1, EEXIST));
    fd = open(p, O_RDWR);
    CHECK(fd >= 0 && pread(fd, buf, 3, 4) == 3 && memcmp(buf, "456", 3) == 0 && lseek(fd, 0, SEEK_CUR) == 0);
    CHECK(read(fd, buf, sizeof buf) == 10 && read(fd, buf, sizeof buf) == 0);
    CHECK(ftruncate(fd, 4) == 0);
    struct stat st;
    CHECK(fstat(fd, &st) == 0 && st.st_size == 4 && S_ISREG(st.st_mode));
    int fd2 = dup(fd);
    CHECK(fd2 >= 0 && fd2 != fd && lseek(fd2, 0, SEEK_END) == 4 && close(fd2) == 0);
    CHECK((fcntl(fd, F_GETFL) & O_ACCMODE) == O_RDWR);
    CHECK(close(fd) == 0);
    /* Descriptors that are not open, bad arguments. */
    CHECK(REFUSED(read(fd, buf, 1), -1, EBADF) && REFUSED(write(-1, "x", 1), -1, EBADF) && REFUSED(close(-1), -1, EBADF));
    CHECK(REFUSED(close(9999), -1, EBADF) && REFUSED(lseek(9999, 0, SEEK_SET), -1, EBADF));
    CHECK(REFUSED(open(p, O_RDONLY | 0x40000000), -1, EINVAL) && REFUSED(open(p, 3), -1, EINVAL));
    CHECK(REFUSED(open(NULL, O_RDONLY), -1, EFAULT) && REFUSED(open("", O_RDONLY), -1, ENOENT));
    fd = open(p, O_RDONLY);
    CHECK(REFUSED(lseek(fd, 0, 7), -1, EINVAL) && REFUSED(lseek(fd, -100, SEEK_SET), -1, EINVAL));
    CHECK(REFUSED(lseek(fd, LLONG_MAX, SEEK_END), -1, EINVAL) && REFUSED(lseek(fd, LLONG_MIN, SEEK_CUR), -1, EINVAL));
    CHECK(REFUSED(write(fd, "x", 1), -1, EBADF) && REFUSED(ftruncate(fd, -1), -1, EINVAL));
    CHECK(REFUSED(fcntl(fd, 12345), -1, EINVAL) && REFUSED(dup2(fd, -1), -1, EBADF));
    struct winsize size;
    CHECK(REFUSED(ioctl(fd, TIOCGWINSZ, &size), -1, ENOTTY) && REFUSED(ioctl(fd, 12345), -1, ENOTTY));
    CHECK(REFUSED(ioctl(-1, TIOCGWINSZ, &size), -1, EBADF) && REFUSED(ioctl(9999, TIOCGWINSZ, &size), -1, EBADF));
    close(fd);
    int pfd[2];
    CHECK(pipe(pfd) == 0 && write(pfd[1], "ping", 4) == 4 && read(pfd[0], buf, 4) == 4 && memcmp(buf, "ping", 4) == 0);
    CHECK(close(pfd[1]) == 0 && read(pfd[0], buf, 4) == 0 && close(pfd[0]) == 0);
    struct stat sp;
    CHECK(pipe(pfd) == 0 && fstat(pfd[0], &sp) == 0 && S_ISFIFO(sp.st_mode));
    close(pfd[0]);
    close(pfd[1]);
    /* Directories. */
    CHECK(mkdir("/tmp/ctestdir", 0755) == 0 && REFUSED(mkdir("/tmp/ctestdir", 0755), -1, EEXIST));
    CHECK(stat("/tmp/ctestdir", &st) == 0 && S_ISDIR(st.st_mode));
    CHECK(REFUSED(rmdir(p), -1, ENOTDIR) && REFUSED(unlink("/tmp/ctestdir"), -1, EISDIR));
    CHECK(symlink(p, "/tmp/ctestdir/link") == 0);
    ssize_t k = readlink("/tmp/ctestdir/link", buf, sizeof buf);
    CHECK(k == (ssize_t)strlen(p) && memcmp(buf, p, k) == 0);
    CHECK(lstat("/tmp/ctestdir/link", &st) == 0 && S_ISLNK(st.st_mode) && stat("/tmp/ctestdir/link", &st) == 0 && S_ISREG(st.st_mode));
    char rp[PATH_MAX];
    CHECK(realpath("/tmp/ctestdir/../ctestdir/link", rp) && str_is(rp, p));
    CHECK(REFUSED(realpath("/tmp/no-such", rp), NULL, ENOENT));
    DIR *d = opendir("/tmp/ctestdir");
    struct dirent *e;
    int seen = 0;
    while (d && (e = readdir(d))) seen += str_is(e->d_name, "link");
    CHECK(d && seen == 1 && closedir(d) == 0);
    CHECK(REFUSED(opendir("/tmp/no-such-dir"), NULL, ENOENT) && REFUSED(opendir(p), NULL, ENOTDIR));
    CHECK(REFUSED(rmdir("/tmp/ctestdir"), -1, ENOTEMPTY));
    CHECK(unlink("/tmp/ctestdir/link") == 0 && rmdir("/tmp/ctestdir") == 0 && unlink(p) == 0);
    /* Working directory. */
    char cwd[PATH_MAX];
    CHECK(chdir("/tmp") == 0 && getcwd(cwd, sizeof cwd) && str_is(cwd, "/tmp"));
    CHECK(REFUSED(getcwd(cwd, 2), NULL, ERANGE) && REFUSED(getcwd(cwd, 0), NULL, EINVAL));
    char *dyn = getcwd(NULL, 0);
    CHECK(str_is(dyn, "/tmp"));
    free(dyn);
    CHECK(REFUSED(chdir("/no/such"), -1, ENOENT) && REFUSED(chdir(""), -1, ENOENT));
    CHECK(access("/tmp", R_OK | W_OK | X_OK) == 0 && REFUSED(access("/no/such", F_OK), -1, ENOENT));
    CHECK(REFUSED(access("/tmp", 99), -1, EINVAL));
    char tmpl[] = "/tmp/ctestXXXXXX";
    int t = mkstemp(tmpl);
    CHECK(t >= 0 && strncmp(tmpl, "/tmp/ctest", 10) == 0 && strcmp(tmpl + 10, "XXXXXX") != 0);
    close(t);
    unlink(tmpl);
    char bad[] = "/tmp/ctestXXXX";
    CHECK(REFUSED(mkstemp(bad), -1, EINVAL));
}

static void times(void) {
    time_t zero = 0;
    struct tm m;
    CHECK(gmtime_r(&zero, &m) && m.tm_year == 70 && m.tm_mon == 0 && m.tm_mday == 1 && m.tm_wday == 4 && m.tm_yday == 0);
    time_t leap = 951782400; /* 2000-02-29 00:00:00 UTC */
    CHECK(gmtime_r(&leap, &m) && m.tm_year == 100 && m.tm_mon == 1 && m.tm_mday == 29 && m.tm_wday == 2);
    time_t before = -86400;
    CHECK(gmtime_r(&before, &m) && m.tm_year == 69 && m.tm_mon == 11 && m.tm_mday == 31);
    struct tm in = {0};
    in.tm_year = 124;
    in.tm_mon = 13; /* February of the next year */
    in.tm_mday = 1;
    CHECK(timegm(&in) == 1738368000 && in.tm_year == 125 && in.tm_mon == 1);
    char b[64];
    CHECK(gmtime_r(&leap, &m) && strftime(b, sizeof b, "%Y-%m-%d %H:%M:%S %a %b %j %%", &m) > 0);
    CHECK(str_is(b, "2000-02-29 00:00:00 Tue Feb 060 %"));
    CHECK(strftime(b, sizeof b, "%F %T %G-W%V-%u", &m) && str_is(b, "2000-02-29 00:00:00 2000-W09-2"));
    CHECK(strftime(b, 5, "%Y-%m-%d", &m) == 0);
    CHECK(str_is(asctime(&m), "Tue Feb 29 00:00:00 2000\n"));
    time_t now = time(NULL);
    CHECK(now > 1600000000);
    struct tm lt;
    CHECK(localtime_r(&now, &lt) && mktime(&lt) == now);
    struct timespec a, c;
    CHECK(clock_gettime(CLOCK_MONOTONIC, &a) == 0);
    struct timespec nap = {0, 20 * 1000 * 1000};
    CHECK(nanosleep(&nap, NULL) == 0);
    CHECK(clock_gettime(CLOCK_MONOTONIC, &c) == 0 && (c.tv_sec - a.tv_sec) * 1000000000L + (c.tv_nsec - a.tv_nsec) >= 19000000L);
    struct timespec bad = {0, 1000000000L}, neg = {-1, 0};
    CHECK(REFUSED(nanosleep(&bad, NULL), -1, EINVAL) && REFUSED(nanosleep(&neg, NULL), -1, EINVAL));
    CHECK(REFUSED(clock_gettime(99, &a), -1, EINVAL));
    struct timeval tv;
    CHECK(gettimeofday(&tv, NULL) == 0 && tv.tv_sec >= now - 5);
    CHECK(clock() >= 0 && difftime(10, 4) == 6.0);
}

static void mathematics(void) {
    CHECK(sqrt(2.0) == M_SQRT2 && near(exp(1.0), M_E) && near(log(M_E), 1.0) && near(pow(2.0, 0.5), M_SQRT2));
    CHECK(near(sin(M_PI / 6), 0.5) && near(cos(M_PI / 3), 0.5) && near(tan(M_PI / 4), 1.0));
    CHECK(near(atan2(1.0, 1.0), M_PI_4) && near(asin(1.0), M_PI_2) && acos(1.0) == 0.0);
    CHECK(log10(1000.0) == 3.0 && log2(8.0) == 3.0 && pow(2.0, 10.0) == 1024.0 && cbrt(27.0) == 3.0);
    CHECK(floor(-2.5) == -3.0 && ceil(-2.5) == -2.0 && round(2.5) == 3.0 && trunc(-2.7) == -2.0 && rint(2.5) == 2.0);
    CHECK(fmod(7.5, 2.0) == 1.5 && fabs(-3.0) == 3.0 && hypot(3.0, 4.0) == 5.0);
    int e;
    CHECK(frexp(8.0, &e) == 0.5 && e == 4 && ldexp(0.5, 4) == 8.0);
    double ip;
    CHECK(modf(3.25, &ip) == 0.25 && ip == 3.0);
    CHECK(near(tgamma(5.0), 24.0) && near(lgamma(10.0), log(362880.0)) && near(erf(0.0) + erfc(0.0), 1.0));
    CHECK(near(sinh(1.0), (M_E - 1 / M_E) / 2) && near(tanh(0.5), (exp(1.0) - 1) / (exp(1.0) + 1)));
    CHECK(sqrtf(4.0f) == 2.0f && powf(2.0f, 3.0f) == 8.0f && fabsf(-1.5f) == 1.5f);
    CHECK(fpclassify(0.0) == FP_ZERO && fpclassify(1.0) == FP_NORMAL && isnan(NAN) && isinf(INFINITY) && signbit(-0.0));
    /* Domain errors give NaN and EDOM; poles and overflow give HUGE_VAL and
     * ERANGE. The arguments are read at run time (v): the compiler folds
     * calls with constant arguments, errno and all. */
    errno = 0;
    CHECK(isnan(sqrt(v(-1.0))) && errno == EDOM);
    errno = 0;
    CHECK(isnan(log(v(-1.0))) && errno == EDOM);
    errno = 0;
    CHECK(isnan(acos(v(2.0))) && errno == EDOM);
    errno = 0;
    CHECK(isnan(fmod(v(1.0), v(0.0))) && errno == EDOM);
    errno = 0;
    CHECK(isnan(pow(v(-2.0), v(0.5))) && errno == EDOM);
    errno = 0;
    CHECK(isnan(sin(v(INFINITY))) && errno == EDOM);
    CHECK(REFUSED(log(v(0.0)), -HUGE_VAL, ERANGE) && REFUSED(exp(v(1000.0)), HUGE_VAL, ERANGE));
    CHECK(REFUSED(pow(v(0.0), v(-1.0)), HUGE_VAL, ERANGE) && REFUSED(pow(v(10.0), v(400.0)), HUGE_VAL, ERANGE));
    CHECK(REFUSED(exp(v(-1000.0)), 0.0, ERANGE) && REFUSED(expf((float)v(100.0)), HUGE_VALF, ERANGE));
    CHECK(REFUSED(atanh(v(1.0)), HUGE_VAL, ERANGE) && REFUSED(tgamma(v(0.0)), HUGE_VAL, ERANGE));
    errno = 0;
    CHECK(isnan(tgamma(v(-2.0))) && errno == EDOM);
    /* No error for NaN in, NaN out. */
    errno = 0;
    CHECK(isnan(sqrt(v(NAN))) && errno == 0);
    long double x = 2.0L;
    CHECK(sqrtl(x * x) == 2.0L);
}

static jmp_buf jb;
static int depth;
static void jump_from_deep(int n) {
    if (n == 0) longjmp(jb, 42);
    depth++;
    jump_from_deep(n - 1);
}

static volatile sig_atomic_t got;
static void on_usr1(int s) { got = s; }

static void control(void) {
    volatile int count = 0;
    int r = setjmp(jb);
    if (r == 0) {
        count++;
        jump_from_deep(10);
    }
    CHECK(r == 42 && count == 1 && depth == 10);
    r = setjmp(jb);
    if (r == 0) longjmp(jb, 0);
    CHECK(r == 1);
    sigjmp_buf sj;
    sigset_t mask, old;
    sigemptyset(&mask);
    sigaddset(&mask, SIGUSR2);
    if (sigsetjmp(sj, 1) == 0) {
        sigprocmask(SIG_BLOCK, &mask, &old);
        siglongjmp(sj, 1);
    }
    sigset_t now;
    CHECK(sigprocmask(SIG_BLOCK, NULL, &now) == 0 && !sigismember(&now, SIGUSR2));
    /* Signals. */
    CHECK(signal(SIGUSR1, on_usr1) != SIG_ERR && raise(SIGUSR1) == 0 && got == SIGUSR1);
    got = 0;
    sigemptyset(&mask);
    sigaddset(&mask, SIGUSR1);
    CHECK(sigprocmask(SIG_BLOCK, &mask, &old) == 0 && raise(SIGUSR1) == 0 && got == 0);
    CHECK(sigprocmask(SIG_SETMASK, &old, NULL) == 0 && got == SIGUSR1);
    struct sigaction sa = {0}, prev;
    sa.sa_handler = SIG_IGN;
    CHECK(sigaction(SIGUSR1, &sa, &prev) == 0 && prev.sa_handler == on_usr1 && raise(SIGUSR1) == 0);
    signal(SIGUSR1, SIG_DFL);
    CHECK(signal(0, on_usr1) == SIG_ERR && errno == EINVAL && signal(99, on_usr1) == SIG_ERR);
    CHECK(REFUSED((long)signal(SIGKILL, on_usr1), (long)SIG_ERR, EINVAL));
    CHECK(REFUSED(sigaddset(&mask, 0), -1, EINVAL) && REFUSED(sigprocmask(9, &mask, NULL), -1, EINVAL));
    CHECK(REFUSED(kill(999999, SIGTERM), -1, ESRCH) && REFUSED(kill(getpid(), 77), -1, EINVAL) && kill(getpid(), 0) == 0);
}

static void environment(void) {
    CHECK(str_is(getenv("HOME"), "/home") && getenv("NO_SUCH_VAR") == NULL);
    CHECK(setenv("CTEST", "one", 1) == 0 && str_is(getenv("CTEST"), "one"));
    CHECK(setenv("CTEST", "two", 0) == 0 && str_is(getenv("CTEST"), "one"));
    CHECK(unsetenv("CTEST") == 0 && getenv("CTEST") == NULL);
    char pe[] = "CTEST2=x";
    CHECK(putenv(pe) == 0 && str_is(getenv("CTEST2"), "x"));
    int found = 0;
    for (char **e = environ; *e; e++) found |= strncmp(*e, "CTEST2=", 7) == 0;
    CHECK(found);
    CHECK(REFUSED(setenv("A=B", "x", 1), -1, EINVAL) && REFUSED(setenv("", "x", 1), -1, EINVAL) && REFUSED(unsetenv(NULL), -1, EINVAL));
    CHECK(str_is(setlocale(LC_ALL, NULL), "C") && setlocale(LC_ALL, "th_TH") == NULL && setlocale(99, "C") == NULL);
    CHECK(setenv("LANG", "C", 1) == 0 && str_is(setlocale(LC_ALL, ""), "C") && setenv("LC_TIME", "th_TH", 1) == 0 && !setlocale(LC_ALL, ""));
    CHECK(unsetenv("LANG") == 0 && unsetenv("LC_TIME") == 0 && str_is(setlocale(LC_ALL, ""), "C.UTF-8"));
    CHECK(str_is(setlocale(LC_NUMERIC, "POSIX"), "C") && str_is(setlocale(LC_CTYPE, NULL), "C.UTF-8"));
    char mixed[100];
    CHECK(strlcpy(mixed, setlocale(LC_ALL, NULL), sizeof mixed) < sizeof mixed && str_is(setlocale(LC_ALL, "C"), "C"));
    CHECK(setlocale(LC_ALL, mixed) && str_is(setlocale(LC_NUMERIC, NULL), "C") && str_is(setlocale(LC_TIME, NULL), "C.UTF-8"));
    CHECK(setlocale(LC_ALL, "C") && str_is(localeconv()->decimal_point, "."));
    CHECK(str_is(nl_langinfo(CODESET), "UTF-8") && str_is(nl_langinfo(DAY_1), "Sunday") && str_is(nl_langinfo(ABMON_12), "Dec") && str_is(nl_langinfo(-1), ""));
    char *argv[] = {"prog", "-a", "-b", "val", "-cxyz", "-q", "rest", NULL};
    int argc = 7, c, seen_a = 0;
    const char *b = NULL, *cx = NULL;
    int unknown = 0;
    opterr = 0;
    optind = 1;
    while ((c = getopt(argc, argv, "ab:c:")) != -1) {
        if (c == 'a') seen_a = 1;
        else if (c == 'b') b = optarg;
        else if (c == 'c') cx = optarg;
        else if (c == '?') unknown = optopt;
    }
    CHECK(seen_a && str_is(b, "val") && str_is(cx, "xyz") && unknown == 'q' && optind == 6 && str_is(argv[optind], "rest"));
    char *argv2[] = {"prog", "-b", NULL};
    optind = 1;
    CHECK(getopt(2, argv2, ":b:") == ':' && optopt == 'b');
    struct utsname u;
    CHECK(uname(&u) == 0 && str_is(u.sysname, "Ochre"));
    CHECK(sysconf(_SC_PAGESIZE) == 4096 && sysconf(_SC_NPROCESSORS_ONLN) >= 1 && REFUSED(sysconf(-5), -1, EINVAL));
    CHECK(getuid() == geteuid() && getpid() > 0 && getppid() > 0);
}

/* ---- threads ---- */

static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t changed = PTHREAD_COND_INITIALIZER;
static long total;
static int stage;
static thread_local int own = 5;
static thread_local char own_zero[100];
static pthread_key_t key;
static int destroyed, cleaned, initialized;

static void *adds(void *arg) {
    for (int i = 0; i < 20000; i++) {
        pthread_mutex_lock(&lock);
        total++;
        pthread_mutex_unlock(&lock);
    }
    return arg;
}

static void destroy(void *p) { destroyed += *(int *)p; }
static void cleanup(void *p) { cleaned += *(int *)p; }
static void initialize(void) { initialized++; }

static void *has_own(void *arg) {
    static int seven = 7;
    int ok = own == 5 && own_zero[99] == 0 && errno == 0 && pthread_getspecific(key) == NULL;
    own = 6;
    own_zero[99] = 1;
    errno = ERANGE;
    pthread_setspecific(key, &seven);
    pthread_mutex_lock(&lock);
    stage = 1;
    pthread_cond_signal(&changed);
    while (stage != 2) pthread_cond_wait(&changed, &lock);
    pthread_mutex_unlock(&lock);
    ok = ok && own == 6 && errno == ERANGE;
    pthread_cleanup_push(cleanup, &seven);
    if (ok) pthread_exit(arg);
    pthread_cleanup_pop(0);
    return NULL;
}

static sem_t sem;
static pthread_barrier_t barrier;
static pthread_rwlock_t rw = PTHREAD_RWLOCK_INITIALIZER;
static pthread_once_t once = PTHREAD_ONCE_INIT;

static void *meets(void *file) {
    pthread_once(&once, initialize);
    long serial = pthread_barrier_wait(&barrier) == PTHREAD_BARRIER_SERIAL_THREAD;
    pthread_rwlock_rdlock(&rw);
    pthread_rwlock_unlock(&rw);
    for (int i = 0; i < 200; i++) fprintf(file, "%s %d %s\n", "a line of", 12345, "one thread");
    sem_post(&sem);
    return (void *)serial;
}

static int half(void *arg) { return *(int *)arg / 2; }

static struct timespec in_ms(clockid_t clock, long ms) {
    struct timespec t;
    clock_gettime(clock, &t);
    t.tv_nsec += ms * 1000000;
    t.tv_sec += t.tv_nsec / 1000000000;
    t.tv_nsec %= 1000000000;
    return t;
}

static void threads(void) {
    pthread_t t[4];
    void *r;
    int before = errno = 77;
    for (long i = 0; i < 4; i++) CHECK(pthread_create(&t[i], NULL, adds, (void *)i) == 0);
    for (long i = 0; i < 4; i++) CHECK(pthread_join(t[i], &r) == 0 && r == (void *)i);
    CHECK(total == 80000 && errno == before);
    CHECK(pthread_join(t[0], NULL) == ESRCH && pthread_detach(t[0]) == ESRCH && pthread_join(pthread_self(), NULL) == EDEADLK);
    CHECK(pthread_create(&t[0], NULL, NULL, NULL) == EINVAL);

    /* What each thread has for itself. */
    CHECK(pthread_key_create(&key, destroy) == 0 && pthread_setspecific(key, &total) == 0);
    CHECK(pthread_create(&t[0], NULL, has_own, &own) == 0);
    pthread_mutex_lock(&lock);
    while (stage != 1) pthread_cond_wait(&changed, &lock);
    CHECK(own == 5 && own_zero[99] == 0 && errno == before && pthread_getspecific(key) == &total);
    stage = 2;
    pthread_cond_broadcast(&changed);
    pthread_mutex_unlock(&lock);
    CHECK(pthread_join(t[0], &r) == 0 && r == &own && destroyed == 7 && cleaned == 7);
    CHECK(pthread_key_delete(key) == 0 && pthread_setspecific(key, NULL) == EINVAL && pthread_key_delete(9999) == EINVAL);

    /* Whole lines from several threads, a barrier, a lock for readers, once. */
    FILE *f = tmpfile();
    CHECK(f && sem_init(&sem, 0, 0) == 0 && REFUSED(sem_trywait(&sem), -1, EAGAIN) && pthread_barrier_init(&barrier, NULL, 4) == 0);
    CHECK(pthread_rwlock_wrlock(&rw) == 0 && pthread_rwlock_tryrdlock(&rw) == EBUSY);
    for (int i = 0; i < 4; i++) CHECK(pthread_create(&t[i], NULL, meets, f) == 0);
    CHECK(pthread_rwlock_unlock(&rw) == 0);
    for (int i = 0; i < 4; i++) CHECK(sem_wait(&sem) == 0);
    long serial = 0;
    for (int i = 0; i < 4; i++) serial += pthread_join(t[i], &r) == 0 ? (long)r : 100;
    CHECK(serial == 1 && initialized == 1);
    /* Only now: while the threads ran, one of them could have had the lock. */
    CHECK(pthread_rwlock_unlock(&rw) == EPERM);
    char line[64];
    int lines = 0, whole = 0;
    rewind(f);
    while (fgets(line, sizeof line, f)) lines++, whole += str_is(line, "a line of 12345 one thread\n");
    CHECK(lines == 800 && whole == 800 && fclose(f) == 0);

    /* Waits that run out, kinds of locks. */
    struct timespec at = in_ms(CLOCK_REALTIME, 30), past = {0, 0}, wrong = {0, 2000000000};
    CHECK(REFUSED(sem_timedwait(&sem, &at), -1, ETIMEDOUT) && REFUSED(sem_timedwait(&sem, &wrong), -1, EINVAL));
    pthread_mutex_lock(&lock);
    CHECK(pthread_cond_timedwait(&changed, &lock, &past) == ETIMEDOUT && pthread_mutex_trylock(&lock) == EBUSY);
    at = in_ms(CLOCK_REALTIME, 30);
    CHECK(pthread_mutex_timedlock(&lock, &at) == ETIMEDOUT && pthread_mutex_unlock(&lock) == 0);
    pthread_condattr_t ca;
    pthread_cond_t mono;
    pthread_condattr_init(&ca);
    CHECK(pthread_condattr_setclock(&ca, CLOCK_MONOTONIC) == 0 && pthread_cond_init(&mono, &ca) == 0);
    at = in_ms(CLOCK_MONOTONIC, 30);
    pthread_mutex_lock(&lock);
    CHECK(pthread_cond_timedwait(&mono, &lock, &at) == ETIMEDOUT && pthread_mutex_unlock(&lock) == 0);
    pthread_mutexattr_t ma;
    pthread_mutex_t m;
    pthread_mutexattr_init(&ma);
    CHECK(pthread_mutexattr_settype(&ma, PTHREAD_MUTEX_RECURSIVE) == 0 && pthread_mutex_init(&m, &ma) == 0);
    CHECK(pthread_mutex_lock(&m) == 0 && pthread_mutex_lock(&m) == 0 && pthread_mutex_destroy(&m) == EBUSY);
    CHECK(pthread_mutex_unlock(&m) == 0 && pthread_mutex_unlock(&m) == 0 && pthread_mutex_unlock(&m) == EPERM);
    CHECK(pthread_mutexattr_settype(&ma, PTHREAD_MUTEX_ERRORCHECK) == 0 && pthread_mutex_init(&m, &ma) == 0);
    CHECK(pthread_mutex_lock(&m) == 0 && pthread_mutex_lock(&m) == EDEADLK && pthread_mutex_unlock(&m) == 0);

    /* Many short threads: nothing is lost with them. The names of C11; one nobody waits for. */
    int ok = 0, forty = 40, got;
    thrd_t c;
    for (int i = 0; i < 300; i++) ok += thrd_create(&c, half, &forty) == thrd_success && thrd_join(c, &got) == thrd_success && got == 20;
    CHECK(ok == 300);
    pthread_attr_t a;
    FILE *quiet = tmpfile();
    pthread_attr_init(&a);
    CHECK(pthread_attr_setstacksize(&a, 100) == EINVAL && pthread_attr_setstacksize(&a, 4 << 20) == 0);
    CHECK(pthread_attr_setdetachstate(&a, PTHREAD_CREATE_DETACHED) == 0 && pthread_barrier_init(&barrier, NULL, 1) == 0);
    CHECK(pthread_create(&t[0], &a, meets, quiet) == 0 && sem_wait(&sem) == 0);
}

/* ---- sockets, on this machine ---- */

static struct sockaddr_in here(int port) {
    struct sockaddr_in a = {.sin_family = AF_INET, .sin_port = htons(port), .sin_addr = {htonl(INADDR_LOOPBACK)}};
    return a;
}

static void *echoes(void *arg) {
    struct sockaddr_in from;
    socklen_t len = sizeof from;
    int fd = accept(*(int *)arg, (struct sockaddr *)&from, &len);
    char b[100];
    ssize_t n;
    while (fd >= 0 && (n = read(fd, b, sizeof b)) > 0) write(fd, b, n);
    if (fd >= 0) close(fd);
    return (void *)(long)(len == sizeof from && from.sin_family == AF_INET);
}

static void sockets(void) {
    unsigned char ip[16];
    char text[INET6_ADDRSTRLEN];
    CHECK(inet_pton(AF_INET, "192.168.1.20", ip) == 1 && ip[0] == 192 && ip[3] == 20 && inet_pton(AF_INET, "1.2.3", ip) == 0);
    CHECK(inet_pton(AF_INET6, "fe80::1", ip) == 1 && str_is(inet_ntop(AF_INET6, ip, text, sizeof text), "fe80::1"));
    CHECK(REFUSED((long)inet_ntop(AF_INET6, ip, text, 4), 0, ENOSPC) && REFUSED(inet_pton(99, "x", ip), -1, EAFNOSUPPORT));
    CHECK(inet_addr("no") == INADDR_NONE && ntohs(htons(0x1234)) == 0x1234 && str_is(inet_ntoa(here(0).sin_addr), "127.0.0.1"));
    struct addrinfo hints = {.ai_flags = AI_NUMERICHOST, .ai_socktype = SOCK_STREAM}, *list = NULL;
    CHECK(getaddrinfo("10.0.0.1", "https", &hints, &list) == 0 && list && !list->ai_next && list->ai_protocol == IPPROTO_TCP);
    CHECK(list && ((struct sockaddr_in *)list->ai_addr)->sin_port == htons(443));
    CHECK(list && getnameinfo(list->ai_addr, list->ai_addrlen, text, sizeof text, NULL, 0, NI_NUMERICHOST) == 0 && str_is(text, "10.0.0.1"));
    freeaddrinfo(list);
    CHECK(getaddrinfo("not-a-number", "80", &hints, &list) == EAI_NONAME && getaddrinfo("::1", "no such", NULL, &list) == EAI_SERVICE);
    CHECK(getaddrinfo(NULL, NULL, NULL, &list) == EAI_NONAME && strlen(gai_strerror(EAI_SERVICE)) > 0);

    CHECK(REFUSED(socket(99, SOCK_STREAM, 0), -1, EAFNOSUPPORT) && REFUSED(socket(AF_INET, SOCK_DGRAM, IPPROTO_TCP), -1, EPROTONOSUPPORT));
    CHECK(REFUSED(listen(0, 1), -1, ENOTSOCK) && REFUSED(recv(-1, text, 1, 0), -1, EBADF));
    int two[2];
    CHECK(socketpair(AF_UNIX, SOCK_STREAM, 0, two) == 0 && send(two[0], "hi", 2, 0) == 2 && recv(two[1], text, 9, 0) == 2);
    close(two[0]);
    CHECK(read(two[1], text, 9) == 0 && close(two[1]) == 0);

    /* select: a pipe with nothing in it, and with something. */
    fd_set r;
    struct timeval none = {0, 20000};
    CHECK(pipe(two) == 0);
    FD_ZERO(&r);
    FD_SET(two[0], &r);
    CHECK(select(two[0] + 1, &r, NULL, NULL, &none) == 0 && !FD_ISSET(two[0], &r));
    write(two[1], "x", 1);
    FD_SET(two[0], &r);
    CHECK(select(two[0] + 1, &r, NULL, NULL, NULL) == 1 && FD_ISSET(two[0], &r));
    close(two[0]);
    close(two[1]);
    FD_SET(two[0], &r);
    CHECK(REFUSED(select(two[0] + 1, &r, NULL, NULL, &none), -1, EBADF) && REFUSED(select(9999, &r, NULL, NULL, &none), -1, EINVAL));

    int s = socket(AF_INET, SOCK_STREAM, 0), yes = 1;
    struct sockaddr_in a = here(0);
    socklen_t len = sizeof a;
    if (s < 0) { /* a machine without a network card has no network at all */
        CHECK(errno == ENETDOWN);
        printf("ctest: sockets: no network\n");
        return;
    }
    CHECK(setsockopt(s, SOL_SOCKET, SO_REUSEADDR, &yes, sizeof yes) == 0);
    CHECK(REFUSED(setsockopt(s, SOL_SOCKET, SO_LINGER, &yes, sizeof yes), -1, ENOPROTOOPT) && REFUSED(accept(s, NULL, NULL), -1, EINVAL));
    CHECK(REFUSED(bind(s, (struct sockaddr *)&a, 3), -1, EINVAL) && REFUSED(getpeername(s, (struct sockaddr *)&a, &len), -1, ENOTCONN));
    CHECK(bind(s, (struct sockaddr *)&a, sizeof a) == 0 && listen(s, 5) == 0 && getsockname(s, (struct sockaddr *)&a, &len) == 0);
    int port = ntohs(a.sin_port);
    CHECK(port != 0 && fcntl(s, F_SETFL, O_RDWR | O_NONBLOCK) == 0 && REFUSED(accept(s, NULL, NULL), -1, EAGAIN));
    CHECK(fcntl(s, F_GETFL) & O_NONBLOCK && fcntl(s, F_SETFL, O_RDWR) == 0);
    pthread_t t;
    void *ok = NULL;
    CHECK(pthread_create(&t, NULL, echoes, &s) == 0);
    int c = socket(AF_INET, SOCK_STREAM, 0);
    a = here(port);
    CHECK(connect(c, (struct sockaddr *)&a, sizeof a) == 0 && send(c, "hello, socket", 13, MSG_NOSIGNAL) == 13);
    char b[32] = "";
    CHECK(recv(c, b, 13, MSG_WAITALL) == 13 && str_is(b, "hello, socket") && REFUSED(recv(c, b, 1, MSG_DONTWAIT), -1, EAGAIN));
    len = sizeof a;
    CHECK(getpeername(c, (struct sockaddr *)&a, &len) == 0 && ntohs(a.sin_port) == port);
    struct timeval soon = {0, 50000};
    CHECK(setsockopt(c, SOL_SOCKET, SO_RCVTIMEO, &soon, sizeof soon) == 0 && REFUSED(recv(c, b, 1, 0), -1, EAGAIN));
    int d = dup(c);
    CHECK(d >= 0 && close(c) == 0 && write(d, "again", 5) == 5 && read(d, b, 5) == 5 && memcmp(b, "again", 5) == 0);
    CHECK(shutdown(d, SHUT_WR) == 0 && close(d) == 0 && pthread_join(t, &ok) == 0 && ok && close(s) == 0);

    /* Datagrams. */
    int u = socket(AF_INET, SOCK_DGRAM, 0), v = socket(AF_INET, SOCK_DGRAM, 0);
    a = here(0);
    len = sizeof a;
    CHECK(bind(u, (struct sockaddr *)&a, sizeof a) == 0 && getsockname(u, (struct sockaddr *)&a, &len) == 0);
    port = ntohs(a.sin_port);
    a = here(port);
    CHECK(REFUSED(send(v, "x", 1, 0), -1, EDESTADDRREQ) && REFUSED(recv(u, b, 9, MSG_DONTWAIT), -1, EAGAIN));
    CHECK(sendto(v, "datagram", 8, 0, (struct sockaddr *)&a, sizeof a) == 8);
    len = sizeof a;
    CHECK(recvfrom(u, b, sizeof b, 0, (struct sockaddr *)&a, &len) == 8 && memcmp(b, "datagram", 8) == 0 && len == sizeof a);
    CHECK(close(u) == 0 && close(v) == 0 && REFUSED(close(v), -1, EBADF));
}

/* ---- wide characters ---- */

static void wide(void) {
    wchar_t w[32], *end;
    char b[64];
    CHECK(mbstowcs(w, "กล้วย a", 32) == 7 && w[0] == L'ก' && w[6] == L'a' && w[7] == 0 && mbstowcs(NULL, "กล้วย", 0) == 5);
    CHECK(wcstombs(b, L"น้ำ", sizeof b) == 9 && str_is(b, "น้ำ") && wcstombs(b, L"ก", 2) == 0);
    CHECK(REFUSED(mbstowcs(w, "a\xff", 32), (size_t)-1, EILSEQ) && REFUSED(wctomb(b, 0xd800), -1, EILSEQ));
    CHECK(mblen("ก", 3) == 3 && mblen("", 1) == 0 && REFUSED(mblen("ก", 2), -1, EILSEQ) && MB_CUR_MAX <= MB_LEN_MAX);
    mbstate_t st = {0};
    CHECK(mbrtowc(w, "\xe0", 1, &st) == (size_t)-2 && !mbsinit(&st) && mbrtowc(w, "\xb8\x81z", 3, &st) == 2 && w[0] == L'ก' && mbsinit(&st));
    CHECK(wcslen(wcscpy(w, L"หนึ่ง,สอง")) == 9 && wcscmp(w, L"หนึ่ง") > 0 && wcsncmp(w, L"หนึ่งก", 5) == 0 && wcsstr(w, L"สอง") == w + 6);
    CHECK(wcstok(w, L",", &end) == w && wcslen(w) == 5 && wcscmp(wcstok(NULL, L",", &end), L"สอง") == 0 && !wcstok(NULL, L",", &end));
    CHECK(wcschr(L"abc", L'c') && !wcschr(L"abc", L'd') && wcsrchr(w, 0) == w + 5 && wcscspn(L"a b", L" ") == 1);
    CHECK(wcstol(L" -42ก", &end, 10) == -42 && *end == L'ก' && wcstod(L"2.5e1", NULL) == 25 && REFUSED(wcstol(L"99999999999999999999", NULL, 10), LONG_MAX, ERANGE));
    CHECK(iswalpha(L'ก') && iswdigit(L'7') && !iswdigit(L'ก') && towupper(L'é') == L'É' && towlower(L'Σ') == L'σ' && iswspace(L' '));
    CHECK(iswctype(L'A', wctype("upper")) && wctype("nothing") == 0 && !iswalpha(WEOF) && towupper(L'ß') == L'ß');
    CHECK(wcwidth(L'ก') == 1 && wcwidth(0xe49) == 0 && wcwidth(0x4e2d) == 2 && wcswidth(L"กล้วย", 9) == 4 && wcswidth(L"\n", 1) == -1);
    CHECK(swprintf(w, 32, L"%d %ls %s", 7, L"แมว", "ตัว") == 9 && wcscmp(w, L"7 แมว ตัว") == 0 && swprintf(w, 3, L"%d", 1234) < 0);
    FILE *f = tmpfile();
    CHECK(f && fputws(L"ไทย\n", f) == 0 && fwprintf(f, L"%lc", L'ก') == 1);
    if (f) rewind(f);
    CHECK(f && fgetws(w, 32, f) && wcscmp(w, L"ไทย\n") == 0 && fgetwc(f) == L'ก' && ungetwc(L'ข', f) == L'ข' && fgetwc(f) == L'ข' && fgetwc(f) == WEOF);
    if (f) fclose(f);
    /* wscanf: widths and sets are of characters. */
    wchar_t x[8], y[8], z;
    int i = 0;
    double d = 0;
    CHECK(swscanf(L"แมว 42 2.5ขคง!", L"%7ls %d %lf%2l[ก-ฮ]%lc", x, &i, &d, y, &z) == 5 && wcscmp(x, L"แมว") == 0 && i == 42 && d == 2.5 && wcscmp(y, L"ขค") == 0 && z == L'ง');
    CHECK(swscanf(L"แมว", L"%s%n", b, &i) == 1 && str_is(b, "แมว") && i == 3 && swscanf(L"", L"%d", &i) == EOF && swscanf(L"x", L"%d", &i) == 0);
    CHECK(sscanf("แมว ก", "%7ls %lc", x, &z) == 2 && wcscmp(x, L"แมว") == 0 && z == L'ก' && REFUSED(sscanf("\xff", "%7ls", x), EOF, EILSEQ));
    f = tmpfile();
    CHECK(f && fputws(L"12ก34", f) == 0);
    if (f) rewind(f);
    int k = 0;
    CHECK(f && fwscanf(f, L"%d", &i) == 1 && i == 12 && fgetwc(f) == L'ก' && fwscanf(f, L"%d", &k) == 1 && k == 34 && fwscanf(f, L"%d", &k) == EOF);
    if (f) fclose(f);
    /* uchar.h: a character beyond 16 bits is two units. */
    const char *smile = "\xf0\x9f\x98\x80";
    char16_t half;
    char32_t whole;
    mbstate_t s = {0};
    CHECK(mbrtoc16(&half, smile, 4, &s) == 4 && half == 0xd83d && mbrtoc16(&half, "z", 1, &s) == (size_t)-3 && half == 0xde00);
    CHECK(mbrtoc16(&half, "z", 1, &s) == 1 && half == 'z' && mbrtoc16(&half, "", 1, &s) == 0 && mbrtoc16(&half, smile, 2, &s) == (size_t)-2);
    memset(&s, 0, sizeof s);
    CHECK(c16rtomb(b, 0xd83d, &s) == 0 && c16rtomb(b, 0xde00, &s) == 4 && memcmp(b, smile, 4) == 0 && c16rtomb(b, u'ก', &s) == 3);
    CHECK(REFUSED(c16rtomb(b, 0xde00, &s), (size_t)-1, EILSEQ) && mbrtoc32(&whole, smile, 4, &s) == 4 && whole == 0x1f600 && c32rtomb(b, whole, &s) == 4);
}

/* ---- pictures and text ---- */

static void pictures(void) {
    static uint32_t px[120 * 30];
    int n = 0, w = ochre_text(px, 120, 30, 4, 2, "Hi กล้วย", 16, OCHRE_REGULAR, 0xffffff);
    for (int i = 0; i < 120 * 30; i++) n += px[i] != 0;
    CHECK(w > 30 && w < 110 && n > 60 && w == ochre_text_width("Hi กล้วย", 16, OCHRE_REGULAR));
    CHECK(ochre_text(px, 120, 30, -5000, 9000, "far away", 16, OCHRE_BOLD, 1) > 0 && REFUSED(ochre_text(NULL, 9, 9, 0, 0, "", 9, 0, 0), -1, EINVAL));
    CHECK(REFUSED((long)ochre_window_open("x", 0, 5, 0), 0, EINVAL) && REFUSED(ochre_window_show(NULL, px, 1, 1), -1, EINVAL));
}

static uint32_t shades[320 * 200];

/* A window that is closed with a key or its button. */
static int show_window(void) {
    for (int i = 0; i < 320 * 200; i++) shades[i] = (i % 320 * 255 / 319) << 16 | (i / 320 * 255 / 199) << 8 | 0x60;
    ochre_window *w = ochre_window_open("ภาษา C – window", 480, 300, OCHRE_RESIZABLE);
    openlog("ctest", 0, LOG_USER);
    if (!w) return 1;
    ochre_text(shades, 320, 200, 20, 20, "สวัสดี from C", 28, OCHRE_BOLD, 0xffffff);
    ochre_window_show(w, shades, 320, 200);
    ochre_event e;
    while (ochre_event_wait(&e, -1)) {
        if (e.type == OCHRE_KEY_DOWN && e.character) syslog(LOG_INFO, "window: typed %lc", e.character);
        if (e.type == OCHRE_MOUSE_DOWN) syslog(LOG_INFO, "window: pressed inside %d", e.x >= 0 && e.y >= 0 && e.x < ochre_window_width(w));
        if (e.type == OCHRE_RESIZE) {
            syslog(LOG_INFO, "window: size agrees %d", e.x == ochre_window_width(w) && e.y == ochre_window_height(w));
            ochre_window_show(w, shades, 320, 200);
        }
        if (e.type == OCHRE_CLOSE) break;
    }
    ochre_window_close(w);
    syslog(LOG_INFO, "window: closed");
    return 0;
}

static int run(char *mode, char *arg, int *status) {
    pid_t pid;
    char *argv[] = {"ctest", mode, arg, NULL};
    int r = posix_spawn(&pid, self, NULL, NULL, argv, environ);
    if (r != 0) return r;
    return waitpid(pid, status, 0) == pid ? 0 : errno;
}

static void processes(void) {
    int st = -1;
    CHECK(run("child", "7", &st) == 0 && WIFEXITED(st) && WEXITSTATUS(st) == 7);
    CHECK(run("child", "300", &st) == 0 && WIFEXITED(st) && WEXITSTATUS(st) == 300 % 256);
    CHECK(run("crash", NULL, &st) == 0 && WIFSIGNALED(st) && WTERMSIG(st) == SIGSEGV);
    CHECK(run("abort", NULL, &st) == 0 && WIFSIGNALED(st) && WTERMSIG(st) == SIGABRT);
    CHECK(run("assert", NULL, &st) == 0 && WIFSIGNALED(st) && WTERMSIG(st) == SIGABRT);
    /* A child's standard output through a pipe. */
    int p[2];
    CHECK(pipe(p) == 0);
    posix_spawn_file_actions_t fa;
    posix_spawn_file_actions_init(&fa);
    CHECK(posix_spawn_file_actions_adddup2(&fa, p[1], 1) == 0);
    CHECK(posix_spawn_file_actions_adddup2(&fa, p[1], 7) == EINVAL && posix_spawn_file_actions_adddup2(&fa, -1, 1) == EBADF);
    pid_t pid;
    char *argv[] = {"ctest", "echo", NULL};
    CHECK(posix_spawn(&pid, self, &fa, NULL, argv, NULL) == 0);
    close(p[1]);
    char buf[64] = "";
    ssize_t n, got = 0;
    while ((n = read(p[0], buf + got, sizeof buf - 1 - got)) > 0) got += n;
    buf[got] = 0;
    close(p[0]);
    CHECK(str_is(buf, "hello from the child\n") && waitpid(pid, &st, 0) == pid && WEXITSTATUS(st) == 0);
    posix_spawn_file_actions_destroy(&fa);
    /* The environment: what this program has, what is given, the defaults, none, and one that cannot be. */
    CHECK(setenv("CTEST", "สวัสดี = 1", 1) == 0 && run("env", "สวัสดี = 1", &st) == 0 && WEXITSTATUS(st) == 1);
    CHECK(unsetenv("CTEST") == 0 && run("env", "", &st) == 0 && WEXITSTATUS(st) == 3);
    char *argve[] = {"ctest", "env", "x", NULL};
    char *given[] = {"CTEST=x", NULL}, *none[] = {NULL}, *wrong[] = {"no equals sign", NULL};
    CHECK(posix_spawn(&pid, self, NULL, NULL, argve, given) == 0 && waitpid(pid, &st, 0) == pid && WEXITSTATUS(st) == 0);
    CHECK(posix_spawn(&pid, self, NULL, NULL, argve, NULL) == 0 && waitpid(pid, &st, 0) == pid && WEXITSTATUS(st) == 3);
    CHECK(posix_spawn(&pid, self, NULL, NULL, argve, none) == 0 && waitpid(pid, &st, 0) == pid && WEXITSTATUS(st) == 2);
    CHECK(posix_spawn(&pid, self, NULL, NULL, argve, wrong) == EINVAL);
    /* wait for any child; WNOHANG. */
    char *argv2[] = {"ctest", "child", "3", NULL};
    CHECK(posix_spawn(&pid, self, NULL, NULL, argv2, NULL) == 0);
    CHECK(wait(&st) == pid && WEXITSTATUS(st) == 3);
    CHECK(REFUSED(wait(&st), -1, ECHILD) && REFUSED(waitpid(999999, &st, 0), -1, ECHILD));
    CHECK(REFUSED(waitpid(-5, &st, 0), -1, ECHILD) && REFUSED(waitpid(1, &st, 77), -1, EINVAL));
    /* Programs that do not exist; what Ochre does not have. */
    CHECK(posix_spawn(&pid, "/sys/apps/no-such-program", NULL, NULL, argv, NULL) == ENOENT);
    CHECK(posix_spawnp(&pid, "", NULL, NULL, argv, NULL) == ENOENT);
    CHECK(REFUSED(fork(), -1, ENOSYS) && REFUSED(execv(self, argv), -1, ENOSYS));
}

/* ---- locks, file times and names, timers, the shell ---- */

static struct flock span(int type, off_t start, off_t len) {
    return (struct flock){.l_type = type, .l_whence = SEEK_SET, .l_start = start, .l_len = len};
}

static int lock_at(int fd, int cmd, int type, off_t start, off_t len) {
    struct flock l = span(type, start, len);
    return fcntl(fd, cmd, &l);
}

static const char *const shared = "/tmp/ctest.lock";

/* What another program sees of the parent's lock on bytes 10 to 19; 0: all as it should be. */
static int other_locks(void) {
    int fd = open(shared, O_RDWR);
    struct flock l = span(F_WRLCK, 0, 0);
    if (fd < 0 || fcntl(fd, F_GETLK, &l) != 0) return 1;
    if (l.l_type != F_WRLCK || l.l_start != 10 || l.l_len != 10 || l.l_pid != getppid() || l.l_whence != SEEK_SET) return 2;
    if (!REFUSED(lock_at(fd, F_SETLK, F_RDLCK, 19, 1), -1, EAGAIN)) return 3;
    if (lock_at(fd, F_SETLK, F_WRLCK, 0, 10) != 0 || lock_at(fd, F_SETLK, F_WRLCK, 20, 0) != 0) return 4;
    if (lseek(fd, 15, SEEK_SET) != 15 || !REFUSED(lockf(fd, F_TLOCK, 1), -1, EAGAIN) || !REFUSED(lockf(fd, F_TEST, -2), -1, EACCES)) return 5;
    return 0;
}

/* Takes byte 1 and then byte 0, which the parent has. */
static int crosses(void) {
    int fd = open(shared, O_RDWR);
    if (fd < 0 || lock_at(fd, F_SETLK, F_WRLCK, 1, 1) != 0) return 1;
    return lock_at(fd, F_SETLKW, F_WRLCK, 0, 1) == 0 ? 0 : errno;
}

static volatile sig_atomic_t rings;
static void on_alarm(int s) { rings += s == SIGALRM; }

static void timer(long first_ms, long every_ms) {
    struct itimerval t = {{0, every_ms * 1000}, {0, first_ms * 1000}};
    CHECK(setitimer(ITIMER_REAL, &t, NULL) == 0);
}

static void locks(void) {
    int fd = open(shared, O_RDWR | O_CREAT | O_TRUNC, 0600), st = -1;
    CHECK(fd >= 0 && write(fd, "0123456789", 10) == 10);
    CHECK(lock_at(fd, F_SETLK, F_WRLCK, 10, 10) == 0 && run("locks", NULL, &st) == 0 && st == 0);
    /* One's own locks are not in the way; a part can be given back. */
    struct flock l = span(F_RDLCK, 0, 0);
    CHECK(fcntl(fd, F_GETLK, &l) == 0 && l.l_type == F_UNLCK && lock_at(fd, F_SETLK, F_RDLCK, 12, 2) == 0);
    /* Any close of the file gives them all back. */
    CHECK(close(dup(fd)) == 0 && run("locks", NULL, &st) == 0 && WEXITSTATUS(st) == 2);
    CHECK(REFUSED(lock_at(fd, F_SETLK, 9, 0, 0), -1, EINVAL) && REFUSED(lock_at(fd, F_SETLK, F_WRLCK, -1, 0), -1, EINVAL));
    CHECK(REFUSED(lock_at(fd, F_SETLK, F_WRLCK, 5, -6), -1, EINVAL) && REFUSED(lock_at(-1, F_SETLK, F_WRLCK, 0, 0), -1, EBADF));
    int only = open(shared, O_RDONLY);
    CHECK(REFUSED(lock_at(only, F_SETLK, F_WRLCK, 0, 0), -1, EBADF) && lock_at(only, F_SETLK, F_RDLCK, 0, 0) == 0 && close(only) == 0);
    CHECK(REFUSED(lockf(fd, 77, 0), -1, EINVAL) && REFUSED(flock(fd, 77), -1, EINVAL) && REFUSED(flock(-1, LOCK_EX), -1, EBADF));
    /* Two programs that each wait for the other: one of them is told. */
    pid_t pid;
    char *argv[] = {"ctest", "crosses", NULL};
    CHECK(lock_at(fd, F_SETLK, F_WRLCK, 0, 1) == 0 && posix_spawn(&pid, self, NULL, NULL, argv, environ) == 0);
    for (int i = 0; i < 500; i++) {
        l = span(F_WRLCK, 1, 1);
        if (fcntl(fd, F_GETLK, &l) != 0 || l.l_type != F_UNLCK) break;
        usleep(10000);
    }
    CHECK(l.l_type == F_WRLCK && l.l_pid == pid);
    errno = 0;
    int mine = lock_at(fd, F_SETLKW, F_WRLCK, 1, 1), told = errno;
    CHECK(lock_at(fd, F_SETLK, F_UNLCK, 0, 0) == 0 && waitpid(pid, &st, 0) == pid && WIFEXITED(st));
    CHECK(mine == 0 ? WEXITSTATUS(st) == EDEADLK : told == EDEADLK && st == 0);
    /* flock: for the open file and its copies; a signal ends the wait. */
    int copy = dup(fd), other = open(shared, O_RDWR);
    CHECK(flock(fd, LOCK_EX) == 0 && flock(copy, LOCK_EX | LOCK_NB) == 0 && REFUSED(flock(other, LOCK_SH | LOCK_NB), -1, EWOULDBLOCK));
    rings = 0;
    signal(SIGALRM, on_alarm);
    timer(30, 30);
    CHECK(REFUSED(flock(other, LOCK_EX), -1, EINTR) && rings > 0);
    timer(0, 0);
    CHECK(close(fd) == 0 && REFUSED(flock(other, LOCK_EX | LOCK_NB), -1, EWOULDBLOCK) && close(copy) == 0 && flock(other, LOCK_EX | LOCK_NB) == 0);
    close(other);
    unlink(shared);
}

static void timers(void) {
    CHECK(alarm(100) == 0 && alarm(0) == 100 && alarm(0) == 0);
    rings = 0;
    signal(SIGALRM, on_alarm);
    timer(20, 20);
    for (int i = 0; i < 100 && rings < 3; i++) usleep(20000);
    CHECK(rings >= 3);
    struct itimerval t, off = {{0, 0}, {0, 0}}, bad = {{0, 0}, {0, 1000000}};
    CHECK(getitimer(ITIMER_REAL, &t) == 0 && t.it_interval.tv_usec == 20000 && t.it_value.tv_usec <= 20000);
    CHECK(setitimer(ITIMER_REAL, &off, &t) == 0 && getitimer(ITIMER_REAL, &t) == 0 && t.it_value.tv_sec == 0 && t.it_value.tv_usec == 0);
    int before = rings;
    usleep(60000);
    CHECK(rings == before && REFUSED(setitimer(ITIMER_REAL, &bad, NULL), -1, EINVAL) && REFUSED(setitimer(1, &off, NULL), -1, EINVAL));
    signal(SIGALRM, SIG_DFL);
    /* Without a handler it ends the program. */
    int st = 0;
    CHECK(run("alarm", NULL, &st) == 0 && WIFSIGNALED(st) && WTERMSIG(st) == SIGALRM);
}

static void *only_one(void *made) {
    for (int i = 0; i < 50; i++) {
        char name[40];
        snprintf(name, sizeof name, "/tmp/ctest-once-%d", i);
        int fd = open(name, O_WRONLY | O_CREAT | O_EXCL, 0600);
        if (fd < 0) continue;
        close(fd);
        atomic_fetch_add((atomic_int *)made, 1);
    }
    return NULL;
}

static void names_in(const char *dir) {
    char a[64], b[64], c[64];
    snprintf(a, sizeof a, "%s/ctest-a", dir);
    snprintf(b, sizeof b, "%s/ctest-b", dir);
    snprintf(c, sizeof c, "%s/ctest-c", dir);
    unlink(a), unlink(b), unlink(c);
    struct stat s, t;
    int fd = open(a, O_RDWR | O_CREAT | O_EXCL, 0600);
    CHECK(fd >= 0 && write(fd, "abc", 3) == 3 && link(a, b) == 0 && REFUSED(link(a, b), -1, EEXIST) && REFUSED(link(c, b), -1, ENOENT));
    CHECK(stat(a, &s) == 0 && stat(b, &t) == 0 && s.st_ino == t.st_ino && s.st_dev == t.st_dev && s.st_nlink == 2 && t.st_size == 3);
    CHECK(REFUSED(link(dir, c), -1, EPERM));
    /* Two names of one file stay two; a name that goes leaves the file. */
    CHECK(rename(a, b) == 0 && access(a, F_OK) == 0 && access(b, F_OK) == 0);
    CHECK(unlink(a) == 0 && stat(b, &t) == 0 && t.st_nlink == 1 && t.st_ino == s.st_ino && fstat(fd, &t) == 0 && t.st_ino == s.st_ino);
    /* Times, set and left as they are. */
    struct timespec two[2] = {{1000000000, 5}, {1234567890, 0}};
    CHECK(utimensat(AT_FDCWD, b, two, 0) == 0 && stat(b, &t) == 0 && t.st_atime == 1000000000 && t.st_mtime == 1234567890);
    CHECK(llabs(t.st_ctime - time(NULL)) < 100);
    two[0].tv_nsec = UTIME_OMIT, two[1].tv_nsec = UTIME_NOW;
    CHECK(futimens(fd, two) == 0 && fstat(fd, &t) == 0 && t.st_atime == 1000000000 && llabs(t.st_mtime - time(NULL)) < 100);
    two[0].tv_nsec = 1000000000;
    CHECK(REFUSED(utimensat(AT_FDCWD, b, two, 0), -1, EINVAL) && REFUSED(utimensat(AT_FDCWD, b, NULL, 1), -1, EINVAL));
    CHECK(REFUSED(utimensat(AT_FDCWD, a, NULL, 0), -1, ENOENT) && REFUSED(futimens(-1, NULL), -1, EBADF));
    CHECK(utime(b, &(struct utimbuf){1, 2}) == 0 && stat(b, &t) == 0 && t.st_atime == 1 && t.st_mtime == 2);
    CHECK(utimes(b, (struct timeval[2]){{3, 0}, {4, 999999}}) == 0 && stat(b, &t) == 0 && t.st_atime == 3 && t.st_mtime == 4);
    CHECK(REFUSED(utimes(b, (struct timeval[2]){{3, 0}, {4, 1000000}}), -1, EINVAL));
    /* A link and what it leads to have their own; a path from an open folder. */
    CHECK(symlink(b, c) == 0 && utimensat(AT_FDCWD, c, NULL, AT_SYMLINK_NOFOLLOW) == 0 && stat(c, &t) == 0 && t.st_mtime == 4);
    int d = open(dir, O_RDONLY | O_DIRECTORY);
    CHECK(d >= 0 && utimensat(d, "ctest-b", NULL, 0) == 0 && stat(b, &t) == 0 && t.st_mtime > 1000000000);
    CHECK(REFUSED(utimensat(fd, "ctest-b", NULL, 0), -1, ENOTDIR) && close(d) == 0);
    CHECK(close(fd) == 0 && unlink(b) == 0 && unlink(c) == 0);
}

static void names(void) {
    names_in("/tmp");
    if (access("/home", W_OK) == 0) names_in("/home");
    /* What a program may only read keeps its times. */
    if (getuid() != 0) CHECK(utimensat(AT_FDCWD, "/sys/apps/ctest", NULL, 0) == -1);
    /* Of those that make a file with O_EXCL at the same time, one does. */
    atomic_int made = 0;
    pthread_t t[4];
    for (int i = 0; i < 4; i++) CHECK(pthread_create(&t[i], NULL, only_one, &made) == 0);
    for (int i = 0; i < 4; i++) pthread_join(t[i], NULL);
    CHECK(made == 50);
    for (int i = 0; i < 50; i++) {
        char name[40];
        snprintf(name, sizeof name, "/tmp/ctest-once-%d", i);
        unlink(name);
    }
    /* F_SETFL. */
    int p[2];
    char c[8];
    CHECK(pipe(p) == 0 && fcntl(p[0], F_SETFL, O_NONBLOCK) == 0 && (fcntl(p[0], F_GETFL) & O_NONBLOCK));
    CHECK(REFUSED(read(p[0], c, 1), -1, EAGAIN) && !(fcntl(p[1], F_GETFL) & O_NONBLOCK));
    CHECK(fcntl(p[0], F_SETFL, 0) == 0 && !(fcntl(p[0], F_GETFL) & O_NONBLOCK) && write(p[1], "x", 1) == 1 && read(p[0], c, 1) == 1);
    close(p[0]), close(p[1]);
    int fd = open(shared, O_RDWR | O_CREAT | O_TRUNC, 0600);
    CHECK(fd >= 0 && write(fd, "abc", 3) == 3 && fcntl(fd, F_SETFL, O_APPEND) == 0 && lseek(fd, 0, SEEK_SET) == 0 && write(fd, "d", 1) == 1);
    CHECK((fcntl(fd, F_GETFL) & (O_APPEND | O_ACCMODE)) == (O_APPEND | O_RDWR) && fcntl(fd, F_SETFL, 0) == 0);
    CHECK(lseek(fd, 0, SEEK_SET) == 0 && write(fd, "A", 1) == 1 && pread(fd, c, 8, 0) == 4 && memcmp(c, "Abcd", 4) == 0);
    close(fd);
    unlink(shared);
}

static void shell(void) {
    CHECK(system(NULL) != 0);
    int st = system("exit 3");
    CHECK(WIFEXITED(st) && WEXITSTATUS(st) == 3 && system("/sys/apps/ctest child 0") == 0);
    st = system("/no/such/program");
    CHECK(WIFEXITED(st) && WEXITSTATUS(st) != 0);
    char line[64] = "";
    FILE *f = popen("echo hello; exit 4", "r");
    CHECK(f && fgets(line, sizeof line, f) && str_is(line, "hello\n") && !fgets(line, sizeof line, f));
    CHECK(f && (st = pclose(f)) >= 0 && WEXITSTATUS(st) == 4);
    f = popen("/sys/apps/ctest count", "w");
    CHECK(f && fputs("12345", f) >= 0 && (st = pclose(f)) >= 0 && WEXITSTATUS(st) == 5);
    CHECK(REFUSED(popen("echo", "x"), NULL, EINVAL) && REFUSED(pclose(stdout), -1, ECHILD));
}

/* ---- terminals, the floating-point environment, complex numbers ---- */

/* In the Terminal: raw keys with a time limit, and everything as it was afterwards. */
static const char *raw_keys(void) {
    struct termios was, t, now;
    char c;
    if (tcgetattr(0, &was) != 0 || !(was.c_lflag & ICANON) || !(was.c_lflag & ECHO)) return "tcgetattr failed";
    t = was;
    cfmakeraw(&t);
    t.c_cc[VMIN] = 0, t.c_cc[VTIME] = 2;
    if (tcsetattr(0, TCSAFLUSH, &t) != 0 || tcgetattr(0, &now) != 0) return "tcsetattr failed";
    if (now.c_lflag & (ICANON | ECHO | ISIG) || now.c_oflag & OPOST || now.c_cc[VTIME] != 2) return "not raw";
    struct timespec a, b;
    clock_gettime(CLOCK_MONOTONIC, &a);
    ssize_t n = read(0, &c, 1);
    clock_gettime(CLOCK_MONOTONIC, &b);
    long ms = (b.tv_sec - a.tv_sec) * 1000 + (b.tv_nsec - a.tv_nsec) / 1000000;
    if (tcsetattr(0, TCSANOW, &was) != 0 || tcgetattr(0, &now) != 0 || memcmp(&was, &now, sizeof was) != 0) return "not as it was";
    return n == 0 && ms >= 190 && ms < 1500 ? "ok" : "no time limit";
}

static void terminals(void) {
    struct termios t = {0};
    int p[2];
    CHECK(pipe(p) == 0 && REFUSED(tcgetattr(p[0], &t), -1, ENOTTY) && REFUSED(tcsetattr(p[0], TCSANOW, &t), -1, ENOTTY));
    CHECK(REFUSED(tcgetattr(-1, &t), -1, EBADF) && REFUSED(tcsetattr(p[0], 9, &t), -1, EINVAL) && REFUSED(tcflush(p[0], TCIFLUSH), -1, ENOTTY));
    close(p[0]), close(p[1]);
    t.c_lflag = ICANON | ECHO | ISIG;
    cfmakeraw(&t);
    CHECK(t.c_lflag == 0 && t.c_cc[VMIN] == 1 && cfsetospeed(&t, B9600) == 0 && cfgetospeed(&t) == B9600);
}

static void rounding(void) {
    fenv_t was, e;
    CHECK(fegetround() == FE_TONEAREST && fegetenv(&was) == 0);
    CHECK(fesetround(FE_UPWARD) == 0 && fegetround() == FE_UPWARD);
    double up = v(1) / v(3);
    CHECK(rint(v(2.1)) == 3 && lrint(v(-2.9)) == -2 && fesetround(FE_DOWNWARD) == 0);
    double down = v(1) / v(3);
    CHECK(up > down && nearbyint(v(-2.1)) == -3 && fesetround(FE_TOWARDZERO) == 0 && rint(v(-2.9)) == -2);
    CHECK(fesetround(12345) != 0 && fegetround() == FE_TOWARDZERO && fesetenv(FE_DFL_ENV) == 0 && fegetround() == FE_TONEAREST && rint(v(2.5)) == 2);
    feclearexcept(FE_ALL_EXCEPT);
    CHECK(fetestexcept(FE_ALL_EXCEPT) == 0);
    volatile double r = v(1) / v(0);
    CHECK(fetestexcept(FE_ALL_EXCEPT) == FE_DIVBYZERO);
    r = v(0) / v(0);
    CHECK(fetestexcept(FE_INVALID | FE_OVERFLOW) == FE_INVALID && feclearexcept(FE_INVALID) == 0 && fetestexcept(FE_ALL_EXCEPT) == FE_DIVBYZERO);
    fexcept_t flags;
    CHECK(fegetexceptflag(&flags, FE_ALL_EXCEPT) == 0 && feholdexcept(&e) == 0 && fetestexcept(FE_ALL_EXCEPT) == 0);
    CHECK(feraiseexcept(FE_OVERFLOW) == 0 && feupdateenv(&e) == 0 && fetestexcept(FE_ALL_EXCEPT) == (FE_OVERFLOW | FE_DIVBYZERO));
    CHECK(fesetexceptflag(&flags, FE_ALL_EXCEPT) == 0 && fetestexcept(FE_ALL_EXCEPT) == FE_DIVBYZERO && fesetenv(&was) == 0);
    (void)r;
}

static int close_to(double complex a, double complex b) { return cabs(a - b) <= 1e-14 * (cabs(b) + 1); }

static void complex_numbers(void) {
    double complex z = CMPLX(v(3), v(4)), w = CMPLX(v(1), v(-2));
    CHECK(creal(z) == 3 && cimag(z) == 4 && cabs(z) == 5 && z * w == 11 - 2 * I && close_to(z / w, -1 + 2 * I) && conj(z) == 3 - 4 * I);
    CHECK(csqrt(CMPLX(v(-4), 0.0)) == 2 * I && csqrt(CMPLX(v(-4), -0.0)) == -2 * I && close_to(cexp(I * v(M_PI)), -1) && close_to(clog(-1), I * M_PI));
    CHECK(close_to(cpow(z, 2), z * z) && close_to(csin(casin(w)), w) && close_to(ctanh(catanh(w)), w) && close_to(cacos(ccos(w)), w));
    float complex f = CMPLXF((float)v(3), (float)v(4));
    CHECK(cabsf(f) == 5 && f * f == -7 + 24 * I && crealf(f / f) == 1 && csqrtf(-4) == 2 * I && cabsl((long double complex)z) == 5);
    /* An infinity stays one. */
    CHECK(isinf(cabs(CMPLX(v(INFINITY), v(NAN)) * w)) && isinf(creal(cproj(CMPLX(v(1), v(-INFINITY))))) && carg(CMPLX(v(-1), -0.0)) == -M_PI);
}

static int child(int argc, char **argv) {
    const char *m = argv[1];
    if (str_is(m, "child")) return argc > 2 ? atoi(argv[2]) : 0;
    if (str_is(m, "env")) { /* 1: HOME is set, 2: CTEST is not argv[2] */
        const char *v = getenv("CTEST");
        return (getenv("HOME") ? 1 : 0) | (v && str_is(v, argv[2]) ? 0 : 2);
    }
    if (str_is(m, "echo")) {
        printf("hello from the child\n");
        return 0;
    }
    if (str_is(m, "locks")) return other_locks();
    if (str_is(m, "crosses")) return crosses();
    if (str_is(m, "count")) {
        int n = 0;
        while (getchar() != EOF) n++;
        return n;
    }
    if (str_is(m, "alarm")) {
        alarm(1);
        sleep(10);
        return 0;
    }
    if (str_is(m, "crash")) {
        ochre_expect_crash();
        volatile int *p = NULL;
        *p = 1;
        return 0;
    }
    if (str_is(m, "abort")) abort();
    if (str_is(m, "tty")) {
        openlog("ctest", LOG_PID, LOG_USER);
        syslog(LOG_INFO, "tty: raw keys %s", raw_keys());
        printf("Type a word: ");
        char line[64] = "";
        char *got = fgets(line, sizeof line, stdin);
        line[strcspn(line, "\n")] = 0;
        printf("You typed '%s'\n", line);
        syslog(LOG_INFO, "tty: stdin %s, stdout %s, read '%s'", isatty(0) ? "terminal" : "not a terminal",
               isatty(1) ? "terminal" : "not a terminal", got ? line : "(nothing)");
        errno = ENOENT;
        syslog(LOG_ERR, "tty: %%m gives '%m'");
        setlogmask(LOG_UPTO(LOG_ERR));
        syslog(LOG_DEBUG, "tty: this is filtered out");
        closelog();
        return 0;
    }
    if (str_is(m, "window")) return show_window();
    if (str_is(m, "assert")) {
        assert(argc == 99);
        return 0;
    }
    return 100;
}

int main(int argc, char **argv) {
    /* The full path, so children can be started from any directory. */
    self = "/sys/apps/ctest";
    if (argc > 1) return child(argc, argv);
    CHECK(argc == 1 && str_is(argv[0], "ctest") && argv[1] == NULL);
    static const struct { const char *name; void (*run)(void); } parts[] = {
        {"strings", strings}, {"conversions", conversions}, {"memory", memory}, {"formatting", formatting},
        {"scanning", scanning}, {"files", files}, {"posix files", posix_files}, {"time", times},
        {"mathematics", mathematics}, {"control", control}, {"environment", environment}, {"processes", processes},
        {"threads", threads}, {"sockets", sockets}, {"wide text", wide}, {"pictures", pictures},
        {"locks", locks}, {"timers", timers}, {"names", names}, {"shell", shell},
        {"terminals", terminals}, {"rounding", rounding}, {"complex", complex_numbers},
    };
    for (size_t i = 0; i < sizeof parts / sizeof parts[0]; i++) {
        int before = fails;
        parts[i].run();
        printf("ctest: %-12s %s\n", parts[i].name, fails == before ? "ok" : "FAILED");
    }
    printf("ctest: %s (%d checks, %d failed)\n", fails ? "FAILED" : "PASS", checks, fails);
    return fails ? 1 : 0;
}
