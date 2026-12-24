use super::*;

/// Whether there is memory to decode this picture. A large one takes hundreds of MB, and the kernel
/// stops where it cannot get what it needs. The space stays in the heap for the decoder.
fn fits<H: Host>(host: &H, data: &[u8]) -> bool {
    /// 8 for the pixels of the file and 8 for those it becomes.
    const FOR_A_PIXEL: usize = 16;
    let Some((w, h)) = image::dimensions(data) else { return false };
    let bytes = (w as usize).saturating_mul(h as usize).saturating_mul(FOR_A_PIXEL);
    host.has_memory(bytes) && Vec::<u8>::new().try_reserve_exact(bytes).is_ok()
}

impl<H: Host> Wm<H> {
    /// Height of the bar as the settings want it.
    pub(crate) fn bar_height(&self) -> i32 {
        win::bar_height(self.host.setting(abi::config::BAR_SIZE))
    }

    pub(crate) fn bar_is_at_top(&self) -> bool {
        self.host.setting(abi::config::BAR_TOP) == 1
    }

    pub(crate) fn work_area(&self) -> Rect {
        let stays = self.host.setting(abi::config::BAR_HIDES) == 0;
        let bar = if stays && self.windows.iter().any(|w| w.flags & win::DOCK != 0) { self.bar_height() } else { 0 };
        Rect::new(0, if self.bar_is_at_top() { bar } else { 0 }, self.w, self.h - bar)
    }

    /// What a screen has for windows: the bar is only on the main one.
    pub(crate) fn room_of(&self, screen: usize) -> Rect {
        if screen == 0 { self.work_area() } else { self.places[screen] }
    }

    /// The screens as they are when the window server starts, without any windows.
    pub(crate) fn start_screens(&mut self) {
        self.host.look_again();
        self.lay_out();
        for s in &mut self.screens {
            s.wallpaper = Arc::new(alloc::vec![color::OPAQUE; s.back.len()]);
            s.backdrop = Arc::new(wallpaper::Backdrop::new(&s.wallpaper, s.rect.w, s.rect.h));
        }
    }

    /// Put the bar where it is seen, or out of the screen while nobody uses it.
    pub(crate) fn look_for_bar(&mut self) {
        let Some(bar) = self.windows.iter().find(|w| w.flags & win::DOCK != 0 && w.presented) else { return };
        let (id, y, high, desktop) = (bar.id, bar.rect.y, bar.rect.h, bar.pid);
        let top = self.bar_is_at_top();
        let (home, away) = if top { (0, -high) } else { (self.h - high, self.h) };
        let target = self.bar_glide.as_ref().map_or(y, |g| g.ty);
        let shown = self.host.setting(abi::config::BAR_HIDES) == 0 || {
            // It comes when the pointer touches the edge, and stays while the pointer is near.
            let near = if target == home { high + 8 } else { 2 };
            let far = if screens::at(&self.places, self.cx, self.cy) != 0 {
                i32::MAX
            } else if top {
                self.cy
            } else {
                self.h - 1 - self.cy
            };
            far < near || self.switching || self.windows.iter().any(|w| w.pid == desktop && w.flags & win::POPUP != 0 && !w.minimized)
        };
        let wanted = if shown { home } else { away };
        if wanted == target {
            return;
        }
        if self.effects {
            self.bar_glide = Some(Glide { id, x: 0.0, y: y as f32, tx: 0, ty: wanted, last: self.host.now() });
        } else {
            self.bar_glide = None;
            self.move_window(id, 0, wanted);
        }
    }

    /// The brightness and the colors that the settings want at this time of the day.
    pub(crate) fn look_for_shade(&mut self) {
        let minute = self.host.minute_of_day();
        let now = shade::now(|k| self.host.setting(k), minute);
        if now != self.shade {
            self.shade = now;
            self.screens.iter_mut().for_each(|s| s.shaded = Vec::new());
            self.damage_all();
        }
    }

    pub(crate) fn add_damage(&mut self, r: Rect) {
        for s in &mut self.screens {
            s.add_damage(&r);
        }
    }

    pub(crate) fn is_damaged(&self) -> bool {
        self.screens.iter().any(|s| !s.damage.is_empty())
    }

    pub(crate) fn damage_window(&mut self, id: u32) {
        if let Some(w) = self.get(id) {
            let r = w.paint_rect();
            self.add_damage(r);
        }
    }

