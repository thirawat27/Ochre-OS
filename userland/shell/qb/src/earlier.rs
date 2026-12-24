//! Scripts for the BASIC that Ochre had before QBNex: what their words are called now.

/// A word of it, and what to write instead.
const WORDS: &[(&str, &str)] = &[
    ("APPENDFILE", "System_AppendFile of the module ochre.system"),
    ("ARG$", "COMMAND$(n)"),
    ("ARGC", "_COMMANDCOUNT"),
    ("ASK", "Dialog_Ask& of the module ochre.dialog"),
    ("COPY", "System_Run&(\"cp\", …) of the module ochre.system"),
    ("CURDIR$", "_CWD$"),
    ("DELETE", "KILL"),
    ("DIR$", "_FILES$"),
    ("ENV$", "ENVIRON$"),
    ("ERR$", "_ERRORMESSAGE$"),
    ("EXISTS", "_FILEEXISTS or _DIREXISTS"),
    ("FILELEN", "OPEN and LOF"),
    ("FORMAT$", "PRINT USING"),
    ("HTTPGET$", "Http_Get$ of the module http"),
    ("INPUTBOX$", "Dialog_Input$ of the module ochre.dialog"),
    ("INSTRREV", "_INSTRREV"),
    ("ISDIR", "_DIREXISTS"),
    ("JOIN$", "names.Join of the module collections"),
    ("MOVE", "NAME … AS …"),
    ("MSGBOX", "Dialog_Message of the module ochre.dialog"),
    ("NOTIFY", "System_Notify of the module ochre.system"),
    ("READFILE$", "System_ReadFile$ of the module ochre.system"),
    ("REPLACE$", "Str_Replace$ of the module strings"),
    ("RUN$", "System_Output$ of the module ochre.system"),
    ("SHELL$", "System_Output$ of the module ochre.system"),
    ("SORT", "names.Sort of the module collections"),
    ("SPLIT", "names.Split of the module collections"),
    ("STATUS", "System_Status& of the module ochre.system"),
    ("TRIM$", "_TRIM$"),
    ("WRITEFILE", "System_WriteFile of the module ochre.system"),
];

/// Those that QBNex takes for a variable without a value, so that it finds nothing wrong.
const SILENT: &[&str] = &["ARG$", "ARGC", "CURDIR$", "ERR$", "STATUS"];

/// What makes a name one of the program's own.
const MAKES: &[&str] = &["DIM", "REDIM", "CONST", "SHARED", "STATIC", "COMMON", "INPUT", "READ", "FUNCTION", "SUB", "FOR", "SWAP", "AS", ","];

/// The words and signs of a line, in capitals, without texts and comments.
fn parts(line: &str) -> Vec<String> {
    let mut all = Vec::new();
    let mut rest = line.trim_start();
    while let Some(c) = rest.chars().next() {
        let is_name = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '.';
        let len = match c {
            '\'' => break,
            '"' => {
                let end = rest[1..].find('"').map_or(rest.len(), |e| e + 2);
                all.push("\"\"".into());
                rest = rest[end..].trim_start();
                continue;
            }
            c if is_name(c) => {
                let n = rest.find(|c| !is_name(c)).unwrap_or(rest.len());
                n + rest[n..].chars().take_while(|c| "$%&!#~".contains(*c)).count()
            }
            // A number, as &HFF.
            '&' if rest[1..].starts_with(['h', 'H', 'o', 'O', 'b', 'B']) => rest[1..].find(|c| !is_name(c)).map_or(rest.len(), |n| n + 1),
            '+' | '-' | '*' | '/' if rest[1..].starts_with('=') => 2,
            c => c.len_utf8(),
        };
        let part = rest[..len].to_ascii_uppercase();
        if part == "REM" {
            break;
        }
        all.push(part);
        rest = rest[len..].trim_start();
    }
    all
}

