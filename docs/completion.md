# Completion

Tab completion chooses command names, builtins, aliases, SSH hosts, or filesystem
paths from the current input. A blank input starts `cd`; after `cd`, only
directories are offered. SSH host names come from `~/.ssh/config` and
`~/.ssh/known_hosts`.

After a command name, some arguments complete from what the command accepts.
The command and its earlier arguments come from the epsh lexer over the text
before the word: the last simple command after `|`, `;`, `&&` or `||`, with
leading assignments, redirection targets and a leading `sudo` or `doas`
skipped, and one alias expanded. Words with expansions are never evaluated.

- A word starting with `-` after an ish or epsh builtin completes that
  builtin's options, read from its help text.
- After `git switch`, `merge`, `rebase`, `branch` or `cherry-pick`, refs
  complete: local branches, tags and remote-tracking branches. After `git
  checkout`, `diff`, `log`, `show` or `reset`, refs complete together with
  files until the word contains `/`, and only refs after that. After `git
  push`, `pull` or `fetch`, the first operand completes remote names and
  later ones branches and tags. `--` and `--git-dir` return to path
  completion; `-C DIR` selects the repository.
- Refs are read in-process on each Tab from loose refs and `packed-refs` in
  the repository's common directory, so linked worktrees and new branches
  appear without caching. The walk ignores symlinks and stops at 4096 refs or
  16 directory levels.

When no argument rule applies, or it finds nothing, completion falls back to
paths.

Candidates match the word text before the cursor. Accepting a candidate
replaces the whole word around the cursor, including any closing quote, and
leaves later arguments unchanged. An accepted completion is one undo step; a
cancelled one adds none.

Filesystem candidates use case-sensitive prefix matches first. Case-insensitive
substring matches are offered only when there are no prefix matches. Hidden entries are
omitted unless the typed prefix begins with `.`, and directory-only contexts
exclude other entries. Path candidates are sorted by modification time, newest
first, with case-insensitive name order for ties. Duplicate names are removed.

Partial path components can resolve to more than one directory. Each
component expands to at most 64 directories, the first in path order; matches
beyond that bound are dropped while the directory is read, so nested broad
prefixes cannot multiply traversal. Completion stays in-process. Entry metadata uses
`fstatat` against an opened directory, and candidate buffers are reused.

The implementation and ordering tests are in
[`src/complete.rs`](../src/complete.rs). Input handling and the completion UI
are in [`src/editor.rs`](../src/editor.rs) and [`src/render.rs`](../src/render.rs);
shell-level coverage is in [`tests/integration.rs`](../tests/integration.rs)
and the [PTY tests](../tests/pty.rs).
