use super::*;

/// Tells whether a page of a buffer with rows of `stride` pixels holds any of
/// the first `w` pixels of the first `h` rows.
pub fn shown_pages(page_size: usize, stride: i32, w: i32, h: i32) -> impl Fn(usize) -> bool {
    let pixels = page_size / 8;
    let (stride, w, h) = (stride as usize, w as usize, h as usize);
    move |page| {
        let (row, column) = (page * pixels / stride, page * pixels % stride);
        row < h && (column < w || (column + pixels > stride && row + 1 < h))
    }
}

impl<H: Host> Wm<H> {
    /// The shape of the buffer of a window that shows `cw` x `ch` pixels now.
    fn shape(w: &Window<H::Buffer>, cw: i32, ch: i32) -> Shape {
        let rows = w.buffer.pixels().len() as i32 / w.stride.max(1);
        Shape { stride: w.stride, rows, w: cw, h: ch + w.bar() }
    }

    /// Opens a window of a process at the corner of `place`, or where there is room for it.
    pub(crate) fn create(&mut self, pid: u32, app: &str, title: &str, place: Rect, size: (u32, u32), flags: u32) -> Result<u32, isize> {
        let wa = self.room_of(self.screen_for(pid));
        let mut flags = flags;
        if flags & win::DESKTOP != 0 && self.windows.iter().any(|w| w.flags & win::DESKTOP != 0) {
            flags &= !win::DESKTOP; // there is only one desktop
        }
        if flags & win::LOCK != 0 && (self.lock.is_none() || self.check_desktop(pid).is_err()) {
            return Err(-err::EPERM);
        }
        if flags & win::ASK != 0 {
            if !self.host.is_asking() || self.check_desktop(pid).is_err() {
                return Err(-err::EPERM);
            }
            // What the user was doing with the mouse ends here.
            self.end_carry();
            (self.drag, self.pressed, self.capture) = (None, None, None);
        }
        let (cw, ch) =
            if flags & WHOLE_SCREEN != 0 { (self.w, self.h) } else { (size.0.clamp(1, MAX_WINDOW_SIDE) as i32, size.1.clamp(1, MAX_WINDOW_SIDE) as i32) };
        let resizable = flags & win::RESIZABLE != 0;
        let (stride, rows) = if resizable {
            {
                // As large as it can become on any screen.
                self.places.iter().fold((cw, ch), |(w, h), s| (w.max(s.w), h.max(s.h)))
            }
        } else {
            (cw, ch)
        };
        let framed = flags & (win::BORDERLESS | win::DESKTOP) == 0;
        let bar = if framed { TITLE_H } else { 0 };
        // What a growing window shows until its program has drawn it again.
        let plain = if self.dark { color::hex(0x1c1c1e) } else { color::hex(0xd9d9d9) };
        let plain = if framed && flags & win::GLASS == 0 { plain | color::OPAQUE } else { 0 };
        let id = self.next_id;
        let buffer = self.host.new_buffer(id, pid, Shape { stride, rows: rows + bar, w: cw, h: ch + bar }, plain)?;
        self.next_id += 1;
        let (ow, oh) = if framed { (cw + 2 * BORDER, ch + TITLE_H + BORDER) } else { (cw, ch) };
        let (x, y) = if flags & WHOLE_SCREEN != 0 {
            (0, 0)
        } else if flags & win::CENTER != 0 || (place.x < 0 && place.y < 0) {
            let n = self.windows.iter().filter(|w| w.framed()).count() as i32 % 8;
            (((wa.w - ow) / 2 + n * 28 - 98).max(8) + wa.x, ((wa.h - oh) / 2 + n * 28 - 98).max(8))
        } else {
            (place.x, place.y)
        };
        let w = Window {
            id,
            pid,
            app: String::from(app),
            title: String::from(title),
            rect: Rect::new(x, y, ow, oh),
            flags,
            cw,
            ch,
            stride,
            buffer,
            minimized: false,
            maximized: None,
            presented: false,
            cursor: abi::cursor::ARROW,
            glass: None,
            header: Vec::new(),
            icon: None,
        };
        self.windows.push(w);
        self.sort_layers();
        if flags & (win::NO_FOCUS | win::DESKTOP) == 0 {
            self.set_focus(Some(id));
        }
        self.news = true;
        Ok(id)
    }

