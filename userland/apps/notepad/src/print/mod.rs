//! Prints texts: into a PDF file, or on a printer of the network. Notepad and Help show [`Sheet`],
//! and `print FILE` does the same from a terminal.

pub mod ipp;
pub mod layout;
pub mod pdf;
pub mod raster;

use std::sync::mpsc::{Receiver, Sender, channel};

use alovira::prelude::*;
use alovira::{FileDialog, icons, waker};

use crate::words::Dictionary;
use layout::{Fonts, Paper};

/// The setting with the printer that was used last. Its value may only have some letters.
const LAST: &str = "print.to";
const MOST_COPIES: u32 = 99;

/// A text to print.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Text {
    /// Stands above every page.
    pub title: String,
    pub text: String,
    pub kind: Kind,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Plain,
    /// Plain, and all letters are equally wide.
    Code,
    Markdown,
}

impl Text {
    fn pdf(&self, paper: Paper, fonts: &Fonts, words: &Dictionary) -> Result<Vec<u8>, String> {
        if fonts.0[..3].iter().any(Option::is_none) {
            return Err(tr("The fonts of the system are missing.").into());
        }
        let blocks = match self.kind {
            Kind::Plain => layout::plain(&self.text, false),
            Kind::Code => layout::plain(&self.text, true),
            Kind::Markdown => layout::markdown(&self.text),
        };
        let pages = layout::pages(&self.title, &blocks, paper, fonts, words).ok_or_else(|| tr("The text is too long to print.").to_owned())?;
        Ok(pdf::write(&self.title, &pages, paper, fonts))
    }
}

/// The name of a paper as printers know it.
fn media(paper: Paper) -> &'static str {
    match paper {
        Paper::A4 => "iso_a4_210x297mm",
        Paper::Letter => "na_letter_8.5x11in",
    }
}

/// Sends a PDF file to a printer, as pictures if it does not read PDF. Returns its name.
fn send(pdf: Vec<u8>, title: &str, address: &str, paper: Paper, copies: u32) -> Result<String, String> {
    let to = ipp::Address::read(address)?;
    let printer = ipp::ask(&to)?;
    let (format, data) = if printer.pdf {
        ("application/pdf", pdf)
    } else if printer.raster {
        ("image/pwg-raster", raster::from_pdf(pdf, media(paper))?)
    } else {
        return Err(tr("The printer reads neither PDF nor the pictures of IPP Everywhere.").into());
    };
    let job = ipp::print(&to, &ipp::Job { title, format, media: media(paper), copies, data: &data })?;
    rt::log(&format!("print: job {job} as {format}, {} bytes", data.len()));
    Ok(printer.name)
}

/// An address as the value of a setting, which only has some signs: the others become `_` and their
/// number.
fn kept(address: &str) -> String {
    let one = |b: u8| if b.is_ascii_alphanumeric() || b == b'.' || b == b'-' { char::from(b).to_string() } else { format!("_{b:02x}") };
    address.trim().trim_start_matches("ipp://").bytes().map(one).collect()
}

fn from_kept(value: &str) -> String {
    let mut parts = value.split('_');
    let mut out = parts.next().unwrap_or("").to_owned();
    for p in parts {
        let Some((sign, rest)) = p.split_at_checked(2) else { return String::new() };
        out.push(u8::from_str_radix(sign, 16).map_or('?', char::from));
        out.push_str(rest);
    }
    out
}

fn last() -> String {
    rt::settings::get_str(LAST).map(|s| from_kept(&s)).unwrap_or_default()
}

type News = Result<String, String>;

/// The window that asks where to print.
pub struct Sheet {
    text: Option<Text>,
    /// 0: a printer, 1: a PDF file.
    to: usize,
    address: String,
    /// The field for it gets the keys.
    focus: bool,
    copies: u32,
    paper: usize,
    busy: bool,
    wrong: Option<String>,
    news: (Sender<News>, Receiver<News>),
}

impl Default for Sheet {
    fn default() -> Self {
        Self { text: None, to: 1, address: String::new(), focus: false, copies: 1, paper: 0, busy: false, wrong: None, news: channel() }
    }
}

impl Sheet {
    pub fn open(&mut self, text: Text) {
        self.address = last();
        self.to = usize::from(self.address.is_empty());
        (self.text, self.wrong, self.focus) = (Some(text), None, true);
    }

    pub fn is_open(&self) -> bool {
        self.text.is_some()
    }

    fn work(&mut self, job: impl FnOnce(&Fonts) -> News + Send + 'static) {
        (self.busy, self.wrong) = (true, None);
        let tell = self.news.0.clone();
        std::thread::spawn(move || {
            _ = tell.send(job(&Fonts::system()));
            waker().wake();
        });
    }

    fn print(&mut self) {
        let Some(text) = self.text.clone() else { return };
        if let Err(e) = ipp::Address::read(&self.address) {
            self.wrong = Some(e);
            return;
        }
        _ = rt::settings::store_str(LAST, &kept(&self.address));
        let (address, paper, copies) = (self.address.clone(), Paper::ALL[self.paper].0, self.copies);
        self.work(move |fonts| {
            let pdf = text.pdf(paper, fonts, Dictionary::system())?;
            send(pdf, &text.title, &address, paper, copies).map(|name| format!("{} {name}", tr("Sent to")))
        });
    }

