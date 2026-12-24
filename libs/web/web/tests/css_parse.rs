use web::css::tokenizer::{Tok, tokenize};

#[test]
fn tokens() {
    use Tok::*;
    let t = tokenize("a-b f( @media #id #1x 'q\\'s' \"d\" 12 -3.5 +.5e2 50% 10px 1e3em , : ; [ ] { } ( ) ~ /* c */ <!-- -->");
    let t: Vec<_> = t.into_iter().filter(|x| *x != Ws).collect();
    assert_eq!(
        t,
        vec![
            Ident("a-b".into()),
            Function("f".into()),
            AtKeyword("media".into()),
            Hash("id".into(), true),
            Hash("1x".into(), false),
            Str("q's".into()),
            Str("d".into()),
            Number(12.0, true),
            Number(-3.5, false),
            Number(50.0, false),
            Percentage(50.0),
            Dimension(10.0, "px".into()),
            Dimension(1000.0, "em".into()),
            Comma,
            Colon,
            Semicolon,
            LBracket,
            RBracket,
            LBrace,
            RBrace,
            LParen,
            RParen,
            Delim('~'),
            Cdo,
            Cdc,
        ]
    );
}

#[test]
fn escapes_urls_and_bad_tokens() {
    assert_eq!(tokenize("\\41 x"), vec![Tok::Ident("Ax".into())]);
    assert_eq!(tokenize("\\0"), vec![Tok::Ident("\u{FFFD}".into())]);
    assert_eq!(tokenize("\\110000"), vec![Tok::Ident("\u{FFFD}".into())]);
    assert_eq!(tokenize("url( a.png )"), vec![Tok::Url("a.png".into())]);
    assert_eq!(tokenize("url(\"a b.png\")"), vec![Tok::Function("url".into()), Tok::Str("a b.png".into()), Tok::RParen]);
    assert_eq!(tokenize("url(a b)"), vec![Tok::BadUrl]);
    assert_eq!(tokenize("url(a(b)x"), vec![Tok::BadUrl, Tok::Ident("x".into())]);
    assert_eq!(tokenize("'abc\ndef'")[0], Tok::BadStr);
    assert_eq!(tokenize("'never closed"), vec![Tok::Str("never closed".into())]);
    assert_eq!(tokenize("/* never closed"), vec![]);
    assert_eq!(tokenize("1e999px"), vec![Tok::Dimension(f64::INFINITY, "px".into())]);
}
