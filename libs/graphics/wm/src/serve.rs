//! What programs ask of the window server.
//!
//! The kernel hands a system call over with what its pointers point to in place of the pointers,
//! and writes the answer to the program. It checks what only it can know: permissions, and whether
//! one process may end another.

use abi::sys;

use super::*;

/// A system call about windows.
pub struct Request<'a> {
    /// Its number ([`abi::sys`]).
    pub num: usize,
    /// The process that asks, and the name of its program.
    pub pid: u32,
    pub app: &'a str,
    /// The arguments. A rectangle takes the place of its pointer and of the arguments after it, and
    /// what follows it comes last: `WIN_GLASS` has the radius in `a[5]`, `SCREEN_PART` and
    /// `WIN_PRESENT` have nothing else. `WIN_CREATE` has x, y, width, height and flags.
    pub a: [usize; 6],
    /// What a pointer to a text or to a list points to.
    pub data: &'a [u8],
}

impl Request<'_> {
    fn window(&self) -> u32 {
        self.a[0] as u32
    }

    fn rect_at(&self, i: usize) -> Rect {
        let [x, y, w, h] = [0, 1, 2, 3].map(|k| self.a[i + k] as i32);
        Rect::new(x, y, w, h)
    }
}

/// What a program gets.
pub enum Answer {
    Value(isize),
    Bytes(Vec<u8>),
    Picture(Vec<Px>),
    /// A window as it looks, with its size. [`shrink`] makes it as small as the program wants, while
    /// the window server goes on.
    Snapshot(Vec<Px>, i32, i32),
    Windows(Vec<abi::WinInfo>),
    Screens(Vec<abi::ScreenPlace>),
    Screen(abi::ScreenInfo),
    Stats(abi::WmStats),
}

const DONE: Result<Answer, isize> = Ok(Answer::Value(0));

impl<H: Host> Wm<H> {
    /// Does what a program asks for, or returns an error number.
    pub fn serve(&mut self, r: &Request) -> Result<Answer, isize> {
        let id = r.window();
        match r.num {
            sys::WM_STATS => return Ok(Answer::Stats(self.stats)),
            sys::SCREEN_INFO => {
                return Ok(Answer::Screen(abi::ScreenInfo {
                    width: self.w as u32,
                    height: self.h as u32,
                    cursor_x: self.cx,
                    cursor_y: self.cy,
                    flags: self.hw_cursor as u32 | (self.host.is_fixed() as u32) << 1,
                    refresh: 60,
                }));
            }
            sys::WIN_INFO => return Ok(Answer::Windows(self.windows.iter().map(|w| self.info(w)).collect())),
            sys::SCREENS => {
                let place = |(i, s): (usize, &Screen)| abi::ScreenPlace { output: s.output, main: (i == 0) as u32, rect: s.rect, room: self.room_of(i) };
                return Ok(Answer::Screens(self.screens.iter().enumerate().map(place).collect()));
            }
            sys::SCREEN_CAPTURE => {
                let n = (self.w * self.h) as usize;
                return if r.a[1] < n { Err(-err::EINVAL) } else { Ok(Answer::Picture(self.screens[0].back.clone())) };
            }
            sys::SCREEN_PART => return self.picture_of(r.rect_at(0), r.a[4]),
            sys::WIN_SNAPSHOT => {
                self.check_desktop(r.pid)?;
                let (px, w, h) = self.snapshot(id).ok_or(-err::EBADF)?;
                return Ok(Answer::Snapshot(px, w, h));
            }
            sys::DRAG_TAKE => return self.take_dropped(id, r.pid, r.a[2]),
            sys::UNLOCK => {
                self.check_desktop(r.pid)?;
                let lock = self.lock.as_mut().ok_or(-err::EINVAL)?;
                if !lock.begin() {
                    return Err(-err::EAGAIN);
                }
                self.host.check_password(lock.uid, r.data.to_vec());
                return DONE;
            }
            _ => {}
        }
        let done = match r.num {
            sys::LOCK_SCREEN => {
                self.lock_screen();
                DONE
            }
            sys::DRAG_START => {
                let data = core::str::from_utf8(r.data).map_err(|_| -err::EINVAL)?;
                let kind = u32::try_from(r.a[1]).map_err(|_| -err::EINVAL)?;
                self.carry(r.pid, id, kind, String::from(data)).map(|()| Answer::Value(0))
            }
            sys::WIN_CREATE => {
                let a = &r.a;
                let place = Rect::new(a[0] as i32, a[1] as i32, 0, 0);
                let id = self.create(r.pid, r.app, &String::from_utf8_lossy(r.data), place, (a[2] as u32, a[3] as u32), a[4] as u32)?;
                Ok(Answer::Value(id as isize))
            }
            sys::WIN_PRESENT => self.drawn(id, r.pid, r.rect_at(1)).map(|()| Answer::Value(0)),
            sys::WIN_DESTROY => {
                self.get_owned(id, r.pid)?;
                self.destroy(id);
                DONE
            }
            sys::WIN_SET_TITLE => {
                self.get_owned_mut(id, r.pid)?.title = String::from_utf8_lossy(r.data).into_owned();
                self.news = true;
                DONE
            }
            sys::WIN_MOVE => {
                self.get_owned(id, r.pid)?;
                self.move_window(id, r.a[1] as i32, r.a[2] as i32);
                DONE
            }
            sys::WIN_RESIZE => {
                self.get_owned(id, r.pid)?;
                self.resize_client(id, r.a[1] as i32, r.a[2] as i32).map(|()| Answer::Value(0))
            }
            sys::WIN_GLASS => {
                let w = self.get_owned_mut(id, r.pid)?;
                let old = w.paint_rect();
                w.glass = Some((r.rect_at(1), (r.a[5] as i32).clamp(0, MAX_RADIUS as i32)));
                let new = w.paint_rect();
                self.add_damage(old);
                self.add_damage(new);
                DONE
            }
            sys::WIN_HEADER => {
                let numbers = r.data.as_chunks::<4>().0;
                self.get_owned_mut(id, r.pid)?.header = numbers.as_chunks::<2>().0.iter().take(MAX_HEADER).map(|h| h.map(i32::from_ne_bytes)).collect();
                DONE
            }
            sys::WIN_ICON => {
                self.check_desktop(r.pid)?;
                self.get_mut(id).ok_or(-err::EBADF)?.icon = Some(r.rect_at(1));
                DONE
            }
            sys::WIN_SET_CURSOR => {
                let shape = r.a[1] as u32;
                if shape >= abi::cursor::COUNT {
                    return Err(-err::EINVAL);
                }
                self.get_owned_mut(id, r.pid)?.cursor = shape;
                self.update_shape();
                DONE
            }
            sys::DRAG_ANSWER => {
                self.get_owned(id, r.pid)?;
                self.carry_answer(id, u32::try_from(r.a[1]).map_err(|_| -err::EINVAL)?).map(|()| Answer::Value(0))
            }
            sys::WM_CONFIG => self.command(r.a[0], r.a[1] as u32, r.pid, r.a[2] != 0).map(|()| Answer::Value(0)),
            _ => Err(-err::ENOSYS),
        };
        self.host.wake();
        done
    }

