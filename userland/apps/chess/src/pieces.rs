//! The pieces, drawn as icons on a grid of 24: sharp at any size.

use alovira::Layer;
use alovira::prelude::*;
use chess_rules::{BISHOP, KING, KNIGHT, PAWN, QUEEN, ROOK, Variant, is_black, kind};

const FOOT: &str = "M5.76 21.36H18.24Q19.44 21.36 19.44 20.16V19.92Q19.44 18.72 18.24 18.72H5.76Q4.56 18.72 4.56 19.92V20.16Q4.56 21.36 5.76 21.36Z";
const LINE: f32 = 0.78;

/// The whole piece with its outline, and its face, which leaves the lines out.
struct Piece([Icon; 2]);

macro_rules! piece {
    ($name:literal: $($part:expr),* ; $($cut:literal $width:literal),*) => {
        Piece([
            Icon::layers($name, &[Layer::solid(FOOT), Layer::line(FOOT).width(LINE), $(Layer::solid($part), Layer::line($part).width(LINE)),*]),
            Icon::layers($name, &[
                Layer::solid(FOOT), Layer::line(FOOT).width(LINE).cut(),
                $(Layer::solid($part), Layer::line($part).width(LINE).cut(),)*
                $(Layer::line($cut).width($width).cut()),*
            ]),
        ])
    };
}

const BODY: &str = "M7.68 18.72Q8.64 15.12 9.84 13.92H14.16Q15.36 15.12 16.32 18.72Z";
const COLLAR: &str = "M8.64 12.72H15.36Q15.84 13.44 15.36 14.16H8.64Q8.16 13.44 8.64 12.72Z";

static PAWNS: Piece = piece!("Pawn":
    "M7.92 18.72Q8.4 14.88 10.56 13.2H13.44Q15.6 14.88 16.08 18.72Z",
    "M9.6 11.76H14.4Q14.88 12.48 14.4 13.2H9.6Q9.12 12.48 9.6 11.76Z",
    "M9.12 8.64A2.88 2.88 0 1 0 14.88 8.64A2.88 2.88 0 1 0 9.12 8.64Z";);
static ROOKS: Piece = piece!("Rook":
    "M7.44 18.72L8.4 12H15.6L16.56 18.72Z",
    "M7.92 10.56H16.08Q16.56 11.28 16.08 12H7.92Q7.44 11.28 7.92 10.56Z",
    "M7.44 10.56V5.28H9.6V6.96H11.04V5.28H12.96V6.96H14.4V5.28H16.56V10.56Z";);
static KNIGHTS: Piece = piece!("Knight":
    "M7.44 18.72Q6.96 14.88 9.84 12.72Q8.64 12 7.2 12.96Q5.04 13.68 5.04 11.52Q5.28 9.6 7.92 7.2Q8.88 5.28 10.56 4.08L11.04 2.16L12.72 3.84Q18.24 5.28 18.24 12Q18.24 15.84 16.8 18.72Z";
    "M9.6 7.2H9.62" 1.7, "M12.96 5.28Q16.32 8.16 15.84 13.44" 0.6);
static BISHOPS: Piece = piece!("Bishop":
    "M8.4 18.72Q9.12 15.84 10.32 14.88H13.68Q14.88 15.84 15.6 18.72Z",
    "M9.36 13.68H14.64Q15.12 14.4 14.64 15.12H9.36Q8.88 14.4 9.36 13.68Z",
    "M12 4.08C7.92 7.2 8.16 11.28 10.08 13.68H13.92C15.84 11.28 16.08 7.2 12 4.08Z",
    "M10.8 3.12A1.2 1.2 0 1 0 13.2 3.12A1.2 1.2 0 1 0 10.8 3.12Z";
    "M12.24 7.2L13.92 10.08" 0.96);
