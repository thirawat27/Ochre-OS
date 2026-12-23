//! Environment variables and child processes, with their refusals.
use std::env;
use std::io::{ErrorKind, Read, Write};
use std::process::{Command, Stdio};

pub fn run(check: &mut dyn FnMut(&str, bool)) {
    // Defaults like the C library's, and changes within the process.
    check("env HOME and PATH", env::var("HOME").as_deref() == Ok("/home") && env::var("PATH").is_ok_and(|p| p.contains("/sys/apps")));
    unsafe { env::set_var("OCHRE_TEST", "สวัสดี") };
    check("env set and get", env::var("OCHRE_TEST").as_deref() == Ok("สวัสดี"));
    check("env listed", env::vars().any(|(k, _)| k == "OCHRE_TEST"));
    unsafe { env::remove_var("OCHRE_TEST") };
    check("env removed", env::var("OCHRE_TEST").is_err());
    check("env missing is NotPresent", matches!(env::var("NO_SUCH_VAR"), Err(env::VarError::NotPresent)));

    // A child's output, exit code and arguments.
    let out = Command::new("hello").arg("--echo").arg("a b").output();
    check("Command output", out.as_ref().is_ok_and(|o| o.status.success() && String::from_utf8_lossy(&o.stdout) == "echo: [\"a b\"]\n"));
    let st = Command::new("hello").arg("--exit").arg("3").status();
    check("exit code of a child", st.as_ref().ok().and_then(|s| s.code()) == Some(3));
    check("failed status is not ok", st.is_ok_and(|s| !s.success()));
    // stdin through a pipe, stderr kept apart.
    let mut child = Command::new("hello").arg("--cat").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
    let piped = match child.as_mut() {
        Ok(c) => {
            if let Some(mut i) = c.stdin.take() {
                let _ = i.write_all(b"through a pipe\n");
            } // dropped: the child sees the end of its input
            let mut s = String::new();
            let _ = c.stdout.take().map(|mut o| o.read_to_string(&mut s));
            let mut e = String::new();
            let _ = c.stderr.take().map(|mut o| o.read_to_string(&mut e));
            c.wait().is_ok_and(|s| s.success()) && s == "through a pipe\n" && e == "cat: done\n"
        }
        Err(_) => false,
    };
    check("stdin, stdout and stderr pipes", piped);
    // Working directory of the child.
    let o = Command::new("hello").arg("--pwd").current_dir("/tmp").output();
    check("child working directory", o.is_ok_and(|o| String::from_utf8_lossy(&o.stdout).trim() == "/tmp"));
    // Environment of the child: what this program has, and what the command changes.
    unsafe { env::set_var("OCHRE_TEST", "สวัสดี") };
    let sees = |c: &mut Command, text: &str| c.output().is_ok_and(|o| String::from_utf8_lossy(&o.stdout) == text);
    let ask = || {
        let mut c = Command::new("hello");
        c.args(["--env", "HOME", "OCHRE_TEST"]);
        c
    };
    // The child prints them with {:?}, which writes Thai marks as codes.
    let inherited = format!("HOME: {:?}\nOCHRE_TEST: {:?}\n", Some("/home"), Some("สวัสดี"));
    check("child inherits the environment", sees(&mut ask(), &inherited));
    check("child environment changed", sees(ask().env_remove("HOME").env("OCHRE_TEST", "a=b "), "HOME: None\nOCHRE_TEST: Some(\"a=b \")\n"));
    check("child environment cleared", sees(ask().env_clear(), "HOME: None\nOCHRE_TEST: None\n"));
    unsafe { env::remove_var("OCHRE_TEST") };
    let out = Command::new("hello").args(["--echo", "", "a", ""]).output();
    check("empty arguments", out.is_ok_and(|o| String::from_utf8_lossy(&o.stdout) == "echo: [\"\", \"a\", \"\"]\n"));
    // try_wait and kill.
    let mut c = Command::new("hello").arg("--sleep").spawn().unwrap();
    let running = c.try_wait().is_ok_and(|s| s.is_none());
    let killed = c.kill().is_ok() && c.wait().is_ok_and(|s| !s.success());
    check("try_wait and kill", running && killed);
    check("process id", std::process::id() > 0);

    // Refusals.
    let e = Command::new("no-such-program").status().err().map(|e| e.kind());
    check("missing program is NotFound", e == Some(ErrorKind::NotFound));
    for (name, value) in [("", "1"), ("A=B", "1"), ("A\0", "1"), ("A", "1\0")] {
        let e = ask().env(name, value).status().err().map(|e| e.kind());
        check("impossible variable refused", e == Some(ErrorKind::InvalidInput));
    }
    check("too large environment refused", ask().env("A", "x".repeat(40_000)).status().is_err());
    let e = Command::new("hello").current_dir("/nowhere").status();
    check("missing working directory refused", e.is_err() || e.is_ok_and(|s| !s.success()));
}
