//! Calculator: mouse or keyboard, memory, Ctrl+C / Ctrl+V.

use alovira::access::{AccessNode, Role};
use alovira::prelude::*;
use alovira::{Command, Key, icons, kit};

#[derive(Clone, Copy, PartialEq, Debug)]
enum Op {
    Add,
    Sub,
    Mul,
    Div,
}

#[derive(Default)]
struct Calc {
    display: String,
    acc: Option<f64>,
    op: Option<Op>,
    fresh: bool,
    expr: String,
    memory: f64,
    error: bool,
    last: Option<(Op, f64)>,
}

const KEYS: [&str; 24] = ["%", "CE", "C", "⌫", "1/x", "x²", "√", "÷", "7", "8", "9", "×", "4", "5", "6", "−", "1", "2", "3", "+", "±", "0", ".", "="];

fn fmt(v: f64) -> String {
    if v.is_nan() || v.is_infinite() {
        return String::from("Error");
    }
    if v == 0.0 {
        return String::from("0");
    }
    let a = if v < 0.0 { -v } else { v };
    if !(1e-9..1e15).contains(&a) {
        // scientific
        let mut e = 0i32;
        let mut m = a;
        while m >= 10.0 {
            m /= 10.0;
            e += 1;
        }
        while m < 1.0 {
            m *= 10.0;
            e -= 1;
        }
        let s = trim(format!("{:.10}", m));
        return format!("{}{}e{}", if v < 0.0 { "-" } else { "" }, s, e);
    }
    let s = trim(format!("{:.12}", v));
    // limit total significant digits to 15
    if s.len() > 17 { trim(format!("{:.6}", v)) } else { s }
}

fn trim(mut s: String) -> String {
    if s.contains('.') {
        while s.ends_with('0') {
            s.pop();
        }
        if s.ends_with('.') {
            s.pop();
        }
    }
    s
}

fn sym(o: Op) -> &'static str {
    match o {
        Op::Add => "+",
        Op::Sub => "−",
        Op::Mul => "×",
        Op::Div => "÷",
    }
}

fn apply(a: f64, op: Op, b: f64) -> f64 {
    match op {
        Op::Add => a + b,
        Op::Sub => a - b,
        Op::Mul => a * b,
        Op::Div => {
            if b == 0.0 {
                f64::NAN
            } else {
                a / b
            }
        }
    }
}

