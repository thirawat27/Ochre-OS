use super::*;

impl<H: Host> Wm<H> {
    /// The only kind of window that gets keys and the mouse now: the lock screen, or a question of
    /// the system.
    pub(crate) fn only(&self) -> Option<u32> {
        if self.lock.is_some() {
            return Some(win::LOCK);
        }
        (self.windows.iter().any(|w| w.flags & win::ASK != 0) && self.host.is_asking()).then_some(win::ASK)
    }

    pub(crate) fn is_reached(&self, w: &Window<H::Buffer>) -> bool {
        self.only().is_none_or(|kind| w.flags & kind != 0)
    }

    /// The process whose window gets what a program types ([`Wm::press_key`]). `EBUSY` while the lock
    /// screen or a question of the system is there, which only the user answers.
    pub fn typed_into(&self) -> Result<u32, isize> {
        if self.only().is_some() {
            return Err(-err::EBUSY);
        }
        self.focus.and_then(|f| self.get(f)).map(|w| w.pid).ok_or(-err::ENOENT)
    }

    /// Presses a key and lets it go for a program, in the window with the focus. No shortcut of the
    /// system begins with it.
    pub fn press_key(&self, code: u32, ch: u32, mods: u16) {
        for kind in [ev::KEY_DOWN, ev::KEY_UP] {
            self.focus.inspect(|f| self.send(*f, Event { kind, code, ch, mods, ..Default::default() }));
        }
    }

    pub(crate) fn window_at(&self, x: i32, y: i32) -> Option<u32> {
        self.windows.iter().rev().find(|w| w.takes(x, y) && self.is_reached(w)).map(|w| w.id)
    }

    pub(crate) fn handle_input(&mut self, e: InputEvent) {
        self.last_input = self.host.now();
        match e {
            InputEvent::MouseRel { dx, dy, wheel } => {
                let s = self.mouse_speed;
                let f = |d: i32| if d.abs() > 6 { d * (s + 3) / 6 } else { d * (s + 5) / 10 };
                let (x, y) = screens::slide(&self.places, (self.cx, self.cy), (self.cx + f(dx), self.cy + f(dy)));
                self.move_cursor(x, y);
                if wheel != 0 {
                    self.wheel(wheel);
                }
            }
            InputEvent::MouseAbs { x, y, wheel } => {
                // All of the desktop is on a tablet.
                let all = screens::around(&self.places);
                let nx = all.x + (x as i64 * (all.w - 1) as i64 / 32767) as i32;
                let ny = all.y + (y as i64 * (all.h - 1) as i64 / 32767) as i32;
                let (nx, ny) = screens::nearest(&self.places, nx, ny);
                self.move_cursor(nx, ny);
                if wheel != 0 {
                    self.wheel(wheel);
                }
            }
            InputEvent::Buttons { buttons } => {
                let buttons = if self.host.setting(abi::config::LEFT_HANDED) == 1 {
                    let has = |bit: u32| buttons & bit != 0;
                    let swapped = if has(abi::button::LEFT) { abi::button::RIGHT } else { 0 } | if has(abi::button::RIGHT) { abi::button::LEFT } else { 0 };
                    buttons & !(abi::button::LEFT | abi::button::RIGHT) | swapped
                } else {
                    buttons
                };
                let changed = buttons ^ self.buttons;
                self.buttons = buttons;
                for bit in [abi::button::LEFT, abi::button::RIGHT, abi::button::MIDDLE] {
                    if changed & bit != 0 {
                        if buttons & bit != 0 { self.mouse_down(bit) } else { self.mouse_up(bit) }
                    }
                }
            }
            InputEvent::Key { code, pressed, mods: m, ch } => self.key(code, pressed, m, ch),
            InputEvent::HWheel { d } => self.wheel_event(ev::HWHEEL, d),
        }
        self.update_shape();
    }

