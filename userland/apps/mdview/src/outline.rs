//! What a Markdown file is made of, for `mdview --outline` and the log.

#[derive(Debug, PartialEq, Eq)]
pub enum Block {
    Heading(u8, String),
    Para(String),
    Item(String),
    Quote(String),
    Code(Vec<String>),
    Rule,
}

/// Level and text of a heading.
pub fn heading(line: &str) -> Option<(u8, &str)> {
    let t = line.trim();
    let hashes = t.bytes().take_while(|b| *b == b'#').count();
    ((1..=6).contains(&hashes) && t.as_bytes().get(hashes) == Some(&b' ')).then(|| (hashes as u8, t[hashes..].trim().trim_end_matches('#').trim_end()))
}

/// Whether code begins or ends with this line.
pub fn is_fence(line: &str) -> bool {
    let t = line.trim_start();
    t.starts_with("```") || t.starts_with("~~~")
}

pub fn parse(src: &str) -> Vec<Block> {
    fn flush(para: &mut String, out: &mut Vec<Block>) {
        if !para.trim().is_empty() {
            out.push(Block::Para(para.trim().to_owned()));
        }
        para.clear();
    }
    let mut out = Vec::new();
    let mut para = String::new();
    let mut code: Option<Vec<String>> = None;
    for line in src.lines() {
        if is_fence(line) {
            match code.take() {
                Some(c) => out.push(Block::Code(c)),
                None => {
                    flush(&mut para, &mut out);
                    code = Some(Vec::new());
                }
            }
            continue;
        }
        if let Some(c) = &mut code {
            c.push(line.to_owned());
            continue;
        }
        let t = line.trim();
        let numbered = || t.split_once(". ").filter(|(n, _)| !n.is_empty() && n.len() <= 3 && n.bytes().all(|b| b.is_ascii_digit()));
        let block = if let Some((level, text)) = heading(t) {
            Block::Heading(level, text.to_owned())
        } else if ["---", "***", "___"].contains(&t) {
            Block::Rule
        } else if let Some(rest) = ["- ", "* ", "+ "].iter().find_map(|s| t.strip_prefix(s)).or_else(|| numbered().map(|n| n.1)) {
            Block::Item(rest.to_owned())
        } else if let Some(rest) = t.strip_prefix('>') {
            Block::Quote(rest.trim().to_owned())
        } else {
            if t.is_empty() {
                flush(&mut para, &mut out);
            } else {
                para.push_str(if para.is_empty() { "" } else { " " });
                para.push_str(t);
            }
            continue;
        };
        flush(&mut para, &mut out);
        out.push(block);
    }
    if let Some(c) = code {
        out.push(Block::Code(c));
    }
    flush(&mut para, &mut out);
    out
}

/// Text without the signs of Markdown. Of a link only its text stays.
pub fn plain(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('[') {
        out.push_str(rest[..i].strip_suffix('!').unwrap_or(&rest[..i]));
        let after = &rest[i + 1..];
        match after.find("](").and_then(|j| after[j + 2..].find(')').map(|k| (j, j + 2 + k))) {
            Some((j, end)) => {
                out.push_str(&after[..j]);
                rest = &after[end + 1..];
            }
            None => {
                out.push('[');
                out.push_str(after);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out.replace("**", "").replace("__", "").replace('`', "")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_blocks() {
        let all = parse("# One\r\nText that\ngoes on\n\n- a\n1. b\n> said\n```rs\nlet a;\n# no heading\n```\n---\n####### too deep\n~~~\nopen");
        let want = [
            Block::Heading(1, "One".into()),
            Block::Para("Text that goes on".into()),
            Block::Item("a".into()),
            Block::Item("b".into()),
            Block::Quote("said".into()),
            Block::Code(vec!["let a;".into(), "# no heading".into()]),
            Block::Rule,
            Block::Para("####### too deep".into()),
            Block::Code(vec!["open".into()]),
        ];
        assert_eq!(all, want);
        assert!(parse("").is_empty());
    }

    #[test]
    fn leaves_out_the_signs() {
        assert_eq!(plain("**Bold** and `code` in [a link](x.md) ![pic](y.png)"), "Bold and code in a link pic");
        assert_eq!(plain("[open [and] (more"), "[open [and] (more");
        assert_eq!(heading("  ## Two ##"), Some((2, "Two")));
        assert_eq!((heading("#no"), heading("#")), (None, None));
    }
}
