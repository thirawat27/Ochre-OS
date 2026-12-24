//! What `ochre.window` keeps: the window and its controls as the program described them. The
//! program changes them on its own thread, and `view.rs` draws them on the main one.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Mistakes of the program, as BASIC counts them.
pub const ILLEGAL: i32 = 5;
/// The number that stands for the window itself.
pub const CLOSED: i32 = -1;
/// Containers inside each other.
const DEEPEST: usize = 32;
/// Controls of a window.
const MOST: usize = 20_000;
/// Items of a list.
const MOST_ITEMS: usize = 200_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Line,
    Password,
    Lines,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Page,
    Row,
    Group,
    Heading,
    Note,
    Space(f32),
    Line,
    Label,
    Button { main: bool },
    Field(Field),
    Number,
    CheckBox,
    Switch,
    Slider,
    Choice,
    List,
    Picture,
    Progress,
    Menu,
    Timer,
}

impl Kind {
    fn is_container(self) -> bool {
        matches!(self, Kind::Page | Kind::Row | Kind::Group)
    }

    fn has_items(self) -> bool {
        matches!(self, Kind::Choice | Kind::List | Kind::Menu)
    }

    fn is_switch(self) -> bool {
        matches!(self, Kind::CheckBox | Kind::Switch)
    }

    fn has_number(self) -> bool {
        matches!(self, Kind::Number | Kind::Slider | Kind::Progress | Kind::Timer) || self.is_switch() || self.has_items()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Style {
    pub size: f32,
    pub bold: bool,
    /// 0xAARRGGBB; 0 for the usual one.
    pub color: u32,
}

#[derive(Clone, Debug)]
pub struct Control {
    pub kind: Kind,
    pub parent: i32,
    /// What is on it, its name or its title.
    pub label: String,
    /// What is typed into a field, or the file of a picture.
    pub text: String,
    pub value: f64,
    pub low: f64,
    pub high: f64,
    pub step: f64,
    pub items: Vec<String>,
    pub children: Vec<i32>,
    pub is_enabled: bool,
    pub is_shown: bool,
    /// 0 for the usual one.
    pub size: (f32, f32),
    pub place: Option<[f32; 4]>,
    pub style: Style,
    pub due: Option<Instant>,
}

impl Control {
    pub fn new(kind: Kind, label: &str) -> Self {
        Self {
            kind,
            parent: 0,
            label: label.into(),
            text: String::new(),
            value: 0.0,
            low: 0.0,
            high: 0.0,
            step: 0.0,
            items: Vec::new(),
            children: Vec::new(),
            is_enabled: true,
            is_shown: true,
            size: (0.0, 0.0),
            place: None,
            style: Style::default(),
            due: None,
        }
    }

    /// The chosen item, counted from 0.
    pub fn chosen(&self) -> Option<usize> {
        (self.value as usize).checked_sub(1).filter(|i| *i < self.items.len())
    }

    /// A value that this control can have.
    fn fit(&self, v: f64) -> f64 {
        let v = if v.is_finite() { v } else { 0.0 };
        match self.kind {
            Kind::Number | Kind::Slider => v.clamp(self.low, self.high),
            Kind::Progress => v.min(100.0),
            Kind::Timer => v.clamp(0.0, 1e9),
            k if k.is_switch() => f64::from(u8::from(v != 0.0)),
            k if k.has_items() => (v as i64).clamp(0, self.items.len() as i64) as f64,
            _ => 0.0,
        }
    }
}

/// The window as it opens.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Settings {
    pub title: String,
    pub size: (f32, f32),
    pub is_resizable: bool,
}

#[derive(Default)]
pub struct Panel {
    /// The window that the program described, until it is closed.
    pub settings: Option<Settings>,
    /// It is on the screen.
    pub is_open: bool,
    /// The program wants it closed.
    pub is_closing: bool,
    pub controls: BTreeMap<i32, Control>,
    pub pages: Vec<i32>,
    pub page: i32,
    pub has_tabs: bool,
    pub focus: Option<i32>,
    pub toasts: Vec<String>,
    last: i32,
    /// Where new controls go: the page, and the rows and groups that are not ended.
    open: Vec<i32>,
    events: VecDeque<(i32, &'static str)>,
    event: &'static str,
}

pub type Done<T> = Result<T, i32>;

impl Panel {
    pub fn describe(&mut self, title: &str, size: (f64, f64), is_resizable: bool) -> Done<()> {
        if self.settings.is_some() {
            return Err(ILLEGAL);
        }
        let side = |v: f64, usual: f32| if v > 0.0 { v.clamp(120.0, 4000.0) as f32 } else { usual };
        let last = self.last;
        *self = Self {
            settings: Some(Settings { title: title.into(), size: (side(size.0, 480.0), side(size.1, 360.0)), is_resizable }),
            has_tabs: true,
            last,
            ..Self::default()
        };
        // Everything before the first page of the program stands on this one.
        let first = self.add(Control::new(Kind::Page, ""))?;
        self.page = first;
        Ok(())
    }

