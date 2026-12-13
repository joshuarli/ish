//! Argument-aware completion: options of ish builtins and Git refs.
//!
//! The command being completed comes from the epsh lexer, never from
//! evaluation; a word with expansions is kept only as an unknown operand.

use crate::alias::AliasMap;
use crate::complete::Completions;
use crate::static_word::static_word;
use epsh::lexer::{Lexer, Token};
use std::path::{Path, PathBuf};

const MAX_REFS: usize = 4096;
const MAX_REF_DEPTH: usize = 16;
const WRAPPERS: &[&str] = &["sudo", "doas"];

/// The simple command around the completion word: its command name and the
/// arguments before the word. An argument with expansions is `None`.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct CommandWords {
    command: String,
    args: Vec<Option<String>>,
}

/// How argument candidates combine with filesystem paths.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ArgumentCandidates {
    /// Offer only the candidates added; paths do not apply here.
    Exclusive,
    /// Offer the candidates added together with paths in the working directory.
    WithPaths,
    /// No argument rule applies; complete paths as usual.
    Paths,
}

/// Find the simple command that the text before the completion word belongs
/// to. Returns `None` when the word is in command position, the command name
/// is dynamic, or the text does not lex.
pub(crate) fn command_words(before_word: &str, aliases: &AliasMap) -> Option<CommandWords> {
    let mut lexer = Lexer::new(before_word);
    lexer.recognize_reserved = false;
    let mut words: Vec<Option<String>> = Vec::new();
    let mut redirect_target = false;
    loop {
        let (token, _) = lexer.next_token().ok()?;
        match token {
            Token::Eof => break,
            Token::Word(parts, _) => {
                if std::mem::take(&mut redirect_target) {
                    continue;
                }
                words.push(static_word(&parts));
            }
            Token::Assignment { .. } if words.is_empty() => {}
            Token::Assignment { .. } => words.push(None),
            token if token.is_redir() => redirect_target = true,
            _ => {
                words.clear();
                redirect_target = false;
            }
        }
    }

    let mut words = words.into_iter().peekable();
    while words.next_if(|word| word.as_deref().is_some_and(|word| WRAPPERS.contains(&word))).is_some() {
        while words.next_if(|word| word.as_deref().is_some_and(|word| word.starts_with('-'))).is_some() {}
    }
    let command = words.next()??;
    let mut args: Vec<Option<String>> = Vec::new();
    let command = match aliases.get(&command).and_then(|expansion| expansion.split_first()) {
        Some((name, rest)) => {
            args.extend(rest.iter().cloned().map(Some));
            name.clone()
        }
        None => command,
    };
    args.extend(words);
    Some(CommandWords { command, args })
}

/// Add candidates for `partial`, the unquoted text of the word being completed.
pub(crate) fn complete_arguments(words: &CommandWords, partial: &str, cwd: &Path, comp: &mut Completions) -> ArgumentCandidates {
    if partial.starts_with('-') {
        return complete_builtin_options(&words.command, partial, comp);
    }
    if words.command == "git" {
        return complete_git(&words.args, partial, cwd, comp);
    }
    ArgumentCandidates::Paths
}

fn complete_builtin_options(command: &str, partial: &str, comp: &mut Completions) -> ArgumentCandidates {
    let Some(help) = crate::builtin::help(command) else {
        return ArgumentCandidates::Paths;
    };
    let before = comp.len();
    for option in help_options(&help) {
        if option.starts_with(partial) {
            comp.push(option, false, false, false);
        }
    }
    if comp.len() > before { ArgumentCandidates::Exclusive } else { ArgumentCandidates::Paths }
}

/// Option spellings named in builtin help text, such as `-n` and `--into`.
/// Upper-case placeholders such as `-SIGNAL` are not options.
fn help_options(help: &str) -> impl Iterator<Item = &str> {
    help.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-')).filter(|token| {
        let body = token.trim_start_matches('-');
        let dashes = token.len() - body.len();
        let placeholder = body.len() > 1 && !body.bytes().any(|byte| byte.is_ascii_lowercase());
        matches!(dashes, 1 | 2) && body.bytes().next().is_some_and(|byte| byte.is_ascii_alphanumeric()) && !placeholder
    })
}

#[derive(Clone, Copy)]
enum GitOperand {
    Refs,
    RefsOrPaths,
    RemoteThenRefs,
}

