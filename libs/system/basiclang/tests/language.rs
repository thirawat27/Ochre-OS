//! Every statement and function, wrong scripts, and the limits.

mod common;

use basiclang::{Basic, Ended, check, words};
use common::{Fake, play, shown, wrong};

/// Prints one expression.
fn value(expression: &str) -> String {
    shown(&format!("PRINT {expression}")).trim_end_matches('\n').into()
}

fn all(pairs: &[(&str, &str)]) {
    for (e, want) in pairs {
        assert_eq!(value(e), *want, "{e}");
    }
}

#[test]
fn calculates() {
    all(&[
        ("1 + 2 * 3", "7"),
        ("(1 + 2) * 3", "9"),
        ("2 ^ 3 ^ 2", "64"),
        ("-2 ^ 2", "-4"),
        ("2 ^ -1", "0.5"),
        ("7 \\ 2; 7 MOD 3; -7 MOD 3", "31-1"),
        ("10 - 3 - 2", "5"),
        ("0.1 + 0.2", "0.3"),
        ("1 / 3", "0.333333333333333"),
        ("1 < 2; 1 = 2; 1 <> 2; 2 <= 2; 1 >= 2; 1 > 2", "-10-1-100"),
        ("NOT 1 = 2; NOT 0", "-1-1"),
        ("6 AND 3; 6 OR 3; 6 XOR 3", "275"),
        ("1 = 1 AND 2 = 2 OR 1 = 2", "-1"),
        ("&HFF + &B101", "260"),
        ("+5; -(-5)", "55"),
        ("1E3; 2.5e-3", "10000.0025"),
        ("\"a\" + \"b\" & 5 & 1.5", "ab51.5"),
        ("\"a\" < \"b\"; \"b\" = \"B\"; \"a\" >= \"a\"", "-10-1"),
        ("TRUE; FALSE; PI", "-103.14159265358979"),
    ]);
}

#[test]
fn functions_of_text() {
    all(&[
        ("LEN(\"ภาษา\"); LEN(\"\")", "40"),
        ("LEFT$(\"hello\", 2); RIGHT$(\"hello\", 2); RIGHT$(\"ab\", 9); LEFT$(\"ab\", 0)", "heloab"),
        ("MID$(\"hello\", 2, 3); MID$(\"hello\", 4); MID$(\"ab\", 9)", "elllo"),
        ("MID$(\"สวัสดี\", 1, 2)", "สว"),
        ("INSTR(\"banana\", \"an\"); INSTR(3, \"banana\", \"an\"); INSTR(\"abc\", \"x\"); INSTR(9, \"ab\", \"b\")", "2400"),
        ("INSTRREV(\"/a/b\", \"/\"); INSTRREV(\"a\", \"/\")", "30"),
        ("REPLACE$(\"a-b-c\", \"-\", \"++\"); REPLACE$(\"a\", \"\", \"x\")", "a++b++ca"),
        ("UCASE$(\"abcé\"); LCASE$(\"ABC\")", "ABCÉabc"),
        ("\"[\"; TRIM$(\"  a  \"); \"|\"; LTRIM$(\"  a\"); \"|\"; RTRIM$(\"a  \"); \"]\"", "[a|a|a]"),
        ("STR$(5); STR$(-1.5)", "5-1.5"),
        ("VAL(\"12abc\"); VAL(\"abc\"); VAL(\" -3.5 \"); VAL(\"&HFF\"); VAL(\"&B11\")", "120-3.52553"),
        ("CHR$(65); CHR$(3585); ASC(\"A\"); ASC(\"ก\")", "Aก653585"),
        ("\"[\"; SPACE$(3); \"]\"; STRING$(3, \"ab\")", "[   ]ababab"),
        ("HEX$(255); BIN$(5)", "FF101"),
        ("FORMAT$(1234.5, \"#,##0.00\"); FORMAT$(7, \"000\")", "1,234.50007"),
    ]);
}

#[test]
fn functions_of_numbers() {
    all(&[
        ("ABS(-3); INT(-1.5); FIX(-1.5); INT(1.9)", "3-2-11"),
        ("ROUND(2.5); ROUND(-2.5); ROUND(3.14159, 2); ROUND(1234, -2)", "3-33.141200"),
        ("SGN(-5); SGN(0); SGN(2)", "-101"),
        ("SQR(16); EXP(0); LOG(1)", "410"),
        ("SIN(0); COS(0); TAN(0); ATN(0)", "0100"),
        ("MIN(3, 1, 2); MAX(3, 1, 2); MAX(5)", "135"),
        ("DATE$; \" \"; TIME$; \" \"; TIMER", "2026-12-24 18:30:05 66605.25"),
    ]);
    let out = shown("RANDOMIZE 5\na = RND\nRANDOMIZE 5\nPRINT a = RND(1); a >= 0 AND a < 1; RND <> a");
    assert_eq!(out, "-1-1-1\n");
    shown("RANDOMIZE\nFOR i = 1 TO 1000\nx = INT(RND * 6) + 1\nIF x < 1 OR x > 6 THEN ERROR \"no die\"\nNEXT");
}

