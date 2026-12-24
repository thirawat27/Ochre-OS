# BASIC: the script language of Ochre

Scripts are for what one does again and again: packing a folder every evening, renaming a hundred
pictures, asking a question before something runs. Ochre runs them in a BASIC with blocks and
without line numbers. The Terminal keeps its own small language for command lines; a script can use
that too, with `SHELL`.

```basic
' hello.bas
INPUT "What is your name"; name$
FOR i = 1 TO 3
    PRINT "Hello "; name$; "!"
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
| `basic --check FILE…` | only looks for mistakes |
| `basic` | runs lines as you type them; `HELP` there explains every word |
| `echo 'PRINT 6 * 7' \| basic` | runs what comes from another program |

- The ending belongs to the name: `backup` alone does not run `backup.bas`, but the Terminal tells
  you that there is one.
- A script needs no permission to run (`chmod`). It works in pipes (`list.bas | sort`), in the
  background and in `sh` files like every program. <kbd>Tab</kbd> completes its name, and
  `type backup.bas` tells which file it is.
- A double click in Files runs it in a Terminal window. The first time it asks, and *Edit* opens it
  in Notepad instead.
- A script that was downloaded, or that is on a stick or a card, also asks when its name is typed.
- <kbd>Ctrl</kbd>+<kbd>C</kbd> stops a script.

The result (`$?` in the Terminal) is 0 at the end of a script, the number after `END`, 1 after a
mistake while it ran, 2 if the script itself is wrong, and 130 after <kbd>Ctrl</kbd>+<kbd>C</kbd>.
Mistakes tell the file and the line:

```text
backup.bas, line 12: /home/x: it is not there
```

## Values and variables

```basic
name$ = "สมชาย"          ' a name with $ holds text
price = 12.50            ' others hold numbers
count% = 3               ' with % whole numbers
PRINT name$; " pays "; price * count%
CONST LIMIT = 10         ' never changes, known everywhere

DIM week$(1 TO 7), grid(9, 9)      ' arrays: 1 to 7, and 0 to 9 in two directions
week$(1) = "Monday"
grid(2, 3) = 5
```

Capital and small letters are the same in names and words. A variable that has no value yet is 0
or an empty text. Texts may have any characters; positions count characters, not bytes. `&` joins
texts and also takes numbers; `+` joins only texts. A `"` inside a text is written `""`.

Comparisons give -1 (`TRUE`) or 0 (`FALSE`); every number except 0 counts as true. `^` comes
before the sign, then `*` and `/`, `\`, `MOD`, `+` and `-`, `&`, comparisons, `NOT`, `AND`, `OR`,
`XOR`. `+=`, `-=`, `*=`, `/=` and `&=` change a variable.

`:` puts more than one statement into a line, and a `_` at the end continues it in the next one.

## Decisions and loops

```basic
INPUT "Points"; points
IF points >= 80 THEN
    PRINT "very good"
ELSEIF points >= 50 THEN
    PRINT "passed"
ELSE
    PRINT "once more"
END IF

SELECT CASE points
    CASE 0: PRINT "nothing"
    CASE 1 TO 49, 101: PRINT "hm"
    CASE IS > 101: PRINT "too many"
    CASE ELSE: PRINT "fine"
END SELECT

FOR i = 10 TO 0 STEP -2
    IF i = 4 THEN CONTINUE FOR
    PRINT i; " ";
NEXT
PRINT

DO
    n += 1
    IF n * n > 200 THEN EXIT DO
LOOP
WHILE n > 0
    n -= 5
WEND
```

`WHILE` or `UNTIL` can stand at either end of `DO … LOOP`. Line numbers and labels work for `GOTO`
and `GOSUB`, but blocks are easier to read.

## Your own commands and functions

```basic
greet "Ann", 2
PRINT "5! is "; factorial(5)

SUB greet(who$, times)
    FOR i = 1 TO times
        PRINT "Hello "; who$
    NEXT
END SUB

FUNCTION factorial(n)
    IF n < 2 THEN RETURN 1
    RETURN n * factorial(n - 1)
END FUNCTION
```

Variables inside are their own; `SHARED name` in it, or `DIM SHARED name` in the main program,
makes one known. What is given is a copy, but an array, written `list$()`, is the same one inside.

## Files

```basic
WRITEFILE "/tmp/list.txt", "milk" & CHR$(10) & "rice" & CHR$(10)
APPENDFILE "/tmp/list.txt", "tea" & CHR$(10)

OPEN "/tmp/list.txt" FOR INPUT AS #1
WHILE NOT EOF(1)
    LINE INPUT #1, line$
    PRINT "- "; line$