    pub fn get(&self, id: i32) -> Done<&Control> {
        self.controls.get(&id).ok_or(ILLEGAL)
    }

    pub fn change(&mut self, id: i32) -> Done<&mut Control> {
        self.controls.get_mut(&id).ok_or(ILLEGAL)
    }

    pub fn add(&mut self, mut c: Control) -> Done<i32> {
        if self.settings.is_none() || self.controls.len() >= MOST {
            return Err(ILLEGAL);
        }
        self.last += 1;
        let id = self.last;
        if c.kind == Kind::Page {
            // The first page has no name until the program makes one, and it may be empty then.
            if let [first] = self.pages[..]
                && !c.label.is_empty()
                && self.get(first).is_ok_and(|p| p.label.is_empty() && p.children.is_empty())
            {
                self.last -= 1;
                self.change(first)?.label = c.label;
                self.open = vec![first];
                return Ok(first);
            }
            self.pages.push(id);
            self.open = vec![id];
        } else {
            let parent = *self.open.last().ok_or(ILLEGAL)?;
            if c.kind.is_container() {
                if self.open.len() >= DEEPEST {
                    return Err(ILLEGAL);
                }
                self.open.push(id);
            }
            c.parent = parent;
            self.change(parent)?.children.push(id);
        }
        c.value = c.fit(c.value);
        c.due = due(&c);
        self.controls.insert(id, c);
        Ok(id)
    }

    /// Ends the row or the group that began last.
    pub fn end(&mut self) -> Done<()> {
        if self.open.len() < 2 {
            return Err(ILLEGAL);
        }
        self.open.pop();
        Ok(())
    }

    pub fn show_page(&mut self, id: i32) -> Done<()> {
        if !self.pages.contains(&id) {
            return Err(ILLEGAL);
        }
        self.page = id;
        Ok(())
    }

    pub fn text(&self, id: i32) -> Done<String> {
        let c = self.get(id)?;
        Ok(match c.kind {
            Kind::Field(_) | Kind::Picture => c.text.clone(),
            k if k.has_items() => c.chosen().map(|i| c.items[i].clone()).unwrap_or_default(),
            _ => c.label.clone(),
        })
    }

    pub fn set_text(&mut self, id: i32, text: &str) -> Done<()> {
        let c = self.change(id)?;
        match c.kind {
            Kind::Field(Field::Lines) | Kind::Picture => c.text = text.into(),
            Kind::Field(_) => c.text = text.lines().next().unwrap_or_default().into(),
            // One that is not there chooses nothing.
            k if k.has_items() => c.value = c.items.iter().position(|i| i == text).map_or(0.0, |i| i as f64 + 1.0),
            _ => c.label = text.into(),
        }
        Ok(())
    }

    pub fn value(&self, id: i32) -> Done<f64> {
        let c = self.get(id)?;
        match c.kind {
            // Yes is -1 in BASIC.
            k if k.is_switch() => Ok(-c.value),
            k if k.has_number() => Ok(c.value),
            _ => Err(ILLEGAL),
        }
    }

    pub fn set_value(&mut self, id: i32, v: f64) -> Done<()> {
        let c = self.change(id)?;
        if !c.kind.has_number() {
            return Err(ILLEGAL);
        }
        c.value = c.fit(v);
        c.due = due(c);
        Ok(())
    }

    pub fn items(&self, id: i32) -> Done<String> {
        let c = self.get(id)?;
        if c.kind.has_items() { Ok(c.items.join("\n")) } else { Err(ILLEGAL) }
    }

    pub fn set_items(&mut self, id: i32, items: &str) -> Done<()> {
        let c = self.change(id)?;
        if !c.kind.has_items() {
            return Err(ILLEGAL);
        }
        let chosen = c.chosen().map(|i| c.items[i].clone());
        c.items = items_of(items);
        c.value = chosen.and_then(|t| c.items.iter().position(|i| *i == t)).map_or(0.0, |i| i as f64 + 1.0);
        Ok(())
    }

    pub fn add_item(&mut self, id: i32, item: &str) -> Done<()> {
        let c = self.change(id)?;
        if !c.kind.has_items() || c.items.len() >= MOST_ITEMS {
            return Err(ILLEGAL);
        }
        c.items.push(item.replace('\n', " "));
        Ok(())
    }