#[test]
fn print_has_columns() {
    assert_eq!(shown("PRINT\nPRINT 1;\nPRINT 2\n? \"x\""), "\n12\nx\n");
    assert_eq!(shown("PRINT \"ab\", \"c\""), format!("ab{}c\n", " ".repeat(12)));
    assert_eq!(shown("PRINT \"ab\"; TAB(6); \"c\"; SPC(2); \"d\""), "ab   c  d\n");
    assert_eq!(shown("PRINT \"abcdef\"; TAB(3); \"x\""), "abcdef\n  x\n");
    // Marks of Thai take no column.
    assert_eq!(shown("PRINT \"ที่\"; TAB(3); \"x\""), "ที่ x\n");
}

#[test]
fn variables_and_arrays() {
    assert_eq!(shown("LET a = 1: b$ = \"x\"\nA += 2: a *= 3: a -= 1: a /= 2: b$ += \"y\": b$ &= 5\nPRINT a; B$; c; d$"), "4xy50\n");
    assert_eq!(shown("n% = 2.6: PRINT n%\nDIM a%(2): a%(1) = 1.2: PRINT a%(1)"), "3\n1\n");
    assert_eq!(shown("DIM a(3), b$(1 TO 2, 0 TO 1)\na(0) = 5: a(3) = 7: a(3) += 1: b$(2, 1) = \"z\"\nPRINT a(0); a(3); a(1); b$(2, 1); b$(1, 0)"), "580z\n");
    assert_eq!(shown("DIM a(5 TO 9, 2)\nPRINT LBOUND(a); UBOUND(a()); LBOUND(a, 2); UBOUND(a, 2)"), "5902\n");
    assert_eq!(shown("DIM a(2)\na(2) = 9\nREDIM PRESERVE a(4)\nPRINT a(2); UBOUND(a)\nREDIM a(1 TO 2)\nPRINT a(2)"), "94\n0\n");
    assert_eq!(shown("a = 1: b = 2: SWAP a, b: PRINT a; b\nDIM c$(2): c$(1) = \"x\": d$ = \"y\"\nSWAP c$(1), d$\nPRINT c$(1); d$"), "21\nyx\n");
    assert_eq!(shown("CONST LIMIT = 10, NAME$ = \"n\"\nPRINT LIMIT; NAME$\nshow\nSUB show\nPRINT LIMIT\nEND SUB"), "10n\n10\n");
    assert_eq!(shown("ชื่อ$ = \"สมชาย\": PRINT \"สวัสดี \"; ชื่อ$"), "สวัสดี สมชาย\n");
    assert_eq!(shown("a = 1 + _ ' more\n 2\nPRINT a ' note\nREM nothing"), "3\n");
}

#[test]
fn lists() {
    assert_eq!(shown("SPLIT \"a,b,,c\", \",\", p$()\nPRINT UBOUND(p$); p$(1); p$(4)\nPRINT JOIN$(p$(), \"-\")"), "4ac\na-b--c\n");
    assert_eq!(shown("SPLIT \"\", \",\", p$()\nPRINT UBOUND(p$); JOIN$(p$, \"x\")"), "0\n");
    assert_eq!(shown("SPLIT \"กข\", \"\", p$()\nPRINT UBOUND(p$); p$(2)"), "2ข\n");
    assert_eq!(shown("SPLIT \"pear,apple\", \",\", p$()\nSORT p$()\nPRINT p$(1)"), "apple\n");
    assert_eq!(shown("DIM a(2)\na(0) = 3: a(1) = -1: a(2) = 10\nSORT a()\nPRINT JOIN$(a(), \" \")"), "-1 3 10\n");
}

