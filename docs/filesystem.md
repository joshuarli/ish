# File operation reference

ish provides in-process `cp` and `mv` commands for interactive use. They accept
raw Unix path bytes and take precedence over bare `cp` and `mv` entries on
`PATH`. Use an explicit executable path, such as `/bin/cp`, when you want the
system utility.

## macOS staging permissions

On macOS, operations that create private staging or deletion quarantine
require an inherited umask that preserves owner read and search permission.
Mask bits `0500` must be clear. A mask such as `0777` is unsupported. Fast
`fdu` deletion creates neither directory, so it works under any umask.
Rejected staging initialization does not capture sources or publish destinations.
A mask that removes only owner write permission remains supported.
ish normalizes permissions through an opened descriptor. Linux retains
restrictive-umask support.

On macOS 27 and later, ish reads the mask without changing it and rejects an
unsupported mask before creating quarantine state. On older macOS versions,
or if another thread changes the mask during creation, an inaccessible
quarantine directory (including mode `000`) can remain. Its diagnostic
identifies the retained directory. ish leaves it untouched because changing
permissions by pathname would permit a
substitution race. Inspect the retained directory before repairing permissions
or removing an empty directory yourself. Recovery remains blocked until the
retained directory is accessible and its state is resolved. ish does not change the process umask or working
directory, or launch a filesystem helper. When session initialization fails
after the directory was created but nothing was captured, ish removes the
empty session directory itself; if that directory is not accessible, it stays
for the manual repair above. Other unsupported filesystems fail with a
staging-initialization diagnostic and no capture; for a copy, `/bin/cp` or a
filesystem that supports staging (for example APFS) avoids the failure.

## Choose a destination form

Use one of these forms:

```text
cp [OPTIONS] SOURCE DESTINATION
mv [OPTIONS] SOURCE DESTINATION
cp [OPTIONS] SOURCE... DIRECTORY
mv [OPTIONS] SOURCE... DIRECTORY
cp [OPTIONS] --into DIRECTORY SOURCE...
mv [OPTIONS] --into DIRECTORY SOURCE...
```

The two-operand form maps the source object to exactly `DESTINATION`,
unless `DESTINATION` is an existing directory or a symlink to one. Then the
source moves inside it under its basename, so `mv a ~/b` becomes `~/b/a`
when `~/b` exists as a directory or a symlink to one. The appended target still
respects the collision policy: it errors without `--replace` or `-n`,
skips with `-n`, and replaces supported leaves with `--replace`.
`--merge` keeps directory-merge behavior for two directories.
With more than two operands, the last operand must be an existing
directory and every preceding operand is a source; this is the implicit
spelling of `--into DIRECTORY`. `--into DIRECTORY` remains the explicit
multi-source form.

`--into DIRECTORY` requires an existing directory and one or more sources. Each
source maps to a child named after its basename. The directory may resolve
through a final symlink because this form explicitly selects a container. A
source with no unambiguous basename, such as `/`, `.` or `..`, is rejected.

Directories recurse automatically. `cp -r` and `cp -R` are accepted but have no
effect. `mv` rejects those flags. A destination parent must already exist.
Trailing slashes do not change operand mapping or make a final symlink writable
through its target. A final source symlink is copied or moved as a symlink.

Use `--` before operands that begin with `-`. ish preserves filename bytes,
including spaces, newlines, and non-UTF-8 bytes. It escapes non-printable bytes
in diagnostics.

## Select collision behavior

With no collision option, an existing destination is an error. ish does not
prompt or overwrite it. The options below select other behavior:

| Option | Behavior |
|---|---|
| `-n`, `--no-clobber` | Skip existing targets. A skipped move source stays in place. |
| `--replace` | Replace a regular file with a regular file or a symlink with a symlink. |
| `--merge` | Recurse into an existing directory and preserve destination-only entries. |

`--replace` and `--no-clobber` cannot be combined. `--merge` can be combined
with either. Without `--merge`, an existing directory is a collision, even when
empty. `--replace` never replaces a directory tree. A file/directory or
file/symlink type conflict is an error. With `-n`, any existing target may be
skipped without changing it. A destination symlink is an object, not a path to
its referent, except that a final symlink to a directory selects that directory
as the container.

During a merge, existing destination directories retain their configured
ownership, mode, ACLs, and extended attributes. Child operations can change
their timestamps. Newly created directories receive the source's supported
metadata after their children are complete.