static QUEENS: Piece = piece!("Queen": BODY, COLLAR,
    "M8.64 12.72L6 6.48L9.36 9.84L10.32 5.04L12 9.36L13.68 5.04L14.64 9.84L18 6.48L15.36 12.72Z",
    "M4.92 5.76A1.08 1.08 0 1 0 7.08 5.76A1.08 1.08 0 1 0 4.92 5.76Z",
    "M9.24 4.08A1.08 1.08 0 1 0 11.4 4.08A1.08 1.08 0 1 0 9.24 4.08Z",
    "M12.6 4.08A1.08 1.08 0 1 0 14.76 4.08A1.08 1.08 0 1 0 12.6 4.08Z",
    "M16.92 5.76A1.08 1.08 0 1 0 19.08 5.76A1.08 1.08 0 1 0 16.92 5.76Z";);
static KINGS: Piece = piece!("King": BODY, COLLAR,
    "M8.88 12.72Q5.76 10.08 7.68 8.16Q9.6 6.48 12 8.88Q14.4 6.48 16.32 8.16Q18.24 10.08 15.12 12.72Z",
    "M11.28 7.92V5.76H9.84V4.32H11.28V2.64H12.72V4.32H14.16V5.76H12.72V7.92Z";);
// Thai chess. Its horse and its boat are the knight and the rook.
static BIAS: Piece = piece!("Bia": "M6.24 18.72Q5.76 12.48 12 11.28Q18.24 12.48 17.76 18.72Z"; "M9.6 14.88Q12 13.44 14.4 14.88" 0.72);
static KHONS: Piece = piece!("Khon":
    "M7.44 18.72Q7.92 14.88 9.84 13.68Q7.44 11.28 9.84 8.88Q11.28 7.44 12 4.32Q12.72 7.44 14.16 8.88Q16.56 11.28 14.16 13.68Q16.08 14.88 16.56 18.72Z";
    "M9.36 13.68H14.64" 0.72);
static METS: Piece = piece!("Met":
    "M7.44 18.72Q7.44 12.48 12 10.56Q16.56 12.48 16.56 18.72Z",
    "M9.84 8.88A2.16 2.16 0 1 0 14.16 8.88A2.16 2.16 0 1 0 9.84 8.88Z";);
static KHUNS: Piece = piece!("Khun":
    "M6.96 18.72Q7.44 15.36 9.36 14.4V12.48H14.64V14.4Q16.56 15.36 17.04 18.72Z",
    "M9.36 12.48L10.32 9.6H13.68L14.64 12.48Z",
    "M10.32 9.6L11.28 6.72H12.72L13.68 9.6Z",
    "M11.28 6.72L12 2.16L12.72 6.72Z";);

fn shape(k: u8, v: Variant) -> Option<&'static Piece> {
    Some(match (k, v) {
        (PAWN, Variant::Chess) => &PAWNS,
        (PAWN, Variant::Makruk) => &BIAS,
        (KNIGHT, _) => &KNIGHTS,
        (BISHOP, Variant::Chess) => &BISHOPS,
        (BISHOP, Variant::Makruk) => &KHONS,
        (ROOK, _) => &ROOKS,
        (QUEEN, Variant::Chess) => &QUEENS,
        (QUEEN, Variant::Makruk) => &METS,
        (KING, Variant::Chess) => &KINGS,
        (KING, Variant::Makruk) => &KHUNS,
        _ => return None,
    })
}

/// Name of a kind of piece, in English.
pub fn name(k: u8, v: Variant) -> &'static str {
    shape(k, v).map_or("", |p| p.0[0].label())
}

/// Draws a piece into a square.
pub fn draw(ui: &mut Ui, r: Rect, piece: u8, v: Variant) {
    let Some(Piece([whole, face])) = shape(kind(piece), v) else { return };
    let (line, fill) = if is_black(piece) { (Color::hex(0xf3e9d2), Color::hex(0x2d2925)) } else { (Color::hex(0x2a2520), Color::hex(0xfbf6ea)) };
    let mut p = ui.painter();
    p.icon(r.center(), r.width(), *whole, line);
    p.icon(r.center(), r.width(), *face, fill);
}