#[test]
fn conditions() {
    let s = "FOR i = 1 TO 4\nIF i = 1 THEN\nPRINT \"one\";\nELSEIF i = 2 THEN\nPRINT \"two\";\nELSE IF i = 3 THEN\nPRINT \"three\";\nELSE\nPRINT \"more\"\nEND IF\nNEXT";
    assert_eq!(shown(s), "onetwothreemore\n");
    assert_eq!(shown("IF 1 THEN PRINT 1: PRINT 2 ELSE PRINT 3: PRINT 4\nIF 0 THEN PRINT 1: PRINT 2 ELSE PRINT 3: PRINT 4"), "1\n2\n3\n4\n");
    // An ELSE belongs to the last IF that has none.
    let s = "FOR a = 0 TO 1: FOR b = 0 TO 1\nIF a THEN IF b THEN PRINT 1; ELSE PRINT 2; ELSE PRINT 3;\nNEXT b, a";
    assert_eq!(shown(s), "3321");
    assert_eq!(shown("IF 0 THEN PRINT 1 ELSE IF 1 THEN PRINT 2 ELSE PRINT 3"), "2\n");
    assert_eq!(shown("IF 1 THEN FOR i = 1 TO 2: PRINT i;: NEXT\nPRINT"), "12\n");
    assert_eq!(shown("IF 1 THEN\nENDIF\nPRINT 1"), "1\n");
    let s = "FOR i = 1 TO 6\nSELECT CASE i\nCASE 1, 3: PRINT \"a\";\nCASE 4 TO 5\nPRINT \"b\";\nCASE IS > 5: PRINT \"c\";\nCASE ELSE\nPRINT \"d\";\nEND SELECT\nNEXT";
    assert_eq!(shown(s), "adabbc");
    assert_eq!(shown("SELECT CASE \"b\"\nCASE \"a\" TO \"c\"\nPRINT 1\nEND SELECT\nSELECT CASE 5\nEND SELECT"), "1\n");
}

#[test]
fn loops() {
    assert_eq!(shown("FOR i = 5 TO 1 STEP -2: PRINT i;: NEXT i: PRINT i"), "531-1\n");
    assert_eq!(shown("FOR i = 1 TO 0: PRINT i: NEXT: PRINT \"none\""), "none\n");
    assert_eq!(shown("FOR i = 0 TO 1 STEP 0.25: PRINT i; \" \";: NEXT"), "0 0.25 0.5 0.75 1 ");
    assert_eq!(shown("WHILE i < 3: i += 1: PRINT i;: WEND\nWHILE i < 5\ni += 1\nEND WHILE\nPRINT i"), "1235\n");
    assert_eq!(shown("DO: i += 1: LOOP UNTIL i = 5: PRINT i\nDO WHILE i > 2: i -= 1: LOOP: PRINT i\nDO UNTIL i = 9: i += 1: LOOP: PRINT i"), "5\n2\n9\n");
    assert_eq!(shown("DO: i += 1: LOOP WHILE i < 3: PRINT i"), "3\n");
    let s = "FOR i = 1 TO 9\nIF i = 2 THEN CONTINUE FOR\nIF i = 5 THEN EXIT FOR\nPRINT i;\nNEXT\nDO\nn += 1\nIF n = 1 THEN CONTINUE DO\nIF n > 2 THEN EXIT DO\nLOOP\nWHILE 1\nEXIT WHILE\nWEND\nPRINT n";
    assert_eq!(shown(s), "1343\n");
    assert_eq!(shown("DO\nFOR i = 1 TO 3\nEXIT DO\nNEXT\nLOOP\nPRINT i"), "1\n");
}

#[test]
fn own_commands_and_functions() {
    assert_eq!(shown("hello \"Ann\", 2\nhello(\"Bob\", 1)\nCALL hello(\"C\", 0)\nSUB hello(n$, x)\nPRINT n$; x\nEND SUB"), "Ann2\nBob1\nC0\n");
    assert_eq!(shown("PRINT fact(5)\nFUNCTION fact(n)\nIF n < 2 THEN fact = 1 ELSE fact = n * fact(n - 1)\nEND FUNCTION"), "120\n");
    assert_eq!(
        shown(
            "PRINT twice$(\"a\"); none; none$\nFUNCTION twice$(s$)\nRETURN s$ & s$\nEND FUNCTION\nFUNCTION none\nEND FUNCTION\nFUNCTION none$\nEXIT FUNCTION\nEND FUNCTION"
        ),
        "aa0\n"
    );
    // Variables inside are others than outside, and values that are given stay as they are.
    assert_eq!(shown("x = 1: y = 2\nchange y\nPRINT x; y\nSUB change(a)\nx = 9: a = 9\nEND SUB"), "12\n");
    assert_eq!(shown("DIM SHARED total\nadd 5: add 6\nPRINT total; count\nSUB add(n)\nSHARED count\ntotal += n: count += 1\nEND SUB"), "112\n");
    // An array that is given is the same one inside.
    assert_eq!(
        shown(
            "DIM a(3), b$(4)\nfill a(), 7\nPRINT a(3); UBOUND(b$)\nmake b$()\nPRINT b$(1)\nSUB fill(x(), v)\nFOR i = 0 TO UBOUND(x): x(i) = v: NEXT\nEND SUB\nSUB make(t$())\nREDIM t$(1)\nt$(1) = \"m\"\nEND SUB"
        ),
        "74\nm\n"
    );
}

