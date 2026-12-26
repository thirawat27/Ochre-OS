# Testing Ochre OS

Two layers, both run by one command:

```sh
ochre suite --arch all
```

1. **Host tests**: `cargo test` of the crates that build on the host (`abi`, `gfx`,
   `windowing`, `text`, `image`, `fat`, `exfat`, `filelock`, `ext4`, `gpt`, `sha256`, `aml`, `cmath`, `archive`, `backup`, `pkg`,
   `web`, `js`, `tls`, `peers`, `usbnet`, `ip6conf`, `usbhid`, `keymap`, `permit`, `sdcard`, `browserdata`,
   `rt`, `virgl`,
   `alovira-soft`, `alovira-virgl`, `alovira-ochre`, `hostcmd`, `ochre`).
2. **Boot cases**: every file in `tests/cases/` boots Ochre headless in QEMU, drives
   it through QMP (keyboard, mouse, raw QMP commands), and checks the serial log, a
   screenshot and, after the guest stops, the disk images.

The suite uses its own writable images (`build/suite-home-<arch>.img`, `suite-usb-…`,
`suite-*vars.fd`), so a machine started with `ochre run` can stay open meanwhile.
Every case also fails on the kernel line `BUG: sleeping lock` (a sleeping lock waited on
with interrupts off). The two architectures run in parallel (each has its own disk images); a summary is
printed and written to `build/suite-report.txt`, and each case's serial log is kept as
`build/suite-<arch>-<case>.log`.

## Running

| | |
|---|---|
| `ochre suite --arch all` | everything |
| `ochre suite --arch aarch64 --only tls,http*` | some cases (names; `*` matches a prefix) |
| `ochre suite --arch all --skip host-unit-tests,stress` | leave some out |
| `ochre suite --list` | list the cases |
| `ochre suite --arch x86_64 --no-build` | reuse the images in `build/` |
| `ochre test --arch x86_64` | one plain boot test, configured with `OCHRE_*` variables |
| `cargo test -p fat -p ext4` | only the file-system tests |

### On Windows

Everything above works from PowerShell or any shell:

- Cargo builds the kernel and the programs natively.
- QEMU for Windows runs the guest (`C:\Program Files\qemu`, or `OCHRE_QEMU_DIR`); its
  bundled edk2 firmware is used. QMP runs over TCP on 127.0.0.1.
