# Roadmap

This is the single plan for this repository's current and future work. When campaigns exist, they are sections below and their items interleave in **Sequence**.

## Handoff, 2026-12-27: the fleet repair work stopped (owner direction)

The owner stopped the agent-run repair work, and nothing is running. Three sets of fixes wait on branches, each on top of the one before, without a PR. Merging `fix/printf-numbers` brings in all three. A merge publishes nothing; releases are started by hand.

1. `fix/everyday-1` `9b6acd0ac161aedcb93c78d440cac5d50fb15a57`: a failed redirection no longer ends the whole line, heredocs can be typed and pasted, quoted aliases work, and `which` takes several names.
2. `fix/alias-once` `e2c3738a7dce7df19f8ae914ea76058b70d59290`: an alias that starts with its own name, such as `rg` for `rg -S`, adds its options once.
3. `fix/printf-numbers` `3f1a9fc23deb68340a8be18a41f353f03378a26e`: `printf` takes numbers with precision, and `echo` takes joined flags such as `-ne`, as in other shells.

Another agent read each set and ran nothing. All three merge cleanly with `master` at `cf95122`. The whole suite ran on Linux with the same few failures as before the change, all from the test machine (no IPv6, no `time` program). Not tested: a Mac, and clippy on the third set.

Open choices for the owner:

- Merge the three sets, or not now.
- `{a,b}` and `$'\t'` are taken as plain text, unlike in bash. Nothing was changed there — decision:ISH-100/bash-quoting.

Draft PR 95 belongs to other work.

## Campaign: portable ish for pre-v3 x86-64 (2026-12-29)

**Goal.** Every release ships a baseline-x86-64 ish for Penryn-class hosts (ThinkPad X200) beside the standard x86_64 build, built opt-in with `-C target-cpu=x86-64` for the full closure including the rebuilt standard library. The standard builds do not change.

**Status.** `feat/ish-portable-release` adds `make release-portable|verify-release-portable|test-release-portable`, the musl-cargo `release-portable` mode, and the `ish-x86_64-unknown-linux-musl-portable-static` release asset. Qualification: instruction scan, QEMU Penryn execution, and the release tests against the portable binary.

## Sequence

1. [ISH-97: lean fast deletion](#campaign-lean-fast-deletion-approved-2026-12-19): complete. Its merge to master starts the [XSH filesystem engine campaign](https://github.com/laputa-systems/xsh/blob/master/docs/roadmap.md#campaign-shared-filesystem-engine-approved-2026-12-19). Fast deletion is the browser default on macOS and Linux ext4.
2. [ISH-96: fdu deletion](../work/tickets/ISH-96.json): the fast macOS default beat native rm on paired wall time in two busy-host [Apple Silicon sweeps](fdu-apfs-handoff.md#fast-default-result-2026-12-19) but used more CPU. The owner promoted it on that evidence on 2026-12-19. Guarded capture, still the default on Linux filesystems other than ext4, remains slower than native rm. Guarded throughput is deprioritized: keep its guarantees and spend no further effort on parity.

The [ISH-32 exception](rfc/ISH-32-capture-and-retire.md#decision) applies only to the browser on macOS and Linux ext4. Do not extend it without another owner decision.

## Campaign: lean fast deletion (approved 2026-12-19)

**Goal.** Make fast `fdu` deletion substantially faster and more CPU-efficient than native `/bin/rm -rf`. The fast macOS default is settled. Guarded deletion and `cp`/`mv` retirement keep their semantics.

**Result, 2026-12-19.** Fast deletion has its own walker. It beats native rm on wall time on every measured APFS tree: 0.56× on a Cargo target, 0.56× flat and 0.68× wide at 100,000 entries. The targets of 0.50× flat, 0.60× wide and 1.00× deletion-phase CPU were met only in part. About 98% of the CPU is kernel unlink work and extra workers mostly add contention, so the campaign stopped at that limit. [Measurements and rejected experiments](fdu-apfs-handoff.md#lean-fast-deletion-2026-12-19) are recorded.

- Parent `fsync` stays on macOS. Removing it showed no consistent gain on APFS, so the contract did not change.
- **Linux.** On ext4 the same walker takes 1.6–18× as long as rm with parent syncs and 0.51–0.73× without them. The owner accepted non-durable unlink for fast deletion on Linux on 2026-12-19, and the engine no longer syncs there. A native ext4 host confirmed it: 0.47–0.60× the wall time of rm at 0.99–1.18× its CPU. The owner then made fast deletion the Linux browser default on ext4. Other filesystems stay guarded until a native measurement supports them.

**Direction after this campaign.** The owner prefers one filesystem engine in XSH, with `xshi` as the eventual successor to ish. ish is the donor and behavior reference until `xshi` qualifies. This does not authorize retiring ish.

## Constraints on interactive work

- Keep completion, listing and Git inspection in-process. Reuse epsh syntax information; editor inspection must not run substitutions or add another parser or AST.
- Terminal integration owns output navigation, search and selection. The PTY relay stays for terminal handling and suspended jobs. Do not bring back the removed `?` debugging command.
- Do not add `denv status`, `denv diff` or other denv introspection.
- Keep matched-workload performance evidence for interactive changes: prompt and completion latency, allocations, release size and resource behavior. Never trade away execution, byte-preservation or durability guarantees.
- Keep native-terminal evidence separate from model proofs and deterministic PTY checks.