#[test]
fn jumps() {
    assert_eq!(shown("10 i = i + 1\n20 IF i < 3 THEN 10\n30 PRINT i\nGOTO done\nPRINT \"no\"\ndone:\nPRINT \"end\""), "3\nend\n");
    assert_eq!(shown("GOSUB part: GOSUB part\nGOTO over\npart: PRINT \"p\";\nRETURN\nover: PRINT"), "pp\n");
    assert_eq!(
        shown(
            "FOR i = 0 TO 3\nON i GOSUB a, b\nNEXT\nGOTO z\na: PRINT \"a\";: RETURN\nb: PRINT \"b\";: RETURN\nz: ON 2 GOTO x, y\nx: PRINT \"x\"\ny: PRINT \"y\""
        ),
        "aby\n"
    );
    assert_eq!(shown("s\nSUB s\nGOSUB in\nPRINT 2\nEXIT SUB\nin: PRINT 1\nRETURN\nEND SUB"), "1\n2\n");
    assert_eq!(shown("s\nPRINT 2\nSUB s\nPRINT 1\nRETURN\nPRINT 3\nEND SUB"), "1\n2\n");
}

#[test]
fn data() {
    assert_eq!(
        shown("READ a, b$, c$: PRINT a; b$; c$\nRESTORE: READ a: PRINT a\nRESTORE two: READ a: PRINT a\nDATA 1, red apple, \"x, y\"\ntwo: DATA 2"),
        "1red applex, y\n1\n2\n"
    );
    assert_eq!(wrong("DATA 1\nREAD a, b"), (2, "READ found no more DATA".into()));
    assert_eq!(wrong("READ a\nDATA x"), (1, "DATA has \"x\" where READ needs a number".into()));
}

#[test]
fn input_asks_again() {
    let mut f = Fake::typing(&["Ann, Bee", "x", "5", "1", "1, two", "a, b"]);
    let s = "INPUT \"Name\"; n$\nINPUT \"Age: \", a\nDIM v$(3)\nINPUT i, v$(i + 1)\nLINE INPUT \"Text: \"; t$\nPRINT n$; a; i; v$(2); t$";
    assert_eq!(play(s, &[], &mut f), Ended::Done);
    let want = "Name? Age: Please type a number.\n? ? Please type 2 values with commas between them.\n? Text: Ann, Bee51twoa, b\n";
    assert_eq!(f.shown, want);
    assert_eq!(wrong("PRINT 1\nINPUT a"), (2, "there is no more input".into()));
}

#[test]
fn errors_can_be_caught() {
    assert_eq!(shown("TRY\nPRINT 1 / 0\nPRINT \"no\"\nCATCH\nPRINT ERL; ERR$\nEND TRY\nPRINT \"on\""), "2a number was divided by 0\non\n");
    assert_eq!(shown("TRY\nPRINT 1\nCATCH\nPRINT 2\nEND TRY"), "1\n");
    // From inside of calls, with the variables of the place where TRY is.
    let s = "x = 5\nTRY\ny = 1 + deep(3)\nCATCH\nPRINT ERR$; x; y\nEND TRY\nFUNCTION deep(n)\nx = 7\nIF n = 0 THEN ERROR \"bottom\"\ndeep = 1 + deep(n - 1)\nEND FUNCTION";
    assert_eq!(shown(s), "bottom50\n");
    assert_eq!(shown("TRY\nTRY\nERROR \"a\"\nCATCH\nERROR ERR$ & \"b\"\nEND TRY\nCATCH\nPRINT ERR$\nEND TRY"), "ab\n");
    assert_eq!(shown("TRY\nGOSUB p\nCATCH\nPRINT ERL\nEND TRY\nGOTO z\np: ERROR \"x\"\nz:"), "7\n");
    // The same again and again leaves nothing behind.
    assert_eq!(shown("FOR i = 1 TO 5000\nTRY\nf 1\nCATCH\nn += 1\nEND TRY\nNEXT\nPRINT n\nSUB f(a)\nGOSUB q\nEXIT SUB\nq: ERROR \"x\"\nEND SUB"), "5000\n");
}

