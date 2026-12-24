# The look of Ochre

How the desktop and the programs are laid out, and the rules a new screen follows. They are
drawn with [Alovira](https://github.com/thirawat27/Alovira) through `libs/graphics/alovira-ochre`; the
kernel only composes windows (see [ARCHITECTURE.md](ARCHITECTURE.md)). How to write a program:
[APPS.md](APPS.md).

Ochre is a pigment out of the ground. The system is one dark seam of it at the edge of the screen,
and everything that belongs to the system is made of that seam. Programs are light or dark as the
user likes, so it is always clear what is the system and what is a program.

## The desktop

```
┌────────────────────────────────────┐   ┌────────────────────────────────────┐
│ ▣ files of                         │   │                                    │
│ ▣ /home/Desktop                    │   ├────────────────────┐   the         │
│                                    │   │ Search      name ⏻ │   programs    │
│                                    │   │ Everyday  System   │   stay where  │
│ 10:44                              │   │ ▣ Files   ▣ Disks  │   they are    │
│ Thursday 26 November               │   │ ▣ Notepad ▣ Store  │               │
├───┬────────────────────────────────┤   ├───┬────────────────┴───────────────┤
│ ◎ │ ▣ ▣ ▣ ▣ ▣              EN 10:44│   │ ◎ │ ▣ ▣ ▣ ▣ ▣              EN 10:44│
└───┴────────────────────────────────┘   └───┴────────────────────────────────┘
  nothing open                             a sheet
```

- **Bar**: the full width of the lower edge, `abi::win::BAR_H` (56) high. First the button for the
  apps, then pinned programs, then others that have a window, the oldest window first, so that
  nothing moves when another one is used. At the right end the language of the keyboard, the
  network, the sound, the battery if there is one, and the time over the date. Where there are too
  many programs, the wheel moves them.
- **Marks** under a program are layers of the ground: one for each of its windows, three at most,
  in the accent color for the one in use and faint for a minimized one. A click starts the program,
  goes to its next window, or minimizes its only one. A middle click starts it once more, a right
  click lists its windows and pins it.
- **Sheet**: whatever the system shows floats 10 off the bar, in the same dark material, as large as
  what is in it. *Apps* is at the left: search, the programs by what they are for, the user, and
  the way to lock, restart and shut down. *Now* is at the right, 400 wide: notifications, the
  month, the volume and eight switches.
  There is no second place to look for anything. *Clipboard* (Win+V) is at the right, too: the last
  texts that were copied, the pinned ones first.
- **Open windows** (Alt+Tab): in the middle of the screen a picture of every window in its own shape,
  the last used one first, in as many rows as they need. The icon of the program stands on the lower
  edge of its picture, the title below. A ring in the accent color moves to the chosen one.
- **Notifications** come up in the lower right corner, 360 by 84, three at most, for 5 seconds or
  as long as the pointer is on them. *Now* keeps them.
- **Empty desktop**: the time and the day at the lower left, and the files of `/home/Desktop` in
  columns from the upper left. The **lock screen** is the same picture, out of focus and darker,
  with the time, the user and the password field at the lower left.

Bar, sheets, notifications, the lock screen and the question whether a program may do something
are windows of one program, `userland/desktop/desktop`.

## Windows

- One bar on top (`win::TITLE_H`, 44): icon, title, then what the program does most, then minimize,
  maximize, close. A program puts its tools there with `Program::header`. Where there is no tool,
  the bar moves the window. A window of a fixed size has no button to maximize it.
- There is no menu bar, no row of tools below the title and no status bar.
- What belongs to a selection (delete, copy, share) appears in a **shelf** that floats at the
  bottom while something is selected (`kit::shelf`), and the same actions are in the context menu.
- Places and sections go into a side column of 200 points (`kit::beside`). Below 620 points of
  width it goes away, and a menu in the bar has its content (`kit::sections_menu`).
- Numbers, results and media are the largest thing on their screen. The controls stand below them,
  where the hand is.
- Forms are one column of at most 640 points (`kit::page`), not a grid of boxes. Settings has its
  own rules, below.
- An empty screen says what to do, with the button that does it (`kit::empty`).
- Things stand on white cards with a thin edge (`kit::card`, or `kit::plate` for what a program draws
  itself), with a quiet title above them (`kit::headline`). A thing that has a card of its own gets a
  colored square with an icon (`kit::badge`).
- What is only read is a row with its value at the end (`kit::facts`). The two to five numbers that
  matter most are tiles (`kit::stats`), and a share of something is a thin bar (`kit::meter`).

What can be selected can be dragged, also into another program: files, and marked text.

- A label next to the pointer says what it is and what will happen: "Move 3 items", "Copy notes.txt".
  Only its name shows when the target does something else with it, such as opening it. Where nothing
  takes it, the pointer says so.
- Files move within a disk and are copied to another one. Ctrl always copies.
- Text moves within its text field. Into another one it is copied.
- The place where it would go is marked while the pointer is over it. Escape ends a drag.

The window server moves, sizes and closes windows itself, also when the program does not answer. So
the title bar is drawn in one place, `libs/graphics/alovira-ochre/src/frame.rs`, and its buttons are where
`libs/graphics/wm/src/draw.rs` expects them.

## Material

| What | Value |
|---|---|
| Seam (bar, sheets, menus, notifications) | `#1E1A21` at 86 %, blurred behind; solid without effects |
| On it | white, and 62 % of that for what is less important |
| Accent | the user's: Ochre `#D9822B`, Lagoon `#0F9D9A`, Indigo `#5B5BD6`, Rose `#D6457A`, Moss `#5B9A3C`, Graphite `#6B7280`, or a color of their own |
| Programs | the background of the theme, light or dark |
| Spacing | 4, 8, 12, 16, 24 |
| Corners | 14 for windows, menus and notifications and for the bar where it meets the desktop, 20 for sheets, 9 inside of them, 10 for boards; none for a window that fills the screen or half of it. The setting "Round corners" changes all of them |
| Text | Noto Sans 13; captions 11.5; titles 21; the time on the desktop 88 bold |

The accent color marks one thing on a screen: what is chosen, or the button that does what the
window is for. Color alone never carries a meaning.

## What the user changes

A screen has to work with all of these, so take sizes and colors from `ui.ctx.theme` and
`ui.surface` and never write them down.

| What | Between |
|---|---|
| Mode, accent | light or dark, also by the clock; any color, also the one of the picture |
| Surfaces | glass, paper, rubber, acrylic, hologram, ceramic or fabric; tint of glass 0 to 100 % |
| Corners | 0 to 150 % |
| Text and controls | 80 to 160 %; Noto Sans, Noto Sans Mono or a font of the user; stronger lines and text |
| Motion | speed 50 to 300 %, bounce 0 to 200 %, or neither motion nor transparency |
| Bar | below or above; 44, 56 or 68 high; programs in the middle; names next to them; what the right end shows; hidden while unused; light with a light theme |
| Windows | buttons at the left, shadows 0 to 200 %, the background shining through |
| Desktop | picture or plain color; place of the time; size of the files; what the corners of the screen do |
| Notifications | corner, 2 to 30 seconds, sound, do not disturb |

The keys and limits are in `abi::config`, what they do to a theme in
`libs/graphics/alovira-ochre/src/look.rs`. A *look* in Settings is many of them under one name; those that the
user keeps are files in `/home/Looks`.

## Settings

`userland/apps/settings`. It stands on the ground of every window, like the first setup
(`wizard.rs`), and shares its tiles and the size of its titles.

- **Home** comes first: who uses the computer, tiles for what is changed most often with the control
  in them, what is worth doing, and what was changed last. `settings NAME` opens a page directly.
- The column has six groups. Pages that belong together share a row and are tabs (*Personalize*:
  Appearance, Desktop, Bar, Windows). The only colors of the column are the squares behind the
  icons, one for each group. `place.rs` has the order.
- A setting is a **row** in a card: its title, one line that says what it does, and its control at
  the end (`rows::Row`). Without room the control goes below. The line, the words to find it by and
  its stored names are in `notes.rs`; a test fails for a stored setting without them.
- What few people need is folded away (`rows::fold`) or on a deeper page (`rows::door`) with the way
  back above its title. `notes.rs` lists what is inside, so that the search can open it.
- What can be seen is chosen from **pictures**: a tile (`mini::choice`) with the desktop as it would
  be. `mini::desk` draws it from the settings themselves, never from a stored picture.
- Nothing is asked before a change. A pill offers **Undo** for some seconds (also Ctrl+Z). Only what
  cannot come back is asked about. *Reset this page* is in the menu next to the title.
- Below 620 points, or earlier with large letters, a menu in the bar takes the place of the column.
- Keys: Ctrl+F searches, Ctrl+K searches in a list above everything, Alt+Left and Alt+Right go back
  and forward, arrows walk through the column.

## Words

- Say what happens: "Move to Trash", and the notification then says "Moved to Trash".
- Sentence case, no "please", no exclamation marks.
- Every text of a program of the system goes through `tr`, and its Thai is in `assets/lang/th.txt`.
  Weeks begin on Monday; years are B.E. in Thai unless the user chose otherwise.
- Errors say what failed and what to do, next to where it happened.

## Sounds

One family, made by `tools/sounds/gen.py` into `assets/sounds`: start and shutdown, lock and unlock,
notification (four to choose from), done, error, alarm, volume, screenshot and trash. A program plays
one with `sound::play`. Users can turn off all of them or single kinds, so a sound never is the only
sign of something.

## Keys

| Keys | What they do |
|---|---|
| Win, or Ctrl+Esc | *Apps* |
| Win+A | *Now* |
| Win+V | what was copied: Enter pastes, Space pins, Delete removes |
| Alt+Tab, Win+Tab | the open windows; Shift goes back, Escape stays |
| Win+Left, Win+Right | the window on one half of the screen |
| Win+Up, Win+Down | maximize or restore; restore or minimize |
| Win+D, Win+E, Win+I, Win+L | the desktop, Files, Settings, lock |
| Alt+F4 | close the window |
| Print Screen | a picture of the screen |
| Ctrl+Alt+Del | Task Manager |
| ~ | Thai or English |
| F1 | the page of Help about the program in front |

Escape closes what opened last. `Ctrl+F` finds in most programs that have a list or
text.

## The prompt of Terminal

Two lines. The first is a band of joined pieces, each with a pointed right end that lies on the
next one; the last piece is round at the right. The second is where one types.

The grounds are shades of the accent color, from a deep one to a faint one. Text on them is white or
nearly black, whatever is easier to read.

| Piece | Ground | Shows |
|---|---|---|
| computer | the accent, half way to black | the logo and the name of Ochre |
| place | the accent | a folder, an arrow, and a house for `/home` or the name of the folder |
| time taken | 32 % towards `#E6E7EC` | how long the last command took, `0ms` |
| clock | 56 % | `22:28`, or `10:28 PM` if the settings say so |
| result | 76 % | a pulse; on red (`#C8323C`) with the number when the last command failed |

Second line: a lightning bolt in the accent color, the user in bold, `❯❯` in the accent color, then
the caret. In a narrow window the clock goes away first, then the time taken, then the computer.
The pieces are drawn, so they need no special font. Commands that ran keep their prompt above them.
