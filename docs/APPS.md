# Writing an app

An app is a program in Rust that draws its window with [Alovira](https://crates.io/crates/alovira),
through the bridge `libs/graphics/alovira-ochre`. It may use Rust's standard library. Programs in C work too,
without windows: see [below](#programs-in-c). How apps should look: [DESIGN.md](DESIGN.md).

You need the source of Ochre and Rust. `ochre` runs in the folder of Ochre.

## From nothing to an app

```sh
ochre new-app ../stars                 # a project of its own, next to Ochre
ochre preview ../stars                 # a picture of it: build/preview/stars.png
ochre app ../stars                     # build/apps/stars-0.1.0.oapp, for both processors
ochre put build/apps/stars-0.1.0.oapp /    # into /home of the virtual machine
ochre run
```

In Ochre, open the file in Files. The virtual machine has to be off while you `put` files.

`ochre new-app stars`, with a name and no folder, makes a program of the system in `userland/`
instead. `ochre build` puts it into `/sys/apps`. Names have up to 32 lower-case letters, digits
and `-`, and start with a letter.

## Preview

`ochre preview` builds the app for your computer and runs it without Ochre. It opens no window:
it plays your steps and writes pictures.

```sh
ochre preview ../stars --lang th --dark --size 420x400
ochre preview ../stars --script "click 100 110; type milk; key ret; shot added" -o pictures
ochre preview calc --script "key 7; key 8"
```

`ochre preview --help` lists the options and steps. Positions are pixels of the picture, where
the title bar is the upper 44. Arguments of the program go behind `--`; Git Bash on Windows changes
those that begin with `/`, unless `MSYS_NO_PATHCONV=1` is set. Use `real MS` to wait for work in threads. `/home` is
`build/preview/root/home` and stays between runs, so you can put test files there.

It is a stand-in, not Ochre: no network and no sound, other programs do not start, and what it says
about disks, memory and processes is made up. Programs in C and programs that use `std::os::ochre`
have no preview. On Windows it takes a free drive letter while it runs. If ochre itself is stopped by
force the letter stays: `subst` lists it and `subst Z: /D` removes it. Elsewhere it needs
`unshare -Urm`.

## The program

```rust
use std::sync::mpsc::{Receiver, channel};

use alovira::prelude::*;
use alovira::{FileDialog, icons, is_thai, kit, sound, waker};

#[derive(Default)]
struct Words {
    count: Option<Result<usize, String>>,
    work: Option<Receiver<Result<usize, String>>>,
}

/// Two languages, for words that the system does not know.
fn say(english: &'static str, thai: &'static str) -> &'static str {
    if is_thai() { thai } else { english }
}

impl Program for Words {
    /// In the title bar: what the program does most.
    fn header(&mut self, ui: &mut Ui) {
        if ui.add(Button::new(tr("Open")).icon(icons::FOLDER)).clicked {
            ui.ctx.choose_files(FileDialog::open("text").kind("Text", &["txt", "md"]).starts_in("/home"));
        }
    }

    /// The window. Runs for every frame, so nothing slow belongs here.
    fn ui(&mut self, ui: &mut Ui) {
        // The answer comes in a later frame.
        if let Some(path) = ui.ctx.chosen_files("text").and_then(|all| all.into_iter().next()) {
            let (send, work) = channel();
            let wake = waker();
            std::thread::spawn(move || {
                let words = std::fs::read_to_string(path).map(|t| t.split_whitespace().count());
                _ = send.send(words.map_err(|e| e.to_string()));
                wake.wake();
            });
            self.work = Some(work);
        }
        if let Some(count) = self.work.as_ref().and_then(|w| w.try_recv().ok()) {
            self.work = None;
            sound::play(if count.is_ok() { "done" } else { "error" });
            self.count = Some(count);
        }
        match &self.count {
            None => _ = kit::empty(ui, icons::FOLDER, say("No file yet", "ยังไม่มีไฟล์"), say("Open a text to count its words.", "เปิดข้อความเพื่อนับคำ"), None),
            Some(Ok(n)) => _ = ui.padded(24.0, |ui| ui.heading(format!("{n} {}", say("words", "คำ")))),
            Some(Err(e)) => _ = ui.padded(24.0, |ui| Banner::error(e.as_str()).show(ui)),
        }
    }
}

fn main() {
    App::new("Words").size(420.0, 300.0).run_program(Words::default());
}
```

**`Program`** has one function that you must write, `ui`. The others are optional: `header`,
`bar_color` (a color for the whole title bar, which then has no icon and no title), `setup` (once,
before the first frame), `close_requested` (return `false` to stay open) and `system_event` (events
as the system sent them). A closure is a program too: `App::new("Hi").run(|ui: &mut Ui| …)`.

**`App`** has `size`, `position`, `fixed_size`, `frameless`, `frosted`, `transparent` and `flags`.
`App::new(…).open("name")` opens one more window of a running program. `ui` runs for each window,
and `ui.ctx.window()` tells which one it is; the first has the name `""`.

**`kit`** has the layouts that programs share: `page`, `sections` with `sections_menu`, `beside`,
`empty` and `shelf`, and the pieces for a page: `card`, `plate`, `headline`, `badge`, `facts`, `stats`
and `meter`. The app `showcase` in ochre-registry shows the widgets.

**Files.** Use `std::fs`. The files of the user are in `/home`; `/sys` cannot be written. A program
opened with a file gets its path in `std::env::args`. `alovira::files::open(path)` opens a file with
the program for it.

**Threads.** Do slow work in a thread and call `waker().wake()` when there is something to draw.

**Sound.** `sound::play` plays `done`, `error`, `notify` and the others in `assets/sounds`, unless
the user turned them off. `rt::audio::Stream` plays samples of your own.

**Settings of the system.** Colors, language and font are followed by themselves. The others are in
`rt::config_get(abi::config::…)`; `alovira::abi` has the names.

**Languages.** `tr("Open")` gives the Thai of the system, from `assets/lang/th.txt`. A program of
the system adds its texts there. An app of its own brings a file of the same form and names it once,
at the start of `main`: `alovira::add_words(include_str!("th.txt"));`. For a few texts `is_thai()`,
as above, is enough.

`rt` is a library of its own. To use it, copy the line for `alovira` in your Cargo.toml to
`rt = { path = "…/libs/system/rt" }`, with the same path before `libs`.

## What is in an app file

An `.oapp` is a zip archive:

| Name | What it is | Where it comes from |
|---|---|---|
| `PACKAGE` | name, version, titles, summary, category, files it opens | `[package]` and `[package.metadata.ochre]` in Cargo.toml |
| `bin/x86_64`, `bin/aarch64` | the program, one or both | the build; `--arch x86_64` makes one only |
| `icon.png` | square, 32 to 512 pixels | `icon.png` next to Cargo.toml |
| `files/…` | what the program needs | the folder `files/` next to Cargo.toml |

`rt::app::file("levels/1.txt")` reads `files/levels/1.txt`, in Ochre and in the preview.

The file may have 64 MB, a program 128 MB unpacked. `ochre app` and the registry refuse what is
larger or not complete. `ochre pack FOLDER` makes an app file from a folder that already looks
like this table, whatever built the programs.

An app in BASIC needs no build: a folder with `PACKAGE`, `icon.png` and the program `files/app.bas` is
enough for `ochre app FOLDER` and `ochre pack FOLDER`. It has no `bin/` and runs on every processor;
see [BASIC.md](BASIC.md).

An app that opens files says which: `opens = "svg svgz"` in `[package.metadata.ochre]`, or
`opens: svg svgz` in `PACKAGE`. Once it is among the apps, a double click on such a file starts it
with the path as its argument. Files that Ochre has a program for keep that program, and Files offers
the app under *Open with*. If nothing here opens a file, Ochre says so and searches the App Store for
its ending, so an app with the right `opens` is found there.

**Opening one.** A file from outside has no permission to run. Ochre then shows its name, version
and summary, and says that an app can read and change the files of the user. *Open* starts it and
does not ask again, *Add to the apps* copies it to `/home/apps`. On a USB stick it asks every time.
There is no sandbox: an app has the rights of the user who starts it.

**Asking the user.** The first time that an app takes a picture of the screen, changes a setting of
the system, shuts down, ends a program that it did not start, or reads the notifications of others,
Ochre asks the user. The call waits for the answer. If it is no, now or at some time before, the call
gives `EPERM`; say what does not work then, and go on. Nothing has to be declared or asked for. The
volume, the clipboard and notifications of the app itself need no answer. Copy passwords with
`rt::win::clip_set_secret`, so that the list of what was copied (Win+V) leaves them out. A new version of the app
is asked about again. A program that runs scripts calls `rt::permission::act_for` first, so that
the question is about the script.

## Publishing

Put the project on GitHub with a licence. The libraries of Ochre that an app is built with are under
the GPL 3.0, so the licence has to go together with it; `new-app` writes `GPL-3.0-only`. The workflow that `new-app` made builds the app for every
tag like `v1.0.0` and puts the file into a release. Then add one line to the registry with a pull
request: [CONTRIBUTING.md of ochre-registry](https://github.com/thirawat27/ochre-registry/blob/main/CONTRIBUTING.md). The App Store shows the app after
the merge. `ochre registry check ../ochre-registry/sources/stars.txt` checks the same things before.

## Programs in C

`ochre app FOLDER` builds the `.c` files of a folder too. Instead of a Cargo.toml it needs a file
`PACKAGE`:

```text
name: hi
version: 1.0
title: Hi
summary: Says hi
category: other
```

`ochre.h` has windows, text and sound (`userland/ports/life` is an example). It needs clang and ld.lld. More:
[C.md](C.md).