    pub(crate) fn cursor_rect(&self) -> Rect {
        let (hot, times) = (self.pointers.hot(self.shape), self.pointer_scale());
        Rect::new(self.cx - hot.0 * times - 1, self.cy - hot.1 * times - 1, 32 * times + 2, 32 * times + 2)
    }

    /// The pointer shape for where the pointer is: the grabbed edge while
    /// resizing, the arrow while moving a window, else the shape the window
    /// under the pointer asked for over its client area.
    pub(crate) fn pointer_shape(&self) -> u32 {
        if let Some(d) = self.drag {
            return match d.kind {
                DragKind::Resize(e) => e.shape(),
                DragKind::Move => abi::cursor::ARROW,
            };
        }
        let (x, y) = (self.cx, self.cy);
        if let Some(shape) = self.carried_shape() {
            return shape;
        }
        if self.capture.is_none()
            && self.only().is_none()
            && let Some((_, e)) = self.band_at(x, y)
        {
            return e.shape();
        }
        let Some(id) = self.capture.or_else(|| self.window_at(x, y)) else { return abi::cursor::ARROW };
        let Some(w) = self.get(id) else { return abi::cursor::ARROW };
        if w.minimized || !w.gives(x, y) {
            return abi::cursor::ARROW;
        }
        w.cursor
    }

    /// The window whose resize band is at (x, y), and the edge: see
    /// [`gfx::pointer::band_owner`]. Framed resizable windows have bands,
    /// also when snapped to half the screen, but not when maximized.
    pub(crate) fn band_at(&self, x: i32, y: i32) -> Option<(u32, Edge)> {
        let wins: Vec<(Rect, bool)> = self
            .windows
            .iter()
            .rev()
            .filter(|w| !w.minimized && w.presented)
            .map(|w| {
                let wa = self.room_of(self.screen_of(&w.rect));
                let full = w.maximized.is_some() && w.rect.w >= wa.w && w.rect.h >= wa.h;
                (w.rect, w.framed() && w.flags & win::RESIZABLE != 0 && !full)
            })
            .collect();
        let (i, e) = gfx::pointer::band_owner(&wins, x, y)?;
        let id = self.windows.iter().rev().filter(|w| !w.minimized && w.presented).nth(i)?.id;
        Some((id, e))
    }

    /// Show the shape `pointer_shape` picks, if it changed.
    pub(crate) fn update_shape(&mut self) {
        let shape = self.pointer_shape();
        if shape == self.shape {
            return;
        }
        if self.hw_cursor {
            self.shape = shape;
            let hot = self.pointers.hot(shape);
            self.host.set_cursor(&self.pointers.image(shape), (hot.0 as u32, hot.1 as u32));
            self.show_hw_cursor();
        } else {
            let old = self.cursor_rect();
            self.add_damage(old);
            self.shape = shape;
            let new = self.cursor_rect();
            self.add_damage(new);
        }
    }

    /// The button of a title bar at a point.
    pub(crate) fn caption_at(&self, x: i32, y: i32) -> Option<Caption> {
        let w = self.get(self.window_at(x, y)?).filter(|w| w.framed())?;
        let k = self.caption_buttons(w.rect, w.flags).iter().position(|b| b.is_some_and(|b| b.contains(x, y)))?;
        Some((w.id, k as u8))
    }

