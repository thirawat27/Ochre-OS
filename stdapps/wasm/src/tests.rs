use super::{Options, number, options, run, shown, wasi::State};
use std::cell::RefCell;
use std::io::Write;
use std::rc::Rc;
use wasmi::{Val, ValType};

#[derive(Clone, Default)]
struct Written(Rc<RefCell<Vec<u8>>>);

impl Write for Written {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.borrow_mut().write(b)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Runs a program and gives its exit code and output.
fn output(body: &str, input: &'static str, folder: Option<&std::path::Path>) -> (Result<i32, String>, String) {
    let out = Written::default();
    let mut state = State::with_streams(&["prog", "one", "สอง"], input.as_bytes(), out.clone());
    if let Some(f) = folder {
        state.open_folder("/data", f);
    }
    let imports = [
        ("fd_write", "i32 i32 i32 i32"),
        ("fd_read", "i32 i32 i32 i32"),
        ("args_sizes_get", "i32 i32"),
        ("args_get", "i32 i32"),
        ("path_open", "i32 i32 i32 i32 i32 i64 i64 i32 i32"),
        ("fd_close", "i32"),
        ("fd_prestat_dir_name", "i32 i32 i32"),
        ("path_unlink_file", "i32 i32 i32"),
        ("fd_readdir", "i32 i32 i32 i64 i32"),
    ];
    let imports: String = imports.iter().map(|(n, p)| format!("(import \"wasi_snapshot_preview1\" \"{n}\" (func ${n} (param {p}) (result i32)))\n")).collect();
    let code = format!(
        "(module {imports} (import \"wasi_snapshot_preview1\" \"proc_exit\" (func $exit (param i32)))
        (memory (export \"memory\") 1) {body})"
    );
    let ended = run(code.as_bytes(), state, None).map_err(|e| e.to_string());
    let text = String::from_utf8(out.0.borrow().clone()).unwrap();
    (ended, text)
}

/// Writes `len` bytes at `at` to stream `fd`.
fn write(fd: u32, at: u32, len: u32) -> String {
    format!(
        "(i32.store (i32.const 0) (i32.const {at})) (i32.store (i32.const 4) (i32.const {len}))
         (if (call $fd_write (i32.const {fd}) (i32.const 0) (i32.const 1) (i32.const 8)) (then (call $exit (i32.const 99))))"
    )
}

#[test]
fn a_program_writes_and_ends_with_its_code() {
    let body = format!("(data (i32.const 64) \"hello\\n\") (func (export \"_start\") {} (call $exit (i32.const 7)))", write(1, 64, 6));
    assert_eq!(output(&body, "", None), (Ok(7), "hello\n".into()));
}

#[test]
fn arguments_come_with_a_zero_after_each() {
    let body = format!(
        "(func (export \"_start\") (drop (call $args_sizes_get (i32.const 16) (i32.const 20)))
         (drop (call $args_get (i32.const 32) (i32.const 100)))
         (if (i32.ne (i32.load (i32.const 16)) (i32.const 3)) (then (call $exit (i32.const 1)))) {})",
        write(1, 100, 19)
    );
    assert_eq!(output(&body, "", None), (Ok(0), "prog\0one\0สอง\0".into()));
}

#[test]
fn input_is_read_and_bad_places_are_refused() {
    let body = format!(
        "(func (export \"_start\") (i32.store (i32.const 0) (i32.const 200)) (i32.store (i32.const 4) (i32.const 100))
         (drop (call $fd_read (i32.const 0) (i32.const 0) (i32.const 1) (i32.const 8)))
         (if (i32.ne (i32.load (i32.const 8)) (i32.const 3)) (then (call $exit (i32.const 1)))) {}
         (i32.store (i32.const 4) (i32.const -1))
         (call $exit (call $fd_write (i32.const 1) (i32.const 0) (i32.const 1) (i32.const 8))))",
        write(1, 200, 3)
    );
    assert_eq!(output(&body, "abc", None), (Ok(21), "abc".into()));
}

#[test]
fn files_are_made_only_in_the_folder_that_was_given() {
    let dir = std::env::temp_dir().join(format!("ochre-wasm-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("in")).unwrap();
    // Creates a file for writing, writes to it, and tries one outside.
    let body = format!(
        "(data (i32.const 64) \"new.txt\") (data (i32.const 80) \"../out.txt\") (data (i32.const 96) \"text\")
         (func $make (param $at i32) (param $len i32) (result i32)
           (call $path_open (i32.const 3) (i32.const 1) (local.get $at) (local.get $len) (i32.const 1) (i64.const 64) (i64.const 0) (i32.const 0) (i32.const 24)))
         (func (export \"_start\")
           (if (call $make (i32.const 64) (i32.const 7)) (then (call $exit (i32.const 1))))
           (if (i32.ne (i32.load (i32.const 24)) (i32.const 4)) (then (call $exit (i32.const 2)))) {}
           (drop (call $fd_close (i32.const 4)))
           (call $exit (call $make (i32.const 80) (i32.const 10))))",
        write(4, 96, 4)
    );
    let ended = output(&body, "", Some(&dir.join("in"))).0;
    let (made, outside) = (std::fs::read_to_string(dir.join("in/new.txt")), dir.join("out.txt").exists());
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!((ended, made.ok().as_deref(), outside), (Ok(76), Some("text"), false));
}

#[test]
fn a_trap_and_a_missing_start_are_told() {
    assert!(output("(func (export \"_start\") unreachable)", "", None).0.unwrap_err().contains("unreachable"));
    assert!(output("", "", None).0.is_err());
}

#[test]
fn numbers_for_one_function() {
    let sum = "(module (func (export \"add\") (param i32 f64) (result f64) (f64.add (f64.convert_i32_s (local.get 0)) (local.get 1))))";
    let call = |args: &[&str]| run(sum.as_bytes(), State::with_streams(args, std::io::empty(), std::io::sink()), Some("add")).map_err(|e| e.to_string());
    assert_eq!(call(&["f", "2", "0.5"]), Ok(0));
    assert_eq!(call(&["f", "2"]), Err("add takes 2 numbers".into()));
    assert!(call(&["f", "x", "1"]).unwrap_err().contains("'x'"));
    assert!(matches!(number("4294967295", ValType::I32), Ok(Val::I32(-1))));
    assert_eq!(shown(&Val::F64(2.5.into())), "2.5");
}

#[test]
fn options_end_at_the_file() {
    let read = |a: &[&str]| options(a.iter().map(|a| (*a).to_owned()));
    let o = read(&["-d", "/home", "-e", "A=1", "x.wasm", "-d", "y"]).unwrap();
    let all = |a: &[&str]| a.iter().map(|a| (*a).to_owned()).collect::<Vec<_>>();
    assert_eq!(o, Options { folders: all(&["/home"]), env: all(&["A=1"]), function: None, program: all(&["x.wasm", "-d", "y"]) });
    assert!(read(&[]).is_err() && read(&["-d"]).is_err() && read(&["-q", "x"]).is_err());
}
