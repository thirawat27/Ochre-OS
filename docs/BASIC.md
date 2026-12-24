# BASIC: QBNex in Ochre

The BASIC of Ochre is **QBNex**: the language of QBasic and QuickBASIC 4.5, with the additions of
QB64 (32-bit graphics, 64-bit numbers, sound, the network) and its own (`TRY`, `FOR EACH`, `ENUM`,
classes, a standard library). A program is a text file whose name ends in `.bas`. The compiler of
QBNex runs on the computer itself, so there is nothing to install: write it, save it, start it.

```basic
' hello.bas
INPUT "What is your name"; n$
FOR i = 1 TO 3
    PRINT "Hello "; n$; "!"
NEXT
```

Write this in Notepad, save it as `/home/scripts/hello.bas`, and type its name in the Terminal:

```text
hello.bas
```

## Running

| Typed | What it does |
|---|---|
| `backup.bas /home/work` | runs `backup.bas` with an argument. It is looked for in the current folder, then in `/home/scripts` |
| `scripts/backup.bas`, `/home/a/backup.bas` | runs that file |
| `basic FILE [argument…]` | the same with the program's name in front; the file may have any name |
| `basic --check FILE…` | only looks for mistakes. The next start of the program is quick then |
| `basic` | takes a program as you type it: `RUN` runs the lines, `HELP` tells the rest |
| `echo 'PRINT 6 * 7' \| basic` | runs what comes from another program |

- The ending belongs to the name: `backup` alone does not run `backup.bas`, but the Terminal tells
  you that there is one.
- A program needs no permission to run (`chmod`). It works in pipes (`list.bas | sort`), in the
  background and in `sh` files like every program. <kbd>Tab</kbd> completes its name, and
  `type backup.bas` tells which file it is.
- A double click in Files runs it. The first time it asks, and *Edit* opens it in Notepad instead.
- A program that was downloaded, or that is on a stick or a card, also asks when its name is typed.
- <kbd>Ctrl</kbd>+<kbd>C</kbd> in the Terminal stops it, and so does the close button of its window.

The result (`$?` in the Terminal) is 0 at the end of a program, the number after `SYSTEM` or `END`,
1 after a mistake while it ran, 2 if the program itself is wrong, and 130 after
<kbd>Ctrl</kbd>+<kbd>C</kbd>. Mistakes tell the file and the line:

```text
backup.bas, line 12: File not found (error 53)
```

### In the Terminal or in a window

The compiler decides it, by the rules of QBNex:

- A program that only reads and writes text (`PRINT`, `INPUT`, files …) runs **in the Terminal**.
  `$CONSOLE:ONLY` says so explicitly.
- One that uses the screen (`SCREEN`, `LINE`, `_NEWIMAGE`, `_MOUSEINPUT`, `_LIMIT` with graphics,
  `INKEY$` …) opens **a window**. `_TITLE` names it, and `$RESIZE:ON` lets the user resize it. A
  picture of another size than the window is scaled, sharp.
- One that imports `ochre.window` has a window with the controls of the system, and what it prints
  goes to the Terminal.

### Compiled programs are kept

The first start compiles the program. The result is kept in `/home/.cache/basic`, by the content of
the source, so the next start is quick. Files named with `$INCLUDE` count too. The folder may be
deleted at any time. An app file with a BASIC program is compiled at each start, so that a file changed
in this folder never runs with the permissions of the app.

## The language

QBasic programs work as they are. The parts that people look for first:

```basic
DIM price AS DOUBLE, count AS LONG, who AS STRING    ' or price#, count&, who$
CONST LIMIT = 10
DIM week(1 TO 7) AS STRING
week(1) = "Monday"

points = 63
IF points >= 80 THEN
    PRINT "very good"
ELSEIF points >= 50 THEN
    PRINT "passed"
ELSE
    PRINT "once more"
END IF

SELECT CASE points
    CASE 0: PRINT "nothing"
    CASE 1 TO 49: PRINT "hm"
    CASE IS > 100: PRINT "too many"
    CASE ELSE: PRINT "fine"
END SELECT

FOR i = 10 TO 0 STEP -2
    IF i = 4 THEN _CONTINUE
    PRINT i;
NEXT
PRINT

greet "Ann", 2
PRINT "5! is"; factorial#(5)

SUB greet (who$, times)
    FOR i = 1 TO times
        PRINT "Hello "; who$
    NEXT
END SUB

FUNCTION factorial# (n)
    IF n < 2 THEN factorial# = 1 ELSE factorial# = n * factorial#(n - 1)
END FUNCTION
```