    /// The pointer comes to a place that a screen shows.
    pub(crate) fn move_cursor(&mut self, x: i32, y: i32) {
        if (x, y) == (self.cx, self.cy) {
            return;
        }
        if !self.hw_cursor {
            let old = self.cursor_rect();
            self.add_damage(old);
        }
        self.cx = x;
        self.cy = y;
        if self.hw_cursor {
            self.show_hw_cursor();
        } else {
            let new = self.cursor_rect();
            self.add_damage(new);
        }
        if let Some(d) = self.drag {
            match d.kind {
                DragKind::Move => {
                    if self.get(d.id).is_some_and(|w| w.maximized.is_some()) {
                        self.toggle_maximize(d.id);
                        let w = self.get(d.id).unwrap().rect.w;
                        self.drag = Some(Drag { ox: w / 2, ..d });
                    }
                    let d = self.drag.unwrap();
                    self.glide_to(d.id, x - d.ox, y - d.oy);
                    let resizable = self.get(d.id).is_some_and(|w| w.flags & win::RESIZABLE != 0);
                    let screen = screens::at(&self.places, x, y);
                    let (wa, own) = (self.room_of(screen), self.places[screen]);
                    // Between two screens there is nothing to snap to.
                    let ends = |x: i32| screens::ends_at(&self.places, x, y);
                    let zone = if !resizable || self.host.setting(abi::config::SNAP) == 0 {
                        None
                    } else if x <= wa.x + 4 && ends(own.x - 1) {
                        Some(Rect::new(wa.x, wa.y, wa.w / 2, wa.h))
                    } else if x >= own.right() - 5 && ends(own.right()) {
                        Some(Rect::new(wa.x + wa.w / 2, wa.y, wa.w - wa.w / 2, wa.h))
                    } else if y <= wa.y + 4 {
                        Some(wa)
                    } else {
                        None
                    };
                    if zone != self.snap {
                        if let Some(old) = self.snap {
                            self.add_damage(old);
                        }
                        if let Some(new) = zone {
                            self.add_damage(new);
                        }
                        self.snap = zone;
                    }
                }
                DragKind::Resize(e) => {
                    let top = self.room_of(self.screen_of(&d.start)).y;
                    let r = gfx::pointer::resize_rect_within(d.start, e, x - d.ox, y - d.oy, MIN_W, MIN_H, top);
                    if let Some(w) = self.get(d.id) {
                        // No larger than the window's pixel buffer holds.
                        let max_ch = w.buffer.pixels().len() as i32 / w.stride.max(1) - w.bar();
                        let (cw, ch) = ((r.w - 2 * BORDER).min(w.stride), (r.h - TITLE_H - BORDER).min(max_ch));
                        if (cw, ch) != (w.cw, w.ch) {
                            let _ = self.resize_client(d.id, cw, ch);
                        }
                    }
                    // The sides that were not dragged stay put, whatever size it got.
                    if let Some(w) = self.get(d.id) {
                        let p = gfx::pointer::place_resized(d.start, e, w.rect.w, w.rect.h);
                        if (p.x, p.y) != (w.rect.x, w.rect.y) {
                            self.move_window(d.id, p.x, p.y);
                        }
                    }
                }
            }
            return;
        }
        if self.carry_to(x, y) {
            return;
        }
        let target = self.capture.or_else(|| self.window_at(x, y));
        if self.hover_win != target {
            if let Some(hw) = self.hover_win {
                self.send(hw, Event { kind: ev::MOUSE_LEAVE, ..Default::default() });
            }
            self.hover_win = target;
            if self.buttons == 0
                && self.host.setting(abi::config::FOCUS_FOLLOWS) == 1
                && let Some(id) = target.filter(|&id| self.get(id).is_some_and(|w| w.framed()))
                && !self.windows.iter().any(|w| w.flags & win::POPUP != 0 && !w.minimized)
            {
                self.set_focus(Some(id));
            }
        }
        self.look_at_corner();
        if let Some(id) = target {
            let w = self.get(id).unwrap();
            let c = w.client();
            // Over the title bar `y` is negative: the program shows which button it is.
            if w.rect.contains(x, y) || self.capture == Some(id) {
                self.send(id, Event { kind: ev::MOUSE_MOVE, x: x - c.x, y: y - c.y, code: self.buttons, mods: self.host.modifiers(), ..Default::default() });
            }
        }
    }

