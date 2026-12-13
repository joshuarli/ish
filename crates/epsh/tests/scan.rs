//! The scanner must agree with the lexer wherever the lexer succeeds.

use epsh::ast::WordPart;
use epsh::lexer::{Lexer, Token};
use epsh::scan::{Incomplete, LexemeKind, Operator, Scanner, WordShape};

const CORPUS: &[u8] = include_bytes!("../check-epsh.t");

#[derive(Debug, PartialEq, Eq)]
struct Boundary {
    kind: Kind,
    start: usize,
    end: usize,
}

#[derive(Debug, PartialEq, Eq)]
enum Kind {
    Word { expands: bool, quoted: Option<bool> },
    Assignment { expands: bool },
    Operator(Operator),
    Newline,
}

fn expands(parts: &[WordPart]) -> bool {
    parts.iter().any(|part| match part {
        WordPart::DoubleQuoted(inner) => expands(inner),
        WordPart::Param(_) | WordPart::CmdSubst(_) | WordPart::Backtick(_) | WordPart::Arith(_) => true,
        WordPart::Literal(_) | WordPart::SingleQuoted(_) | WordPart::Tilde(_) => false,
    })
}

fn operator(token: &Token) -> Option<Operator> {
    Some(match token {
        Token::Semi => Operator::Semi,
        Token::SemiSemi => Operator::SemiSemi,
        Token::Amp => Operator::Amp,
        Token::And => Operator::And,
        Token::Pipe => Operator::Pipe,
        Token::Or => Operator::Or,
        Token::LParen => Operator::LParen,
        Token::RParen => Operator::RParen,
        Token::Less => Operator::Less,
        Token::Great => Operator::Great,
        Token::DLess => Operator::DLess,
        Token::DGreat => Operator::DGreat,
        Token::LessAnd => Operator::LessAnd,
        Token::GreatAnd => Operator::GreatAnd,
        Token::LessGreat => Operator::LessGreat,
        Token::DLessDash => Operator::DLessDash,
        Token::Clobber => Operator::Clobber,
        _ => return None,
    })
}

/// Lexer boundaries in character offsets, and whether lexing reached the end.
fn lexed(text: &str) -> (Vec<Boundary>, bool) {
    let mut lexer = Lexer::new(text);
    lexer.recognize_reserved = false;
    let mut boundaries = Vec::new();
    loop {
        let Ok((token, span)) = lexer.next_token() else { return (boundaries, false) };
        let end = lexer.span().offset;
        let kind = match &token {
            Token::Eof => return (boundaries, true),
            Token::Newline => Kind::Newline,
            Token::Word(parts, quoted) => Kind::Word { expands: expands(parts), quoted: Some(*quoted) },
            Token::Assignment { value, .. } => Kind::Assignment { expands: expands(value) },
            token => Kind::Operator(operator(token).unwrap_or_else(|| panic!("unexpected token {token:?} in {text:?}"))),
        };
        boundaries.push(Boundary { kind, start: span.offset, end });
    }
}

fn scanned(text: &str) -> (Vec<Boundary>, Option<Incomplete>) {
    let chars = |byte: usize| text[..byte].chars().count();
    let mut boundaries = Vec::new();
    for lexeme in Scanner::new(text) {
        let lexeme = match lexeme {
            Ok(lexeme) => lexeme,
            Err(incomplete) => return (boundaries, Some(incomplete)),
        };
        let kind = match lexeme.kind {
            LexemeKind::Newline => Kind::Newline,
            LexemeKind::Operator(operator) => Kind::Operator(operator),
            LexemeKind::Word(WordShape { assignment: true, expands, .. }) => Kind::Assignment { expands },
            LexemeKind::Word(WordShape { quoted, expands, .. }) => Kind::Word { expands, quoted: Some(quoted) },
        };
        boundaries.push(Boundary { kind, start: chars(lexeme.start), end: chars(lexeme.end) });
    }
    (boundaries, None)
}

