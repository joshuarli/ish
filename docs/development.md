# Build and check ish

Use the toolchain pinned in [rust-toolchain.toml](../rust-toolchain.toml).
The [Dockerfile](../Dockerfile) supplies pinned musl-linked LLVM tools and a
`musl-cargo` wrapper. The repository does not configure mold or kache.
Keep scratch files under the ignored `.work/` directory:

```sh
mkdir -p .work/tmp
export TMPDIR="$PWD/.work/tmp"
make build
```

In the supplied musl builder, `make build` uses the wrapper's `dev` mode, which
links host builds with the same policy as `test`.

[Makefile](../Makefile) owns build and release commands.
[Cargo.toml](../Cargo.toml) defines workspace members and default members.
`make build` and `make test` select the defaults. To cover every member, run:

```sh
cargo check --workspace
cargo check --workspace --all-targets
cargo test --workspace --lib --tests --no-fail-fast
```

Do not run a second Cargo command against the same target directory while
`make test` is running. Cargo releases its build lock before the doctest phase,
and a concurrent command that rebuilds or cleans a registry dependency deletes
its rlib, so the doctests then fail with `E0463: can't find crate`. Give the
second command its own `CARGO_TARGET_DIR`. If `E0463` appears, check
`target/debug/build/<crate>/*/out/` right away: a missing rlib means a
concurrent rebuild, which a re-run clears.

Use a named crate, test target, or test filter during iteration. See
[PTY tests](ptytest.md), [epsh testing](../crates/epsh/docs/testing.md), and
[filesystem testing](filesystem-testing.md) for focused commands.
`make check` runs a workspace `cargo check`, Rust tests, and `make verify`.
[The formal guide](../formal/README.md) covers semantic checks and refinement.

`make release` builds the release binary. Linux targets produce static musl
binaries, and `make verify-release` checks their ELF linking. `TARGET` selects
the target triple. These commands use build-std and require the pinned
toolchain's rust-src component. `NAME=epsh` builds and verifies the standalone `epsh`
POSIX shell instead of `ish`; each Linux release also ships it as
`epsh-<target>-static.tar.xz`, so embedders that need `sh -c COMMAND NAME ARG...`
(for example `ulimit` wrappers) take it from the release rather than building it.

`make release-portable TARGET=x86_64-unknown-linux-musl` additionally builds
ish alone for baseline x86-64: `-C target-cpu=x86-64` for every crate and the
rebuilt standard library, for processors older than x86-64-v2 such as a Core 2
Duo. `make verify-release-portable` checks static linking and that no
instruction beyond the baseline appears, and `make test-release-portable` runs
the release tests against it. The release workflow builds it for x86_64 only
and ships `ish-x86_64-unknown-linux-musl-portable-static.tar.xz` beside the
standard archives. The standard builds are unchanged.

Each archive holds the binary, `LICENSE`, `THIRD-PARTY-NOTICES.txt` and an SPDX SBOM.
Stuff's [release bundle](https://github.com/laputa-systems/stuff/blob/main/docs/licensing.md#the-release-bundle)
writes the last two and stops the release when a linked crate has no licence text.

Releases include a `SHA256SUMS` asset alongside the archives. Verify an archive
after downloading it:

```sh
sha256sum -c SHA256SUMS
```

On macOS, use:

```sh
shasum -a 256 -c SHA256SUMS
```

To roll back a release, install a previous release only after verifying its
archive against that release's `SHA256SUMS`. A defective published prerelease
and its tag must be withdrawn deliberately after inspection; release tags are
not reassigned to different bytes. A fix receives a new release tag.

`make install` installs the release binary in `~/.local/bin` and signs it on macOS.
`make install-login-shell` also edits `/etc/shells` and changes the account's
login shell, using sudo or doas when needed. Run that target only when you
intend to change account state.

## Release policy

[ISH-42](rfc/ISH-42-release-delivery.md) records the release dispatch policy,
final-archive checksums, verified build-tool downloads, and panic diagnostics.
The RFC includes its validation and rollback requirements.

`ish --version` prints the package version and, when built from a Git
checkout, the first 12 hex digits of the checked-out commit, as in
`ish 0.0.0 (9098b8183fbf)`. `epsh --version` has the same form. On a terminal, both add
the maintainer footer; redirected output is the version line alone. `build.rs` reads `.git` directly instead of
running `git`, so container builds whose `git` rejects the checkout owner
still embed it. A build from a source tree without `.git` prints only the
version. Uncommitted changes are not marked.
