# Ochre OS

A desktop operating system written in Rust: a monolithic kernel with its own
compositing window server, 16-bit-per-channel colour, Thai-first text, its own
programs, and drivers for PC hardware. It runs on **x86_64** and **AArch64**.

![Ochre OS in a minute: installation, first start, the everyday apps, settings, windows, lock screen, text mode](docs/screenshots/showcase.webp)

| | | |
|---|---|---|
| ![Desktop](docs/screenshots/desktop.jpg) | ![Programs](docs/screenshots/launcher.jpg) | ![Windows](docs/screenshots/windows.jpg) |
| ![Window switcher](docs/screenshots/switcher.jpg) | ![Notifications and switches](docs/screenshots/quick.jpg) | ![Settings, dark](docs/screenshots/settings.jpg) |
| ![Browser](docs/screenshots/browser.jpg) | ![Showcase, from the App Store](docs/screenshots/showcase.jpg) | ![Music](docs/screenshots/music.jpg) |

> **Status:** a hobby OS under active development. It is developed
> and tested in QEMU (x86_64 q35 + OVMF, AArch64 virt + AAVMF), and has not been tested on
> real hardware; see [Limitations](#limitations).

## What it has

- **Kernel**: SMP with per-CPU run queues and preemption, processes and threads,
  futexes, pipes, W^X everywhere, SMEP/SMAP (x86) and PAN/PXN/UXN (ARM), guard-paged
  kernel stacks; a crash in one app does not take the system down, one in the kernel or a driver does:
  the system then restarts by itself and keeps a report.
- **Window server** in the kernel: blurred glass, shadows, 3D window animations, edge
  snapping, notifications, a lock screen, several screens (virtio-gpu). Colour is 16 bits per channel end to end,
  dithered for 8-bit displays.
- **Desktop**: a bar along the lower edge, and three sheets that stand on it: the programs
  with a search, what is going on now (notifications, month, volume, switches), and the open
  windows. Light and dark, seven materials, any accent colour, whole looks to choose from or
  to make; see [docs/DESIGN.md](docs/DESIGN.md). The desktop and the programs are drawn with
  [Alovira](https://github.com/thirawat27/Alovira): by the CPU, or on a 3D graphics card in QEMU
  (virtio-gpu with virgl) if that is switched on in Settings.
- **Thai**: Noto Sans Thai with correct mark placement, word break by a dictionary (Notepad,
  Browser), the Kedmanee and Pattachote layouts (<kbd>~</kbd> switches), Thai UI, Buddhist-era dates.
- **Other scripts**: Latin, Greek, Cyrillic and Vietnamese (Noto Sans), Chinese,
  Japanese and Korean (Noto Sans CJK). Keyboards: US, UK, Dvorak, German, French, Spanish,
  Japanese, with dead keys and AltGr.
- **Storage**: `/home` on **ext4** (extents, metadata checksums, jbd2 journal replayed
  after a crash), USB sticks on **FAT32**, **exFAT** or ext4, a read-only system image, RAM `/tmp`.
  Damaged volumes are checked and repaired at mount.
- **Network**: DHCP, DNS, TCP, UDP, ping, NTP, IPv6 (SLAAC, DHCPv6), and **HTTPS** (TLS 1.3 / 1.2
  with certificate verification, revocation lists and client certificates). Programs reach each other over 127.0.0.1.
- **Drivers**: virtio (block, SCSI, GPU, net, input, sound, entropy), AHCI, NVMe, parallel ATA (IDE),
  SD card readers (SDHCI),
  xHCI USB (keyboard, mouse, tablet, storage, network adapters and phone tethering
  through CDC-ECM / RNDIS, nested hubs, hot-plug), Intel e1000 and igb, Realtek
  RTL8139 and RTL8168, Bochs/QEMU VGA and VMware SVGA mode setting, Intel HDA, AC'97, Sound Blaster 16, the PC speaker, PS/2, VirtualBox
  guest integration (mouse, display size).
- **C programs**: a C library written from the C standard and POSIX (`stdio`,
  `stdlib`, `string`, `math`, `time`, `setjmp`, `signal`, files, directories,
  `posix_spawn`, threads, sockets, wide characters, windows); C programs build with clang (`ochre cc`). See
  [docs/C.md](docs/C.md).
- **WebAssembly**: `wasm program.wasm` runs what a compiler made for `wasm32-wasip1`, in
  [wasmi](https://github.com/wasmi-labs/wasmi); it uses only the folders named with `-d`.
- **Text mode**: the system without a desktop, for small machines and servers: terminals on
  Alt+F1 to Alt+F6 or on the serial port, with a login. `admin mode text` and `admin mode desktop`
  change what starts.
- **Services**: programs that start with the computer and come back after a crash, controlled with
  `service`; the first one is a small web server. See [docs/SERVICES.md](docs/SERVICES.md).
- **Other machines**: computers with Ochre find each other on the network; paired ones send files,
  share a folder and run commands on each other (`peer`, `remote`). Off until it is switched on. See
  [docs/PEERS.md](docs/PEERS.md).
- **At a glance**: `info` shows the computer and its system beside the logo, with numbers that
  stay up to date until a key is pressed; `beep` sounds the speaker of a PC.
- **Sandboxes**: `contain` starts a program that reaches only the files, and the network or
  windows, that it is given; `/proc` and `/dev` are there for scripts and ports.
- **Self-repair**: a Repair & Recovery app (disk check and repair, system file
  verification, settings reset, crash reports) and a recovery boot entry. *Reset Ochre OS* there,
  in Settings › About and as `resetos` puts the system back to as if just installed.

## Apps

| App | |
|---|---|
| Files | folders, search, copy / cut / paste, drag and drop (also to the desktop and into other programs), rename, trash, USB drives |
| Notepad | tabs, undo / redo, find and replace, line numbers, zoom, word wrap, spell check for English, printing (network printers with IPP Everywhere, or a PDF file; `print` in Terminal) |
| Terminal | shell with tabs, pipes, redirection, variables, aliases and completion (`help` lists the commands; `admin`, `passwd`, `chmod`, `chown`, `ls -l` for users and permissions); a program typed by name runs in the foreground with live output and input (<kbd>Ctrl</kbd>+<kbd>D</kbd> ends input, <kbd>Ctrl</kbd>+<kbd>C</kbd> stops it) |
| Command-line tools | `backup`, `grep`, `sed`, `find`, `sort`, `xargs`, `tar`, `zip`, `gzip`, `curl`, `wget`, `nc`, `less`, `top`, `diff`, `dd`, `expr`, `timeout`, `free`, `ss`, `lsof` and more; `useradd`, `usermod`, `userdel`, `groupadd` and `groupdel` for accounts; in `userland/shell/tools` |
| Browser | pages laid out and drawn by [Blitz](https://github.com/DioxusLabs/blitz) (grid, flexbox, floats, sticky, gradients, shadows, transforms, web fonts, SVG), forms, cookies, a cache and our own JavaScript (modules, `fetch`, custom elements, storage), over HTTP and HTTPS; tabs, pages that load in the background, select and copy text, find in page, zoom, back / forward, history, bookmarks, suggestions while typing an address, downloads to `/home/Downloads` |
| Settings, Task Manager | a start page with what is changed most often, search in English and Thai, undo; looks, desktop, display, sound, network, time, language, startup, default apps; CPU and memory of each process |
| Screenshot | <kbd>PrintScreen</kbd> saves a 16-bit PNG to `/home/Pictures` |
| Disks, Repair & Recovery | disks and volumes with a check; see above |
| Photos, Paint, Music, PDF Viewer | PNG, JPEG, GIF and BMP viewer; paint with PNG save; songs in MP3, FLAC, Ogg, Opus, M4A and WAV; PDF pages at any size |
| Video | MP4, WebM, MKV, AVI, MPEG-1 and GIF with H.264, VP8, VP9, AV1, Motion JPEG; speed, whole screen; decoded by the CPU in Rust alone |
| Calculator, Clock, Calendar, To-do, Focus Timer | world clocks, alarms, stopwatch, timers; month and week with events (Buddhist era in Thai) |
| Sticky Notes, Contacts, Money Book, Password Vault, Password Maker | notes, people (vCard), income and spending, passwords behind a master password |
| Archives, Disk Usage, Compare Files, Magnifier, Characters, Unit Converter | zip, tar, tar.gz: list, extract, pack a folder; what takes the space |
| Weather | now, the next hours and 7 days for the cities that you look up, from [Open-Meteo](https://open-meteo.com); without a connection the last forecast with its age |
| Mail | the mailboxes of several accounts over IMAP and SMTP, always encrypted: folders, search, files, drafts; messages in HTML are shown as text and load nothing; Thai in every encoding that is in use |
| Fonts | the fonts of the system or of a `.ttf` / `.otf` file, in Latin and Thai at several sizes, with every character that they have |
| Screen Recorder | films the screen or a part of it, without sound, into `/home/Videos` (Motion JPEG in AVI): pictures in a second, half the size, a limit, a pause |
| On-Screen Keyboard | English and Thai, types into the window in front |
| JSON Viewer, Hex Viewer, Pattern Tester, Text Converter, Markdown Reader, Colour Picker, QR Maker, Network Tools, System Log | for people who write programs |
| Piano, 3D Studio | keys for the pointer and the keyboard with a recorder; 3D shapes drawn by the CPU |
| BASIC | QBNex, the language of QBasic with graphics, sound, a standard library, dialogs and windows of the system; its compiler runs in Ochre. `backup.bas` in Terminal or a double click in Files runs a program, `qb` alone takes one as it is typed; see [docs/BASIC.md](docs/BASIC.md) |
| Help | 25 pages with search (English and Thai): <kbd>F1</kbd> opens the one about the program in front, the search for apps finds them, `help NAME` prints them in Terminal |
| App Store, `pkg` | install, update and remove apps from the [registry](https://github.com/thirawat27/ochre-registry) and from signed repositories (`http://` / `https://`) |

Everything above comes with the system. The App Store has the games (Chess, Sudoku, Mines, Snake,
2048, ...) and what others write.

Keys: <kbd>Win</kbd> the programs (type to search, arrow keys choose, <kbd>Enter</kbd> opens) ·
<kbd>Win</kbd>+<kbd>A</kbd> notifications and switches · <kbd>Win</kbd>+<kbd>V</kbd> what was copied · <kbd>Win</kbd>+<kbd>L</kbd> lock ·
<kbd>Alt</kbd>+<kbd>Tab</kbd> open windows · <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>Del</kbd>
Task Manager · <kbd>Win</kbd>+<kbd>↑</kbd> maximise · <kbd>~</kbd> or <kbd>Win</kbd>+<kbd>Space</kbd> next keyboard layout. All of
them are in [docs/DESIGN.md](docs/DESIGN.md#keys).

The bar has the pinned programs and those with an open window. A right click on a program
there or in the list pins or unpins it. The files of `/home/Desktop` lie on the desktop.

Mouse: windows resize from every edge and corner, and the pointer changes to show what
a press will do (resize, text, link). A right click opens a menu on the desktop, in the bar,
in text, in Files, and on a window's title bar (minimise, maximise, always on top, close). A
double click selects a word (in Notepad Thai words by the dictionary), a triple click a line. A middle
click on a title bar sends the window to the back; on a program in the bar it opens another
window of it.

## Build and run

Rust is installed by `rustup` from `rust-toolchain.toml` (stable 1.100.0 with the
bare-metal targets). Everything else is driven by one command, `ochre`. Put it where cargo
keeps its programs, once, in the folder of this repository:

```sh
cargo install --path tools/ochre --debug --locked
```

It always runs the tool from the source of the folder it is started in, so there is nothing
to update later. Without installing, `cargo run -q -p ochre --` in front of a command does the same.

### With apt

```sh
sudo apt-get install qemu-system-x86 qemu-system-arm ovmf qemu-efi-aarch64 \
                     xorriso mtools dosfstools e2fsprogs clang lld python3-cryptography
ochre run --arch x86_64        # build, then start QEMU with a window
```

### Windows

Cargo and QEMU run natively; the disk-image tools run inside WSL.

1. Install [QEMU for Windows](https://qemu.weilnetz.de/) (the default folder
   `C:\Program Files\qemu` is found automatically; otherwise set `OCHRE_QEMU_DIR`).
2. Install WSL with Debian or Ubuntu, and in it the image tools:

   ```powershell
   wsl -e sudo apt-get install -y mtools dosfstools xorriso e2fsprogs gcc
   ```

3. For the TLS tests: `python -m pip install cryptography`.

```powershell
ochre run --arch aarch64
```

### Commands

```sh
ochre build  --arch all              # kernel + programs + initrd + boot images
ochre run    --arch x86_64 --smp 4 --mem 1G
ochre test   --arch all              # one headless boot test
ochre suite  --arch all              # the whole test suite (see docs/TESTING.md)
ochre lint                           # rustfmt and kernel clippy, as CI checks them
ochre debug  --arch x86_64           # QEMU waits for GDB on :1234
ochre trace  serial.log              # the functions and lines in a kernel crash report
ochre disk   --arch x86_64 --force   # recreate the ext4 /home disk
ochre put    --arch x86_64 a.txt /Documents/   # copy files into /home
ochre cat    --arch x86_64 /Documents/a.txt
ochre image  --board rpi4            # Raspberry Pi 4 SD image (experimental)
ochre new-app ../hello               # a new app; then preview, app (docs/APPS.md)
ochre cc     --arch x86_64 hello.c   # compile a C program (docs/C.md)
```

Options for `run` / `test`: `--gpu std|virtio`, `--disk virtio|ahci|nvme|ide|scsi`,
`--net none` or cards joined by `+` (`e1000`, `virtio`, `rtl8139`, `igb`, `usb`; e.g. `--net usb`), `--audio hda|ac97|sb16|virtio|none`, `--headless`, `--timeout <s>`. Environment variables such as
`OCHRE_USB_HID=1`, `OCHRE_ACCEL=auto|kvm|whpx|hvf|tcg` and the boot-test variables are listed in
`tools/ochre/src/main.rs`.

Hardware acceleration is used by default when the guest has the host's
architecture: KVM (if `/dev/kvm` can be opened) and HVF on macOS, falling
back to software emulation (TCG) when the accelerator cannot start. Windows uses TCG:
QEMU's Windows Hypervisor Platform accelerator stops inside the UEFI firmware
("WHPX: Failed to emulate MMIO access") before the system loads; `OCHRE_ACCEL=kvm` (or `whpx`, `hvf`) names one and `OCHRE_ACCEL=tcg`
forces emulation (the CI suite uses it so results do not depend on the runner). CI
boots the system under KVM on every push. Task Manager's Performance tab shows the display's frames per second and time per
frame.

### Boot menu

Press a key within 2 seconds of the bootloader starting: *verbose boot* (kernel log
instead of the splash), *safe mode* (one CPU), *recovery* (Repair & Recovery instead of
the desktop), *text mode* (a terminal instead of the desktop) or *Install Ochre OS on a disk*.

### Installing

The *Install* entry starts the installer instead of the desktop. It lists the disks
(the one the system started from, disks in use and disks under 386 MiB cannot be
chosen), asks before erasing the chosen one, and then writes a GUID partition table
with a 1 GiB EFI system partition, 256 MiB on disks under 4 GiB (Limine, and room for two
versions of the kernel and the system image) and
an ext4 `/home` on the rest. The installed disk starts with **UEFI** firmware (not
legacy BIOS). Cancel or <kbd>Esc</kbd> goes on to the live desktop without touching any
disk. From a terminal as root: `installer --list`, `installer --install <disk> --yes`.

*Text only* installs a much smaller system with terminals and no desktop (`--text` on the command
line; `ochre run --text` tries it). `admin desktop install` (set a password with `passwd` first) adds the desktop later, from the install medium, a
folder, an `.iso` file or a web address; `admin desktop remove` takes it out again and `desktop status`
tells what is there.

**Updates.** Settings › Updates, or `update check` and `admin update install` in Terminal, installs the
newest [release](https://github.com/thirawat27/Ochre-OS/releases) beside the version that runs, if it is
signed with the key of the project. The version before stays in the boot menu, and `admin update back`
returns to it. [docs/RELEASING.md](docs/RELEASING.md) is about making one.

Try it in QEMU: `ochre suite --only install` installs on a blank disk and then
starts that disk on its own.

### VMware and other virtual machines

`ochre build --arch x86_64`, then a new virtual machine of the type *Other, 64-bit* with **UEFI**
firmware, 2 GB of memory, an empty disk of 4 GB or more and `build/ochre-x86_64.iso` in its CD drive.
Where no disk has the system yet, it starts with the installer; *Try without installing* is there, too.

### Real hardware

`ochre build --arch x86_64` produces `build/ochre-x86_64.iso`, a hybrid BIOS/UEFI
image that can be written to a USB stick. Use a spare machine and back up your data:
this has not been tried on real PCs.

## Writing an app

```sh
ochre new-app ../stars     # a project of its own
ochre preview ../stars     # a picture of its window, without booting
ochre app ../stars         # one file (.oapp) for both processors
```

Apps are written in Rust with [Alovira](https://crates.io/crates/alovira) and Rust's standard
library (`<arch>-unknown-ochre`, Ochre's own platform in `libs/system/std-ochre`):

```rust
use alovira::prelude::*;

fn main() {
    let mut volume = 0.6;
    App::new("Hello").size(420.0, 300.0).run(move |ui: &mut Ui| {
        ui.padded(24.0, |ui| {
            ui.heading("Hello, Ochre!");
            ui.slider("Volume", &mut volume, 0.0..=1.0);
        });
    });
}
```

The guide, from the first line to the App Store: [docs/APPS.md](docs/APPS.md). Publishing:
[ochre-registry](https://github.com/thirawat27/ochre-registry). Programs in C: [docs/C.md](docs/C.md).

The programs of the system are in `userland/`. Those with `store = true` in the
`[package.metadata.ochre]` of their Cargo.toml go into the signed repository that ships in
`/sys/pkg/repo` (`build/repo-<arch>/`) instead of `/sys/apps`. The key for it is
`build/pkg-signing.seed`, made on the first build; `OCHRE_PKG_KEY=<file>` uses another. On the
device: `pkg list | install NAME | remove NAME | upgrade | source add URL`.

## Testing

`ochre suite --arch all` runs the host unit tests and 84 boot cases (83 on x86_64, 80 on
AArch64): boot and self-test (including system-call edge cases), stress, file persistence
across reboot, power cut during writes, repair of damaged ext4 and FAT volumes, USB storage
and hubs, HTTP, HTTPS with bad certificates, a hostile HTTP server, app crashes, recovery and
safe-mode boots, installing on a disk, alternative disks, an RPi4-like ARM machine, and the
desktop and its programs driven by mouse and keyboard. See [docs/TESTING.md](docs/TESTING.md).

## Repository layout

```
kernel/       kernel: arch, memory, scheduler, VFS, drivers, network, audio, window server
libs/         crates that the kernel and the programs share
  system/     abi, rt, std-ochre (Rust's standard library), libc (the C library), pkg, ...
  storage/    file systems, partition tables, archives
  net/        TLS, the configuration of IPv6, USB network adapters
  graphics/   alovira-ochre (windows and widgets), alovira-soft (its renderer), wm (the window server), text, pictures
  web/        the document and the scripts of a page, history and bookmarks
userland/     the programs, a workspace of its own
  desktop/    the desktop, Installer, Repair & Recovery
  shell/      Terminal, BASIC, the command-line tools, wasm, admin and passwd
  apps/       Files, Browser, Notepad, Settings, ...
  system/     system (most programs linked into one file), selftest, ctest (in C), hello
  ports/      programs from elsewhere as app files: Player, SVG Viewer, SQLite
assets/       fonts, dictionaries, translations, icons, wallpapers, sounds, example scripts; in source/ the
              drawings that the icons are made from
tools/        ochre (the build / run / test tool), hostcmd (image tools, natively or through
              WSL), the Limine bootloader, generators for icons, boot art, wallpapers and sounds
tests/        boot test cases and their fixtures
docs/         apps, architecture, BASIC, design, testing, roadmap, screenshots
```

How it fits together: [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Limitations

- Tested in QEMU only; real PCs, their ACPI tables and device quirks are untested.
- Raspberry Pi 4: boots in a QEMU machine shaped like it; no drivers for its USB,
  Ethernet or SD card.
- No Wi-Fi or Bluetooth. IPv6: nothing looks whether another machine has the same address,
  and a router that stops answering is used until its lifetime ends.
- ext4: quota limits are not enforced (the usage is kept right), and encrypted files cannot
  be opened. Volumes with case-insensitive folders, attributes in inodes of their own,
  verity, multi-mount protection, an external journal or unreplayed fast commits are
  mounted read-only.
- The ext4 repair does not rebuild a destroyed root folder, separate files that share
  clusters (`bigalloc`) or compare the order of a folder's index with the names' hashes.
- HTTPS: a revoked certificate is only noticed if a list in `/home/certs` names it or the
  program asks for the check (`curl --check-revoked`); the Browser does not ask. Sessions are
  resumed within one program only. Client certificates are for `curl` and programs, not for
  the Browser.
- Processes are isolated from each other's memory, and a program has to ask before it takes a
  picture of the screen, changes settings, shuts down, closes other programs or reads their
  notifications. All programs of a user may still read and change all files of that user, unless
  they run in a sandbox.
- Only programs built for Ochre run (Rust, or C with Ochre's C library); the C library has no
  `fork`, `exec`, `pthread_cancel` or job control ([docs/C.md](docs/C.md)).

## Licence

Copyright (c) 2026 Thirawat Sinlapasomsak. Ochre is free software under the GNU General Public
License, version 3 (GPL-3.0-only, see [LICENSE](LICENSE)); it comes without any warranty.
Third-party parts keep their own licences; `ochre build` puts all of them into `/sys/licences.txt`,
which Settings › About shows. Among them: Limine
(BSD-2-Clause), Noto fonts (SIL OFL), the Thai word list from hunspell-th (LGPL,
`assets/dict/COPYING`), the English dictionary made from SCOWL (its own free licence,
`assets/dict/README_en_US.txt`), the BASIC compiler and runner QBNex (GPL-3.0-or-later,
`userland/vendor/qbnex/LICENSE`), Rust crates under their licences (Mozilla's root list via
`webpki-roots`, CDLA-Permissive-2.0; `symphonia`, which plays sound files in BASIC, MPL-2.0).

