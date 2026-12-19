use fdu_core::{EntryType, ExclusionReason, NodeId, NodeRecord, NodeState, Tree};
use hashbrown::HashSet;
use std::fmt;
use std::io;
use std::os::fd::OwnedFd;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::SyncSender;
use std::sync::Arc;

const OUTCOME_BATCH_SIZE: usize = 2048;


const PROGRESS_INTERVAL: std::time::Duration = std::time::Duration::from_millis(50);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Disposition {
    Retain,
    Enter,
    Remove,
}

#[derive(Clone, Debug)]
pub struct SkippedEntry {
    pub node: NodeId,
    pub reason: &'static str,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Protection {
    PreferJournal,
    RequireJournal,
    IdleTree,
}

impl Protection {
    fn allows_fallback(self, error: &io::Error) -> bool {
        self == Self::PreferJournal && fdu_posix::quarantine::allows_direct_fallback(error)
    }
}

pub struct DeletionPlan {
    tree: Arc<Tree>,
    protection: Protection,
    pub roots: Vec<NodeId>,
    pub targets: Vec<NodeId>,
    pub disposition: Option<Vec<Disposition>>,
    pub skipped: Vec<SkippedEntry>,
    pub apparent_bytes: u64,
    pub allocated_bytes: u64,
}

impl DeletionPlan {
    /// Opt into checked, unjournaled unlink on a tree without concurrent writers.
    /// A replacement between the final observation and unlink can be deleted.
    #[must_use]
    pub fn for_idle_tree(mut self) -> Self {
        self.protection = Protection::IdleTree;
        self
    }

    /// Refuse deletion when journaled capture is unsupported.
    #[must_use]
    pub fn require_journal(mut self) -> Self {
        self.protection = Protection::RequireJournal;
        self
    }

    pub fn operation_count(&self) -> usize {
        self.targets.len()
    }

    pub fn tree(&self) -> &Arc<Tree> {
        &self.tree
    }
}




#[derive(Debug)]
pub struct Rejection {
    pub node: Option<NodeId>,
    pub reason: String,
}

#[derive(Debug)]
pub struct PlanError {
    pub rejected: Vec<Rejection>,
}

impl fmt::Display for PlanError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{} selected entr{} cannot be deleted", self.rejected.len(), if self.rejected.len() == 1 { "y" } else { "ies" })
    }
}

impl std::error::Error for PlanError {}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OutcomeKind {
    Deleted,
    DeletedSyncFailed,
    AlreadyAbsent,
    Changed,
    Failed,
    Cancelled,
}

#[derive(Debug)]
pub struct DeleteOutcome {
    pub node: NodeId,
    pub kind: OutcomeKind,
    pub message: Option<String>,
}

#[derive(Debug)]
pub enum DeleteEvent {
    Progress { completed: usize, total: usize, current: NodeId },
    Outcomes(Vec<DeleteOutcome>),
    Diagnostic { message: String },
    Failed { message: String },
    Finished,
}





pub fn create_plan(tree: Arc<Tree>, selected: &[NodeId]) -> Result<DeletionPlan, PlanError> {
    let mut rejected = Vec::new();
    if selected.is_empty() {
        rejected.push(Rejection { node: None, reason: "no entries are selected".to_owned() });
    }
    let mut unique = Vec::with_capacity(selected.len());
    let mut seen = HashSet::with_capacity(selected.len());
    for id in selected {
        if seen.insert(*id) {
            unique.push(*id);
        }
    }
    for id in &unique {
        let reject = |reason: &str| Rejection { node: Some(*id), reason: reason.to_owned() };
        match tree.record(*id) {
            None => rejected.push(reject("absent from the index")),
            Some(record) if *id == tree.root() || record.entry_type == EntryType::Root => {
                rejected.push(reject("the scan root is protected"));
            }
            Some(_) if has_selected_ancestor(&tree, &seen, *id) => {
                rejected.push(reject("already covered by a selected parent directory"));
            }
            Some(record) => {
                if let Some(reason) = ineligible_reason(&tree, *id, record.entry_type) {
                    rejected.push(reject(reason));
                }
            }
        }
    }
    if !unique.is_empty() && tree.record(tree.root()).expect("root record exists").state != NodeState::Complete {
        rejected.push(Rejection { node: None, reason: "root scan is not complete".to_owned() });
    }
    if !rejected.is_empty() {
        return Err(PlanError { rejected });
    }

    let overflow = |what: &str| PlanError {
        rejected: vec![Rejection { node: None, reason: format!("selected {what} byte total exceeds u64") }],
    };
    let mut targets = Vec::new();
    let mut apparent_bytes = 0u64;
    let mut allocated_bytes = 0u64;
    for root in &unique {
        let record = tree.record(*root).expect("validated deletion root");
        apparent_bytes = apparent_bytes.checked_add(record.apparent_bytes).ok_or_else(|| overflow("apparent"))?;
        allocated_bytes = allocated_bytes.checked_add(record.allocated_bytes).ok_or_else(|| overflow("allocated"))?;
        append_postorder(&tree, *root, &mut targets);
    }
    Ok(DeletionPlan {
        tree,
        protection: Protection::PreferJournal,
        roots: unique,
        targets,
        disposition: None,
        skipped: Vec::new(),
        apparent_bytes,
        allocated_bytes,
    })
}