    pub fn damage_all(&mut self) {
        for s in &mut self.screens {
            s.damage.clear();
            s.damage.push(s.rect);
        }
    }

    pub(crate) fn apply_settings(&mut self) {
        self.pointers.load(&self.host, self.pointer_scale() > 1);
        let tv = self.host.setting(abi::config::THEME);
        let own = self.host.setting(abi::config::ACCENT);
        self.accent = if own & abi::config::OWN_COLOR != 0 { color::hex((own & 0xff_ffff) as u32) } else { gfx::theme_from_config(tv).accent };
        self.dark = tv & 1 != 0;
        self.lang = self.host.setting(abi::config::LANGUAGE) as u32;
        self.mouse_speed = self.host.setting(abi::config::MOUSE_SPEED).clamp(1, 10) as i32;
        self.effects = self.host.setting(abi::config::EFFECTS) != 0;
        let wk = [abi::config::WALLPAPER, abi::config::PICTURE_FIT, abi::config::GROUND, abi::config::PICTURE_DIM].map(|k| self.host.setting(k));
        if wk != self.wallpaper_kind {
            self.wallpaper_kind = wk;
            self.screens.iter_mut().for_each(|s| s.wallpaper = Arc::default());
            self.load_wallpapers();
        }
    }
}

impl Size {
    /// The picture behind everything, and the blurred one.
    pub(crate) fn load_wallpaper<H: Host>(&self, host: &H, [kind, fit, ground, dim]: [i64; 4]) -> (Vec<Px>, wallpaper::Backdrop) {
        let t0 = host.now();
        let mut wp = None;
        // Built-in wallpapers and the user's picture are image files; the
        // procedural renderer is only a fallback when the files are missing.
        let ground = color::hex(ground as u32) | color::OPAQUE;
        let fit = if kind >= 100 { fit } else { 0 };
        let files: Vec<String> = if kind == abi::config::PLAIN {
            wp = Some(alloc::vec![ground; (self.w * self.h) as usize]);
            Vec::new()
        } else if kind >= 100 {
            alloc::vec![String::from("/home/wallpaper.png"), String::from("/home/wallpaper.bmp")]
        } else {
            wallpaper::file_for(kind).into_iter().collect()
        };
        for f in files {
            let Some(data) = host.read_file(&f) else { continue };
            if !fits(host, &data) {
                log!(host, "wm: no memory for the picture {}", f);
                continue;
            }
            if let Ok((iw, ih, px)) = image::decode_png64(&data) {
                wp = Some(wallpaper::fitted(&px, iw as i32, ih as i32, self.w, self.h, fit, ground));
            } else if let Ok(img) = image::decode(&data)
                && fit != 0
            {
                let px: Vec<Px> = img.pixels.iter().map(|p| color::argb8(*p)).collect();
                wp = Some(wallpaper::fitted(&px, img.width as i32, img.height as i32, self.w, self.h, fit, ground));
            } else if let Ok(img) = image::decode(&data) {
                wp = Some(wallpaper::from_image(&img, self.w, self.h));
            }
            if wp.is_some() {
                break;
            }
        }
        let mut picture = wp.unwrap_or_else(|| wallpaper::render(if kind >= 100 { 0 } else { kind }, self.w, self.h));
        if dim > 0 {
            let less = [256 * (100 - dim.min(100) as u32) / 100; 3];
            picture.iter_mut().for_each(|p| *p = shade::shaded(*p, &less));
        }
        let backdrop = wallpaper::Backdrop::new(&picture, self.w, self.h);
        log!(host, "wm: wallpaper {} ready in {} ms", kind, (host.now() - t0) / 1_000_000);
        (picture, backdrop)
    }
}

impl<H: Host> Wm<H> {
    /// A setting has another value.
    pub fn setting_changed(&mut self, key: u32) {
        if key == abi::config::WALLPAPER as u32 {
            // The user's picture may be another one in the same file.
            self.wallpaper_kind = [-1; 4];
        }
        if matches!(key as usize, abi::config::SCREEN_MAIN | abi::config::SCREEN_ORDER) {
            self.lay_out();
        }
        self.apply_settings();
        if matches!(key as usize, abi::config::BAR_SIZE | abi::config::BAR_TOP | abi::config::BAR_HIDES) {
            self.fill_again();
        }
        self.host.send_all(Event { kind: ev::SETTINGS_CHANGED, code: key, ..Default::default() });
        self.damage_all();
    }

