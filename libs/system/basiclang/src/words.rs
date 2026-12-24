//! All words of the language: what they are called, what they take, and a line of help for each.

/// Functions, with the kinds of their arguments: `s` a text, `n` a number, `a` an array; those
/// after `[` can be left out, and the one before `*` comes any number of times.
macro_rules! table {
    ($kind:ident, $all:ident: $($id:ident $name:literal $takes:literal $usage:literal $help:literal;)*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum $kind { $($id,)* }
        pub const $all: &[($kind, &str, &str, &str, &str)] = &[$(($kind::$id, $name, $takes, $usage, $help),)*];
        impl $kind {
            pub fn find(name: &str) -> Option<(Self, &'static str)> {
                $all.iter().find(|w| w.1 == name).map(|w| (w.0, w.2))
            }
            pub fn name(self) -> &'static str {
                $all.iter().find(|w| w.0 == self).map_or("", |w| w.1)
            }
        }
    };
}

table! { Function, FUNCTIONS:
    Len "LEN" "s" "LEN(text$)" "how many characters a text has";
    Left "LEFT$" "sn" "LEFT$(text$, count)" "the first characters";
    Right "RIGHT$" "sn" "RIGHT$(text$, count)" "the last characters";
    Mid "MID$" "sn[n" "MID$(text$, from[, count])" "characters from the middle; the first one is 1";
    InStr "INSTR" "?" "INSTR([from,] text$, part$)" "where a part is, or 0";
    InStrRev "INSTRREV" "ss" "INSTRREV(text$, part$)" "where a part is for the last time, or 0";
    Replace "REPLACE$" "sss" "REPLACE$(text$, old$, new$)" "the text with every old$ replaced";
    Upper "UCASE$" "s" "UCASE$(text$)" "in capital letters";
    Lower "LCASE$" "s" "LCASE$(text$)" "in small letters";
    Trim "TRIM$" "s" "TRIM$(text$)" "without spaces at both ends";
    TrimLeft "LTRIM$" "s" "LTRIM$(text$)" "without spaces at the front";
    TrimRight "RTRIM$" "s" "RTRIM$(text$)" "without spaces at the end";
    Str "STR$" "n" "STR$(number)" "a number as text";
    Val "VAL" "s" "VAL(text$)" "the number that a text begins with, or 0";
    Chr "CHR$" "n" "CHR$(code)" "the character with this code (Unicode)";
    Asc "ASC" "s" "ASC(text$)" "the code of the first character";
    Space "SPACE$" "n" "SPACE$(count)" "so many spaces";
    Repeat "STRING$" "ns" "STRING$(count, text$)" "a text so many times";
    Hex "HEX$" "n" "HEX$(number)" "to the base 16; &HFF is a number written so";
    Bin "BIN$" "n" "BIN$(number)" "to the base 2; &B101 is a number written so";
    Format "FORMAT$" "ns" "FORMAT$(number, \"#,##0.00\")" "a number in this form";
    Join "JOIN$" "as" "JOIN$(list$(), between$)" "all elements in one text";
    LBound "LBOUND" "a[n" "LBOUND(array()[, dimension])" "the first index";
    UBound "UBOUND" "a[n" "UBOUND(array()[, dimension])" "the last index";
    Abs "ABS" "n" "ABS(x)" "without its sign";
    Int "INT" "n" "INT(x)" "the whole number below or equal";
    Fix "FIX" "n" "FIX(x)" "without the fraction";
    Round "ROUND" "n[n" "ROUND(x[, digits])" "rounded, to so many digits after the point";
    Sgn "SGN" "n" "SGN(x)" "-1, 0 or 1";
    Sqr "SQR" "n" "SQR(x)" "the square root";
    Sin "SIN" "n" "SIN(x)" "sine; angles are in radians";
    Cos "COS" "n" "COS(x)" "cosine";
    Tan "TAN" "n" "TAN(x)" "tangent";
    Atn "ATN" "n" "ATN(x)" "the angle with this tangent";
    Exp "EXP" "n" "EXP(x)" "e to the power of x";
    Log "LOG" "n" "LOG(x)" "the natural logarithm";
    Min "MIN" "n*" "MIN(a, b, ...)" "the smallest";
    Max "MAX" "n*" "MAX(a, b, ...)" "the largest";
    Rnd "RND" "[n" "RND" "a random number from 0 up to 1; INT(RND * 6) + 1 is a die";
    Pi "PI" "" "PI" "3.14159265358979";
    True "TRUE" "" "TRUE" "-1, what comparisons give";
    False "FALSE" "" "FALSE" "0";
    Command "COMMAND$" "" "COMMAND$" "all arguments of the script in one text";
    Arg "ARG$" "n" "ARG$(n)" "argument n; ARG$(0) is the script itself";
    ArgCount "ARGC" "" "ARGC" "how many arguments there are";
    Environ "ENVIRON$" "s" "ENVIRON$(name$)" "a variable of the environment";
    ShellText "SHELL$" "s" "SHELL$(line$)" "runs a line of the shell and gives what it wrote";
    RunText "RUN$" "s[s*" "RUN$(program$, argument$, ...)" "runs a program and gives what it wrote";
    Status "STATUS" "" "STATUS" "the result of the last SHELL or RUN; 0 is good";
    ReadFile "READFILE$" "s" "READFILE$(file$)" "a whole file as text";
    Eof "EOF" "n" "EOF(n)" "whether file n has no more lines";
    FreeFile "FREEFILE" "" "FREEFILE" "a file number that is free";
    Exists "EXISTS" "s" "EXISTS(path$)" "whether a file or folder is there";
    IsDir "ISDIR" "s" "ISDIR(path$)" "whether it is a folder";
    FileLen "FILELEN" "s" "FILELEN(file$)" "how many bytes a file has";
    Dir "DIR$" "[s" "DIR$(pattern$)" "the first name in a folder that fits, such as \"/home/*.txt\"; DIR$ alone gives the next, at the end \"\"";
    CurDir "CURDIR$" "" "CURDIR$" "the current folder";
    Date "DATE$" "" "DATE$" "today, as 2026-12-24";
    Time "TIME$" "" "TIME$" "the time, as 18:30:00";
    Timer "TIMER" "" "TIMER" "seconds since midnight";
    HttpGet "HTTPGET$" "s" "HTTPGET$(address$)" "a page from the network";
    Ask "ASK" "s[s" "ASK(text$[, title$])" "a window with Yes and No; TRUE for yes";
    InputBox "INPUTBOX$" "s[ss" "INPUTBOX$(text$[, title$[, usual$]])" "a window that asks for a text";
    ErrText "ERR$" "" "ERR$" "after CATCH: what went wrong";
    ErrLine "ERL" "" "ERL" "after CATCH: in which line";
}