/// What a line that QBNex refused has from the earlier language.
fn in_line(line: &str) -> Option<String> {
    let parts = parts(line);
    let said = |old: &str, new: &str| Some(format!("{old} is from the earlier BASIC of Ochre; write {new}"));
    for (i, p) in parts.iter().enumerate() {
        if let Some((w, new)) = WORDS.iter().find(|w| w.0 == p) {
            return said(w, new);
        }
        let next = parts.get(i + 1).map_or("", |n| n.as_str());
        match p.as_str() {
            "+=" | "-=" | "*=" | "/=" => {
                let sign = &p[..1];
                return said(&format!("x {p} 1"), &format!("x = x {sign} 1"));
            }
            "&" if i > 0 => return said("& between texts", "+"),
            "CONTINUE" if ["FOR", "DO", "WHILE"].contains(&next) => return said("CONTINUE", "_CONTINUE"),
            "RUN" if parts.get(i + 2).is_some_and(|p| p == ",") => return said("RUN with arguments", "System_Run& of the module ochre.system"),
            "RETURN" if !["", ":"].contains(&next) => return said("RETURN with a value", "NAME = value: EXIT FUNCTION"),
            _ => {}
        }
    }
    None
}

/// Explains the mistake in a line, if it is one of these.
pub fn hint(source: &str, line: u32) -> Option<String> {
    in_line(source.lines().nth(line.checked_sub(1)? as usize)?)
}

/// A word that QBNex takes for a variable without a value: its line, and what to write.
pub fn silent(source: &str) -> Option<(u32, String)> {
    let upper = source.to_ascii_uppercase();
    // What else belongs to the program may make the name.
    if upper.contains("$INCLUDE") || !SILENT.iter().any(|w| upper.contains(w)) {
        return None;
    }
    let lines: Vec<Vec<String>> = source.lines().map(parts).collect();
    SILENT
        .iter()
        .filter_map(|word| {
            let mut first = None;
            for (n, line) in lines.iter().enumerate() {
                for (i, _) in line.iter().enumerate().filter(|(_, p)| p == word) {
                    let before = i.checked_sub(1).map_or(":", |b| line[b].as_str());
                    let is_given = [":", "THEN", "ELSE", "LET"].contains(&before) && line[i + 1..].iter().any(|p| p == "=");
                    if is_given || (MAKES.contains(&before) && line[0] != "PRINT") {
                        return None;
                    }
                    first = first.or(Some(n as u32 + 1));
                }
            }
            let new = WORDS.iter().find(|w| w.0 == *word)?.1;
            first.map(|n| (n, format!("{word} is from the earlier BASIC of Ochre; write {new}")))
        })
        .min()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn earlier_words_have_a_new_name() {
        let new = |l: &str| in_line(l).map(|t| t.rsplit("write ").next().unwrap().to_owned());
        assert_eq!(new("x += 1").as_deref(), Some("x = x + 1"));
        assert_eq!(new("PRINT a$ & \"b\"").as_deref(), Some("+"));
        assert_eq!(new("IF ReadFile$(a$) = \"\" THEN").as_deref(), Some("System_ReadFile$ of the module ochre.system"));
        assert_eq!(new("RUN \"tar\", \"a\"").as_deref(), Some("System_Run& of the module ochre.system"));
        assert_eq!(new("RETURN 5").as_deref(), Some("NAME = value: EXIT FUNCTION"));
        assert_eq!([new("PRINT \"MSGBOX += \""), new("x = &HFF + n&"), new("' MSGBOX"), new("RETURN"), new("REM ASK"), new("NEXT")], [const { None }; 6]);
        assert_eq!(hint("a\nMSGBOX \"x\"", 2).as_deref(), Some("MSGBOX is from the earlier BASIC of Ochre; write Dialog_Message of the module ochre.dialog"));
        assert_eq!((hint("a", 9), hint("a", 0)), (None, None));
    }

    #[test]
    fn words_without_a_value_are_found() {
        assert_eq!(silent("PRINT 1\nIF ARGC = 0 THEN END\nPRINT ERR$").unwrap().0, 2);
        assert_eq!(silent("PRINT ARG$(1), ERR$").unwrap().0, 1);
        // Names that the program made.
        assert_eq!(silent("status = 5\nPRINT status"), None);
        assert_eq!(silent("DIM argc AS LONG\nPRINT argc"), None);
        assert_eq!(silent("INPUT \"x\", status\nPRINT status"), None);
        assert_eq!(silent("'$INCLUDE:'a.bi'\nPRINT status"), None);
        assert_eq!(silent("PRINT \"ARGC\" 'STATUS"), None);
    }
}