    /// Do what a corner of the screen is for when the pointer comes there.
    pub(crate) fn look_at_corner(&mut self) {
        use abi::config::corner;
        let ends = |x: i32| screens::ends_at(&self.places, x, self.cy);
        let (right, bottom) = (self.cx == self.w - 1 && ends(self.w), self.cy == self.h - 1);
        let at = ((right || self.cx == 0 && ends(-1)) && (bottom || self.cy == 0)).then_some(right as usize + 2 * bottom as usize);
        if core::mem::replace(&mut self.corner, at) == at || self.buttons != 0 || self.only().is_some() {
            return;
        }
        let Some(i) = at else { return };
        match self.host.setting(abi::config::CORNERS) >> (4 * i) & 0xf {
            corner::APPS => self.send_start_menu(0),
            corner::NOW => self.send_start_menu(1),
            corner::DESKTOP => self.show_desktop(),
            corner::LOCK => self.lock_screen(),
            _ => {}
        }
    }

    pub(crate) fn wheel(&mut self, d: i32) {
        self.wheel_event(ev::WHEEL, d);
    }

    /// A wheel event of `kind` (`WHEEL` or `HWHEEL`) to the window under the pointer.
    pub(crate) fn wheel_event(&mut self, kind: u16, d: i32) {
        let d = if self.host.setting(abi::config::SCROLL_NATURAL) == 1 { -d } else { d };
        if let Some(id) = self.window_at(self.cx, self.cy) {
            let c = self.get(id).unwrap().client();
            self.send(id, Event { kind, x: self.cx - c.x, y: self.cy - c.y, code: d as u32, mods: self.host.modifiers(), ..Default::default() });
        }
    }

    pub(crate) fn close_popups_except(&mut self, keep: Option<u32>) {
        let popups: Vec<u32> = self.windows.iter().filter(|w| w.flags & win::POPUP != 0 && Some(w.id) != keep && !w.minimized).map(|w| w.id).collect();
        for p in popups {
            if self.get(p).is_some_and(|w| w.pid == 0) {
                self.destroy(p);
                continue;
            }
            self.send(p, Event { kind: ev::CLOSE, ..Default::default() });
            self.minimize(p);
        }
    }

    pub(crate) fn mouse_down(&mut self, bit: u32) {
        let (x, y) = (self.cx, self.cy);
        // Another button does nothing until it is let go.
        if self.carried.is_some() {
            return;
        }
        if let Some((id, k)) = self.caption_at(x, y) {
            self.close_popups_except(Some(id));
            self.raise(id);
            self.set_focus(Some(id));
            // Only the left button presses Close / Maximize / Minimize; the
            // others act as on the rest of the title bar.
            match bit {
                abi::button::LEFT => self.pressed = Some((id, k)),
                abi::button::RIGHT => self.ask_window_menu(id),
                _ => self.lower(id),
            }
            return;
        }
        if bit == abi::button::LEFT
            && self.only().is_none()
            && let Some((id, edge)) = self.band_at(x, y)
        {
            self.close_popups_except(Some(id));
            self.raise(id);
            self.set_focus(Some(id));
            if let Some(w) = self.get_mut(id) {
                // A window snapped to half the screen keeps its new size.
                w.maximized = None;
            }
            let rect = self.get(id).unwrap().rect;
            log!(self.host, "wm: resize start {}", edge.0);
            self.drag = Some(Drag { id, kind: DragKind::Resize(edge), ox: x, oy: y, start: rect });
            return;
        }
        let Some(id) = self.window_at(x, y) else {
            self.close_popups_except(None);
            return;
        };
        self.close_popups_except(Some(id));
        let (rect, client, flags, on_frame) = {
            let w = self.get(id).unwrap();
            (w.rect, w.client(), w.flags, w.framed() && !w.gives(x, y))
        };
        if flags & win::NO_FOCUS == 0 {
            if flags & win::DESKTOP == 0 {
                self.raise(id);
            }
            self.set_focus(Some(id));
        }
        if on_frame {
            if bit == abi::button::RIGHT && y < client.y {
                self.ask_window_menu(id);
                return;
            }
            if bit == abi::button::MIDDLE && y < client.y {
                self.lower(id);
                return;
            }
            if bit != abi::button::LEFT {
                return;
            }
            if y < client.y {
                let now = self.host.now();
                if now - self.last_click.0 < DOUBLE_CLICK_NS && self.last_click.3 == id && (x - self.last_click.1).abs() < 5 {
                    self.toggle_maximize(id);
                    self.last_click = (0, 0, 0, 0);
                    return;
                }
                self.last_click = (now, x, y, id);
                self.drag = Some(Drag { id, kind: DragKind::Move, ox: x - rect.x, oy: y - rect.y, start: rect });
            }
            return;
        }
        self.capture = Some(id);
        self.send(id, Event { kind: ev::MOUSE_DOWN, x: x - client.x, y: y - client.y, code: bit, mods: self.host.modifiers(), ..Default::default() });
    }