- The image tools (mtools, xorriso, mkfs.ext4, debugfs, e2fsck, fsck.fat, a C compiler
  for Limine's installer) run inside WSL through `tools/hostcmd`, which translates
  paths (`D:\Ochre-OS\build\x.img` → `/mnt/d/Ochre-OS/build/x.img`). The ext4 and FAT
  library tests use the same route, so they check against the real e2fsprogs and
  mtools on Windows too.
- The fixture servers are Python scripts run natively (the TLS one needs
  `cryptography`).

With `OCHRE_ACCEL=whpx` (Windows Hypervisor Platform) or `kvm` x86_64 guests
can run faster; by default QEMU emulates the CPU in software, which is fast enough for
the whole suite.

## The boot cases

| Case | Kind | What it shows |
|---|---|---|
| `boot` | core | boots to the desktop; the self-test passes (with the C library test); `/home` mounts; IPv6 link-local; no crash report is written (the self-test's deliberate crashes are marked as expected) |
| `edge-runtime` | edge | the system-call edge cases again while the desktop is running |
| `memory-full` | core | programs that take all the memory are ended or refused; the kernel keeps a reserve, a part is kept for the desktop, which is used while the memory is full |
| `stress` | core | 25 s of 8 threads (heap, mmap, futexes, FP, files) plus children spawned and killed |
| `persist-reboot` | core | a file written in `/home` survives a clean reboot; `e2fsck` is clean |
| `power-cut` | incident | hard reset right after a write: synced data survives, ext4 stays consistent |
| `power-cut-account` | incident | the power goes off right after a password was removed: it stays removed |
| `home-repair` | incident | `/home` with errors and a wrong block bitmap is repaired before mounting |
| `usb-stick` | core | a FAT32 stick on xHCI mounts on `/usb` and reads back |
| `usb-repair` | incident | a stick left dirty with a lost cluster is repaired at mount |
| `usb-exfat` | core | an exFAT stick mounts on `/usb`; files, a folder and renames made in Ochre are on it afterwards, and nothing is left to repair |
| `usb-exfat-repair` | incident | an exFAT stick with the mark of use, clusters of nobody and a wrong checksum is repaired at mount |
| `backup` | core | `backup` saves `/home` on a stick, refuses the disk of `/home`, brings one folder back with its link, and leaves a newer file alone unless `-f` is given |
| `usb-hub` | core | keyboard, tablet and stick behind two nested hubs |
| `ipv6` | core | a network with IPv6 only (`ipv6_router.py`): addresses from three prefixes and DHCPv6, one that ends after 25 s, a renewal, a name server from DHCPv6, the source address of connections, a router that goes away |
| `http` | core | plain, chunked, gzip and redirected HTTP; IPv6 SLAAC |
| `http-hostile` | security | a 2^64−1 chunk size and a broken status line give errors, not hangs or crashes |
| `tls` | security | TLS 1.3 and 1.2 succeed; expired, wrong-name and self-signed certificates are refused |
| `tls-identity` | security | a client certificate is shown only by the request that names it; a certificate revoked by a list in `/home/certs` is refused; `curl --check-revoked` with a certificate that is listed, one that is not, and one whose list is missing |
| `browser` | core | the Browser loads a page |
| `browser-css` | core | a page with inline and linked CSS and PNG, JPEG (progressive, EXIF-rotated), GIF (interlaced, transparent) and `data:` URL images is rendered and a link in it is followed; a missing style sheet and a file that is not an image are skipped |
| `browser-js` | core | JavaScript in the Browser: an external and inline scripts change the page, a click runs a handler (text and background change), a timer changes the title; a hostile page (endless loop, throwing script, runaway recursion) is contained and later scripts still run |
| `browser-hostile` | security | 20000 nested elements, unclosed tags, a 5000-selector rule and an unterminated CSS string: the Browser lays the page out and still opens the next one |
| `screenshot` | core | PrintScreen saves a PNG |
| `app-crash` | incident | an app writing through a null pointer is stopped with a crash report; the system goes on |
| `app-file` | core | apps in one file: a damaged `.oapp` is refused, one from outside asks before its first start and then starts at once; among the apps, it opens its kind of file |
| `no-app-for-file` | rest | a file that no program here reads: the window that says so, its button that searches the App Store for the ending; a text with an unknown ending still opens in Notepad |
| `recovery-boot` | core | the recovery boot entry starts Repair & Recovery |
| `text-mode` | rest | the text mode: commands and a pipe, a second terminal, login with a password (a wrong one is refused), and the way to the desktop |
| `reset` | rest | `resetos`: a wrong password changes nothing; the right one restarts and empties `/home`, the password of the account too; the usual folders are back and new files stay |
| `plain-words` | rest | plain words in the Terminal (`copy`, `rename`, `search`, `delete`, `stop notepad`), the name of a folder alone, `admin` with one of them |
| `safe-mode` | core | the safe-mode entry runs on one CPU |
| `disk-nvme`, `disk-ahci` | compatibility | `/home` on NVMe and SATA; virtio-net; firmware framebuffer |
| `disk-scsi` | compatibility | `/home` on a disk behind a virtio-scsi controller that is not its first unit; the CD drive beside it is no disk |
| `arm-gicv2-dt` | compatibility | AArch64 with GICv2 and a device tree (like a Raspberry Pi 4) |
| `disk-repair-mounted` | incident | the Recovery app's check and repair of the mounted `/home`, twice (it used to deadlock the machine and damage the journal); `/tmp` gives an error; `e2fsck` clean afterwards |
| `poll-net` | core | `POLL` on a TCP socket: writable after connecting, readable when the reply arrives, `IN`+`HUP` when the server closes |
| `signals` | core | Ctrl+C sends SIGINT to the Terminal's foreground program; `kill` with a missing pid, pid 0, a stop signal or an unknown signal gives an error |
| `display-mode` | core | the resolution changes on QEMU's standard VGA; 1366×768, 9000×9000, 0×0, −5×−5 and text are refused |
| `power-button` | core | QEMU's power button (`system_powerdown`) shuts the system down cleanly: the ACPI fixed event on x86, the Generic Event Device on ARM |
| `users` | core | `admin` refused without a password; `passwd` sets one; a wrong password refused, the right one runs `id` as root; `passwd` removes it; passwords never shown |
| `clipboard` | rest | the list of what was copied (Win+V): empty at first, two texts from Notepad, one pasted again (checked in the saved file), *Clear all* leaves the pinned one |
| `info-live` | core | `info` keeps its numbers up to date until a key is pressed, and that key is the first one of the next command (screenshots before and after) |
| `terminal-pty` | core | programs run by the Terminal see a terminal of the window's size and are its foreground process; raw keys (a, ↑ as `ESC [ A`, Ctrl+C as `03`), then line mode again |
| `gpu-virtio` | core | x86_64 on the paravirtual GPU (the default display): hardware cursor, 1280×800, 1920×1080 and back to 1600×900; 9000×9000 and 0×0 are refused |
| `screens` | core | a second monitor (1280×720) is plugged into a virtio-gpu while the system runs; the Terminal is dragged over to it and maximised there, and comes back when it is pulled out; `selftest screens` logs the screens and windows, and pictures of parts that no screen has are refused |
| `screens-layout` | core | the main screen, the order and the size of the second screen are chosen in Settings and are the same after a restart |
| `net-rtl8139` | compatibility | DHCP, IPv6, HTTP and ping through a Realtek RTL8139; a 404 and a closed port give errors |
| `vm`, `vm-device` | security | a small program in a virtual machine (AMD's SVM, emulated), and a device given to one, try to get out: ports, memory, interrupts; and a machine gets each of its interrupts once ([DRIVERS.md](DRIVERS.md)) |
| `vm-linux`, `vm-lan`, `vm-sound`, `vm-restart` | core | Linux in such a machine starts, drives a network card and a sound card for Ochre, and does so again after a failure |
| `terminal-ahead` | core | lines typed while a program runs are run after it |
| `net-igb` | compatibility | the same through an Intel 82576 server card |
| `net-burst`, `net-burst-igb` | core | 200 frames at once (`burst.py`): the network card loses none of them; one case with the usual card, one with an Intel 82576 |
| `net-usb` | compatibility | QEMU's USB network adapter (CDC-ECM) as the only card: DHCP, IPv6 SLAAC, HTTP (a 404 too) and ping; the USB keyboard and tablet beside it are not taken for network cards, no frame is dropped |
| `net-usb-rndis` | compatibility | the same adapter through RNDIS (Android tethering's protocol, chosen with the kernel word `usbnet=rndis`): initialise, MAC query, packet filter, DHCP, SLAAC, HTTP; a closed port gives an error |
| `net-usb-unplug` | incident | the adapter is unplugged while in use: the network goes down cleanly and a request gets an error; another adapter plugged in gets DHCP and serves HTTP |
| `sd-card` | compatibility | a 64 MiB SD card (standard capacity, byte addressing) in an SD host controller: identified, mounted on `/usb`, a file reads back, a file written from the Terminal is on the card after a clean shutdown (`fsck.fat` clean) |
| `sd-card-hc` | compatibility | the same with a 4 GiB high-capacity card (CSD 2.0, block addressing) |
| `sd-empty` | compatibility | a controller with an empty slot: `no card inserted`, no block device, boot and self-test as usual |
| `sd-eject` | incident | the card pulled while mounted (QMP `eject`): the volume goes away, reading it fails cleanly; a card put back in (`blockdev-change-medium`) is identified again as `sd1` and reads back |
| `rng-virtio` | compatibility | a virtio entropy device is found and 64 bytes are mixed into the kernel's random generator; the self-test's `getrandom` check passes |
| `rng-slow` | compatibility | a rate-limited entropy device (8 bytes per 2 s): the short answer is mixed in and reported, nothing waits for the rest |
| `net-usb-spare` | core | a PCI card and the USB adapter: the PCI card (link up) stays in use and the adapter is a spare; with the PCI cable pulled the adapter takes over and serves HTTP; when it is unplugged the PCI card (cable back) is used again |
| `audio-capture` | core | the self-test's tone reaches the sound card (recorded to a WAV file) |
| `disk-ide` | compatibility | `/home` on a parallel ATA disk (PIIX3, x86_64); reads past the end, with an overflowing LBA or of a partial sector are refused (every boot checks this on each disk: `range checks FAILED` fails a case) |
| `install` | core | the installer (boot entry *install*) on a blank 512 MiB disk; that disk then starts by itself through UEFI and passes the self-test |
| `first-start` | core | the medium starts with the installer where no disk has a `/home`; the installed disk asks for language, name, password and look before the first desktop, refuses passwords that differ, and does not ask again (`tests/cases/installed/first-setup.test`) |
| `desktop-install` | core | the installer with *Text only*; the installed disk starts in the text mode and passes the self-test there; `desktop install` is refused for an ordinary user, a changed description, another kernel, a damaged image and a full boot partition; a reset in the middle of copying leaves the text mode; then it is installed from a stick and the next start has the desktop; `desktop remove` goes back; it is installed again from the install medium and from a web server (`tests/cases/installed`) |
| `update` | rest | the text-only system on a disk is updated from a release on a local server: a user, a missing release, a foreign signature, a changed description, an older version, another processor, a damaged kernel and a cut image are refused; a good one starts, is marked as good, keeps `/home`, and `update back` returns to the version before; a reset while it is written leaves a system that starts, and the next try works (`tests/cases/installed/update-*.test`) |
| `update-desktop` | rest | the same with the desktop on a disk of 4 GiB (1 GiB boot partition): Settings shows the new version and, after the restart, the previous one |
| `install-refusals` | core | a 64 MiB disk is too small and the /home disk is in use, so nothing can be chosen; Esc goes on to the desktop; the small disk is untouched |
| `install-cancel` | core | answering No to "Erase everything" writes nothing |
| `sandbox-wasm` | security | `contain` keeps a program from other files; a WebAssembly program writes only to the folder it was given |
| `audio-sb16` | compatibility | the same through a Sound Blaster 16 (x86_64, ISA) |
| `audio-ac97` | compatibility | the self-test's tone through an AC'97 controller (x86_64) reaches the recorded output |
| `graphics-perf` | core | windows open, maximise and switch with Alt+Tab; `selftest wmstats` logs the compositor's frames and time per frame (drawing, present, flush), pixels and hidden areas; the self-test checks that the vector pixel conversion equals the per-pixel formula |
| `help` | core | F1 opens the page about the program in front, the search for apps finds pages of Help, `help NAME` in Terminal explains a command, prints a page, and says when there is nothing |
| `basic` | core | programs in BASIC: started by their name with its ending (arguments, a loop, files, running a program, in a pipe), `backup` alone names `backup.bas`, a mistake tells its line and gives 1, one that does not compile 2, Ctrl+C 130; `open` asks before a script runs for the first time, then runs it in a Terminal |
| `basic-windows` | core | programs in BASIC with a window: a screen in 32 bits that draws, follows the keyboard and ends with its close button; a window of `ochre.window` whose button and field work; an app file in BASIC with a window, and one that writes in a Terminal |
| `everyday-apps` | core | Clock, Calendar, Archives, System Log and Characters by their command-line modes: right and wrong times, dates, archives and code points |
| `small-tools` | rest | To-do, Focus Timer, Password Maker, Colour Picker, Hex Viewer and Markdown Reader by their command-line modes |
| `weather` | rest | Weather with a host server in place of the real service: a city is looked up, its forecast is read, an unknown city and a missing server are told; the window keeps a city |
| `mail` | rest | Mail against a host server: the messages of a mailbox with TLS and with STARTTLS, one in Thai and TIS-620, one with a file; a wrong password and a wrong certificate are refused, a message is sent and comes back; the window sets up an account and shows it |
| `recorder` | rest | Screen Recorder films the screen for 3 seconds at half the size and every picture of the file can be read; a file that exists is not overwritten and one that is no film is refused; the window starts and ends with the keyboard and shows the film |
| `fonts-keys` | rest | Fonts reads the fonts of the system and refuses a file that is none; the On-Screen Keyboard types a command into the Terminal, by its command-line mode and with clicks, and never takes the focus |
| `units` | rest | conversions by the command-line mode of Unit Converter, and that impossible ones are refused |
| `video` | rest | Video plays seven kinds of short films to their ends, and names what is wrong with an H.265 file and a text |
| `music` | rest | Music plays six kinds of songs one after another, recorded to a WAV file |
| `keyboard-layouts` | rest | German beside English after a restart: Win+Space, umlauts, a dead key, AltGr; the file that Notepad saves has the letters |
| `print` | rest | a PDF file that opens again, a printer that reads PDF, one that takes pictures, one that is not there, and Ctrl+P in Notepad |
| `pdfview` | rest | a page of a document becomes a picture, damaged and missing files are named, a document opens in its window |
| `disks-help` | core | the command-line modes of Disks and Help: `/home` is checked, a volume that is not mounted and an empty search are refused |
| `settings-pages` | core | Settings: *Account and lock* refuses two different new passwords (and the password stays as it was), then other pages are opened with the mouse (USB tablet), a search shows results, and dark mode on the first page is taken back with Ctrl+Z; the self-test refuses bad switch values, odd text settings and default apps that do not handle the kind |
| `store` | core | `pkg` installs an app from an HTTP source and runs it, upgrades and removes it; refuses unknown and malformed names, removing a system program, non-HTTP sources, an index changed after signing, one signed by an untrusted key, a package whose SHA-256 differs from its index; the App Store installs the same app from its page |
| `std` | core | a program built with Rust's standard library: arguments, collections, clocks, files and folders, working directory, and the file system's refusals as `std::io::ErrorKind`s (each check logged) |
| `idle` | core | with Task Manager open, once a second for 20 s: CPU busy time of every CPU, free memory and which processes used CPU (`selftest idle`); the log shows what keeps an idle system busy (about 1 % with Task Manager drawing its graphs) |
| `memory` | core | what the system takes at rest (`selftest load`): memory in use, of the kernel's heap and of every process with the Terminal, then with Files and Settings too, and the interrupts, thread switches, frames and pixels of each second; with the three open not more than 130 MiB and 600 interrupts a second |
| `window-drag` | core | the pointer appears in screenshots where it moved; dragging the Terminal by its title bar moves it (gliding after the pointer, settling where it was left); compositor time per frame before and after |
| `drag-between` | core | dragging between programs: a file from the desktop writes its path into the Terminal and opens in a tab of Notepad; marked text of Notepad goes into the line of the Terminal; a file from a Files window moves onto the desktop; Escape ends a drag without a drop |
| `window-resize` | core | the Terminal's left edge and bottom-right corner dragged: the window grows that way; the pointer shows the resize arrows |
| `window-menu` | core | a right click on a title bar opens the window menu (Escape closes it, Maximize maximizes); a middle click on a title bar sends the window back; a middle click on a program in the bar opens another window |
| `text-select` | core | in Notepad a double click selects a word (replaced by typing) and a triple click a line; the saved file shows both |
| `spelling` | core | Notepad marks English words that are wrong; its right-click menu puts another word in the place of one and adds one to `/home/.notepad/words.txt` (both files are checked), and the switch in the menu takes the marks away and is remembered |
| `context-menu` | core | Notepad's right-click menu: Select all, Copy and Paste double the text (checked in the saved file); a menu at the screen's bottom-right corner opens above-left; the Browser's address field menu pastes |
| `terminal-tools` | core | `top` fills the window and ends with `q`; `sed`, `xargs`, `printf`, `bc`, `paste` and `nc` over the loopback write what they should |
| `basic-tools` | core | in the text mode: `dd`, `tac`, `expr`, `strings`, `hostname`, `nproc`, `groups`, `timeout`, `mount`, `free` and `sync` write what they should; `ss` and `lsof` show the user's own programs, those of root only with `admin` |
| `accounts` | core | `useradd`, `usermod`, `groupadd` and their opposites; a new user logs in to a folder of their own; refused: bad and taken names, root, the desktop's user, who is logged in, an ordinary user; `userdel -r` follows no link; e2fsck |
| `app-menus` | core | right-click menus of the desktop (Open Terminal), the Terminal (Clear) and a Files folder (New folder) |
| `tooltip` | core | resting on the Browser's Forward button shows "Forward"; moving straight onto Back shows "Back"; a click hides it |
| `caption-buttons` | core | a right click on a window's Close button opens the window menu and the window stays open |
| `menu-events` | core | the Terminal notices a program that ended while its right-click menu was open, and runs commands again |
| `browser-async` | core | while an image takes 6 s the page's text shows and the address bar takes typing; Esc stops an 8 s page, which never shows up after another page was opened |
| `browser-tabs` | core | a middle click opens a link in a new tab; Ctrl+T, Ctrl+Tab, Ctrl+W; the address bar follows the active tab; closing the last tab leaves a new-tab page |
| `browser-text` | core | drag-select and Ctrl+C (pasted and searched), Ctrl+F finds a word, a link still opens after zooming to 125 % |
| `browser-history` | core | history and a bookmark survive closing and reopening the Browser; Ctrl+H lists the page; the bookmarks bar opens it; `history.tsv` checked on the disk |
| `browser-suggest` | core | typing part of a visited address shows it under the address bar; Down and Enter open it |
| `browser-download` | core | an attachment is saved in /home/Downloads; a name with `../../` stays inside it |
| `browser-late` | core | an image and a style sheet a script adds are loaded; pages redirecting to each other stop |
| `switcher` | core | four windows, Alt held while Tab moves the selection six times: the picture of the open windows changes and the compositor's time per frame is logged before and after |
| `std-net` | core | `std::net::TcpStream` from a std program against the test HTTP server; UDP against the fixture's echo service (send_to / recv_from, connected sockets, datagrams cut to the buffer, read timeouts, non-blocking reads); TCP read time limits, non-blocking reads and shutdown (reading after `shutdown(Write)`); listeners on free ports; refused: a closed port, port 0, unknown and empty host names, oversized datagrams, zero timeouts, ports in use, send on an unconnected socket |
| `std-server` | core | a `std::net::TcpListener` in the guest answers two connections from the host through a forwarded port (`fwd=tcp:8090`) |
| `no-network` | incident | a machine without a network card boots, the self-test passes (socket checks skipped) and the Browser says there is no network connection |
| `home-owners` | core | a `/home` whose files belong to uid 1001 (as `mkfs.ext4 -d` leaves it on CI runners) is given to the desktop's account on first boot and the self-test's owner checks pass |
| `system-folder` | core | in a `/home/.ochre` of root, foreign files for group names and the start mode are moved aside and have no effect; the account file beside them is used |
| `system-folder-foreign` | core | a `/home/.ochre` of another user is moved aside as a whole and does not rename an account |
| `panic-restart` | incident | the kernel fails once: a restart after 10 s, the desktop, and the report in `/home/logs` |
| `panic-stop` | incident | the kernel fails at every start: halted after three, with the reason on the screen (standard VGA; virtio-gpu cannot show it) |
| `panic-hang` | incident | one processor hangs with interrupts off: another one notices, then as in `panic-restart` |
| `libc` | core | the C library's test program passes (`ctest: PASS`, about 460 checks); a C program run from the Terminal sees a terminal on stdin and stdout, reads a key with a time limit in raw mode and then a typed line, and reports through `syslog` (`%m` included, filtered priorities dropped) |
| `symlinks` | core | `ln -s` in the Terminal on ext4 `/home` and reading through the link; a missing folder and an existing name are refused; `e2fsck` clean |
| `services` | core | three boots in text mode: a service that crashes comes back, one that always crashes is given up, an ordinary user is refused every change (also by raw requests and with the places for clients taken), a stubborn one is killed, the killed manager comes back, `disable` and `enable` last over a boot; `httpd` serves the host (`tests/fixtures/web_client.py`: ranges, dates, keep-alive, ways out of the folder, wrong requests, 300 clients that vanish, 300 that say nothing, slow ones, 150 at once) |
| `peer` | core | two machines on one network, in text mode (`selftest peer`): nothing listens before `peer on`; both show the same code when they pair; a folder is sent and compared, never overwritten, refused by the user, and goes on after it broke off; the shared folder without hidden files and links; commands with the right password only, not as root; noise and mute connections; an ended pairing and another key are refused |
| `server-limits` | core | `selftest server`: 220 sockets in one program, 64 clients at once, clients that vanish before they are accepted, one that finds the queue full and gets in later, one that reads the end after the server has closed, one that finds the places of the web server taken, listeners until the memory for them is used up; logs what a socket costs |
| `start-menu` | core | a right click on an app pins it to the bar and unpins it; the arrow keys choose an app, also when they are pressed faster than the screen is drawn, and Enter opens it |
| `notifications` | core | notifications are refused when empty or too long, listed and removed, limited to 10 a minute per program; one appears on the screen and a click on it opens Notepad; Do not disturb keeps a post without showing it |
| `permissions` | security | a program that is not of the system asks before a picture of the screen: refused with Enter, not asked again, also not for the `shot` that it starts, while a typed `shot` works; settings are allowed with Tab and Space; both answers are there after a restart; Settings changes one; a changed file is asked about again |
| `lock-screen` | security | Win+L locks over the session; nothing of the windows shows and keys reach no window; three wrong passwords are refused (each delayed), the right one unlocks; the password is removed again |

### What the self-test covers

`userland/system/selftest` runs at every boot and prints `selftest: PASS` only if all of these hold:
two processes interleave (preemption); executing a data page, passing a kernel pointer,
writing through a null pointer and writing to code each kill only the offending process;
W+X mappings are refused; FPU state is per process; threads and futex mutexes;
`mprotect` RW→RX; `getrandom`; pipes as a child's standard I/O; audio plays in real time;
signals (`userland/system/selftest/src/signals.rs`): a handler runs, integer and FPU registers are
identical with and without a signal in the middle of a computation, a blocked signal waits
for unblocking, a null write reaches a `SIGSEGV` handler, `SIGTERM` ends a process, an
ignored signal is dropped, `SLEEP` ends with `EINTR`, `SIGCHLD` reaches the parent; and the
negative cases: `SIGKILL`/stop signals and out-of-range numbers refused, kernel-address
handlers refused, no such process, `SIG_RETURN` without a frame ends the caller, a forged
frame with a kernel program counter ends the caller, and a forged frame asking for IOPL 3 /
EL1 and an invalid MXCSR resumes in user mode;
`POLL` (`userland/system/selftest/src/polls.rs`): pipe readiness, `HUP`/`ERR` after the other end
closes, a poll sleeping until another thread writes (also with a timeout near 2^64 ms), the
time limit, `EINTR` from a signal, and the negative cases: unopened descriptors give `NVAL`,
negative ones are skipped, more than 256 entries or a count near 2^64 give `EINVAL`, and a
kernel-address array ends the caller;
file calls (`userland/system/selftest/src/files.rs`): `DUP`, `FCNTL` (`DUPFD`, `GETFL`), `FTRUNCATE`
shrinking and growing with zeros and `FSTAT` on `/tmp` and on ext4 `/home`, `CHDIR`/`GETCWD`
with relative paths; and the negative cases: unopened descriptors, a full descriptor table
(`EMFILE`), `DUPFD` past the table, sizes of 2^62 and 2^64, a read-only file, a pipe, `CHDIR`
to a file or a missing directory, a too-small `GETCWD` buffer (nothing written) and a path
that is not UTF-8; symbolic links on `/tmp` and ext4 (relative, absolute, chained, loops give
`ELOOP`, an empty target given as a dangling pointer is `EINVAL`, not a kill);
shared memory (`userland/system/selftest/src/shm.rs`): an object shared with a child, kept while mapped
and freed after, a file mapping is a private copy; and the negative cases: past the end,
misaligned offsets, W+X, a pipe, a write-only file, sizes of 0, 2^40 and more than memory;
the machine to itself (`userland/system/selftest/src/netcalls.rs`): 300 KB over 127.0.0.1 and `::1`, a closed
port, a datagram and a ping;
local sockets (`userland/system/selftest/src/locals.rs`): a pair both ways, a client process talking to
a server (each sees the other's pid), data before a close then end of file and `EPIPE`, names
taken (`EADDRINUSE`) and freed when the listener closes (a waiting client reads end of file),
a full queue gives `EAGAIN`, `POLL` readiness, a signal ends a blocking accept or read with
`EINTR`; and 17 refusals (empty, too long or NUL names, backlog 0 or too big, unknown flags,
accept on a pipe or a connected socket, reading a listener, nobody listening);
pseudo-terminals (`userland/system/selftest/src/ptys.rs`): lines and echo, Backspace (a whole UTF-8
character), Ctrl+U, nothing readable before Enter, an end of file between two lines stays
between them, raw mode (keys unechoed, Ctrl+C as a byte), CR LF output, Ctrl+C and a resize
reaching a child as `SIGINT`/`SIGWINCH`, closing the master ending the child with `SIGHUP`;
and the negative cases: an over-long line is cut at 4096 bytes, a flood of keys never blocks
the typist, `ENOTTY` on a pipe, bad sizes, modes, commands and pids;
users and permissions (`userland/system/selftest/src/perms.rs`, run as root, with children that switch
to an ordinary user): account names, root's `chmod`/`chown`, and what another user is refused:
reading a private file, writing a public one, creating, removing, renaming or linking in a
directory not theirs, searching or listing a private folder, changing others' files, running
a file without execute permission (root too), removing or renaming root's file in sticky
`/tmp`; signals and kills to root's processes; `ELEVATE` with a wrong password (after a
wait) and over-long input, `PASSWD` refusals, programs started as another user (only by root, and only
ones that this user may run), the names of the system's sockets, the account file unreadable; `/home` owners.
It never sets a password: the `users` boot case does that on the test disk.
What needs the user's agreement (`userland/system/selftest/src/asks.rs`): while it acts for a script the
self-test is refused settings, pictures of the screen, notifications of others, ending and signalling
programs that it did not start and taking a terminal away, and so are its threads, a program of the system that
it starts, and one that claims to be typed; its own children and the volume stay free; it can neither read
nor change answers; afterwards everything works again. A program in `/tmp` is refused in the background and allowed
when typed. If the user has switched the questions off, only the refused changes of answers are checked.
Disks for the installer (`userland/system/selftest/src/disks.rs`): the disk list; `DISK_OPEN` refuses
an empty, over-long or non-UTF-8 name, bad flags, an unknown disk, the disk with `/home`
and the boot disk (`EBUSY`), and every disk to an ordinary user (`EPERM`); on a free disk
(only read, never written) partial sectors and unaligned offsets give `EINVAL`, the end
gives 0 bytes, a read-only descriptor cannot write, a second writer gets `EBUSY`; the boot
files (`BOOT_FILE`): the kernel starts with the ELF magic, reads at or past the end give
nothing, unknown files `EINVAL`; free space (`DISK_SPACE`): it falls and rises with a file in
`/home`, `EINVAL` where there is no disk, a bad pointer kills. The kernel also probes
every disk when it appears: reads past the end, with an overflowing LBA or of a partial
sector must fail (`range checks ok`).

Environment variables (`userland/system/selftest/src/env.rs`): a child gets those it was given, none, or
32 KiB of them; `EINVAL` for text that is no variable and for unknown flags, `E2BIG` past the
limit, a bad pointer kills; callers that do not know the flag go on working.

Fonts (`userland/system/selftest/src/fonts.rs`): text in Cyrillic, Greek, Vietnamese, Thai, Chinese,
Japanese and Korean has a glyph for every character and draws ink in regular and bold;
unassigned (U+0378, U+10FFFF) and private-use characters have none, and drawing them or
empty text does no harm.

The C library (`userland/system/ctest/ctest.c`, built when clang is installed; without it the
self-test says `no C programs in this build`): about 460 checks in 23 groups, each
reported (`ctest: memory ok`): strings and character classes (also outside `unsigned
char`); `strtol`/`strtod` with overflow (`ERANGE`), bad bases (`EINVAL`) and no digits;
`malloc` of impossible sizes and alignments (`ENOMEM`, `EINVAL`, the old block kept by a
failed `realloc`); `printf` conversions (exact `%f`, `%e`, `%g`, `%a`, `long double`,
truncation, a 99999999-wide field gives `EOVERFLOW`, a NULL format `EINVAL`) and `scanf`
(scan sets, `%n`, EOF on empty input, partial matches); streams (wrong modes `EINVAL`,
missing files `ENOENT`, writing a read stream sets the error, foreign `FILE` pointers
`EBADF`); POSIX files (descriptors that are not open, unknown flags, seeks before the start
or past 2^63, `O_EXCL`, `ENOTDIR`, `EISDIR`, `ENOTEMPTY`, `ERANGE` from a small `getcwd`
buffer, links and `realpath`); time (the calendar around 1970 and leap days, `strftime`
that does not fit, bad `nanosleep` and clock ids); mathematics (`EDOM`, `ERANGE` with
arguments the compiler cannot fold); `setjmp`, `sigsetjmp` and signals (handlers, blocked
and then delivered, `SIGKILL` and bad numbers refused); the environment, the "C" locale
and `getopt`; and `posix_spawn` with exit statuses, a pipe as the child's stdout, children
that crash (`SIGSEGV`), abort or fail an `assert` (`SIGABRT`), `ECHILD`, `ENOENT`, and
`fork`/`exec` refused with `ENOSYS`; locks (`locks`) seen from another program, given back at
any close, a circle of two programs (`EDEADLK`), a wait that a signal ends (`EINTR`); `alarm`
and `setitimer` (`timers`); two names of one file, file times, four threads that create the same
files with `O_EXCL`, `F_SETFL` (`names`, in `/tmp` and `/home`); `system` and `popen` (`shell`);
`termios.h`, `fenv.h` and `complex.h`.

And the system-call edge cases (`userland/system/selftest/src/edge.rs`, also `selftest edge`):

| Check | Guards against |
|---|---|
| a path that is not UTF-8 gives `EINVAL` and the caller lives | treating bad text like a bad pointer and killing the app |
| a spawn argument list over 4 KiB gives `E2BIG` | silently cutting arguments |
| unmapping one page in the middle of an area keeps the others | `munmap` removing the whole area |
| touching the unmapped page faults | stale mappings |
| `munmap` / `mprotect` with a length near 2^64 give `EINVAL` and change nothing | address arithmetic overflow |
| `munmap` of nothing, misaligned or empty gives `EINVAL` | |
| while two threads write to an area that a third one unmaps, new memory of another process stays zero (`guard.rs`; `selftest guard-long MS` goes on for so long) | pages given back before every processor had forgotten them |
| a thread with an entry or a stack outside of user space is `EINVAL`; a program whose entry is not in an executable segment, or with a segment in the last page of user space, is `ENOEXEC` (`guard.rs`) | addresses taken over unchecked: an x86 processor faults on some of them while still in the kernel |
| a file that somebody else makes between the look and the creation of `open(CREATE)` keeps its rights; a link that leads nowhere is `ENOENT` (`guard.rs`) | the second look without a permission check |
| a futex wait with a timeout near 2^64 ms waits and is woken | deadline overflow (an immediate time-out) |
| waiting for a process with a timeout near 2^64 ms waits until it ends | the same, in `WAIT` |
| a process cannot take unlimited file locks (`ENOLCK`); ranges, kinds and commands that are none are `EINVAL` | the same, in `FILE_LOCK` |
| a process cannot create unlimited timers | unbounded kernel memory per process |
| a write at offset 2^62, 2^63−1 or 1 TiB in `/tmp` (and past ext4's limit in `/home`) gives `ENOSPC`; the file stays usable | the RAM file system resizing without checks: one write panicked the kernel |

## Writing a case

A case is a text file `tests/cases/<name>.test`:

```text
about: One line saying what the case shows
arch: all                               # all | x86_64 | aarch64
fixture: fresh-home, http               # set up before the boot
machine: usb-hid, disk=nvme             # QEMU devices and boot entry
markers: selftest: PASS | on /home      # serial text before the script starts
after: expect: ok /home/x.txt           # serial text after the script
forbidden: killed                       # serial text that must never appear
panics: 1                               # the kernel fails this often, on purpose (default 0)
timeout: 300                            # seconds (default 120)
script:
key meta_l
type terminal
key ret
wait wm: terminal is on the screen
type run selftest expect /home/x.txt hello
key ret
post:
e2fsck-clean
```

Markers are separated by ` | `. `${HOST_IP}` (10.0.2.2, the host as the guest sees it)
and the fixture variables (`${HTTP_PORT}`, `${TLS13_PORT}`, ...) are replaced
everywhere. A kernel panic, a blank screen, a missing marker, a failed script step or a
failed post check fails the case.

**Fixtures** (`tools/ochre/src/fixtures.rs`):

| Fixture | Effect | Variables |
|---|---|---|
| `fresh-home` | a new ext4 `/home`, which is thrown away after the case | |
| `http` | `tests/fixtures/http_server.py` on the host | `HTTP_PORT` |
| `ipp` | `tests/fixtures/ipp_printer.py`, a printer: `/ipp/print` reads PDF, `/ipp/raster` takes PWG Raster | `IPP_PORT` |
| `media-files` | a new `/home` with the films and songs of the host tests of Video and Music in `Videos` and `Music` | |
| `update-web` | releases for `update install` in folders of a web server: `good` (this build with a higher number, signed with the key of this computer) and those that must be refused, `unsigned`, `forged`, `older`, `other`, `damaged`, `cut` | `HTTP_PORT`, `NEWER` |
| `ipv6-router` | `tests/fixtures/ipv6_router.py` is the network of the first card: two IPv6 routers, a DHCPv6 and a name server, a web server that checks where a request comes from; no IPv4 | `NETDEV` (used by the suite in place of QEMU's own network) |
| `burst` | `tests/fixtures/burst.py` is the network of the first card: it answers a ping of the guest with 200 at once, and itself only when all of them have been answered | `NETDEV` |
| `tls` | `tests/fixtures/tls_server.py` (makes a test CA, certificates and revocation lists); the CA and its list are copied to `/home/certs`, a client certificate with its key to `/home/client.pem` | `TLS13_PORT`, `TLS12_PORT`, `EXPIRED_PORT`, `WRONGNAME_PORT`, `SELFSIGNED_PORT`, `REVOKED_PORT`, `LISTED_PORT`, `UNLISTED_PORT`, `NOLIST_PORT`, `CLIENT_PORT` |
| `mail` | `tests/fixtures/mail_server.py`: a mailbox with IMAP and SMTP, whose messages stay on the host (`me@example.com`, password `ochre-mail`); its test CA is copied to `/home/certs` | `IMAPS_PORT`, `IMAP_PORT` and `SMTP_PORT` (both STARTTLS), `SMTPS_PORT`, `BADMAIL_PORT` (a certificate of nobody) |
| `usb-stick` | a FAT32 stick with `/hello.txt` (`hello-from-usb`) | |
| `usb-stick-dirty` | the same, damaged by `tests/fixtures/damage_fat.py` | |
| `usb-stick-exfat` | an exFAT stick with `/hello.txt`, made with `libs/storage/exfat` | |
| `usb-stick-exfat-dirty` | the same, as it is when it was pulled out while in use | |
| `sd-card` | a 64 MiB FAT32 SD card image with `/hello.txt` (`hello-from-sd`), used by the `sdcard` machine option | `SD_IMG_JSON` (its path, escaped for QMP JSON) |
| `sd-card-hc` | the same as a 4 GiB (sparse) high-capacity card | `SD_IMG_JSON` |
| `home-errors` | `/home` with the error flag set and a data block freed in the bitmap | |
| `pkg-repo` | a static HTTP server (`static_server.py`) with package repositories made from `userland/system/hello` under other names: `old/` and `good/` (Greeter 1.0.0 and 1.1.0), `badsig/` (index changed after signing), `otherkey/` (signed with an untrusted key), `badhash/` (Broken 2.0.0 whose file differs from the index) | `${HTTP_PORT}` |
| `foreign-owners` | a fresh `/home` whose files belong to uid/gid 1001 (what `mkfs.ext4 -d` leaves when the build runs as an ordinary user, as on CI runners) | |
| `system-folder` | a fresh `/home` with `/home/.ochre` of root: a valid `passwd` with one more account (`kept`, 1005), and `groups`, `mode` and `reset` of uid 1000 | |
| `foreign-system-folder` | the same, but all of it belongs to uid 1000 and `passwd` gives that account another name | |
| `app-files` | a fresh `/home` with `/hello.oapp`, made from `userland/system/hello`, and `/broken.oapp`, half of it; neither has the permission to run | |

**Machine options**: `usb-hid`, `usb-hub`, `wav` (record sound), `gic2`, `acpi-off`,
`iommu` (x86_64: an IOMMU of AMD, and the device `edu`, which copies memory),
`disk=virtio|ahci|nvme|ide|scsi`, `net=none` or cards joined by `+` (`e1000`, `virtio`, `rtl8139`, `igb`, `e1000e`,
`usb` for QEMU's `usb-net`, `user` for the architecture's default PCI card; e.g. `net=user+usb`;
each card has its own user network, the devices are `nic0`, `nic1`, ... and `usbnet<N>`),
`gpu=std|virtio`, `smp=N`, `audio=hda|ac97|sb16|virtio|none`, `rng` (a virtio entropy device) or
`rng=slow` (rate-limited to 8 bytes per 2 s), `sdcard` (an SD host controller, `sdhci-pci`, with
the `sd-card` fixture's image in its slot as `sdcard0` when there is one),
`boot=normal|verbose|safe|recovery|text|install`, `cmdline=<word>` (added to the kernel command
line of every boot entry; lower-case letters, digits and `=._-`), `disk2=<MiB>` (a blank
extra virtio disk), `fwd=tcp:PORT` (a free host port reaches the guest's PORT on the first
card; the script gets it as `${FWD_PORT}`, e.g. for a `host` step that connects to a server
in the guest), `second` (a second machine with a `/home` of its own on the same virtual network,
without a way to the host; script steps that begin with `2 ` are for it, and its log is added to that
of the case). The `http` fixture also runs a UDP echo service (`${UDP_PORT}`). Interactive
runs can forward ports with `OCHRE_HOSTFWD=tcp:127.0.0.1:8080-:80` (several separated by `;`).

**Script steps** (`tools/ochre/src/qmp.rs`): `key a` / `key ctrl+s` (QEMU qcodes), `type text`,
`move x y`, `rel dx dy`, `screen w h`, `click` / `dclick` (or `click x y`: move, then
click), `rclick` / `mclick` (right / middle button, optionally `x y`), `wheel n` /
`hwheel n` (n steps; positive down or right), `down`, `up`, `device id`,
`press key` / `release key` (hold a key, e.g. Alt for the switcher), `sleep ms`, `wait text` (30 s, fails the case if it never appears), `waitn n text`
(until it appears n times, e.g. after a reboot), `shot name` (`shot name 1` for the second output), `monitor 1 1280 720` and `monitor 1 off`
(plug a monitor into an output, with `machine: screens=2`), `changed a b x y w h`
(fails unless that area differs between screenshots `a` and `b`: catches windows that
stop repainting), `qmp {json}`, `host command` (a shell command on the host with
`$OCHRE_HOME_IMG` set; in WSL on Windows). Pointer moves are absolute: a case that
clicks needs `machine: usb-hid` (the USB tablet; x86_64's PS/2 mouse is relative). A step
with wrong arguments (`move 10`, `sleep soon`, `click 5`) fails the case instead of being
skipped.

**Post checks**: `e2fsck-clean`, `home-file PATH TEXT` (one `*` in the name stands for anything), `usb-fsck-clean`, `usb-exfat-clean` (with `fsck.exfat` too if it is there), `usb-exfat-file PATH TEXT`, `sd-fsck-clean`,
`sd-file PATH TEXT` (the file on the SD card image contains TEXT), `wav-sound`,
`disk2-blank` (the extra disk is still all zeros), `installed-boots` (QEMU starts again from
the extra disk alone, without the boot medium and the /home disk, and must reach the
self-test's PASS with `/home` on that disk; log in `build/suite-<arch>-installed-boot.log`), `installed-runs NAME` (the same
disk again, with the machine and the steps of `tests/cases/installed/NAME.test`; `boot=text` there means
that the text mode is expected).

Tips:

- Prefer the keyboard to coordinates: <kbd>Win</kbd>, type an app's name, <kbd>Enter</kbd>
  opens it, and `wait wm: <name> is on the screen` waits until its window is there and takes
  what is typed. (`wait apps/<name>`, the kernel's `proc: started` line, is too early for that.)
- The Terminal's `run <program>` starts a program in the background; its output goes to
  the serial log, so `run selftest expect <file> <text>` turns a file check into a
  marker (`expect: ok <file>`).
- A failed case leaves `build/hang-<arch>.txt` (every CPU's registers, twice) and the
  last 60 serial lines in the output.
- When QEMU itself stops answering (three commands of its monitor in a row, 10 s each), the
  case runs once more and the report says so. `build/hang-<arch>-<case>.txt` then has what
  the command in `OCHRE_STACKS` prints about the process.
- Cases with a machine inside (`cmdline=vm=...`) are emulated with one thread for all
  processors. With a thread for each, QEMU 8.2 and 11.1 now and then (5 of 40 runs of one
  minute) reset the computer without a word of Ochre: when the inner machine stops, QEMU
  goes on with its nested page tables for Ochre itself. With one thread: none of 80.

To look at a program without booting: `ochre preview` ([APPS.md](APPS.md#preview)).

## Host test details

- `libs/storage/ext4`: images made by `mkfs.ext4`, changed through the crate, then `e2fsck -fn`
  must be clean and `debugfs` must read the same data; journal replay against logs
  written by `debugfs` and by a simulated crash; random damage must never panic and the
  checker must repair what `e2fsck` complains about. `tests/features.rs` compares random
  operations with a model on volumes with inline data, quota, projects and clusters, also
  full ones. `EXT4_TEST_ROUNDS=1000` tries more random damage (80 rounds otherwise),
  `EXT4_TEST_VERBOSE=1` shows it, and `EXT4_TEST_MOUNT=1`, for tests built for WSL and run
  there as root, also lets the host's ext4 driver read and write the volumes.
- `libs/storage/exfat`: a long series of changes against a model, remounted and checked; the
  boot region, entry sets and hashes against the specification's figures; sectors of 4096 bytes; a
  full volume; writes that stop at every moment, then a repair after which nothing is wrong and
  nothing older is lost; extreme values in every field with right checksums and thousands of
  changed bytes: never a panic or a loop without end. Both ways with exfatprogs (`mkfs.exfat`,
  `fsck.exfat`) if it is installed, as in CI
- `libs/storage/fat`: interoperability with mtools and `fsck.fat`, an in-memory file system
  model, and corruption/repair of the checker.
- `libs/graphics/image`: round trips, every truncation of valid files, and mutated inputs must
  not panic.
- `libs/system/abi`: structure sizes (no hidden padding), saturating rectangle arithmetic.
- `libs/system/aml`: AML encoded by hand from the specification's grammar: sleep packages,
  methods with loops and arithmetic, name resolution (scopes, `^`, `\`), I/O and index
  fields, `Notify` from `_EVT`, devices by `_HID`, buffers and buffer fields, `_OSI`; and
  hostile tables: endless loops and recursion, 2000-deep nesting, huge buffers and
  packages, fields outside their region, every truncation and single-byte change of a
  table, 3000 random tables, looping aliases. None may panic.
- `userland/shell/qb` (in the workspace `userland`): `tests/programs.rs` compiles and runs programs
  as in the system: arguments and results, mistakes with their file and line, hints for scripts of the
  earlier language, what is kept, the library, the modules of Ochre, a screen, the scripts of
  `assets/basic`, and every program in `docs/BASIC.md` and the manual. `userland/vendor/qbnex` has the
  tests of QBNex itself (`cargo test --workspace < /dev/null` there).
- `libs/system/sha256`: FIPS 180-4 vectors, HMAC (RFC 4231) and PBKDF2 (RFC 7914) vectors.
- `libs/storage/ext4` also checks owners and modes against `debugfs` (ids above 65535, sticky
  bits, `chmod`/`chown` refusals).
- `ochre`: command line, case files, QMP JSON escaping, screenshot and WAV analysis.
- `tools/hostcmd`: Windows → WSL path translation.
- `libs/storage/sdcard`: SD command register encoding, CSD 1.0 and 2.0 capacities (64 MiB to 2 TiB),
  write protection, CSD structures 2 and 3, impossible block lengths and all-zero/all-one
  registers refused; OCR and SEND_IF_COND checks, card status error bits, R6 addresses with
  error bits refused, byte addresses past 32 bits refused, clock dividers for 2.00 and 3.00
  controllers (never a zero divisor), the CID product name with non-ASCII bytes replaced.
- `libs/storage/gpt`: tables as the installer writes them, and tables with impossible entry sizes, cut
  off or random: only partitions that are on the disk are found.
- `libs/system/usbhid`: the reports of a mouse and a tablet; every change of one byte in their
  descriptors, sizes and counts that overflow, and random descriptors with random reports never
  panic, and the number of fields has a limit.
- `libs/system/permit`: who needs whose yes, one no in a chain, no desktop, a console, everything allowed; the
  file with the answers there and back, damaged lines, paths with odd characters, an older file with
  fewer kinds; a changed file and its new answer; one question at a time.
- `libs/net/usbnet`: CDC-ECM and RNDIS functions found in configuration descriptors (the three
  RNDIS class codes, a data interface without a union descriptor); ACM modems, mass
  storage, HID and vendor interfaces, missing or wrong-class data interfaces, interrupt
  pipes instead of bulk ones and zero packet sizes are refused; every truncation and
  single-byte change of a descriptor never panics; RNDIS messages built and parsed,
  responses with short or oversized lengths and data offsets outside the message refused;
  packet messages with MessageLength 0, data outside the message or overflowing offsets
  end the transfer, frames under 14 or over 1514 bytes are dropped; MAC address strings
  (not hex, too short, multicast); ECM notifications; how frames end with a short packet.
- `libs/graphics/alovira-virgl`: against a card that only checks the commands: everything they name
  is there, nothing stays after 20 frames, a card that has stopped or has no memory left and
  everything that is not supported give an error, never a panic. What a real card draws is not
  covered by any automatic test: that needs QEMU with `virtio-gpu-gl-pci` and a display with
  OpenGL.
- `libs/storage/backup`: a home folder in memory goes into an archive and comes back with owners,
  permissions, times and links; the archive opens with `libs/storage/archive`; newer files, one
  folder, a disk that is full at every point, files that cannot be read, leftovers of a power cut,
  links and names that lead out of the folder, and archives that are cut or changed at every
  seventh byte: those change nothing
- `libs/storage/archive`: zip, tar, tar.gz and gzip written by `zip`, `tar` and `gzip` read
  back; ours accepted by `unzip -t`, `tar` and `gzip -t`; names with `..`, absolute
  paths and drive letters refused (also from archives made by Python's zipfile and
  tarfile); a 50 MB zip bomb and too many entries stop at the limits; every
  truncation and 3000 single-byte changes of each kind give errors, never a panic;
  bad CRCs and header sums; encrypted entries refused. The same for `.xz`, `.zst` and `.7z`
  (`tests/more.rs`), with files made by 7-Zip, libzstd and `xz`; also a window or dictionary
  of gigabytes refused, and no changed byte that gives other contents without an error.
- `libs/system/cmath`: every function of `math.h` against the host's C library over 200 000
  arguments each (spread over all binades, huge arguments for the trigonometric
  functions), worst error at most 1–3 ulps; the special values of C11 Annex F (signed
  zeros, infinities, NaN, poles); reference values for `erf`, `erfc`, `tgamma`,
  `lgamma`; series that must end for every argument (`erf(0)` used to loop); exact
  `fmod`, `floor`, `rint`, `scalbn`; `long double` conversions.

Tests that need a tool that is not installed print `skipping` and pass.