- A name without a sign at its end is a number (`SINGLE`); `$` holds text, `%` and `&` whole
  numbers, `&&` large ones, `#` numbers with 15 digits.
- `+` joins texts. `STR$(n)` puts a space before a number, `_TOSTR$(n)` does not, and
  `$"Hello {who$}"` puts values into a text.
- What a `SUB` gets is the variable itself, not a copy.
- The words that QB64 added begin with `_`. `OPTION _EXPLICIT` makes every variable need its `DIM`.
- `TRY … CATCH e … END TRY` catches a mistake; `e` is its number and `_ERRORMESSAGE$` its text.

A picture that moves, 60 times a second:

```basic
SCREEN _NEWIMAGE(640, 480, 32)
_TITLE "Ball"
x = 320: y = 240: dx = 4: dy = 3
DO
    CLS
    CIRCLE (x, y), 20, _RGB32(255, 200, 0)
    PAINT (x, y), _RGB32(255, 200, 0)
    x = x + dx: y = y + dy
    IF x < 20 OR x > 620 THEN dx = -dx
    IF y < 20 OR y > 460 THEN dy = -dy
    _DISPLAY
    _LIMIT 60
LOOP UNTIL _KEYDOWN(27)
SYSTEM
```

### Text in Thai and other languages

A text is a row of bytes, and a file is read as it is, UTF-8. `PRINT` shows it in the Terminal, and
everything of `ochre.window` and `ochre.dialog` shows it, too. `LEN` counts bytes: `Utf8_Len` and
the others of the module `utf8` count characters. In a window with graphics, load a font with
`_LOADFONT(file$, size, "UNICODE")` for letters other than the English ones.

## The standard library

`'$IMPORT:'name'` brings a module; the line may stand anywhere, and its quotes are part of it.

| Module | What it has |
|---|---|
| `collections` | lists, dictionaries, sets, stacks and queues: `List_Add`, `Dict_Set`, … |
| `strings`, `utf8`, `regex` | split, join, replace, trim; characters of UTF-8; patterns |
| `json`, `csv`, `url`, `hash`, `zip` | these formats; SHA-256, MD5, Base64, hexadecimal |
| `path`, `sys`, `datetime`, `math` | paths, the command line, dates and time zones, numbers |
| `http` | HTTP and HTTPS through the system's network |
| `oop.class`, `result`, `qbnex` | classes, results with a mistake in them, all of it at once |

```basic
'$IMPORT:'collections'
'$IMPORT:'http'
DIM names AS List
names.Add "Ann"
names.Add "สมชาย"
PRINT names.Join(", ")
page$ = Http_Get("https://example.com/")
IF Http_Status = 200 THEN PRINT LEN(page$); "bytes" ELSE PRINT "no page: "; LastError
```

The comment at the top of each file in `/sys/basic/stdlib` tells what is in it. QBNex has a manual of the language
and the library in English and Thai: <https://github.com/thirawat27/QBNex>.

## What Ochre adds

Three modules belong to Ochre. They are written like the others of the library, and a program that
imports none of them runs in every QBNex.

Everywhere below: text is UTF-8, yes is -1 and no is 0, and what stands in `[ ]` may be left out
from the right. Several items in one text are separated by a line feed, `CHR$(10)`.

### `ochre.dialog`: small windows with a question

```basic
'$IMPORT:'ochre.dialog'
who$ = Dialog_Input$("What is your name?", "Hello")
IF Dialog_Cancelled& THEN SYSTEM
IF Dialog_Ask&("Say hello to " + who$ + "?") THEN Dialog_Message "Hello " + who$
```