fn assert_agrees(text: &str) {
    assert_agrees_with(text, false);
}

fn assert_lexes_and_agrees(text: &str) {
    assert_agrees_with(text, true);
}

fn assert_agrees_with(text: &str, must_lex: bool) {
    // The lexer's character offsets skip its byte-encoding prefix character.
    if text.contains('\u{E000}') {
        return;
    }
    let (expected, complete) = lexed(text);
    assert!(complete || !must_lex, "the lexer rejects {text:?}");
    let (actual, incomplete) = scanned(text);
    if complete {
        assert_eq!(actual, expected, "scanner disagrees with the lexer on {text:?}");
        assert_eq!(incomplete, None, "scanner stopped where the lexer did not on {text:?}");
    } else {
        let shared = expected.len().min(actual.len());
        assert_eq!(actual[..shared], expected[..shared], "scanner disagrees before the lexer error on {text:?}");
    }
}

#[test]
fn scanner_matches_lexer_on_the_conformance_corpus() {
    let corpus = String::from_utf8_lossy(CORPUS);
    assert_agrees(&corpus);
    for line in corpus.lines() {
        assert_agrees(line);
        assert_agrees(line.trim_start_matches('\t'));
    }
}

const COMPLETE: &[&str] = &[
    "echo hi | grep h && nope x; git status || true &",
    "FOO=1 BAR='a b' cmd \"x\"y >out.txt 2>&1 <in <<EOF <<-EOF <> f >| g >> h <& 0",
    "echo ${x:-'}'} ${#x} ${#} ${##} ${x%%.*} ${x#\"a\"} ${x:?msg} ${x:+\"${y}\"} ${10}",
    "echo \"${x:-\"inner\" word}\" \"${x-\\}}\"",
    "echo $(echo \"$(date)\" 'q)') next",
    "echo $(echo x # c) )\n y) z",
    "echo `echo \\$x \\\\\\\\` w",
    "echo $((1 + (2 * 3))) $(($a+$(b))) $(( (1) ))",
    "echo $ $1 $@ $$ $? $- $! $name_2 a$",
    "~/bin/x ~user/y a~b ~",
    "echo a\\\nb \\\n c # comment | not an operator",
    "a=b c=\\d e\\=f 9x=1 _y= 'q'=1 x\"=\"1",
    "(cd /tmp) ; { echo; } ;; case x in a) ;; esac",
    "echo 日本 'é' | grep 語 \"ü$x\"",
    "",
    "   ",
    "#only a comment",
];

const INCOMPLETE: &[&str] = &[
    "echo 'unterminated",
    "echo \"unterminated $(x",
    "echo ${unterminated",
    "echo $((1 + 2)",
    "echo `x",
];

#[test]
fn scanner_matches_lexer_on_hand_picked_cases() {
    for case in COMPLETE {
        assert_lexes_and_agrees(case);
    }
    for case in INCOMPLETE {
        assert_agrees(case);
    }
}

#[test]
fn scanner_matches_lexer_on_combined_fragments() {
    const FRAGMENTS: &[&str] = &["a", "'b c'", "\"d $e\"", "\\f", "$(g h)", "${i:-j}", "`k`", "$((1))", "l=m", "~", "#n", "\\\n"];
    const JOINS: &[&str] = &["", " ", "|", ";", "&&", ">", "\n"];
    for first in FRAGMENTS {
        for join in JOINS {
            for second in FRAGMENTS {
                assert_agrees(&format!("{first}{join}{second}"));
                assert_agrees(&format!("\"{first}{join}{second}\""));
            }
        }
    }
}

#[test]
fn incomplete_input_reports_where_the_open_token_starts() {
    let lexemes: Vec<_> = Scanner::new("git log 'open quote").collect();
    assert_eq!(lexemes.len(), 3);
    assert_eq!(lexemes[2], Err(Incomplete { start: 8 }));
    assert_eq!(Scanner::new("echo \"$(").last(), Some(Err(Incomplete { start: 5 })));
}
