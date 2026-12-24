//! Compiles programs and runs them, on the computer of the developer: this file is a test and the
//! program `basic` at once, because `basic` starts itself again to compile.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio, exit};

/// Has the folder that stands for the root of the system. Only for the children.
const ROOT: &str = "OCHRE_ROOT";

fn source(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..").join(path)
}

fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for e in fs::read_dir(from).unwrap().flatten() {
        if e.path().is_dir() { copy(&e.path(), &to.join(e.file_name())) } else { _ = fs::copy(e.path(), to.join(e.file_name())).unwrap() }
    }
}

struct System(PathBuf);

/// What a program did.
#[derive(Debug, PartialEq)]
struct Did(i32, String, String);

impl System {
    /// As `ochre` puts it into the image.
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("ochre-basic-{}", std::process::id()));
        _ = fs::remove_dir_all(&root);
        for f in ["tmp", "home/scripts", "sys/basic"] {
            fs::create_dir_all(root.join(f)).unwrap();
        }
        let qbnex = source("userland/vendor/qbnex");
        copy(&qbnex.join("compiler/stdlib"), &root.join("sys/basic/stdlib"));
        copy(&source("userland/shell/basic/stdlib"), &root.join("sys/basic/stdlib"));
        copy(&qbnex.join("compiler/support"), &root.join("sys/basic/support"));
        copy(&source("assets/basic"), &root.join("sys/basic"));
        let compiler = fs::read(qbnex.join("bootstrap/qbnex.qir")).unwrap();
        fs::write(root.join("sys/basic/qbnex.qir.gz"), archive::gzip(&compiler)).unwrap();
        Self(root)
    }

    fn file(&self, name: &str, text: &str) -> String {
        let path = self.0.join("home").join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        path.to_string_lossy().replace('\\', "/")
    }

    fn basic(&self, args: &[&str], typed: &str) -> Did {
        let mut c = Command::new(std::env::current_exe().unwrap());
        c.args(args).env(ROOT, &self.0).env("QBNEX_HEADLESS", "1").current_dir(self.0.join("home"));
        let mut c = c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        // One that does not read is not wrong.
        _ = c.stdin.take().unwrap().write_all(typed.as_bytes());
        let out = c.wait_with_output().unwrap();
        let text = |b: Vec<u8>| String::from_utf8(b).unwrap().replace("\r\n", "\n");
        Did(out.status.code().unwrap_or(-1), text(out.stdout), text(out.stderr))
    }

    /// Runs a program from a file `t.bas`.
    fn run(&self, text: &str) -> Did {
        self.basic(&[&self.file("t.bas", text)], "")
    }
}

fn did(code: i32, out: &str, err: &str) -> Did {
    Did(code, out.into(), err.into())
}

