use super::posix::{checked_unlink, open_checked, open_context, open_parent_checked, sync_parent, Deletion, DirContext};
use super::{DeleteOutcome, Disposition, OutcomeKind};
use fdu_core::{EntryType, NodeId};
use std::os::fd::{AsFd, BorrowedFd};
use std::sync::Arc;

pub(super) const WORKERS: usize = 2;
const REPORT_ENTRIES: usize = 256;
const SPLIT_ENTRIES: usize = 512;
const MAX_NESTED_SPLITS: usize = 16;
// Directory fsync costs little on APFS but dominates deletion on ext4, where rm does not sync either.
const SYNC_BEFORE_REPORT: bool = cfg!(target_os = "macos");

struct Frame {
    node: NodeId,
    children: std::vec::IntoIter<NodeId>,
}

pub(super) struct Walk<'a>(pub &'a Deletion<'a>);

impl Walk<'_> {
    pub fn delete(&self, root: &Arc<DirContext>, parent: NodeId, selected: Vec<NodeId>) {
        match open_context(self.0, root, parent) {
            Ok(context) => self.siblings(context.fd.as_fd(), &self.unlink_order(selected.into_iter()), 0),
            Err((kind, message)) => {
                for node in selected {
                    self.fail_subtree(node, kind, &message);
                }
            }
        }
    }

    fn has_disposition(&self, node: NodeId, wanted: Disposition) -> bool {
        self.0.disposition.map_or(Disposition::Remove, |all| all[node.index()]) == wanted
    }

    fn is_directory(&self, node: NodeId) -> bool {
        self.0.tree.record(node).expect("indexed entry").entry_type == EntryType::Directory
    }

    fn unlink_order(&self, nodes: impl Iterator<Item = NodeId>) -> Vec<NodeId> {
        let mut nodes: Vec<_> = nodes.filter(|&node| !self.has_disposition(node, Disposition::Retain)).collect();
        nodes.sort_unstable_by_key(|&node| {
            let record = self.0.tree.record(node).expect("indexed entry");
            (record.entry_type == EntryType::Directory, record.identity.inode)
        });
        nodes
    }

    fn split_point(&self, nodes: &[NodeId], splits: usize) -> Option<usize> {
        if nodes.len() < 2 || splits == MAX_NESTED_SPLITS {
            return None;
        }
        let entries = |&node: &NodeId| self.0.tree.record(node).expect("indexed entry").descendant_entries as usize + 1;
        let total: usize = nodes.iter().map(entries).sum();
        if total < SPLIT_ENTRIES {
            return None;
        }
        let mut before = 0;
        let last_left = nodes.iter().position(|node| {
            before += entries(node);
            before * 2 >= total
        });
        last_left.map(|index| (index + 1).min(nodes.len() - 1))
    }

    fn siblings(&self, parent: BorrowedFd<'_>, nodes: &[NodeId], splits: usize) {
        if let Some(middle) = self.split_point(nodes, splits) {
            let (left, right) = nodes.split_at(middle);
            rayon::join(|| self.siblings(parent, left, splits + 1), || self.siblings(parent, right, splits + 1));
            return;
        }
        let mut outcomes = Vec::new();
        for &node in nodes {
            if self.0.stopped() {
                break;
            }
            if !self.is_directory(node) || self.walk_contents(parent, node, splits) {
                self.remove(parent, node, &mut outcomes);
            }
        }
        self.report(parent, &mut outcomes);
    }

    fn enter(&self, directory: BorrowedFd<'_>, node: NodeId, splits: usize) -> Frame {
        let mut children = self.unlink_order(self.0.tree.children(node));
        if self.split_point(&children, splits).is_some() {
            self.siblings(directory, &children, splits);
            children.clear();
        }
        Frame { node, children: children.into_iter() }
    }

    fn walk_contents(&self, parent: BorrowedFd<'_>, top: NodeId, splits: usize) -> bool {
        let mut current = match open_checked(self.0, parent, top) {
            Ok(directory) => directory,
            Err((kind, message)) => {
                self.fail_subtree(top, kind, &message);
                return false;
            }
        };
        let mut stack = vec![self.enter(current.as_fd(), top, splits)];
        let mut outcomes = Vec::new();
        while !self.0.stopped() {
            let frame = stack.last_mut().expect("directory frame exists");
            if let Some(node) = frame.children.next() {
                if !self.is_directory(node) {
                    self.remove(current.as_fd(), node, &mut outcomes);
                    continue;
                }
                self.report(current.as_fd(), &mut outcomes);
                match open_checked(self.0, current.as_fd(), node) {
                    Ok(directory) => {
                        current = directory;
                        stack.push(self.enter(current.as_fd(), node, splits));
                    }
                    Err((kind, message)) => self.fail_subtree(node, kind, &message),
                }
                continue;
            }
            self.report(current.as_fd(), &mut outcomes);
            let finished = frame.node;
            stack.pop();
            let Some(parent) = stack.last() else { return true };
            match open_parent_checked(self.0, current.as_fd(), parent.node) {
                Ok(directory) => {
                    current = directory;
                    self.remove(current.as_fd(), finished, &mut outcomes);
                }
                Err((kind, message)) => {
                    self.0.record(finished, kind, Some(message.clone()));
                    self.fail_subtree(top, OutcomeKind::Failed, &message);
                    return false;
                }
            }
        }
        self.report(current.as_fd(), &mut outcomes);
        false
    }

    fn remove(&self, parent: BorrowedFd<'_>, node: NodeId, outcomes: &mut Vec<DeleteOutcome>) {
        if !self.has_disposition(node, Disposition::Remove) {
            return;
        }
        let record = self.0.tree.record(node).expect("indexed deletion target");
        let name = self.0.tree.name(node).expect("indexed entry has name");
        let (kind, message) = checked_unlink(parent, name, record, Some(record.apparent_bytes));
        outcomes.push(DeleteOutcome { node, kind, message });
        if outcomes.len() == REPORT_ENTRIES {
            self.report(parent, outcomes);
        }
    }

    fn report(&self, parent: BorrowedFd<'_>, outcomes: &mut Vec<DeleteOutcome>) {
        if SYNC_BEFORE_REPORT && outcomes.iter().any(|outcome| outcome.kind == OutcomeKind::Deleted) {
            let (kind, message) = sync_parent(parent);
            if kind != OutcomeKind::Deleted {
                for outcome in outcomes.iter_mut().filter(|outcome| outcome.kind == OutcomeKind::Deleted) {
                    outcome.kind = kind;
                    outcome.message.clone_from(&message);
                }
            }
        }
        self.0.record_many(outcomes.drain(..));
    }

    fn fail_subtree(&self, top: NodeId, kind: OutcomeKind, message: &str) {
        let below = if kind == OutcomeKind::AlreadyAbsent { kind } else { OutcomeKind::Failed };
        self.0.record(top, kind, Some(message.to_owned()));
        self.0.record_below(top, below, message);
    }
}
