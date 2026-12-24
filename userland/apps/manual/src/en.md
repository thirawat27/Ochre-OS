# Getting started {start}

The **bar** at the bottom of the screen (or at the top, if you choose so in Settings) holds everything that belongs to the system: the button for all programs, the pinned and running ones, the state of the computer, and the time.

- The button at its start, or the **Windows key**, opens *Apps*. Type to search, and press Enter to open the first one.
- The time opens *Now*: the month, the notifications, the volume and the switches of the computer.
- Marks at a program in the bar are its open windows.

Every window has one bar on top, with the name, the tools of the program, and the buttons to minimize, maximize and close.

**Three things to do first:**

1. Choose colors and a picture in *Settings*, Personalize.
2. Set a password in *Settings*, Account and lock.
3. Look at the programs that are here: press the **Windows key**.

Press **F1** in a program of the system to open the page of this help about it.

# Keyboard {keyboard}

| Keys | What they do |
|---|---|
| F1 | Help about the program in front |
| Windows key | All programs, and the search |
| Windows key + A | *Now* |
| Alt + Tab | The open windows |
| Windows key + D | The desktop |
| Windows key + E | Files |
| Windows key + I | Settings |
| Windows key + L | Lock |
| Windows key + V | What was copied |
| Alt + F4 | Close the window |
| Esc | Close what opened last |
| Windows key + Space | The next keyboard layout |
| ~ | Type English or Thai |
| Ctrl + Alt + Delete | Task Manager |
| PrintScreen | Take a picture of the screen |

In nearly every program:

| Keys | What they do |
|---|---|
| Ctrl + F | Find |
| Ctrl + C, X, V | Copy, cut, paste |
| Ctrl + Z, Ctrl + Y | Undo, redo |
| Ctrl + A | Select all |
| Ctrl + O, Ctrl + S | Open, save |
| Ctrl + P | Print (Notepad and Help) |
| Tab | Go to the next button or field |

**Other keyboards.** Thai (Kedmanee and Pattachote), English (US, UK and Dvorak), German, French, Spanish and Japanese are in Settings, Mouse and keys. Mark there which ones to change between; the bar shows the one in use. A key for an accent waits for the letter: ´ and then e make é. AltGr, the Alt key on the right, types the third sign of a key.

**What was copied.** Windows key + V shows the last texts that you copied. Enter or a click pastes one where you were typing, Space pins one so that it stays, Delete removes one, and *Clear all* removes those that are not pinned. The list is only in memory: it is gone when the computer is switched off. Passwords are never in it. In Settings, Account and lock, you can have it forgotten when the screen locks, or switch it off.

# Mouse {mouse}

- **Right-click** nearly anything for a menu of what can be done with it.
- What belongs to a selection also shows in a small bar at the bottom of the window.
- Double-click a word to select it, Thai words too. Click three times for the whole line.
- Rest the pointer on a button that only has an icon to see its name.
- Ctrl and the wheel make text larger or smaller in Notepad.
- **Drag** files and marked text into other windows. The label next to the pointer says what will happen, and Esc stops it.

| Drag | What happens |
|---|---|
| Files onto a folder, another Files window or the desktop | They move there, or are copied to another disk. Ctrl always copies |
| Files onto Notepad or Browser | They open |
| Files onto Terminal | Their paths are written |
| Marked text of Notepad, Browser or Terminal onto a text field | It is copied there |

The speed of the pointer, its size, and the side of the main button are in Settings, Mouse and keys.

# Windows {windows}

- Drag the bar on top to **move** a window, where there is no tool. Drag an edge or a corner to **resize** it.
- A right click on the bar on top has more, such as *always on top*.
- A middle click on the bar on top puts the window behind the others. On a program in the bar of the system it opens another window.

| Keys | What they do |
|---|---|
| Windows key + Left, Right | The window on one half of the screen |
| Windows key + Up | Maximize, and back to the size before |
| Windows key + Down | Back to the size before, then minimize |
| Alt + Tab | Go through the open windows; Shift goes back |

