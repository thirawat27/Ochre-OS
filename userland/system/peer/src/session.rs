//! A command or a shell for another machine. This process begins as root, because only root may
//! become another user; it reads one message, becomes the user whose password is in it, and only
//! then starts something.

use std::time::Duration;

use abi::{PollFd, err, poll, user};
use peers::wire::{Message, Why};
use rt::fs::{self, File};
use rt::{local, proc, pty};

use crate::ask::NET;
use crate::talk::{Done, Fail, Wire};

const SHELL: &str = "/sys/apps/sh";
const HOME: &str = "/home";
/// Both ends say so often that they are still there.
pub const ALIVE: Duration = Duration::from_secs(30);
/// So much may wait for a command that does not read.
const MOST: usize = 64 * 1024;

pub fn run(id: &str) -> Result<(), String> {
    if rt::user::uid() != user::ROOT {
        return Err("the service starts this".into());
    }
    let near = File::from_fd(local::connect(NET, 0).map_err(crate::why)?);
    near.write_all(format!("session {id}\n").as_bytes()).map_err(crate::why)?;
    let mut wire = Wire::local(near);
    let Ok(Message::Run { user, password, command, terminal, rows, columns }) = wire.recv(Duration::from_secs(10)) else {
        return Err("no command came".into());
    };
    // An account without a password would let everybody in, and root comes in here at no price:
    // `admin` is there for that.
    let entered = !password.is_empty() && user != "root" && rt::user::login(&user, &password).is_ok_and(|uid| uid != user::ROOT);
    drop(password);
    if !entered {
        let _ = wire.send(&Message::Refuse(Why::Login));
        return Ok(());
    }
    let started = Command::start(&user, &command, terminal, (rows, columns));
    let mut c = match started {
        Ok(c) => c,
        Err(e) => {
            let _ = wire.send(&Message::Refuse(Why::Failed));
            return Err(format!("cannot start the shell: {}", crate::why(e)));
        }
    };
    let ended = wire.send(&Message::Go).and_then(|()| c.serve(&mut wire));
    // What it started does not stay behind when nobody is there any more.
    services::kill_tree(c.pid);
    let _ = proc::kill(c.pid);
    if let Ok(code) = ended {
        let _ = wire.send(&Message::Exit(code));
    }
    Ok(())
}

struct Command {
    pid: u32,
    /// What it reads; `None` once there is nothing more.
    input: Option<File>,
    output: Option<File>,
    errors: Option<File>,
    terminal: bool,
}

impl Command {
    fn start(user: &str, command: &str, terminal: bool, size: (u16, u16)) -> Result<Command, isize> {
        let args: &[&str] = if command.is_empty() { &[] } else { &["-c", command] };
        let mut vars = vec![("USER", user), ("HOME", HOME), ("PATH", "/sys/apps:/home/apps")];
        if terminal {
            vars.extend([("TERM", "xterm-256color"), ("COLORTERM", "truecolor")]);
            let (ours, theirs) = pty::open(pty::MASTER_NONBLOCK)?;
            let (ours, theirs) = (File::from_fd(ours), File::from_fd(theirs));
            if size.0 > 0 && size.1 > 0 {
                pty::set_size(ours.fd(), size.0, size.1)?;
            }
            let pid = proc::spawn_env(SHELL, args, HOME, [theirs.fd() as i32; 3], &vars)?;
            let _ = pty::set_foreground(ours.fd(), pid);
            let input = File::from_fd(fs::dup(ours.fd())?);
            return Ok(Command { pid, input: Some(input), output: Some(ours), errors: None, terminal });
        }
        let pipe = |flags| proc::pipe(flags).map(|(r, w)| (File::from_fd(r), File::from_fd(w)));
        let (theirs, input) = pipe(abi::pipe::NONBLOCK_WRITE)?;
        let (output, out) = pipe(abi::pipe::NONBLOCK_READ)?;
        let (errors, wrong) = pipe(abi::pipe::NONBLOCK_READ)?;
        let pid = proc::spawn_env(SHELL, args, HOME, [theirs.fd() as i32, out.fd() as i32, wrong.fd() as i32], &vars)?;
        Ok(Command { pid, input: Some(input), output: Some(output), errors: Some(errors), terminal })
    }

    /// Carries everything until the command ends, and gives its exit code.
    fn serve(&mut self, wire: &mut Wire) -> Done<i32> {
        let mut waiting: Vec<u8> = Vec::new();
        let (mut last, mut code) = (false, None);
        let mut quiet = std::time::Instant::now();
        loop {
            // First what has come already: `poll` does not tell of it.
            while waiting.len() < MOST {
                match wire.recv(Duration::ZERO) {
                    Ok(Message::Data(d)) if !last => waiting.extend(d),
                    Ok(Message::Data(_)) => {}
                    Ok(Message::Size { rows, columns }) if self.terminal && rows > 0 && columns > 0 => {
                        if let Some(o) = &self.output {
                            let _ = pty::set_size(o.fd(), rows, columns);
                        }
                    }
                    Ok(Message::Size { .. }) => {}
                    Ok(Message::End) => last = true,
                    Err(Fail::Late) => break,
                    Ok(_) => return Err(Fail::Odd),
                    Err(e) => return Err(e),
                }
            }
            if let Some(i) = self.input.as_ref().filter(|_| !waiting.is_empty()) {
                match i.write(&waiting) {
                    Ok(n) => _ = waiting.drain(..n),
                    Err(e) if e == -err::EAGAIN || e == -err::EINTR => {}
                    // It reads no more, which is its own matter.
                    Err(_) => self.input = None,
                }
            }
            if self.input.is_none() {
                waiting.clear();
            }
            if last && waiting.is_empty() && !self.terminal {
                self.input = None;
            }
            let mut more = false;
            for (from, errors) in [(&mut self.output, false), (&mut self.errors, true)] {
                let mut buf = [0; 16 * 1024];
                match from.as_ref().map(|f| f.read(&mut buf)) {
                    Some(Ok(n)) if n > 0 => {
                        let d = buf[..n].to_vec();
                        wire.send(&if errors { Message::Errors(d) } else { Message::Data(d) })?;
                        (more, quiet) = (true, std::time::Instant::now());
                    }
                    Some(Err(e)) if e == -err::EAGAIN || e == -err::EINTR => {}
                    _ => *from = None,
                }
            }
            if more {
                continue;
            }
            // Everything that it wrote is out. What it left running may still hold the pipes.
            if let Some(code) = code {
                return Ok(code);
            }
            code = match proc::wait_timeout(self.pid, 0) {
                Err(e) if e == -err::ETIMEDOUT || e == -err::EINTR => None,
                c => Some(c.unwrap_or(1)),
            };
            if code.is_some() {
                continue;
            }
            if quiet.elapsed() >= ALIVE {
                wire.send(&Message::Alive)?;
                quiet = std::time::Instant::now();
            }
            let entry = |f: Option<usize>, events| PollFd { fd: f.map_or(-1, |f| f as i32), events, revents: 0 };
            let mut fds = [
                entry((waiting.len() < MOST).then(|| wire.fd()), poll::IN),
                entry(self.output.as_ref().map(File::fd), poll::IN),
                entry(self.errors.as_ref().map(File::fd), poll::IN),
                entry(self.input.as_ref().filter(|_| !waiting.is_empty()).map(File::fd), poll::OUT),
            ];
            // The end of a process is no event of a descriptor.
            let closed = self.output.is_none() && self.errors.is_none();
            let _ = fs::poll(&mut fds, Some(if closed { 50 } else { 500 }));
        }
    }
}