    fn info(&self, w: &Window<H::Buffer>) -> abi::WinInfo {
        let mut i = abi::WinInfo { id: w.id, pid: w.pid, rect: w.rect, flags: w.flags, minimized: w.minimized as u32, ..Default::default() };
        (i.focused, i.maximized) = ((self.focus == Some(w.id)) as u32, w.maximized.is_some() as u32);
        let (t, a) = (w.title.as_bytes(), w.app.as_bytes());
        let (n, m) = (t.len().min(63), a.len().min(31));
        i.title[..n].copy_from_slice(&t[..n]);
        i.app[..m].copy_from_slice(&a[..m]);
        i
    }

    /// The program has drawn a part of its window.
    fn drawn(&mut self, id: u32, pid: u32, r: Rect) -> Result<(), isize> {
        if !self.get_owned(id, pid)?.presented {
            self.first_present(id);
        }
        let w = self.get(id).ok_or(-err::EBADF)?;
        if !w.minimized {
            // The buffer holds the whole window, title bar included.
            let c = w.rect;
            let d = Rect::new(c.x.saturating_add(r.x.max(0)), c.y.saturating_add(r.y.max(0)), r.w, r.h).intersect(&c);
            self.add_damage(d);
        }
        Ok(())
    }

    /// A picture of a part of the desktop, for somebody with room for `room` pixels.
    fn picture_of(&self, r: Rect, room: usize) -> Result<Answer, isize> {
        if r.is_empty() || screens::around(&self.places).intersect(&r) != r || room < (r.w * r.h) as usize {
            return Err(-err::EINVAL);
        }
        let mut out = alloc::vec![0 as Px; (r.w * r.h) as usize];
        for s in &self.screens {
            let c = s.rect.intersect(&r);
            for y in c.y..c.bottom() {
                let from = ((y - s.rect.y) * s.rect.w + c.x - s.rect.x) as usize;
                let to = ((y - r.y) * r.w + c.x - r.x) as usize;
                out[to..to + c.w as usize].copy_from_slice(&s.back[from..from + c.w as usize]);
            }
        }
        Ok(Answer::Picture(out))
    }

    /// `WM_CONFIG`: what a program may do to its own windows, the desktop to all, and everybody to
    /// those in the lists. `may_end` tells whether the caller may end the owner of the window: the
    /// system says so in `a[2]`.
    fn command(&mut self, what: usize, id: u32, pid: u32, may_end: bool) -> Result<(), isize> {
        use abi::wm as op;
        let for_all = match what {
            op::RELOAD_WALLPAPER => true,
            // Not those that no list shows: hiding the lock's window would leave nothing to unlock with.
            op::ACTIVATE | op::MINIMIZE => self.get(id).is_some_and(|w| w.is_listed()),
            // Who may end a program may ask its window to close, too.
            op::CLOSE => may_end && self.get(id).is_some_and(|w| w.is_listed()),
            _ => false,
        };
        if !for_all && self.get_owned(id, pid).is_err() {
            self.check_desktop(pid)?;
        }
        match what {
            op::ACTIVATE => self.activate(id),
            op::MINIMIZE => self.minimize(id),
            op::RELOAD_WALLPAPER => {
                self.wallpaper_kind = [-1; 4];
                self.apply_settings();
                self.damage_all();
            }
            op::TOGGLE_MAXIMIZED => self.toggle_maximize(id),
            op::CLOSE => self.send(id, Event { kind: ev::CLOSE, ..Default::default() }),
            op::TOGGLE_ON_TOP => {
                if let Some(w) = self.get_mut(id) {
                    w.flags ^= win::TOPMOST;
                }
                self.raise(id);
                self.set_focus(Some(id));
            }
            op::LOWER => self.lower(id),
            op::SHOW_DESKTOP => self.show_desktop(),
            op::DRAG => self.drag_by_program(id),
            op::PASTE => {
                self.check_desktop(pid)?;
                let v = Event { kind: ev::KEY_DOWN, code: key::letter(b'v'), mods: mods::CTRL, ..Default::default() };
                self.send(id, v);
                self.send(id, Event { kind: ev::KEY_UP, mods: 0, ..v });
            }
            _ => return Err(-err::EINVAL),
        }
        Ok(())
    }
}
