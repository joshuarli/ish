mod anchored;
mod records;
mod transfer;
mod retirement;
mod dry_run;

use std::ffi::{OsStr, OsString};
use std::io;
#[cfg(target_os = "linux")]
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, Condvar};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use rustix::fd::{AsFd, BorrowedFd};
use rustix::fs::{self, Mode, OFlags};

use crate::policy::{self, Action, PathError, PlannedOperand};
use crate::roots::{self, EntryKind, Observation, Requirement, Root};
use crate::{CancelReason, Cancellation, Completion, Diagnostic, Event, EventSink, MAX_DESCRIPTORS, MIN_DESCRIPTORS, OperandOutcome, OperandState, Operation, Outcome, Progress, RESERVED_DESCRIPTORS, Request};
use records::{Record, IndexedRecords, Records};

const THREAD_STACK_BYTES: usize = 512 * 1024;
const WORKER_DESCRIPTORS: usize = if cfg!(target_os = "macos") { 8 } else { 6 };

#[cfg(test)]
type Hook = std::sync::Arc<dyn Fn(&str) -> io::Result<()> + Send + Sync>;

static NEXT_NAME: AtomicU64 = AtomicU64::new(0);

pub(super) fn unique_name(purpose: &str) -> OsString {
    OsString::from(format!(".ish-fs-{purpose}-{}-{}", std::process::id(), NEXT_NAME.fetch_add(1, Ordering::Relaxed)))
}

pub(super) fn cancelled(cancellation: &Cancellation) -> io::Result<()> {
    if cancellation.is_cancelled() { Err(io::Error::new(io::ErrorKind::Interrupted, "operation cancelled")) } else { Ok(()) }
}

struct Invocation<'a> {
    request: &'a Request,
    cancellation: &'a Cancellation,
    sink: &'a dyn EventSink,
    cwd: BorrowedFd<'a>,
    progress: Mutex<Progress>,
    hardlinks: Mutex<Option<IndexedRecords>>,
    self_changes: Mutex<Option<IndexedRecords>>,
    hardlink_members: Mutex<std::collections::HashMap<roots::Identity, usize>>,
    deferred_flags: Mutex<Option<Records>>,
    active_hardlinks: Mutex<std::collections::HashSet<roots::Identity>>,
    hardlink_ready: Condvar,
    renamed_trees: Mutex<Option<Records>>,
    track_renamed_trees: bool,
    renamed_tree_cursor: AtomicU64,
    copied_hardlinks: AtomicBool,
    unverified_directory_rename: AtomicBool,
    root_discovery_active: Mutex<bool>,
    root_discovery_ready: Condvar,
    stopped: AtomicBool,
    jobs: usize,
    metrics: Mutex<crate::Metrics>,
    descriptor_reservation: std::sync::atomic::AtomicUsize,
    staging_unsupported: Mutex<std::collections::HashSet<u64>>,
    staging_warned: Mutex<bool>,
    direct_warned: Mutex<bool>,
    lossy_consent: LossyConsent,
    #[cfg(test)]
    hook: Option<Hook>,
}

#[derive(Clone, Copy)]
enum ConsentState {
    Unasked,
    Asking,
    Answered(bool),
}

struct LossyConsent {
    state: Mutex<ConsentState>,
    ready: Condvar,
}

impl LossyConsent {
    fn new() -> Self {
        Self { state: Mutex::new(ConsentState::Unasked), ready: Condvar::new() }
    }
}