#[test]
fn ends_have_a_result() {
    let end = |s: &str| play(s, &[], &mut Fake::new());
    assert_eq!((end("END"), end("END 3"), end("s\nSUB s\nEND 7\nEND SUB")), (Ended::End(0), Ended::End(3), Ended::End(7)));
    assert_eq!(wrong("END 256").0, 1);
    let mut f = Fake { patience: Some(100), ..Fake::new() };
    assert_eq!(play("TRY\nDO: LOOP\nCATCH\nPRINT \"caught\"\nEND TRY", &[], &mut f), Ended::Stopped);
    assert_eq!(f.shown, "");
}

#[test]
fn files_line_by_line() {
    let mut f = Fake::new();
    f.put("/home/in.csv", "Ann,5\n\"B, C\",6\n");
    let s = "OPEN \"in.csv\" FOR INPUT AS #1\nn = FREEFILE\nOPEN \"/tmp/out\" FOR OUTPUT AS #n\nWHILE NOT EOF(1)\nINPUT #1, a$, b\nPRINT #n, a$; TAB(8); b\nWEND\nCLOSE #1, #n\nOPEN \"/tmp/out\" FOR APPEND AS 3\nPRINT #3, \"end\"\nCLOSE\nOPEN \"/tmp/out\" FOR INPUT AS #1\nLINE INPUT #1, l$\nPRINT n; l$";
    assert_eq!(play(s, &[], &mut f), Ended::Done);
    assert_eq!((f.file("/tmp/out").unwrap().as_str(), f.shown.as_str()), ("Ann    5\nB, C   6\nend\n", "2Ann    5\n"));
    assert_eq!(wrong("OPEN \"x\" FOR INPUT AS #1"), (1, "x: it is not there".into()));
    assert_eq!(wrong("PRINT #4, 1"), (1, "file #4 is not open".into()));
    assert_eq!(wrong("OPEN \"x\" FOR OUTPUT AS #1\nLINE INPUT #1, a$").1, "file #1 is open for writing, not for INPUT");
    assert_eq!(wrong("WRITEFILE \"x\", \"\"\nOPEN \"x\" FOR INPUT AS #1\nLINE INPUT #1, a$").0, 3);
    assert_eq!(wrong("OPEN \"full\" FOR OUTPUT AS #1\nCLOSE #1"), (2, "full: the disk is full".into()));
    assert_eq!(wrong("OPEN \"full\" FOR OUTPUT AS #1").1, "full: the disk is full");
    assert_eq!(wrong("FOR i = 1 TO 99\nOPEN \"f\" & i FOR OUTPUT AS #i\nNEXT").1, "16 files are open already");
}

#[test]
fn whole_files_and_folders() {
    let mut f = Fake::new();
    let s = "MKDIR \"d\"\nWRITEFILE \"d/a.txt\", \"one\"\nAPPENDFILE \"d/a.txt\", \"two\"\nCOPY \"d/a.txt\", \"b.txt\"\nCOPY \"b.txt\", \"d\"\nPRINT READFILE$(\"d/b.txt\"); FILELEN(\"b.txt\")\nMOVE \"b.txt\", \"d/c.md\"\nPRINT EXISTS(\"b.txt\"); EXISTS(\"d\"); ISDIR(\"d\"); ISDIR(\"d/a.txt\")\nn$ = DIR$(\"d/*.txt\")\nWHILE n$ <> \"\": PRINT n$;: n$ = DIR$: WEND\nPRINT DIR$(\"d\")\nCHDIR \"d\"\nPRINT CURDIR$\nDELETE \"a.txt\": DELETE \"b.txt\": DELETE \"c.md\"\nCHDIR \"/home\": RMDIR \"d\"\nPRINT EXISTS(\"d\")";
    assert_eq!(play(s, &[], &mut f), Ended::Done);
    assert_eq!(f.shown, "onetwo6\n0-1-10\na.txtb.txta.txt\n/home/d\n0\n");
    assert_eq!(wrong("DELETE \"/tmp\"").1, "/tmp: DELETE works with files, and this is a folder; RMDIR removes an empty one");
    assert_eq!(wrong("COPY \"/tmp\", \"x\"").1, "/tmp: COPY works with files, and this is a folder");
    for s in ["DELETE \"x\"", "MOVE \"x\", \"y\"", "PRINT READFILE$(\"x\")", "PRINT FILELEN(\"x\")", "CHDIR \"x\"", "PRINT DIR$(\"x/*\")"] {
        assert!(wrong(s).1.ends_with("it is not there"), "{s}");
    }
}

