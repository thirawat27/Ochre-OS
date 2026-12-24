# Getting started

The **bar** at the bottom of the screen (or at the top, if you choose so in Settings) holds everything that belongs to the system: the button for all programs, the pinned and running ones, the state of the computer, and the time.

- The button at its start, or the **Windows key**, opens *Apps*. Type to search, and press Enter to open the first one.
- The time opens *Now*: the month, the notifications, the volume and the switches of the computer.
- Marks at a program in the bar are its open windows.

Every window has one bar on top, with the name, the tools of the program, and the buttons to minimize, maximize and close. Drag it where there is no tool to move the window, and drag an edge to resize it.

# Keyboard

| Keys | What they do |
|---|---|
| Windows key | All programs, and the search |
| Windows key + A | *Now* |
| Alt + Tab | The open windows |
| Windows key + L | Lock |
| Windows key + Left, Right | The window on one half of the screen |
| Windows key + Up | Maximize, and back to the size before |
| Windows key + Down | Back to the size before, then minimize |
| Esc | Close what opened last |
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
| Tab | Go to the next button or field |

# Mouse

- **Right-click** nearly anything for a menu of what can be done with it.
- What belongs to a selection also shows in a small bar at the bottom of the window.
- Double-click a word to select it, Thai words too. Click three times for the whole line.
- Rest the pointer on a button that only has an icon to see its name.
- Ctrl and the wheel make text larger or smaller in Notepad.

# Files

Your files are in `/home`: Documents, Pictures, Music and folders of your own. `/sys` holds the system and cannot be changed. `/tmp` is empty again after every start.

Sticks and cards show up in Files when they are plugged in. Archives such as `.zip` and `.tar.gz` open in Archives. *Disks* shows how full every disk is, and looks for damage.

# Writing

**Notepad** opens text in tabs. It keeps the encoding and the line ends of a file.

- Ctrl+N opens a tab, Ctrl+W closes it, Ctrl+Tab goes to the next one.
- Ctrl+H finds and replaces, Ctrl+G goes to a line, F5 writes the time.
- Word wrap, line numbers and the size of letters are in the menu (⋯).

**Markdown Reader** shows `.md` files laid out, with their headings at the side. It comes from the App Store.

# Clock and calendar

**Clock** has the time in cities of the world, alarms, a stopwatch and timers. Alarms and timers ring while Clock is open, also when it is minimized.

**Calendar** shows a month or a week. Choose a day and add an event, with a time or without. Events are kept in `/home/.calendar`. Calendar does not remind you of them.

**To-do** keeps tasks in `/home/.todo`. It comes from the App Store.

# Browser

Type an address or words to search for in the field at the top, and press Enter.

- Ctrl+T opens a tab, Ctrl+W closes it, Ctrl+Tab goes to the next one.
- Ctrl+L goes to the address, F5 loads again, Alt+Left goes back.
- Ctrl+F finds words in the page.
- Files that are not pages are saved in Downloads, a folder that is made for the first one.

# Apps

The **App Store** installs more apps, updates them and removes them. Every list of apps is signed, and every app must be exactly the one that the list names. Anything else is refused.

In the Terminal, `pkg list`, `pkg install NAME` and `pkg remove NAME` do the same.

An app can also be a single file that ends in `.oapp`. Ochre asks before it runs one from elsewhere for the first time. Only open apps from people you trust.

# Terminal

Type a command and press Enter. The name of any program opens it, with a file after it if you like: `notepad /home/Documents/list.txt`.

- `sudo` runs one command as the administrator, after it asked for your password.
- `passwd` sets or changes your password.
- `manual --search WORD` lists the pages of this help that have a word.

# Look and language

Settings has the colors, light and dark, the picture of the desktop, the size of text, and the language. English and Thai are there. In Thai, years are Buddhist (B.E.) unless you choose otherwise in Settings, under Time and language.

# When something goes wrong

A program that fails is closed, and the rest goes on. System Log keeps what happened, and can save it to a file.

If a program does not answer, press Ctrl+Alt+Delete and end it in Task Manager.

If the system does not start, choose *recovery* or *safe mode* in the menu at the start of the computer. **Repair & Recovery** checks disks and the files of the system, and can reset the settings.