    /// The size of the screen on an output, now or when there is one. Without a number it is the main screen.
    pub fn set_screen_size(&mut self, output: Option<u32>, w: u32, h: u32) -> Result<(), isize> {
        let output = output.or(self.screens.first().map(|s| s.output)).ok_or(-err::ENODEV)?;
        let now = self.screens.iter().find(|s| s.output == output).map(|s| (s.rect.w as u32, s.rect.h as u32));
        let good = now == Some((w, h)) || ((640..=2560).contains(&w) && (480..=1600).contains(&h));
        if !good || (now.is_some_and(|n| n != (w, h)) && !self.host.set_mode(output, w, h)) {
            return Err(-err::ENOSYS);
        }
        if let Some(s) = self.sizes.get_mut(output as usize) {
            *s = Some((w, h));
        }
        self.lay_out();
        Ok(())
    }

    /// Makes the pictures behind everything for the screens that have none.
    pub(crate) fn load_wallpapers(&mut self) {
        if self.wallpaper_kind[0] < 0 {
            // The settings have not said yet which one.
            return;
        }
        for i in 0..self.screens.len() {
            let Rect { w, h, .. } = self.screens[i].rect;
            let has = |s: &Screen| s.wallpaper.len() == (w * h) as usize;
            if has(&self.screens[i]) {
                continue;
            }
            // Two screens of the same size share them.
            let same = self.screens.iter().find(|s| (s.rect.w, s.rect.h) == (w, h) && has(s));
            (self.screens[i].wallpaper, self.screens[i].backdrop) = match same {
                Some(s) => (s.wallpaper.clone(), s.backdrop.clone()),
                None => {
                    let (picture, backdrop) = Size { w, h }.load_wallpaper(&self.host, self.wallpaper_kind);
                    (Arc::new(picture), Arc::new(backdrop))
                }
            };
        }
    }

    /// Gives the screens their places by the outputs that are in use and by the settings. Windows
    /// stay on their screens; those whose screen is gone come to the main one.
    pub(crate) fn lay_out(&mut self) {
        let outputs: Vec<(u32, (i32, i32))> = self.host.outputs().iter().map(|(o, (w, h))| (*o, (*w as i32, *h as i32))).collect();
        let new = screens::arrange(&outputs, self.host.setting(abi::config::SCREEN_ORDER), self.host.setting(abi::config::SCREEN_MAIN));
        if new.is_empty() || new.iter().copied().eq(self.screens.iter().map(|s| (s.output, s.rect))) {
            return;
        }
        let before: Vec<(u32, Rect, Rect)> = self.screens.iter().map(|s| (s.output, s.rect, s.filled)).collect();
        let was = core::mem::replace(&mut self.places, new.iter().map(|p| p.1).collect());
        let mut old = core::mem::take(&mut self.screens);
        for &(output, rect) in &new {
            let same = old.iter().position(|s| s.output == output && (s.rect.w, s.rect.h) == (rect.w, rect.h));
            self.screens.push(match same {
                Some(i) => Screen { rect, ..old.swap_remove(i) },
                None => Screen::new(output, rect),
            });
        }
        drop(old);
        let main = self.places[0];
        let main_resized = was.first().is_none_or(|m| (m.w, m.h) != (main.w, main.h));
        (self.w, self.h) = (main.w, main.h);
        self.host.main_screen(main.w as u32, main.h as u32);
        self.load_wallpapers();
        // Nothing goes on at a place that is another one now.
        self.end_carry();
        (self.drag, self.glide, self.snap, self.corner) = (None, None, None, None);
        self.anims.clear();

        // Where the screen before[i] is now, and whether it is the same but for its place.
        let now_at = |i: usize| new.iter().position(|p| p.0 == before[i].0);
        let is_same = |i: usize, to: usize| new[to].0 == before[i].0 && (new[to].1.w, new[to].1.h) == (before[i].1.w, before[i].1.h);
        let from = screens::at(&was, self.cx, self.cy);
        // At the start there were no screens before.
        (self.cx, self.cy) = match was.get(from).and_then(|_| now_at(from)) {
            Some(to) => screens::nearest(&self.places, self.cx - was[from].x + self.places[to].x, self.cy),
            None => (main.w / 2, main.h / 2),
        };
        let desktop = self.desktop().map(|d| d.pid);
        let mut fill = Vec::new();
        for i in 0..self.windows.len() {
            let w = &self.windows[i];
            let (id, rect, flags) = (w.id, w.rect, w.flags);
            if flags & WHOLE_SCREEN != 0 {
                // A larger screen needs a larger buffer: the desktop opens its
                // window again when it hears about it.
                if main_resized && (self.resize_client(id, main.w, main.h).is_err() || self.get(id).is_some_and(|d| d.cw != main.w)) {
                    self.send(id, Event { kind: ev::RESIZE, x: main.w, y: main.h, ..Default::default() });
                }
                continue;
            }
            // The parts of the desktop are always on the main screen.
            let (from, to) = if desktop == Some(w.pid) && !w.framed() {
                (0, 0)
            } else {
                let from = screens::of_window(&was, &rect);
                (from, now_at(from).unwrap_or(0))
            };
            let (a, b) = (was[from], self.places[to]);
            let stays = is_same(from, to) || (from, to, main_resized) == (0, 0, false);
            let top = if flags & win::DOCK == 0 { self.room_of(to).y } else { 0 };
            let floor = self.bar_height() + 40;
            let place = |r: Rect| {
                if stays {
                    return r.offset(b.x - a.x, 0);
                }
                let r = screens::moved(&r, &a, &b, floor);
                Rect { y: r.y.max(top), ..r }
            };
            let w = &mut self.windows[i];
            w.rect = place(rect);
            w.maximized = w.maximized.map(place);
            if w.maximized.is_some() {
                fill.push((id, screens::stretched(&rect, &before[from].2, &self.room_of(to))));
            } else if let Some((x, y)) = self.clamp_pos(id, self.windows[i].rect.x, self.windows[i].rect.y) {
                (self.windows[i].rect.x, self.windows[i].rect.y) = (x, y);
            }
        }
        for (id, room) in fill {
            self.fill(id, room);
        }
        for i in 0..self.screens.len() {
            self.screens[i].filled = self.room_of(i);
        }
        self.fill_again();
        if self.hw_cursor {
            self.show_hw_cursor();
        }
        for s in &self.screens {
            log!(self.host, "wm: screen {} at {}: {}x{}", s.output, s.rect.x, s.rect.w, s.rect.h);
        }
        self.damage_all();
    }