WEND
CLOSE #1

file$ = DIR$("/home/Documents/*.txt")      ' the first name that fits
WHILE file$ <> ""
    PRINT file$; TAB(30); FILELEN("/home/Documents/" & file$)
    file$ = DIR$                           ' the next one
WEND
```

## Programs, the network and windows

```basic
SHELL "ls /home | sort > /tmp/names"       ' a line for the shell
RUN "tar", "-czf", "/tmp/my files.tar.gz", "/home/my files"
IF STATUS <> 0 THEN PRINT "that did not work"
PRINT "running since "; TRIM$(SHELL$("uptime"))

TRY
    page$ = HTTPGET$("https://example.com/")
    PRINT LEN(page$); " characters"
CATCH
    PRINT "no page: "; ERR$
END TRY

IF ASK("Clean up now?", "Every evening") THEN NOTIFY "Every evening", "Done."
```

Use `RUN` when a name comes from elsewhere: its arguments reach the program as they are, while
`SHELL` reads its line like the Terminal does, with `;`, `|` and `$`.

`MSGBOX`, `ASK` and `INPUTBOX$` show a window. Without a desktop they ask in the terminal.

## When something goes wrong

A mistake ends the script with a message. Between `TRY` and `CATCH` it goes on after `CATCH`
instead, also when it happened inside a `SUB` that was called there: `ERR$` tells what it was, and
`ERL` the line. `ERROR "text"` makes a mistake of your own. There is no `ON ERROR`.

## All words

### Statements

| Word | Written | What it does |
|---|---|---|
| `PRINT` | `PRINT a; b, c` | shows values; ? is short for it. A ; joins, a , goes to the next column, one at the end stays in the line |
| `TAB` | `PRINT TAB(20); x` | in PRINT: goes to a column |
| `SPC` | `PRINT SPC(4); x` | in PRINT: so many spaces |
| `INPUT` | `INPUT "Name"; name$` | asks the user for values |
| `LINE INPUT` | `LINE INPUT "Text: "; line$` | asks for a whole line, with its commas |
| `LET` | `LET x = 5` | gives a value to a variable; LET can be left out |
| `CONST` | `CONST LIMIT = 10` | a value that never changes and is known everywhere |
| `DIM` | `DIM a(10), names$(1 TO 5), x` | makes arrays and variables; DIM SHARED ones are known in every SUB |
| `REDIM` | `REDIM PRESERVE a(20)` | another size for an array; PRESERVE keeps what is in it |
| `SHARED` | `SHARED count, names$()` | in a SUB: these are the variables of the main program |
| `SWAP` | `SWAP a, b` | exchanges two variables |
| `IF` | `IF x > 5 THEN ... ELSEIF ... ELSE ... END IF` | does something only if; also in one line without END IF |
| `SELECT CASE` | `SELECT CASE x / CASE 1, 3 TO 5 / CASE IS > 9 / CASE ELSE / END SELECT` | one of many |
| `FOR` | `FOR i = 1 TO 10 STEP 2 ... NEXT` | repeats and counts |
| `WHILE` | `WHILE x < 5 ... WEND` | repeats as long as something is so |
| `DO` | `DO ... LOOP UNTIL x = 5` | repeats; WHILE or UNTIL at either end, or none |
| `EXIT` | `EXIT FOR` | leaves FOR, WHILE, DO, SUB or FUNCTION |
| `CONTINUE` | `CONTINUE FOR` | goes on with the next round of FOR, WHILE or DO |
| `SUB` | `SUB hello(name$) ... END SUB` | a command of your own; its variables are its own |
| `FUNCTION` | `FUNCTION double(x) ... double = x * 2 ... END FUNCTION` | a function of your own; RETURN value works, too |
| `CALL` | `CALL hello("Ann")` | runs a SUB; hello "Ann" is the same |
| `GOTO` | `GOTO again` | goes to the line with again: in front |
| `GOSUB` | `GOSUB part` | goes there, and comes back with RETURN |
| `RETURN` | `RETURN [value]` | back from GOSUB, SUB or FUNCTION |
| `ON` | `ON n GOTO one, two` | goes to the first, second ... place; also ON n GOSUB |
| `DATA` | `DATA 3, red, "a, b"` | values that READ takes |
| `READ` | `READ x, name$` | the next values of DATA |
| `RESTORE` | `RESTORE [label]` | READ begins again, or at a label |
| `TRY` | `TRY ... CATCH ... END TRY` | when something goes wrong between TRY and CATCH, it goes on after CATCH; ERR$ tells what it was |
| `OPEN` | `OPEN file$ FOR INPUT AS #1` | opens a file for INPUT, OUTPUT or APPEND |
| `PRINT #` | `PRINT #1, text$` | writes to a file |
| `INPUT #` | `INPUT #1, a, b$` | reads values with commas between them from a file |
| `LINE INPUT #` | `LINE INPUT #1, line$` | reads a line from a file |
| `CLOSE` | `CLOSE #1` | closes a file, or all of them |
| `END` | `END [code]` | ends the script, with this result for whoever started it |
| `REM` | `' a note` | a note for people; REM is the same |
| `AND` | `a AND b, a OR b, a XOR b, NOT a` | joins conditions; for whole numbers bit by bit |
| `MOD` | `a MOD b, a \ b, a ^ b, a$ & b$` | the rest of a division, division without a rest, power, texts joined |

