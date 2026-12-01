use crate::fsutil;
use crate::{RootAnchor, open_root_no_follow};
use fdu_core::EntryType;
use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::path::Path;

#[cfg(target_os = "linux")]
use crate::linux::platform::{IndexedDirectoryStream, scan_hints, with_indexed_directory_buffer};
#[cfg(target_os = "macos")]
use crate::macos::{IndexedDirectoryStream, scan_hints, with_indexed_directory_buffer};

/// Newest modification time in a tree and the number of entries examined.
///
/// The root's own mtime is included. Symlinks contribute their own mtime but
/// are not followed, unreadable entries are skipped, and `entry_budget` bounds
/// the work; the newest time seen before it runs out is returned.
///
/// # Errors
///
/// Returns an error when the root directory cannot be opened or duplicated,
/// or when reading an entry fails before the budget is exhausted.
pub fn newest_mtime_in_subtree(path: &Path, entry_budget: usize) -> io::Result<(i64, usize)> {
    let root: RootAnchor = open_root_no_follow(path)?;
    let mut newest = root.modified_time().unix_seconds().unwrap_or(i64::MIN);
    let mut pending: Vec<OwnedFd> = vec![root.try_clone_fd()?];
    let mut visited = 0;

    while let Some(dir) = pending.pop() {
        if visited >= entry_budget {
            break;
        }
        let hints = scan_hints(dir.as_fd());
        with_indexed_directory_buffer(|buffer| {
            let mut stream = IndexedDirectoryStream::new(dir.as_fd(), buffer, hints);
            while let Some(entry) = stream.next_entry()? {
                if visited >= entry_budget {
                    return Ok(());
                }
                let name = entry.name();
                if name == c"." || name == c".." {
                    continue;
                }
                visited += 1;

                let (modified, kind) = match entry.bulk() {
                    Some(bulk) => (bulk.modified_time, bulk.entry_type),
                    None => match fsutil::stat_entry_at(dir.as_fd(), entry.name()) {
                        Ok(stat) => (stat.modified_time, stat.entry_type),
                        Err(_) => continue,
                    },
                };
                if let Some(seconds) = modified.unix_seconds() {
                    if seconds > newest {
                        newest = seconds;
                    }
                }
                if kind == EntryType::Directory {
                    if let Ok(child) = fsutil::open_directory_at(dir.as_fd(), entry.name()) {
                        pending.push(child);
                    }
                }
            }
            Ok::<(), io::Error>(())
        })?;
    }
    Ok((newest, visited))
}
