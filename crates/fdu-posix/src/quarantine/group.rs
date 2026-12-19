//! One durably published receipt for a same-parent fdu batch. Single-entry
//! retirement and staging keep using their existing .intent format.

use super::*;
use std::collections::HashSet;

const MAGIC: &[u8] = b"fdu capture group\0\x01";
const MAX_ENTRIES: usize = 256;
const JOURNAL_SUFFIX: &str = ".group";
const CAPTURE_SUFFIX: &str = ".captured";

struct Member {
    name: OsString,
    expected: EntryIdentity,
}

struct Group {
    root: FileIdentity,
    parents: Arc<[Ancestor]>,
    members: Vec<Member>,
}

impl Group {
    fn encode(&self) -> io::Result<Vec<u8>> {
        let mut bytes = MAGIC.to_vec();
        put_identity(&mut bytes, self.root);
        bytes.extend_from_slice(
            &u32::try_from(self.parents.len())
                .map_err(|_| invalid("group recovery path is too deep"))?
                .to_le_bytes(),
        );
        for parent in self.parents.iter() {
            put_name(&mut bytes, &parent.name)?;
            put_identity(&mut bytes, parent.identity);
        }
        let count = self.members.len();
        if count == 0 || count > MAX_ENTRIES {
            return Err(invalid("invalid recovery group member count"));
        }
        bytes.extend_from_slice(&(count as u32).to_le_bytes());
        for member in &self.members {
            put_name(&mut bytes, &member.name)?;
            put_identity(&mut bytes, member.expected.file);
            bytes.push(kind_byte(member.expected.kind)?);
        }
        if bytes.len() > MAX_RECORD {
            return Err(invalid("recovery group exceeds record size bound"));
        }
        Ok(bytes)
    }

    fn decode(mut bytes: &[u8]) -> io::Result<Self> {
        if take(&mut bytes, MAGIC.len())? != MAGIC {
            return Err(invalid("unknown recovery group version"));
        }
        let root = take_identity(&mut bytes)?;
        let depth = u32::from_le_bytes(take(&mut bytes, 4)?.try_into().unwrap()) as usize;
        if depth > bytes.len() / 21 {
            return Err(invalid("invalid recovery group ancestor count"));
        }
        let mut parents = Vec::with_capacity(depth);
        for _ in 0..depth {
            parents.push(Ancestor {
                name: take_name(&mut bytes)?,
                identity: take_identity(&mut bytes)?,
            });
        }
        let count = u32::from_le_bytes(take(&mut bytes, 4)?.try_into().unwrap()) as usize;
        if count == 0 || count > MAX_ENTRIES || count > bytes.len() / 22 {
            return Err(invalid("invalid recovery group member count"));
        }
        let mut members = Vec::with_capacity(count);
        for _ in 0..count {
            members.push(Member {
                name: take_name(&mut bytes)?,
                expected: EntryIdentity {
                    file: take_identity(&mut bytes)?,
                    kind: take_kind(&mut bytes)?,
                },
            });
        }
        if !bytes.is_empty() || !unique_names(members.iter().map(|member| member.name.as_os_str())) {
            return Err(invalid("trailing or duplicate recovery group data"));
        }
        Ok(Self { root, parents: Arc::from(parents), members })
    }

    fn parent(&self, root: BorrowedFd<'_>, mount: &MountIdentity) -> io::Result<OwnedFd> {
        if directory_state(root)? != (self.root, mount.clone()) {
            return Err(invalid("recovery group root identity or mount changed"));
        }
        parent_of(root, &self.parents, mount)
    }
}

fn unique_names<'a>(names: impl Iterator<Item = &'a OsStr>) -> bool {
    let mut seen = HashSet::new();
    names.into_iter().all(|name| seen.insert(name))
}

fn canonical_number(bytes: &[u8]) -> Option<u64> {
    if bytes.is_empty() || (bytes.len() > 1 && bytes[0] == b'0')
        || !bytes.iter().all(u8::is_ascii_digit)
    {
        return None;
    }
    std::str::from_utf8(bytes).ok()?.parse().ok()
}