    /// A window appears with its first picture.
    pub(crate) fn first_present(&mut self, id: u32) {
        let Some(w) = self.get_mut(id) else { return };
        w.presented = true;
        let (r, flags, framed, minimized) = (w.rect, w.flags, w.framed(), w.minimized);
        let app = w.app.clone();
        if flags & (win::DESKTOP | win::POPUP | win::DOCK | win::NO_FOCUS | win::TOPMOST | win::LOCK | win::ASK) == 0 {
            // From here on it is there and takes what is typed.
            log!(self.host, "wm: {} is on the screen", app);
        }
        if flags & win::DESKTOP != 0 {
            log!(self.host, "wm: desktop is up");
            if self.lock.is_some() {
                // A desktop that was started again has to show the lock screen.
                self.announce_lock();
            }
        } else if self.effects && !minimized && flags & (win::LOCK | win::ASK) == 0 && (framed || flags & (win::GLASS | win::DOCK) == win::GLASS) {
            let popup = flags & win::POPUP != 0 || !framed;
            self.start_anim(id, anim::Kind::Open, anim::open_from(r, popup), anim::Xf::rest(r), anim::OPEN_NS, None, r.w, r.h);
        }
        self.damage_window(id);
    }

    pub(crate) fn sort_layers(&mut self) {
        self.windows.sort_by_key(|w| w.layer());
    }

    pub(crate) fn destroy(&mut self, id: u32) {
        let Some(i) = self.windows.iter().position(|w| w.id == id) else { return };
        let visible = !self.windows[i].minimized && self.windows[i].presented && self.windows[i].flags & WHOLE_SCREEN == 0;
        if self.effects && visible && (self.windows[i].framed() || self.windows[i].flags & win::GLASS != 0) {
            let r = self.windows[i].rect;
            let popup = self.windows[i].flags & win::POPUP != 0 || !self.windows[i].framed();
            let high = self.windows[i].layer() > 1;
            let rad = self.windows[i].radius(self.round());
            // Replace a running open animation; keep its current state as the start.
            let now = self.host.now();
            let from = self.anims.iter().find(|a| a.win == id).map(|a| a.current(now)).unwrap_or(anim::Xf::rest(r));
            self.anims.retain(|a| a.win != id);
            if let Some((px, gw, gh)) = self.snapshot(id) {
                let ghost = anim::Ghost { px: Arc::new(px), w: gw, h: gh, rad, high };
                self.start_anim(id, anim::Kind::Close, from, anim::close_to(r, popup), anim::CLOSE_NS, Some(ghost), r.w, r.h);
            }
        } else {
            self.anims.retain(|a| a.win != id);
        }
        let w = self.windows.remove(i);
        self.add_damage(w.paint_rect());
        self.host.free_buffer(w.pid, w.buffer);
        if self.capture == Some(id) {
            self.capture = None;
        }
        self.carry_lost(id);
        if self.drag.is_some_and(|d| d.id == id) {
            self.drag = None;
        }
        if self.focus == Some(id) {
            self.focus = None;
            let next = self.windows.iter().rev().find(|w| !w.minimized && w.flags & (win::DESKTOP | win::NO_FOCUS) == 0).map(|w| w.id);
            self.set_focus(next);
        }
        self.news = true;
        self.update_shape();
    }

    pub(crate) fn send(&self, id: u32, mut e: Event) {
        let Some(w) = self.get(id) else { return };
        e.window = id;
        if w.pid == 0 {
            return;
        }
        self.host.send(w.pid, e);
    }

    pub(crate) fn set_focus(&mut self, id: Option<u32>) {
        let locked_out = |id| self.get(id).is_some_and(|w| w.flags & win::NO_FOCUS != 0 || !self.is_reached(w));
        if self.focus == id || id.is_some_and(locked_out) {
            return;
        }
        if let Some(old) = self.focus {
            self.send(old, Event { kind: ev::BLUR, ..Default::default() });
            self.damage_window(old);
            if self.get(old).is_some_and(|w| w.flags & win::POPUP != 0) {
                self.send(old, Event { kind: ev::CLOSE, ..Default::default() });
            }
        }
        self.focus = id;
        if let Some(new) = id {
            self.send(new, Event { kind: ev::FOCUS, ..Default::default() });
            self.damage_window(new);
            let pid = self.get(new).map(|w| w.pid).unwrap_or(0);
            self.host.focused(pid);
        }
        self.news = true;
    }

