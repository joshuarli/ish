//! Syntax highlighting spans for the input line.
//!
//! Spans come from the epsh scanner, so they follow the same word and
//! operator boundaries as execution without allocating per keystroke.
//! Nothing is evaluated: the caller classifies each static command word, and
//! words with expansions stay unstyled.

use epsh::scan::{LexemeKind, Operator, ReservedWord, Scanner};

/// The small fixed set of styles the input line uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    KnownCommand,
    UnknownCommand,
    Quoted,
    Operator,
    /// Syntax the interactive prompt refuses before evaluation: background
    /// jobs, subshells, compound commands, and function definitions.
    Refused,
}

impl Style {
    pub fn sgr(self) -> &'static str {
        match self {
            Style::KnownCommand => "\x1b[32m",
            Style::UnknownCommand | Style::Refused => "\x1b[31m",
            Style::Quoted => "\x1b[33m",
            Style::Operator => "\x1b[36m",
        }
    }
}

/// A styled byte range of the input line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub style: Style,
}

/// Replace `spans` with the styled ranges of `text`, in order and without
/// overlap. `command_known` classifies each unquoted static command word.
/// Input that stops scanning, such as an unterminated quote, keeps the spans
/// before it and is not marked as an error.
pub fn highlight_into(text: &str, spans: &mut Vec<Span>, mut command_known: impl FnMut(&str) -> bool) {
    spans.clear();
    let mut command_position = true;
    let mut redirect_target = false;
    for lexeme in Scanner::new(text) {
        let Ok(lexeme) = lexeme else { return };
        let (start, end) = (lexeme.start, lexeme.end);
        match lexeme.kind {
            LexemeKind::Word(shape) => {
                let word = &text[start..end];
                if std::mem::take(&mut redirect_target) || !command_position || shape.assignment {
                    if shape.quoted {
                        push_quoted(spans, word, start);
                    }
                    continue;
                }
                command_position = false;
                if shape.quoted || shape.expands {
                    if shape.quoted {
                        push_quoted(spans, word, start);
                    }
                } else {
                    match ReservedWord::parse(word) {
                        Some(ReservedWord::Bang) => {
                            spans.push(Span { start, end, style: Style::Operator });
                            command_position = true;
                        }
                        Some(_) => spans.push(Span { start, end, style: Style::Refused }),
                        None => {
                            let style = if command_known(word) { Style::KnownCommand } else { Style::UnknownCommand };
                            spans.push(Span { start, end, style });
                        }
                    }
                }
            }
            LexemeKind::Operator(operator) if operator.is_redirection() => {
                spans.push(Span { start, end, style: Style::Operator });
                redirect_target = true;
            }
            LexemeKind::Operator(Operator::Pipe | Operator::And | Operator::Or | Operator::Semi) => {
                spans.push(Span { start, end, style: Style::Operator });
                command_position = true;
            }
            LexemeKind::Operator(_) => {
                spans.push(Span { start, end, style: Style::Refused });
                command_position = true;
            }
            LexemeKind::Newline => command_position = true,
        }
    }
}

/// Mark the quoted regions inside one scanned word.
fn push_quoted(spans: &mut Vec<Span>, word: &str, offset: usize) {
    let bytes = word.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'\\' => index += 2,
            quote @ (b'\'' | b'"') => {
                let start = index;
                index += 1;
                while index < bytes.len() && bytes[index] != quote {
                    index += if quote == b'"' && bytes[index] == b'\\' { 2 } else { 1 };
                }
                index = (index + 1).min(bytes.len());
                spans.push(Span { start: offset + start, end: offset + index, style: Style::Quoted });
            }
            _ => index += 1,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Span, Style, highlight_into};

    fn styled(text: &str) -> Vec<(&str, Style)> {
        let mut spans = Vec::new();
        highlight_into(text, &mut spans, |name| matches!(name, "echo" | "git" | "grep" | "cd"));
        spans.iter().map(|Span { start, end, style }| (&text[*start..*end], *style)).collect()
    }

    #[test]
    fn every_command_position_is_classified() {
        assert_eq!(
            styled("echo hi | grep h && nope x; git status"),
            [
                ("echo", Style::KnownCommand),
                ("|", Style::Operator),
                ("grep", Style::KnownCommand),
                ("&&", Style::Operator),
                ("nope", Style::UnknownCommand),
                (";", Style::Operator),
                ("git", Style::KnownCommand),
            ]
        );
    }

    #[test]
    fn assignments_redirections_and_quotes() {
        assert_eq!(
            styled("FOO='a b' echo \"x\"y >out.txt 'z'"),
            [
                ("'a b'", Style::Quoted),
                ("echo", Style::KnownCommand),
                ("\"x\"", Style::Quoted),
                (">", Style::Operator),
                ("'z'", Style::Quoted),
            ]
        );
    }

    #[test]
    fn refused_syntax_is_marked_but_arguments_named_like_keywords_are_not() {
        assert_eq!(styled("sleep 1 &"), [("sleep", Style::UnknownCommand), ("&", Style::Refused)]);
        assert_eq!(styled("for x in a; do echo; done")[0], ("for", Style::Refused));
        assert_eq!(styled("(cd /tmp)")[0], ("(", Style::Refused));
        assert_eq!(styled("echo for if {"), [("echo", Style::KnownCommand)]);
        assert_eq!(styled("! grep x"), [("!", Style::Operator), ("grep", Style::KnownCommand)]);
    }

    #[test]
    fn incomplete_input_keeps_earlier_spans_without_an_error() {
        assert_eq!(styled("echo 'unterminated"), [("echo", Style::KnownCommand)]);
        assert_eq!(styled("git log |"), [("git", Style::KnownCommand), ("|", Style::Operator)]);
    }

    #[test]
    fn dynamic_command_words_are_not_classified() {
        assert_eq!(styled("$EDITOR file"), []);
        assert_eq!(styled("\"$HOME\"/bin/x"), [("\"$HOME\"", Style::Quoted)]);
    }

    #[test]
    fn spans_are_byte_ranges_for_wide_text() {
        assert_eq!(styled("echo 日本 'é' | grep 語"), [
            ("echo", Style::KnownCommand),
            ("'é'", Style::Quoted),
            ("|", Style::Operator),
            ("grep", Style::KnownCommand),
        ]);
    }
}