The identical source and destination directory entry is a successful no-op.
Different hardlink names for one inode are separate entries and follow the
collision option. Replacing one destination hardlink name does not change its
other aliases.

ish checks all top-level mappings before mutation. It rejects duplicate output
names, overlapping source operands, and source/destination ancestry conflicts.
It does not predict case-folding or Unicode-normalization collisions from path
text; the filesystem decides those during publication.

## Use options and statuses

`cp` and `mv` accept these options:

| Option | Meaning |
|---|---|
| `--into DIR` | Map each source to a child of an existing directory; the `SOURCE... DIRECTORY` form is the implicit equivalent. |
| `--merge` | Merge directory contents and retain destination-only entries. |
| `--replace` | Replace supported leaf targets. |
| `-n`, `--no-clobber` | Skip existing targets. |
| `--dry-run` | Report planned mappings and actions without creating destination objects or staging records. |
| `--durable` | Synchronize copied data and publication before successful copy completion. |
| `--cross-file-systems` | Permit recursive traversal across nested mount points. |
| `-j N`, `--jobs N` | Request 1 to 32 transfer workers, subject to available resources. |
| `-v`, `--verbose` | Report completed operations. |
| `--no-progress` | Suppress terminal progress output. |
| `-h`, `--help` | Show command help. |
| `--` | End option parsing. |

Without `--durable`, `cp` does not promise synchronized storage. Cross-filesystem
`mv` always requires durable destination publication before source retirement.
`--dry-run` reports current observations and planned actions; the filesystem can
change before a later real run. A dry run does not probe clone support by
creating a file. Reads can still update access times or filesystem bookkeeping.

Status 0 means the selected policy completed, including intentional skips and
same-entry no-ops. Status 1 means an operational failure or partial completion.
Status 2 means invalid syntax or an unsupported execution context. Status 130
means user cancellation. When a command skips entries, it reports a summary to
stderr even without `--verbose`.

## Understand copy and move completion

Copy preserves logical file contents and length, directory structure, symlink
target bytes, and representable access and modification timestamps. It also
preserves applicable ACLs and extended attributes, resource forks where
supported, supported platform flags, and hardlink relationships among
transferred source names. New objects use normal ownership for the invoking
user. ish preserves ordinary permission bits subject to safe normalization of
ownership-dependent privilege bits and capabilities.
If required ACL or security metadata cannot be represented safely, ish reports
the limitation instead of silently broadening access. Unsupported required
metadata or flags fail the affected transfer and retain its source; a merge may
already have published other completed entries.

An explicit file replacement publishes a completed new object atomically at
the selected name. It does not truncate the previous destination inode, so
other hardlinks to that inode remain unchanged. ish exchanges the new object with
the destination name, verifies that the displaced object is the one it
observed, and then removes it. If another object was swapped in, ish exchanges
it back and fails, so an unobserved destination is never destroyed. ish does not require a content
hash to copy a file. Clone, native-copy, and buffered paths follow the same
logical metadata policy.

Version checks exclude access-time changes caused by reads. Identity, size,
mode, ownership, link count, modification time, and change time still protect
preflight and retirement. The captured access time remains part of metadata
preservation.

On macOS, automatic copying declines cloning before creating a clone when the
source lacks owner-read permission, the source has an ACL, or the staging
parent has an ACL. The ordinary copy path preserves the same bytes and
metadata. Darwin's event-only opens do not bypass those access restrictions.

Removing a displaced name can change the link count and version of its remaining
hardlink aliases. Later operands accept only the transition verified during that
unlink; an unrelated change to a remaining alias still stops the operation.

Sparse regions are preserved where the destination supports them. Physical
extent layout may differ. A destination without sparse support may require
dense storage. ish warns when the source reports allocation below its logical
length and the destination reports dense allocation. The warning reports block
accounting; filesystem sparse support and exact hole layout remain unverified.
Capacity failures do not authorize deleting source data.

An isolated same-filesystem non-merge `mv` uses a rename without walking
descendants when the filesystem permits it. Multiple operands and merges can
couple renamed directories to later hardlink aliases. ish indexes completed
renames when a later alias needs them. When an earlier copied group could
split, ish inspects the next directory and transfers a coupled tree instead
of renaming it. Regular files and hardlinked symlinks keep their group topology.
For groups with blocking inode flags, ish creates the destination links before
applying those flags. A move synchronizes that final metadata before source
retirement; source flags that prevent removal leave sources retained and report
the published destination.