# Files {files}

Your files are in `/home`: Documents, Pictures, Music, Videos and folders of your own. `/sys` holds the system and cannot be changed. `/tmp` is empty again after every start.

| Keys | What they do |
|---|---|
| Ctrl + T, Ctrl + W | New tab, close the tab |
| Ctrl + L | Type where to go |
| Ctrl + F | Find files |
| Ctrl + Shift + N | New folder |
| Ctrl + D | Make a copy beside it |
| Ctrl + H | Show or hide hidden files |
| Ctrl + 1, Ctrl + 2 | A list, or pictures |
| Ctrl + Z | Take back what was done |

What you delete goes to the **Trash**, from where it can be put back until you empty it.

**Sticks and cards** (FAT32, exFAT or ext4) show up at the side when they are plugged in. Wait until copying has ended before you pull one out.

**Archives** such as `.zip`, `.tar.gz` and `.7z` open in **Archives**. In the Terminal `unzip` and `tar` do it, and also read `.tar.xz`, `.tar.zst` and `.7z`.

# Writing {notepad}

**Notepad** opens text in tabs. It keeps the encoding and the line ends of a file.

- Ctrl+N opens a tab, Ctrl+W closes it, Ctrl+Tab goes to the next one.
- Ctrl+H finds and replaces, Ctrl+G goes to a line, F5 writes the time.
- Word wrap, line numbers and the size of letters are in the menu (⋯).
- English words that are not in the dictionary get red dots below them. A right click on one offers others, adds it to your own list or ignores it. *Check spelling* in the menu turns this off; for source code it is off until you turn it on.

**Print** is in the menu of Notepad, Ctrl+P. It writes a PDF file, or sends the text to a printer of the network that knows IPP Everywhere, AirPrint or Mopria. Type the address of the printer, such as `192.168.1.20`; it is remembered. Pages of this help can be printed the same way, and in the Terminal `print notes.txt` does it (`print -o notes.pdf notes.txt` for a file). Printers on a USB cable cannot be used.

**Markdown Reader** shows `.md` files laid out, with their headings at the side.

# Browser {browser}

Type an address or words to search for in the field at the top, and press Enter.

| Keys | What they do |
|---|---|
| Ctrl + T, Ctrl + W | New tab, close the tab |
| Ctrl + Tab, Ctrl + 1 to 9 | Go to another tab |
| Ctrl + L | Go to the address |
| F5, Ctrl + R | Load again |
| Alt + Left | Go back |
| Ctrl + F | Find words in the page |
| Ctrl + D | Keep a bookmark of the page |
| Ctrl + H, Ctrl + J | History, downloads |
| Ctrl + plus, minus, 0 | Size of the page |

Files that are not pages are saved in `/home/Downloads`, a folder that is made for the first one.

Some pages need more than this browser can do, and look different from what you know, or do not work.

# Music and videos {video}

**Music** plays the songs of a folder: MP3, FLAC, Ogg Vorbis, Opus, M4A (AAC) and WAV.

**Video** plays MP4, MOV, WebM, MKV, AVI, MPEG-1 and GIF files with H.264, VP8, VP9, AV1, Motion JPEG or MPEG-1 in them. It says so if a file is of another kind, such as H.265. The processor does all the work: large pictures in AV1 or VP9 may not be smooth.

| Keys in Video | What they do |
|---|---|
| Space | Play, stop |
| Left, Right | Five seconds back or on |
| Up, Down | Louder, quieter |
| M | Sound off and on |
| F, Esc | The whole screen, and back |

# Terminal {terminal}

Say what you want in a plain word and press Enter:

| To do | Type |
|---|---|
| See what is in a folder | `list` |
| Go to a folder, or one up | `go Documents`, `go ..` |
| Read a file, or open it with its app | `read notes.txt`, `open photo.png` |
| Copy, move, rename | `copy a.txt b.txt`, `move a.txt Documents`, `rename a.txt b.txt` |
| Delete a file, or a whole folder | `delete a.txt`, `delete -r old` |
| Make a folder | `newfolder work` |
| Find a word in files | `search milk Documents` |
| See what runs, and end something | `programs`, `stop notepad` |
| Do something as the administrator | `admin <command>` |