### Commands

| Word | Written | What it does |
|---|---|---|
| `SHELL` | `SHELL line$` | runs a line of the shell; then STATUS has its result |
| `RUN` | `RUN program$, argument$, ...` | runs a program; the arguments may have spaces |
| `WRITEFILE` | `WRITEFILE file$, text$` | makes a file, or replaces it |
| `APPENDFILE` | `APPENDFILE file$, text$` | adds a text to the end of a file |
| `COPY` | `COPY from$, to$` | copies a file, to a name or into a folder |
| `MOVE` | `MOVE from$, to$` | moves or renames a file or folder |
| `DELETE` | `DELETE file$` | removes a file |
| `MKDIR` | `MKDIR folder$` | makes a folder |
| `RMDIR` | `RMDIR folder$` | removes an empty folder |
| `CHDIR` | `CHDIR folder$` | goes to a folder |
| `SETENV` | `SETENV name$, value$` | sets a variable for the programs that are run |
| `SLEEP` | `SLEEP seconds` | waits; 0.5 is half a second |
| `NOTIFY` | `NOTIFY title$[, text$]` | shows a notification |
| `MSGBOX` | `MSGBOX text$[, title$]` | shows a window with a text |
| `RANDOMIZE` | `RANDOMIZE [number]` | new random numbers, or the same ones again for a number |
| `CLS` | `CLS` | clears the screen |
| `COLOR` | `COLOR ink[, ground]` | colors from 0 to 15; COLOR -1 for the usual ones |
| `LOCATE` | `LOCATE row, column` | puts the cursor there |
| `ERROR` | `ERROR text$` | ends the script with this message, or goes to CATCH |
| `SPLIT` | `SPLIT text$, between$, list$()` | the parts of a text as list$(1) to list$(UBOUND(list$)) |
| `SORT` | `SORT array()` | puts a list in order |

### Functions

