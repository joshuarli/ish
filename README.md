# ish

ish is an interactive shell for macOS and Linux. It provides a prompt, line
editing, history search, completion, aliases, job control, and in-process
file commands.

ish is interactive. It does not run script files. `ish -c COMMAND` runs a
command string with ish's built-in epsh engine, inside the ish process, so
tools such as `ssh`, `scp`, `cron`, and `make` can use ish as a login shell.

## Install

Download a pre-release archive for your platform from
[GitHub Releases](https://github.com/joshuarli/ish/releases), extract it,
rename the executable to `ish`, and place it on your `PATH`.

```sh
ish
```

`ish -h` or `ish --help` shows the complete command-line reference and examples. `-c COMMAND` runs a command with
epsh, `--config PATH` selects a config file, `--no-config` skips config
loading, and `-V` prints the version.

## Configuration

By default, ish reads `~/.config/ish/config.ish`. If `HOME` is unset, it
checks `/etc/ish/config.ish`. Use `--config PATH` to select another file.

The file supports `set` and `alias` directives. Quote values that contain
spaces. `$NAME` is expanded when the config loads. Lines beginning with `#`
are comments.

```sh
set EDITOR nvim
set GREETING "hello $USER"
alias gs git status
alias .. "cd .."
alias big 'ls -S | head'
```

An alias can also be written `alias gs='git status'`.

## Interactive use

The prompt shows the user, host, shortened working directory, Git branch, and
last command status. A red `*` marks a dirty `denv` environment.

Input is colored as you type: the command word is green when ish can run it
and red when it cannot, quoted text and operators have their own colors, and
syntax ish refuses, such as `&` or a subshell, is shown in red before you press
Enter. Enter still decides what runs.

| Key | Action |
|---|---|
| Up / Down | Move through wrapped input; search history at the input boundary |
| Ctrl+R | Search history |
| Tab | Complete commands, hosts, files, directories, Git refs, or builtin options |
| Ctrl+A / Ctrl+E | Move to the start / end of the line |
| Ctrl+W / Ctrl+Delete | Delete the previous word |
| Alt+D | Delete the next word |
| Ctrl+U / Ctrl+K | Delete to the start / end of the line |
| Ctrl+Y | Restore the last killed text |
| Ctrl+_ / Alt+R | Undo / redo line edits |
| Ctrl+Backspace | Pick a recent directory |
| Left / Right | Move by character; Ctrl+Left / Ctrl+Right move by word |
| Ctrl+Right (end of input) | Accept the next word of the history suggestion; Right accepts the whole suggestion |
| Ctrl+C / Ctrl+D | Cancel input / delete forward or exit on an empty line |
| Ctrl+L | Clear the screen |
| Ctrl+Z | Suspend the foreground job |
| Ctrl+P | Write a layout dump under `~/.cache/ish/` |

Tab completion filters as you type and prefers prefix matches. Recent files
appear first, and SSH host completion reads `~/.ssh/config` and
`~/.ssh/known_hosts`. Use arrows or Tab to move through results, Enter to
accept, and Escape to cancel.

Ctrl+R opens history search. Type to filter, use Up and Down to navigate,
Enter to accept, and Escape to cancel. History is saved in
`~/.local/share/ish/history.log` as a checksummed binary journal. Use `history`
to inspect saved commands and `history reset` to clear them; editing the journal
as text corrupts its records.

## Commands

ish runs external programs and a small set of shell commands. Pipelines (`|`,
`|&`), command lists (`&&`, `||`, `;`), negation (`!`), quoting, escaping,
comments, continuation lines, tilde expansion, parameter and arithmetic
expansion, command substitution, globbing, and redirections are supported.
Background jobs (`&`), control flow, subshells, brace groups, functions,
`source`, `.`, and `eval` are not supported.

| Command | Action |
|---|---|
| `cd [dir]` | Change directory; `cd -` returns to the previous directory |
| `exit [status]` | Exit the shell with `status` (default 0); a non-numeric or extra operand is refused with status 2 |
| `fz [options]` | Select stdin records, including in pipelines and substitutions |
| `pk [-9] [-p PORT] [query...]` | Select your processes and send TERM or KILL |
| `fg` | Resume the suspended foreground job |
| `alias [name [command...]]` | Define or list aliases. `alias name='command'` works too; quote a command that contains `\|`, `&&`, `;` or a redirection |
| `history [reset]` | List or clear saved history |
| `z [query]` | Jump to a frequently used directory |
| `l [path...]` / `ll [path...]` | List files; `ll` includes hidden files. On macOS, a folder blocked by privacy controls explains how to grant Full Disk Access |
| `c` | Clear the screen |
| `w`, `which`, `type` | Locate commands and aliases |
| `cp` / `mv` | Copy or move files and directories in the shell process |
| `rsync` | Synchronize local files and directories in the shell process |
| `rmrf PATH...` | Permanently remove paths |
| `fdu [--read-only \| --guarded-delete] [PATH]` | Browse disk usage interactively, or print a summary when redirected |
| `denv` | Trust, reload, or revoke project environment files |
| `copy-scrollback` | Copy session log text to the clipboard through OSC 52 |
| `ish-dump` | Write the current layout dump |

On macOS and on Linux ext4, **`fdu` uses fast deletion by default**. Use it
on idle trees. Other Linux filesystems use guarded deletion when they
support journaled capture.
It checks each indexed name before removal, but a concurrent writer can
replace a file between the check and removal and lose the replacement.
Use `fdu --guarded-delete PATH` when other processes may be writing.
It requires journaled capture and verifies the captured object before
deletion. Use `fdu --read-only PATH` to disable deletion.
Both deletion modes require confirmation and permanently remove files.

A directory's age in `l` and `ll` reflects the newest timestamp found beneath
it in a bounded scan, including nested directories, so a recent edit deep in a
tree stays visible on every ancestor. Hidden files count toward that age even
in `l`.

Some commands must be used as the whole input line, including `alias`, `exit`,
`fg`, `pk`, `fdu`, `denv`, `z`, `rmrf`, `copy-scrollback`, and `ish-dump`. `cd` and
`history` can also appear in command lists.

A bare directory name changes into that directory when it does not match a
command on `PATH`. Use `cd name` when a command has the same name.

## Fuzzy selection

```sh
printf 'alpha\nbeta\n' | fz
fz --multi --query=worker < candidates.txt
printf '<%s>\n' "$(printf 'alpha\nbeta\n' | fz)"
pk worker
pk --port 8080
```

`fz` ships inside ish and uses the controlling terminal for interaction.
`fz --show-matches=QUERY` filters without a terminal. Ctrl+R keeps its
literal-first history ranking. Enter inserts the selected complete command
without executing it. Escape restores the saved line.

`pk` shows your eligible processes in a multi-selector. Down enters results,
Space marks rows, and Enter sends TERM to the accepted records. `-9` selects
KILL. Escape or Ctrl+C cancels. No match sends no signal. A query or TCP port
is required. Read [picker behavior and native identity guarantees](docs/fuzzy-pickers.md)
for options, status codes, platform limits, and source updates.

## File commands

`cp` and `mv` follow standard operand forms. With one source, the second
operand is the destination. With several sources, the last operand must be an
existing directory, or use `--into DIRECTORY`. Directories recurse by default.

```sh
cp report.txt ./backup/
cp --into . report.txt
mv src/* .
rmrf build tmp/cache
rsync --into ./dest src assets
```

`rmrf` permanently removes the paths you name. It refuses dangerous targets
such as `/`, `$HOME`, the current directory, and parents of the current
directory. Use an explicit path such as `/bin/cp`, `/bin/mv`, or
`/usr/bin/rsync` to run an external utility.

Interrupted file operations may leave recoverable state on filesystems that
support it. ish asks for a y/n confirmation before a lossy `mv` when a
filesystem cannot support journaled staging or atomic replacement. See
[File operation reference](docs/filesystem.md) for collision options,
recovery, and platform-specific behavior.

Native `rsync` checks every mapping before it changes anything, rejects
overlapping operands with status 2, and never follows a destination symlink.
Its deletion path has no journaled recovery. See
[Local synchronization](docs/filesystem.md#local-synchronization-rsync).

## Job control and terminal

Ctrl+C interrupts foreground commands. Ctrl+Z suspends a foreground job, and
`fg` resumes it. ish keeps one suspended job.

When supported by your terminal, ish emits working-directory and command
markers (OSC 7 and OSC 133) so the terminal can provide prompt navigation and
command boundaries. It also reports Program Status (OSC 7501) as `app=ish`,
`idle` at prompts and `working` while a command runs. ish passes an inherited
`OSC7577_TOKEN` to child programs unchanged so they can send Program Resume
(OSC 7577) reports; ish does not send resume reports itself.

Terminal replies and reports are never typed into the line. ish reads input
as escape sequences and ignores every sequence it has no key for: device and
cursor reports, focus and mouse reports, extended-key sequences, and OSC, DCS,
APC, PM, and SOS strings ended by ST or BEL. A sequence that arrives in pieces
(over SSH or in tmux) is read to its end, however long the pauses. A lone
Escape that stays alone for 50 ms is the Escape key; once `[`, `]`, `O`, `P`,
`_`, `^`, or `X` follows it, the sequence is consumed whole. Escape, Ctrl+C,
or a cancel byte ends a string whose terminator never arrives. ish turns
bracketed paste on at each prompt and off before a command, and leaves other
modes a command set alone.

## Project environments (`denv`)

When you change directories, ish looks for `.envrc` and `.env`. `denv allow`
trusts the files in the current directory, `denv deny` revokes trust, and
`denv reload` reevaluates them. Editing a trusted file revokes its trust.

`.envrc` runs as code with your authority. Review it before allowing it.
`.env` is loaded as assignments after `.envrc`. An `.envrc` can call
`dotenv_if_exists` (or `dotenv_if_exists .env` or `dotenv_if_exists ./.env`)
to use the discovered, approved `.env` assignments earlier; it succeeds when
that file is absent. Other paths are rejected and reject the environment.
The final automatic `.env` load still overrides `.envrc` exports. Values are
parsed as data, not executed. Approval covers only the discovered files;
direct sourcing by `.envrc` runs with your authority and is not independently
approved or tracked by denv.

## Help and license

Report issues at [GitHub Issues](https://github.com/joshuarli/ish/issues).
The top-level `ish` project is MIT licensed; see [LICENSE](LICENSE). Bundled
and imported crates and test fixtures may carry their own licenses and
notices; for example, `ish-fs` is MIT licensed with an
[import note](crates/ish-fs/IMPORT.md), and `epsh` retains
[conformance notices](crates/epsh/tests/conformance/NOTICE).