The name of a folder alone goes there, and the name of a document alone opens it. So does the name of any program, with a file after it if you like: `notepad /home/Documents/list.txt`. A program with a window of its own leaves the Terminal free for the next command. Big and small letters are the same for commands, and a word that is nearly right gets a suggestion. The words can be typed in Thai, too.


- `help` shows the plain words, `help NAME` explains one, and `help all` lists every command.
- **Tab** completes a command or the name of a file.
- **Up** brings back the lines typed before, and **Ctrl+R** finds one of them.
- **Ctrl+C** stops a program, **Ctrl+D** ends what you type into it.
- Ctrl+T opens a tab, Ctrl+Shift+W closes it.

`manual --search WORD` lists the pages of this help that have a word, and `manual --show NAME` prints one.

# Useful commands {commands}

| To do | Command |
|---|---|
| See what is in a folder | `ls -l` |
| Find a file by its name | `find /home -name "*.txt"` |
| Find a word in files | `grep -r word /home/Documents` |
| Read a long text | `less file.txt` |
| See how full the disks are | `df` |
| See what takes the space | `du -sh /home/*` |
| See what runs | `ps`, `top` |
| Pack a folder | `tar -czf all.tar.gz folder` |
| Get a file from the internet | `wget https://example.com/file` |
| Print a text or a PDF file | `print -p 192.168.1.20 notes.txt` |
| See the computer at a glance | `info` |
| Look for a new version of Ochre OS | `update check` |

Commands can be joined: `ls /home | sort`, `ls > list.txt`, `cd work && ls`.

Most tools show their options with `--help`. For what the Terminal does itself, such as `ls`, `ps` and `df`, write `help ls`.

# BASIC {basic}

A program in BASIC does for you what you would do again and again, or is a game or an app with a window. The language is QBNex, which knows everything of QBasic. Write it in Notepad, save it with the ending `.bas`, and type its name in the Terminal:

- `backup.bas /home/Documents` runs a script of the current folder, or of `/home/scripts`.
- `basic` alone takes a program line by line. `RUN` runs it, and `HELP` tells the rest.
- `basic --check FILE.bas` only looks for mistakes.

The first start takes a moment, because Ochre compiles the program. A double click in Files runs it, too. The first time Ochre asks; *Edit* opens it in Notepad.

| To do | Written |
|---|---|
| Show something | `PRINT "Hello"; name$` |
| Ask for something | `INPUT "Your name"; name$` |
| Do it only if | `IF x > 5 THEN` … `ELSE` … `END IF` |
| Repeat and count | `FOR i = 1 TO 10` … `NEXT` |
| Repeat as long as | `WHILE x < 5` … `WEND` |
| A command of your own | `SUB hello(name$)` … `END SUB` |
| What was typed behind the name | `COMMAND$(1)`, `_COMMANDCOUNT` |
| Read a file, write one | `System_ReadFile$(file$)`, `System_WriteFile file$, text$` |
| Run a program | `code = System_Run&("notepad", file$)` |
| Run a line of the Terminal | `SHELL "ls > list.txt"` |
| Ask yes or no | `IF Dialog_Ask&("Go on?") THEN` |
| Go on after a mistake | `TRY` … `CATCH e` … `END TRY` |

A mistake tells the file and the line. **Ctrl+C** stops a script.

Lines with `System_` need `'$IMPORT:'ochre.system'` at the top of the program, and `Dialog_` needs `'$IMPORT:'ochre.dialog'`. `ochre.window` makes windows with buttons and fields.

There are examples in `/sys/basic`: `/sys/basic/guess.bas` is a game, and `backup.bas` packs a folder. Copy one to `/home/scripts` to change it.

# App Store {store}

The programs for every day come with Ochre. The **App Store** has games and what other people write. It installs apps, updates them and removes them.