impl Calc {
    fn value(&self) -> f64 {
        self.display.parse().unwrap_or(0.0)
    }
    fn set(&mut self, v: f64) {
        self.display = fmt(v);
        self.error = v.is_nan() || v.is_infinite();
    }
    fn digit(&mut self, d: &str) {
        if self.error {
            self.clear();
        }
        if self.fresh {
            self.display = String::from("0");
            self.fresh = false;
        }
        if d == "." {
            if !self.display.contains('.') {
                self.display.push('.');
            }
            return;
        }
        if self.display.len() >= 16 {
            return;
        }
        if self.display == "0" {
            self.display = d.to_string();
        } else if self.display == "-0" {
            self.display = format!("-{}", d);
        } else {
            self.display.push_str(d);
        }
    }
    fn operator(&mut self, op: Op) {
        if self.error {
            return;
        }
        let v = self.value();
        match (self.acc, self.op, self.fresh) {
            (Some(a), Some(o), false) => {
                let r = apply(a, o, v);
                self.set(r);
                self.acc = Some(r);
            }
            (Some(_), Some(_), true) => {}
            _ => self.acc = Some(v),
        }
        self.op = Some(op);
        self.fresh = true;
        self.expr = format!("{} {}", fmt(self.acc.unwrap_or(v)), sym(op));
    }
    fn equals(&mut self) {
        if self.error {
            return;
        }
        let v = self.value();
        match (self.acc, self.op) {
            (Some(a), Some(o)) => {
                let r = apply(a, o, v);
                self.expr = format!("{} {} {} =", fmt(a), sym(o), fmt(v));
                self.last = Some((o, v));
                self.set(r);
            }
            _ => {
                if let Some((o, b)) = self.last {
                    let r = apply(v, o, b);
                    self.expr = format!("{} {} {} =", fmt(v), sym(o), fmt(b));
                    self.set(r);
                } else {
                    self.expr = format!("{} =", fmt(v));
                }
            }
        }
        self.acc = None;
        self.op = None;
        self.fresh = true;
    }
    fn clear(&mut self) {
        self.display = String::from("0");
        self.acc = None;
        self.op = None;
        self.fresh = false;
        self.expr.clear();
        self.error = false;
        self.last = None;
    }
    fn press(&mut self, k: &str) {
        match k {
            "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "." => self.digit(k),
            "+" => self.operator(Op::Add),
            "−" => self.operator(Op::Sub),
            "×" => self.operator(Op::Mul),
            "÷" => self.operator(Op::Div),
            "=" => self.equals(),
            "C" => self.clear(),
            "CE" => {
                self.display = String::from("0");
                self.error = false;
            }
            "⌫" => {
                if !self.fresh && !self.error {
                    self.display.pop();
                    if self.display.is_empty() || self.display == "-" {
                        self.display = String::from("0");
                    }
                }
            }
            "±" => {
                if self.display.starts_with('-') {
                    self.display.remove(0);
                } else if self.display != "0" {
                    self.display.insert(0, '-');
                }
            }
            "%" => {
                let v = self.value();
                let r = match (self.acc, self.op) {
                    (Some(a), Some(Op::Add | Op::Sub)) => a * v / 100.0,
                    _ => v / 100.0,
                };
                self.set(r);
                self.fresh = true;
            }
            "1/x" => {
                let v = self.value();
                self.expr = format!("1/({})", fmt(v));
                self.set(if v == 0.0 { f64::NAN } else { 1.0 / v });
                self.fresh = true;
            }
            "x²" => {
                let v = self.value();
                self.expr = format!("sqr({})", fmt(v));
                self.set(v * v);
                self.fresh = true;
            }
            "√" => {
                let v = self.value();
                self.expr = format!("√({})", fmt(v));
                self.set(v.sqrt());
                self.fresh = true;
            }
            "MC" => self.memory = 0.0,
            "MR" => {
                self.set(self.memory);
                self.fresh = true;
            }
            "M+" => self.memory += self.value(),
            "M−" => self.memory -= self.value(),
            "MS" => self.memory = self.value(),
            _ => {}
        }
    }
}

const MEMORY: [&str; 5] = ["MC", "MR", "M+", "M−", "MS"];

/// The key of the calculator for one of the keyboard.
fn key_name(k: Key) -> Option<&'static str> {
    Some(match k {
        Key::Enter => "=",
        Key::Backspace => "⌫",
        Key::Escape => "C",
        Key::Delete => "CE",
        Key::Char('-') => "−",
        Key::Char('*' | 'x') => "×",
        Key::Char('/') => "÷",
        Key::Char(',') => ".",
        Key::Char(c) => return KEYS.into_iter().find(|k| k.chars().eq([c])),
        _ => return None,
    })
}

impl Program for Calc {
    fn ui(&mut self, ui: &mut Ui) {
        if ui.ctx.input.take_shortcut('c') {
            ui.ctx.command(Command::Copy(self.display.clone()));
        }
        if let Some(text) = ui.ctx.input.paste.take() {
            let text = text.trim().replace(',', "");
            if text.parse::<f64>().is_ok() {
                self.display = text;
                self.fresh = false;
            }
        }
        for k in ui.ctx.input.take_keys() {
            if let Some(name) = key_name(k) {
                self.press(name);
            }
        }
        ui.padded(12.0, |ui| {
            self.screen(ui);
            ui.space(10.0);
            let gap = 6.0;
            let width = (ui.available_width() - 4.0 * gap) / 5.0;
            ui.grid(5, gap, |ui, i| {
                if ui.add(Button::new(MEMORY[i]).small().plain().width(width)).clicked {
                    self.press(MEMORY[i]);
                }
            });
            let width = (ui.available_width() - 3.0 * gap) / 4.0;
            // Six rows share what is left.
            let height = ((ui.available_height() - 5.0 * ui.spacing) / 6.0).floor().max(24.0);
            for row in KEYS.chunks(4) {
                ui.grid(4, gap, |ui, i| {
                    let name = row[i];
                    let waits = self.fresh && self.op.is_some_and(|o| sym(o) == name);
                    if key(ui, name, vec2(width, height), waits) {
                        self.press(name);
                    }
                });
            }
        });
    }
}

