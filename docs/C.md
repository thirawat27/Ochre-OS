# C programs on Ochre

Ochre has a C library, so programs written in C (C11/C17 with the usual POSIX
calls) compile for it and run on it. The library is written from the C
standard and POSIX.1-2017 on top of Ochre's runtime (`libs/system/rt`) and system
calls; nothing is taken from another C library.

| Part | Where |
|---|---|
| The library (`libc.a`) | `libs/system/libc` (Rust, `no_std`, built by Cargo like `rt`) |
| Headers | `libs/system/libc/include` |
| Mathematics (`math.h`) | `libs/system/cmath` (plain functions, tested on the host against its C library) |
| Build glue | `tools/ochre/src/cc.rs` |
| C programs in the system image | `userland/system/<name>/*.c` → `/sys/apps/<name>` |
| Test program | `userland/system/ctest/ctest.c`, run by the boot self-test |

## Building a C program

The compiler is clang and the linker ld.lld. With apt: `apt install clang lld`.
On Windows: [LLVM for Windows](https://github.com/llvm/llvm-project/releases)
(`winget install LLVM.LLVM`), found in `PATH` or in `C:\Program Files\LLVM`;
without it, clang and lld inside WSL are used. They compile for both
architectures with no other cross tools.

```sh
ochre cc --arch x86_64 hello.c              # -> build/c-x86_64/hello
ochre cc --arch aarch64 -o hello hello.c util.c -- -DDEBUG -O0
ochre put --arch x86_64 build/c-x86_64/hello /apps/   # into /home/apps on the data disk
```

Then `hello` runs from the Terminal like any other program. Options after
`--` go to clang. Programs placed in `userland/system/<name>/` are built by
`ochre build` and become part of the system (`/sys/apps/<name>`).
Without clang and ld.lld the build leaves the C programs out with a
warning; the boot self-test then says that the C library was not checked.

A folder with `.c` files and a `PACKAGE` file becomes an app in one file with
`ochre app FOLDER` ([APPS.md](APPS.md)). `userland/ports/life` is a small example with a
window, `userland/ports/sqlite` a large program.

Under the hood a C file is compiled with
`clang --target=x86_64-unknown-elf` (or `aarch64-unknown-elf`) `-O2
-std=gnu17 -fno-pic -fno-pie -ffunction-sections -fdata-sections
-fmath-errno -femulated-tls -nostdlibinc -isystem libs/system/libc/include -D__ochre__` and linked with
`ld.lld -static -nostdlib --gc-sections -T libs/system/rt/link-<arch>.ld ...
libc.a`. Programs are static ELF files, like the Rust ones; `_start` is in
the library and calls `main(argc, argv, environ)`.

The compiler's own freestanding headers (`stddef.h`, `stdint.h`,
`stdarg.h`, `stdbool.h`, `float.h`, `stdalign.h`, `stdnoreturn.h`,
`iso646.h`, `stdatomic.h`) are used as they are; `limits.h` adds the POSIX
limits to the compiler's.

## What is there

- `stdio.h`: buffered streams (`fopen`, `fdopen`, `freopen`, `fread`,
  `fgets`, `getline`, `ungetc`, `fseek`/`ftell`, `setvbuf`, `tmpfile`, ...),
  the whole `printf` family (also `snprintf`, `asprintf`, `dprintf`, `%a`,
  `%n`, `*` widths, `long double`) and the `scanf` family (also `%[...]`,
  `%n`, `*`, and `%ls`, `%lc`, `%l[...]`); `popen` runs a command with `sh`. A program started without a descriptor 1 (from the desktop,
  or by another program without one) has its `stdout`/`stderr` in the
  kernel log, line by line, as Rust programs' `println!` does.