fn main() {
    if std::env::var_os(ROOT).is_some() {
        return basic::main();
    }
    let s = System::new();
    type Test = (&'static str, fn(&System));
    let tests: &[Test] = &[
        ("arguments_input_and_results", arguments_input_and_results),
        ("mistakes_tell_their_line", mistakes_tell_their_line),
        ("scripts_of_the_earlier_language_get_a_hint", scripts_of_the_earlier_language_get_a_hint),
        ("programs_are_kept_until_they_change", programs_are_kept_until_they_change),
        ("the_library_is_there", the_library_is_there),
        ("the_system_module_works", the_system_module_works),
        ("a_window_is_described", a_window_is_described),
        ("screens_draw", screens_draw),
        ("the_documentation_compiles", the_documentation_compiles),
        ("the_examples_work", the_examples_work),
    ];
    let filter = std::env::args().skip(1).find(|a| !a.starts_with('-'));
    let mut failed = 0;
    let mut passed = 0;
    for (name, test) in tests.iter().filter(|t| filter.as_ref().is_none_or(|f| t.0.contains(f.as_str()))) {
        let is_good = std::panic::catch_unwind(|| test(&s)).is_ok();
        println!("test {name} ... {}", if is_good { "ok" } else { "FAILED" });
        if is_good { passed += 1 } else { failed += 1 }
    }
    fs::remove_dir_all(&s.0).unwrap();
    println!("\ntest result: {}. {passed} passed; {failed} failed", if failed == 0 { "ok" } else { "FAILED" });
    exit(i32::from(failed > 0));
}

// A panic has to come back to `main`, which the profile of the system does not allow in a release.
impl std::panic::RefUnwindSafe for System {}

fn arguments_input_and_results(s: &System) {
    let f = s.file("a b.bas", "PRINT COMMAND$(1); \"|\"; COMMAND$(2); _COMMANDCOUNT\nINPUT a$, b\nPRINT a$; b * 2\nSYSTEM 7");
    assert_eq!(s.basic(&[&f, "x", "y z"], "ก ข, 4\n"), did(7, "x|y z 2 \n? ก ข 8 \n", ""));
    assert_eq!(s.basic(&[], "PRINT 6 * 7"), did(0, " 42 \n", ""));
    assert_eq!(s.basic(&["-"], "PRINT 6 * 7"), did(0, " 42 \n", ""));
    assert_eq!(s.run("#!/sys/apps/basic\nPRINT 1"), did(0, " 1 \n", ""));
    // A name without its ending.
    s.file("scripts/hello.bas", "PRINT 1");
    s.file("here.bas", "PRINT 1");
    assert_eq!(s.basic(&["here"], ""), did(127, "", "basic: here: not found. Did you mean here.bas?\n"));
    assert_eq!(s.basic(&["nothing.bas"], ""), did(127, "", "basic: nothing.bas: it is not there\n"));
}

fn mistakes_tell_their_line(s: &System) {
    assert_eq!(s.run("PRINT 1\nOPEN \"none.txt\" FOR INPUT AS #1"), did(1, " 1 \n", "t.bas, line 2: File not found (error 53)\n"));
    assert_eq!(s.run("a = 5\ncheck\nSUB check\nPRINT \"in\"\nERROR 5\nEND SUB"), did(1, "in\n", "t.bas, line 5: Illegal function call (error 5)\n"));
    let f = s.file("t.bas", "PRINT 1\nPRIMT 1");
    let said = "t.bas, line 2: Unknown statement 'PRIMT'. Did you mean 'PRINT'?\n";
    assert_eq!(s.basic(&[&f], ""), did(2, "", said));
    assert_eq!(s.basic(&["--check", &f], ""), did(2, "", said));
    assert_eq!(s.basic(&[], "\nPRIMT 1"), did(2, "", "basic, line 2: Unknown statement 'PRIMT'. Did you mean 'PRINT'?\n"));
    let f = s.file("t.bas", "PRINT 1");
    assert_eq!(s.basic(&["--check", &f], ""), did(0, &format!("{f}: no mistakes found\n"), ""));
    // In a file that belongs to it, and in the library.
    s.file("part.bi", "SUB part\nx = 1\nERROR 7\nEND SUB");
    assert_eq!(s.run("part\n'$INCLUDE:'part.bi'"), did(1, "", "part.bi, line 3: Out of memory (error 7)\n"));
    assert_eq!(s.run("'$IMPORT:'ochre.system'\nPRINT 1\nPRINT System_ReadFile$(\"none\")"), did(1, " 1 \n", "t.bas, line 3: File not found (error 53)\n"));
}

fn scripts_of_the_earlier_language_get_a_hint(s: &System) {
    let hint = |text: &str| {
        let Did(code, _, err) = s.run(text);
        assert_eq!(code, 2, "{err}");
        err
    };
    assert_eq!(hint("s = 1\ns += 1"), "t.bas, line 2: x += 1 is from the earlier BASIC of Ochre; write x = x + 1\n");
    assert_eq!(hint("IF ARGC = 0 THEN END 2"), "t.bas, line 1: ARGC is from the earlier BASIC of Ochre; write _COMMANDCOUNT\n");
    assert!(hint("PRINT READFILE$(\"a\")").contains("write System_ReadFile$"));
}

fn programs_are_kept_until_they_change(s: &System) {
    let kept = || fs::read_dir(s.0.join("home/.cache/basic")).map_or(0, |d| d.count());
    let f = s.file("kept.bas", "'$INCLUDE:'number.bi'\nPRINT n");
    s.file("number.bi", "n = 1");
    let before = kept();
    assert_eq!(s.basic(&[&f], ""), did(0, " 1 \n", ""));
    assert_eq!(kept(), before + 1);
    assert_eq!(s.basic(&[&f], ""), did(0, " 1 \n", ""));
    assert_eq!(kept(), before + 1);
    s.file("number.bi", "n = 2");
    assert_eq!(s.basic(&[&f], ""), did(0, " 2 \n", ""));
    // The same program is always the same bytes: permissions depend on them.
    let f = s.file("same.bas", "'$IMPORT:'ochre.system'\nPRINT System_HasFile&(\"none\")");
    let folder = s.0.join("home/.cache/basic");
    let compiled = || {
        fs::remove_dir_all(&folder).unwrap();
        assert_eq!(s.basic(&[&f], ""), did(0, " 0 \n", ""));
        fs::read(fs::read_dir(&folder).unwrap().next().unwrap().unwrap().path()).unwrap()
    };
    assert_eq!(compiled(), compiled());
    // A damaged one is made again.
    let f = s.file("kept.bas", "'$INCLUDE:'number.bi'\nPRINT n");
    assert_eq!(s.basic(&[&f], ""), did(0, " 2 \n", ""));
    for e in fs::read_dir(&folder).unwrap().flatten() {
        let bytes = fs::read(e.path()).unwrap();
        fs::write(e.path(), &bytes[..bytes.len() / 2]).unwrap();
    }
    assert_eq!(s.basic(&[&f], ""), did(0, " 2 \n", ""));
    // Nothing of the compiler stays.
    assert_eq!(fs::read_dir(s.0.join("tmp")).unwrap().count(), 0);
}

fn the_library_is_there(s: &System) {
    let text = "'$IMPORT:'collections'
'$IMPORT:'json'
'$IMPORT:'regex'
'$IMPORT:'utf8'
'$IMPORT:'strings'
'$IMPORT:'hash'
'$IMPORT:'path'
'$IMPORT:'datetime'
DIM l AS List
l.Add \"b\": l.Add \"ก\": l.Add \"a\"
l.Sort
PRINT l.Join(\",\")
PRINT Utf8_Len(\"สวัสดี\"); LEN(\"สวัสดี\")
PRINT Str_Replace$(\"a-b\", \"-\", \"+\")
PRINT Hash_Md5$(\"a\")
PRINT Path_Base$(\"/home/x.txt\")
TRY
    ERROR 53
CATCH e
    PRINT e; _ERRORMESSAGE$
END TRY
";
    assert_eq!(s.run(text), did(0, "a,b,ก\n 6  18 \na+b\n0cc175b9c0f1b6a831c399e269772661\nx.txt\n 53 File not found\n", ""));
}

fn the_system_module_works(s: &System) {
    let text = "'$IMPORT:'ochre.system'
System_WriteFile \"w.txt\", \"one\"
System_AppendFile \"w.txt\", CHR$(10) + \"สอง\"
PRINT System_ReadFile$(\"w.txt\")
PRINT System_List$(\".\", \"txt\")
PRINT System_HasFile&(\"w.txt\"); System_HasFile&(\"none\"); LEN(System_File$(\"w.txt\"))
PRINT System_Run&(\"no-such-program\"); System_Status&
folder$ = System_DataFolder$
PRINT RIGHT$(folder$, 2); _DIREXISTS(folder$)
TRY
    PRINT System_ReadFile$(\"none\")
CATCH e
    PRINT e
END TRY
";
    assert_eq!(s.run(text), did(0, "one\nสอง\nw.txt\n-1  0  13 \n 127  127 \nt/-1 \n 53 \n", ""));
}

/// Everything but the window itself, which needs a desktop.
fn a_window_is_described(s: &System) {
    let text = "'$IMPORT:'ochre.window'
Window_Open \"T\", 300
a = Window_TextField&(\"Name\", \"Ann\")
n = Window_Number&(\"N\", 9, 1, 5)
c = Window_Choice&(\"C\", \"x\" + CHR$(10) + \"y\", 2)
b = Window_CheckBox&(\"B\", -1)
Window_BeginRow
    l = Window_Label&(\"text\")
Window_End
Window_SetStyle l, 20, -1, _RGB32(255, 0, 0)
Window_SetText a, \"สมชาย\"
Window_AddItem c, \"z\"
Window_Place l, 1, 2, 3, 4
PRINT Window_Text$(a); Window_Value#(n); Window_Text$(c); Window_Value#(c); Window_Value#(b)
PRINT Window_Items$(c); Window_CurrentPage&; WINDOW_CLOSED
Window_Remove l
PRINT Window_Text$(l)
";
    assert_eq!(s.run(text), did(1, "สมชาย 5 y 2 -1 \nx\ny\nz 1 -1 \n", "t.bas, line 17: Illegal function call (error 5)\n"));
}

fn screens_draw(s: &System) {
    let text = "SCREEN _NEWIMAGE(320, 200, 32)
$CONSOLE
LINE (0, 0)-(99, 99), _RGB32(255, 0, 0), BF
c~& = POINT(50, 50)
_DISPLAY
_DEST _CONSOLE
PRINT _RED32(c~&); _GREEN32(c~&); _WIDTH(0); _HEIGHT(0)
SYSTEM 3
";
    let Did(code, out, err) = s.run(text);
    assert_eq!((code, out.as_str()), (3, " 255  0  320  200 \n"), "{err}");
}

fn the_documentation_compiles(s: &System) {
    let mut n = 0;
    for file in ["docs/BASIC.md", "userland/apps/manual/src/en.md", "userland/apps/manual/src/th.md"] {
        let text = fs::read_to_string(source(file)).unwrap().replace("\r\n", "\n");
        for part in text.split("```basic\n").skip(1) {
            let program = part.split("\n```").next().unwrap();
            let f = s.file("doc.bas", program);
            let r = s.basic(&["--check", &f], "");
            assert_eq!(r.0, 0, "{file}: {}\n{program}", r.2);
            n += 1;
        }
    }
    assert!(n >= 7);
}

fn the_examples_work(s: &System) {
    let example = |name: &str| s.0.join("sys/basic").join(name).to_string_lossy().replace('\\', "/");
    let text = s.file("words.txt", "One two, one!\nสวัสดี (two) one\n");
    let Did(code, out, err) = s.basic(&[&example("words.bas"), &text, "2"], "");
    assert_eq!((code, out.as_str(), err.as_str()), (0, " 3     one\n 2     two\n 3 different words\n", ""));
    // One of these is right.
    let all: String = (1..=100).map(|n| format!("{n}\n")).collect();
    let Did(code, out, err) = s.basic(&[&example("guess.bas")], &all);
    assert!(code == 0 && out.starts_with("I think of a number from 1 to 100. 0 gives up.\nYour guess? "), "{code} {out} {err}");
    assert!(out.contains("Yes! You needed"), "{out}");
    let Did(code, out, _) = s.basic(&[&example("guess.bas")], "101\n0\n");
    assert!(code == 0 && out.contains("It is smaller.\nYour guess? It was"), "{out}");
    for f in ["c.png", "a.png", "b.txt"] {
        s.file(&format!("pictures/{f}"), f);
    }
    let folder = s.0.join("home/pictures").to_string_lossy().replace('\\', "/");
    let args = [example("number.bas"), folder.clone(), "png".into(), "photo".into(), "yes".into()];
    let shown = s.basic(&args[..4].iter().map(String::as_str).collect::<Vec<_>>(), "");
    assert_eq!(shown, did(0, "a.png -> photo-001.png\nc.png -> photo-002.png\n 2 of 2 files\nNothing is renamed yet: add yes at the end.\n", ""));
    assert_eq!(s.basic(&args.each_ref().map(String::as_str), "").0, 0);
    assert_eq!(fs::read_to_string(format!("{folder}/photo-002.png")).unwrap(), "c.png");
    assert_eq!(s.basic(&[&example("backup.bas")], "").0, 2);
}