When the filesystem rejects flagged no-replace renames (for example exFAT,
where the macOS no-replace rename returns `ENOTSUP`), ish revalidates that the
destination is absent and uses a plain rename instead. The rename itself stays
atomic. A destination created between that recheck and the rename can be
replaced, so concurrent writers to the same destination name are not protected
on such filesystems.

A cross-filesystem move copies transferable
objects and applies required metadata. It synchronizes destination data and
directory publication before revalidating and retiring transferred source objects.
Intentional skips, unsupported objects, changed entries, and failed transfers
remain at the source. Move completion is per operand. It is not a transaction
across all operands or a whole merge.

An operation can publish a destination and retain its source if later
synchronization or source checks fail. Source retirement can also finish
partially. Diagnostics for reported partial outcomes identify the source and
destination paths or retained source entries. Inspect both trees before
retrying or removing either one. ish does not roll back completed destination
entries to make a partial move look atomic.
If a later merge phase fails after children were published or a source entry
was retired, the shell reports that partial progress even without `--verbose`.

When the destination filesystem cannot support journaled staging (for
example an exFAT volume without private directories or event-only opens),
`cp` for a new destination falls back to copying directly without quarantine
staging and reports a warning. The destination is written in place, so an
interruption, error, or cancellation may leave a partial destination; only
the top-level file is removed on failure, while a partial directory tree
remains for inspection. Metadata and synchronization are best-effort and
emit warnings when the filesystem cannot represent them. `--merge` and
hardlink groups still require journaled staging. For `mv`, ish asks for a
y/n confirmation before a lossy move when staging or journaled source
retirement is unavailable, or when an existing destination cannot be replaced
atomically. The question is asked once per command; answering no leaves the
source and destination intact. A confirmed lossy move copies in place,
applies metadata best-effort, then removes the source without a journal. A
confirmed lossy replace supports only unlinked files and symlinks; replacing
a directory still requires atomic exchange. A restrictive umask remains a
hard failure and never falls back.

Cross-filesystem moves preserve source ownership when the destination permits
it. If a move cannot reproduce meaningful ownership, ACL, extended attribute,
resource fork, timestamp, permission, or flag semantics, ish reports a failure
and retains the source unless the lossy move was confirmed. A confirmed lossy
move does not preserve metadata the destination cannot represent. Hardlinks
outside the transferred source set cannot stay linked across filesystems.
Filesystem timestamp precision may round values.

Move receipts retain the version observed after a successful transfer and
required metadata application. Publication and merge aggregation validate that
version. They do not accept a later version merely because the inode matches.
An observed content or metadata change prevents retirement of the affected
source entries.

Neither operation preserves ctime, inode numbers, or identical physical extent
allocation. Linux cannot set creation time, so creation time is outside the
Linux preservation contract. macOS attempts to preserve birth time and
platform flags. A meaningful flag or required metadata field that the
destination cannot represent fails the affected transfer and retains its
source. Platform-irrelevant fields are outside the contract.

macOS resource forks up to 4 GiB use bounded descriptor-based copying with
cancellation checks between chunks. Larger forks require a named stream whose
identity can be verified against the held file descriptor. An unverifiable
stream fails with an unsupported-operation diagnostic and retains the source.
The larger-fork path still requires native validation.

`cp` and cross-filesystem `mv` transfer regular files, directories, and symlink
objects. An unsupported special object fails without opening it as a byte
stream. A same-filesystem `mv` can rename such an object without reading it.

If names in one source hardlink group would land on different destination
filesystems, ish cannot preserve that relationship. It reports the conflict
and retains source names not yet retired. Earlier completed names remain
reported as partial work. ish does not replace a hardlink group with separate
copies.

`mv` refuses filesystem roots and mount roots, the home directory, the current
directory, and its ancestors. A same-filesystem rename does not make these
roots safe to move.

## Understand mounts and concurrent changes

Recursive traversal stops at nested mount points by default and reports an
operational error. It does not treat an empty-looking mount point as an empty
directory. `--cross-file-systems` explicitly permits traversal into nested
mounts; it does not unmount them. A mount point that cannot be retired remains
and is reported as partial completion. Retirement on each crossed mount requires
a recovery root outside the entries retired on that mount. A retained mount
root can hold the journal for its descendants; the mount root remains in place.
Without a safe root,
ish retains the affected source entries and reports the completed publication
and any earlier retirement. Source and destination roots may be on different
filesystems.