    pub(crate) fn mouse_up(&mut self, bit: u32) {
        let (x, y) = (self.cx, self.cy);
        // Drags and pressed title-bar or message buttons belong to the left
        // button: releasing another one must not finish them.
        if bit != abi::button::LEFT {
            self.client_mouse_up(bit);
            return;
        }
        if self.let_go() {
            return;
        }
        let pressed = self.pressed.take();
        if let Some(d) = self.drag.take() {
            if let Some(target) = self.snap.take() {
                self.glide = None;
                self.add_damage(target);
                if d.kind == DragKind::Move {
                    self.snap_to(d.id, target);
                }
                return;
            }
            if matches!(d.kind, DragKind::Resize(_))
                && let Some(w) = self.get(d.id)
            {
                let (cw, ch) = (w.cw, w.ch);
                self.send(d.id, Event { kind: ev::RESIZE, x: cw, y: ch, ..Default::default() });
            }
            return;
        }
        if let Some((id, k)) = pressed {
            if self.caption_at(x, y) == pressed {
                match k {
                    0 => self.send(id, Event { kind: ev::CLOSE, ..Default::default() }),
                    1 => self.toggle_maximize(id),
                    _ => self.minimize(id),
                }
            }
            return;
        }
        self.client_mouse_up(bit);
    }

    /// A button release for the window holding the pointer capture.
    pub(crate) fn client_mouse_up(&mut self, bit: u32) {
        let (x, y) = (self.cx, self.cy);
        if let Some(id) = self.capture {
            if self.buttons == 0 {
                self.capture = None;
            }
            let Some(w) = self.get(id) else { return };
            let c = w.client();
            self.send(id, Event { kind: ev::MOUSE_UP, x: x - c.x, y: y - c.y, code: bit, mods: self.host.modifiers(), ..Default::default() });
        }
    }

    pub(crate) fn ask_window_menu(&mut self, id: u32) {
        self.close_popups_except(None);
        log!(self.host, "wm: window menu for {}", id);
        self.tell_desktop(Event { kind: ev::WINDOW_MENU, code: id, x: self.cx, y: self.cy, ..Default::default() });
    }

    pub(crate) fn send_start_menu(&self, code: u32) {
        self.tell_desktop(Event { kind: ev::START_MENU, code, ..Default::default() });
    }

    pub(crate) fn switch(&mut self, code: u32) {
        self.switching = code == 1 || code == 2;
        self.tell_desktop(Event { kind: ev::SWITCHER, code, ..Default::default() });
    }