| Written | What it does |
|---|---|
| `Dialog_Message text$ [, title$]` | shows a text and an OK button |
| `Dialog_Ask&(text$ [, title$])` | Yes and No; -1 for yes |
| `Dialog_Input$(text$ [, title$ [, usual$]])` | asks for a line of text; `usual$` is there already |
| `Dialog_OpenFile$(title$ [, kinds$ [, folder$]])` | the user picks a file; its full path. `kinds$` as `"png jpg"`, empty for every file |
| `Dialog_SaveFile$(title$ [, name$ [, folder$]])` | the user picks where to save; asks before one is replaced |
| `Dialog_Folder$(title$ [, folder$])` | the user picks a folder |
| `Dialog_Cancelled&` | -1 if the last dialog was closed without an answer. The function then gave "" or 0 |

Without a desktop, the first three ask in the Terminal, and the others count as cancelled.

### `ochre.system`: programs, notifications and the app itself

```basic
'$IMPORT:'ochre.system'
code& = System_Run&("tar", "-czf" + CHR$(10) + "/tmp/my files.tar.gz" + CHR$(10) + "/home/my files")
IF code& = 0 THEN System_Notify "Backup", "Done."
PRINT System_Output$("uptime")
```

| Written | What it does |
|---|---|
| `System_Notify title$ [, text$]` | shows a notification |
| `System_Run&(program$ [, arguments$])` | runs a program, waits, and gives its result; 0 is good, 127 if there is none of this name. One argument in a line, so they may have spaces |
| `System_Output$(program$ [, arguments$])` | the same, and gives what it wrote. `System_Status&` then has its result |
| `System_Status&` | the result of the last of these |
| `System_Start&(program$ [, arguments$])` | starts a program and does not wait; -1 if it could start |
| `System_Open&(what$)` | opens a file, a folder or an `https://` address with the program for it; -1 if there is one |
| `System_Language$` | `"th"` or `"en"`, as set in Settings |
| `System_IsDark&` | -1 if the system looks dark |
| `System_User$`, `System_Version$` | the user's name; the version of Ochre |
| `System_HasFile&(name$)`, `System_File$(name$)` | a file that came with the app (see *Apps* below), by its name below `files/`; without an app, next to the program's `.bas` file |
| `System_ReadFile$(path$)` | a whole file as text. A file that is not there is error 53 |
| `System_WriteFile path$, text$`, `System_AppendFile path$, text$` | makes or replaces a file; adds to its end |
| `System_List$(folder$ [, kinds$])` | the names in a folder, one in a line and in order; folders end in `/`. `kinds$` as `"png jpg"` for files with these endings, empty for everything |
| `System_DataFolder$` | a folder where this program may keep its own files. It is made if it is not there, and ends in `/` |

For the clipboard, use `_CLIPBOARD$`. `SHELL "line"` runs a line of the shell, with `|`, `;` and `$`;
use `System_Run&` when a name comes from elsewhere: its arguments reach the program as they are.

### `ochre.window`: a window with the controls of the system

A program makes its controls once, then waits for what the user does with them. Every control is a
number (`LONG`) that the function gives which makes it.

```basic
'$IMPORT:'ochre.window'
DIM who AS LONG, ok AS LONG, answer AS LONG
Window_Open "Greeter", 420, 260
Window_Heading "Hello"
who = Window_TextField&("Your name")
ok = Window_Button&("Greet", -1)
answer = Window_Label&("")
DO
    SELECT CASE Window_Wait&
        CASE ok: Window_SetText answer, "Nice to meet you, " + Window_Text$(who)
        CASE WINDOW_CLOSED: EXIT DO
    END SELECT
LOOP
SYSTEM
```

A program has one window. It looks like all of Ochre: colors, dark or light, language and size
follow the settings, and it scrolls when it holds more than fits.

#### The window

| Written | What it does |
|---|---|
| `Window_Open title$ [, width& [, height& [, resizable&]]]` | makes the window, 480 by 360 points if nothing else is said; `resizable&` is -1 unless 0 is given. Call it before all others; it shows at the first `Window_Wait&` |
| `Window_SetTitle title$` | another title |
| `Window_Toast text$` | a short message that goes away by itself |
| `Window_Close` | closes the window. The program goes on |

#### Controls

They appear from top to bottom, in the order in which they are made. All of these are functions
that give the number of the control.