    /// Takes a control away, with what is in it.
    pub fn remove(&mut self, id: i32) -> Done<()> {
        let c = self.get(id)?;
        if c.kind == Kind::Page && self.pages.len() < 2 {
            return Err(ILLEGAL);
        }
        let parent = c.parent;
        if let Ok(p) = self.change(parent) {
            p.children.retain(|c| *c != id);
        }
        self.pages.retain(|p| *p != id);
        if self.page == id {
            self.page = self.pages[0];
        }
        let mut gone = vec![id];
        while let Some(id) = gone.pop() {
            gone.extend(self.controls.remove(&id).map(|c| c.children).unwrap_or_default());
            self.events.retain(|e| e.0 != id);
        }
        // What is made next needs a place.
        self.open.retain(|o| self.controls.contains_key(o));
        if self.open.is_empty() {
            self.open.push(self.page);
        }
        Ok(())
    }

    // ---- what the user does -------------------------------------------------------------------

    pub fn happened(&mut self, id: i32, what: &'static str) {
        // Of several changes only the last one counts.
        if what != "change" || self.events.back() != Some(&(id, what)) {
            self.events.push_back((id, what));
        }
    }

    /// The window is gone from the screen. `by_user`: the program did not ask for it.
    pub fn ended(&mut self, by_user: bool) {
        self.is_open = false;
        self.is_closing = false;
        self.settings = None;
        if by_user {
            self.happened(CLOSED, "close");
        }
    }

    /// The next event. `Err`: until when to wait for one, if a timer runs.
    fn take(&mut self, now: Instant) -> Result<i32, Option<Instant>> {
        let next = self.events.pop_front().or_else(|| {
            let (id, c) = self.controls.iter_mut().filter(|(_, c)| c.due.is_some_and(|d| d <= now)).min_by_key(|(_, c)| c.due)?;
            // One that the program was too slow for is not caught up.
            c.due = Some(now + Duration::from_secs_f64(c.value));
            Some((*id, "timer"))
        });
        if let Some((id, what)) = next {
            self.event = what;
            return Ok(id);
        }
        if self.settings.is_none() {
            self.event = "close";
            return Ok(CLOSED);
        }
        Err(self.controls.values().filter_map(|c| c.due).min())
    }