    fn save(&mut self, path: String) {
        let Some(text) = self.text.clone() else { return };
        let paper = Paper::ALL[self.paper].0;
        self.work(move |fonts| {
            let pdf = text.pdf(paper, fonts, Dictionary::system())?;
            std::fs::write(&path, pdf).map_err(|e| format!("{}: {e}", tr("Cannot save the file")))?;
            rt::log(&format!("print: {path}"));
            Ok(format!("{} {path}", tr("Saved as")))
        });
    }

    /// Shows it, if it is open. Called in every frame.
    pub fn show(&mut self, ui: &mut Ui) {
        if let Some(f) = ui.ctx.chosen_files("print to").and_then(|f| f.into_iter().next()) {
            self.save(f.to_string_lossy().into_owned());
        }
        while let Ok(n) = self.news.1.try_recv() {
            self.busy = false;
            match n {
                Ok(done) => {
                    self.text = None;
                    ui.toast_with(icons::CHECK, done);
                }
                Err(e) => self.wrong = Some(e),
            }
        }
        let mut open = self.text.is_some();
        ui.modal("print", &mut open, 420.0, |ui| {
            ui.subheading(tr("Print"));
            if let Some(t) = &self.text {
                ui.caption(t.title.as_str());
            }
            if ui.add(Segmented::new(&mut self.to, &[tr("Printer"), tr("PDF file")])).changed {
                self.focus = true;
            }
            if self.to == 0 {
                ui.label(tr("Address of the printer"));
                let r = ui.add(TextField::new("192.168.1.20", &mut self.address).name(tr("Address of the printer")).max_length(200));
                if std::mem::take(&mut self.focus) {
                    ui.ctx.set_focus(Some(r.id));
                }
                if r.submitted(ui) && !self.busy {
                    self.print();
                }
                ui.caption(tr("It stands on the network page of the printer. The printer has to know IPP Everywhere, AirPrint or Mopria."));
                ui.setting(tr("Copies"), |ui| {
                    ui.label(self.copies.to_string());
                    ui.add(Stepper::new(tr("Copies"), &mut self.copies, 1..=MOST_COPIES));
                });
            }
            ui.setting(tr("Paper"), |ui| ui.combo_sized(tr("Paper"), &mut self.paper, &Paper::ALL.map(|p| p.1), 120.0));
            if let Some(e) = &self.wrong {
                Banner::error(tr("Not printed")).text(e.as_str()).show(ui);
            }
            ui.row_right(|ui| {
                let label = if self.to == 0 { tr("Print") } else { tr("Save…") };
                let go = ui.enabled(!self.busy, |ui| ui.prominent_button(label).clicked);
                if ui.button(tr("Cancel")).clicked {
                    ui.close_popover();
                }
                if self.busy {
                    ui.spinner();
                }
                if go && self.to == 0 {
                    self.print();
                } else if go {
                    let name = self.text.as_ref().map_or("", |t| t.title.as_str());
                    let name = name.rsplit('/').next().unwrap_or(name);
                    let name = name.rsplit_once('.').map_or(name, |n| n.0);
                    ui.ctx.choose_files(
                        FileDialog::save("print to").title(tr("Save as…")).kind("PDF", &["pdf"]).starts_in(crate::FOLDER).file_name(format!("{name}.pdf")),
                    );
                }
            });
        });
        if !open {
            self.text = None;
        }
    }
}

const USAGE: &str = "usage: print [-p PRINTER] [-o OUT.pdf] [-n COPIES] [-s a4|letter] [-m] FILE
  prints a text, a Markdown page or a PDF file on a printer of the network (IPP Everywhere),
  or writes it into a PDF file. -m: all letters are equally wide. Without -p it takes the
  printer that was used last.";

struct Options {
    printer: Option<String>,
    out: Option<String>,
    copies: u32,
    paper: Paper,
    code: bool,
    file: String,
}

fn options(args: &[String]) -> Option<Options> {
    let mut o = Options { printer: None, out: None, copies: 1, paper: Paper::A4, code: false, file: String::new() };
    let mut args = args.iter();
    let mut files = Vec::new();
    while let Some(a) = args.next() {
        match a.as_str() {
            "-p" => o.printer = Some(args.next()?.clone()),
            "-o" => o.out = Some(args.next()?.clone()),
            "-n" => o.copies = args.next()?.parse().ok().filter(|n| (1..=MOST_COPIES).contains(n))?,
            "-s" => {
                let name = args.next()?;
                o.paper = Paper::ALL.iter().find(|p| p.1.eq_ignore_ascii_case(name))?.0;
            }
            "-m" => o.code = true,
            f if f.starts_with('-') && f.len() > 1 => return None,
            f => files.push(f.to_owned()),
        }
    }
    let [file] = files.try_into().ok()?;
    o.file = file;
    Some(o)
}