    pub(crate) fn raise(&mut self, id: u32) {
        if let Some(i) = self.windows.iter().position(|w| w.id == id) {
            let w = self.windows.remove(i);
            self.windows.push(w);
            self.sort_layers();
            self.damage_window(id);
        }
    }

    pub(crate) fn activate(&mut self, id: u32) {
        if let Some(w) = self.get_mut(id) {
            if w.minimized {
                w.minimized = false;
                let (r, icon) = (w.rect, w.icon);
                self.send(id, Event { kind: ev::MINIMIZE, x: 0, ..Default::default() });
                if self.effects {
                    let target = icon.unwrap_or(Rect::new(self.w / 2 - 20, self.h - 60, 40, 40));
                    let now = self.host.now();
                    let from = self.anims.iter().find(|a| a.win == id).map(|a| a.current(now)).unwrap_or(anim::bar_xf(r, target));
                    self.anims.retain(|a| a.win != id);
                    self.start_anim(id, anim::Kind::Restore, from, anim::Xf::rest(r), anim::RESTORE_NS, None, r.w, r.h);
                }
            }
        } else {
            return;
        }
        self.raise(id);
        self.set_focus(Some(id));
    }

    pub(crate) fn minimize(&mut self, id: u32) {
        if let Some(w) = self.get_mut(id) {
            w.minimized = true;
            let (r, icon) = (w.rect, w.icon);
            if self.effects {
                let target = icon.unwrap_or(Rect::new(self.w / 2 - 20, self.h - 60, 40, 40));
                let now = self.host.now();
                let from = self.anims.iter().find(|a| a.win == id).map(|a| a.current(now)).unwrap_or(anim::Xf::rest(r));
                self.anims.retain(|a| a.win != id);
                self.start_anim(id, anim::Kind::Minimize, from, anim::bar_xf(r, target), anim::MINIMIZE_NS, None, r.w, r.h);
            }
        } else {
            return;
        }
        self.damage_window(id);
        self.send(id, Event { kind: ev::MINIMIZE, x: 1, ..Default::default() });
        if self.focus == Some(id) {
            let next = self.windows.iter().rev().find(|w| !w.minimized && w.id != id && w.flags & (win::DESKTOP | win::NO_FOCUS) == 0).map(|w| w.id);
            self.set_focus(next);
        }
        self.news = true;
    }

    /// Minimize all windows, or bring back those that this put away.
    pub(crate) fn show_desktop(&mut self) {
        let open: Vec<u32> = self.windows.iter().filter(|w| w.is_listed() && !w.minimized).map(|w| w.id).collect();
        if open.is_empty() {
            for id in core::mem::take(&mut self.put_away) {
                self.activate(id);
            }
        } else {
            open.iter().for_each(|&id| self.minimize(id));
            self.put_away = open;
        }
    }

    /// Move a window by a part of it that is no title bar, while the button is held.
    pub(crate) fn drag_by_program(&mut self, id: u32) {
        if self.buttons & abi::button::LEFT == 0 || self.only().is_some() || self.carried.is_some() {
            return;
        }
        let Some(w) = self.get(id) else { return };
        let start = w.rect;
        self.client_mouse_up(abi::button::LEFT);
        self.capture = None;
        self.drag = Some(Drag { id, kind: DragKind::Move, ox: self.cx - start.x, oy: self.cy - start.y, start });
    }

    /// Where a window may stand (some of it stays reachable).
    pub(crate) fn clamp_pos(&self, id: u32, x: i32, y: i32) -> Option<(i32, i32)> {
        let win = self.get(id)?;
        if !win.framed() {
            return Some((x, y));
        }
        if let [_] = self.places[..] {
            return Some(screens::within_reach(&[self.room_of(0)], win.rect.w, x, y));
        }
        let rooms: Vec<Rect> = (0..self.screens.len()).map(|i| self.room_of(i)).collect();
        Some(screens::within_reach(&rooms, win.rect.w, x, y))
    }