fn journal_name(id: u64) -> OsString {
    OsString::from(format!("{id}{JOURNAL_SUFFIX}"))
}

fn capture_name(id: u64, slot: usize) -> OsString {
    OsString::from(format!("{id}.{slot}{CAPTURE_SUFFIX}"))
}

// Return None for the previous protocol's names. A directory entry may be
// visited after processing its journal and disappears in that case.
pub(super) fn recover_name(
    root: BorrowedFd<'_>,
    directory: BorrowedFd<'_>,
    workspace: &OsStr,
    mount: &MountIdentity,
    name: &OsStr,
) -> Option<io::Result<()>> {
    let bytes = name.as_bytes();
    if let Some(id) = bytes.strip_suffix(JOURNAL_SUFFIX.as_bytes()) {
        return Some(recover_group(root, directory, mount, name, id)
            .map_err(|error| retained(workspace, Some(name), error)));
    }
    let prefix = bytes.strip_suffix(CAPTURE_SUFFIX.as_bytes())?;
    Some((|| {
        match identity::stat_at(directory, name) {
            Err(Errno::NOENT) => return Ok(()),
            Err(error) => return Err(error.into()),
            Ok(_) => {}
        }
        let mut parts = prefix.split(|byte| *byte == b'.');
        let id = parts.next().and_then(canonical_number);
        let slot = parts.next().and_then(canonical_number);
        let (Some(id), Some(slot), None) = (id, slot, parts.next()) else {
            return Err(invalid("invalid grouped capture identifier"));
        };
        let group = Group::decode(&read(directory, &journal_name(id), false)?)?;
        if slot >= group.members.len() as u64 {
            return Err(invalid("grouped capture has no receipt slot"));
        }
        Ok(())
    })().map_err(|error| retained(workspace, Some(name), error)))
}

