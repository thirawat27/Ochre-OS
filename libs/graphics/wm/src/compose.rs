use super::*;

impl<H: Host> Wm<H> {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn start_anim(&mut self, id: u32, kind: anim::Kind, from: anim::Xf, to: anim::Xf, dur: u64, ghost: Option<anim::Ghost>, w: i32, h: i32) {
        let start = self.host.now();
        let q = anim::corners(w, h, &from);
        let last = anim::bbox(&q, SHADOW + 8);
        self.add_damage(last);
        self.anims.push(anim::Anim { win: id, kind, start, dur, from, to, ghost, w, h, last });
        self.host.wake();
    }

    pub(crate) fn is_animating(&self) -> bool {
        self.boot.is_some() || !self.anims.is_empty() || self.glide.is_some() || self.bar_glide.is_some()
    }

    /// Advance animations: repaint where cards were and where they are now,
    /// and retire finished ones.
    pub(crate) fn tick_anims(&mut self, now: u64) {
        self.tick_glide(now);
        let mut dmg = Vec::new();
        for a in self.anims.iter_mut() {
            let (w, h) = match &a.ghost {
                Some(g) => (g.w, g.h),
                None => match self.windows.iter().find(|x| x.id == a.win) {
                    Some(win) => (win.rect.w, win.rect.h),
                    None => (a.w, a.h),
                },
            };
            let q = anim::corners(w, h, &a.current(now));
            let bb = anim::bbox(&q, SHADOW + 8);
            dmg.push(a.last);
            dmg.push(bb);
            a.last = bb;
        }
        let mut finished = Vec::new();
        self.anims.retain(|a| {
            if a.done(now) {
                finished.push((a.win, a.last, a.ghost.is_some()));
                false
            } else {
                true
            }
        });
        for r in dmg {
            self.add_damage(r);
        }
        for (id, last, _) in finished {
            self.add_damage(last);
            self.damage_window(id);
        }
        self.tick_boot(now);
    }

    /// Advance the boot / power screen: spin, then fade into the desktop once
    /// it has drawn its first frame (or after 60 s without one). In recovery
    /// and install mode there is no desktop: the first window drawn (Repair &
    /// Recovery, the installer) ends the splash.
    pub(crate) fn tick_boot(&mut self, now: u64) {
        let alone = self.host.is_alone();
        let desktop_up = self.windows.iter().any(|w| (alone || w.flags & win::DESKTOP != 0) && w.presented);
        let Some(b) = self.boot.as_mut() else { return };
        match b.phase {
            bootscreen::Phase::Show => {
                let power = b.status.starts_with("Shutting") || b.status.starts_with("Restart") || b.status.starts_with("กำลัง");
                // Keep the splash up at least briefly so it never just flashes past.
                let shown_long_enough = now.saturating_sub(b.start) > bootscreen::MIN_SHOW_NS;
                if !power && ((desktop_up && shown_long_enough) || now.saturating_sub(b.start) > 60_000_000_000) {
                    b.phase = bootscreen::Phase::FadeOut(now);
                    self.damage_all();
                } else {
                    let r = b.activity_rect();
                    self.add_damage(r);
                }
            }
            bootscreen::Phase::FadeOut(t0) => {
                self.damage_all();
                if now.saturating_sub(t0) >= bootscreen::FADE_OUT_NS {
                    self.boot = None;
                    log!(self.host, "wm: boot screen done");
                }
            }
            bootscreen::Phase::FadeIn(t0) => {
                if now.saturating_sub(t0) >= bootscreen::FADE_IN_NS {
                    b.phase = bootscreen::Phase::Show;
                }
                self.damage_all();
            }
        }
    }

    /// Render window `id` (frame included, no shadow) into its own buffer.
    pub(crate) fn snapshot(&mut self, id: u32) -> Option<(Vec<Px>, i32, i32)> {
        let rect = self.get(id).filter(|w| w.presented)?.rect;
        let (w, h) = (rect.w, rect.h);
        if w <= 0 || h <= 0 || (w as i64 * h as i64) > 16 << 20 {
            return None;
        }
        let mut buf = alloc::vec![0u64; (w * h) as usize];
        self.get_mut(id)?.rect = Rect::new(0, 0, w, h);
        {
            let mut c = gfx::Canvas::new(&mut buf, w, h, w);
            self.draw_window(&mut c, id, &Rect::new(0, 0, w, h), true, false, 0);
        }
        if let Some(win) = self.get_mut(id) {
            win.rect = rect;
        }
        Some((buf, w, h))
    }