    /// Move a dragged window towards (x, y): smoothly with effects on.
    pub(crate) fn glide_to(&mut self, id: u32, x: i32, y: i32) {
        let Some((tx, ty)) = self.clamp_pos(id, x, y) else { return };
        if !self.effects {
            self.glide = None;
            self.move_window(id, tx, ty);
            return;
        }
        match self.glide.as_mut() {
            Some(g) if g.id == id => {
                g.tx = tx;
                g.ty = ty;
            }
            _ => {
                let r = self.get(id).unwrap().rect;
                self.glide = Some(Glide { id, x: r.x as f32, y: r.y as f32, tx, ty, last: self.host.now() });
            }
        }
    }

    pub(crate) fn tick_glide(&mut self, now: u64) {
        self.glide = self.glide.take().and_then(|g| self.glide_on(g, now));
        self.bar_glide = self.bar_glide.take().and_then(|g| self.glide_on(g, now));
    }

    /// Move a window on its way. Returns what is left of the way.
    pub(crate) fn glide_on(&mut self, mut g: Glide, now: u64) -> Option<Glide> {
        self.get(g.id)?;
        let dt = now.saturating_sub(g.last).min(100_000_000) as f32;
        g.last = now;
        // First-order approach: the share of the distance covered this frame.
        let a = dt / (dt + GLIDE_NS);
        g.x += (g.tx as f32 - g.x) * a;
        g.y += (g.ty as f32 - g.y) * a;
        if gfx::g3d::abs(g.tx as f32 - g.x) < 0.75 && gfx::g3d::abs(g.ty as f32 - g.y) < 0.75 {
            self.move_window(g.id, g.tx, g.ty);
            None
        } else {
            self.move_window(g.id, g.x as i32, g.y as i32);
            Some(g)
        }
    }

    pub(crate) fn move_window(&mut self, id: u32, x: i32, y: i32) {
        let Some((nx, ny)) = self.clamp_pos(id, x, y) else { return };
        let win = self.get(id).unwrap();
        let old = win.paint_rect();
        let win = self.get_mut(id).unwrap();
        win.rect.x = nx;
        win.rect.y = ny;
        let new = win.paint_rect();
        self.add_damage(old);
        self.add_damage(new);
    }

    pub(crate) fn resize_client(&mut self, id: u32, cw: i32, ch: i32) -> Result<(), isize> {
        let win = self.get(id).ok_or(-err::EBADF)?;
        let old = win.paint_rect();
        let win = self.get_mut(id).unwrap();
        let cap_px = win.buffer.pixels().len();
        // A window that was made with less than 32 pixels has a stride below that.
        let cw = cw.max(32).min(win.stride);
        let ch = ch.clamp(16, 4096);
        if (win.stride * (ch + win.bar())) as usize > cap_px {
            return Err(-err::ENOMEM);
        }
        let shape = Self::shape(win, cw, ch);
        let Some(win) = self.windows.iter_mut().find(|w| w.id == id) else { return Err(-err::EBADF) };
        self.host.grow_buffer(win.pid, &mut win.buffer, shape)?;
        win.cw = cw;
        win.ch = ch;
        if win.framed() {
            win.rect.w = cw + 2 * BORDER;
            win.rect.h = ch + TITLE_H + BORDER;
        } else {
            win.rect.w = cw;
            win.rect.h = ch;
        }
        let new = win.paint_rect();
        self.add_damage(old);
        self.add_damage(new);
        self.send(id, Event { kind: ev::RESIZE, x: cw, y: ch, ..Default::default() });
        Ok(())
    }