| Written | What it is | Text | Value |
|---|---|---|---|
| `Window_Label&(text$)` | a text; it may have several lines | the text | |
| `Window_Button&(text$ [, main&])` | a button; `main&` -1 for the most important one | what is on it | |
| `Window_TextField&(name$ [, text$ [, kind$]])` | a field for a line of text; `kind$` is `""`, `"password"` or `"lines"` (many lines) | what is typed | |
| `Window_Number&(name$, value#, low#, high# [, step#])` | a field for a number, with − and +; `step#` is 1 | | the number |
| `Window_CheckBox&(text$ [, on&])` | a check box | what is beside it | -1 or 0 |
| `Window_Switch&(text$ [, on&])` | a switch | what is beside it | -1 or 0 |
| `Window_Slider&(name$, value#, low#, high# [, step#])` | a slider; `step#` 0 is without steps | | where it stands |
| `Window_Choice&(name$, items$ [, chosen&])` | one of a few, in a menu that opens | the chosen item | its number from 1; 0 for none |
| `Window_List&(name$, items$ [, chosen& [, height&]])` | a list to choose from; `height&` in points, 160 if not given | the chosen item | its number from 1; 0 for none |
| `Window_Picture&(file$ [, width& [, height&]])` | a picture (PNG, JPEG, BMP …) from a path, or `app:NAME` for one that came with the app; it keeps its shape | the file | |
| `Window_Progress&(name$ [, percent#])` | a bar from 0 to 100; less than 0 while nobody knows how long | | percent |
| `Window_Menu&(title$, items$)` | a menu in the title bar; an item `-` is a line | the item chosen last | its number from 1 |
| `Window_Timer&(seconds#)` | nothing to see: an event again and again; 0 seconds stops it | | seconds |

Four statements make what never changes and has no number: `Window_Heading text$`,
`Window_Note text$` (small and gray), `Window_Space height&` and `Window_Line`.

#### Where controls stand

| Written | What it does |
|---|---|
| `Window_BeginRow` … `Window_End` | what is made between them stands side by side |
| `Window_BeginGroup [title$]` … `Window_End` | on a card of its own, one below the other |
| `Window_Page&(title$)` | a new page: what is made after it stands there. With two pages or more, tabs at the top change between them |
| `Window_ShowPage page&` | shows a page |
| `Window_CurrentPage&` | the page that shows |
| `Window_ShowTabs on&` | 0 takes the tabs away: then only the program changes pages |
| `Window_Place id&, x&, y&, width&, height&` | takes a control out of the order and puts it at this place, in points from the left and the top of the page. A height of 0 is the usual one |
| `Window_SetSize id&, width&, height&` | another size than the usual one; 0 leaves it |

Rows and groups can stand inside each other. They end with the page at the latest.

#### Reading and changing them

| Written | What it does |
|---|---|
| `Window_Text$(id&)`, `Window_SetText id&, text$` | the text, as in the table above |
| `Window_Value#(id&)`, `Window_SetValue id&, value#` | the value, as in the table above |
| `Window_Items$(id&)`, `Window_SetItems id&, items$` | all items of a choice, a list or a menu; what was chosen stays, if it is still there |
| `Window_AddItem id&, item$` | one more at the end |
| `Window_Enable id&, on&` | 0 makes it gray |
| `Window_Show id&, on&` | 0 hides it; the others move together |
| `Window_Focus id&` | the keys go there |
| `Window_SetStyle id&, size& [, bold& [, color~&]]` | for labels: the size of the letters in points (0 for the usual one), bold, and a color of `_RGB32` (0 for the usual one) |
| `Window_Remove id&` | takes it away for good |

What the program changes makes no event. A number that belongs to no control is a mistake: the
program ends with error 5.

#### What happens

| Written | What it does |
|---|---|
| `Window_Wait&` | waits until something happens and gives the number of the control |
| `Window_WaitFor&(seconds#)` | the same, but gives 0 when so much time is over; 0 seconds only looks |
| `Window_Event$` | what it was: `"click"`, `"change"`, `"enter"`, `"choose"`, `"timer"`, `"page"` or `"close"` |

- `"click"`: a button, or a picture. `"change"`: a field, a number, a check box, a switch, a slider
  or a choice. `"enter"`: the Enter key in a field. `"choose"`: a menu, or a row of a list.
  `"timer"`: a timer. `"page"`: the user changed the page, and the number is the page.
