//! Small documents for the tests, written by hand.

/// Pages with a width, a height and what is on them.
pub struct Sample {
    pages: Vec<(u32, u32, String)>,
    /// Degrees that every page is turned.
    pub turn: u32,
    /// What the form `X1` draws.
    pub form: String,
    pub title: String,
}

impl Sample {
    pub fn new(pages: &[(u32, u32, &str)]) -> Self {
        Self { pages: pages.iter().map(|p| (p.0, p.1, p.2.into())).collect(), turn: 0, form: String::new(), title: String::new() }
    }

    pub fn pdf(&self) -> Vec<u8> {
        let stream = |dict: &str, s: &str| format!("<<{dict}/Length {}>>\nstream\n{s}\nendstream", s.len());
        let kids: String = (0..self.pages.len()).map(|i| format!("{} 0 R ", 6 + 2 * i)).collect();
        let mut objects = vec![
            "<</Type/Catalog/Pages 2 0 R>>".to_owned(),
            format!("<</Type/Pages/Kids[{kids}]/Count {}/Rotate {}/Resources<</Font<</F1 3 0 R>>/XObject<</X1 4 0 R>>>>>>", self.pages.len(), self.turn),
            "<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>".to_owned(),
            stream("/Type/XObject/Subtype/Form/BBox[0 0 999 999]/Resources<</XObject<</X1 4 0 R>>>>", &self.form),
            format!("<</Title({})>>", self.title),
        ];
        for (i, (width, height, content)) in self.pages.iter().enumerate() {
            objects.push(format!("<</Type/Page/Parent 2 0 R/MediaBox[0 0 {width} {height}]/Contents {} 0 R>>", 7 + 2 * i));
            objects.push(stream("", content));
        }
        let mut out = b"%PDF-1.4\n".to_vec();
        let mut table = "0000000000 65535 f \n".to_owned();
        for (i, o) in objects.iter().enumerate() {
            table += &format!("{:010} 00000 n \n", out.len());
            out.extend(format!("{} 0 obj\n{o}\nendobj\n", i + 1).bytes());
        }
        let (start, count) = (out.len(), objects.len() + 1);
        out.extend(format!("xref\n0 {count}\n{table}trailer\n<</Size {count}/Root 1 0 R/Info 5 0 R>>\nstartxref\n{start}\n%%EOF\n").bytes());
        out
    }
}

pub fn three_pages() -> Vec<u8> {
    let page = |n: u32| format!("0.9 0.6 0.2 rg 40 40 {} 60 re f 0 g BT /F1 30 Tf 40 300 Td (Page {n}) Tj ET 2 w 40 200 m 90 260 150 140 200 200 c S", 40 * n);
    let pages: Vec<String> = (1..=3).map(page).collect();
    Sample::new(&[(300, 400, &pages[0]), (300, 400, &pages[1]), (400, 300, &pages[2])]).pdf()
}

/// Numbers that look random and are the same every time.
pub struct Random(pub u64);

impl Random {
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}