pub fn create_browser_plan(tree: Arc<Tree>, selected: &[NodeId]) -> Result<DeletionPlan, PlanError> {
    let mut rejected = Vec::new();
    if selected.is_empty() {
        rejected.push(Rejection { node: None, reason: "no entries are selected".to_owned() });
    }
    let mut unique = Vec::with_capacity(selected.len());
    let mut seen = HashSet::with_capacity(selected.len());
    for id in selected {
        if seen.insert(*id) {
            unique.push(*id);
        }
    }
    for id in &unique {
        let reject = |reason: &str| Rejection { node: Some(*id), reason: reason.to_owned() };
        match tree.record(*id) {
            None => rejected.push(reject("absent from the index")),
            Some(record) if *id == tree.root() || record.entry_type == EntryType::Root => {
                rejected.push(reject("the scan root is protected"));
            }
            Some(_) if has_selected_ancestor(&tree, &seen, *id) => {
                rejected.push(reject("already covered by a selected parent directory"));
            }
            Some(_) => {}
        }
    }
    if !unique.is_empty() {
        let root_state = tree.record(tree.root()).expect("root record exists").state;
        let block = match root_state {
            NodeState::Complete | NodeState::Incomplete | NodeState::Scanning => None,
            _ => Some("root totals are stale; rescan first"),
        };
        if let Some(reason) = block {
            rejected.push(Rejection { node: None, reason: reason.to_owned() });
        }
    }
    if !rejected.is_empty() {
        return Err(PlanError { rejected });
    }

    let mut disposition = vec![Disposition::Retain; tree.len()];
    let mut targets = Vec::new();
    let mut skipped = Vec::new();
    let mut roots = Vec::with_capacity(unique.len());
    for root in &unique {
        classify_subtree(&tree, *root, &mut disposition, &mut targets, &mut skipped).map_err(|reason| PlanError {
            rejected: vec![Rejection { node: Some(*root), reason: reason.to_owned() }],
        })?;
        if disposition[root.index()] != Disposition::Retain {
            roots.push(*root);
        }
    }
    if targets.is_empty() {
        return Err(PlanError {
            rejected: skipped
                .into_iter()
                .map(|entry| Rejection { node: Some(entry.node), reason: entry.reason.to_owned() })
                .collect(),
        });
    }

    let overflow = |what: &str| PlanError {
        rejected: vec![Rejection { node: None, reason: format!("selected {what} byte total exceeds u64") }],
    };
    let mut apparent_bytes = 0u64;
    let mut allocated_bytes = 0u64;
    for target in &targets {
        let record = tree.record(*target).expect("validated deletion target");
        let covered = record.parent().is_some_and(|parent| disposition[parent.index()] == Disposition::Remove);
        if !covered {
            apparent_bytes = apparent_bytes.checked_add(record.apparent_bytes).ok_or_else(|| overflow("apparent"))?;
            allocated_bytes = allocated_bytes.checked_add(record.allocated_bytes).ok_or_else(|| overflow("allocated"))?;
        }
    }
    Ok(DeletionPlan {
        tree,
        protection: Protection::PreferJournal,
        roots,
        targets,
        disposition: Some(disposition),
        skipped,
        apparent_bytes,
        allocated_bytes,
    })
}

fn skip_reason(state: NodeState) -> &'static str {
    match state {
        NodeState::Excluded(ExclusionReason::MountBoundary) => "mount boundary is protected",
        NodeState::Excluded(ExclusionReason::UnsupportedAlias) => "unsupported directory alias is protected",
        NodeState::Complete => "nothing inside it can be deleted",
        NodeState::Scanning => "scan is still in progress",
        NodeState::Incomplete => "scan is incomplete",
        NodeState::Stale => "entry totals are stale; rescan first",
        NodeState::Tombstone => "entry has already been removed from the index",
    }
}

struct ClassifyFrame {
    node: NodeId,
    state: NodeState,
    next_child: Option<NodeId>,
    skipped_start: usize,
    all_removed: bool,
    any_planned: bool,
}

impl ClassifyFrame {
    fn settle(&mut self, child: Disposition) {
        self.all_removed &= child == Disposition::Remove;
        self.any_planned |= child != Disposition::Retain;
    }
}

enum Visit {
    Leaf(Disposition),
    Descend(ClassifyFrame),
}

const INVALID_INDEX: &str = "directory index is invalid";

fn visit_node(tree: &Tree, id: NodeId, targets: &mut Vec<NodeId>, disposition: &mut [Disposition], skipped: &mut Vec<SkippedEntry>) -> Result<Visit, &'static str> {
    let record = tree.record(id).ok_or(INVALID_INDEX)?;
    if record.entry_type == EntryType::Directory && matches!(record.state, NodeState::Complete | NodeState::Incomplete) {
        return Ok(Visit::Descend(ClassifyFrame {
            node: id,
            state: record.state,
            next_child: record.first_child(),
            skipped_start: skipped.len(),
            all_removed: true,
            any_planned: false,
        }));
    }
    if record.state == NodeState::Complete {
        disposition[id.index()] = Disposition::Remove;
        targets.push(id);
        return Ok(Visit::Leaf(Disposition::Remove));
    }
    skipped.push(SkippedEntry { node: id, reason: skip_reason(record.state) });
    Ok(Visit::Leaf(Disposition::Retain))
}

fn classify_subtree(
    tree: &Tree,
    root: NodeId,
    disposition: &mut [Disposition],
    targets: &mut Vec<NodeId>,
    skipped: &mut Vec<SkippedEntry>,
) -> Result<(), &'static str> {
    let mut stack = Vec::new();
    if let Visit::Descend(frame) = visit_node(tree, root, targets, disposition, skipped)? {
        stack.push(frame);
    }
    while let Some(top) = stack.last_mut() {
        if let Some(child) = top.next_child {
            top.next_child = tree.record(child).ok_or(INVALID_INDEX)?.next_sibling();
            match visit_node(tree, child, targets, disposition, skipped)? {
                Visit::Leaf(outcome) => top.settle(outcome),
                Visit::Descend(frame) => stack.push(frame),
            }
            continue;
        }
        let frame = stack.pop().expect("frame exists");
        let outcome = if frame.state == NodeState::Complete && frame.all_removed {
            targets.push(frame.node);
            Disposition::Remove
        } else if frame.any_planned {
            Disposition::Enter
        } else {
            skipped.truncate(frame.skipped_start);
            skipped.push(SkippedEntry { node: frame.node, reason: skip_reason(frame.state) });
            Disposition::Retain
        };
        disposition[frame.node.index()] = outcome;
        if let Some(parent) = stack.last_mut() {
            parent.settle(outcome);
        }
    }
    Ok(())
}

fn has_selected_ancestor(tree: &Tree, selected: &HashSet<NodeId>, id: NodeId) -> bool {
    let mut current = tree.record(id).and_then(|record| record.parent());
    while let Some(ancestor) = current {
        if selected.contains(&ancestor) {
            return true;
        }
        current = tree.record(ancestor).and_then(|record| record.parent());
    }
    false
}

fn ineligible_reason(tree: &Tree, id: NodeId, entry_type: EntryType) -> Option<&'static str> {
    let record = tree.record(id)?;
    match record.state {
        NodeState::Excluded(ExclusionReason::MountBoundary) => return Some("mount boundary is protected"),
        NodeState::Excluded(ExclusionReason::UnsupportedAlias) => return Some("unsupported directory alias is protected"),
        NodeState::Complete => {}
        NodeState::Scanning => return Some("scan is still in progress"),
        NodeState::Incomplete => return Some("scan is incomplete"),
        NodeState::Stale => return Some("entry totals are stale; rescan first"),
        NodeState::Tombstone => return Some("entry has already been removed from the index"),
    }
    if entry_type != EntryType::Directory {
        return None;
    }
    let mut pending = vec![WalkFrame::Children {
        next: record.first_child(),
        directories: false,
    }];
    while let Some(WalkFrame::Children { next, directories }) = pending.pop() {
        let Some(child) = next else {
            continue;
        };
        let Some(child_record) = tree.record(child) else {
            return Some("directory index is invalid");
        };
        pending.push(WalkFrame::Children {
            next: child_record.next_sibling(),
            directories,
        });
        if child_record.entry_type == EntryType::Directory {
            pending.push(WalkFrame::Children {
                next: child_record.first_child(),
                directories: false,
            });
        }
        match child_record.state {
            NodeState::Complete => {}
            NodeState::Excluded(ExclusionReason::MountBoundary) => return Some("subtree contains an excluded mount boundary"),
            NodeState::Excluded(ExclusionReason::UnsupportedAlias) => return Some("subtree contains an unsupported directory alias"),
            NodeState::Scanning => return Some("subtree scan is incomplete"),
            NodeState::Incomplete => return Some("subtree contains scan errors"),
            NodeState::Stale => return Some("subtree totals are stale; rescan first"),
            NodeState::Tombstone => return Some("subtree changed during a deletion operation"),
        }
    }
    None
}

