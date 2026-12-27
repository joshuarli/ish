use epsh::scan::{LexemeKind, Scanner};
use rustc_hash::FxHashMap;

/// Maps alias names to their expansion as raw shell words.
pub struct AliasMap {
    map: FxHashMap<String, Vec<String>>,
}

impl Default for AliasMap {
    fn default() -> Self {
        Self::new()
    }
}

impl AliasMap {
    pub fn new() -> Self {
        Self {
            map: FxHashMap::default(),
        }
    }

    pub fn set(&mut self, name: String, expansion: Vec<String>) {
        self.map.insert(name, expansion);
    }

    pub fn get(&self, name: &str) -> Option<&[String]> {
        self.map.get(name).map(|v| v.as_slice())
    }

    /// Every alias, in the order of the names.
    pub fn sorted(&self) -> Vec<(&str, &[String])> {
        let mut aliases: Vec<_> = self.iter().collect();
        aliases.sort_unstable_by_key(|(name, _)| *name);
        aliases
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &[String])> {
        self.map.iter().map(|(k, v)| (k.as_str(), v.as_slice()))
    }

    /// Expand aliases in the command name at the start of a command line.
    /// Returns the expanded line, or the original if no alias matched.
    /// Non-recursive: only the first word is checked. A line that already starts with the
    /// expansion of an alias that begins with its own name stays as it is.
    pub fn expand_line<'a>(&self, line: &'a str) -> std::borrow::Cow<'a, str> {
        let trimmed = line.trim_start();
        let command_name = match trimmed.split_whitespace().next() {
            Some(w) => w,
            None => return std::borrow::Cow::Borrowed(line),
        };
        if let Some(expansion) = self.get(command_name) {
            let leading_ws = &line[..line.len() - trimmed.len()];
            let rest = &trimmed[command_name.len()..];
            let expanded = expansion.join(" ");
            // The space after the name or an earlier run from history already put `fd --prune` in place of `fd`.
            let already = trimmed.strip_prefix(expanded.as_str()).is_some_and(|after| after.is_empty() || after.starts_with(char::is_whitespace));
            if already {
                return std::borrow::Cow::Borrowed(line);
            }
            std::borrow::Cow::Owned(format!("{leading_ws}{expanded}{rest}"))
        } else {
            std::borrow::Cow::Borrowed(line)
        }
    }
}

/// What the text after `alias` asks for.
#[derive(Debug, PartialEq, Eq)]
pub enum AliasRequest {
    List,
    Show(String),
    Define { name: String, expansion: Vec<String> },
}

/// Parse `[NAME [COMMAND...]]` or `NAME=COMMAND`, the form other shells use.
///
/// A command that is one quoted word with spaces in it, as in `alias la "ls -a"`, is the command line
/// between the quotes. The quotes stay only when they hold the path of a file.
pub fn parse_alias(rest: &str) -> Result<AliasRequest, String> {
    let (mut words, end) = scan_words(rest);
    match end {
        End::Text => {}
        End::Operator(operator) => {
            return Err(format!("quote the command to use `{operator}` in it"));
        }
        End::Incomplete => return Err("unterminated quote or expansion".to_owned()),
    }
    if words.is_empty() {
        return Ok(AliasRequest::List);
    }
    let first = words.remove(0);
    let (name, expansion) = match first.split_once('=') {
        Some((name, value)) if !name.is_empty() && !name.contains(['\'', '"', '\\', '$', '`']) => {
            if !words.is_empty() {
                return Err(format!("quote the command: alias {name}='{value} {}'", words.join(" ")));
            }
            let value = (!matches!(value, "" | "''" | "\"\"")).then(|| value.to_owned());
            (name.to_owned(), value.into_iter().collect())
        }
        _ if words.is_empty() => return Ok(AliasRequest::Show(first)),
        _ => (first, words),
    };
    if expansion.is_empty() {
        return Err(format!("missing expansion for '{name}'"));
    }
    let expansion = match expansion.as_slice() {
        [only] => command_line(only).unwrap_or(expansion),
        _ => expansion,
    };
    Ok(AliasRequest::Define { name, expansion })
}

/// The words of a command line that was given as one quoted word.
fn command_line(word: &str) -> Option<Vec<String>> {
    if !word.starts_with(['\'', '"']) {
        return None;
    }
    let text = unquote(word);
    let text = text.trim();
    if !text.contains(char::is_whitespace) || text.contains('/') && std::path::Path::new(text).is_file() {
        return None;
    }
    match scan_words(text) {
        (words, End::Text) => Some(words),
        // A pipeline or list. It has no words of its own, so it stays one piece.
        (_, End::Operator(_)) => Some(vec![text.to_owned()]),
        (_, End::Incomplete) => None,
    }
}

/// The text of a complete word without its quotes. Expansions stay as they are written.
pub(crate) fn unquote(word: &str) -> String {
    let mut text = String::with_capacity(word.len());
    let mut chars = word.chars().peekable();
    let mut quote = None;
    while let Some(c) = chars.next() {
        match (quote, c) {
            (None, '\'' | '"') => quote = Some(c),
            (Some(open), _) if c == open => quote = None,
            (Some('"'), '\\') => match chars.next_if(|next| matches!(next, '"' | '\\' | '$' | '`')) {
                Some(escaped) => text.push(escaped),
                None => text.push(c),
            },
            (None, '\\') => text.extend(chars.next()),
            _ => text.push(c),
        }
    }
    text
}