- `WINDOW_CLOSED` (-1, `"close"`) says that the user closed the window. After that,
  `Window_Wait&` gives it always, so a program that asks again does not hang.
- While the program does something between two calls, the window still moves and draws. What the
  user does meanwhile is kept in order; of several changes of one field only the last one counts.
- `Window_Open` can be used again after the window was closed. All numbers from before are gone.

## Apps: a program for others

An app file (`.oapp`) can hold a BASIC program instead of one for a processor. It then runs on every
computer with Ochre, has a name, an icon and permissions of its own, and starts with a double click
(see [APPS.md](APPS.md)). It is a zip archive with these files:

```text
PACKAGE             name, version, title, summary and category
icon.png            a square picture of 32 to 512 pixels (optional)
files/app.bas       the program
files/…             what else it needs: System_File$("levels/1.txt"), Window_Picture&("app:logo.png")
```

`files/app.bas` is started when the archive has no `bin/`. On a development computer, `ochre pack
FOLDER` makes the file from such a folder and says what is wrong with it.

## Limits

- `DECLARE LIBRARY` reaches the functions that are part of QBNex; there are no shared libraries in
  Ochre that a program could load.
- Programs are interpreted. QBNex turns the parts that run often into machine code on other systems;
  a program in Ochre may not make memory executable that it wrote, so this is left out here.
- WebSockets (the module `ws`) are not there. `http` and connections (`_OPENCLIENT`, `_OPENHOST`) are.
- 3D (`_DRAW3D`, `SUB _GL`), game controllers and printers are not there. `_GPU3D` gives 0.
- **A program cannot press keys, move the mouse or read the screen in other windows**
  (`_SCREENPRINT`, `_SCREENCLICK` and `_SCREENIMAGE` do nothing). The system cannot tell reliably
  whether the window in front asks for a password or belongs to a program that runs as root.
- The compiler works in a folder in `/tmp` that other programs of the same user can write to. For a
  script the question about a permission covers what came out of it; for an app file it covers the app
  file only.

## Scripts of earlier versions of Ochre

Until QBNex came, Ochre had a small BASIC of its own. A script for it that uses words QBNex does not
have ends with a message that names the new word:

| Earlier | Now |
|---|---|
| `a & b` for texts | `a + b` |
| `x += 1` | `x = x + 1` |
| `CONTINUE FOR` | `_CONTINUE` |
| `RETURN value` in a function | `name = value: EXIT FUNCTION` |
| `ERR$`, `ERL` after `CATCH` | `_ERRORMESSAGE$`, `_ERRORLINE` |
| `RUN "tar", …`, `RUN$` | `System_Run&`, `System_Output$` (`ochre.system`) |
| `MSGBOX`, `ASK`, `INPUTBOX$` | `Dialog_Message`, `Dialog_Ask&`, `Dialog_Input$` (`ochre.dialog`) |
| `NOTIFY` | `System_Notify` (`ochre.system`) |
| `READFILE$`, `WRITEFILE`, `APPENDFILE` | `System_ReadFile$`, `System_WriteFile`, `System_AppendFile` (`ochre.system`), or `OPEN` |
| `EXISTS`, `ISDIR` | `_FILEEXISTS`, `_DIREXISTS` |
| `HTTPGET$` | `Http_Get$` (`http`) |
| `TRIM$`, `ARG$(n)`, `ARGC` | `_TRIM$`, `COMMAND$(n)`, `_COMMANDCOUNT` |

## Examples in the system

They are in `/sys/basic` (`assets/basic` in the source). Copy one to `/home/scripts` to change it.

| Program | What it does |
|---|---|
| `backup.bas FOLDER [TARGET]` | packs a folder into a file with the date, and keeps the last five |
| `number.bas FOLDER ENDING NAME [yes]` | renames files to `NAME-001`, `NAME-002`, …; shows it first |
| `words.bas FILE [HOW MANY]` | the most frequent words of a text |
| `guess.bas` | a game: find the number |

## For developers

`userland/vendor/qbnex` is the part of QBNex that Ochre needs, with the few changes that
`OCHRE.md` there lists. `userland/shell/basic` is the program: it compiles, keeps what it compiled,
and connects the runtime of QBNex with the windows, the sound and the clipboard of Ochre.