In the Terminal, `pkg list`, `pkg install NAME`, `pkg upgrade` and `pkg remove NAME` do the same.

An app can also be a single file that ends in `.oapp`. Ochre asks before it runs one from elsewhere for the first time.

**Is it safe?** Every app must be exactly the file that its author published; anything else is refused. Nobody checks what an app does, and an app can read and change your files. Only open apps from people you trust.

# Settings {settings}

Settings opens with **Windows key + I**. **Home** has what is changed most often: network, volume, brightness, dark mode, do not disturb and the language. Everything else is in the groups at the side.

The search at the top (**Ctrl+F**) finds a single setting by a word, such as *wallpaper*. **Alt+Left** goes back.

Did something change that you did not want? Press **Undo** at the bottom of the window, or **Ctrl+Z**. It is there for some seconds.

- **Personalize**: light and dark, colors, the size of text, movement; the picture and the clock of the desktop; what the bar shows and where it is; windows.
- **Display**, **Sound**: size of the screen, night light, volume.
- **Apps**: which program opens a kind of file, and which ones start with the computer.
- **Program permissions**: what programs may do, as you have answered.
- **Save and restore**: takes your settings to another computer. *Reset this page* in the menu **…** next to the title of a page brings back its first settings.

**A backup** of all your files is there too, in *Save and restore*:

- Plug in a USB stick and choose *Save a backup…*. Documents, settings and installed apps go into one `.tar.gz` file, which is read again at once to be sure.
- *Choose a backup…* reads such a file and brings back everything, or one folder. What is newer on this computer stays, unless you switch on *Also replace what is newer here*. For a new computer switch it on, so that your settings come along.
- Accounts, the trash, caches and logs are not in it. The file has no password, so keep the stick in a safe place.
- In the Terminal: `backup save`, `backup look` and `backup restore`. With `admin` in front the files of other users are in it as well.

# Updates {updates}

Settings, **Updates** shows the version of Ochre OS and looks for a new one. While *Look for updates every day* is on, a message tells you once when there is one. Nothing is installed by itself.

- **Download** gets the new version. It is used only if the makers of Ochre OS have signed it and it is whole.
- **Install…** asks for your password and writes it beside the version that runs. If the power fails meanwhile, the computer starts as before.
- **Restart now**, or later. The new version begins with the next start. Your files, settings and apps stay.

**Going back.** The version before stays on the computer. *Go back to the previous version* on the same page chooses it for the next start. Files and settings stay as they are: the older version leaves out settings that it does not know.

If a new version does not start at all, the computer does not go back by itself. Press a key within two seconds of its start and choose **Previous version**.

In the Terminal: `update`, `update check`, `admin update install` and `admin update back`. A system that runs from the install medium cannot be updated: install it on a disk first.

# Language and time {language}

English and Thai are there, in Settings, Time and language. The **~** key, or Windows key + Space, changes what the keyboard types; more layouts are in Mouse and keys.

In Thai, years are Buddhist (B.E.) unless you choose otherwise. The time zone and a clock with 12 or 24 hours are on the same page.

# Accounts and safety {accounts}

- **Set a password** in Settings, Account and lock. Without one, everybody who sits at the computer can use it.
- The password protects the running system. It does not stop somebody who restarts the computer into recovery or takes the disk out: files are not encrypted.
- **Lock** the computer with Windows key + L. It can also lock by itself after some minutes.
- The administrator is called `root`. `admin` in front of a command runs it as the administrator, after it asked for your password.
- `ls -l` shows who may read and change a file. `chmod` and `chown` change that.
- **Some things need your agreement.** Before a program first takes a picture of the screen, changes settings, turns the computer off, closes other programs or reads their notifications, Ochre asks you. *Don't allow* is always safe: the program goes on without it. Your answer is kept; change it in Settings, Program permissions. When a program was updated, Ochre asks again.
- With the keyboard: **Tab**, then **Space** allows; **Enter** or **Esc** does not. Keys count after one second, so that you do not answer by accident.
- A program that you do not trust can run in a box of its own: `contain --help` shows how.