    pub fn event(&self) -> &'static str {
        self.event
    }
}

fn due(c: &Control) -> Option<Instant> {
    (c.kind == Kind::Timer && c.value > 0.0).then(|| Instant::now() + Duration::from_secs_f64(c.value.max(0.001)))
}

pub fn items_of(text: &str) -> Vec<String> {
    text.lines().take(MOST_ITEMS).map(str::to_owned).collect()
}

static PANEL: Mutex<Option<Panel>> = Mutex::new(None);
static HAPPENED: Condvar = Condvar::new();

/// Works with the window. Only for a moment: the program or the window waits meanwhile.
pub fn with<T>(f: impl FnOnce(&mut Panel) -> T) -> T {
    let mut p: MutexGuard<'_, Option<Panel>> = PANEL.lock().unwrap_or_else(|e| e.into_inner());
    f(p.get_or_insert_default())
}

/// Wakes the program if it waits.
pub fn wake() {
    HAPPENED.notify_all();
}

/// Waits until the window is gone from the screen.
pub fn wait_until_closed() {
    let mut p = PANEL.lock().unwrap_or_else(|e| e.into_inner());
    while p.as_ref().is_some_and(|p| p.is_open) {
        p = HAPPENED.wait(p).unwrap_or_else(|e| e.into_inner());
    }
}

/// Waits for an event, at most until `end`, and gives its control; 0 if nothing happened.
pub fn wait(end: Option<Instant>) -> i32 {
    let mut p = PANEL.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        let now = Instant::now();
        let timer = match p.get_or_insert_default().take(now) {
            Ok(id) => return id,
            Err(t) => t,
        };
        if end.is_some_and(|e| e <= now) {
            return 0;
        }
        p = match [timer, end].into_iter().flatten().min() {
            Some(until) => HAPPENED.wait_timeout(p, until.saturating_duration_since(now)).map_or_else(|e| e.into_inner().0, |r| r.0),
            None => HAPPENED.wait(p).unwrap_or_else(|e| e.into_inner()),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open() -> Panel {
        let mut p = Panel::default();
        p.describe("T", (0.0, 0.0), true).unwrap();
        p
    }

    fn with_items(kind: Kind, items: &str, chosen: f64) -> Control {
        Control { items: items_of(items), value: chosen, ..Control::new(kind, "") }
    }

    #[test]
    fn a_window_is_described_first() {
        let mut p = Panel::default();
        assert_eq!(p.add(Control::new(Kind::Label, "a")), Err(ILLEGAL));
        p.describe("T", (0.0, 9000.0), false).unwrap();
        assert_eq!(p.settings, Some(Settings { title: "T".into(), size: (480.0, 4000.0), is_resizable: false }));
        assert_eq!(p.describe("again", (0.0, 0.0), true), Err(ILLEGAL));
    }

    #[test]
    fn rows_and_groups_hold_what_comes_after() {
        let mut p = open();
        let row = p.add(Control::new(Kind::Row, "")).unwrap();
        let a = p.add(Control::new(Kind::Label, "a")).unwrap();
        p.end().unwrap();
        let b = p.add(Control::new(Kind::Label, "b")).unwrap();
        assert_eq!(p.end(), Err(ILLEGAL));
        assert_eq!(p.controls[&row].children, [a]);
        assert_eq!(p.controls[&p.page].children, [row, b]);
        p.remove(row).unwrap();
        assert_eq!(p.text(a), Err(ILLEGAL));
        assert_eq!(p.controls[&p.page].children, [b]);
    }

    #[test]
    fn the_first_page_takes_the_first_name() {
        let mut p = open();
        let one = p.add(Control::new(Kind::Page, "One")).unwrap();
        let two = p.add(Control::new(Kind::Page, "Two")).unwrap();
        assert_eq!(p.pages, [one, two]);
        assert_eq!(p.page, one);
        p.show_page(two).unwrap();
        assert_eq!(p.show_page(99), Err(ILLEGAL));
        p.remove(two).unwrap();
        assert_eq!((p.page, p.remove(one)), (one, Err(ILLEGAL)));
    }

    #[test]
    fn values_stay_in_their_range() {
        let mut p = open();
        let n = p.add(Control { low: 1.0, high: 5.0, value: 9.0, ..Control::new(Kind::Number, "n") }).unwrap();
        assert_eq!(p.value(n), Ok(5.0));
        p.set_value(n, f64::NAN).unwrap();
        assert_eq!(p.value(n), Ok(1.0));
        let c = p.add(Control { value: -1.0, ..Control::new(Kind::CheckBox, "c") }).unwrap();
        assert_eq!(p.value(c), Ok(-1.0));
        let l = p.add(Control::new(Kind::Label, "l")).unwrap();
        assert_eq!((p.value(l), p.set_value(l, 1.0)), (Err(ILLEGAL), Err(ILLEGAL)));
    }

    #[test]
    fn what_was_chosen_stays() {
        let mut p = open();
        let l = p.add(with_items(Kind::List, "a\nb\nc", 2.0)).unwrap();
        assert_eq!((p.text(l), p.value(l)), (Ok("b".into()), Ok(2.0)));
        p.set_items(l, "x\ny\nb").unwrap();
        assert_eq!(p.value(l), Ok(3.0));
        p.add_item(l, "z").unwrap();
        p.set_text(l, "z").unwrap();
        assert_eq!((p.value(l), p.items(l)), (Ok(4.0), Ok("x\ny\nb\nz".into())));
        p.set_items(l, "").unwrap();
        assert_eq!((p.value(l), p.text(l)), (Ok(0.0), Ok(String::new())));
    }

    #[test]
    fn events_come_in_order() {
        let now = Instant::now();
        let mut p = open();
        assert_eq!(p.take(now), Err(None));
        p.happened(5, "change");
        p.happened(5, "change");
        p.happened(6, "click");
        assert_eq!((p.take(now), p.event()), (Ok(5), "change"));
        assert_eq!((p.take(now), p.event()), (Ok(6), "click"));
        p.ended(true);
        assert_eq!((p.take(now), p.event()), (Ok(CLOSED), "close"));
        assert_eq!(p.take(now), Ok(CLOSED));
        assert!(p.describe("again", (0.0, 0.0), true).is_ok());
        assert_eq!(p.take(now), Err(None));
    }

    #[test]
    fn a_timer_comes_again() {
        let mut p = open();
        let t = p.add(Control { value: 10.0, ..Control::new(Kind::Timer, "") }).unwrap();
        let later = Instant::now() + Duration::from_secs(35);
        assert!(matches!(p.take(Instant::now()), Err(Some(_))));
        assert_eq!((p.take(later), p.event()), (Ok(t), "timer"));
        assert_eq!(p.take(later), Err(Some(later + Duration::from_secs(10))));
        p.set_value(t, 0.0).unwrap();
        assert_eq!(p.take(later), Err(None));
    }
}