    /// Snapshots and screen quads of everything being animated this frame.
    pub(crate) fn prepare_cards(&mut self) -> Vec<Card> {
        let now = self.host.now();
        let mut out = Vec::new();
        let list: Vec<(usize, u32, bool)> = self.anims.iter().enumerate().map(|(i, a)| (i, a.win, a.ghost.is_some())).collect();
        for (i, id, is_ghost) in list {
            let xf = self.anims[i].current(now);
            let (px, w, h, rad, high) = if is_ghost {
                let g = self.anims[i].ghost.as_ref().unwrap();
                (g.px.clone(), g.w, g.h, g.rad, g.high)
            } else {
                let Some(win) = self.get(id) else { continue };
                let (rad, high) = (win.radius(self.round()), win.layer() > 1);
                let Some((px, w, h)) = self.snapshot(id) else { continue };
                (Arc::new(px), w, h, rad, high)
            };
            let quad = anim::corners(w, h, &xf);
            let opacity = (gfx::g3d::clamp01(xf.opacity) * 65535.0) as u32;
            out.push(Card { px, w, h, quad, opacity, high, rad });
        }
        out
    }

    /// Draw a card on the screen whose upper left corner is at `origin` on the desktop.
    pub(crate) fn draw_card(c: &mut gfx::Canvas, k: &Card, dark: bool, origin: (i32, i32)) {
        if k.opacity == 0 {
            return;
        }
        let quad = k.quad.map(|(x, y)| (x - origin.0 as f32, y - origin.1 as f32));
        let bb = anim::bbox(&quad, 0);
        let a = ((if dark { 150 } else { 64 }) * k.opacity / 65535) as u8;
        if a > 0 {
            c.shadow(bb, k.rad, SHADOW - 4, 8, color::alpha(color::BLACK, a));
        }
        gfx::g3d::textured_quad(c, &k.px, k.w, k.h, k.w, &quad, k.opacity);
    }

