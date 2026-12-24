//! Drawing on `<canvas>`: what scripts are told, and what the program that draws is asked for.

use std::cell::RefCell;
use std::rc::Rc;

use web::script::canvas::{Canvas, Draw, Line, Matrix, Paint, Path, Sheet, Text};
use web::{Limits, ScriptHost, parse_html};

#[derive(Default)]
struct Asked {
    draws: Vec<(Sheet, Draw)>,
    cleared: usize,
    foreign: bool,
}

struct Fake(Rc<RefCell<Asked>>);

impl Canvas for Fake {
    fn colour(&self, css: &str) -> Option<[u8; 4]> {
        match css {
            "red" => Some([255, 0, 0, 255]),
            "half" => Some([0, 0, 255, 128]),
            "#000000" => Some([0, 0, 0, 255]),
            "#ff0000" => Some([255, 0, 0, 255]),
            _ => None,
        }
    }
    fn svg_path(&self, _: &str) -> Path {
        vec![0.0, 1.0, 1.0, 1.0, 5.0, 1.0]
    }
    fn contains(&self, path: &[f64], even_odd: bool, line: Option<&Line>, _: Matrix, at: (f64, f64)) -> bool {
        !path.is_empty() && !even_odd && line.is_none() && at == (3.0, 4.0)
    }
    fn measure(&mut self, t: &Text) -> [f64; 7] {
        [t.text.len() as f64 * t.size, 0.0, 0.0, 0.0, 0.0, t.size, 0.0]
    }
    fn picture_size(&self, _: usize) -> Option<(u32, u32)> {
        Some((20, 10))
    }
    fn draw(&mut self, to: Sheet, what: Draw) {
        self.0.borrow_mut().draws.push((to, what));
    }
    fn clear(&mut self, _: usize) {
        self.0.borrow_mut().cleared += 1;
    }
    fn pixels(&mut self, _: Sheet, part: [i32; 4]) -> Option<Vec<u8>> {
        (!self.0.borrow().foreign).then(|| vec![7; (part[2] * part[3] * 4) as usize])
    }
    fn put(&mut self, _: Sheet, _: &[u8], _: u32, _: (i32, i32), _: [u32; 4]) {}
    fn encode(&mut self, _: Sheet, _: &str) -> Option<Vec<u8>> {
        (!self.0.borrow().foreign).then(|| b"pic!".to_vec())
    }
}

const HTML: &str = "<canvas id=c width=100 height=50></canvas><img id=i>";

fn page() -> (ScriptHost, Rc<RefCell<Asked>>) {
    let mut h = ScriptHost::new(parse_html(HTML, &Limits::default()), "https://a.test/", (800, 600), 0.0);
    let asked = Rc::new(RefCell::new(Asked::default()));
    h.dom().canvas = Some(Box::new(Fake(asked.clone())));
    h.run_scripts(&mut |_| None);
    assert_eq!(eval(&mut h, "var x = c.getContext('2d'); String(x)"), "[object CanvasRenderingContext2D]");
    (h, asked)
}

fn eval(h: &mut ScriptHost, src: &str) -> String {
    h.it.steps = 0;
    match h.it.run(src) {
        Ok(v) => h.it.to_display_string(&v),
        Err(e) => format!("!{}", h.it.describe_error(&e)),
    }
}

/// What is drawn by a script.
fn drawn(src: &str) -> Vec<Draw> {
    let (mut h, asked) = page();
    let r = eval(&mut h, src);
    assert!(!r.starts_with('!'), "{src}: {r}");
    asked.take().draws.into_iter().map(|d| d.1).collect()
}

/// The points at which the parts of a path end. One that is closed goes back to where it began.
fn ends(path: &[f64]) -> Vec<(i64, i64)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < path.len() {
        let n = [2, 2, 4, 6, 0][path[i] as usize];
        if n > 0 {
            out.push((path[i + n - 1].round() as i64, path[i + n].round() as i64));
        }
        i += 1 + n;
    }
    out
}

#[test]
fn nothing_is_drawn_where_nothing_can_be() {
    let mut h = ScriptHost::new(parse_html(HTML, &Limits::default()), "https://a.test/", (800, 600), 0.0);
    assert_eq!(eval(&mut h, "[c.getContext('2d'), c.toDataURL(), c.width, document.createElement('canvas').height].join()"), ",data:,,100,150");
}

