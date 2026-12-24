//! Whole frames made by the widgets of Alovira.

use alovira_core::context::Viewport;
use alovira_core::input::{Event, Key};
use alovira_core::{Color, Context, Paint, TextEngine, Ui, vec2};
use alovira_soft::{Area, Renderer};
use alovira_widgets::Widgets;

const FONTS: [&str; 2] = ["NotoSans-Regular.ttf", "NotoSansThai-Regular.ttf"];

fn engine() -> TextEngine {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../assets/fonts/");
    TextEngine::from_fonts(FONTS.map(|f| std::fs::read(format!("{folder}{f}")).unwrap()))
}

#[derive(Default)]
struct State {
    name: String,
    volume: f32,
    on: bool,
    pressed: u32,
}

fn describe(ui: &mut Ui, s: &mut State) {
    let all = ui.area();
    ui.painter().fill(all, 0.0, Paint::diagonal(Color::hex(0xf2a65a), Color::hex(0x1d3557)));
    ui.padded(20.0, |ui| {
        ui.heading("Ochre สวัสดี");
        ui.text_field("Name", &mut s.name);
        ui.slider("Volume", &mut s.volume, 0.0..=1.0);
        ui.toggle("Wi-Fi", &mut s.on);
        ui.glass_card(alovira_core::Material::REGULAR, |ui: &mut Ui| ui.label("ที่นี่มีกระจก"));
        if ui.prominent_button("Save").clicked() {
            s.pressed += 1;
            ui.toast("Saved");
        }
    });
}

/// Copies the painted areas into a picture.
fn show_in(to: &mut [u32], width: usize) -> impl FnMut(Area, &mut dyn Iterator<Item = &[u32]>) {
    move |a, rows| {
        let mut y = a.y0 as usize;
        for row in rows {
            to[y * width + a.x0 as usize..][..a.width()].copy_from_slice(row);
            y += 1;
        }
        assert_eq!(y, a.y1 as usize);
    }
}

struct Machine {
    ctx: Context,
    renderer: Renderer,
    /// What the renderer has shown so far.
    screen: Vec<u32>,
    state: State,
    time: f64,
    size: (f32, f32),
}

impl Machine {
    fn new() -> Self {
        Self { ctx: Context::new(engine()), renderer: Renderer::new(), screen: Vec::new(), state: State::default(), time: 0.0, size: (420.0, 380.0) }
    }

    fn step(&mut self, events: impl IntoIterator<Item = Event>) -> Vec<Area> {
        self.time += 1.0 / 60.0;
        let viewport = Viewport { size: vec2(self.size.0, self.size.1), pixels_per_point: 1.0 };
        let state = &mut self.state;
        let out = self.ctx.run(viewport, self.time, events, |ctx| alovira_widgets::run(ctx, |ui| describe(ui, state)));
        out.commands.iter().for_each(|c| _ = self.renderer.apply(c));
        let (width, pixels) = (self.size.0 as usize, self.size.0 as usize * self.size.1 as usize);
        // Another size paints everything, which the comparison would notice.
        self.screen.resize(pixels, 0);
        let areas = self.renderer.render(viewport, &out, &mut self.ctx.text, show_in(&mut self.screen, width));
        // The same frame from nothing has to look the same.
        let mut fresh = Renderer::new();
        let mut whole = vec![0; pixels];
        fresh.render(viewport, &out, &mut self.ctx.text, show_in(&mut whole, width));
        let far = |(a, b): (&u32, &u32)| (0..4).map(|i| (a >> (8 * i) & 255).abs_diff(b >> (8 * i) & 255)).max().unwrap();
        let worst = self.screen.iter().zip(&whole).map(far).max().unwrap_or(0);
        assert_eq!(worst, 0, "painting only what changed differs by {worst} at {:.2} s", self.time);
        self.renderer.hand_measurements(&mut self.ctx);
        areas
    }
}

#[test]
fn painting_what_changed_gives_the_whole_picture() {
    let mut m = Machine::new();
    (0..30).for_each(|_| _ = m.step([]));
    // Over the button, press it, and watch the toast come.
    for x in 0..8 {
        m.step([Event::PointerMoved(vec2(30.0 + 6.0 * x as f32, 60.0 + 36.0 * x as f32))]);
    }
    m.step([Event::PointerDown]);
    m.step([Event::PointerUp]);
    (0..40).for_each(|_| _ = m.step([]));
    m.step([Event::Key(Key::Tab)]);
    m.step([Event::Text("นก".into())]);
    (0..20).for_each(|_| _ = m.step([]));
}

#[test]
fn a_window_at_rest_paints_nothing() {
    let mut m = Machine::new();
    (0..120).for_each(|_| _ = m.step([]));
    assert_eq!(m.step([]), []);
    assert!(alovira_soft::holds_memory());
    alovira_soft::rest();
    assert!(!alovira_soft::holds_memory());
    // It goes on from what was painted before.
    assert_eq!(m.step([]), []);
    m.step([Event::Key(Key::Tab)]);
}

#[test]
fn a_new_size_paints_everything() {
    let mut m = Machine::new();
    m.step([]);
    m.size = (300.0, 200.0);
    assert_eq!(m.step([]), [Area::new(0, 0, 300, 200)]);
    m.size = (0.0, 0.0);
    assert_eq!(m.step([]), []);
}