fn git_operand(subcommand: &str) -> Option<GitOperand> {
    match subcommand {
        "switch" | "merge" | "rebase" | "branch" | "cherry-pick" => Some(GitOperand::Refs),
        "checkout" | "diff" | "log" | "show" | "reset" => Some(GitOperand::RefsOrPaths),
        "push" | "pull" | "fetch" => Some(GitOperand::RemoteThenRefs),
        _ => None,
    }
}

fn complete_git(args: &[Option<String>], partial: &str, cwd: &Path, comp: &mut Completions) -> ArgumentCandidates {
    if partial.starts_with(['~', '.', '/']) {
        return ArgumentCandidates::Paths;
    }
    let mut repository = cwd.to_path_buf();
    let mut args = args.iter();
    let subcommand = loop {
        let Some(Some(arg)) = args.next() else {
            return ArgumentCandidates::Paths;
        };
        match arg.as_str() {
            "-C" => match args.next() {
                Some(Some(directory)) => repository = repository.join(directory),
                _ => return ArgumentCandidates::Paths,
            },
            "-c" => {
                args.next();
            }
            "--git-dir" | "--work-tree" => return ArgumentCandidates::Paths,
            arg if arg.starts_with("--git-dir=") || arg.starts_with("--work-tree=") => return ArgumentCandidates::Paths,
            arg if arg.starts_with('-') => {}
            arg => break arg,
        }
    };
    let Some(operand) = git_operand(subcommand) else {
        return ArgumentCandidates::Paths;
    };
    let mut positional = 0;
    for arg in args {
        match arg.as_deref() {
            Some("--") => return ArgumentCandidates::Paths,
            Some(arg) if arg.starts_with('-') => {}
            _ => positional += 1,
        }
    }
    let Some(common_dir) = common_git_dir(&repository) else {
        return ArgumentCandidates::Paths;
    };

    let mut names = Vec::new();
    match operand {
        GitOperand::RemoteThenRefs if positional == 0 => remote_names(&common_dir, &mut names),
        GitOperand::RemoteThenRefs => {
            ref_names(&common_dir, "refs/heads/", &mut names);
            ref_names(&common_dir, "refs/tags/", &mut names);
        }
        GitOperand::Refs | GitOperand::RefsOrPaths => {
            ref_names(&common_dir, "refs/heads/", &mut names);
            ref_names(&common_dir, "refs/tags/", &mut names);
            ref_names(&common_dir, "refs/remotes/", &mut names);
        }
    }
    let before = comp.len();
    for name in names.iter().filter(|name| name.starts_with(partial)) {
        comp.push(name, false, false, false);
    }
    let found = comp.len() > before;
    match operand {
        GitOperand::RefsOrPaths if !partial.contains('/') => ArgumentCandidates::WithPaths,
        _ if found => ArgumentCandidates::Exclusive,
        _ => ArgumentCandidates::Paths,
    }
}

/// The directory holding refs shared by every worktree of the repository
/// that contains `directory`.
fn common_git_dir(directory: &Path) -> Option<PathBuf> {
    let git_dir = crate::prompt::find_git_dir(directory, None, None)?.git_dir;
    match std::fs::read_to_string(git_dir.join("commondir")) {
        Ok(relative) => Some(git_dir.join(relative.trim())),
        Err(_) => Some(git_dir),
    }
}

/// Short names of refs under `namespace`, from loose files and packed-refs.
/// Remote `HEAD` aliases are omitted; the walk ignores symlinks and stops at
/// `MAX_REFS` names or `MAX_REF_DEPTH` directories.
fn ref_names(common_dir: &Path, namespace: &str, names: &mut Vec<String>) {
    let mut pending = vec![(common_dir.join(namespace), String::new(), 0)];
    while let Some((directory, prefix, depth)) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&directory) else { continue };
        for entry in entries.flatten() {
            if names.len() >= MAX_REFS {
                return;
            }
            let Ok(file_type) = entry.file_type() else { continue };
            let Some(name) = entry.file_name().to_str().map(|name| format!("{prefix}{name}")) else { continue };
            if file_type.is_dir() && depth < MAX_REF_DEPTH {
                pending.push((entry.path(), format!("{name}/"), depth + 1));
            } else if file_type.is_file() {
                push_ref_name(names, namespace, name);
            }
        }
    }
    let Ok(packed) = std::fs::read_to_string(common_dir.join("packed-refs")) else { return };
    for line in packed.lines() {
        if names.len() >= MAX_REFS {
            return;
        }
        let Some((_, reference)) = line.split_once(' ') else { continue };
        if let Some(name) = reference.strip_prefix(namespace) {
            push_ref_name(names, namespace, name.to_owned());
        }
    }
}