    /// Draw window `id` on a screen, clipped to `r` there. `force` draws it even when
    /// minimized (for animations); `shadow` enables the drop shadow.
    pub(crate) fn draw_window(&mut self, c: &mut gfx::Canvas, id: u32, r: &Rect, force: bool, shadow: bool, screen: usize) {
        let dark = self.dark;
        let s = &self.screens[screen];
        let on_screen = |r: Rect| r.offset(-s.rect.x, -s.rect.y);
        let Some(win) = self.get(id) else { return };
        if (win.minimized && !force) || !win.presented || on_screen(win.paint_rect()).intersect(r).is_empty() {
            return;
        }
        let focused = self.focus == Some(win.id);
        let (body, rad) = win.body(self.round());
        let (body, rect) = (on_screen(body), on_screen(win.rect));
        if win.flags & win::DESKTOP != 0 {
            let cl = on_screen(win.client());
            c.blit_blend(win.pixels(), cl.w, cl.h, win.stride, cl.x, cl.y);
            return;
        }
        if shadow && win.has_shadow() {
            let (size, alpha) = if focused { (SHADOW, if dark { 92 } else { 54 }) } else { (SHADOW - 8, if dark { 64 } else { 32 }) };
            let whole = c.clip();
            // What unfolds from the bar casts no shadow on it.
            if win.framed() || screen > 0 {
            } else if self.bar_is_at_top() && body.y == self.bar_height() {
                c.set_clip(Rect::new(0, body.y, self.w, self.h).intersect(&whole));
            } else if body.bottom() == self.h - self.bar_height() {
                c.set_clip(Rect::new(0, 0, self.w, body.bottom()).intersect(&whole));
            }
            let alpha = (alpha * self.host.setting(abi::config::SHADOWS) / 100).clamp(0, 255) as u8;
            c.shadow(body, rad, size, if focused { 8 } else { 4 }, color::alpha(color::BLACK, alpha));
            c.set_clip(whole);
        }
        let glass = win.flags & win::GLASS != 0;
        if glass {
            // What is out of the window has corners too, but nobody sees them.
            let (whole, clip) = (win.glass.map_or(body, |g| g.0.offset(rect.x, rect.y)), c.clip());
            c.set_clip(body.intersect(&clip));
            c.glass(whole, rad, &s.backdrop, 0);
            c.set_clip(clip);
        }
        let cl = rect;
        let vis = cl.intersect(r).intersect(&c.clip());
        if !vis.is_empty() {
            let px = win.pixels();
            let blend = glass || !win.framed();
            // A part of a window rounds its own corners.
            let crad = if win.glass.is_some() { 0 } else { rad.min(MAX_RADIUS as i32) };
            for y in vis.y..vis.bottom() {
                let sy = y - cl.y;
                let so = (sy * win.stride + (vis.x - cl.x)) as usize;
                let d = (y * c.stride + vis.x) as usize;
                let src = &px[so..so + vis.w as usize];
                let from_bottom = cl.bottom() - 1 - y;
                let from_top = y - cl.y;
                let corner_dy = if crad > 0 && from_bottom < crad {
                    Some(crad - from_bottom - 1)
                } else if crad > 0 && from_top < crad {
                    Some(crad - from_top - 1)
                } else {
                    None
                };
                // Keep what is under the corner pixels to anti-alias them.
                // Room for the largest corner radius used by any window (glass popups: 20).
                let mut under = [0u64; 2 * MAX_RADIUS];
                if corner_dy.is_some() {
                    for i in 0..crad as usize {
                        for (j, xx) in [cl.x + i as i32, cl.right() - 1 - i as i32].into_iter().enumerate() {
                            if xx >= vis.x && xx < vis.right() {
                                under[i * 2 + j] = c.buf[(y * c.stride + xx) as usize];
                            }
                        }
                    }
                }
                let dst = &mut c.buf[d..d + vis.w as usize];
                if blend {
                    gfx::blend_row(dst, src)
                } else {
                    dst.copy_from_slice(src)
                }
                if let Some(dy) = corner_dy {
                    for i in 0..crad {
                        let cov = gfx::Canvas::corner_cov(crad - i - 1, dy, crad);
                        if cov == 65535 {
                            continue;
                        }
                        for (j, xx) in [cl.x + i, cl.right() - 1 - i].into_iter().enumerate() {
                            if xx < vis.x || xx >= vis.right() {
                                continue;
                            }
                            let k = (xx - vis.x) as usize;
                            dst[k] = color::mix(under[i as usize * 2 + j], dst[k], cov);
                        }
                    }
                }
            }
        }
    }

