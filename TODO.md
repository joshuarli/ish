Prefix: ISH
Next: 100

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

### ISH-96 · P1 · Reduce interactive deletion journal write amplification

- **Area:** Filesystem
- **Where:** `crates/fdu-delete`, `crates/fdu-posix/src/quarantine.rs`, `src/fdu_browser.rs`.
- **Problem:** The guarded prototype groups up to 256 files per parent. [Guarded APFS measurements](docs/fdu-apfs-handoff.md) missed parity. The owner approved fast deletion by default in the browser on macOS and Linux ext4 on 2026-12-19. It retains root locking and checks before unlink but accepts a concurrent replacement race. `--guarded-delete` requires journaled capture. The owner promoted that default on paired busy-host evidence. Only guarded deletion performance, including the default on other Linux filesystems, remains open here.
- **Recommendation:** Establish a matched APFS baseline independently. Prototype on Linux a bounded, versioned, guarded per-parent batch record for `fdu`, containing the same observations and capture names; validate it before capturing anything. Preserve existing root, mount, exclusion and captured-object identity checks, private capture, no-replace restore, cancellation and accurate partial outcomes. Keep `cp`/`mv` unchanged. Treat any relaxation of ISH-32's durability contract as a separate owner decision, not an optimization flag. Keep old readers and fail closed on ambiguity. Require disposable process-interruption/recovery controls and paired native benchmarks before changing the default.
- **Fix with:** none
- **Effort:** L

### ISH-99 · P3 · A macOS epsh child can miss a signal sent to its group while it starts

- **Area:** epsh · tests
- **Where:** `crates/epsh/tests/posix_shell.rs` (`a_signal_to_the_shells_group_reaches_every_child`)
- **Problem:** On an Apple silicon Mac the test failed in 1 of 3 runs at `d01404d`: a `sleep 30` outlived the SIGTERM sent to the shell's process group. The test sends it as soon as the subshell prints `ready`, which can be while that subshell starts its `sleep`. The cause is not established; epsh could lose the signal, or the macOS kernel could miss a process that is being forked.
- **Recommendation:** Repeat the same script under `/bin/sh` and `dash` on macOS. If they also lose the signal, let the test wait until every child has started. If they do not, find where epsh drops it between fork and exec.
- **Fix with:** none
- **Effort:** S

## Won't do

### ISH-97 · P3 · epsh omits listings and options that POSIX shells print

- **Area:** epsh · builtins
- **Where:** `crates/epsh/src/builtins.rs`
- **Problem:** `set` without operands prints only exported variables, `export -p` and `readonly -p` print nothing, and `umask -S`, `alias` and `kill -l TERM` are missing. Found on 2026-12-22 while comparing epsh with BusyBox ash as Laputa's `/bin/sh`; no Laputa script depends on them today.
- **Recommendation:** List every variable in `set` in a form the shell can read back, print the `export -p` and `readonly -p` declarations, and add `umask -S` and `kill -l NAME`. Decide whether `alias` belongs in a non-interactive shell before adding it. Acceptance: evaluating each listing restores the same variables, including values with quotes and newlines.
- **Fix with:** none
- **Effort:** S

### ISH-98 · P3 · fdu can delete a file that another process has open

- **Area:** fdu · deletion
- **Where:** `checked_unlink` and `Deletion` in crates/fdu-delete/src/posix.rs; crates/fdu-delete/src/idle.rs
- **Problem:** The fast deletion path unlinks a file without checking for open descriptors. On an open file the space stays in use until the last holder closes it, and a build or database that is still running loses its file. fdu says nothing about either.
- **Recommendation:** macOS 27 documents `AT_NODELETEBUSY` (0x4000) for `unlinkat`: it fails with EBUSY when the file has an open descriptor. Try it on the final unlink of regular files, report such files as kept because they are in use, and count them apart from errors. Measure the fast path before and after with crates/fdu-delete/examples/fast_bench.rs, and keep the change only if there is no measurable cost. Fall back to the current call when an older macOS rejects the flag. Linux has no equivalent, so its behavior stays and the docs say so. Do not add an lsof scan. Needs a macOS 27 host with free capacity.
- **Fix with:** none
- **Effort:** S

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

### ISH-89 · P4 · Nested denv sessions lose project restoration provenance

- **Area:** Data
- **Where:** `src/denv.rs:143`, `src/denv.rs:227`, `src/denv.rs:272`, `src/denv.rs:323`, `src/denv.rs:394`, `src/denv.rs:462`.
- **Problem:** `init` replaces the inherited record ID, then the inherited `__DENV_STATE` can satisfy the refresh fast path without an active restoration record. A real-API probe approves `.env` changing a value from `baseline` to `project`, starts a child shell with the parent's exported environment, then leaves the project. The child retains `project` while clearing `__DENV_DIR`; the original shell restores `baseline`. The state/provenance mismatch is demonstrated; nested-shell inheritance semantics are not settled by the existing accepted RFCs. Status: Won't do for now (deferred). Reason: Denv-related work is deferred for now. Nested-shell inheritance semantics are unsettled and do not warrant a design decision at present. Do not reopen denv introspection or history-privacy features. Revisit only with a fresh owner decision. Effort has not been estimated; M is provisional.
- **Recommendation:** Revisit only with a fresh owner decision on nested-shell inheritance semantics; do not reopen denv introspection or history-privacy features.
- **Fix with:** none
- **Effort:** M
- **Design:** [Nested denv restoration](docs/rfc/ISH-89-nested-denv-restoration.md).

