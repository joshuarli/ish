Prefix: ISH
Next: 96

## Accepted owner decisions

The [accepted boundary records](docs/architecture.md#accepted-boundary-decisions)
remain implementation contracts. Retain those RFCs after delivery, as required
by this repository. Open work and verification limits are listed below.

## Interactive improvement constraints

- Keep ish interactive-only, with no scripting expansion, plugins, themes, configurable prompt language, daemon, or general-purpose TUI framework. Preserve one suspended job and epsh ownership of child waits.
- Keep completion, listing, and Git inspection in-process. Reuse epsh syntax information; editor inspection must not execute substitutions or introduce another parser/AST.
- The debugging-only `?` command is removed. Terminal integration owns output navigation/search/selection. The PTY relay remains for terminal handling and suspended jobs; filesystem quarantine is unrelated.
- Do not add `denv status`, `denv diff`, or other denv introspection. The nested-session finding below concerns existing state restoration.
- Preserve matched-workload performance evidence for interactive changes: prompt/completion latency, allocations, release size, and resource behavior. Never trade away execution, byte-preservation, or durability guarantees.
- Update the README contract and focused behavior tests when implementing changes. Keep native-terminal evidence separate from model proofs and deterministic PTY checks.

ISH-75's argument-aware feature remains deferred. Denv-related work, including
ISH-89, is won't do for now (P4) pending an owner decision on nested-session
semantics; preserve that deferral. Preserve the remaining owner priorities and
won't-do decisions.

## Open implementation tickets

### ISH-75 · P1 · Add argument-aware in-process completion

- **Area:** Completion
- **Where:** `src/editor.rs`, `src/complete.rs`, `src/builtin.rs`, epsh lexer interfaces, `docs/completion.md`, editor/PTY tests, `benches/bench.rs`
- **Problem:** Completion only knows command names and paths. After `git checkout ` or an ish builtin option position, Tab offers paths, so branch names and builtin options must be typed in full. Status: deferred by the owner because the change touches the completion hot path and epsh inspection.
- **Recommendation:** Complete Git branches and tags after Git subcommands that take a ref, and options for ish builtins using `src/builtin.rs` metadata as the source. Find the command and argument position from epsh lexical information, not new whitespace heuristics, and never evaluate the line. Read refs in-process (loose and packed, worktree-aware). Acceptance: tests for incomplete quotes, `--`, aliases and mid-line insertion; warm completion latency in `make bench` stays within its baseline. Out of scope: completion for arbitrary external commands.
- **Fix with:** single-source-of-truth
- **Effort:** M

### ISH-45 · P3 · Native macOS privileged ownership acceptance remains incomplete

- **Area:** Tests
- **Where:** `crates/ish-fs/tests/native_macos.rs:210`, `crates/ish-fs/tests/native_macos.rs:304`, `crates/ish-fs/tests/native_macos.rs:562` (`clone_declines_inherited_read_denial_before_creation`, `clone_declines_before_creation_when_owner_read_is_absent`, `private_directory_prepares_foreign_owned_staging_directory`), `docs/filesystem-testing.md`
- **Problem:** The foreign-owner clone branches and staging case require native root access to change ownership and drop credentials. The recorded ordinary-user passes do not establish those branches; this review did not run native macOS tests. Status: The accepted restrictive-umask boundary is implemented. Ordinary-user macOS workspace tests, `make test`, and strict workspace Clippy passed. Only privileged ownership acceptance remains. Re-checked: `clone_declines_inherited_read_denial_before_creation` and `clone_declines_before_creation_when_owner_read_is_absent` still take the root branch only when `geteuid` is 0, and `private_directory_prepares_foreign_owned_staging_directory` is still ignored. Effort was estimated in hours.
- **Recommendation:** Run the two clone-decline cases as root and the ignored foreign-owned staging case using the commands in the filesystem testing guide. Close this ticket only after those native branches pass. The implementation and support-boundary decisions are settled.
- **Fix with:** none
- **Effort:** S

### ISH-82 · P3 · `ish --version` does not identify the source revision

- **Area:** Release metadata
- **Where:** `src/main.rs`, `build.rs` or Makefile release flags, `tests/cli_help.rs`
- **Problem:** `ish --version` prints `ish 0.0.0` for every build, so a bug report cannot say which revision it came from.
- **Recommendation:** Append the source commit (short hash, plus `-dirty` when applicable) to the version output, e.g. `ish 0.0.0 (abc1234)`, embedded at build time with a fallback when Git is unavailable. Do not add a versioning policy or change release naming.
- **Fix with:** none
- **Effort:** S

### ISH-92 · P3 · Quick native copy test asserts no progress output, which a slow host breaks (was DSLP-39)

- **Area:** PTY tests
- **Where:** tests/pty.rs (native_fs_quick_no_progress_copy_stays_quiet, ~line 1021)
- **Problem:** The test asserts a quick copy prints no progress, but the progress threshold is wall-clock, so a slow or loaded host shows progress and fails it.
- **Recommendation:** Drive the quiet decision with a controllable threshold or a copy small enough to be bounded by work, not time.
- **Fix with:** root-cause
- **Effort:** S

### ISH-94 · P3 · No test checks what `--no-config` and `--version` do at runtime

- **Area:** CLI tests
- **Where:** `tests/cli_help.rs:16` (help text only); `src/main.rs` (parser tests check that `--no-config` parses)
- **Problem:** The tests confirm both flags appear in help and that `--no-config` parses, but none starts ish with a populated config and `--no-config` to prove the config is skipped, or checks `--version` output and exit status. A regression in either flag would pass the suite.
- **Recommendation:** Add one integration test that starts ish with a config file that would visibly change the session plus `--no-config` and asserts the change is absent, and one that asserts `ish --version` prints the version and exits 0.
- **Fix with:** none
- **Effort:** S

### ISH-95 · P3 · Terminal version output omits the owned maintainer footer

- **Area:** Owned-tool CLI
- **Where:** `src/main.rs`; `tests/cli_help.rs`; `65b8f55756d1`; https://github.com/joshuarli/usr/blob/d90ae42ca55055ff4a665b861168ac77ee87feb9/dotfiles/base/.agents/standards/design-cli.md#owned-tools
- **Problem:** The provenance-verified macOS installation returned success for `ish --version` with stdout on a pseudoterminal. Its version response lacked the exact owned maintainer line. The redirected response also had no footer. Terminal version output is a support discovery path.
- **Recommendation:** Implement both `--version` and the `version` subcommand. Show the same maintainer footer once in both terminal responses. Preserve the existing redirected and structured version formats. Keep `-v` as an alias only where it already means version, and preserve verbose or other meanings elsewhere. Test both required forms on a PTY and under capture.
- **Fix with:** none
- **Effort:** S

## Won't do

### ISH-60 · P4 · Journaled retirement makes large flat EXDEV moves take minutes

- **Area:** Filesystem
- **Where:** Large flat EXDEV moves
- **Problem:** Status: Dropped. A parked candidate exists but timing proof requires quiet-host, interleaved baseline/candidate measurement (weeks-scale effort). Not worth pursuing now.
- **Recommendation:** Preserve the decision to drop this work.
- **Fix with:** none
- **Effort:** L

### ISH-76 · P4 · Selective history privacy and execution metadata

- **Area:** History
- **Where:** `~/.local/share/ish/history.log`
- **Problem:** Status: Won't do. The owner declined leading-space exclusion, selective cross-shell deletion, compaction/delete records, and versioned execution metadata. The current `~/.local/share/ish/history.log` is a checksummed binary journal, not editable line-oriented text; use `history` to inspect it and `history reset` to clear it. Effort has not been estimated; S is provisional.
- **Recommendation:** Preserve the owner decision.
- **Fix with:** none
- **Effort:** S

### ISH-78 · P4 · Add parser-aware highlighting and diagnostics

- **Area:** Editor feedback
- **Where:** `src/editor.rs`, `src/render.rs`, `src/dispatch.rs`, epsh lexer/parser interfaces, editor/PTY tests, `README.md`
- **Problem:** Only the command word is colored; quotes, operators, redirections, and unsupported syntax get no feedback until Enter.
- **Recommendation:** Reuse the epsh inspection added for argument-aware completion to color words, quotes, operators and redirections, and mark syntax `dispatch::plan()` will refuse. Inspection never evaluates or mutates state; dispatch stays authoritative. Keep a small fixed color set.
- **Fix with:** `single-source-of-truth`
- **Effort:** M
- **Blocked by:** ISH-75

### ISH-89 · P4 · Nested denv sessions lose project restoration provenance

- **Area:** Data
- **Where:** `src/denv.rs:143`, `src/denv.rs:227`, `src/denv.rs:306`, `src/denv.rs:322`.
- **Problem:** `init` replaces the inherited record ID, then the inherited `__DENV_STATE` can satisfy the refresh fast path without an active restoration record. A real-API probe approves `.env` changing a value from `baseline` to `project`, starts a child shell with the parent's exported environment, then leaves the project. The child retains `project` while clearing `__DENV_DIR`; the original shell restores `baseline`. The state/provenance mismatch is demonstrated; nested-shell inheritance semantics are not settled by the existing accepted RFCs. Status: Won't do for now (deferred). Reason: Denv-related work is deferred for now. Nested-shell inheritance semantics are unsettled and do not warrant a design decision at present. Do not reopen denv introspection or history-privacy features. Revisit only with a fresh owner decision. Effort has not been estimated; M is provisional.
- **Recommendation:** Revisit only with a fresh owner decision on nested-shell inheritance semantics; do not reopen denv introspection or history-privacy features.
- **Fix with:** none
- **Effort:** M
- **Design:** [Nested denv restoration](docs/rfc/ISH-89-nested-denv-restoration.md).