enum WalkFrame {
    Enter(NodeId),
    Children { next: Option<NodeId>, directories: bool },
    Exit(NodeId),
}

fn append_postorder(tree: &Tree, root: NodeId, output: &mut Vec<NodeId>) {
    let mut stack = vec![WalkFrame::Enter(root)];
    while let Some(frame) = stack.pop() {
        match frame {
            WalkFrame::Enter(id) => {
                let record = tree.record(id).expect("validated deletion subtree");
                if record.entry_type == EntryType::Directory {
                    stack.push(WalkFrame::Exit(id));
                    stack.push(WalkFrame::Children {
                        next: record.first_child(),
                        directories: true,
                    });
                    stack.push(WalkFrame::Children {
                        next: record.first_child(),
                        directories: false,
                    });
                } else {
                    output.push(id);
                }
            }
            WalkFrame::Children { next: Some(child), directories } => {
                let Some(record) = tree.record(child) else {
                    continue;
                };
                stack.push(WalkFrame::Children {
                    next: record.next_sibling(),
                    directories,
                });
                if (record.entry_type == EntryType::Directory) == directories {
                    stack.push(WalkFrame::Enter(child));
                }
            }
            WalkFrame::Children { next: None, .. } => {}
            WalkFrame::Exit(id) => output.push(id),
        }
    }
}






pub fn execute(
    root: OwnedFd,
    plan: DeletionPlan,
    cancelled: Arc<AtomicBool>,
    sender: SyncSender<DeleteEvent>,
) {
    posix::run(root, plan, cancelled, sender);
}

mod posix {
    use fdu_posix::quarantine;
    use fdu_posix::identity::{DIRECTORY_FLAGS, MountIdentity, directory_state, identity, entry_type, retry_errno};
    use super::*;
    use rustc_hash::FxHashMap;
    use rustix::fs::{self, AtFlags, Mode, Stat};
    use rustix::io::Errno;
    use std::os::fd::{AsFd, BorrowedFd};
    use std::os::unix::ffi::OsStrExt;
    use std::sync::atomic::{AtomicU64, AtomicUsize};
    use std::sync::Mutex;
    use std::time::Instant;

    const DELETE_THREADS: usize = 16;
    const DELETE_BATCH_SIZE: usize = 256;

    
    
    struct DirContext {
        fd: OwnedFd,
        node: NodeId,
    }

    struct DirectoryWalkFrame {
        node: NodeId,
        parent: NodeId,
        children: Vec<NodeId>,
        next_child: usize,
        ancestry: Arc<[quarantine::Ancestor]>,
    }

    #[derive(Clone, Copy, Eq, PartialEq)]
    enum SiblingWalk {
        Sequential,
        Split,
    }