fn run(o: &Options, fonts: &Fonts) -> Result<String, String> {
    let printer = match (&o.printer, &o.out) {
        (Some(p), _) => p.clone(),
        (None, None) => Some(last()).filter(|l| !l.is_empty()).ok_or("no printer was used yet: name one with -p ADDRESS, or a file with -o OUT.pdf")?,
        (None, Some(_)) => String::new(),
    };
    let name = o.file.rsplit('/').next().unwrap_or(&o.file);
    let bytes = std::fs::read(&o.file).map_err(|e| format!("{}: {e}", o.file))?;
    let pdf = if bytes.starts_with(b"%PDF-") {
        bytes
    } else if bytes.contains(&0) && !bytes.starts_with(&[0xff, 0xfe]) && !bytes.starts_with(&[0xfe, 0xff]) {
        return Err(format!("{}: this is no text and no PDF file", o.file));
    } else {
        let kind = if o.code {
            Kind::Code
        } else if name.to_lowercase().ends_with(".md") {
            Kind::Markdown
        } else {
            Kind::Plain
        };
        Text { title: name.into(), text: crate::format::read(&bytes).0, kind }.pdf(o.paper, fonts, Dictionary::system())?
    };
    if let Some(out) = &o.out {
        std::fs::write(out, &pdf).map_err(|e| format!("{out}: {e}"))?;
    }
    if printer.is_empty() {
        return Ok(format!("written: {}", o.out.as_deref().unwrap_or_default()));
    }
    let at = send(pdf, name, &printer, o.paper, o.copies)?;
    _ = rt::settings::store_str(LAST, &kept(&printer));
    Ok(format!("sent to {at}"))
}

/// The command `print`.
pub fn main() {
    let args = rt::args();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("{USAGE}");
        return;
    }
    let Some(o) = options(&args) else {
        eprintln!("{USAGE}");
        std::process::exit(2);
    };
    match run(&o, &Fonts::system()) {
        Ok(done) => println!("{done}"),
        Err(e) => {
            eprintln!("print: {e}");
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(s: &str) -> Option<Options> {
        options(&s.split_whitespace().map(str::to_owned).collect::<Vec<_>>())
    }

    #[test]
    fn options_are_read() {
        let o = args("-p ipp://x -n 2 -s LETTER -m a.txt").unwrap();
        assert_eq!((o.printer.as_deref(), o.copies, o.paper, o.code, o.file.as_str()), (Some("ipp://x"), 2, Paper::Letter, true, "a.txt"));
        for bad in ["", "a b", "-n 0 a", "-n 100 a", "-s a9 a", "-s", "-x a", "a -p"] {
            assert!(args(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn an_address_fits_into_the_settings() {
        for a in ["192.168.1.20", "ipp://printer.local:8631/ipp/my_print", "[fe80::1]:631"] {
            let k = kept(a);
            assert!(k.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b)), "{k}");
            assert_eq!(from_kept(&k), a.trim_start_matches("ipp://"));
        }
        assert_eq!((from_kept("a_"), from_kept("a_zz")), (String::new(), "a?".into()));
    }

    /// A Thai file goes to a printer that reads PDF, and to one that only takes pictures.
    #[test]
    fn a_thai_text_comes_out_of_both_kinds_of_printers() {
        let file = std::env::temp_dir().join(format!("ochre-print-{}.txt", std::process::id()));
        std::fs::write(&file, "สวัสดีครับ ที่นี่มีน้ำ\n").unwrap();
        let fonts = layout::tests::fonts();
        for (formats, wanted) in [(&["application/pdf", "image/pwg-raster"][..], "application/pdf"), (&["image/pwg-raster"][..], "image/pwg-raster")] {
            let (address, printer) = ipp::tests::printer(formats, 2, 0);
            let mut o = args("x").unwrap();
            (o.file, o.printer) = (file.to_string_lossy().into_owned(), Some(address));
            assert_eq!(run(&o, &fonts), Ok("sent to Test".into()));
            let got = printer.join().unwrap().remove(1);
            assert!(got.values.contains(&("document-format".into(), wanted.into())));
            let pages = if wanted == "image/pwg-raster" { got.document } else { raster::from_pdf(got.document, "").unwrap() };
            let (width, _, dots) = &raster::tests::read(&pages)[0];
            // The line is where it has to be, and nothing is below it.
            let dark = |from: usize, to: usize| dots[from * width..to * width].iter().filter(|d| **d < 100).count();
            assert!(dark(220, 300) > 500 && dark(330, 3000) == 0);
        }
        let (address, printer) = ipp::tests::printer(&["image/urf"], 1, 0);
        let mut o = args("x").unwrap();
        (o.file, o.printer) = (file.to_string_lossy().into_owned(), Some(address));
        assert!(run(&o, &fonts).unwrap_err().contains("neither PDF"));
        printer.join().unwrap();
        std::fs::remove_file(&file).unwrap();
        assert!(run(&o, &fonts).is_err());
    }
}