fn push_ref_name(names: &mut Vec<String>, namespace: &str, name: String) {
    let remote_head = namespace == "refs/remotes/" && name.ends_with("/HEAD");
    if !remote_head && !names.contains(&name) {
        names.push(name);
    }
}

/// Remote names from `[remote "NAME"]` sections of the repository config.
fn remote_names(common_dir: &Path, names: &mut Vec<String>) {
    let Ok(config) = std::fs::read_to_string(common_dir.join("config")) else { return };
    for line in config.lines() {
        let Some(name) = line.trim().strip_prefix("[remote \"").and_then(|rest| rest.strip_suffix("\"]")) else { continue };
        if !names.iter().any(|known| known == name) {
            names.push(name.to_owned());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{ArgumentCandidates, CommandWords, command_words, complete_arguments, help_options};
    use crate::alias::AliasMap;
    use crate::complete::Completions;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn words(command: &str, args: &[Option<&str>]) -> CommandWords {
        CommandWords { command: command.to_owned(), args: args.iter().map(|arg| arg.map(str::to_owned)).collect() }
    }

    fn names(comp: &Completions) -> Vec<String> {
        let mut names: Vec<String> = comp.entries.iter().map(|entry| comp.entry_name(entry).to_owned()).collect();
        names.sort();
        names
    }

    fn scratch() -> PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(".work/tmp/arg-complete-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(path: &Path, content: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }

    fn repository() -> PathBuf {
        let root = scratch();
        let git = root.join(".git");
        let id = "0123456789abcdef0123456789abcdef01234567";
        write(&git.join("HEAD"), "ref: refs/heads/main\n");
        write(&git.join("refs/heads/main"), id);
        write(&git.join("refs/heads/feature/login"), id);
        write(&git.join("refs/remotes/origin/HEAD"), "ref: refs/remotes/origin/main\n");
        write(&git.join("refs/remotes/origin/main"), id);
        write(&git.join("packed-refs"), &format!("# pack-refs with: peeled\n{id} refs/tags/v1.0\n^{id}\n{id} refs/heads/fix-typo\n{id} refs/remotes/upstream/main\n"));
        write(&git.join("config"), "[core]\n\tbare = false\n[remote \"origin\"]\n\turl = x\n[remote \"upstream\"]\n\turl = y\n");
        root
    }

    #[test]
    fn command_words_follow_the_last_simple_command() {
        let aliases = AliasMap::new();
        assert_eq!(command_words("echo hi | git checkout ", &aliases), Some(words("git", &[Some("checkout")])));
        assert_eq!(command_words("make && FOO=1 git -C repo log ", &aliases), Some(words("git", &[Some("-C"), Some("repo"), Some("log")])));
        assert_eq!(command_words("git diff >out.txt 'a b' ", &aliases), Some(words("git", &[Some("diff"), Some("a b")])));
        assert_eq!(command_words("sudo -E git switch ", &aliases), Some(words("git", &[Some("switch")])));
        assert_eq!(command_words("git show $(echo HEAD) ", &aliases), Some(words("git", &[Some("show"), None])));
        assert_eq!(command_words("ls; ", &aliases), None);
        assert_eq!(command_words("$EDITOR ", &aliases), None);
        assert_eq!(command_words("", &aliases), None);
    }

    #[test]
    fn command_words_expand_one_alias() {
        let mut aliases = AliasMap::new();
        aliases.set("gco".to_owned(), vec!["git".to_owned(), "checkout".to_owned()]);
        assert_eq!(command_words("gco ", &aliases), Some(words("git", &[Some("checkout")])));
    }

    #[test]
    fn help_options_name_flags_but_not_placeholders() {
        let help = crate::builtin::help("cp").unwrap();
        let options: Vec<&str> = help_options(&help).collect();
        for expected in ["--into", "--replace", "-n", "--no-clobber", "-j", "--jobs", "-h", "--help"] {
            assert!(options.contains(&expected), "cp help lacks {expected}: {options:?}");
        }
        let kill = crate::builtin::help("kill").unwrap();
        let options: Vec<&str> = help_options(&kill).collect();
        assert!(options.contains(&"-l") && options.contains(&"-s"), "{options:?}");
        assert!(!options.contains(&"-SIGNAL"), "{options:?}");
    }

    #[test]
    fn builtin_options_complete_exclusively() {
        let mut comp = Completions::new();
        let outcome = complete_arguments(&words("cp", &[]), "--re", Path::new("/"), &mut comp);
        assert_eq!(outcome, ArgumentCandidates::Exclusive);
        assert_eq!(names(&comp), ["--replace"]);

        let mut comp = Completions::new();
        let outcome = complete_arguments(&words("not-a-builtin", &[]), "--re", Path::new("/"), &mut comp);
        assert_eq!(outcome, ArgumentCandidates::Paths);
        assert!(comp.is_empty());
    }

    #[test]
    fn git_refs_come_from_loose_and_packed_refs() {
        let repo = repository();
        let mut comp = Completions::new();
        let outcome = complete_arguments(&words("git", &[Some("switch")]), "", &repo, &mut comp);
        assert_eq!(outcome, ArgumentCandidates::Exclusive);
        assert_eq!(names(&comp), ["feature/login", "fix-typo", "main", "origin/main", "upstream/main", "v1.0"]);

        let mut comp = Completions::new();
        complete_arguments(&words("git", &[Some("rebase")]), "f", &repo.join("sub"), &mut comp);
        assert_eq!(names(&comp), ["feature/login", "fix-typo"]);
    }

    #[test]
    fn git_checkout_mixes_refs_with_paths_until_a_slash() {
        let repo = repository();
        let mut comp = Completions::new();
        assert_eq!(complete_arguments(&words("git", &[Some("checkout")]), "ma", &repo, &mut comp), ArgumentCandidates::WithPaths);
        assert_eq!(names(&comp), ["main"]);

        let mut comp = Completions::new();
        assert_eq!(complete_arguments(&words("git", &[Some("checkout")]), "origin/", &repo, &mut comp), ArgumentCandidates::Exclusive);
        assert_eq!(names(&comp), ["origin/main"]);

        let mut comp = Completions::new();
        assert_eq!(complete_arguments(&words("git", &[Some("checkout"), Some("main"), Some("--")]), "ma", &repo, &mut comp), ArgumentCandidates::Paths);
        assert!(comp.is_empty());
    }

    #[test]
    fn git_push_offers_remotes_then_branches() {
        let repo = repository();
        let mut comp = Completions::new();
        complete_arguments(&words("git", &[Some("push")]), "", &repo, &mut comp);
        assert_eq!(names(&comp), ["origin", "upstream"]);

        let mut comp = Completions::new();
        complete_arguments(&words("git", &[Some("push"), Some("-u"), Some("origin")]), "fe", &repo, &mut comp);
        assert_eq!(names(&comp), ["feature/login"]);
    }

    #[test]
    fn git_worktree_reads_refs_from_the_common_directory() {
        let repo = repository();
        let worktree = scratch();
        let private = repo.join(".git/worktrees/wt");
        write(&private.join("HEAD"), "ref: refs/heads/feature/login\n");
        write(&private.join("commondir"), "../..\n");
        write(&worktree.join(".git"), &format!("gitdir: {}\n", private.display()));
        let mut comp = Completions::new();
        complete_arguments(&words("git", &[Some("merge")]), "ma", &worktree, &mut comp);
        assert_eq!(names(&comp), ["main"]);
    }

    #[test]
    fn git_refs_are_read_fresh_on_every_completion() {
        let repo = repository();
        let mut comp = Completions::new();
        complete_arguments(&words("git", &[Some("switch")]), "new", &repo, &mut comp);
        assert!(comp.is_empty());
        write(&repo.join(".git/refs/heads/new-branch"), "0123456789abcdef0123456789abcdef01234567");
        complete_arguments(&words("git", &[Some("switch")]), "new", &repo, &mut comp);
        assert_eq!(names(&comp), ["new-branch"]);
    }

    #[test]
    fn git_outside_a_repository_and_unknown_subcommands_fall_back_to_paths() {
        let outside = scratch();
        write(&outside.join(".git"), "not a gitdir pointer\n");
        let mut comp = Completions::new();
        assert_eq!(complete_arguments(&words("git", &[Some("switch")]), "", &outside, &mut comp), ArgumentCandidates::Paths);
        let repo = repository();
        assert_eq!(complete_arguments(&words("git", &[Some("add")]), "", &repo, &mut comp), ArgumentCandidates::Paths);
        assert_eq!(complete_arguments(&words("git", &[]), "", &repo, &mut comp), ArgumentCandidates::Paths);
        assert!(comp.is_empty());
    }
}