    /// Snap a window to `target` (left/right half or the whole work area).
    /// Dragging it away later restores its previous size.
    pub(crate) fn snap_to(&mut self, id: u32, target: Rect) {
        let Some(w) = self.get(id) else { return };
        if w.flags & win::RESIZABLE == 0 {
            return;
        }
        let cur = w.rect;
        let restore = w.maximized.unwrap_or(cur);
        let old = w.paint_rect();
        let screen = self.screen_of(&target);
        self.screens[screen].filled = self.room_of(screen);
        self.fill(id, target);
        if let Some(w) = self.get_mut(id) {
            w.maximized = Some(restore);
        }
        self.add_damage(old);
        if self.effects
            && let Some(nr) = self.get(id).map(|w| w.rect)
        {
            let mut from = anim::Xf::rest(cur);
            from.sx = cur.w as f32 / nr.w.max(1) as f32;
            from.sy = cur.h as f32 / nr.h.max(1) as f32;
            from.opacity = 0.7;
            self.anims.retain(|a| a.win != id);
            self.start_anim(id, anim::Kind::Maximize, from, anim::Xf::rest(nr), anim::MAXIMIZE_NS, None, nr.w, nr.h);
        }
    }

    /// Puts a window over an area, as far as its buffer goes: it may be from a time without a
    /// screen of this size.
    pub(crate) fn fill(&mut self, id: u32, area: Rect) {
        let Some(w) = self.get(id) else { return };
        let most = w.buffer.pixels().len() as i32 / w.stride.max(1) - w.bar();
        let _ = self.resize_client(id, area.w - 2 * BORDER, (area.h - TITLE_H - BORDER).min(most));
        self.move_window(id, area.x, area.y);
    }

    /// Maximized windows and those at a side fill the room again after it changed.
    pub(crate) fn fill_again(&mut self) {
        for i in 0..self.screens.len() {
            let (wa, old) = (self.room_of(i), self.screens[i].filled);
            self.screens[i].filled = wa;
            let here: Vec<(u32, Rect, bool)> =
                self.windows.iter().filter(|w| w.framed() && self.screen_of(&w.rect) == i).map(|w| (w.id, w.rect, w.maximized.is_some())).collect();
            // No title bar stays under the bar of the system.
            for (id, r, _) in here.iter().filter(|w| w.1.y < wa.y) {
                self.move_window(*id, r.x, wa.y);
            }
            if wa == old || old.is_empty() {
                continue;
            }
            for (id, r, _) in here.iter().filter(|w| w.2) {
                self.fill(*id, screens::stretched(r, &old, &wa));
            }
            self.damage_all();
        }
    }

    pub(crate) fn toggle_maximize(&mut self, id: u32) {
        let Some(w) = self.get(id) else { return };
        let screen = self.screen_of(&w.rect);
        let wa = self.room_of(screen);
        if w.flags & win::RESIZABLE == 0 {
            return;
        }
        let (restore, cur) = (w.maximized, w.rect);
        let old = w.paint_rect();
        match restore {
            Some(r) => {
                self.get_mut(id).unwrap().maximized = None;
                let _ = self.resize_client(id, r.w - 2 * BORDER, r.h - TITLE_H - BORDER);
                self.move_window(id, r.x, r.y);
            }
            None => {
                self.screens[screen].filled = wa;
                self.get_mut(id).unwrap().maximized = Some(cur);
                self.fill(id, wa);
            }
        }
        self.add_damage(old);
        if self.effects
            && let Some(nr) = self.get(id).map(|w| w.rect)
        {
            let mut from = anim::Xf::rest(cur);
            from.sx = cur.w as f32 / nr.w.max(1) as f32;
            from.sy = cur.h as f32 / nr.h.max(1) as f32;
            from.opacity = 0.6;
            self.anims.retain(|a| a.win != id);
            self.start_anim(id, anim::Kind::Maximize, from, anim::Xf::rest(nr), anim::MAXIMIZE_NS, None, nr.w, nr.h);
        }
    }

    /// Send a window to the bottom of its layer (middle click on its title bar).
    pub(crate) fn lower(&mut self, id: u32) {
        let Some(i) = self.windows.iter().position(|w| w.id == id) else { return };
        let w = self.windows.remove(i);
        let layer = w.layer();
        let at = self.windows.iter().position(|o| o.layer() >= layer).unwrap_or(self.windows.len());
        self.windows.insert(at, w);
        self.damage_window(id);
        log!(self.host, "wm: lower {}", id);
        let next = self.windows.iter().rev().find(|w| !w.minimized && w.flags & (win::DESKTOP | win::NO_FOCUS) == 0).map(|w| w.id);
        self.set_focus(next);
    }
}