impl Invocation<'_> {
    fn fault(&self, boundary: &str) -> io::Result<()> {
        #[cfg(test)]
        if let Some(hook) = &self.hook { return hook(boundary); }
        let _ = boundary;
        Ok(())
    }

    fn sync_file(&self, fd: BorrowedFd<'_>) -> io::Result<()> {
        self.fault("destination_file_sync")?;
        let start = std::time::Instant::now();
        let result = crate::platform::sync_file(fd);
        self.metrics.lock().unwrap().destination_sync_work += start.elapsed();
        result?;
        self.fault("destination_file_synced")
    }

    fn sync_directory(&self, fd: BorrowedFd<'_>) -> io::Result<()> {
        self.fault("destination_directory_sync")?;
        let start = std::time::Instant::now();
        let result = crate::platform::sync_directory(fd);
        self.metrics.lock().unwrap().destination_sync_work += start.elapsed();
        result?;
        self.fault("destination_directory_synced")
    }

    fn emit(&self, event: Event) {
        if self.sink.emit(event).is_err() {
            self.cancellation.cancel_for_output();
            self.stopped.store(true, Ordering::Release);
        }
    }

    fn confirm(&self, prompt: String) -> bool {
        let confirmation = crate::Confirmation::new(prompt);
        self.emit(Event::Confirm(confirmation.clone()));
        confirmation.wait(self.cancellation)
    }

    fn confirm_lossy(&self, path: &std::path::Path, detail: &str) -> bool {
        let state = &self.lossy_consent.state;
        let ready = &self.lossy_consent.ready;
        let mut current = state.lock().unwrap();
        loop {
            match *current {
                ConsentState::Answered(accepted) => {
                    drop(current);
                    if !accepted { self.stopped.store(true, Ordering::Release); }
                    return accepted;
                },
                ConsentState::Asking => {
                    let (next, _) = ready.wait_timeout(current, std::time::Duration::from_millis(50)).unwrap();
                    current = next;
                    if self.cancellation.is_cancelled() { return false; }
                },
                ConsentState::Unasked => {
                    *current = ConsentState::Asking;
                    break;
                },
            }
        }
        drop(current);
        let prompt = format!("ish: mv: {}: {detail} Continue with a lossy move? [y/N] ", path.to_string_lossy());
        let accepted = self.confirm(prompt);
        let mut current = state.lock().unwrap();
        *current = ConsentState::Answered(accepted);
        ready.notify_all();
        drop(current);
        if !accepted { self.stopped.store(true, Ordering::Release); }
        accepted
    }

    fn warn_staging_once(&self, path: std::path::PathBuf, message: String) {
        let first = {
            let mut warned = self.staging_warned.lock().unwrap();
            !std::mem::replace(&mut *warned, true)
        };
        if first {
            self.emit(Event::Diagnostic(Diagnostic { path, message }));
        }
    }

    fn warn_direct_once(&self, path: std::path::PathBuf, message: String) {
        let first = {
            let mut warned = self.direct_warned.lock().unwrap();
            !std::mem::replace(&mut *warned, true)
        };
        if first {
            self.emit(Event::Diagnostic(Diagnostic { path, message }));
        }
    }

    fn checkpoint(&self) -> io::Result<()> {
        cancelled(self.cancellation)?;
        if self.unverified_directory_rename.load(Ordering::Acquire) { return Err(io::Error::other("prior directory rename lacks validated topology; source retained")); }
        if self.stopped.load(Ordering::Acquire) { Err(io::Error::other("transfer stopped after an error")) } else { Ok(()) }
    }

    fn update(&self, update: impl FnOnce(&mut Progress)) {
        let progress = { let mut progress = self.progress.lock().unwrap(); update(&mut progress); *progress };
        self.emit(Event::Progress(progress));
    }

    fn effective(&self, observed: Observation) -> io::Result<Observation> {
        if let Some(records) = self.self_changes.lock().unwrap().as_mut()
            && let Some(record) = records.find_identity(observed.identity)? {
                let found = record.observed;
                if observed.identity.kind == EntryKind::Directory {
                    if observed.mode != found.mode || observed.uid != found.uid || observed.gid != found.gid { return Err(io::Error::other("source metadata changed")); }
                } else if observed.size != found.size || observed.mode != found.mode || observed.uid != found.uid || observed.gid != found.gid || observed.mtime != found.mtime {
                    return Err(io::Error::other("source content or metadata changed"));
                }
                return Ok(found);
        }
        Ok(observed)
    }

    fn remember_change(&self, observed: Observation) -> io::Result<()> {
        let mut changes = self.self_changes.lock().unwrap();
        if changes.is_none() { *changes = Some(IndexedRecords::new(&self.request.context.scratch)?); }
        changes.as_mut().unwrap().push(&Record { source: PathBuf::new(), destination: PathBuf::new(), observed, published: observed.identity, output: None, parent: None, anchor: None, ancestry: Vec::new(), final_flags: 0 })
    }

    fn hardlink_record(&self, identity: roots::Identity) -> io::Result<Option<Record>> {
        match self.hardlinks.lock().unwrap().as_mut() {
            Some(records) => records.find_identity(identity),
            None => Ok(None),
        }
    }

    fn hardlink_members_remaining(&self, identity: roots::Identity) -> usize {
        self.hardlink_members.lock().unwrap().get(&identity).copied().unwrap_or(0)
    }

    fn consume_hardlink_member(&self, identity: roots::Identity) -> usize {
        let mut members = self.hardlink_members.lock().unwrap();
        let Some(remaining) = members.get_mut(&identity) else { return 0; };
        *remaining = remaining.saturating_sub(1);
        *remaining
    }

    fn has_pending_final_flags(&self, identity: roots::Identity) -> io::Result<bool> {
        Ok(self.hardlink_record(identity)?.is_some_and(|record| record.final_flags != 0))
    }

    fn remember_deferred_flags(&self, record: &Record) -> io::Result<()> {
        let mut deferred = self.deferred_flags.lock().unwrap();
        if deferred.is_none() { *deferred = Some(Records::new(&self.request.context.scratch)?); }
        deferred.as_mut().unwrap().push(record)
    }

    fn deferred_flags_end(&self) -> u64 {
        self.deferred_flags.lock().unwrap().as_ref().map_or(0, Records::end)
    }

    fn rename_preserves_hardlinks(&self, source: &Root) -> io::Result<bool> {
        let observed = source.observed.ok_or_else(|| io::Error::other("rename source missing"))?;
        if observed.identity.kind == EntryKind::Directory {
            return if self.copied_hardlinks.load(Ordering::Acquire) { transfer::directory_uses_copied_group(self, source).map(|found| !found) } else { Ok(true) };
        }
        if !matches!(observed.identity.kind, EntryKind::RegularFile | EntryKind::Symlink) { return Ok(true); }
        Ok(self.hardlink_record(observed.identity)?.is_none_or(|record| record.published == observed.identity))
    }

    fn remember_hardlink(&self, record: &Record) -> io::Result<()> {
        let mut groups = self.hardlinks.lock().unwrap();
        if groups.is_none() { *groups = Some(IndexedRecords::new(&self.request.context.scratch)?); }
        groups.as_mut().unwrap().push(record)?;
        if record.published != record.observed.identity { self.copied_hardlinks.store(true, Ordering::Release); }
        Ok(())
    }

    fn prepare_directory_rename(&self, source: &Root, destination: &Root) -> io::Result<bool> {
        let observed = source.observed.ok_or_else(|| io::Error::other("rename source missing"))?;
        if observed.identity.kind != EntryKind::Directory || !self.track_renamed_trees { return Ok(false); }
        self.require_descriptors(8 + self.index_descriptors() + 1)?;
        let parent = roots::observe_fd(destination.parent.as_fd())?.identity;
        let mut trees = self.renamed_trees.lock().unwrap();
        if trees.is_none() { *trees = Some(Records::new(&self.request.context.scratch)?); }
        trees.as_mut().unwrap().push(&Record { source: destination.path.clone(), destination: PathBuf::new(), observed, published: observed.identity, output: None, parent: Some(parent), anchor: None, ancestry: Vec::new(), final_flags: 0 })?;
        Ok(true)
    }

    fn require_descriptors(&self, needed: usize) -> io::Result<()> {
        let limit = rustix::process::getrlimit(rustix::process::Resource::Nofile).current.unwrap_or(u64::MAX);
        let budget = usize::try_from(limit.saturating_sub(RESERVED_DESCRIPTORS as u64)).unwrap_or(usize::MAX).min(MAX_DESCRIPTORS);
        if needed + self.descriptor_reservation.load(Ordering::Acquire) > budget { return Err(io::Error::other("descriptor budget cannot admit this transfer phase; source retained")); }
        Ok(())
    }

    fn index_descriptors(&self) -> usize {
        2 * (usize::from(self.hardlinks.lock().unwrap().is_some()) + usize::from(self.self_changes.lock().unwrap().is_some())) + usize::from(self.renamed_trees.lock().unwrap().is_some())
    }

    fn durable(&self) -> bool { self.request.operation == Operation::Move || self.request.options.durable }
}