#[test]
fn programs_and_the_rest_of_the_system() {
    let mut f = Fake::new();
    f.env.insert("USER".into(), "me".into());
    let s = "SHELL \"false x\": PRINT STATUS\nPRINT SHELL$(\"ls | wc\"); STATUS\nRUN \"tar\", \"my file\"\nRUN \"date\"\nPRINT RUN$(\"echo\", \"a b\")\nPRINT ENVIRON$(\"USER\"); ENVIRON$(\"NO\")\nSETENV \"A\", \"1\": PRINT ENVIRON$(\"A\")\nPRINT ARGC; ARG$(0); ARG$(2); ARG$(9); \"|\"; COMMAND$\nPRINT HTTPGET$(\"http://x\")\nNOTIFY \"t\", \"b\": NOTIFY \"only\"\nMSGBOX \"m\"\nPRINT ASK(\"ok?\", \"T\"); INPUTBOX$(\"q\", \"T\", \"u\"); INPUTBOX$(\"q\")\nSLEEP 0.5\nCLS: COLOR 3: COLOR 1, 2: COLOR -1: LOCATE 1, 1";
    let ended = play(s, &["s.bas", "one", "two words"], &mut f);
    assert_eq!(ended, Ended::Done);
    assert_eq!(f.shown, "1\n<ls | wc>0\n<echo a b>\nme\n1\n2s.bastwo words|one two words\npage of http://x\n-1U\n");
    assert_eq!(f.ran, ["false x", "ls | wc", "tar my file", "date", "echo a b"]);
    assert_eq!(f.told, ["t|b", "only|", "|m", "T|ok?", "T|q", "|q"]);
    assert_eq!(f.slept, 0.5);
    assert_eq!(wrong("SHELL \"nothing\"").1, "nothing: command not found");
    assert_eq!(wrong("PRINT HTTPGET$(\"x\")").1, "x: this is no address");
}

#[test]
fn wrong_scripts_tell_their_line() {
    let all = [
        ("PRINT 1\nPRIMT 2", 2, "PRIMT is not known"),
        ("x = ", 1, "a value is missing before the end of the line"),
        ("x = (1 + 2", 1, ") is missing"),
        ("a$ = 5", 1, "a text is needed here"),
        ("a = \"5\"", 1, "a number is needed here"),
        ("a = 1 + \"x\"", 1, "do not go together"),
        ("a$ = \"x\" * \"y\"", 1, "only with numbers"),
        ("IF a$ THEN PRINT", 1, "a number is needed"),
        ("PRINT \"a", 1, "no closing"),
        ("\n\nIF 1 THEN\nPRINT", 3, "IF has no END IF"),
        ("FOR i = 1 TO 2\nWEND", 2, "the FOR of line 1 needs its NEXT first"),
        ("FOR i = 1 TO 2\nNEXT j", 2, "NEXT J does not fit to FOR I"),
        ("NEXT", 1, "NEXT has nothing to end"),
        ("ELSE", 1, "ELSE has nothing"),
        ("CASE 1", 1, "CASE has nothing"),
        ("LOOP", 1, "LOOP has nothing"),
        ("END IF", 1, "END IF has nothing"),
        ("END SUB", 1, "END SUB has nothing"),
        ("SUB a\nEND FUNCTION", 2, "needs its END SUB"),
        ("SUB a\nPRINT", 1, "SUB has no END SUB"),
        ("FUNCTION a\nPRINT", 1, "FUNCTION has no END FUNCTION"),
        ("IF 1 THEN\nSUB a\nEND SUB\nEND IF", 2, "cannot begin inside"),
        ("SUB a\nEND SUB\nSUB a\nEND SUB", 3, "there are two A"),
        ("SUB a(x, x)\nEND SUB", 1, "there are two X"),
        ("SUB a(x)\nEND SUB\na", 3, "A needs 1 arguments, not 0"),
        ("SUB a(x)\nEND SUB\na 1, 2", 3, "too much"),
        ("SUB a\nEND SUB\nx = a", 3, "has no result"),
        ("FUNCTION f(x)\nEND FUNCTION\nf 1", 3, "use its result"),
        ("CALL nobody", 1, "there is no SUB NOBODY"),
        ("GOTO nowhere", 1, "there is no label NOWHERE"),
        ("RESTORE nowhere", 1, "there is no label NOWHERE"),
        ("a:\na:", 2, "two labels A"),
        ("TRY\nEND TRY", 2, "no CATCH"),
        ("EXIT FOR", 1, "EXIT FOR is outside"),
        ("EXIT SUB", 1, "outside"),
        ("PRINT = 5", 1, "a value is missing"),
        ("DATE$ = \"x\"", 1, "cannot begin with DATE$"),
        ("step = 5", 1, "cannot begin with STEP"),
        ("FOR len = 1 TO 2", 1, "LEN is a word of the language"),
        ("CONST a = 1\na = 2", 2, "is a constant"),
        ("DIM x AS INTEGER", 1, "there is no AS here"),
        ("PRINT LEFT$(\"a\")", 1, "LEFT$ is written LEFT$(text$, count)"),
        ("PRINT LEFT$(\"a\", 1, 2)", 1, "LEFT$ is written"),
        ("COPY \"a\"", 1, "COPY is written COPY from$, to$"),
        ("PRINT LEN", 1, "needs its arguments"),
        ("PRINT nope(3)", 1, "no array and no FUNCTION NOPE"),
        ("nope(3) = 1", 1, "no array and no FUNCTION NOPE"),
        ("ON ERROR GOTO x", 1, "TRY"),
        ("SENDKEYS \"a\"", 1, "cannot press keys"),
        ("KEY \"ctrl+s\"", 1, "cannot press keys"),
        ("RETURN 5", 1, "only a FUNCTION"),
        ("SELECT CASE 1\nCASE ELSE\nCASE 1\nEND SELECT", 3, "has to be the last"),
        ("IF 1 THEN FOR i = 1 TO 2\nNEXT", 1, "same line"),
        ("PRINT 1 2", 1, "missing before 2"),
        ("DIM a(1,1,1,1,1)", 1, "at most 4"),
        ("SWAP a, b$", 1, "SWAP needs two variables"),
        ("SWAP 1, 2", 1, "variable is missing"),
        ("LINE INPUT a", 1, "needs a variable for text"),
        ("a = @", 1, "the sign @"),
    ];
    for (s, line, text) in all {
        let p = check(s).expect_err(s);
        assert!(p.line == line && p.text.contains(text), "{s}\n{p}");
    }
}