/// `alias NAME COMMAND`, in a form that defines the same alias again.
pub fn format_alias(name: &str, expansion: &[String]) -> String {
    match expansion {
        [only] if !matches!(scan_words(only), (words, End::Text) if words.len() == 1) => {
            format!("alias {name} '{}'", only.replace('\'', "'\\''"))
        }
        _ => format!("alias {name} {}", expansion.join(" ")),
    }
}

enum End {
    Text,
    Operator(String),
    Incomplete,
}

/// Split a shell fragment into its raw words, keeping quotes and substitutions, up to a comment, a newline,
/// an operator, or an unterminated word.
fn scan_words(source: &str) -> (Vec<String>, End) {
    let mut words = Vec::new();
    for lexeme in Scanner::new(source) {
        let Ok(lexeme) = lexeme else {
            return (words, End::Incomplete);
        };
        let text = &source[lexeme.start..lexeme.end];
        match lexeme.kind {
            LexemeKind::Word(_) => words.push(text.to_owned()),
            LexemeKind::Newline => break,
            LexemeKind::Operator(_) => return (words, End::Operator(text.to_owned())),
        }
    }
    (words, End::Text)
}

pub fn expand_command_line<'a>(line: &'a str, aliases: &AliasMap) -> std::borrow::Cow<'a, str> {
    let trimmed = line.trim_start();
    let leading = &line[..line.len() - trimmed.len()];
    if let Some(after_bang) = trimmed.strip_prefix('!')
        && after_bang.chars().next().is_some_and(char::is_whitespace)
    {
        return match aliases.expand_line(&trimmed[1..]) {
            std::borrow::Cow::Borrowed(_) => std::borrow::Cow::Borrowed(line),
            std::borrow::Cow::Owned(expanded) => {
                std::borrow::Cow::Owned(format!("{leading}!{expanded}"))
            }
        };
    }
    aliases.expand_line(line)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn define(rest: &str) -> (String, Vec<String>) {
        match parse_alias(rest) {
            Ok(AliasRequest::Define { name, expansion }) => (name, expansion),
            other => panic!("{rest}: {other:?}"),
        }
    }

    #[test]
    fn an_alias_that_starts_with_its_own_name_expands_once() {
        let mut aliases = AliasMap::new();
        for rest in ["fd fd --prune", "fdh fd --prune -H", "ls ls"] {
            let (name, expansion) = define(rest);
            aliases.set(name, expansion);
        }
        for (typed, runs) in [
            ("fd x", "fd --prune x"),
            ("fd --prune x", "fd --prune x"),
            ("  fd --prune", "  fd --prune"),
            ("! fd x", "! fd --prune x"),
            ("! fd --prune x", "! fd --prune x"),
            ("fd --prune-not x", "fd --prune --prune-not x"),
            ("fdh x", "fd --prune -H x"),
            ("ls x", "ls x"),
        ] {
            let once = expand_command_line(typed, &aliases).into_owned();
            assert_eq!(once, runs, "{typed}");
            assert_eq!(expand_command_line(&once, &aliases), once, "{typed} run again from history");
        }
    }

    #[test]
    fn one_quoted_word_is_the_command_line_between_the_quotes() {
        for (rest, name, words) in [
            ("gs git status", "gs", &["git", "status"][..]),
            ("..  \"cd ..\"", "..", &["cd", ".."]),
            ("la 'ls -a'", "la", &["ls", "-a"]),
            ("la='ls -a'", "la", &["ls", "-a"]),
            ("la=\"ls -a\"", "la", &["ls", "-a"]),
            ("g=git", "g", &["git"]),
            ("e \"echo \\\"a  b\\\"\"", "e", &["echo", "\"a  b\""]),
            ("e 'echo \"a  b\"'", "e", &["echo", "\"a  b\""]),
            ("top \"ls -S | head\"", "top", &["ls -S | head"]),
            ("x echo \"a b\"", "x", &["echo", "\"a b\""]),
            ("say 'echo \"it'\\''s\" | cat'", "say", &["echo \"it's\" | cat"]),
            ("x 'ls'", "x", &["'ls'"]),
            ("gs git status # comment", "gs", &["git", "status"]),
        ] {
            let (defined, expansion) = define(rest);
            assert_eq!((defined.as_str(), expansion.as_slice()), (name, words.iter().map(|word| word.to_string()).collect::<Vec<_>>().as_slice()), "{rest}");
            let AliasRequest::Define { expansion: again, .. } =
                parse_alias(format_alias(name, &expansion).strip_prefix("alias ").unwrap()).unwrap()
            else {
                panic!("{rest}: the listed form defines nothing")
            };
            assert_eq!(again, expansion, "{rest}: the listed form defines another alias");
        }
    }

    #[test]
    fn a_quoted_path_with_spaces_stays_one_word() {
        let directory = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(".work/tmp/alias path");
        std::fs::create_dir_all(&directory).unwrap();
        let tool = directory.join("my tool");
        std::fs::write(&tool, "").unwrap();
        let word = format!("'{}'", tool.display());
        assert_eq!(define(&format!("tool {word}")).1, [word]);
        std::fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn a_command_that_cannot_be_kept_whole_is_an_error() {
        for (rest, hint) in [
            ("top ls -S | head", "`|`"),
            ("both make && make test", "`&&`"),
            ("la=ls -a", "alias la='ls -a'"),
            ("la=", "missing expansion"),
            ("la=''", "missing expansion"),
            ("la 'ls -a", "unterminated"),
        ] {
            let error = parse_alias(rest).unwrap_err();
            assert!(error.contains(hint), "{rest}: {error}");
        }
        assert_eq!(parse_alias(""), Ok(AliasRequest::List));
        assert_eq!(parse_alias("la"), Ok(AliasRequest::Show("la".to_owned())));
    }
}