    struct Deletion<'a> {
        tree: &'a Tree,
        disposition: Option<&'a [Disposition]>,
        quarantine: Option<&'a quarantine::Session>,
        idle_tree: bool,
        root_mount: MountIdentity,
        cancelled: &'a AtomicBool,
        sender: &'a SyncSender<DeleteEvent>,
        recorded: Vec<AtomicBool>,
        outcomes: Mutex<Vec<DeleteOutcome>>,
        completed: AtomicUsize,
        total: usize,
        started: Instant,
        last_progress_nanos: AtomicU64,
        receiver_gone: AtomicBool,
    }

    pub(super) fn run(
        root: OwnedFd,
        plan: DeletionPlan,
        cancelled: Arc<AtomicBool>,
        sender: SyncSender<DeleteEvent>,
    ) {
        let tree: &Tree = &plan.tree;
        let root_record = tree.record(tree.root()).expect("tree has root");
        let expected_root = root_record.identity;
        let root_mount = match directory_state(root.as_fd()) {
            Ok((identity, mount)) if identity == expected_root => mount,
            Ok(_) => {
                send_failure(&sender, "scan root identity changed before deletion");
                return;
            }
            Err(error) => {
                send_failure(&sender, &error.to_string());
                return;
            }
        };
        let _idle_lock;
        let quarantine = if plan.protection == Protection::IdleTree {
            _idle_lock = match quarantine::Session::lock_clean_root(root.as_fd()) {
                Ok(lock) => lock,
                Err(error) => { send_failure(&sender, &error.to_string()); return; }
            };
            None
        } else {
            match quarantine::Session::start(root.as_fd()) {
                Ok(session) => Some(session),
                Err(error) if plan.protection.allows_fallback(&error) => {
                    let _ = sender.send(DeleteEvent::Diagnostic { message: format!("warning: deletion quarantine unsupported; deleting directly without journaled recovery: {error}") });
                    None
                }
                Err(error) => { send_failure(&sender, &error.to_string()); return; }
            }
        };
        let deletion = Deletion {
            tree,
            disposition: plan.disposition.as_deref(),
            quarantine: quarantine.as_ref(),
            idle_tree: plan.protection == Protection::IdleTree,
            root_mount,
            cancelled: &cancelled,
            sender: &sender,
            recorded: (0..tree.len()).map(|_| AtomicBool::new(false)).collect(),
            outcomes: Mutex::new(Vec::with_capacity(OUTCOME_BATCH_SIZE)),
            completed: AtomicUsize::new(0),
            total: plan.targets.len(),
            started: Instant::now(),
            last_progress_nanos: AtomicU64::new(0),
            receiver_gone: AtomicBool::new(false),
        };

        
        
        let mut groups: FxHashMap<usize, Vec<NodeId>> = FxHashMap::default();
        for selected in &plan.roots {
            let parent = tree
                .record(*selected)
                .and_then(NodeRecord::parent)
                .expect("deletion targets have parents");
            groups.entry(parent.index()).or_default().push(*selected);
        }
        let root_context = match root.try_clone() {
            Ok(fd) => Arc::new(DirContext { fd, node: tree.root() }),
            Err(error) => {
                send_failure(&sender, &error.to_string());
                return;
            }
        };
        let pool = match rayon::ThreadPoolBuilder::new()
            .num_threads(DELETE_THREADS)
            .thread_name(|index| format!("fdu-delete-{index}"))
            .build()
        {
            Ok(pool) => pool,
            Err(error) => {
                send_failure(&sender, &error.to_string());
                return;
            }
        };
        let deletion = &deletion;
        // Hash collection order is arbitrary, so groups are spawned in parent
        // index order to keep deletion request order reproducible.
        let mut groups: Vec<(usize, Vec<NodeId>)> = groups.into_iter().collect();
        groups.sort_unstable_by_key(|&(parent, _)| parent);
        pool.scope(|scope| {
            for (parent, selected) in groups {
                let root_context = Arc::clone(&root_context);
                scope.spawn(move |scope| {
                    let parent = NodeId::from_index(parent).expect("indexed parent");
                    delete_group(deletion, &root_context, parent, selected, scope);
                });
            }
        });
        drop(pool);

        if deletion.receiver_gone.load(Ordering::Relaxed) {
            return;
        }
        
        let mut outcomes = std::mem::take(&mut *deletion.outcomes.lock().expect("outcomes are not poisoned"));
        for node in plan.targets.iter().copied() {
            if !deletion.recorded[node.index()].swap(true, Ordering::Relaxed) {
                outcomes.push(DeleteOutcome { node, kind: OutcomeKind::Cancelled, message: None });
                if outcomes.len() >= OUTCOME_BATCH_SIZE && !flush(&sender, &mut outcomes) {
                    return;
                }
            }
        }
        if !flush(&sender, &mut outcomes) {
            return;
        }
        if let Some(session) = &quarantine {
            if let Err(error) = session.finish() {
                send_failure(&sender, &error.to_string());
                return;
            }
        }
        let _ = sender.send(DeleteEvent::Finished);
    }

    impl Deletion<'_> {
        fn stopped(&self) -> bool {
            self.cancelled.load(Ordering::Relaxed) || self.receiver_gone.load(Ordering::Relaxed) || self.quarantine.is_some_and(|session| session.recovery_required())
        }

        fn record(&self, node: NodeId, kind: OutcomeKind, message: Option<String>) {
            self.record_many(std::iter::once(DeleteOutcome { node, kind, message }));
        }

        fn record_many(&self, pending: impl Iterator<Item = DeleteOutcome>) {
            let mut remaining = pending.peekable();
            while remaining.peek().is_some() {
                let mut count = 0;
                let mut current = None;
                let batch = {
                    let mut outcomes = self.outcomes.lock().expect("outcomes are not poisoned");
                    while outcomes.len() < OUTCOME_BATCH_SIZE {
                        let Some(outcome) = remaining.next() else { break };
                        let node = outcome.node;
                        if !self.recorded[node.index()].swap(true, Ordering::Relaxed) {
                            current = Some(node);
                            count += 1;
                            outcomes.push(outcome);
                        }
                    }
                    (outcomes.len() == OUTCOME_BATCH_SIZE)
                        .then(|| std::mem::replace(&mut *outcomes, Vec::with_capacity(OUTCOME_BATCH_SIZE)))
                };
                let Some(current) = current else { continue };
                let completed = self.completed.fetch_add(count, Ordering::Relaxed) + count;
                if let Some(batch) = batch {
                    if self.sender.send(DeleteEvent::Outcomes(batch)).is_err() {
                        self.receiver_gone.store(true, Ordering::Relaxed);
                    }
                }
                self.report_progress(completed, current);
            }
        }

        fn report_progress(&self, completed: usize, current: NodeId) {
            let now = u64::try_from(self.started.elapsed().as_nanos()).unwrap_or(u64::MAX);
            let interval = u64::try_from(PROGRESS_INTERVAL.as_nanos()).unwrap_or(u64::MAX);
            let last = self.last_progress_nanos.load(Ordering::Relaxed);
            if now.saturating_sub(last) < interval
                || self
                    .last_progress_nanos
                    .compare_exchange(last, now, Ordering::Relaxed, Ordering::Relaxed)
                    .is_err()
            {
                return;
            }
            match self.sender.try_send(DeleteEvent::Progress { completed, total: self.total, current }) {
                
                Ok(()) | Err(std::sync::mpsc::TrySendError::Full(_)) => {}
                Err(std::sync::mpsc::TrySendError::Disconnected(_)) => {
                    self.receiver_gone.store(true, Ordering::Relaxed);
                }
            }
        }

        
        
        fn record_below(&self, node: NodeId, kind: OutcomeKind, message: &str) {
            let mut stack = vec![node];
            while let Some(current) = stack.pop() {
                for child in self.tree.children(current) {
                    if self.tree.record(child).is_some_and(|record| record.entry_type == EntryType::Directory) {
                        stack.push(child);
                    }
                    self.record(child, kind, Some(message.to_owned()));
                }
            }
        }
    }

    fn delete_group<'scope>(
        deletion: &'scope Deletion<'_>,
        root_context: &Arc<DirContext>,
        parent: NodeId,
        selected: Vec<NodeId>,
        scope: &rayon::Scope<'scope>,
    ) {
        let context = match open_context(deletion, root_context, parent) {
            Ok(context) => context,
            Err(message) => {
                for node in selected {
                    deletion.record(node, OutcomeKind::Failed, Some(message.clone()));
                    deletion.record_below(node, OutcomeKind::Failed, &message);
                }
                return;
            }
        };
        let ancestry = directory_ancestry(deletion.tree, parent);
        let mut batch = Vec::new();
        for node in selected {
            if deletion.stopped() {
                return;
            }
            if let Some(disp) = deletion.disposition {
                if disp[node.index()] == Disposition::Retain {
                    continue;
                }
            }
            let is_directory = deletion
                .tree
                .record(node)
                .is_some_and(|record| record.entry_type == EntryType::Directory);
            if is_directory {
                if !batch.is_empty() {
                    delete_files_batch(deletion, context.fd.as_fd(), &ancestry, &mut batch);
                    if deletion.stopped() {
                        return;
                    }
                }
                let context = Arc::clone(&context);
                let siblings = if deletion.idle_tree { SiblingWalk::Split } else { SiblingWalk::Sequential };
                scope.spawn(move |_| delete_directory(deletion, context, node, siblings));
            } else {
                batch.push(node);
                if batch.len() >= DELETE_BATCH_SIZE {
                    delete_files_batch(deletion, context.fd.as_fd(), &ancestry, &mut batch);
                    if deletion.stopped() {
                        return;
                    }
                }
            }
        }
        if !batch.is_empty() {
            delete_files_batch(deletion, context.fd.as_fd(), &ancestry, &mut batch);
        }
    }

    fn open_context(
        deletion: &Deletion<'_>,
        root_context: &Arc<DirContext>,
        node: NodeId,
    ) -> Result<Arc<DirContext>, String> {
        let tree = deletion.tree;
        let mut path = Vec::new();
        let mut current = Some(node);
        while let Some(next) = current {
            if next == tree.root() {
                break;
            }
            path.push(next);
            current = tree.record(next).and_then(NodeRecord::parent);
            if current.is_none() {
                return Err("parent missing from index".to_owned());
            }
        }
        let mut fd = root_context.fd.try_clone().map_err(|error| error.to_string())?;
        let mut current = root_context.node;
        for next in path.into_iter().rev() {
            fd = open_checked(deletion, fd.as_fd(), next).map_err(|(_, message)| message)?;
            current = next;
        }
        Ok(Arc::new(DirContext { fd, node: current }))
    }

    fn open_checked(
        deletion: &Deletion<'_>,
        parent: BorrowedFd<'_>,
        node: NodeId,
    ) -> Result<OwnedFd, (OutcomeKind, String)> {
        let record = deletion.tree.record(node).expect("path node exists");
        let name = deletion.tree.name(node).ok_or((OutcomeKind::Failed, "directory name missing".to_owned()))?;
        quarantine::validate_name(name).map_err(|error| (OutcomeKind::Failed, error.to_string()))?;
        let fd = match retry_errno(|| fs::openat(parent, name, DIRECTORY_FLAGS, Mode::empty())) {
            Ok(fd) => fd,
            Err(Errno::NOENT) => return Err((OutcomeKind::AlreadyAbsent, "directory is already gone".to_owned())),
            Err(error) => {
                if let Ok(latest) = stat_at(parent, name) {
                    if identity(&latest).ok() != Some(record.identity) || entry_type(&latest) != record.entry_type {
                        return Err((OutcomeKind::Changed, "directory was replaced during validation".to_owned()));
                    }
                }
                return Err((OutcomeKind::Failed, io::Error::from(error).to_string()));
            }
        };
        let (found, mount) = directory_state(fd.as_fd()).map_err(|error| (OutcomeKind::Failed, error.to_string()))?;
        if found != record.identity {
            return Err((OutcomeKind::Changed, "directory was replaced".to_owned()));
        }
        if mount != deletion.root_mount {
            return Err((OutcomeKind::Changed, "directory became a mount boundary".to_owned()));
        }
        Ok(fd)
    }

    fn delete_directory(
        deletion: &Deletion<'_>,
        parent: Arc<DirContext>,
        node: NodeId,
        siblings: SiblingWalk,
    ) {
        if deletion.stopped() {
            return;
        }
        let mut current = match open_checked(deletion, parent.fd.as_fd(), node) {
            Ok(fd) => fd,
            Err((kind, message)) => {
                deletion.record(node, kind, Some(message.clone()));
                let below = if kind == OutcomeKind::AlreadyAbsent { OutcomeKind::AlreadyAbsent } else { OutcomeKind::Failed };
                deletion.record_below(node, below, &message);
                return;
            }
        };
        let mut stack = vec![directory_walk_frame(deletion.tree, deletion.disposition, node, parent.node, directory_ancestry(deletion.tree, node))];
        if siblings == SiblingWalk::Split {
            let children = &stack[0].children;
            let first = children.partition_point(|&id| deletion.tree.record(id).expect("indexed child").entry_type != EntryType::Directory);
            let directories = &children[first..];
            if directories.len() >= 2 {
                let context = Arc::new(DirContext { fd: current, node });
                for files in children[..first].chunks(DELETE_BATCH_SIZE) {
                    if deletion.stopped() { return; }
                    delete_idle_files(deletion, context.fd.as_fd(), files);
                }
                let walk = |nodes: &[NodeId]| {
                    for &child in nodes {
                        if deletion.stopped() { break; }
                        delete_directory(deletion, Arc::clone(&context), child, SiblingWalk::Sequential);
                    }
                };
                let (left, right) = directories.split_at(directories.len() / 2);
                rayon::join(|| walk(left), || walk(right));
                if !deletion.stopped() && deletion.disposition.is_none_or(|d| d[node.index()] == Disposition::Remove) {
                    remove_directory(deletion, parent.fd.as_fd(), node);
                }
                return;
            }
        }
        let mut batch: Vec<NodeId> = Vec::new();

        loop {
            if deletion.stopped() {
                return;
            }

            let child = {
                let frame = stack.last_mut().expect("directory frame exists");
                let child = frame.children.get(frame.next_child).copied();
                frame.next_child += usize::from(child.is_some());
                child
            };
            if let Some(child) = child {
                if deletion.tree.record(child).expect("indexed child").entry_type == EntryType::Directory {
                    if !batch.is_empty() {
                        let ancestry = Arc::clone(&stack.last().expect("directory frame exists").ancestry);
                        delete_files_batch(deletion, current.as_fd(), &ancestry, &mut batch);
                        if deletion.stopped() {
                            return;
                        }
                    }
                    match open_checked(deletion, current.as_fd(), child) {
                        Ok(directory) => {
                            let frame = stack.last().expect("parent directory frame exists");
                            let parent_node = frame.node;
                            let ancestry = child_ancestry(deletion.tree, &frame.ancestry, child);
                            current = directory;
                            stack.push(directory_walk_frame(deletion.tree, deletion.disposition, child, parent_node, ancestry));
                        }
                        Err((kind, message)) => {
                            deletion.record(child, kind, Some(message.clone()));
                            let below = if kind == OutcomeKind::AlreadyAbsent { OutcomeKind::AlreadyAbsent } else { OutcomeKind::Failed };
                            deletion.record_below(child, below, &message);
                        }
                    }
                } else {
                    batch.push(child);
                    if batch.len() >= DELETE_BATCH_SIZE {
                        let ancestry = Arc::clone(&stack.last().expect("directory frame exists").ancestry);
                        delete_files_batch(deletion, current.as_fd(), &ancestry, &mut batch);
                        if deletion.stopped() {
                            return;
                        }
                    }
                }
                continue;
            }

            if !batch.is_empty() {
                let ancestry = Arc::clone(&stack.last().expect("directory frame exists").ancestry);
                delete_files_batch(deletion, current.as_fd(), &ancestry, &mut batch);
                if deletion.stopped() {
                    return;
                }
            }

            let frame = stack.last().expect("directory frame exists");
            let finished = frame.node;
            let removable = match deletion.disposition {
                Some(disp) => disp[finished.index()] == Disposition::Remove,
                None => true,
            };
            if stack.len() == 1 {
                if removable {
                    remove_directory(deletion, parent.fd.as_fd(), finished);
                }
                return;
            }

            let expected_parent = frame.parent;
            match open_parent_checked(deletion, current.as_fd(), expected_parent) {
                Ok(parent_fd) => {
                    if removable {
                        remove_directory(deletion, parent_fd.as_fd(), finished);
                    }
                    stack.pop();
                    current = parent_fd;
                }
                Err((kind, message)) => {
                    let selected = stack[0].node;
                    deletion.record(finished, kind, Some(message.clone()));
                    deletion.record(selected, OutcomeKind::Failed, Some(message.clone()));
                    deletion.record_below(selected, OutcomeKind::Failed, &message);
                    return;
                }
            }
        }
    }

    fn delete_idle_files(deletion: &Deletion<'_>, parent_fd: BorrowedFd<'_>, nodes: &[NodeId]) {
        let mut pending = Vec::with_capacity(nodes.len());
        for &node in nodes {
            if deletion.stopped() { break; }
            let record = deletion.tree.record(node).expect("indexed deletion target");
            let name = deletion.tree.name(node).expect("indexed entry has name");
            let (kind, message) = checked_unlink(parent_fd, name, record, Some(record.apparent_bytes));
            pending.push(DeleteOutcome { node, kind, message });
        }
        if pending.iter().any(|o| o.kind == OutcomeKind::Deleted) {
            let (kind, message) = sync_parent(parent_fd);
            if kind != OutcomeKind::Deleted {
                for entry in &mut pending {
                    if entry.kind == OutcomeKind::Deleted {
                        entry.kind = kind;
                        entry.message = message.clone();
                    }
                }
            }
        }
        deletion.record_many(pending.into_iter());
    }

    fn delete_files_batch(
        deletion: &Deletion<'_>,
        parent_fd: BorrowedFd<'_>,
        ancestry: &Arc<[quarantine::Ancestor]>,
        batch: &mut Vec<NodeId>,
    ) {
        if deletion.idle_tree {
            if batch.len() == DELETE_BATCH_SIZE {
                let (left, right) = batch.split_at(DELETE_BATCH_SIZE / 2);
                rayon::join(|| delete_idle_files(deletion, parent_fd, left), || delete_idle_files(deletion, parent_fd, right));
            } else {
                delete_idle_files(deletion, parent_fd, batch);
            }
            batch.clear();
            return;
        }
        let mut nodes = Vec::with_capacity(batch.len());
        let mut requests = Vec::with_capacity(batch.len());
        for node in batch.drain(..) {
            let record = deletion.tree.record(node).expect("indexed deletion target");
            let name = deletion.tree.name(node).expect("indexed entry has name");
            match quarantine::Retirement::with_parents(Arc::clone(ancestry), std::ffi::OsString::from(std::ffi::OsStr::from_bytes(name)), fdu_posix::identity::EntryIdentity { file: record.identity, kind: record.entry_type }) {
                Ok(request) => {
                    nodes.push(node);
                    requests.push(request);
                }
                Err(error) => deletion.record(node, OutcomeKind::Failed, Some(error.to_string())),
            }
        }
        if requests.is_empty() { return; }
        if deletion.quarantine.is_none() {
            for node in nodes {
                if deletion.stopped() {
                    deletion.record(node, OutcomeKind::Cancelled, None);
                    continue;
                }
                let record = deletion.tree.record(node).expect("indexed deletion target");
                let name = deletion.tree.name(node).expect("indexed entry has name");
                let (kind, message) = direct_remove(parent_fd, name, record);
                deletion.record(node, kind, message);
            }
            return;
        }
        let results = deletion.quarantine.expect("journaled session").remove_batch(parent_fd, requests, |boundary| {
            if matches!(boundary, quarantine::Boundary::BeforeCapture | quarantine::Boundary::BeforeUnlink) && deletion.stopped() {
                return Err(io::Error::new(io::ErrorKind::Interrupted, "deletion cancelled"));
            }
            Ok(())
        });
        let mut results = results.into_iter();
        deletion.record_many(nodes.into_iter().map(|node| {
            let result = results.next().unwrap_or_else(|| Err(quarantine::RemovalError { removed: false, error: io::Error::other("batch deletion result missing") }));
            let (kind, message) = if matches!(&result, Err(error) if error.error.kind() == io::ErrorKind::Interrupted) {
                (OutcomeKind::Cancelled, None)
            } else {
                removal_outcome(result)
            };
            DeleteOutcome { node, kind, message }
        }));
    }

    fn directory_ancestry(tree: &Tree, node: NodeId) -> Arc<[quarantine::Ancestor]> {
        let mut ancestry = Vec::new();
        let mut current = Some(node);
        while let Some(next) = current {
            if next == tree.root() { break; }
            let record = tree.record(next).expect("indexed ancestor");
            ancestry.push(quarantine::Ancestor {
                name: std::ffi::OsString::from(std::ffi::OsStr::from_bytes(tree.name(next).expect("indexed ancestor name"))),
                identity: record.identity,
            });
            current = record.parent();
        }
        ancestry.reverse();
        Arc::from(ancestry)
    }

    fn child_ancestry(tree: &Tree, parent: &Arc<[quarantine::Ancestor]>, node: NodeId) -> Arc<[quarantine::Ancestor]> {
        let mut ancestry = Vec::from(&**parent);
        let record = tree.record(node).expect("indexed child directory");
        ancestry.push(quarantine::Ancestor {
            name: std::ffi::OsString::from(std::ffi::OsStr::from_bytes(tree.name(node).expect("indexed child name"))),
            identity: record.identity,
        });
        Arc::from(ancestry)
    }

    fn directory_walk_frame(tree: &Tree, disposition: Option<&[Disposition]>, node: NodeId, parent: NodeId, ancestry: Arc<[quarantine::Ancestor]>) -> DirectoryWalkFrame {
        let mut children: Vec<_> = match disposition {
            Some(disp) => tree.children(node).filter(|child| disp[child.index()] != Disposition::Retain).collect(),
            None => tree.children(node).collect(),
        };
        children.sort_unstable_by_key(|child| {
            let record = tree.record(*child).expect("indexed child");
            (record.entry_type == EntryType::Directory, record.identity.inode)
        });
        DirectoryWalkFrame { node, parent, children, next_child: 0, ancestry }
    }

    fn open_parent_checked(
        deletion: &Deletion<'_>,
        child: BorrowedFd<'_>,
        parent: NodeId,
    ) -> Result<OwnedFd, (OutcomeKind, String)> {
        let fd = retry_errno(|| fs::openat(child, c"..", DIRECTORY_FLAGS, Mode::empty()))
            .map_err(|error| (OutcomeKind::Failed, io::Error::from(error).to_string()))?;
        let (found, mount) = directory_state(fd.as_fd()).map_err(|error| (OutcomeKind::Failed, error.to_string()))?;
        let expected = deletion.tree.record(parent).expect("parent directory is indexed");
        if found != expected.identity {
            return Err((OutcomeKind::Changed, "parent directory changed during deletion".to_owned()));
        }
        if mount != deletion.root_mount {
            return Err((OutcomeKind::Changed, "parent became a mount boundary".to_owned()));
        }
        Ok(fd)
    }

    fn remove_directory(deletion: &Deletion<'_>, parent_fd: BorrowedFd<'_>, node: NodeId) {
        let record = deletion.tree.record(node).expect("deletion target exists");
        let name = deletion.tree.name(node).expect("indexed entry has name");
        let latest = match stat_at(parent_fd, name) {
            Ok(stat) => stat,
            Err(Errno::NOENT) => return deletion.record(node, OutcomeKind::AlreadyAbsent, None),
            Err(error) => return deletion.record(node, OutcomeKind::Failed, Some(io::Error::from(error).to_string())),
        };
        match identity(&latest) {
            Ok(found) if found == record.identity && entry_type(&latest) == record.entry_type => {}
            Ok(_) => {
                return deletion.record(
                    node,
                    OutcomeKind::Changed,
                    Some("entry changed immediately before removal".to_owned()),
                );
            }
            Err(error) => return deletion.record(node, OutcomeKind::Failed, Some(error.to_string())),
        }
        capture_and_remove(deletion, parent_fd, name, node);
    }

    fn capture_and_remove(deletion: &Deletion<'_>, parent_fd: BorrowedFd<'_>, name: &[u8], node: NodeId) {
        if deletion.quarantine.is_none() {
            let record = deletion.tree.record(node).expect("indexed target");
            let (kind, message) = direct_remove(parent_fd, name, record);
            deletion.record(node, kind, message);
            return;
        }
        let mut parents = Vec::new();
        let mut current = deletion.tree.record(node).and_then(NodeRecord::parent);
        while let Some(parent) = current {
            if parent == deletion.tree.root() { break; }
            let record = deletion.tree.record(parent).expect("indexed ancestor");
            parents.push(quarantine::Ancestor { name: std::ffi::OsString::from(std::ffi::OsStr::from_bytes(deletion.tree.name(parent).expect("indexed ancestor name"))), identity: record.identity });
            current = record.parent();
        }
        parents.reverse();
        let record = deletion.tree.record(node).expect("indexed target");
        let request = quarantine::Retirement::new(parents, std::ffi::OsString::from(std::ffi::OsStr::from_bytes(name)), fdu_posix::identity::EntryIdentity { file: record.identity, kind: record.entry_type });
        let result = request.map_err(|error| quarantine::RemovalError { removed: false, error }).and_then(|request| deletion.quarantine.expect("journaled session").remove(parent_fd, request, |boundary, _, _| {
            if matches!(boundary, quarantine::Boundary::BeforeCapture | quarantine::Boundary::BeforeUnlink) && deletion.stopped() { return Err(io::Error::new(io::ErrorKind::Interrupted, "deletion cancelled")); }
            Ok(())
        }));
        let (kind, message) = removal_outcome(result);
        deletion.record(node, kind, message);
    }

    fn direct_remove(parent_fd: BorrowedFd<'_>, name: &[u8], record: &NodeRecord) -> (OutcomeKind, Option<String>) {
        let size = (record.apparent_bytes != 0).then_some(record.apparent_bytes);
        let result = checked_unlink(parent_fd, name, record, size);
        if result.0 == OutcomeKind::Deleted { sync_parent(parent_fd) } else { result }
    }

    fn checked_unlink(parent_fd: BorrowedFd<'_>, name: &[u8], record: &NodeRecord, expected_size: Option<u64>) -> (OutcomeKind, Option<String>) {
        if let Err(error) = quarantine::validate_name(name) {
            return (OutcomeKind::Failed, Some(error.to_string()));
        }
        let latest = match stat_at(parent_fd, name) {
            Ok(stat) => stat,
            Err(Errno::NOENT) => return (OutcomeKind::AlreadyAbsent, None),
            Err(error) => return (OutcomeKind::Failed, Some(io::Error::from(error).to_string())),
        };
        match identity(&latest) {
            Ok(found) if found == record.identity && entry_type(&latest) == record.entry_type => {
                if record.entry_type == EntryType::RegularFile {
                    #[allow(clippy::unnecessary_cast)]
                    if expected_size.is_some_and(|size| latest.st_size as u64 != size) {
                        return (
                            OutcomeKind::Changed,
                            Some("entry changed immediately before removal".to_owned()),
                        );
                    }
                    #[allow(clippy::unnecessary_cast)]
                    if let Some(mtime) = fdu_core::ModifiedTime::from_unix_seconds(latest.st_mtime as i64) {
                        if record.modified_time().unix_seconds().is_some() && mtime != record.modified_time() {
                            return (
                                OutcomeKind::Changed,
                                Some("entry changed immediately before removal".to_owned()),
                            );
                        }
                    }
                }
            }
            Ok(_) => return (OutcomeKind::Changed, Some("entry changed immediately before removal".to_owned())),
            Err(error) => return (OutcomeKind::Failed, Some(error.to_string())),
        }
        let flags = if record.entry_type == EntryType::Directory { AtFlags::REMOVEDIR } else { AtFlags::empty() };
        if let Err(error) = retry_errno(|| fs::unlinkat(parent_fd, name, flags)) {
            if error == Errno::NOENT {
                return (OutcomeKind::AlreadyAbsent, None);
            }
            if error == Errno::NOTEMPTY {
                return (OutcomeKind::Failed, Some(format!("directory gained unindexed children: {}", io::Error::from(error))));
            }
            return (OutcomeKind::Failed, Some(io::Error::from(error).to_string()));
        }
        (OutcomeKind::Deleted, None)
    }

    fn sync_parent(parent_fd: BorrowedFd<'_>) -> (OutcomeKind, Option<String>) {
        match retry_errno(|| fs::fsync(parent_fd)) {
            Ok(()) => (OutcomeKind::Deleted, None),
            Err(error) if io::Error::from(error).kind() == io::ErrorKind::Unsupported => (OutcomeKind::Deleted, None),
            Err(error) => (OutcomeKind::DeletedSyncFailed, Some(io::Error::from(error).to_string())),
        }
    }

    fn removal_outcome(result: Result<quarantine::Removal, quarantine::RemovalError>) -> (OutcomeKind, Option<String>) {
        match result {
            Ok(quarantine::Removal::Removed) => (OutcomeKind::Deleted, None),
            Ok(quarantine::Removal::AlreadyAbsent) => (OutcomeKind::AlreadyAbsent, None),
            Ok(quarantine::Removal::Changed) => (OutcomeKind::Changed, None),
            Err(error) => (if error.removed { OutcomeKind::DeletedSyncFailed } else { OutcomeKind::Failed }, Some(error.to_string())),
        }
    }

    fn stat_at(parent: BorrowedFd<'_>, name: &[u8]) -> Result<Stat, Errno> {
        retry_errno(|| fs::statat(parent, name, AtFlags::SYMLINK_NOFOLLOW))
    }


    fn flush(sender: &SyncSender<DeleteEvent>, outcomes: &mut Vec<DeleteOutcome>) -> bool {
        if outcomes.is_empty() {
            return true;
        }
        let values = std::mem::replace(outcomes, Vec::with_capacity(OUTCOME_BATCH_SIZE));
        sender.send(DeleteEvent::Outcomes(values)).is_ok()
    }

    fn send_failure(sender: &SyncSender<DeleteEvent>, message: &str) {
        let _ = sender.send(DeleteEvent::Failed {
            message: message.to_owned(),
        });
        let _ = sender.send(DeleteEvent::Finished);
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use fdu_core::NodeStatus;

        #[test]
        fn guarded_delete_never_falls_back_to_direct_unlink() {
            let unsupported = io::Error::from(io::ErrorKind::Unsupported);
            assert!(!Protection::RequireJournal.allows_fallback(&unsupported));
            assert!(Protection::PreferJournal.allows_fallback(&unsupported));
            assert!(!Protection::PreferJournal.allows_fallback(&io::Error::from(io::ErrorKind::PermissionDenied)));
        }

        #[test]
        fn removed_entry_with_sync_error_is_reported_removed_with_failure() {
            let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).unwrap().join(".work/tmp");
            std::fs::create_dir_all(&base).unwrap();
            let path = base.join(format!("fdu-sync-failure-{}", std::process::id()));
            std::fs::create_dir(&path).unwrap();
            std::fs::write(path.join("source"), b"removed bytes").unwrap();
            let root = std::fs::File::open(&path).unwrap();
            let expected = fdu_posix::identity::entry_identity(&stat_at(root.as_fd(), b"source").unwrap()).unwrap();
            let session = quarantine::Session::start(root.as_fd()).unwrap();
            let request = quarantine::Retirement::new(Vec::new(), "source".into(), expected).unwrap();
            let result = session.remove(root.as_fd(), request, |boundary, _, _| {
                if boundary == quarantine::Boundary::Unlinked { return Err(io::Error::other("injected synchronization failure")); }
                Ok(())
            });
            let (kind, message) = removal_outcome(result);
            assert_eq!(kind, OutcomeKind::DeletedSyncFailed);
            assert!(message.unwrap().contains("injected synchronization failure"));
            assert!(!path.join("source").exists());
            assert!(session.finish().is_err());
            drop(session);
            std::fs::remove_dir_all(path).unwrap();
        }

        #[test]
        fn direct_remove_deletes_only_verified_entries() {
            let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).unwrap().join(".work/tmp");
            std::fs::create_dir_all(&base).unwrap();
            let path = base.join(format!("fdu-direct-remove-{}", std::process::id()));
            std::fs::create_dir(&path).unwrap();
            std::fs::write(path.join("victim"), b"victim").unwrap();
            std::fs::write(path.join("target"), b"target").unwrap();
            std::os::unix::fs::symlink("target", path.join("link")).unwrap();
            std::fs::create_dir(path.join("empty")).unwrap();
            std::fs::create_dir(path.join("full")).unwrap();
            std::fs::write(path.join("full/unindexed"), b"late").unwrap();
            let root = std::fs::File::open(&path).unwrap();
            let root_identity = identity(&stat_at(root.as_fd(), b".").unwrap()).unwrap();
            let mut tree = Tree::new(b"root", root_identity, 2).unwrap();
            assert!(tree.set_state(tree.root(), NodeStatus::Complete));
            let root_id = tree.root();
            let identity_of = |name: &[u8]| identity(&stat_at(root.as_fd(), name).unwrap()).unwrap();
            let victim_stat = stat_at(root.as_fd(), b"victim").unwrap();
            #[allow(clippy::unnecessary_cast)]
            let victim = tree.append(root_id, b"victim", EntryType::RegularFile, identity(&victim_stat).unwrap(), 1, victim_stat.st_size as u64, 0, NodeStatus::Complete).unwrap();
            let _ = tree.set_modified_time(victim, fdu_core::ModifiedTime::from_unix_seconds(victim_stat.st_mtime as i64).unwrap());
            let link = tree.append(root_id, b"link", EntryType::Symlink, identity_of(b"link"), 1, 0, 0, NodeStatus::Complete).unwrap();
            let empty = tree.append(root_id, b"empty", EntryType::Directory, identity_of(b"empty"), 1, 0, 0, NodeStatus::Complete).unwrap();
            let full = tree.append(root_id, b"full", EntryType::Directory, identity_of(b"full"), 1, 0, 0, NodeStatus::Complete).unwrap();
            assert_eq!(direct_remove(root.as_fd(), b"victim", tree.record(victim).unwrap()).0, OutcomeKind::Deleted);
            assert!(!path.join("victim").exists());
            assert_eq!(direct_remove(root.as_fd(), b"victim", tree.record(victim).unwrap()).0, OutcomeKind::AlreadyAbsent);
            std::fs::write(path.join("victim"), b"replacement").unwrap();
            assert_eq!(direct_remove(root.as_fd(), b"victim", tree.record(victim).unwrap()).0, OutcomeKind::Changed);
            assert_eq!(std::fs::read(path.join("victim")).unwrap(), b"replacement");
            std::fs::remove_file(path.join("victim")).unwrap();
            assert_eq!(direct_remove(root.as_fd(), b"link", tree.record(link).unwrap()).0, OutcomeKind::Deleted);
            assert_eq!(std::fs::read(path.join("target")).unwrap(), b"target");
            assert_eq!(direct_remove(root.as_fd(), b"empty", tree.record(empty).unwrap()).0, OutcomeKind::Deleted);
            let (kind, message) = direct_remove(root.as_fd(), b"full", tree.record(full).unwrap());
            assert_eq!(kind, OutcomeKind::Failed);
            assert!(message.unwrap().contains("unindexed children"), "{kind:?}");
            assert!(path.join("full").is_dir() && path.join("full/unindexed").exists());
            std::fs::remove_dir_all(path).unwrap();
        }
    }

}