fn recover_group(
    root: BorrowedFd<'_>,
    directory: BorrowedFd<'_>,
    mount: &MountIdentity,
    record: &OsStr,
    id: &[u8],
) -> io::Result<()> {
    let id = canonical_number(id).ok_or_else(|| invalid("invalid recovery group identifier"))?;
    let group = Group::decode(&read(directory, record, false)?)?;
    let parent = group.parent(root, mount)?;
    for (slot, member) in group.members.iter().enumerate() {
        let capture = capture_name(id, slot);
        let stat = match identity::stat_at(directory, &capture) {
            Ok(stat) => stat,
            Err(Errno::NOENT) => continue,
            Err(error) => return Err(error.into()),
        };
        if identity::entry_identity(&stat)? != member.expected {
            return Err(invalid(&format!("grouped capture {capture:?} identity or kind changed")));
        }
        fs::renameat_with(directory, &capture, &parent, &member.name, fs::RenameFlags::NOREPLACE)
            .map_err(|error| io::Error::new(io::Error::from(error).kind(),
                format!("grouped capture {capture:?} cannot be restored to {:?}: {error}", member.name)))?;
        // Recovery is rare. Preserve the normal per-restore barrier so a
        // later failed slot cannot mask earlier namespace changes.
        sync(parent.as_fd())?;
        sync(directory)?;
    }
    sync(parent.as_fd())?;
    sync(directory)?;
    fs::unlinkat(directory, record, AtFlags::empty())?;
    sync(directory)
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum State { Source, Captured, Verified, Retained, Removed }

struct Entry {
    index: usize,
    capture: OsString,
    state: State,
}

impl Session {
    /// Retires up to 256 indexed fdu entries under the same checked parent.
    /// A durable group receipt precedes every capture; restoration never
    /// overwrites a source name and recovery never retries an unlink.
    pub fn remove_batch(
        &self,
        parent: BorrowedFd<'_>,
        requests: Vec<Retirement>,
        mut authorize: impl FnMut(Boundary) -> io::Result<()>,
    ) -> Vec<Result<Removal, RemovalError>> {
        if requests.is_empty() {
            return Vec::new();
        }
        let mut outcomes = Vec::new();
        outcomes.resize_with(requests.len(), || None);
        if let Err(error) = self.remove_group(parent, requests, &mut outcomes, &mut authorize) {
            fill_unsolved(&mut outcomes, &error);
        }
        batch_unfinished_outcomes(outcomes)
    }

    fn remove_group(
        &self,
        parent: BorrowedFd<'_>,
        requests: Vec<Retirement>,
        outcomes: &mut [Option<Result<Removal, RemovalError>>],
        authorize: &mut impl FnMut(Boundary) -> io::Result<()>,
    ) -> io::Result<()> {
        self.require_owner()?;
        let parents = Arc::clone(&requests[0].parents);
        if requests.len() > MAX_ENTRIES
            || requests.iter().any(|request| request.parents != parents)
            || !unique_names(requests.iter().map(|request| request.name.as_os_str()))
        {
            return Err(invalid("group requires bounded unique entries with one directory ancestry"));
        }
        let (root, mount) = directory_state(self.root.as_fd())?;
        if mount != self.mount {
            return Err(invalid("recovery root mount changed"));
        }
        self.validate_batch_parent(parent, &parents)?;

        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let mut group = Group { root, parents, members: Vec::with_capacity(requests.len()) };
        let mut entries = Vec::with_capacity(requests.len());
        for (index, request) in requests.into_iter().enumerate() {
            let expected = request.expected;
            let observation = identity::stat_at(parent, &request.name)
                .map_err(io::Error::from)
                .and_then(|stat| identity::entry_identity(&stat));
            match observation {
                Ok(found) if found == expected => {
                    let capture = capture_name(id, entries.len());
                    entries.push(Entry { index, capture, state: State::Source });
                    group.members.push(Member { name: request.name, expected });
                }
                Ok(_) => outcomes[index] = Some(Ok(Removal::Changed)),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    outcomes[index] = Some(Ok(Removal::AlreadyAbsent));
                }
                Err(error) => outcomes[index] = Some(Err(batch_failure(&error))),
            }
        }
        if entries.is_empty() {
            return Ok(());
        }
        let record = journal_name(id);
        let pending = OsString::from(format!("pending-group-{id}"));
        let encoded = group.encode()?;
        let directory = self.directory.as_fd();
        if let Err(error) = publish(directory, &pending, &record, &encoded) {
            // No capture has been attempted. A failed publication may have
            // left either name; do not discard an ambiguous receipt.
            self.recovery_required.store(true, Ordering::Relaxed);
            return Err(retained(&self.name, None, error));
        }

        let work = (|| {
            authorize(Boundary::IntentPublished)?;
            authorize(Boundary::BeforeCapture)?;
            self.validate_batch_parent(parent, &group.parents)?;
            for (entry, member) in entries.iter_mut().zip(&group.members) {
                match fs::renameat_with(parent, &member.name, directory, &entry.capture, fs::RenameFlags::NOREPLACE) {
                    Ok(()) => {
                        entry.state = State::Captured;
                        authorize(Boundary::Captured)?;
                    }
                    Err(error) => {
                        // A failed rename with an ambiguously occupied target
                        // must never make that target eligible for unlink.
                        if !matches!(identity::stat_at(directory, &entry.capture), Err(Errno::NOENT)) {
                            entry.state = State::Retained;
                            return Err(capture_error(&entry.capture, &member.name, error.into()));
                        }
                        outcomes[entry.index] = Some(if error == Errno::NOENT {
                            Ok(Removal::AlreadyAbsent)
                        } else {
                            Err(batch_failure(&error.into()))
                        });
                    }
                }
            }
            sync(parent)?;
            authorize(Boundary::CaptureParentSynced)?;
            sync(directory)?;
            authorize(Boundary::CaptureDirectorySynced)?;

            for (entry, member) in entries.iter_mut().zip(&group.members) {
                if entry.state != State::Captured {
                    continue;
                }
                let verified = identity::stat_at(directory, &entry.capture)
                    .map_err(io::Error::from)
                    .and_then(|stat| identity::entry_identity(&stat));
                if verified.is_ok_and(|found| found == member.expected) {
                    entry.state = State::Verified;
                } else {
                    restore_member(directory, parent, entry, member)?;
                    outcomes[entry.index] = Some(Ok(Removal::Changed));
                }
            }
            authorize(Boundary::BeforeUnlink)?;
            for (entry, member) in entries.iter_mut().zip(&group.members) {
                if entry.state != State::Verified {
                    continue;
                }
                let flags = if member.expected.kind == EntryType::Directory {
                    AtFlags::REMOVEDIR
                } else {
                    AtFlags::empty()
                };
                match fs::unlinkat(directory, &entry.capture, flags) {
                    Ok(()) | Err(Errno::NOENT) => {
                        entry.state = State::Removed;
                        authorize(Boundary::Unlinked)?;
                    }
                    Err(error) => {
                        restore_member(directory, parent, entry, member)
                            .map_err(|restoration| append_cleanup(&error.into(), Some(&restoration)))?;
                        outcomes[entry.index] = Some(Err(batch_failure(&error.into())));
                    }
                }
            }
            Ok::<_, io::Error>(())
        })();

        // An interrupted operation restores captures it has not unlinked.
        // Even if recovery is required for one slot, attempt the others.
        let mut retained_error = None;
        if work.is_err() {
            for (entry, member) in entries.iter_mut().zip(&group.members) {
                if matches!(entry.state, State::Captured | State::Verified)
                    && let Err(error) = restore_member(directory, parent, entry, member)
                {
                    retained_error.get_or_insert(error);
                }
            }
        }
        let finalize = (|| {
            sync(directory)?;
            authorize(Boundary::RemovalDirectorySynced)?;
            authorize(Boundary::BeforeParentSync)?;
            sync(parent)?;
            authorize(Boundary::ParentSynced)?;
            if entries.iter().any(|entry| entry.state == State::Retained) {
                return Err(retained_error.unwrap_or_else(|| invalid("a grouped capture needs recovery")));
            }
            fs::unlinkat(directory, &record, AtFlags::empty())?;
            authorize(Boundary::IntentRemoved)?;
            sync(directory)?;
            authorize(Boundary::IntentRemovalSynced)
        })();
        if finalize.is_err() {
            self.recovery_required.store(true, Ordering::Relaxed);
        }
        let error = match (work, finalize) {
            (Ok(()), Ok(())) => None,
            (Err(error), Ok(())) => Some(error),
            (Ok(()), Err(error)) => Some(retained(&self.name, Some(&record), error)),
            (Err(error), Err(cleanup)) => {
                Some(retained(&self.name, Some(&record), append_cleanup(&error, Some(&cleanup))))
            }
        };
        for entry in entries {
            if entry.state == State::Removed {
                outcomes[entry.index] = Some(if let Some(error) = &error {
                    Err(RemovalError {
                        removed: true,
                        error: io::Error::new(error.kind(), format!("entry removed: {error}")),
                    })
                } else {
                    Ok(Removal::Removed)
                });
            }
        }
        error.map_or(Ok(()), Err)
    }
}

fn restore_member(
    directory: BorrowedFd<'_>,
    parent: BorrowedFd<'_>,
    entry: &mut Entry,
    member: &Member,
) -> io::Result<()> {
    match fs::renameat_with(directory, &entry.capture, parent, &member.name, fs::RenameFlags::NOREPLACE) {
        Ok(()) => {
            if let Err(error) = sync(parent).and_then(|()| sync(directory)) {
                entry.state = State::Retained;
                return Err(error);
            }
            entry.state = State::Source;
            Ok(())
        }
        Err(error) => {
            entry.state = State::Retained;
            Err(capture_error(&entry.capture, &member.name, error.into()))
        }
    }
}

fn capture_error(capture: &OsStr, name: &OsStr, error: io::Error) -> io::Error {
    io::Error::new(error.kind(), format!("grouped capture {capture:?} for {name:?}: {error}"))
}