    /// Monitors were plugged in or pulled out, or want another size.
    pub(crate) fn look_at_screens(&mut self) {
        let before: Vec<u32> = self.screens.iter().map(|s| s.output).collect();
        if !self.host.look_again() {
            return;
        }
        for (output, _) in self.host.outputs() {
            if !before.contains(&output)
                && let Some(Some((w, h))) = self.sizes.get(output as usize).copied()
            {
                self.host.set_mode(output, w, h);
            }
        }
        self.lay_out();
        self.host.send_all(Event { kind: ev::SETTINGS_CHANGED, code: abi::config::RESOLUTION as u32, ..Default::default() });
    }

    /// The screen that shows the most of a rectangle.
    pub(crate) fn screen_of(&self, r: &Rect) -> usize {
        screens::of_window(&self.places, r)
    }

    /// Where a window without a place of its own opens: on the screen of its program, if the user
    /// works with that, or where the pointer is.
    pub(crate) fn screen_for(&self, pid: u32) -> usize {
        match self.focus.and_then(|f| self.get(f)).filter(|w| w.pid == pid && w.framed()) {
            Some(w) => self.screen_of(&w.rect),
            None => screens::at(&self.places, self.cx, self.cy),
        }
    }

    pub(crate) fn show_hw_cursor(&mut self) {
        if let Some(s) = self.screens.get(screens::at(&self.places, self.cx, self.cy)) {
            self.host.move_cursor(s.output, self.cx - s.rect.x, self.cy - s.rect.y);
        }
    }

    pub(crate) fn setup_cursor(&mut self) {
        // The hardware only shows the usual size.
        if self.pointer_scale() > 1 {
            self.hw_cursor = false;
            return;
        }
        let img = self.pointers.image(self.shape);
        let hot = self.pointers.hot(self.shape);
        self.hw_cursor = self.host.set_cursor(&img, (hot.0 as u32, hot.1 as u32));
        if self.hw_cursor {
            self.show_hw_cursor();
        }
    }
}