table! { Command, COMMANDS:
    Shell "SHELL" "s" "SHELL line$" "runs a line of the shell; then STATUS has its result";
    Run "RUN" "s[s*" "RUN program$, argument$, ..." "runs a program; the arguments may have spaces";
    WriteFile "WRITEFILE" "ss" "WRITEFILE file$, text$" "makes a file, or replaces it";
    AppendFile "APPENDFILE" "ss" "APPENDFILE file$, text$" "adds a text to the end of a file";
    Copy "COPY" "ss" "COPY from$, to$" "copies a file, to a name or into a folder";
    Move "MOVE" "ss" "MOVE from$, to$" "moves or renames a file or folder";
    Delete "DELETE" "s" "DELETE file$" "removes a file";
    MkDir "MKDIR" "s" "MKDIR folder$" "makes a folder";
    RmDir "RMDIR" "s" "RMDIR folder$" "removes an empty folder";
    ChDir "CHDIR" "s" "CHDIR folder$" "goes to a folder";
    SetEnv "SETENV" "ss" "SETENV name$, value$" "sets a variable for the programs that are run";
    Sleep "SLEEP" "n" "SLEEP seconds" "waits; 0.5 is half a second";
    Notify "NOTIFY" "s[s" "NOTIFY title$[, text$]" "shows a notification";
    MsgBox "MSGBOX" "s[s" "MSGBOX text$[, title$]" "shows a window with a text";
    Randomize "RANDOMIZE" "[n" "RANDOMIZE [number]" "new random numbers, or the same ones again for a number";
    Cls "CLS" "" "CLS" "clears the screen";
    Color "COLOR" "n[n" "COLOR ink[, ground]" "colors from 0 to 15; COLOR -1 for the usual ones";
    Locate "LOCATE" "nn" "LOCATE row, column" "puts the cursor there";
    Error "ERROR" "s" "ERROR text$" "ends the script with this message, or goes to CATCH";
    Split "SPLIT" "ssa" "SPLIT text$, between$, list$()" "the parts of a text as list$(1) to list$(UBOUND(list$))";
    Sort "SORT" "a" "SORT array()" "puts a list in order";
}