#[test]
fn mistakes_while_running_tell_their_line() {
    let all = [
        ("x = 0\n\nPRINT 5 / x", 3, "divided by 0"),
        ("PRINT 5 MOD 0", 1, "divided by 0"),
        ("DIM a(3)\nPRINT a(4)", 2, "index 4 is outside of the array (0 to 3)"),
        ("DIM a(3)\nPRINT a(1, 2)", 2, "1 dimensions, not 2"),
        ("PRINT a(1)\nDIM a(1)", 1, "write DIM first"),
        ("DIM a(5 TO 1)", 1, "cannot go from 5 to 1"),
        ("PRINT SQR(-1)", 1, "no square root"),
        ("PRINT LOG(0)", 1, "above 0"),
        ("PRINT 10 ^ 400", 1, "too large"),
        ("PRINT ASC(\"\")", 1, "empty"),
        ("PRINT CHR$(-1)", 1, "no character"),
        ("PRINT LEFT$(\"a\", -1)", 1, "a count cannot be -1"),
        ("PRINT MID$(\"a\", 0)", 1, "the first character is 1"),
        ("PRINT 1E300 AND 1", 1, "too large here"),
        ("FOR i = 1 TO 2 STEP 0\nNEXT", 1, "STEP is 0"),
        ("RETURN", 1, "RETURN without GOSUB"),
        ("ERROR \"mine\"", 1, "mine"),
        ("SLEEP -1", 1, "back in time"),
        ("PRINT TAB(99999)", 1, "column"),
        ("OPEN \"x\" FOR OUTPUT AS #0", 1, "from 1 to 255"),
        ("DIM a(1, 1)\nREDIM PRESERVE a(2, 2)", 2, "one dimension"),
        ("COLOR 16", 1, "from 0 to 15"),
        ("LOCATE 0, 1", 1, "begin with 1"),
        ("PRINT FORMAT$(1, \"x\")", 1, "no form"),
    ];
    for (s, line, text) in all {
        let (l, t) = wrong(s);
        assert!(l == line && t.contains(text), "{s}\nline {l}: {t}");
    }
}