- `stdlib.h`: `malloc` and friends (`calloc`, `realloc`, `aligned_alloc`,
  `posix_memalign`), `strtol`/`strtoul`/`strtod` families (correctly
  rounded decimal conversion, hexadecimal floats, `ERANGE`), `qsort`,
  `bsearch`, `rand` (the C standard's example generator), `atexit`, `exit`,
  `abort`, `getenv`/`setenv`/`unsetenv`/`putenv`, `mkstemp`, `mkdtemp`,
  `realpath`, and `system`, which runs a command with the system's shell `sh`.
- `string.h`, `strings.h`, `ctype.h` (the "C" locale), `errno.h`,
  `assert.h`, `inttypes.h`, `limits.h`.
- `locale.h`, `langinfo.h`: the locales "C" and "C.UTF-8", which differ only in
  name. `setlocale(LC_ALL, "")` takes the one that `LC_ALL`, `LC_...` or `LANG`
  names, and "C.UTF-8" without them; other names are refused.
- `wchar.h`, `wctype.h`, and the multibyte functions of `stdlib.h`: a
  `wchar_t` is a Unicode character and multibyte text is UTF-8, in every
  locale. Classes and case cover all of Unicode (`iswalpha(L'ก')`), and
  `wcwidth` knows Thai marks and wide characters. The `wprintf` and `wscanf`
  families are there; the widths of `wscanf` count characters. `uchar.h` converts
  to and from UTF-16 and UTF-32.
- `pthread.h`, `semaphore.h`, `threads.h`: threads, mutexes (normal,
  recursive, error-checking), condition variables, read-write locks, barriers,
  `pthread_once`, thread-specific data, `_Thread_local`, unnamed semaphores.
  `errno` is per thread and the library is safe to use from several threads.
- `sys/socket.h`, `netinet/in.h`, `netinet/tcp.h`, `arpa/inet.h`, `netdb.h`,
  `sys/select.h`: TCP and UDP over IPv4 and IPv6, `getaddrinfo`,
  `getnameinfo`, `socketpair`, `select`.
- `math.h`: every C99 function in `double` and `float` (and `long double`
  through `double`), with `errno` set for domain errors, poles, overflow and
  underflow (`math_errhandling` is `MATH_ERRNO`). The elementary functions
  are within 1 ulp (exp, log, log2, log10, sin, cos, asin, acos, cbrt, pow
  within 2) and the others within 3 ulps of the correctly rounded result,
  also for huge arguments of `sin`/`cos`/`tan` (Payne-Hanek reduction);
  `erf`, `erfc`, `tgamma`, `lgamma` to about 1e-14.
- `complex.h`: every C11 function in `double` and `float` (and `long double`
  through `double`), with the branch cuts and signed zeros of the standard;
  `errno` is not set.
- `fenv.h`: the rounding and the exception flags of each thread. Arithmetic,
  `rint`, `nearbyint` and `lrint` follow the rounding, the other functions of
  `math.h` do not. Exceptions only set flags.
- `time.h`, `sys/time.h`: `time`, `clock`, `clock_gettime` (realtime,
  monotonic, CPU time), `nanosleep`, `gmtime`, `localtime` (UTC plus the
  offset set in Settings), `mktime`, `timegm`, `strftime` (all C and POSIX
  conversions), `asctime`, `ctime`.
- `setjmp.h` (`setjmp`/`longjmp`, `sigsetjmp`/`siglongjmp`), `signal.h`
  (`signal`, `sigaction`, `sigprocmask`, `raise`, `kill`, signal sets), `alarm`
  and `setitimer(ITIMER_REAL)`: one timer for each program, at least 1 ms.
- `termios.h`: `ICANON`, `ECHO`, `ISIG`, `ICRNL` and `ONLCR` do something, and so
  does `VMIN` 0 with `VTIME`, for `read` of the program that set it. The other
  flags and the control characters cannot be changed.
- Files: `F_SETLK`, `F_SETLKW`, `F_GETLK` and `lockf` (locks of the process, gone
  when it closes any descriptor of the file), `flock` (locks of the open file).
  Waiting ends with `EINTR` at a signal and with `EDEADLK` if record locks wait in
  a circle. A process has 256 locks at most and the system 2048 (`ENOLCK`).
  `link`, `utimensat`, `futimens`, `utime`, `utimes`; `O_EXCL` is atomic.
- POSIX files and processes: `unistd.h`, `fcntl.h`, `sys/stat.h`,
  `dirent.h`, `poll.h`, `sys/uio.h`, `sys/wait.h`, `spawn.h`, `libgen.h`,
  `sys/utsname.h`, `sys/ioctl.h` (the size of a terminal), `getopt`,
  `sys/random.h`, `syslog.h` (to the kernel log).
- `ochre.h`, Ochre's own calls: windows (`ochre_window_open`,
  `ochre_window_show`, `ochre_event_wait`), text in the system's fonts
  (`ochre_text`), sound (`ochre_sound_open`, then `write`); see
  [below](#a-window). `ochre_expect_crash()` marks a program that may
  crash on purpose (a test), so there is neither a notification nor a crash report for it.

## A window

A program draws into memory of its own, one `uint32_t` (`0xRRGGBB`) for each
pixel, and shows it. The title bar, moving and resizing are taken care of.

```c
#include <ochre.h>

int main(void) {
    static uint32_t px[320 * 200];
    for (int i = 0; i < 320 * 200; i++) px[i] = 0x203040;
    ochre_text(px, 320, 200, 20, 20, "สวัสดี", 28, OCHRE_BOLD, 0xffffff);
    ochre_window *w = ochre_window_open("Hello", 320, 200, 0);
    if (!w) return 1;
    ochre_window_show(w, px, 320, 200);
    ochre_event e;
    while (ochre_event_wait(&e, -1) && e.type != OCHRE_CLOSE) {}
    ochre_window_close(w);
}
```

## Differences from other systems

- **Programs are started with `posix_spawn`**, Ochre's way of starting
  programs. `fork`, `vfork` and the `exec` family fail with `ENOSYS`;
  `system` and `popen` start `/sys/apps/sh`. A spawned program gets
  descriptors 0, 1 and 2 (after the file actions `adddup2`, `addclose`,
  `addopen`, which may only target those three) and the working
  directory. `waitpid(-1, ...)` waits for the children this program
  started.
- **Environment.** `posix_spawn` passes `envp` on. A program that was started
  without one (by the desktop, or with `envp` NULL) has `HOME`, `PATH`,
  `TMPDIR`, `USER` and `LOGNAME`.
- **Exit statuses** are 0..255; a program ended by a signal or a fault has
  `WIFSIGNALED` with the signal (`SIGSEGV` for memory faults, `SIGILL`,
  `SIGFPE`, `SIGABRT` for a crash of the runtime).
- **Files:** times are whole seconds, and reading a file does not change its
  access time. FAT keeps only the time of the last change and has no hard
  links (`link` fails with `EPERM`, as it does for a directory). `st_ino` is the
  file's number on ext4 and in memory, and derived from the path in `/proc`; `d_ino` of
  `readdir` is only a position. Files in `/proc` and whole disks cannot be
  locked (`EINVAL`). `O_CLOEXEC`/`FD_CLOEXEC` change nothing (only
  descriptors 0..2 reach a new program anyway).
- **Signals:** `sa_mask` and the `SA_*` flags are ignored (the handled
  signal is blocked while its handler runs). `ITIMER_VIRTUAL` and
  `ITIMER_PROF` are missing.
- **Job control:** there is none (`setpgid`, `tcsetpgrp`, `SIGTSTP`): a terminal
  knows one foreground process, not a group. It needs process groups and
  sessions in the kernel, a stopped state that the scheduler and `waitpid` know,
  and signals to a whole group from the terminal.
- **Threads:** there is no `pthread_cancel`. It would have to end waits for
  locks, conditions and semaphores, which nothing interrupts, and signals go to
  the process, not to one of its threads. A thread has a stack of 1 MiB
  unless its attributes say otherwise. `_Thread_local` variables are reached
  through a call (`-femulated-tls`), which is slower than elsewhere.
- **Sockets:** `connect` waits also on a non-blocking socket; `MSG_PEEK`,
  `sendmsg`, `recvmsg`, `SO_LINGER` and the options of TCP are refused. The only
  local sockets are those of `socketpair`. The loopback address needs a
  network card. `select` takes descriptors below 256.
- **`long double`** arithmetic is the compiler's (80-bit x87
  on x86_64, 128-bit software on AArch64); the library's `long double`
  functions compute in `double`. Products and quotients of two
  `long double _Complex` do not link.
- **C++:** the headers are for C.

## Tests

- `userland/system/ctest/ctest.c` (about 460 checks) runs at every boot from the
  self-test (`selftest: C library (ctest) ok`): strings, conversions with
  overflow and bad bases, memory with impossible sizes and alignments,
  formatting and scanning, streams, POSIX files and directories with
  refused calls (`EBADF`, `EINVAL`, `ENOENT`, `EEXIST`, `ENOTDIR`, ...),
  time, mathematics with `EDOM`/`ERANGE`, `setjmp`, signals, the
  environment, `getopt`, child programs that exit, crash, abort or
  fail an assertion, threads and every kind of lock, sockets over loopback,
  wide characters, pictures, locks between programs, timers, hard links and
  file times, the shell, terminals, rounding, complex numbers. `tests/cases/libc.test` checks its result on both
  architectures.
- `cargo test -p cmath` measures the mathematics against the host's C
  library over millions of arguments and checks the special values of C11
  Annex F.
