# Ochre OS — architecture

How the pieces fit together, for people and agents changing the system. Paths are
relative to the repository root. Testing is described in [TESTING.md](TESTING.md), the look of
the desktop in [DESIGN.md](DESIGN.md), writing a program in [APPS.md](APPS.md).

## System boundary

```mermaid
flowchart LR
    subgraph Host["Build host"]
        ochre["ochre (ochre)"] -->|cargo| bins["kernel + apps (ELF)"]
        ochre -->|hostcmd| tools["mtools · xorriso · e2fsprogs · cc<br/>(through WSL on Windows)"]
        ochre --> qemu["QEMU + UEFI firmware"]
        ochre --> fixtures["test fixtures<br/>(Python servers, disk images)"]
    end
    subgraph Guest["Ochre (in QEMU or on a PC)"]
        limine["Limine"] --> kernel["kernel"]
        kernel --> apps["apps (user processes)"]
    end
    bins --> img["boot image + initrd"] --> limine
    qemu -->|serial log, QMP| ochre
```

Everything inside the guest is this repository. Outside it: Limine (vendored in
`tools/limine`), the UEFI firmware and QEMU on the host, and the Rust crates
listed in `Cargo.lock`.

## Repository map

| Path | Role |
|---|---|
| `kernel/` | Monolithic kernel: architecture code, memory, scheduler, VFS, drivers, network, audio, window server |
| `libs/system/abi` | System call numbers and the `#[repr(C)]` structures shared by kernel and apps |
| `libs/system/rt` | App runtime: entry point, heap, threads, files, windows, sockets, HTTP(S), audio, settings; `host.rs` stands in for the kernel in `ochre preview` |
| `libs/system/std-ochre` | Ochre's platform in Rust's standard library, and its targets `<arch>-unknown-ochre` |
| `libs/graphics/alovira-ochre` | Windows, widgets, dialogs, title bars, themes and sounds for programs: connects [Alovira](https://github.com/thirawat27/Alovira) (from crates.io) to the window server. Programs use it under the name `alovira` |
| `libs/graphics/alovira-soft` | Alovira's renderer for the CPU: paints what changed since the last frame |
| `libs/graphics/alovira-virgl` | Lets `wgpu`, and so Alovira's own renderer, draw on a 3D graphics card that QEMU offers through virgl |
| `libs/graphics/virgl` | Translates the shaders for such a card |
| `libs/graphics/gfx` | What the kernel draws with: 64-bit canvas, blending, blur, shadows, pointer shapes, wallpapers to fall back on, software 3D (`g3d`, also for 3D Studio) |
| `libs/graphics/wm` | The window server (package `windowing`): windows, focus, input, animations, the lock, composing. What it needs of the system comes through a trait, `Host`; tested on the host |
| `libs/graphics/text` | Glyph rasterizer (TrueType and CFF outlines read on demand), font fallback (Latin/Greek/Cyrillic, Thai, CJK loaded on first use), Thai shaping; for the kernel's own screens |
| `libs/graphics/image` | PNG (8/16-bit, interlaced), JPEG, GIF and BMP decoders, PNG encoders, scaling |
| `libs/storage/fat` | FAT12/16/32 with long names, formatter, checker/repairer |
| `libs/storage/exfat` | exFAT, reading and writing, formatter, checker that repairs what a sudden end leaves behind; the cache of sectors is that of `fat` |
| `libs/storage/ext4` | ext4 with extents, `metadata_csum`, inline data, quota, clusters, jbd2 journal, checker/repairer, formatter (`format`) |
| `libs/storage/gpt` | GUID partition tables (UEFI specification) and the installer's disk layout |
| `libs/system/libc` | The C library (`libc.a` and the headers in `include/`), written from C11 and POSIX on top of `rt`; see [C.md](C.md) |
| `libs/system/filelock` | Which locks of files stand in the way of which, and who waits for whom: the table behind `FILE_LOCK`, tested on the host |
| `libs/system/cmath` | The C library's mathematics: plain `no_std` functions, tested on the host against its C library |
| `libs/net/tls` | TLS 1.3/1.2 client (rustls with a pure-Rust RustCrypto provider), revocation lists, client certificates; connections between two machines that know each other's key (`pinned.rs`) |
| `libs/net/ip6conf` | What the network says about IPv6: router advertisements, SLAAC, DHCPv6, the choice of a source address |
| `libs/net/peers` | What two machines say to each other, with its limits, and the pairing code; see [PEERS.md](PEERS.md) |
| `libs/system/sha256` | SHA-256 (system file manifest), HMAC and PBKDF2 (passwords) |
| `libs/storage/backup` | `/home` in one `.tar.gz` on another volume and back, in small parts; for the command `backup` and Settings. It goes into a file `.part` that is read again before it gets its name; a file that comes back is made in the private folder `/home/.ochre-restore` first |
| `libs/storage/archive`, `libs/system/pkg` | zip, tar and gzip, with the feature `more` also reading xz, zstd and 7z (programs only, never the kernel), and apps in one file (`.oapp`); App Store packages (`.opk`) and signed repositories |
| `libs/web/web`, `libs/web/js`, `libs/web/browserdata` | The document that the scripts of a page see, the JavaScript engine, history and bookmarks of the Browser. Layout and drawing are Blitz's (`userland/apps/browser/src/page.rs`) |
| `libs/system/permit` | What programs may do only if the user agrees: the rules, the answers, the question |
| `libs/system/keymap` | What the keys type: the codes of PS/2 and virtio keyboards, nine layouts, dead keys, AltGr |
| `libs/system/aml`, `libs/net/usbnet`, `libs/system/usbhid`, `libs/storage/sdcard` | The parts of drivers that need no hardware: ACPI's AML, USB network adapters and input devices, SD cards |
| `userland/` | The programs, one folder each in `desktop`, `shell`, `apps`, `games` and `system`, on Rust's standard library (a workspace of its own): the desktop, Files, Terminal, Browser, ... `userland/system/system` links those of the system into one file, `userland/shell/tools` has the command-line tools |
| `userland/system/selftest`, `userland/shell/usertools` | Programs on `rt` alone, built with the kernel: the self-test, and (`admin`, `passwd`, `chmod`, `chown`, `id`, `whoami`) |
| `userland/system/ctest` | The test of the C library, written in C. A folder with C files and no `Cargo.toml` is built as C |
| `userland/ports/` | Programs from elsewhere as app files |
| `libs/vendor/smoltcp` | smoltcp, the TCP/IP of the kernel, with two changes: see its `OCHRE.md` |
| `userland/vendor/qbnex` | QBNex: the compiler of BASIC, which is a BASIC program itself, and the runner that interprets both. `userland/shell/qb` starts them and connects them with the system; see [BASIC.md](BASIC.md) |
| `tools/ochre` | Build, run and test tool (`ochre`) |
| `tools/hostcmd` | Runs the image tools natively, or through WSL on Windows |
| `tools/boot`, `tools/icons`, `tools/wallpapers`, `tools/sounds` | Generators for the boot artwork, the icon PNGs, the wallpapers and the sounds (Python) |
| `tests/` | Boot test cases and their fixtures |
| `assets/` | Fonts, dictionaries, translations, icons, wallpapers, sounds (packed into the initrd) |
| `assets/source` | The logo and the SVG sources of the icons |

The crates in `libs` are `no_std` (+ `alloc`), except `alovira-ochre`, `alovira-soft`,
`alovira-virgl` and `virgl`.
They depend on each other only like this: `alovira-ochre → alovira-soft, alovira-virgl, rt, abi,
archive, image, pkg`, `alovira-virgl → virgl, rt, abi`, `rt → abi, tls, archive, permit`,
`libc → rt, abi, cmath`, `pkg → archive, sha256`, `web → js`,
`peers → sha256`, `js → cmath`, `wm → gfx, text, image, abi`, `text → gfx`, `gfx → abi`. The file system and image
libraries know nothing about the kernel; the kernel adapts them (`kernel/src/fs`).

## Boot

Limine (protocol revision 3) loads `kernel` and `initrd.tar` and hands over the
higher-half direct map, the memory map, the framebuffer, RSDP or device tree, the
modules and the other CPUs (`kernel/src/boot/limine.rs`).

`kmain` (`kernel/src/main.rs`) then sets up, in order: console and log ring, frame
allocator, heap, kernel page tables (W^X per section), architecture (GDT/IDT/APIC or
VBAR/GIC), timers, ACPI or device tree, PCI and drivers, the VFS mounts, the scheduler,
the other CPUs, the window server, and finally `init`: the self-test, then the desktop
(or, with the `recovery` boot entry, the Repair & Recovery app; with `install`, the installer;
in text mode, the terminals below).

**Text mode** (`kernel/src/textmode.rs`): with `mode=text` on the kernel command line, with `text`
in `/home/.ochre/mode` (what `admin mode text` writes) or where there is no screen, the window server
does not start. The kernel gives the screen, the keys and the serial port as `/dev/screen`,
`/dev/keys` and `/dev/serial`, only for root, and keeps the program `console` running
(`userland/shell/terminal/src/console.rs`): six terminals on Alt+F1 to Alt+F6 on the screen, and one of
80 x 24 on the serial port with `serial` on the command line. Each runs `login`, which asks for a
password if the user has one, and then the shell `sh`. A program that ends too often gives way to
the desktop; `admin mode desktop -n` goes there at once.

**Services** (`kernel/src/services.rs`): after the self-test the kernel keeps the program `services`
running, which starts and watches the programs that need no screen, and it lets it end them before
the power goes off. See [SERVICES.md](SERVICES.md). One of them, `peer`, connects this machine with
others; it is off at first. See [PEERS.md](PEERS.md).

The boot menu (press a key within 2 s) offers verbose, safe mode (one CPU),
recovery, text mode, the drivers of Linux ([DRIVERS.md](DRIVERS.md)) and, on the boot medium only,
install. `ochre` writes the Limine configuration
(`tools/ochre/src/image.rs`).

**Installing** (`userland/desktop/installer`): the kernel lists whole disks (`DISK_LIST`: size,
removable, *boot* = the disk Limine loaded the kernel from by its GPT disk GUID or MBR
signature, or one holding the boot volume, *mounted*) and gives root raw access to a disk
that is neither (`DISK_OPEN`, one writer at a time, whole sectors). The installer reads
the kernel and the initrd exactly as Limine loaded them (`BOOT_FILE`) and the boot
loader, its menu (without the install entry) and artwork from `/sys/boot`, checks
everything it can before the first write, then writes a GPT (`libs/storage/gpt`), formats a
FAT32 EFI system partition (`OCHRE BOOT`; 1 GiB, or 256 MiB on disks under 4 GiB), copies and reads back the files, and
formats the rest as ext4 (`OCHRE HOME`, `ext4::format`). At the next start the boot volume
is recognised and mounted on `/boot`, and the ext4 volume becomes `/home`. Only UEFI starts an
installed disk; there is no legacy BIOS boot code on it.

**A system without the desktop.** There are two system images. The whole one (`boot/initrd.tar`) has the
programs of the desktop in `/sys/system` and the shell and the tools in `/sys/shell`. The text-only one
(`boot/text.tar`) is made out of it by leaving out what `/sys/desktop.txt` lists (`pkg::image::text_only`):
the programs, icons, sounds, wallpapers, the dictionaries, the handbook and the large font. The kernel is the
same and starts in the text mode if there is no `/sys/system`. The installer writes one of the two, and
the boot menu names it; `ochre build` makes both, and `--text` boots the smaller one.
On an installed system the boot partition is mounted on `/boot`, only for root. `admin desktop install`
(`userland/desktop/installer/src/command.rs`) takes the whole image from the install medium, a folder, an
`.iso` file or a web address. A signed description beside it (`desktop.txt`, `desktop.sig`) has its
size, its SHA-256 and that of the kernel it was built with, which has to be the running one. The image
is written to a new file, read back, renamed, and only then does the boot menu change, with a second
complete menu in place while it does (`esp.rs`): a stop at any time leaves a system that starts.
`admin desktop remove` is the way back: it makes the text-only image from the running one, changes the menu
and deletes the whole image. Files in `/home` stay. A desktop of another build is refused: a
new kernel comes only with an update.

**Updates** (`userland/desktop/installer/src/{update,esp}.rs`, `libs/system/pkg/src/update.rs`). A release has
for each processor the kernel, the whole and the text-only image, each packed with gzip, and a description
`update-<arch>.txt`: version, processor, the oldest version it can be installed over, sizes and SHA-256 of
every part packed and unpacked, and notes in both languages. Its last line is an Ed25519 signature of all
the others. `update` reads it from a fixed address, that of the latest release on GitHub, and sends nothing
but the request. It counts only with a signature of a key in `/sys/update` (from `assets/update`; an image
that was not built for a release has also `development.pub`, the key of the computer that built it), for the
own processor and with a higher version, so an old release cannot be offered again. Versions compare as
semantic versions, and those before a release (`1.0.0-rc.1`) are not offered. The parts are downloaded to
`/home` and checked before anything changes. A place other than GitHub can be named (`update install PLACE`);
that needs the same signature, so nothing has to keep a user from it.

The boot partition has two places, `boot/` and `boot/second/`, each for a kernel and an image. `slot=` on the
kernel command line tells which one runs, `previous=` and `newer=` the version of the other. An update goes
into the place that does not run, is read back and compared with the signed sum, and then the boot menu
changes, with a second complete menu in place while it does. The old version stays as the last entry,
*Previous version*. `update back` turns this around without the network. On a small boot partition the
version before the running one goes first; if that is not enough, the update is refused and nothing changes.
After the first start that keeps the desktop or the terminal running for 30 seconds the service `update` takes
the mark `boot/trial.txt` away and removes left-overs; until then no other update is installed.

The boot loader has no way to notice that a version did not start, so there is **no automatic way back**: the
user presses a key within two seconds and chooses *Previous version*. The boot loader itself and its picture
are not updated. The menu comes with the version: changes made to it by hand are gone after an update.
`/home` belongs to both versions. Settings that a version does not know are ignored, and those that are missing
have their usual value; a release that changes files in `/home` so that the version before cannot read them
has to say so in its notes.

What the signature is good for: nobody without the key can make a system install something, not on the network,
not on the server, and not as an ordinary user. What it does not help against: a stolen key, a signed version
with a fault, a server that hides a new version, and somebody who has root's rights or the disk in hand.

## Hardware abstraction

Architecture code sits behind small traits in `kernel/src/hal.rs` (`Cpu`, `Mmu`,
`Timer`, `IrqController`, `Context`, `Platform`), one implementation per architecture:

| | x86_64 (`arch/x86_64`) | AArch64 (`arch/aarch64`) |
|---|---|---|
| Interrupts | xAPIC + IOAPIC, MSI / MSI-X | GICv3 or GICv2, legacy INTx for PCI |
| Timer | TSC (calibrated), LAPIC timer | generic timer |
| System calls | `syscall` / `sysret` | `svc #0` |
| Per-CPU data | `gs` base | `tpidr_el1` |
| Power | ACPI S5, reset | PSCI |
| Protection | NX, SMEP, SMAP, UMIP | PXN, UXN, PAN, WXN |
| Platform discovery | ACPI | ACPI or device tree (`dtb.rs`, AArch64 only) |

The four-level page-table walker is shared (`kernel/src/mm/paging.rs`).

## Memory

- **Frames** (`mm/frame.rs`): a bitmap over the usable memory map.
- **Heap** (`mm/heap.rs`): per-CPU slab caches in front of a multi-region allocator, which begins
  with 16 MiB and grows by as much. Blocks of 256 KiB and more (pictures, files) are frames of
  their own and go back when they are freed.
- **Kernel virtual area** (`mm/kvm.rs`, from `0xffff_c000_0000_0000`): guard-paged kernel
  stacks, MMIO, window buffers.
- **User address spaces** (`mm/vmm.rs`): areas (`Vma`) are anonymous (zero-filled on
  first touch) or shared (window buffers). Every page is writable or executable, never
  both. `munmap` and `mprotect` act on exactly the pages they name, splitting areas;
  lengths are checked for overflow before any arithmetic.
  `munmap` first makes the entries invalid, then lets the processors that have this address
  space loaded forget them, and only then gives the pages back. On x86 that is an interrupt to
  exactly those processors, so none for a program that runs on one; ARM does it in hardware. If
  a processor does not answer within seconds the pages are never used again (a line in the log).
  The last page of user space stays empty.
- **User memory access** (`mm/user.rs`): the kernel never dereferences a user pointer.
  Each page is checked against the areas, faulted in if needed, translated and copied
  through the direct map; SMAP/PAN stay on. A bad pointer is `EFAULT` and kills the
  caller; a string that is not UTF-8 or too long is `EINVAL` and does not.

User layout (`libs/system/abi`, `layout`): programs from `0x40_0000`, `mmap` area from
`0x1000_0000_0000`, stacks below `0x7fff_ff00_0000`, user space ends at
`0x8000_0000_0000`.

## Processes and scheduling

- `kernel/src/proc.rs`: processes own an address space, file descriptors (up to 256:
  files, sockets, pipes, audio streams), a working directory and threads. A reaper
  thread finalises exited processes: descriptors, windows, timers, audio streams and
  futex state are released there.
- `kernel/src/sched.rs`: preemptive, a run queue per CPU (high / normal), a boost for
  the focused app and input wake-ups, wake-up IPIs and work stealing. Wait queues, a
  sleeping mutex, timed sleeps (deadlines saturate instead of overflowing). The tick (1000 Hz) runs
  only on a CPU that has a thread to run. One without sleeps until an interrupt, at most a second;
  the first CPU until the next timed sleep ends. A busy CPU with more threads waiting wakes one.
- `kernel/src/futex.rs`: futexes keyed by (pid, address), dropped when the process ends.
- `kernel/src/pipe.rs`: 64 KiB pipes with end-of-file and broken-pipe semantics.
- `kernel/src/poll.rs`: `POLL` over pipes, sockets, files and audio streams (POSIX event
  values). Pipes and the network thread call `poll::notify` on every change; pollers
  re-check under the wait-queue lock, so no change is missed. Up to 256 entries; a signal
  ends the wait with `EINTR`.
- A crashing app (fault or Rust panic) is ended, with a notification and a report in
  `/home/logs`; the rest of the system continues (`kernel/src/recovery.rs`).
- A kernel panic (`kernel/src/panic.rs`) stops all processors, shows the reason and restarts the
  system after 10 s; after three in a row (each within 5 minutes of its start) it stays halted.
  The end of the log stays in 32 KiB of memory that nobody else gets (`kernel/src/kept.rs`), and
  the next start writes it to `/home/logs/crash-<time>-kernel.txt`. After a power cut, or if the
  memory map has changed, there is no report. The word `restart=off` on the kernel command line
  turns the restart off. Every processor watches that the next one goes on handling its timer: one
  that hangs for 20 s with interrupts off is a panic too (with one processor nobody watches).
- `kernel/src/signal.rs`: POSIX signals (the usual numbering). Handlers and pending
  signals per process, a blocked set per thread. Delivery happens on the way back
  to user mode: registers and FPU state go into a frame on the user stack and the
  handler returns through a restorer stub in `rt` that calls `SIG_RETURN`, which
  validates the frame (magic, user addresses only, privileged bits forced to user
  values, MXCSR masked). A CPU fault becomes `SEGV`/`ILL`/`FPE` when the process
  handles it; otherwise, or when it faults again inside that handler, the process
  ends with a crash report. `SLEEP` and `WAIT` end early with `EINTR`. Stop
  signals are not supported (`ENOSYS`). Ctrl+C in the Terminal sends `SIGINT`.
- `kernel/src/acpi_ns.rs` with `libs/system/aml`: the ACPI namespace. At start the DSDT and
  SSDTs are loaded by the AML interpreter (bounded: a step budget, a nesting limit and size
  limits, so a broken table gives an error). It supplies `\_S5` and runs `\_PTS` for
  power-off, finds power buttons, batteries, AC adapters, lids and Generic Event Devices,
  and answers `POWER_INFO`. Power-button interrupts (the SCI fixed event on x86, the GED
  interrupt on hardware-reduced ARM) only set a flag; a kernel thread runs `_EVT` and
  shuts down cleanly. A level-triggered GED interrupt stays masked until `_EVT` served it.
- `kernel/src/shm.rs`: shared memory objects (`SHM_CREATE`, a set of zeroed frames held
  by descriptors and mappings, freed when the last goes) and `MMAP_FD` (an object is
  mapped shared; a file is copied into a private area, except a large one of `/sys` that is only
  read: its pages in the initrd are mapped, so the fonts are in memory once for all programs).
- `kernel/src/local.rs`: local stream sockets. A connection is two pipes, so end of file,
  `EPIPE`, non-blocking mode, `POLL` and `EINTR` behave as on pipes. Names (at most 108
  bytes) live in a kernel table, not in the file system, and are freed when the listener
  closes. `LOCAL_PEER` gives the pid at the other end.
- `kernel/src/pty.rs`: pseudo-terminals. Keys written to the master pass the line
  discipline (canonical editing, echo, Ctrl+C/Ctrl+\ as signals to the foreground
  process, Ctrl+D as an end of file kept at its place in the input); the slave's output
  gets CR LF. Raw mode, a window size (`SIGWINCH`), and `SIGHUP` to the foreground
  process when the master closes. The Terminal app runs every program on one.

## System call interface

Defined once in `libs/system/abi` and used verbatim by both sides. x86_64: `syscall`, number in
`rax`, arguments in `rdi rsi rdx r10 r8 r9`. AArch64: `svc #0`, number in `x8`, arguments
in `x0..x5`. Results are `isize`; negative values are `-errno`. Dispatch is in
`kernel/src/syscall.rs`, with the window, network and audio groups delegated to their
subsystems.

| Group | Calls |
|---|---|
| process | `EXIT` 1, `SPAWN` 2, `KILL` 3, `WAIT` 4, `GETPID` 5, `YIELD` 6, `SLEEP` 7, `THREAD_CREATE` 8, `THREAD_EXIT` 9, `PS` 10, `FUTEX_WAIT` 11, `FUTEX_WAKE` 12, `GETARGS` 13, `GETTID` 14, `PROC_FLAGS` 15, `SPAWN_EX` 16, `SIG_ACTION` 17, `SIG_MASK` 18, `SIG_RETURN` 19, `PROGRAM_FILE` 156, `GETENV` 158 |
| memory | `MMAP` 20, `MUNMAP` 21, `MPROTECT` 22 |
| files | `OPEN` 30, `READ` 31, `WRITE` 32, `CLOSE` 33, `SEEK` 34, `READDIR` 35, `MKDIR` 36, `UNLINK` 37, `RENAME` 38, `STAT` 39, `FSYNC` 40, `MOUNTS` 41, `PIPE` 42, `DUP2` 43, `POLL` 44, `DUP` 45, `FCNTL` 46, `FTRUNCATE` 47, `FSTAT` 48, `CHDIR` 49, and `GETCWD` 105, `SYMLINK` 106, `READLINK` 107, `LSTAT` 108, `SHM_CREATE` 109, `MMAP_FD` 110, `DISK_SPACE` 157, `FILE_INFO` 200, `FD_INFO` 201, `SET_TIMES` 202, `FD_SET_TIMES` 203, `LINK` 204, `FILE_LOCK` 205 |
| local sockets, terminals | `LOCAL_LISTEN` 111, `LOCAL_CONNECT` 112, `LOCAL_ACCEPT` 113, `SOCKETPAIR` 114, `LOCAL_PEER` 115, `PTY_OPEN` 116, `PTY_CTL` 117 |
| users | `GETUID` 118, `GETGID` 119, `SETUID` 120, `SETGID` 121, `CHMOD` 122, `CHOWN` 123, `ELEVATE` 124, `PASSWD` 125, `USER_NAME` 126, `GROUP_NAME` 127 |
| power | `POWER_INFO` 130 |
| permissions | `ACT_FOR` 180, `PERMISSION` 181 |
| windows | `WIN_CREATE` 50 … `LOCK_SCREEN` 69 (windows, clipboard, screen, timers, notifications), `WIN_GLASS` 150 … `WIN_HEADER` 155, `DRAG_START` 230, `DRAG_ANSWER` 231, `DRAG_TAKE` 232, `PRESS_KEY` 233 |
| network | `SOCKET` 70 … `NET_INFO6` 78, `NET_BIND` 140 … `NET_SHUTDOWN` 147 |
| audio | `AUDIO_OPEN` 80 … `AUDIO_VOLUME` 83 |
| disks | `DISK_LIST` 131, `DISK_OPEN` 132, `BOOT_FILE` 133 |
| 3D | `GPU_OPEN` 160 … `GPU_COPY` 164 |
| system | `TIME` 90 … `BOOT_MODE` 103 (time, uptime, info, power, log, settings, CPU statistics, random, disk check), `SIG_SEND` 104, `ITIMER` 206 |

Environment variables go to a new process with `SPAWN_EX` when the flag `spawn::ENV` is set
(the block is then a `SpawnEnv`), as UTF-8 text of `NAME=value` with a NUL after each, 32 KiB
at most. The kernel hands on nothing by itself: a process that was given none gets `ENOENT`
from `GETENV` and uses its defaults. Rust's `Command` always passes its variables on. With
`spawn::AS` (the block is a `SpawnAs`) root starts the program as another user and group.

A TCP socket has 96 KiB of buffers from the start, and so has each place in the queue of a listener:
16 usually (1.5 MiB), 64 at most (6 MiB). All of them together get an eighth of the memory, 128 MiB
at most; past that `SOCKET`, `NET_LISTEN` and `NET_ACCEPT` give `ENOMEM`. A client that finds the
queue full gets no answer, and asks again after a second or so. A descriptor costs 16 bytes, once the table has grown to it.

Only root may listen on local names that begin with `ochre.` (`EPERM`).

`DISK_SPACE` tells the size and the free space of the file system behind a path (`EINVAL` for
`/`, `/sys` and `/tmp`, which are not on a disk).

The C library (`libs/system/libc`, details in [C.md](C.md)) maps POSIX onto these calls:
`open` flags to `OPEN` flags (mode bits through `CHMOD` after creating), `posix_spawn`
to `SPAWN_EX` (descriptors 0..2 and the working directory; there is no `fork`),
`waitpid` statuses from exit codes (`-signal` and `-(100 + fault)` become
`WIFSIGNALED`), `sigaction` to `SIG_ACTION` with `rt`'s restorer, streams on
`READ`/`WRITE` (or the kernel log when a program has no descriptor 1). It is written in
Rust (C variadic functions such as `printf` are stable Rust since 1.99) and reads
`long double` arguments by the ABI's rules (x87 80-bit on x86_64, binary128 on AArch64).

Structures copied to user space have no hidden padding (every byte is a named field;
`libs/system/abi` tests check the sizes), so no kernel memory leaks through them.

Users and permissions (`kernel/src/users.rs`): every process has a uid and gid,
inherited by its children; the kernel starts the desktop as `user` (uid 1000) and the boot
self-test and boot-menu recovery as root. File permission checks happen at the system-call
layer (`fs::*_as`): directories on a path must be searchable, opening needs read/write
permission, creating, removing and renaming need write permission on the directory, and in a
sticky directory (`/tmp`, `/home`) only an entry's owner may remove or rename it. Running a
program needs an execute bit (root too). Root passes every other check. Signals and kills
go only to one's own processes unless root. `CHOWN` is root-only, `CHMOD` owner-only.
What the system believes without asking is in `/home/.ochre` (`kernel/src/fs/private.rs`):
accounts, names of groups, the mode to start in, root's services. The folder is made before the
first program runs, for root only; at every start, foreign files in it, or the whole folder if it
is not root's, are renamed to `<name>.aside-<number>` with a line in the log, and only files of
root that nobody else may write are read. On a FAT `/home`, which has no owners, none of it counts.
Passwords (PBKDF2-HMAC-SHA256, root-only `/home/.ochre/passwd`) are needed only to become
root (`ELEVATE`, used by `admin`); a wrong one costs a second. `useradd` and the like
(`userland/shell/tools/src/accounts.rs`) change that file as root, writing it new and renaming it.
Groups made by `groupadd` have their names in `/home/.ochre/groups` (`name:gid`); every other
account is in the group with its own number, and nobody is in more than one. The kernel's own file calls are
unchecked; what it creates in `/home` belongs to the desktop's account.

**Reset**: the system itself is read-only, so `/home` is all that has to go to have it as after the
installation. `RESET` (root, or an administrator in person with the password) writes the wish to
`/home/.ochre/reset`; the next start empties the volume in `kernel/src/fs/ext4.rs` before it is
mounted, `.ochre` after everything else and the wish last, so that a power cut on the way is made up
for. Only the language stays. The blocks are given back, not overwritten: this does not make old
files unreadable for somebody who examines the disk.

### Asking the user

The user is asked when a program first does something that concerns the whole computer. The rules
and the answers are in `libs/system/permit`, which has the tests; `kernel/src/permission.rs`
connects them to processes, files and windows. The kernel decides, the desktop shows the question
(`userland/desktop/desktop/src/ask.rs`), and Settings (*Program permissions*) changes the answers.

| Kind | Calls |
|---|---|
| pictures of the screen | `SCREEN_CAPTURE`, `SCREEN_PART` |
| settings | `CONFIG_SET` except the volume, `SET_TIME`, a new wallpaper (`WM_CONFIG`) |
| power | `SHUTDOWN`, `REBOOT` |
| other programs | `KILL`, `SIG_SEND` except signal 0, closing a window of somebody else, a terminal's `SET_FG`; not for what the program started itself |
| notifications | `NOTIFY_LIST`, `NOTIFY_CLEAR` of what others have posted |
| typing into other programs | `PRESS_KEY` |

Left out, and why: the clipboard (every *Paste* needs it, so everybody would say yes without
reading), the titles of windows and the list of processes (the Task Manager and tools need them, and
they hold little), the kernel log, locking the screen (does no harm), network, sound and the 3D card
(ordinary use). Pictures of single windows, unlocking and starting the action of a notification
were for the desktop only already; accounts and disks need root.

Two system calls make up input. `wm::PASTE`, which only the desktop has, presses Ctrl+V in a
window. `PRESS_KEY` is for a keyboard on the screen (`keys`). It
presses one key in the window that has the focus and cannot choose another one. Nobody can answer a
question or unlock the screen with it (`EBUSY`), it starts no shortcut of the system, a program that
acts for itself cannot reach a window of another account, and a sandbox refuses it.

**Who asks.** A thread acts for a *chain* of files: the program, whoever started it, and so on.
Files in `/sys` add nothing to the chain, because nobody can change them; they do what they do for
whoever started them. So a program gains nothing by starting `shot` or `kill`, and the same tools are
free for the user, whose chain is empty. Everybody in the chain needs a yes, and one no is enough:
otherwise a refused program would only have to start one that was allowed. The action of a
notification runs for its poster.

A file is its resolved path and the SHA-256 of what was in it at the start. The path alone would let
another file take over the answer, the sum alone would forget it when a file moves, and neither needs
a signature. When the file has changed, the question comes again and says so, and the new answer
replaces the old one. The sum costs time, so it is only made when an answer or a question needs it,
from the inode that was started. That is only possible while size and time of the file show every
change: a file that is younger than five seconds, or on a file system that does not keep the time (all
but ext4), is read as a whole at the start, and the program is loaded from those same bytes. A file that
was changed while it ran matches no answer.

A script counts as itself. Its interpreter says so with `ACT_FOR(path, text)` before it runs the
script; that call only ever adds to the chain, so it needs no permission. `sh` does it for files with
commands and for the file that it reads at its start, also when an alias from there is typed later;
`wasm` for the module, `qb` for its script. What is typed at a prompt is the user.

**The question.** It is a window with the flag `ASK`, which only the desktop gets, and only while the
kernel waits for an answer. It covers the screen above everything but the lock screen, and while
it is there no other window gets a key or a click. *Don't allow* has the focus, and nothing counts
until a second has passed without a key or a click, so that nobody answers by accident. Tab and then
Space or Enter allows, Esc refuses. The name of the program is shown together with its path, since a
program chooses its name itself.

There is one question at a time; others wait for it. The thread waits without a lock. When a signal
comes (`EINTR`), the program ends or the desktop is gone, the question goes away and the answer is no,
but nobody has said it, so the next attempt asks again. An answer of the user is kept for good: a
refused program gets `EPERM` without another question until Settings changes it.

**Without a desktop** nobody can be asked. What the user types at a text console and waits for is
allowed: the shell starts it with `spawn::TYPED`, which counts only for a shell that acts for nobody,
and only as long as that process lives. Everything else, such as a service with a program that is not
of the system, gets `EPERM` and a line in the log. At the desktop the flag has no meaning, because
there the question can be asked.

**The answers** are in `/home/.ochre/permissions`, for each user, which only root can write. On a FAT
`/home`, which has no owners, they last until the restart. Only somebody who acts for nobody, at the
desktop or as root, may read or change them (`PERMISSION`). The switch *Programs have to ask* allows
everything, as it was before; the answers stay in the file for when it is on again.

What this does not do: programs of one user share the files of that user. One could write
`settings.ini`, which counts from the next start on, or the file that the shell reads at its start,
which is asked about as that file. Whoever is root can change the answers. A sandbox is for programs
that should not see the files either.

Sandboxes (`kernel/src/sandbox.rs`): with `SANDBOX` a process gives up everything but a list of
folders and files (to read, or to change too) and, if allowed, the network and windows with
sound. What it starts inherits that, and a second call can only take more away. Paths are
compared where a path has been followed to its end, so symbolic links do not lead out, and
outside a missing file is refused like an existing one. In a sandbox a process sees and signals only processes of
the same one; accounts, disks, settings, power and pictures of the screen are refused by the
number of the system call. `contain` starts any program in one, `wasm` puts itself in one.
What a sandbox does not limit: memory, processor time and space on the disk, and descriptors
that were open before.

## File systems

A small VFS (`kernel/src/fs/mod.rs`) with mount points. Paths are lexical (`..` resolved
textually); symbolic links are followed during lookup (at most 40, then `ELOOP`), and the VFS
never calls into a file system while holding its mount-table spin lock.

| Mount | Contents |
|---|---|
| `/sys` | read-only initrd (tar): `system` (the programs in one file), `apps/` (links to it, and programs of their own), fonts, dictionaries, translations, icons, wallpapers, sounds, the built-in package repository, `manifest.txt` |
| `/home` | ext4 volume labelled `OCHRE HOME` on a fixed disk (RAM-backed if there is none) |
| `/usb` | FAT32, exFAT or ext4 on removable USB storage, mounted and unmounted on hot-plug |
| `/tmp` | RAM file system |
| `/proc` | what the kernel knows, as text (`fs/procfs.rs`): `version`, `cmdline`, `uptime`, `meminfo`, `cpuinfo`, `loadavg` (what is ready to run now, not an average), `stat`, `mounts`, `filesystems`, `sockets` (a line `kind state local remote pid` for each network socket of the reader's own processes, of all for root), and for each process `cmdline`, `comm`, `status`, `environ`, `maps`, `cwd`, `exe`, `fd` (links to what is open; only for the owner and root) |
| `/dev` | `null`, `zero`, `full`, `random`, `urandom`, and `speaker` on x86_64 (`fs/devfs.rs`) |

Partitions (MBR or GPT) are probed by content: an ext4 superblock first, then a FAT boot
sector.

- **ext4** (`libs/storage/ext4`, adapted in `kernel/src/fs/ext4.rs`): extent trees of any depth,
  64bit, flex_bg, sparse_super, `metadata_csum`; htree folders are read linearly and
  turned into linear folders on first change. Writes are jbd2 transactions in ordered
  mode: the flusher syncs every 3 s, the journal is replayed at mount, and a volume with
  recorded errors is checked and repaired before it is mounted. Small files and folders
  stay in their inodes (`inline_data`) until they grow. Every written inode record charges
  its difference to the quota files in the same transaction (`quota.rs`; limits are not
  enforced). With `bigalloc` blocks are allocated and freed in clusters, which extents of a
  file may share. Encrypted files and folders are refused and left as they are; the others
  on the volume work. Volumes with features the crate does not support, and those whose
  journal holds fast commits, are mounted read-only.
- The ext4 check (`check.rs`) works on a copy in memory and writes nothing if damage remains
  that a repair could make worse. It restores the superblock, the group descriptors and the
  journal's inode from their copies, makes the copies, the journal's superblock and the quota
  files anew, and fills missing folder blocks.
- **exFAT** (`libs/storage/exfat`, mounted by the same `kernel/src/fs/fat.rs`): from the published
  specification; sectors of 512 to 4096 bytes, clusters of up to 32 MB, entries of other systems
  stay with their file. A volume that was not unmounted cleanly is checked at mount: the map of
  clusters is made right, half-written entries are mended, contents that lost their name become
  `lost-<number>` in the root. Not supported: TexFAT (two FATs)
- **FAT** (`libs/storage/fat`, `kernel/src/fs/fat.rs`): FAT12/16/32 with long names, a
  write-back cache and the "in use" mark; a volume that was not unmounted cleanly is
  checked and repaired at mount.
- The **Repair & Recovery** app checks and repairs volumes (`DISK_CHECK`), verifies
  `/sys` against the SHA-256 manifest, resets settings and shows crash reports.

## Drivers

PCI via ECAM (ACPI MCFG or device tree), MSI/MSI-X on x86, INTx through the GIC on ARM.
A device whose interrupt cannot be set up is polled.

| Area | Drivers (`kernel/src/drivers`) |
|---|---|
| Storage | virtio-blk, virtio-scsi (disks are looked for at boot; sectors of 512 bytes), AHCI, NVMe, parallel ATA / IDE (PIO, LBA28/48, x86 I/O ports), USB mass storage, SD cards in SD host controllers (`sdhci.rs`: programmed I/O, card detect and removal polled, standard and high capacity; removable, so a FAT card mounts on `/usb`); every request is range-checked by the block layer (`block::in_range`), and each disk is probed with out-of-range reads when it is registered |
| USB | xHCI, hubs (nested), HID keyboard / mouse / tablet (report-descriptor driven), network adapters (CDC-ECM and RNDIS, i.e. phone tethering; framing in the host-tested `libs/net/usbnet`), hot-plug |
| Input | PS/2, virtio-input, USB HID |
| Display | virtio-gpu (2D, hardware cursor, mode setting; 3D for programs where the host offers virgl, `virtio/gpu3d.rs`), Bochs/QEMU standard VGA (mode setting), VMware SVGA (mode setting), or the firmware framebuffer |
| Network | Intel e1000 and igb (82576; I350 and I210 are not tried), Realtek RTL8139 and RTL8168/8111, virtio-net, USB (CDC-ECM, RNDIS); TCP/IP by smoltcp (DHCP, DNS, TCP, UDP, ICMP, SNTP), IPv6 configured by `libs/net/ip6conf` (SLAAC, DHCPv6). One card is in use: the first with a link; the others are spares that take over when it is unplugged or has had no link for 3 s (`net/device.rs`); a change of card starts a new interface (sockets closed, DHCP again) |
| Audio | Intel HDA, AC'97 and Sound Blaster 16 (x86), virtio-sound; a mixer thread resamples and mixes up to 16 streams. The PC speaker (x86) sounds single tones through `/dev/speaker` |
| Entropy | virtio-rng: 64 bytes at start-up, 32 more every minute, mixed into the ChaCha20 generator's key (`random::add_seed`: combined with the secret key and run through ChaCha20, so a device's bytes can add but never weaken); besides it the generator uses RDSEED/RDRAND or RNDR, timer jitter and interrupt timestamps |
| Guest integration | VirtualBox VMMDev (`vbox.rs`): absolute mouse and display-size hints from the host; QEMU has no VMMDev, so it is untested |

## Window server

The compositor counts its work (`WM_STATS`: frames, time composing, of it the time
converting to the display format and handing frames over, pixels, areas a window hid);
Task Manager shows frames per second and milliseconds per frame. For each damaged
rectangle it starts at the topmost opaque window that covers it (no wallpaper or windows
under it are drawn). Pixels are converted to the display's 32-bit format with SSE2/NEON.

It is a library, `libs/graphics/wm`, that knows nothing about the kernel: time, input, the settings,
files, events for programs, the memory of windows and the display come through the trait `Host`. The
kernel runs it on a thread (`kernel/src/wm`) and keeps the system calls: it copies what their
pointers point to, checks permissions, hands the rest over as a `Request`, and copies the `Answer`
back once the lock of the window server is free again. Apps create windows (`WIN_CREATE`),
draw into a shared 64-bit-per-pixel buffer (its address space is for the whole screen if the window
can grow, its memory only for the size it has or had) and call `WIN_PRESENT` for the changed
rectangle; the compositor redraws damaged areas at up to 60 Hz, only while something
changes. Application rectangles are clipped with saturating arithmetic; window sizes
are clamped to 4096 pixels per side; a process has at most 64 timers.

| File | Role |
|---|---|
| `kernel/src/wm/mod.rs` | the thread, system calls and their checks, notifications, clipboard, timers, the screen for a panic |
| `kernel/src/wm/host.rs` | the kernel as the `Host`; the memory of windows, mapped for the program and the kernel |
| `kernel/src/wm/display.rs` | what a display offers (its outputs, showing a picture, the size, the pointer); the firmware framebuffer; dithering to the scan-out format |
| `libs/graphics/wm/src/lib.rs` | `Host`, a window, a screen and its damage, the loop (`Wm::turn`) |
| `serve.rs` | what programs ask for, and whose window it has to be |
| `windows.rs`, `layout.rs` | opening, closing, layers, focus, moving, sizing, snapping; the settings, the screens, the room beside the bar |
| `input.rs`, `compose.rs` | pointer and keys; drawing the picture |
| `draw.rs` | where the buttons of a title bar are, the pointer |
| `anim.rs` | 3D open / close / minimise transitions |
| `libs/graphics/gfx/src/screens.rs` | where several screens are, and which one a point or a window belongs to (host tests) |
| `wallpaper.rs`, `bootscreen.rs` | wallpapers and the blurred backdrop; boot and power screens |
| `carry.rs`, `libs/graphics/gfx/src/carry.rs` | dragging from one program to another; its rules (host tests) |
| `notify.rs`, `lock.rs`, `shade.rs` | the list of notifications (the kernel holds it); the locked state; brightness and warm colours |

With several outputs (virtio-gpu) the screens stand side by side as one desktop, their upper edges
at y = 0. The main one, with the bar, begins at (0, 0), so a program that knows of one screen only
finds it there; what is left of it has negative places. Each screen has its own size, picture,
wallpaper and damaged areas. When a monitor is plugged in or pulled out, the display's interrupt
handler calls `wm::screens_changed` in the kernel, and the thread of the window server lays the screens out again:
windows stay on their screens, and those whose screen is gone come to the main one. `SCREENS` tells
programs the places, `SCREEN_PART` gives a picture over several screens; `SCREEN_INFO`,
`SCREEN_CAPTURE` and the setting `RESOLUTION` mean the main screen, as before.

**The clipboard** is one text in the window server (`CLIP_SET`, `CLIP_GET`). It tells the desktop when
something was copied (`CLIPBOARD_CHANGED`), and the desktop keeps the last texts for Win+V
(`userland/desktop/desktop/src/clips.rs`): 40 of 64 KiB at most each, 1 MiB together, only in its memory. No
other program can ask for them. A password is copied with the flag `clip::SECRET`
(`rt::win::clip_set_secret`): it can be pasted, but `CLIP_GET` with `clip::SHOWN`, which the list uses,
refuses it, so it never gets there. Password fields copy nothing at all. Versions of Password Vault
and Password Generator without the flag are left out by their names. Who empties the clipboard, as
Password Vault does after 30 s, also takes the text out of the list.

Dragging between programs goes through the window server, because only it knows the window under
the pointer. A program hands it paths or text (256 KiB at most) with `DRAG_START`, which works only
while its own window holds the pressed button. The window under the pointer hears `DRAG_OVER` with
the kind and the place, not with the data, and says with `DRAG_ANSWER` whether it copies, moves or
takes it; the pointer and the label next to it show that. When the button comes up, that window
gets `DROP` and fetches the data once with `DRAG_TAKE`; the source gets `DRAG_END`. Escape, the lock
screen, a question about a permission, the end of one of the windows and a change of the screens end it with `DRAG_LEAVE` and
`DRAG_END`, without a drop. Inside the window that it comes from a drag is ordinary pointer input. Only
paths travel: a sandbox lets its program open no more files than before, and a program in one can
only drag files that it may read. In a program, `alovira::drag` does all this for `Files` and `Text`.

The window server draws no controls. A window's title bar is the top of its own buffer, drawn by
the program (`libs/graphics/alovira-ochre/src/frame.rs`); the server knows where its buttons are, so moving,
sizing and closing work also when the program does not answer. The bar, the sheets, the
notifications and the lock screen are windows of `userland/desktop/desktop`, which gets events for them
(`START_MENU`, `SWITCHER`, `CLIPBOARD_CHANGED`, `WINDOW_MENU`, `WINDOWS_CHANGED`, `NOTIFICATIONS_CHANGED`, `LOCKED`, ...).
While the screen is locked the server shows and serves only the window with `win::LOCK`.

A program describes its window anew for each frame. Alovira turns that into a list of things to
draw, `alovira-soft` paints what is different from the last frame into the window's buffer, and
`alovira-ochre` presents those rectangles. Nothing runs while nothing changes.

If the user has chosen it in Settings (*Display*), or with `OCHRE_DRAW=gpu` in the environment, a
program draws with `alovira-wgpu` instead, where the kernel
hands out a 3D graphics card (`libs/graphics/alovira-ochre/src/painter.rs`). A thread opens the card and
draws a test picture on it while the processor draws the first frames. Each picture comes back into
memory that the card and the program share, and what has changed goes into the window's buffer.
After any error the processor goes on with the same frame. The card is not the default because the
whole picture comes back each time: it is much faster when everything changes, but much slower for
the small changes that are most of what programs draw.

Colour is `0xAAAA_RRRR_GGGG_BBBB` (16 bits per channel, straight alpha) everywhere;
only the final step to the display reduces depth, with 4×4 ordered dithering.

## Networking and HTTPS

`kernel/src/net` runs smoltcp in a thread and exposes sockets as descriptors. What the machine
sends to itself (127.0.0.1, `::1`, its own addresses) goes around in memory and never reaches the
card, but there has to be one. In user
space, `rt::http` speaks HTTP/1.1 (redirects, `Content-Length`, chunked, gzip, deflate, brotli,
connections that are used again, and cookies and a cache for a client that wants them; bodies
are capped at 16 MiB and every size from the server is checked before arithmetic) and
`rt::net::tls_connect` runs `libs/net/tls` over a socket. Certificates are always
verified against Mozilla's roots plus `*.pem` / `*.crt` in `/sys/certs` and
`/home/certs`.

**Sessions** are resumed (TLS 1.3 tickets, TLS 1.2 where the server offers it). They are in the
memory of the process, at most 8 for each of 32 host names, and never used for another name, with
another client certificate or after the certificates were read anew. So programs with several
connections gain (the Browser, the Store); a single `curl` does not, nor does `http get`, which
reads the certificates every time.

**Revocation** has two parts:

- Lists (`*.crl`, PEM or DER) in the two folders always count, for the whole chain: what one names
  is refused. What no list speaks of passes, and a list counts after its end, too.
- A request can ask for a check (`Request::check_revoked`, `curl --check-revoked`): before it goes
  out, the list that the server's certificate names is fetched over plain HTTP and its signature
  and dates are checked. No answer, an old, damaged or foreign list, or a certificate that names
  none: the request fails (`RevocationUnknown`). A certificate for 7 days or less that names no list
  passes, as authorities do not list those. The authorities between are not asked about.

It is not done unasked because it tells the authority that someone here visits one of the hosts of
that list, and costs a download. Stapled OCSP answers are not looked at: rustls does not check them,
the large authorities have given OCSP up, and who has stolen a key would not staple.

**Client certificates** (`rt::net::Identity`, `Request::identity`, `curl --cert`): RSA, ECDSA with
P-256 or P-384 and Ed25519, keys in PEM without a password. Only a request that names one can show
it. Such requests have connections and sessions of their own, leave the cache out, need `https`,
and lose the certificate when they are redirected to another server.

**IPv6** is configured by `libs/net/ip6conf`, which sees the frames before smoltcp does and has no
socket or clock, so it is tested on the host. It knows up to 4 routers (the best preference wins, the
one in use stays among equals), 8 prefixes, of which 4 become addresses, one address from a DHCPv6
server if a router sets the M flag, and name servers from DHCPv6 (also with the O flag alone) and
from the routers. All of it ends with its lifetime; a prefix cannot be cut below two hours by an
advertisement. Without a router it asks again, ever less often. TCP connections and datagrams start
from the address that RFC 6724 prefers: not one about to go, one of the prefix that the router in
use advertises, then the one most like the destination. For pings and DNS smoltcp chooses, and
only by likeness. There is no duplicate address detection and no test whether a router still answers.

## Build tool

`ochre` (`ochre ...`, see `tools/ochre/src/main.rs` for every command and variable):

| Module | Role |
|---|---|
| `main.rs` | command line, `Opts`, locating the repository and Cargo's target directory |
| `image.rs` | kernel, apps, initrd (with SHA-256 manifest), boot images (ISO for x86_64, GPT+FAT for AArch64, SD image for the Raspberry Pi 4), ext4 data disk, `put` / `cat` |
| `qemu.rs` | QEMU and firmware discovery, the `Machine` and `Check` descriptions, `run`, the boot test |
| `qmp.rs` | QMP client over TCP and the UI script language |
| `suite.rs` | the test suite runner |
| `stdport.rs` | Rust's standard library for Ochre, the programs in `userland/`, and the links to `/sys/system` |
| `repo.rs` | the signed package repository in the image |
| `release.rs` | packs and signs what installed systems update from ([RELEASING.md](RELEASING.md)) |
| `newapp.rs`, `preview.rs`, `appfile.rs`, `registry.rs` | for authors of apps: a new project, pictures without booting, `.oapp` files, the registry ([APPS.md](APPS.md)) |
| `fixtures.rs` | test servers, prepared and damaged disks, checks after a run |
| `cc.rs` | C programs: clang and ld.lld against `libc.a` (`userland/system/`, `ochre cc`) |
| `tar.rs` | ustar writer |

Image tools go through `tools/hostcmd`: they run directly where the host has them, on
Windows inside WSL with paths translated (`D:\x` → `/mnt/d/x`). Cargo, QEMU and Python
always run natively.

## Known technical debt

Recorded, not yet acted on (each needs its own change):

| Item | Evidence | Impact | Direction |
|---|---|---|---|
| Large modules | `libs/storage/ext4/src/check.rs` (~3 200), `kernel/src/drivers/usb/xhci.rs` (~1 650) | every change touches a large file; review is harder | split along the existing responsibilities, one move at a time, with the suite as the safety net |
| Bootloader memory not reclaimed | the kernel never returns Limine's reclaimable regions to the frame allocator | a few MiB unused | reclaim once nothing references Limine's responses |
| Exit codes kept for the last 128 processes | `kernel/src/proc.rs` `EXITED` | a parent that waits after more than 128 other processes have ended gets `ECHILD` instead of the code | keep the code with the parent until it waits (zombie entry) |