# Network {network}

A cable is enough: the address comes by itself. Ochre has no Wi-Fi yet.

Settings, Network shows the address of the computer. If a page does not open, try this in the Terminal:

1. `ip` shows whether the computer has an address.
2. `ping 1.1.1.1` asks whether the internet can be reached.
3. `nslookup example.com` asks whether names are found.

A phone that shares its internet over USB works like a network card.

**Other computers with Ochre:** switch on *Settings*, Other machines, on both, and press *Pair*. Agree only if both screens show the same code. Then `peer send NAME FILE` sends something, `peer ls NAME` shows what the other one shares, and `remote NAME` opens a shell there. Received files are in *Received*.

# Pictures of the screen {shot}

**PrintScreen** keeps a picture of the whole screen in `/home/Pictures`. Click the small picture in the corner to open it.

For a window, a part of the screen, or a picture after some seconds, type `shot --choose` in the Terminal.

# Task Manager {taskmgr}

It opens with **Ctrl+Alt+Delete**.

- *Programs* shows what runs and how much of the processor and the memory it takes. *End task* closes a program that does not answer. What you did not save in it is lost.
- *System* shows how busy the processor, the memory and the network are.
- *Startup* has the programs that start with the computer.

In the Terminal, `top` shows the same, and `kill` ends a program by its number.

# Disks {disks}

*Disks* shows every disk and how full its volumes are. *Check* looks for damage and changes nothing.

If something is wrong, **Repair & Recovery** repairs it. Close open files on the disk before.

In the Terminal: `disks --list`, and `disks --check /home`.

# Repair & Recovery {recovery}

- **Disks**: checks a disk and repairs it.
- **Verify system files**: compares every file of the system with what it should be.
- **Reset settings**: back to the first ones. A backup of yours is kept.
- **Reset Ochre OS**: as if it had just been installed. All files, apps, accounts and settings are deleted, only the language stays. In a terminal: `resetos`.
- **Crash reports**: what happened when a program failed.

If the system does not start, choose *recovery* or *safe mode* in the menu at the start of the computer.

# Without the desktop {text}

Ochre can also start with terminals only, for a server or an old computer. `admin mode text` chooses that for the next start, and `admin mode desktop` goes back.

There, Alt+F1, Alt+F2 and so on go to another terminal, and you log in with your name and password.

# Installing Ochre {installer}

Start the computer from the medium with Ochre and choose *Install Ochre OS* in its menu. The installer shows the disks and asks before it changes anything.

**Everything on the disk that you choose is erased.** Copy what you want to keep to another disk before.

# Making apps {develop}

Apps for Ochre are written in Rust or C, on another computer, with the tools in the source of Ochre. An app becomes one file that ends in `.oapp`.

`docs/APPS.md` in the source goes from an empty folder to an app in the App Store, and `docs/C.md` is about C.

# When something goes wrong {trouble}

| What happens | What to do |
|---|---|
| A program does not answer | Ctrl+Alt+Delete, choose it, *End task* |
| A program says `EPERM` or cannot do something | You may have refused it: Settings, Program permissions |
| A program closed by itself | The rest goes on. The report is in Repair & Recovery, Crash reports |
| The whole system stopped and started again | The report is in the same place, for "the kernel". After three times in a row it stays stopped: start it with *safe mode* or *recovery* from the boot menu |
| No sound | Look at the volume in *Now*, and in Settings, Sound |
| No network | See the page *Network* |
| The disk is full | `du -sh /home/*` shows what takes the space. Empty the Trash in Files |
| The keyboard types other letters | Press **~** or Windows key + Space until the bar shows the right layout |
| The screen is too small or too large | Settings, Display |
| It does not start after an update | Press a key at the start and choose *Previous version*. See the page *Updates* |
| The system does not start | Choose *recovery* or *safe mode* at the start |

What the system does is in its log: `dmesg` in the Terminal prints it.