fn resource_jobs(request: &Request) -> io::Result<usize> {
    let limit = rustix::process::getrlimit(rustix::process::Resource::Nofile).current.unwrap_or(u64::MAX);
    let budget = usize::try_from(limit.saturating_sub(RESERVED_DESCRIPTORS as u64)).unwrap_or(usize::MAX).min(MAX_DESCRIPTORS);
    if budget < MIN_DESCRIPTORS { return Err(io::Error::other("fewer than 16 descriptors remain after the reservation")); }
    let descriptor_jobs = ((budget.saturating_sub(10)) / WORKER_DESCRIPTORS).clamp(1, 32);
    let memory_jobs = memory_jobs()?;
    let allowed = descriptor_jobs.min(memory_jobs);
    if allowed == 0 {
        return Err(io::Error::new(if request.options.jobs.is_some() { io::ErrorKind::InvalidInput } else { io::ErrorKind::OutOfMemory }, "address-space budget cannot admit the transfer queue and workers"));
    }
    match request.options.jobs {
        Some(jobs) if jobs.get() > allowed => Err(io::Error::new(io::ErrorKind::InvalidInput, "jobs exceeds descriptor or memory budget")),
        Some(jobs) => Ok(jobs.get()),
        None => Ok(std::thread::available_parallelism().map(usize::from).unwrap_or(1).min(4).min(allowed)),
    }
}