#[test]
fn a_context_keeps_what_it_is_told() {
    let cases = [
        ("[x === c.getContext('2d'), x.canvas === c, c.getContext('webgl')].join()", "true,true,"),
        ("x.fillStyle = 'red'; x.fillStyle = 'no colour'; x.strokeStyle = 'half'; x.fillStyle + x.strokeStyle", "#ff0000rgba(0, 0, 255, 0.5)"),
        (
            "x.lineWidth = 3; x.lineWidth = 0; x.lineWidth = NaN; x.lineCap = 'round'; x.lineCap = 'x'; x.globalAlpha = 2; [x.lineWidth, x.lineCap, x.globalAlpha].join()",
            "3,round,1",
        ),
        ("x.font = 'italic bold 12pt/2 A, serif'; x.font = 'big'; x.font", "italic bold 12pt/2 A, serif"),
        ("x.save(); x.lineWidth = 9; x.scale(2, 2); x.restore(); x.restore(); [x.lineWidth, x.getTransform().a].join()", "1,1"),
        ("x.translate(10, 20); x.scale(2, 3); x.rotate(0); x.getTransform().toString()", "matrix(2, 0, 0, 3, 10, 20)"),
        ("x.setLineDash([1, 2, 3]); x.setLineDash([-1]); x.getLineDash().join()", "1,2,3,1,2,3"),
        ("x.lineWidth = 5; c.width = 30; [x.lineWidth, c.getAttribute('width'), c.width].join()", "1,30,30"),
        ("x.font = '20px a'; x.measureText('abc').width", "60"),
        ("[...x.getImageData(0, 0, 1, 1).data].join() + x.createImageData(2, 3).data.length", "7,7,7,724"),
        ("c.toDataURL()", "data:image/png;base64,cGljIQ=="),
        ("x.moveTo(0, 0); [x.isPointInPath(3, 4), x.isPointInPath(3, 4, 'evenodd'), x.isPointInPath(1, 1)].join()", "true,false,false"),
        ("new DOMMatrix([2, 0, 0, 2, 5, 5]).inverse().transformPoint({ x: 7, y: 9 }).y", "2"),
        ("[i.naturalWidth, i.naturalHeight].join()", "20,10"),
    ];
    for (src, want) in cases {
        assert_eq!(eval(&mut page().0, src), want, "{src}");
    }
}

#[test]
fn wrong_numbers_are_errors_as_in_the_standard() {
    let cases = [
        ("x.arc(0, 0, -1, 0, 1)", "IndexSizeError"),
        ("x.createRadialGradient(0, 0, -1, 0, 0, 1)", "IndexSizeError"),
        ("x.createLinearGradient(0, 0, 1, 1).addColorStop(2, 'red')", "IndexSizeError"),
        ("x.createLinearGradient(0, 0, 1, 1).addColorStop(0, 'no')", "SyntaxError"),
        ("x.createLinearGradient(NaN, 0, 1, 1)", "TypeError"),
        ("x.getImageData(0, 0, 0, 1)", "IndexSizeError"),
        ("x.getImageData(0, 0, 1e5, 1e5)", "RangeError"),
        ("x.drawImage({}, 0, 0)", "TypeError"),
        ("new CanvasRenderingContext2D()", "TypeError"),
        ("new ImageData(new Uint8ClampedArray(5), 1)", "InvalidStateError"),
    ];
    for (src, want) in cases {
        assert_eq!(eval(&mut page().0, &format!("try {{ {src}; 'nothing' }} catch (e) {{ e.name }}")), want, "{src}");
    }
}