    pub(crate) fn compose(&mut self) {
        let t0 = self.host.now();
        let mut pixels = 0;
        let animated: Vec<u32> = self.anims.iter().filter(|a| a.ghost.is_none()).map(|a| a.win).collect();
        let ids_low: Vec<u32> = self.windows.iter().filter(|x| x.layer() < 2 && (self.lock.is_none()) && !animated.contains(&x.id)).map(|x| x.id).collect();
        let ids_high: Vec<u32> = self
            .windows
            .iter()
            .filter(|x| x.layer() > 1 && x.flags & win::ASK == 0 && (self.lock.is_none() || x.flags & win::LOCK != 0) && !animated.contains(&x.id))
            .map(|x| x.id)
            .collect();
        // Nothing covers a question, not even a window on its way.
        let questions: Vec<u32> = self.windows.iter().filter(|x| x.flags & win::ASK != 0 && self.lock.is_none()).map(|x| x.id).collect();
        let locked = self.lock.is_some();
        let round = self.round();
        let cards = if locked { Vec::new() } else { self.prepare_cards() };
        for si in 0..self.screens.len() {
            let damage = core::mem::take(&mut self.screens[si].damage);
            pixels += damage.iter().map(|r| r.w.max(0) as u64 * r.h.max(0) as u64).sum::<u64>();
            let Rect { x: sx, y: sy, w, h } = self.screens[si].rect;
            for area in &damage {
                // On this screen.
                let r = &area.offset(-sx, -sy);
                let mut back = core::mem::take(&mut self.screens[si].back);
                {
                    let mut c = gfx::Canvas::new(&mut back, w, h, w);
                    c.set_clip(*r);
                    let dragged = self.drag.map(|d| d.id);
                    // Start at the topmost window that hides this whole area:
                    // the wallpaper and the windows under it would be painted
                    // over anyway.
                    let first = ids_low.iter().rposition(|&id| Some(id) != dragged && self.get(id).is_some_and(|x| x.hides(area, round)));
                    if locked && self.host.setting(abi::config::LOCK_LOOK) == 0 {
                        c.glass(Rect::new(0, 0, w, h), 0, &self.screens[si].backdrop, 0);
                    } else if first.is_none() {
                        c.blit(&self.screens[si].wallpaper, w, h, w, 0, 0);
                    } else {
                        self.stats.occluded += 1;
                    }
                    for &id in &ids_low[first.unwrap_or(0)..] {
                        if Some(id) == dragged
                            && let Some(sr) = self.snap
                        {
                            let pr = Rect::new(sr.x - sx + 8, sr.y - sy + 8, sr.w - 16, sr.h - 16);
                            c.shadow(pr, 14, 18, 6, color::alpha(color::BLACK, 50));
                            c.glass(pr, 14, &self.screens[si].backdrop, color::alpha(self.accent, 70));
                            c.round_rect_outline(pr, 14, color::alpha(self.accent, 200));
                        }
                        self.draw_window(&mut c, id, r, false, true, si);
                    }
                    for card in cards.iter().filter(|k| !k.high) {
                        Self::draw_card(&mut c, card, self.dark, (sx, sy));
                    }
                    for &id in &ids_high {
                        self.draw_window(&mut c, id, r, false, true, si);
                    }
                    for card in cards.iter().filter(|k| k.high) {
                        Self::draw_card(&mut c, card, self.dark, (sx, sy));
                    }
                    self.draw_carried(&mut c, (sx, sy));
                    for &id in &questions {
                        self.draw_window(&mut c, id, r, false, true, si);
                    }
                    let mut covered = false;
                    if let Some(b) = self.boot.as_ref() {
                        let now = self.host.now();
                        if si == 0 {
                            b.draw(&mut c, &mut self.fonts, now);
                        } else {
                            // The other screens are dark meanwhile.
                            c.fill_rect(*r, color::alpha(color::BLACK, (b.alpha(now) * 255.0) as u8));
                        }
                        covered = b.alpha(now) >= 1.0;
                    }
                    if !covered && !self.hw_cursor && !self.cursor_rect().intersect(area).is_empty() {
                        let times = self.pointer_scale();
                        self.pointers.draw(&mut c, self.cx - sx, self.cy - sy, self.shape, times);
                    }
                }
                self.screens[si].back = back;
                let tp = self.host.now();
                let s = &mut self.screens[si];
                if self.shade == shade::NONE {
                    self.host.present(s.output, &s.back, w as usize, *r);
                } else {
                    s.shaded.resize(s.back.len(), 0);
                    for y in r.y..r.bottom() {
                        let row = (y * w + r.x) as usize..(y * w + r.right()) as usize;
                        for (to, from) in s.shaded[row.clone()].iter_mut().zip(&s.back[row]) {
                            *to = shade::shaded(*from, &self.shade);
                        }
                    }
                    self.host.present(s.output, &s.shaded, w as usize, *r);
                }
                self.stats.present_ns_total += self.host.now().saturating_sub(tp);
            }
        }
        let tf = self.host.now();
        self.host.flush();
        self.stats.flush_ns_total += self.host.now().saturating_sub(tf);
        self.frames += 1;
        let dt = self.host.now().saturating_sub(t0);
        let s = &mut self.stats;
        s.frames += 1;
        s.compose_ns_total = s.compose_ns_total.saturating_add(dt);
        s.compose_ns_max = s.compose_ns_max.max(dt);
        s.compose_ns_last = dt;
        s.pixels = s.pixels.saturating_add(pixels);
    }
}

/// A picture no larger than `mw` x `mh` (bilinear, in halving steps plus one
/// final step so no source pixel is skipped).
pub fn shrink(px: Vec<Px>, w: i32, h: i32, mw: i32, mh: i32) -> (Vec<Px>, i32, i32) {
    let (mut px, mut w, mut h) = (px, w, h);
    while w > mw || h > mh {
        let f = (mw as f32 / w as f32).min(mh as f32 / h as f32).max(0.5);
        let (nw, nh) = (((w as f32 * f) as i32).max(1), ((h as f32 * f) as i32).max(1));
        let mut out = alloc::vec![0 as Px; (nw * nh) as usize];
        gfx::Canvas::new(&mut out, nw, nh, nw).blit_scaled(&px, w, h, Rect::new(0, 0, nw, nh), false);
        (px, w, h) = (out, nw, nh);
    }
    (px, w, h)
}