ish anchors paths at open directory descriptors, stages new objects on the
destination filesystem, and rechecks observed identities and versions. Stable
source and destination trees are the full-correctness baseline. These checks do
not provide an atomic conditional rename or unlink against every concurrent
change. ish detects observed changes and retains ambiguous objects. It does not
protect against a same-account process with authority to modify the same trees.

## Inspect retained operation state

Normal error and partial-completion diagnostics identify retained staging and
captured source paths. `cp`, `mv`, and `rmrf` use versioned
`.fdu-quarantine-v2-*` session directories. A session has a nonblocking root lock,
a private mode-0700 directory, and a name with 128 bits of OS randomness.
A competing operation on the same root fails instead of waiting. `rmrf`
publishes intent records and synchronizes namespace changes for entries that
share a directory as a group; each entry keeps its own intent record, and
recovery treats each record independently.

Before planning a new operation, ish checks sessions in participating parents
and roots. Recovery validates ownership, records, ancestry, mount identity, and
captured objects. It restores recorded source names without replacing live
entries. Successful recovery stops the command and requires a fresh plan and
explicit retry. Recovery never resumes deletion or rolls back a published
destination. A restored source and a published destination may both remain.
Existing v1 fdu sessions keep their conservative restoration behavior.

Atomic rename replacement publishes a shared replacement intent before the
exchange, with the source-root lock held through displaced-entry cleanup.
The intent records both object identities and the destination parent/name.
An exchange interrupted before capture retains the intent and identifies the
displaced source name; recovery never exchanges the operands again. A capture
can restore the displaced object to that source name without overwriting it.

Recursive transfer and retirement check sessions in each directory reached by
normal traversal, including crossed mounts. An unknown or interrupted session
there blocks work before its contents become transfer or retirement inputs.

Unpublished stages, conflicting original names, damaged records, and unknown
versions remain available for inspection and block new work in that root.
Identify the reported objects before moving or removing them. Legacy
`.ish-fs-stage-*`, `.ish-fs-retired-*`, and `.ish-fs-intent-*` entries also block
new work. Their names alone do not authorize cleanup. Recovery discovery stays
within operation roots and parents reached by normal traversal.

An entry unlinked before a synchronization error is reported as removed with a
durability failure. `--dry-run` does not restore sessions or write journal state.
Receipt spools remain unlinked files under the configured scratch directory.
The [native tests](filesystem-testing.md) establish process-crash behavior on
tested filesystems. They do not establish power-loss behavior for every storage
device.

## Run native file commands in ish

`cp` and `mv` run in the original shell process. You can use them in lists and
with redirections:

```sh
cp source destination && echo copied
cp source destination >output.log 2>errors.log
mv first second; cp "$(printf '%s' source)" destination
```

Standalone negation also runs the operation in the original process. A
successful `! cp source destination` copies the object and returns status 1.
A failed `! mv missing destination` returns status 0. Negation leaves
cancellation at status 130. A refused target still produces its diagnostic
and has no target effects, even when enclosing negation changes the status.

`command -v`, `command -V`, and `type` identify bare native command names as
shell builtins, including with an empty `PATH`. Explicit paths retain external
classification.

Argument substitutions finish before the file operation starts. ish refuses a
native `cp` or `mv` target in a pipeline or command substitution with status 2,
before opening that target's redirections or invoking its handler. This applies
to aliases, expanded command names, and nested `command` dispatch. An explicit
program path such as `/bin/cp` remains an external command and follows external
job control.

Ctrl+C requests cooperative cancellation and returns status 130 after active
workers reach safe boundaries and finish cleanup. A kernel operation may delay
that response. ish ignores SIGTSTP during a native file operation, so Ctrl+Z
does not suspend it. External foreground jobs retain their normal Ctrl+Z and
`fg` behavior. Signal handling, terminal settings, progress output, and workers
are restored or joined before the next prompt.

Progress appears on stderr's terminal after 200 ms. `--no-progress` suppresses
it. Normal quick operations stay quiet; `--verbose` reports completed
operations, and `--dry-run` reports planned actions. Progress reports bytes
streamed and logical bytes cloned. These count different transfer methods; do
not add them to estimate physical I/O. Logical clone size does not report
physical I/O, and ish makes no universal speed-ratio claim.

## Local synchronization (rsync)

ish provides a native `rsync` builtin for local filesystem synchronization with
explicit operand semantics:

- `--into DIRECTORY SOURCE...`: synchronizes each `SOURCE` into `DIRECTORY/basename(SOURCE)`.
- `SOURCE... DIRECTORY`: if the final operand exists as a directory, treats as `--into DIRECTORY`. If two operands and the destination is absent or non-directory, treats as exact mapping.
- `SOURCE DEST`: synchronizes `SOURCE` to `DEST` (mirrors directory tree or copies file).
- `--contents SOURCE DIRECTORY`: synchronizes the contents of `SOURCE` directly into `DIRECTORY` without creating an intermediate `basename(SOURCE)` subdirectory.

Trailing `/` characters on operand paths never change the operation mode: `src`
and `src/` produce the exact same target mapping.

Sync defaults:

- Recurses into directory trees automatically.
- Quick-check skips unchanged regular files when entry kind, logical size, and modification timestamp match.
- Differing destination files are updated atomically via staged replacement.
- Source symlinks are copied as symlink objects. A destination symlink is an entry, not a path to its referent: recursive synchronization replaces or deletes the link itself and never traverses it.
- `--delete` removes destination entries absent from the source mapping; without the flag, destination-only files remain intact. A failed deletion is reported with its path and produces status 1, and the deleted count includes only removals that succeeded. A dry run reports planned removals without counting them as completed.
- `-n` is not supported (rejected with status 2 to prevent confusion with `cp -n` `--no-clobber`); use `--dry-run`.
- Remote rsync protocol, daemon mode, and network rolling delta transfer are non-goals. Use explicit `/usr/bin/rsync` for remote transfers.

Sync validates every mapping before mutating anything. It rejects source/destination ancestry overlaps in either direction, repeated or overlapping source operands, and duplicate outputs with status 2, even when operand paths or their prefixes are aliases through `..` or symlinks. The mapping forms themselves do not change: exact, `--into`, and `--contents` still map as described above.

Sync uses a separate path-based engine. It does not share the `cp`/`mv` descriptor anchoring or quarantine journal. Symlinks within the operand paths themselves are followed. Destination entries reached by recursive traversal are still synchronized by pathname, so concurrent replacement of a destination path component remains outside its guarantees.

## Interactive fdu deletion

The browser defaults to fast deletion on macOS and on Linux ext4. Use it
only when the tree is idle. The confirmation warns that a concurrent
replacement may be deleted. The browser reads the filesystem type from the
opened scan root. ext2 and ext3 report the same type as ext4, so they also
use fast deletion. Other Linux filesystems prefer journaled capture.
`--guarded-delete` requires capture and refuses an unsupported journal.
`--read-only` disables deletion and cannot be combined with that option.

Fast deletion locks the scan root against cooperating operations and
checks for interrupted journals before starting. Recovery requires a fresh
scan. The worker opens indexed directories without following symlinks,
checks directory identity and mount, and skips excluded entries. It
checks each name's identity and type, plus regular-file length and
available whole-second modification time. New names are never enumerated
for deletion. A directory with new children stays in place.

The final observation and unlink are separate system calls. Another
writer can replace a name or move an open directory between operations.
There is no private capture or recovery journal for fast deletion, so a
restrictive umask does not prevent it.
Esc requests cancellation. In-flight removals can finish and completed
removals stay deleted. On macOS the worker syncs each group of removals
before reporting outcomes and reports sync failures separately. On Linux
the fast engine does not sync, like `rm`, so a system crash can bring
back reported removals.
After an interruption, rescan to see what remains.

## Recovery limits

Guarded fdu deletion and `cp`/`mv` retirement use the shared journaled quarantine
protocol. Recovery restores verified captures without replacing live names and
stops the operation so the caller must rescan and plan again. When the
deletion filesystem cannot support that protocol (for example exFAT),
`rmrf` falls back to deleting directly without journaled recovery and
reports a warning. Deleted entries stay deleted, interruption or
cancellation leaves only remaining entries, and the next operation needs no
recovery or rescan for journal state. A restrictive umask remains a hard
failure and never falls back. `mv` still
validates source versions and durable destination receipts before retiring a
source. A confirmed lossy `mv` has no journaled recovery: interruption can
leave a partial destination or a retained source, and a lossy replace can
leave the old destination gone. SIGKILL tests cover process interruption; they do not establish power
loss durability or storage-device behavior. ARM64 Linux acceptance and the
remaining macOS limits are recorded in [filesystem testing](filesystem-testing.md).
Native `rsync` removes entries directly and has no journaled recovery.
