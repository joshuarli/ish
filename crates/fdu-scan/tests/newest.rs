use fdu_scan::newest_mtime_in_subtree;
use std::fs::{self, File, FileTimes};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

static TEMP_ID: AtomicUsize = AtomicUsize::new(0);

fn tempdir() -> PathBuf {
    let scratch = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.work/tmp");
    fs::create_dir_all(&scratch).unwrap();
    let id = TEMP_ID.fetch_add(1, Ordering::Relaxed);
    let path = scratch.join(format!("fdu-newest-{}-{id}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir(&path).unwrap();
    path
}

fn set_mtime(path: &Path, secs: u64) {
    File::open(path)
        .unwrap()
        .set_times(
            FileTimes::new().set_modified(UNIX_EPOCH + Duration::from_secs(secs)),
        )
        .unwrap();
}

#[test]
fn newest_mtime_reaches_files_deep_in_the_tree() {
    let root = tempdir();
    let a = root.join("a");
    let b = a.join("b");
    let c = b.join("c");
    fs::create_dir_all(&c).unwrap();
    let file = c.join("file.txt");
    fs::write(&file, b"x").unwrap();

    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs();
    let old = now - 10 * 86400;
    for dir in [&a, &b, &c] {
        set_mtime(dir, old);
    }
    set_mtime(&file, now);

    let (newest, used) = newest_mtime_in_subtree(&root, 128).unwrap();
    assert!(newest >= now as i64, "expected the fresh file's mtime, got {newest}");
    assert!(used <= 128, "budget was exceeded: {used}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn dot_entries_do_not_escape_the_root() {
    let parent = tempdir();
    let root = parent.join("root");
    fs::create_dir(&root).unwrap();
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs();
    let old = now - 10 * 86400;
    set_mtime(&root, old);
    set_mtime(&parent, now);

    let (newest, used) = newest_mtime_in_subtree(&root, 128).unwrap();
    assert_eq!(newest, old as i64);
    assert_eq!(used, 0);
    let _ = fs::remove_dir_all(&parent);
}

#[test]
fn budget_bounds_the_scan() {
    let root = tempdir();
    for i in 0..64 {
        fs::write(root.join(format!("f{i:02}")), b"x").unwrap();
    }
    let (_, used) = newest_mtime_in_subtree(&root, 8).unwrap();
    assert!(used <= 8, "budget was exceeded: {used}");
    let _ = fs::remove_dir_all(&root);
}