| Word | Written | What it does |
|---|---|---|
| `LEN` | `LEN(text$)` | how many characters a text has |
| `LEFT$` | `LEFT$(text$, count)` | the first characters |
| `RIGHT$` | `RIGHT$(text$, count)` | the last characters |
| `MID$` | `MID$(text$, from[, count])` | characters from the middle; the first one is 1 |
| `INSTR` | `INSTR([from,] text$, part$)` | where a part is, or 0 |
| `INSTRREV` | `INSTRREV(text$, part$)` | where a part is for the last time, or 0 |
| `REPLACE$` | `REPLACE$(text$, old$, new$)` | the text with every old$ replaced |
| `UCASE$` | `UCASE$(text$)` | in capital letters |
| `LCASE$` | `LCASE$(text$)` | in small letters |
| `TRIM$` | `TRIM$(text$)` | without spaces at both ends |
| `LTRIM$` | `LTRIM$(text$)` | without spaces at the front |
| `RTRIM$` | `RTRIM$(text$)` | without spaces at the end |
| `STR$` | `STR$(number)` | a number as text |
| `VAL` | `VAL(text$)` | the number that a text begins with, or 0 |
| `CHR$` | `CHR$(code)` | the character with this code (Unicode) |
| `ASC` | `ASC(text$)` | the code of the first character |
| `SPACE$` | `SPACE$(count)` | so many spaces |
| `STRING$` | `STRING$(count, text$)` | a text so many times |
| `HEX$` | `HEX$(number)` | to the base 16; &HFF is a number written so |
| `BIN$` | `BIN$(number)` | to the base 2; &B101 is a number written so |
| `FORMAT$` | `FORMAT$(number, "#,##0.00")` | a number in this form |
| `JOIN$` | `JOIN$(list$(), between$)` | all elements in one text |
| `LBOUND` | `LBOUND(array()[, dimension])` | the first index |
| `UBOUND` | `UBOUND(array()[, dimension])` | the last index |
| `ABS` | `ABS(x)` | without its sign |
| `INT` | `INT(x)` | the whole number below or equal |
| `FIX` | `FIX(x)` | without the fraction |
| `ROUND` | `ROUND(x[, digits])` | rounded, to so many digits after the point |
| `SGN` | `SGN(x)` | -1, 0 or 1 |
| `SQR` | `SQR(x)` | the square root |
| `SIN` | `SIN(x)` | sine; angles are in radians |
| `COS` | `COS(x)` | cosine |
| `TAN` | `TAN(x)` | tangent |
| `ATN` | `ATN(x)` | the angle with this tangent |
| `EXP` | `EXP(x)` | e to the power of x |
| `LOG` | `LOG(x)` | the natural logarithm |
| `MIN` | `MIN(a, b, ...)` | the smallest |
| `MAX` | `MAX(a, b, ...)` | the largest |
| `RND` | `RND` | a random number from 0 up to 1; INT(RND * 6) + 1 is a die |
| `PI` | `PI` | 3.14159265358979 |
| `TRUE` | `TRUE` | -1, what comparisons give |
| `FALSE` | `FALSE` | 0 |
| `COMMAND$` | `COMMAND$` | all arguments of the script in one text |
| `ARG$` | `ARG$(n)` | argument n; ARG$(0) is the script itself |
| `ARGC` | `ARGC` | how many arguments there are |
| `ENVIRON$` | `ENVIRON$(name$)` | a variable of the environment |
| `SHELL$` | `SHELL$(line$)` | runs a line of the shell and gives what it wrote |
| `RUN$` | `RUN$(program$, argument$, ...)` | runs a program and gives what it wrote |
| `STATUS` | `STATUS` | the result of the last SHELL or RUN; 0 is good |
| `READFILE$` | `READFILE$(file$)` | a whole file as text |
| `EOF` | `EOF(n)` | whether file n has no more lines |
| `FREEFILE` | `FREEFILE` | a file number that is free |
| `EXISTS` | `EXISTS(path$)` | whether a file or folder is there |
| `ISDIR` | `ISDIR(path$)` | whether it is a folder |
| `FILELEN` | `FILELEN(file$)` | how many bytes a file has |
| `DIR$` | `DIR$(pattern$)` | the first name in a folder that fits, such as "/home/*.txt"; DIR$ alone gives the next, at the end "" |
| `CURDIR$` | `CURDIR$` | the current folder |
| `DATE$` | `DATE$` | today, as 2026-12-24 |
| `TIME$` | `TIME$` | the time, as 18:30:00 |
| `TIMER` | `TIMER` | seconds since midnight |
| `HTTPGET$` | `HTTPGET$(address$)` | a page from the network |
| `ASK` | `ASK(text$[, title$])` | a window with Yes and No; TRUE for yes |
| `INPUTBOX$` | `INPUTBOX$(text$[, title$[, usual$]])` | a window that asks for a text |
| `ERR$` | `ERR$` | after CATCH: what went wrong |
| `ERL` | `ERL` | after CATCH: in which line |

## Limits

A script that asks for more ends with a message; none can take the computer's memory or make the
program crash.

| | At most |
|---|---|
| A script | 1 MB |
| One text | 8 MB |
| All variables together | 64 MB |
| An array | 1,000,000 elements, 4 dimensions |
| Calls inside each other | 1000 |
| Blocks or parentheses inside each other | 100 |
| Open files | 16 |

Numbers have about 15 digits (64-bit floating point).

**A script cannot press keys or move the mouse in other windows.** The system cannot tell reliably
whether the window in front asks for a password or belongs to a program that runs as root, so such
a command could do more than its user may. `SHELL` and `RUN` start programs with arguments instead.

## Examples in the system

They are in `/sys/basic` (`assets/basic` in the source). Copy one to `/home/scripts` to change it.

| Script | What it does |
|---|---|
| `backup.bas FOLDER [TARGET]` | packs a folder into a file with the date, and keeps the last five |
| `number.bas FOLDER ENDING NAME [yes]` | renames files to `NAME-001`, `NAME-002`, …; shows it first |
| `words.bas FILE [HOW MANY]` | the most frequent words of a text |
| `guess.bas` | a game: find the number |

## For developers

The language is `libs/system/basiclang`, which knows nothing about Ochre: everything outside of it
goes through the trait `System`. Its tests run on any computer (`cargo test -p basiclang`), with
every example of this page and of `assets/basic`. `userland/shell/basic` is the program.