#[test]
fn limits_are_told() {
    let all = [
        ("f\nSUB f\nf\nEND SUB", "1000 calls are inside each other; does F call itself"),
        ("a: GOSUB a", "1000 calls are inside each other"),
        ("PRINT f(1)\nFUNCTION f(x)\nf = f(x)\nEND FUNCTION", "1000 calls"),
        ("a$ = \"x\"\nDO: a$ += a$: LOOP", "too long (more than 8 MB)"),
        ("PRINT LEN(STRING$(1E9, \"ab\"))", "too long"),
        ("PRINT SPACE$(9E15)", "too long"),
        ("a$ = STRING$(8E6, \"x\")\nPRINT REPLACE$(a$, \"x\", a$)", "too long"),
        ("DIM a(1000, 1000)", "too large"),
        ("DIM a(-9E15 TO 9E15)", "too large"),
        ("DIM a$(100)\nFOR i = 0 TO 100\na$(i) = STRING$(1E6, \"x\")\nNEXT", "too much memory"),
        ("s 1\nSUB s(n)\nDIM a(900000)\ns 1\nEND SUB", "too much memory"),
    ];
    for (s, text) in all {
        let (_, t) = wrong(s);
        assert!(t.contains(text), "{s}\n{t}");
    }
    // Memory comes back, and what is caught can be gone on from.
    assert_eq!(shown("FOR i = 1 TO 100\na$ = STRING$(1E6, \"x\")\nDIM b(500000)\nNEXT\nPRINT LEN(a$)"), "1000000\n");
    assert_eq!(shown("TRY\nf\nCATCH\nPRINT \"deep\"\nEND TRY\nSUB f\nf\nEND SUB"), "deep\n");
    let deep = |n: usize| format!("PRINT {}1{}", "(".repeat(n), ")".repeat(n));
    assert!(check(&deep(50)).is_ok());
    assert!(check(&deep(100_000)).unwrap_err().text.contains("too deep"));
    for sign in ["-", "NOT ", "ABS("] {
        assert!(check(&format!("PRINT {}1", sign.repeat(100_000))).unwrap_err().text.contains("too deep"));
    }
    assert!(check(&"IF 1 THEN\n".repeat(200)).unwrap_err().text.contains("more than 100 blocks"));
    assert!(check(&"IF 1 THEN ".repeat(20_000)).unwrap_err().text.contains("more than 100 blocks"));
    assert!(check(&" ".repeat(2 << 20)).is_err());
    assert_eq!(shown(&format!("PRINT 0{}", " + 1".repeat(50_000))), "50000\n");
}

#[test]
fn lines_typed_one_after_the_other() {
    let mut b = Basic::new(Vec::new());
    let mut f = Fake::new();
    let mut go = |s: &str| {
        f.shown.clear();
        let from = b.add(s).map_err(|p| (p.is_open, p.text))?;
        let ended = b.run(from, &mut f);
        Ok::<_, (bool, String)>((f.shown.clone(), ended))
    };
    assert_eq!(go("x = 5").unwrap(), (String::new(), Ended::Done));
    assert!(go("x = = 6").is_err_and(|e| !e.0));
    assert!(go("FOR i = 1 TO 2").is_err_and(|e| e.0), "more lines could close it");
    assert_eq!(go("FOR i = 1 TO 2\nPRINT x + i;\nNEXT").unwrap().0, "67");
    assert_eq!(go("SUB s(a)\nPRINT a\nEND SUB").unwrap().1, Ended::Done);
    assert_eq!(go("s x").unwrap().0, "5\n");
    // Another one with the same name takes its place, for what comes later.
    assert_eq!(go("SUB s(a, b)\nPRINT a + b\nEND SUB").unwrap().1, Ended::Done);
    assert_eq!(go("s 1, 2").unwrap().0, "3\n");
    assert!(matches!(go("PRINT 1 / 0").unwrap().1, Ended::Failed(_)));
    assert_eq!(go("PRINT x").unwrap().0, "5\n");
}

#[test]
fn every_word_has_help() {
    for (_, names) in words::groups() {
        for n in names {
            assert!(!words::help(n).is_empty(), "{n}");
        }
    }
    assert_eq!(words::help("left").len(), 1);
    assert!(words::help("nothing like this").is_empty());
}

/// The document has every word, and its examples are right.
#[test]
fn the_document_fits() {
    let text = include_str!("../../../../docs/BASIC.md");
    for (_, names) in words::groups() {
        for n in names {
            assert!(text.contains(n), "docs/BASIC.md does not have {n}");
        }
    }
    let examples: Vec<&str> = text.split("```basic\n").skip(1).filter_map(|p| p.split("```").next()).collect();
    assert!(examples.len() > 5);
    for e in examples {
        check(e).unwrap_or_else(|p| panic!("{p}\n{e}"));
    }
}