#[test]
fn shapes_arrive_where_they_are_on_the_canvas() {
    let d = drawn("x.translate(10, 0); x.scale(2, 2); x.fillStyle = 'red'; x.globalAlpha = 0.5; x.fillRect(1, 2, 3, 4)");
    assert_eq!(d.len(), 1);
    assert_eq!(ends(&d[0].path), [(12, 4), (18, 4), (18, 12), (12, 12), (12, 4)]);
    assert_eq!((&d[0].paint, d[0].alpha, d[0].how.as_str()), (&Paint::Colour([255, 0, 0, 255]), 0.5, "source-over"));

    // The matrix counts when a point is added, not when the path is drawn.
    let d = drawn("x.moveTo(1, 1); x.scale(10, 10); x.lineTo(2, 2); x.lineWidth = 2; x.stroke(); x.stroke(new Path2D('M'))");
    assert_eq!(ends(&d[0].path), [(1, 1), (20, 20)]);
    assert_eq!(d[0].line.as_ref().map(|l| l.width), Some(2.0));
    assert_eq!(ends(&d[1].path), [(10, 10), (50, 10)]);

    // A whole circle, a quarter backwards, and a corner made round.
    assert_eq!(ends(&drawn("x.arc(50, 50, 10, 0, 7); x.fill()")[0].path), [(60, 50), (50, 60), (40, 50), (50, 40), (60, 50)]);
    assert_eq!(ends(&drawn("x.arc(50, 50, 10, 0, -Math.PI / 2, true); x.fill()")[0].path), [(60, 50), (50, 40)]);
    assert_eq!(ends(&drawn("x.moveTo(0, 0); x.arcTo(50, 0, 50, 50, 10); x.fill()")[0].path), [(0, 0), (40, 0), (50, 10)]);
    assert_eq!(ends(&drawn("x.roundRect(0, 0, 40, 20, 5); x.fill()")[0].path).len(), 10);
}

#[test]
fn pictures_text_and_clips_arrive() {
    let d =
        drawn("x.beginPath(); x.rect(0, 0, 9, 9); x.clip('evenodd'); x.drawImage(i, 10, 0, 100, 5, 0, 0, 100, 10); x.restore(); x.fillText('a\\tb', 3, 4, 50)");
    // Only the ten columns that are in the picture.
    assert_eq!(ends(&d[0].path), [(0, 0), (10, 0), (10, 10), (0, 10)]);
    assert!(matches!(d[0].paint, Paint::Picture { smooth: true, repeat: [false, false], .. }));
    assert_eq!(d[0].paint_matrix, [1.0, 0.0, 0.0, 2.0, -10.0, 0.0]);
    assert_eq!(d[0].clips.iter().map(|c| c.1).collect::<Vec<_>>(), [true]);
    let t = d[1].text.as_ref().unwrap();
    assert_eq!((t.text.as_str(), t.size, t.x, t.most), ("a b", 10.0, 3.0, 50.0));

    // A pattern that does not repeat ends where the picture does.
    let d = drawn("x.fillStyle = x.createPattern(i, 'repeat-x'); x.fillRect(0, 0, 100, 50)");
    assert_eq!(d[0].clips.len(), 1);
    let d = drawn("var g = x.createLinearGradient(0, 0, 9, 0); g.addColorStop(1, 'red'); g.addColorStop(0, 'half'); x.fillStyle = g; x.fillRect(0, 0, 1, 1)");
    assert_eq!(d[0].paint, Paint::Linear([0.0, 0.0, 9.0, 0.0], vec![(0.0, [0, 0, 255, 128]), (1.0, [255, 0, 0, 255])]));
}

#[test]
fn a_canvas_that_is_cleared_begins_anew() {
    let (mut h, asked) = page();
    asked.borrow_mut().cleared = 0;
    eval(&mut h, "x.clearRect(0, 0, 100, 50)");
    assert_eq!((asked.borrow().cleared, asked.borrow().draws.len()), (1, 0));
    eval(&mut h, "x.clearRect(0, 0, 99, 50)");
    assert_eq!((asked.borrow().cleared, asked.borrow().draws[0].1.how.as_str()), (1, "destination-out"));
}

#[test]
fn what_is_of_another_site_is_not_told() {
    let (mut h, asked) = page();
    asked.borrow_mut().foreign = true;
    for src in ["x.getImageData(0, 0, 1, 1)", "c.toDataURL()", "c.toBlob(() => 0)"] {
        assert_eq!(eval(&mut h, &format!("try {{ {src}; 'told' }} catch (e) {{ e.name }}")), "SecurityError", "{src}");
    }
}

#[test]
fn drawing_without_an_end_is_stopped() {
    for src in [
        "for (;;) x.fillRect(0, 0, 100, 50)",
        "for (;;) x.lineTo(1, 1)",
        "for (;;) x.save()",
        "for (;;) x.clip()",
        "c.width = c.height = 4000; for (;;) x.fillRect(0, 0, 4000, 4000)",
        "for (;;) x.measureText('a')",
    ] {
        let (mut h, asked) = page();
        assert!(eval(&mut h, src).starts_with('!'), "{src}");
        let pixels: usize = asked.borrow().draws.iter().map(|d| d.0.size.0 as usize * d.0.size.1 as usize).sum();
        assert!(pixels < 1 << 30, "{src}: {pixels}");
    }
}
