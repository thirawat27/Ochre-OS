//! Runs programs made with [Alovira](https://github.com/thirawat27/Alovira) in the windows of
//! Ochre. It takes the place of `alovira-shell`, which needs winit and a graphics card, and has
//! the same names, so a program looks like any other one:
//!
//! ```ignore
//! use alovira::prelude::*; // alovira = { package = "alovira-ochre", ... }
//!
//! fn main() {
//!     let mut volume = 0.6;
//!     App::new("Hello").size(420.0, 300.0).run(move |ui: &mut Ui| {
//!         ui.slider("Volume", &mut volume, 0.0..=1.0);
//!     });
//! }
//! ```

#[cfg(target_os = "ochre")]
mod card;
mod events;
mod field;
mod frame;
mod look;
mod painter;
mod pixels;

mod dialog;
mod host;
mod lang;
mod pictures;
pub mod sound;

pub mod apps;
pub mod drag;
pub mod files;
pub mod kit;
pub mod programs;
pub mod startup;
pub mod wizard;

/// Events of the system, for [`Program::system_event`].
pub use abi;
pub use alovira_core::context::{Command, FileChoice, FileDialog};
pub use alovira_core::input::{Key, Modifiers};
pub use alovira_core::*;
pub use alovira_icons as icons;
pub use alovira_widgets::*;
pub use look::{ACCENTS, theme_of};

pub use field::choose_all;
pub use host::{App, close_window, handle, handle_of, open_help, redraw, waker};
pub use lang::{add_words, is_thai, reload as reload_language, tr};
pub use sound::Ringing;

/// The font file of the user (`abi::config::FONT` 2).
pub const OWN_FONT: &str = "/home/font.ttf";
pub use pictures::{Picture, WALLPAPERS, decode, forget_icon, is_icon, program_icon, wallpaper};

/// A program with a user interface. Any function that takes a [`Ui`] is one.
pub trait Program {
    /// Describes the whole window. Runs for every frame. With more than one window it runs for
    /// each, and [`Context::window`] tells which one it is.
    fn ui(&mut self, ui: &mut Ui);

    /// Describes what the title bar of the window holds, in a row between the title and the
    /// buttons: what the program does most. Where it has nothing to click, it moves the window.
    fn header(&mut self, _ui: &mut Ui) {}

    /// The color of the title bar, for a program whose header takes all of it: it then has neither
    /// the icon nor the title of the window.
    fn bar_color(&self, _theme: &Theme) -> Option<Color> {
        None
    }

    /// Runs once before the first frame, for example to upload images.
    fn setup(&mut self, _ctx: &mut Context) {}

    /// The user wants to close a window. Return `false` to keep it open.
    fn close_requested(&mut self, _ctx: &mut Context) -> bool {
        true
    }

    /// An event as the system sent it, before Alovira gets it: keys that Alovira does not know,
    /// the end of another program, changed settings. Return `true` to keep it to yourself. A
    /// frame follows in any case.
    fn system_event(&mut self, _ctx: &mut Context, _event: &abi::Event) -> bool {
        false
    }
}

impl<F: FnMut(&mut Ui)> Program for F {
    fn ui(&mut self, ui: &mut Ui) {
        self(ui);
    }
}

/// Everything most programs need.
pub mod prelude {
    pub use crate::Program;
    pub use crate::{App, tr};
    pub use alovira_core::{
        Align, Color, Context, Corners, Cursor, Easing, Finish, Icon, Id, ImageId, Insets, Length, Mark, Material, Motion, NewWindow, Paint, Rect, Response,
        Sense, Span, TextStyle, Theme, Track, Transform, Ui, Vec2, Weight, Widget, Words, rect, vec2,
    };
    pub use alovira_widgets::{
        Autocomplete, Avatar, Badge, Banner, Bubble, Button, CalendarNames, Chart, Chip, CodeField, ColorPicker, Column, ComboBox, CommandPalette, DataGrid,
        Date, DatePicker, DateRangePicker, Dock, DockArea, DragValue, Gauge, GridCell, GridEvent, Island, Markdown, MenuButton, MenuItem, MultiSelect, Nesting,
        NumberField, PaletteItem, Pane, Panel, Progress, RangeSlider, Rating, ResponseExt, RichText, Scroll, Segmented, Setting, Slider, Sort, Spinner, Split,
        Stage, Stepper, StyledText, Swipe, TabBar, TagField, TextField, Time, TimePicker, TitleBar, Toggle, Tree, Wheel, Widgets, Window,
    };
}