/// What has a form of its own: name, usage and help.
pub const STATEMENTS: &[(&str, &str, &str)] = &[
    ("PRINT", "PRINT a; b, c", "shows values; ? is short for it. A ; joins, a , goes to the next column, one at the end stays in the line"),
    ("TAB", "PRINT TAB(20); x", "in PRINT: goes to a column"),
    ("SPC", "PRINT SPC(4); x", "in PRINT: so many spaces"),
    ("INPUT", "INPUT \"Name\"; name$", "asks the user for values"),
    ("LINE INPUT", "LINE INPUT \"Text: \"; line$", "asks for a whole line, with its commas"),
    ("LET", "LET x = 5", "gives a value to a variable; LET can be left out"),
    ("CONST", "CONST LIMIT = 10", "a value that never changes and is known everywhere"),
    ("DIM", "DIM a(10), names$(1 TO 5), x", "makes arrays and variables; DIM SHARED ones are known in every SUB"),
    ("REDIM", "REDIM PRESERVE a(20)", "another size for an array; PRESERVE keeps what is in it"),
    ("SHARED", "SHARED count, names$()", "in a SUB: these are the variables of the main program"),
    ("SWAP", "SWAP a, b", "exchanges two variables"),
    ("IF", "IF x > 5 THEN ... ELSEIF ... ELSE ... END IF", "does something only if; also in one line without END IF"),
    ("SELECT CASE", "SELECT CASE x / CASE 1, 3 TO 5 / CASE IS > 9 / CASE ELSE / END SELECT", "one of many"),
    ("FOR", "FOR i = 1 TO 10 STEP 2 ... NEXT", "repeats and counts"),
    ("WHILE", "WHILE x < 5 ... WEND", "repeats as long as something is so"),
    ("DO", "DO ... LOOP UNTIL x = 5", "repeats; WHILE or UNTIL at either end, or none"),
    ("EXIT", "EXIT FOR", "leaves FOR, WHILE, DO, SUB or FUNCTION"),
    ("CONTINUE", "CONTINUE FOR", "goes on with the next round of FOR, WHILE or DO"),
    ("SUB", "SUB hello(name$) ... END SUB", "a command of your own; its variables are its own"),
    ("FUNCTION", "FUNCTION double(x) ... double = x * 2 ... END FUNCTION", "a function of your own; RETURN value works, too"),
    ("CALL", "CALL hello(\"Ann\")", "runs a SUB; hello \"Ann\" is the same"),
    ("GOTO", "GOTO again", "goes to the line with again: in front"),
    ("GOSUB", "GOSUB part", "goes there, and comes back with RETURN"),
    ("RETURN", "RETURN [value]", "back from GOSUB, SUB or FUNCTION"),
    ("ON", "ON n GOTO one, two", "goes to the first, second ... place; also ON n GOSUB"),
    ("DATA", "DATA 3, red, \"a, b\"", "values that READ takes"),
    ("READ", "READ x, name$", "the next values of DATA"),
    ("RESTORE", "RESTORE [label]", "READ begins again, or at a label"),
    ("TRY", "TRY ... CATCH ... END TRY", "when something goes wrong between TRY and CATCH, it goes on after CATCH; ERR$ tells what it was"),
    ("OPEN", "OPEN file$ FOR INPUT AS #1", "opens a file for INPUT, OUTPUT or APPEND"),
    ("PRINT #", "PRINT #1, text$", "writes to a file"),
    ("INPUT #", "INPUT #1, a, b$", "reads values with commas between them from a file"),
    ("LINE INPUT #", "LINE INPUT #1, line$", "reads a line from a file"),
    ("CLOSE", "CLOSE #1", "closes a file, or all of them"),
    ("END", "END [code]", "ends the script, with this result for whoever started it"),
    ("REM", "' a note", "a note for people; REM is the same"),
    ("AND", "a AND b, a OR b, a XOR b, NOT a", "joins conditions; for whole numbers bit by bit"),
    ("MOD", "a MOD b, a \\ b, a ^ b, a$ & b$", "the rest of a division, division without a rest, power, texts joined"),
];

/// Words that are only a part of others, and those that people know from elsewhere.
const PARTS: &[&str] = &[
    "THEN", "ELSE", "ELSEIF", "ENDIF", "CASE", "SELECT", "TO", "STEP", "NEXT", "WEND", "UNTIL", "LOOP", "CATCH", "OR", "XOR", "NOT", "PRESERVE", "IS", "STOP",
];

/// Whether a variable, SUB or label cannot be called this.
pub fn is_reserved(name: &str) -> bool {
    PARTS.contains(&name) || Function::find(name).is_some() || Command::find(name).is_some() || STATEMENTS.iter().any(|s| s.0 == name)
}

/// Usage and help of a word, for `HELP`.
pub fn help(name: &str) -> Vec<(&'static str, &'static str)> {
    let name = name.trim().to_uppercase();
    let is = |n: &str| n == name || n.trim_end_matches('$') == name || n.strip_suffix(" #").is_some_and(|n| n == name) || n.split(' ').next() == Some(&*name);
    let statements = STATEMENTS.iter().filter(|s| is(s.0)).map(|s| (s.1, s.2));
    let commands = COMMANDS.iter().filter(|c| is(c.1)).map(|c| (c.3, c.4));
    statements.chain(commands).chain(FUNCTIONS.iter().filter(|f| is(f.1)).map(|f| (f.3, f.4))).collect()
}

/// The names of everything, in groups with a title.
pub fn groups() -> [(&'static str, Vec<&'static str>); 3] {
    [
        ("Statements", STATEMENTS.iter().map(|s| s.0).collect()),
        ("Commands", COMMANDS.iter().map(|c| c.1).collect()),
        ("Functions", FUNCTIONS.iter().map(|f| f.1).collect()),
    ]
}