    pub(crate) fn key(&mut self, code: u32, pressed: bool, m: u16, ch: u32) {
        // The screen can be locked while there is a question.
        let locks = pressed && m & mods::GUI != 0 && code == key::A + 11;
        if self.lock.is_some() || !locks && self.only().is_some() {
            if let Some(f) = self.focus {
                self.send(f, Event { kind: if pressed { ev::KEY_DOWN } else { ev::KEY_UP }, code, ch, mods: m, ..Default::default() });
            }
            return;
        }
        if self.carried.is_some() {
            if code == key::ESCAPE {
                if pressed {
                    self.end_carry();
                }
                return;
            }
            // Ctrl changes what happens to the files.
            self.carry_again();
        }
        let gui = code == key::LGUI || code == key::RGUI;
        if pressed && !gui {
            self.gui_alone = false;
        }
        // Win+L (by key position, so it works with the Thai layout too).
        if locks {
            self.lock_screen();
            return;
        }
        if gui && !pressed {
            if self.switching {
                self.switch(3);
                return;
            }
            // The programs show when the key comes up alone (not after Win+L or Win+Up).
            if core::mem::take(&mut self.gui_alone) {
                let open = self.windows.iter().any(|w| w.flags & win::POPUP != 0 && !w.minimized);
                if open {
                    self.close_popups_except(None);
                } else {
                    self.send_start_menu(0);
                }
            }
            return;
        }
        if self.switching {
            match (code, pressed) {
                (key::TAB, true) => self.switch(if m & mods::SHIFT != 0 { 2 } else { 1 }),
                (key::RIGHT | key::DOWN, true) => self.switch(1),
                (key::LEFT | key::UP, true) => self.switch(2),
                (key::ENTER | key::KP_ENTER | key::SPACE, true) | (key::LALT | key::RALT, false) => self.switch(3),
                (key::ESCAPE, true) => self.switch(0),
                _ => {}
            }
            return;
        }
        if pressed {
            if code == key::PRINTSCREEN {
                self.host.start("shot");
                return;
            }
            if code == key::f(4) && m & mods::ALT != 0 {
                if let Some(f) = self.focus {
                    self.send(f, Event { kind: ev::CLOSE, ..Default::default() });
                }
                return;
            }
            if code == key::TAB && m & (mods::ALT | mods::GUI) != 0 {
                self.close_popups_except(None);
                self.switch(if m & mods::SHIFT != 0 { 2 } else { 1 });
                return;
            }
            if gui {
                self.gui_alone = true;
                return;
            }
            if code == key::ESCAPE && m & mods::CTRL != 0 {
                let open = self.windows.iter().any(|w| w.flags & win::POPUP != 0 && !w.minimized);
                if open {
                    self.close_popups_except(None);
                } else {
                    self.send_start_menu(0);
                }
                return;
            }
            if code == key::DELETE && m & mods::CTRL != 0 && m & mods::ALT != 0 {
                self.host.start("taskmgr");
                return;
            }
            if m & mods::GUI != 0 && self.gui_key(code) {
                return;
            }
        }
        let Some(f) = self.focus else { return };
        let kind = if pressed { ev::KEY_DOWN } else { ev::KEY_UP };
        self.send(f, Event { kind, code, ch, mods: m, ..Default::default() });
    }

    /// Shortcuts with the Windows key (by position, so they work with the
    /// Thai layout too). Returns whether it was one.
    pub(crate) fn gui_key(&mut self, code: u32) -> bool {
        let wa = self.room_of(self.focus.and_then(|f| self.get(f)).map_or(0, |w| self.screen_of(&w.rect)));
        let half = wa.w / 2;
        match (code, self.focus) {
            (key::UP, Some(f)) => self.toggle_maximize(f),
            (key::LEFT, Some(f)) => self.snap_to(f, Rect::new(wa.x, wa.y, half, wa.h)),
            (key::RIGHT, Some(f)) => self.snap_to(f, Rect::new(wa.x + half, wa.y, wa.w - half, wa.h)),
            (key::DOWN, Some(f)) if self.get(f).is_some_and(|w| w.maximized.is_some()) => self.toggle_maximize(f),
            (key::DOWN, Some(f)) if self.get(f).is_some_and(|w| w.is_listed()) => self.minimize(f),
            (k, _) if k == key::letter(b'a') => {
                self.close_popups_except(None);
                self.send_start_menu(1);
            }
            (k, _) if k == key::letter(b'v') => {
                self.close_popups_except(None);
                self.send_start_menu(2);
            }
            (k, _) if k == key::letter(b'd') => self.show_desktop(),
            (k, _) if k == key::letter(b'e') => self.host.start("files"),
            (k, _) if k == key::letter(b'i') => self.host.start("settings"),
            _ => return false,
        }
        true
    }
}