/// One key. What it does shows in its ground: white for the numbers, the accent for the sums, and
/// quiet for all others. `waits` marks the sum that wants its second number.
fn key(ui: &mut Ui, name: &'static str, size: Vec2, waits: bool) -> bool {
    let id = ui.name(("key", name));
    let r = ui.allocate_response(id, size, Sense::Click);
    ui.focusable(&r);
    if r.hovered {
        ui.ctx.set_cursor(Cursor::Hand);
    }
    let round = ui.ctx.theme.corners(14.0, r.rect.size());
    let (s, accent) = (ui.surface, ui.ctx.theme.accent);
    let number = name == "." || name == "±" || name.bytes().all(|b| b.is_ascii_digit());
    let sum = matches!(name, "÷" | "×" | "−" | "+");
    let ink = if number {
        kit::plate(ui, r.rect, 14.0);
        s.text()
    } else if name == "=" || waits {
        ui.painter().fill(r.rect, round, accent);
        accent.contrasting()
    } else if sum {
        ui.painter().fill(r.rect, round, accent.alpha(0.16));
        accent.lerp(s.text(), 0.25)
    } else {
        ui.painter().fill(r.rect, round, s.fill());
        s.text()
    };
    if r.held || r.hovered {
        ui.painter().fill(r.rect, round, s.fill().fade(if r.held { 1.4 } else { 0.7 }));
    }
    if name == "⌫" {
        ui.painter().icon(r.rect.center(), 20.0, icons::BACKSPACE, ink);
    } else {
        let style = TextStyle::new(if number || sum || name == "=" { 19.0 } else { 15.0 }).weight(Weight::Semibold);
        let text = ui.layout_text(name, &style, None);
        ui.painter().text(r.rect.center() - text.size * 0.5, &text, ink);
    }
    ui.focus_ring(id, r.rect, round);
    ui.describe(|| AccessNode::new(id, Role::Button, r.rect, name).selected(waits));
    r.clicked
}

impl Calc {
    /// What was typed so far and the number, as large as it fits.
    fn screen(&self, ui: &mut Ui) {
        let place = ui.allocate(vec2(ui.available_width(), 92.0));
        let (ink, faint, accent) = (ui.surface.text(), ui.surface.secondary(), ui.ctx.theme.accent);
        let small = TextStyle::new(13.0);
        let sum = ui.layout_text(&self.expr, &small, None);
        ui.painter().text(vec2(place.max.x - sum.size.x - 6.0, place.min.y + 6.0), &sum, faint);
        if self.memory != 0.0 {
            let m = ui.layout_text("M", &small, None);
            ui.painter().text(vec2(place.min.x + 6.0, place.min.y + 6.0), &m, accent);
        }
        let number = ui.layout_text(&self.display, &TextStyle::new(44.0).weight(Weight::Bold), None);
        let scale = ((place.width() - 12.0) / number.size.x.max(1.0)).min(1.0);
        let at = vec2(place.max.x - 6.0 - number.size.x * scale, place.max.y - 4.0 - number.size.y * (0.5 + 0.5 * scale));
        ui.painter().text_scaled(at, &number, ink, scale);
    }
}

pub fn main() {
    App::new("Calculator").size(340.0, 476.0).fixed_size().run_program(Calc { display: "0".into(), ..Calc::default() });
}