pub fn execute(request: &Request, cancellation: &Cancellation, sink: &dyn EventSink) -> Outcome {
    let mut completion = Completion::Complete;
    let cwd = match fs::open(&request.context.cwd, OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC, Mode::empty()) {
        Ok(cwd) => cwd,
        Err(error) => return early_error(cancellation, sink, &request.context.cwd, error.into()),
    };
    let jobs = match resource_jobs(request) {
        Ok(jobs) => jobs,
        Err(error) => return early_error(cancellation, sink, &request.context.cwd, error),
    };
    if !request.options.dry_run
        && let Err(error) = check_recovery_roots(request, cwd.as_fd()) { return early_error(cancellation, sink, &error.path, error.error); }
    let plan = match policy::preflight(request, cwd.as_fd()) {
        Ok(plan) => plan,
        Err(error) => return early_error(cancellation, sink, &error.path, error.error),
    };
    if let Err(error) = validate_hardlink_devices(&plan.operands) { return early_error(cancellation, sink, &error.path, error.error); }
    let mut hardlink_members = std::collections::HashMap::new();
    for operand in &plan.operands {
        if !matches!(operand.action, Action::Skip | Action::SameEntry)
            && matches!(operand.source_observed.identity.kind, EntryKind::RegularFile | EntryKind::Symlink)
            && operand.source_observed.links > 1
        {
            *hardlink_members.entry(operand.source_observed.identity).or_insert(0) += 1;
        }
    }
    let invocation = Invocation { request, cancellation, sink, cwd: cwd.as_fd(), progress: Mutex::new(Progress::default()), hardlinks: Mutex::new(None), self_changes: Mutex::new(None), hardlink_members: Mutex::new(hardlink_members), deferred_flags: Mutex::new(None), active_hardlinks: Mutex::new(std::collections::HashSet::new()), hardlink_ready: Condvar::new(), renamed_trees: Mutex::new(None), track_renamed_trees: request.options.merge || matches!(&request.operands, crate::Operands::Into { rest, .. } if !rest.is_empty()), renamed_tree_cursor: AtomicU64::new(0), copied_hardlinks: AtomicBool::new(false), unverified_directory_rename: AtomicBool::new(false), root_discovery_active: Mutex::new(false), root_discovery_ready: Condvar::new(), stopped: AtomicBool::new(false), jobs, metrics: Mutex::new(crate::Metrics::default()), descriptor_reservation: std::sync::atomic::AtomicUsize::new(0), staging_unsupported: Mutex::new(std::collections::HashSet::new()), staging_warned: Mutex::new(false), direct_warned: Mutex::new(false), lossy_consent: LossyConsent::new(), #[cfg(test)] hook: HOOK.with(|hook| hook.borrow().clone()) };
    let mut outcomes = vec![None; plan.operands.len()];
    let mut ready = vec![false; plan.operands.len()];
    let mut next_outcome = 0;
    for (index, operand) in plan.operands.iter().enumerate() {
        let identity = operand.source_observed.identity;
        if cancellation.is_cancelled() {
            outcomes[index] = Some(OperandState::Cancelled);
            ready[index] = true;
            let remaining = invocation.consume_hardlink_member(identity);
            let pending_flags = match invocation.has_pending_final_flags(identity) {
                Ok(pending) => pending,
                Err(error) => {
                    completion = Completion::Failed;
                    invocation.emit(Event::Diagnostic(Diagnostic { path: operand.source.clone(), message: error.to_string() }));
                    true
                },
            };
            if remaining == 0 && pending_flags {
                for (member, prior) in plan.operands.iter().enumerate().take(index + 1) {
                    if prior.source_observed.identity == identity && outcomes[member].is_some() {
                        outcomes[member] = Some(match outcomes[member].unwrap() {
                            OperandState::Copied | OperandState::Moved | OperandState::DestinationPublishedSourceRetained => OperandState::DestinationPartiallyPublished,
                            state => state,
                        });
                        ready[member] = true;
                    }
                }
            }
            while next_outcome < outcomes.len() && ready[next_outcome] {
                let state = outcomes[next_outcome].unwrap();
                let operand = &plan.operands[next_outcome];
                invocation.emit(Event::Operand(OperandOutcome { source: operand.source.clone(), destination: operand.destination.clone(), state }));
                next_outcome += 1;
            }
            continue;
        }
        let result = execute_operand(&invocation, operand, plan.into_directory.as_ref().map(AsFd::as_fd));
        let state = match result {
            Ok(state) => state,
            Err(failure) => {
                completion = Completion::Failed;
                invocation.update(|progress| progress.failed_files += 1);
                invocation.emit(Event::Diagnostic(Diagnostic { path: operand.source.clone(), message: failure.error.to_string() }));
                if cancellation.is_cancelled() && failure.state == OperandState::FailedBeforePublication { OperandState::Cancelled } else { failure.state }
            }
        };
        outcomes[index] = Some(state);
        let remaining = invocation.consume_hardlink_member(identity);
        let pending_flags = match invocation.has_pending_final_flags(identity) {
            Ok(pending) => pending,
            Err(error) => {
                completion = Completion::Failed;
                invocation.emit(Event::Diagnostic(Diagnostic { path: operand.source.clone(), message: error.to_string() }));
                true
            },
        };
        if pending_flags {
            if remaining == 0 {
                match transfer::finalize_hardlink_group(&invocation, identity) {
                    Ok(()) => {},
                    Err(error) => {
                        completion = Completion::Failed;
                        invocation.emit(Event::Diagnostic(Diagnostic { path: operand.source.clone(), message: error.to_string() }));
                        for (member, prior) in plan.operands.iter().enumerate().take(index + 1) {
                            if prior.source_observed.identity == identity && outcomes[member].is_some() {
                                outcomes[member] = Some(match outcomes[member].unwrap() {
                                    OperandState::SourcePartiallyRetired | OperandState::SourceRemovedSyncFailed => OperandState::SourcePartiallyRetired,
                                    _ => OperandState::DestinationPartiallyPublished,
                                });
                                ready[member] = true;
                            }
                        }
                    },
                }
                for (member, prior) in plan.operands.iter().enumerate().take(index + 1) {
                    if prior.source_observed.identity == identity && outcomes[member].is_some() { ready[member] = true; }
                }
            }
        } else {
            ready[index] = true;
        }
        while next_outcome < outcomes.len() && ready[next_outcome] {
            let state = outcomes[next_outcome].unwrap();
            let operand = &plan.operands[next_outcome];
            invocation.emit(Event::Operand(OperandOutcome { source: operand.source.clone(), destination: operand.destination.clone(), state }));
            next_outcome += 1;
        }
        invocation.emit(Event::Progress(*invocation.progress.lock().unwrap()));
        invocation.stopped.store(false, Ordering::Release);
    }
    match cancellation.reason() {
        Some(CancelReason::User) => completion = Completion::Cancelled,
        Some(CancelReason::Output) => completion = Completion::Failed,
        None => {},
    }
    Outcome { progress: *invocation.progress.lock().unwrap(), completion, metrics: *invocation.metrics.lock().unwrap() }
}

fn check_recovery_roots(request: &Request, cwd: BorrowedFd<'_>) -> Result<(), PathError> {
    let check = |path: &Path| -> Result<(), PathError> {
        let root = Root::establish(cwd, path, Requirement::MayBeAbsent)
            .map_err(|error| PathError::new(path, error))?;
        let parent = path.parent().filter(|parent| !parent.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
        fdu_posix::quarantine::Session::check_recovery(root.parent.as_fd())
            .map_err(|error| PathError::new(parent, io::Error::new(error.kind(), error.to_string())))?;
        if root.observed.is_some_and(|entry| entry.identity.kind == EntryKind::Directory) {
            let directory = root.open_directory().map_err(|error| PathError::new(path, error))?;
            fdu_posix::quarantine::Session::check_recovery(directory.as_fd())
                .map_err(|error| PathError::new(path, io::Error::new(error.kind(), error.to_string())))?;
        }
        Ok(())
    };
    match &request.operands {
        crate::Operands::Exact { source, destination } => { check(source)?; check(destination) },
        crate::Operands::Into { directory, first, rest } => {
            policy::into_basename(first).map_err(|error| PathError::new(first, error))?;
            for source in rest { policy::into_basename(source).map_err(|error| PathError::new(source, error))?; }
            check(directory)?;
            check(first)?;
            for source in rest { check(source)?; }
            Ok(())
        },
    }
}

fn early_error(cancellation: &Cancellation, sink: &dyn EventSink, path: &Path, error: io::Error) -> Outcome {
    let mut completion = if error.kind() == io::ErrorKind::InvalidInput { Completion::InvalidRequest } else { Completion::Failed };
    if sink.emit(Event::Diagnostic(Diagnostic { path: path.to_path_buf(), message: error.to_string() })).is_err() { cancellation.cancel_for_output(); }
    if cancellation.reason() == Some(CancelReason::User) { completion = Completion::Cancelled; }
    Outcome { progress: Progress::default(), completion, metrics: crate::Metrics::default() }
}

struct Failure {
    state: OperandState,
    error: io::Error,
}
impl From<rustix::io::Errno> for Failure {
    fn from(error: rustix::io::Errno) -> Self { io::Error::from(error).into() }
}
impl From<io::Error> for Failure {
    fn from(error: io::Error) -> Self { Self { state: OperandState::FailedBeforePublication, error } }
}

fn execute_operand(invocation: &Invocation<'_>, operand: &PlannedOperand, into: Option<BorrowedFd<'_>>) -> Result<OperandState, Failure> {
    invocation.checkpoint()?;
    if operand.action == Action::Skip {
        invocation.update(|progress| progress.skipped_files += 1);
        return Ok(OperandState::Skipped);
    }
    if operand.action == Action::SameEntry { return Ok(OperandState::SameEntry); }
    let mut source = Root::establish(invocation.cwd, &operand.source, Requirement::Existing)?;
    let destination = match into {
        Some(parent) => Root::establish_at(parent, &operand.destination_name, &operand.destination, Requirement::MayBeAbsent)?,
        None => Root::establish(invocation.cwd, &operand.destination, Requirement::MayBeAbsent)?,
    };
    if roots::observe_fd(source.parent.as_fd())?.identity != operand.source_parent || roots::observe_fd(destination.parent.as_fd())?.identity != operand.destination_parent {
        return Err(io::Error::other("operand parent identity changed after preflight").into());
    }
    let effective = invocation.effective(operand.source_observed)?;
    let expected_destination = operand.destination_observed.map(|expected| invocation.effective(expected)).transpose()?;
    let destination_matches = match expected_destination {
        Some(expected) => destination.observed.is_some_and(|observed| anchored::unchanged(expected, observed)),
        None => destination.observed.is_none(),
    };
    if !source.observed.is_some_and(|observed| anchored::unchanged(effective, observed)) || !destination_matches {
        return Err(io::Error::other("operand changed after preflight").into());
    }
    source.observed = Some(effective);
    if invocation.request.options.dry_run { return dry_run::plan(invocation, &source, &destination, operand.action).map_err(Into::into); }
    if invocation.request.operation == Operation::Move && operand.action != Action::Merge && invocation.rename_preserves_hardlinks(&source)? {
        match rename_object(invocation, &source, &destination, operand.action) {
            Ok(state) => return Ok(state),
            Err(failure) if failure.error.raw_os_error() == Some(libc::EXDEV) => {},
            Err(failure) if operand.action == Action::Replace
                && failure.state == OperandState::FailedBeforePublication
                && (failure.error.kind() == io::ErrorKind::Unsupported || crate::platform::rename_flags_unsupported(&failure.error)) => {
                return lossy_replace(invocation, source, destination);
            },
            Err(failure) => return Err(failure),
        }
    }
    if operand.action == Action::Merge {
        transfer::merge(invocation, &source, &destination)
    } else {
        let identity = effective.identity;
        let defer_flags = invocation.hardlink_members_remaining(identity) > 1 || invocation.has_pending_final_flags(identity)?;
        let receipt = transfer::whole(invocation, source, &destination, operand.action, defer_flags)?;
        match receipt {
            Some(_receipt) if invocation.has_pending_final_flags(identity)? => Err(Failure {
                state: OperandState::DestinationPublishedSourceRetained,
                error: io::Error::other("blocking metadata awaits completion of the hardlink group; source retained"),
            }),
            Some(receipt) => retirement::retire(invocation, receipt),
            None => Ok(OperandState::Copied),
        }
    }
}

fn lossy_replace(invocation: &Invocation<'_>, source: Root, destination: Root) -> Result<OperandState, Failure> {
    let fail = |error: io::Error| Failure { state: OperandState::FailedBeforePublication, error };
    let source_observed = source.observed.ok_or_else(|| fail(io::Error::other("replacement source absent")))?;
    let destination_observed = destination.observed.ok_or_else(|| fail(io::Error::other("replacement destination absent")))?;
    if !matches!(source_observed.identity.kind, EntryKind::RegularFile | EntryKind::Symlink)
        || !matches!(destination_observed.identity.kind, EntryKind::RegularFile | EntryKind::Symlink)
        || source_observed.links > 1
    {
        return Err(fail(io::Error::new(io::ErrorKind::Unsupported, "lossy replacement supports only unlinked files and symlinks")));
    }
    anchored::require_unchanged(source.parent.as_fd(), &source.name, invocation.effective(source_observed)?).map_err(fail)?;
    anchored::require_unchanged(destination.parent.as_fd(), &destination.name, invocation.effective(destination_observed)?).map_err(fail)?;
    let detail = "replacement cannot use atomic exchange on this filesystem; the old destination may be lost and interruption can leave a partial replacement";
    if !invocation.confirm_lossy(&destination.path, detail) {
        return Err(io::Error::new(io::ErrorKind::Unsupported, "lossy replace declined").into());
    }
    invocation.fault("before_lossy_replace").map_err(fail)?;
    fs::unlinkat(&destination.parent, &destination.name, fs::AtFlags::empty()).map_err(|error| fail(error.into()))?;
    invocation.remember_change(roots::observe_fd(destination.parent.as_fd()).map_err(fail)?)?;
    let receipt = transfer::whole(invocation, source, &destination, Action::Transfer, false)?;
    match receipt {
        Some(receipt) => retirement::retire(invocation, receipt),
        None => Ok(OperandState::Copied),
    }
}

fn replace_by_exchange(from_parent: BorrowedFd<'_>, from_name: &OsStr, to_parent: BorrowedFd<'_>, to_name: &OsStr, expected: Observation) -> io::Result<Observation> {
    crate::platform::rename_exchange(from_parent, from_name, to_parent, to_name)?;
    let displaced = roots::observe(from_parent, from_name);
    if let Ok(displaced) = displaced {
        let mut compared = expected;
        compared.ctime = displaced.ctime;
        if anchored::unchanged(compared, displaced) { return Ok(displaced); }
    }
    crate::platform::rename_exchange(from_parent, from_name, to_parent, to_name).map_err(|error| io::Error::new(error.kind(), format!("replacement displaced an unobserved destination and could not restore it; it remains at the source name: {error}")))?;
    Err(io::Error::other("destination changed during replacement; previous destination restored"))
}

fn remember_restoration(invocation: &Invocation<'_>, expected: Observation, parent_before: Observation, parent: BorrowedFd<'_>, name: &OsStr) -> io::Result<()> {
    let restored = roots::observe(parent, name)?;
    let mut comparable = expected;
    comparable.ctime = restored.ctime;
    if !anchored::unchanged(comparable, restored) { return Err(io::Error::other("restored entry version changed")); }
    invocation.remember_change(restored)?;
    let actual_parent = roots::observe_fd(parent)?;
    let mut expected_parent = parent_before;
    expected_parent.size = actual_parent.size;
    expected_parent.mtime = actual_parent.mtime;
    expected_parent.ctime = actual_parent.ctime;
    if !anchored::unchanged(expected_parent, actual_parent) { return Err(io::Error::other("restored parent metadata changed")); }
    invocation.remember_change(actual_parent)
}

fn retire_displaced(invocation: &Invocation<'_>, parent: BorrowedFd<'_>, name: &OsStr, displaced: Observation, existing_session: Option<&fdu_posix::quarantine::Session>) -> io::Result<()> {
    retire_displaced_with_publication(invocation, parent, name, displaced, existing_session, None)
}

fn retire_displaced_with_publication(invocation: &Invocation<'_>, parent: BorrowedFd<'_>, name: &OsStr, displaced: Observation, existing_session: Option<&fdu_posix::quarantine::Session>, publication: Option<(&Root, &Root)>) -> io::Result<()> {
    use fdu_posix::quarantine::{Ancestor, Boundary, Removal, Retirement, Session};
    let owned_session;
    let (session, ancestors) = if let Some(session) = existing_session {
        (session, vec![Ancestor { name: session.name().to_os_string(), identity: roots::observe_fd(parent)?.identity.file }])
    } else {
        owned_session = Session::start(parent)?;
        (&owned_session, Vec::new())
    };
    let linked = if displaced.links > 1 && matches!(displaced.identity.kind, EntryKind::RegularFile | EntryKind::Symlink) {
        let (parent, name) = publication.map_or((parent, name), |(_, destination)| (destination.parent.as_fd(), destination.name.as_os_str()));
        let fd = fdu_posix::identity::open_no_follow(parent, name, displaced.identity.kind)?;
        if !anchored::unchanged(displaced, roots::observe_fd(fd.as_fd())?) { return Err(io::Error::other("displaced destination changed before unlink")); }
        Some(fd)
    } else { None };
    let request = Retirement::new(ancestors, name.to_os_string(), displaced.identity)?;
    let mut captured = None;
    let displaced_version = std::cell::Cell::new(displaced);
    let parent_before = roots::observe_fd(parent)?;
    let mut authorize = |boundary, held_parent: BorrowedFd<'_>, held_name: &OsStr| {
        let displaced = displaced_version.get();
        if publication.is_some() {
            match boundary {
                Boundary::IntentPublished => invocation.fault("replacement_intent_published")?,
                Boundary::Published => invocation.fault("replacement_published")?,
                Boundary::Captured => invocation.fault("replacement_captured")?,
                Boundary::Unlinked => invocation.fault("replacement_unlinked")?,
                _ => {},
            }
        }
        match boundary {
            Boundary::BeforeCapture => anchored::require_unchanged(parent, name, displaced),
            Boundary::Restored => remember_restoration(invocation, captured.unwrap_or(displaced), parent_before, held_parent, held_name),
            Boundary::Captured => {
                let actual = roots::observe(held_parent, held_name)?;
                let mut comparable = displaced;
                comparable.ctime = actual.ctime;
                if !anchored::unchanged(comparable, actual) { return Err(io::Error::other("displaced destination changed during capture")); }
                invocation.remember_change(actual)?;
                captured = Some(actual);
                Ok(())
            },
            Boundary::BeforeUnlink => {
                invocation.checkpoint()?;
                anchored::require_unchanged(held_parent, held_name, captured.ok_or_else(|| io::Error::other("displaced capture observation missing"))?)
            },
            Boundary::Unlinked => {
                if let Some(linked) = &linked {
                    let actual = roots::observe_fd(linked.as_fd())?;
                    let mut expected = captured.ok_or_else(|| io::Error::other("displaced capture observation missing"))?;
                    expected.links = expected.links.checked_sub(1).ok_or_else(|| io::Error::other("destination link count underflow"))?;
                    expected.ctime = actual.ctime;
                    if !anchored::unchanged(expected, actual) { return Err(io::Error::other("displaced hardlink changed during unlink")); }
                    invocation.remember_change(actual)?;
                }
                Ok(())
            },
            _ => Ok(()),
        }
    };
    let result = if let Some((source, destination)) = publication {
        let publication = fdu_posix::quarantine::Publication::new(source.observed.ok_or_else(|| io::Error::other("replacement source absent"))?.identity, destination.parent_identity()?.file, destination.name.clone())?;
        session.remove_after_publication(parent, request, publication, || {
            invocation.checkpoint()?;
            anchored::require_unchanged(source.parent.as_fd(), &source.name, invocation.effective(source.observed.unwrap())?)?;
            anchored::require_unchanged(destination.parent.as_fd(), &destination.name, displaced)?;
            let exchanged = replace_by_exchange(source.parent.as_fd(), &source.name, destination.parent.as_fd(), &destination.name, displaced)?;
            displaced_version.set(exchanged);
            if exchanged.links > 1 { invocation.remember_change(exchanged)?; }
            let published = roots::observe(destination.parent.as_fd(), &destination.name)?;
            let mut expected = invocation.effective(source.observed.unwrap())?;
            expected.ctime = published.ctime;
            if !anchored::unchanged(expected, published) { return Err(io::Error::other("replacement source changed during exchange")); }
            if published.links > 1 { invocation.remember_change(published)?; }
            Ok(())
        }, &mut authorize)
    } else { session.remove(parent, request, &mut authorize) };
    let result = match result {
        Ok(Removal::Removed) => Ok(()),
        Ok(Removal::Changed | Removal::AlreadyAbsent) => Err(io::Error::other("displaced destination changed before retirement")),
        Err(error) => Err(error.error),
    };
    if existing_session.is_none()
        && let Err(cleanup) = session.finish() { return Err(match result { Err(error) => io::Error::new(error.kind(), format!("{error}; journal cleanup failed: {cleanup}")), Ok(()) => cleanup }); }
    result
}

fn rename_object(invocation: &Invocation<'_>, source: &Root, destination: &Root, action: Action) -> Result<OperandState, Failure> {
    invocation.checkpoint()?;
    let tracked_directory = invocation.prepare_directory_rename(source, destination)?;
    anchored::require_unchanged(source.parent.as_fd(), &source.name, source.observed.unwrap())?;
    match action {
        Action::Replace => {
            invocation.fault("rename")?;
            let expected = destination.observed.ok_or_else(|| io::Error::other("replacement target is absent"))?;
            invocation.fault("before_replace")?;
            retire_displaced_with_publication(invocation, source.parent.as_fd(), &source.name, expected, None, Some((source, destination))).map_err(|error| {
                let published = roots::observe(destination.parent.as_fd(), &destination.name).is_ok_and(|actual| actual.identity == source.observed.unwrap().identity);
                Failure { state: if published { OperandState::SourcePartiallyRetired } else { OperandState::FailedBeforePublication }, error }
            })?;
            invocation.fault("after_replace").map_err(|error| Failure { state: OperandState::SourcePartiallyRetired, error })?;
        },
        Action::Transfer => {
            let flagged = invocation.fault("rename").and_then(|()| crate::platform::rename_noreplace(source.parent.as_fd(), &source.name, destination.parent.as_fd(), &destination.name));
            if let Err(error) = flagged {
                if !crate::platform::rename_flags_unsupported(&error) { return Err(error.into()); }
                match roots::observe(destination.parent.as_fd(), &destination.name) {
                    Ok(_) => return Err(io::Error::new(io::ErrorKind::AlreadyExists, "destination appeared before unflagged rename").into()),
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {},
                    Err(error) => return Err(error.into()),
                }
                crate::platform::rename_plain(source.parent.as_fd(), &source.name, destination.parent.as_fd(), &destination.name)?;
            }
        },
        _ => return Err(io::Error::other("invalid rename action").into()),
    }
    if tracked_directory { invocation.unverified_directory_rename.store(true, Ordering::Release); }
    let expected = source.observed.unwrap();
    let actual = roots::observe(destination.parent.as_fd(), &destination.name).map_err(|error| Failure { state: OperandState::SourcePartiallyRetired, error })?;
    let mut renamed_expected = expected;
    renamed_expected.ctime = actual.ctime;
    if !anchored::unchanged(renamed_expected, actual) {
        return Err(Failure { state: OperandState::SourcePartiallyRetired, error: io::Error::other("renamed object identity changed") });
    }
    if tracked_directory {
        invocation.fault("renamed_directory_record").map_err(|error| Failure { state: OperandState::SourcePartiallyRetired, error })?;
        invocation.renamed_trees.lock().unwrap().as_mut().unwrap().set_output(&destination.path, actual).map_err(|error| Failure { state: OperandState::SourcePartiallyRetired, error })?;
        invocation.unverified_directory_rename.store(false, Ordering::Release);
    }
    if matches!(actual.identity.kind, EntryKind::RegularFile | EntryKind::Symlink) && actual.links > 1 {
        invocation.remember_change(actual).map_err(|error| Failure { state: OperandState::SourcePartiallyRetired, error })?;
        invocation.remember_hardlink(&Record { source: destination.path.parent().filter(|parent| !parent.as_os_str().is_empty()).unwrap_or_else(|| std::path::Path::new(".")).to_path_buf(), destination: PathBuf::from(&destination.name), observed: actual, published: actual.identity, output: Some(actual), parent: Some(roots::observe_fd(destination.parent.as_fd())?.identity), anchor: Some(roots::observe_fd(destination.parent.as_fd())?.identity), ancestry: Vec::new(), final_flags: 0 })?;
    }
    invocation.update(|progress| { progress.discovered_files += 1; progress.completed_files += 1; });
    if invocation.request.options.durable {
        invocation.sync_directory(destination.parent.as_fd()).and_then(|()| crate::platform::sync_directory(source.parent.as_fd())).map_err(|error| Failure { state: OperandState::SourceRemovedSyncFailed, error })?;
    }
    Ok(OperandState::Moved)
}

#[cfg(test)]
thread_local! {
    static HOOK: std::cell::RefCell<Option<Hook>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
mod tests;

enum SpanKind { Transfer, Retirement }
struct Span<'a, 'b> { invocation: &'a Invocation<'b>, kind: SpanKind, start: std::time::Instant }
impl<'a, 'b> Span<'a, 'b> {
    fn new(invocation: &'a Invocation<'b>, kind: SpanKind) -> Self { Self { invocation, kind, start: std::time::Instant::now() } }
}
impl Drop for Span<'_, '_> {
    fn drop(&mut self) {
        let mut metrics = self.invocation.metrics.lock().unwrap();
        match self.kind { SpanKind::Transfer => metrics.transfer_elapsed += self.start.elapsed(), SpanKind::Retirement => metrics.source_retirement_elapsed += self.start.elapsed() }
    }
}

fn validate_hardlink_devices(operands: &[PlannedOperand]) -> Result<(), PathError> {
    let mut known = std::collections::HashMap::new();
    for (index, operand) in operands.iter().enumerate() {
        if matches!(operand.action, Action::Skip | Action::SameEntry) || !matches!(operand.source_observed.identity.kind, EntryKind::RegularFile | EntryKind::Symlink) || operand.source_observed.links < 2 { continue; }
        let identity = operand.source_observed.identity;
        let device = operand.destination_parent.device;
        if let Some(previous) = known.get(&identity) {
            if *previous != device { return Err(PathError::new(&operand.source, io::Error::new(io::ErrorKind::Unsupported, "hardlink group cannot span destination filesystems"))); }
        } else if known.len() < 4096 {
            known.insert(identity, device);
        } else {
            for previous in &operands[..index] {
                if !matches!(previous.action, Action::Skip | Action::SameEntry) && previous.source_observed.identity == identity && previous.destination_parent.device != device {
                    return Err(PathError::new(&operand.source, io::Error::new(io::ErrorKind::Unsupported, "hardlink group cannot span destination filesystems")));
                }
            }
        }
    }
    Ok(())
}

fn memory_jobs() -> io::Result<usize> {
    let Some(limit) = rustix::process::getrlimit(rustix::process::Resource::As).current else { return Ok(32); };
    #[cfg(target_os = "linux")]
    let used = {
        let mut status = String::new();
        std::fs::File::open("/proc/self/status")?.take(64 * 1024).read_to_string(&mut status)?;
        let size = status.lines().find_map(|line| line.strip_prefix("VmSize:")).and_then(|line| line.split_whitespace().next()).ok_or_else(|| io::Error::other("address-space usage is unavailable"))?;
        size.parse::<u64>().map_err(|_| io::Error::other("address-space usage is malformed"))?.checked_mul(1024).ok_or_else(|| io::Error::other("address-space usage overflow"))?
    };
    #[cfg(target_os = "macos")]
    let used = crate::platform::address_space_bytes()?;
    let available = limit.saturating_sub(used).saturating_sub(crate::RECORD_MEMORY_BYTES as u64 + THREAD_STACK_BYTES as u64);
    let worker_bytes = THREAD_STACK_BYTES + crate::TRANSFER_BUFFER_BYTES + 4 * crate::platform::METADATA_CAPTURE_BYTES;
    Ok((available / worker_bytes as u64).min(32) as usize)
}
