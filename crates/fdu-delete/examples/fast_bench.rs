//! Deletion-phase comparison of fast fdu deletion with native rm on synthetic trees.
//! Usage: fast_bench SHAPE ENTRIES ROUNDS ARM... where SHAPE is flat, wide, deep, mixed or copy:/path
//! and ARM is rm or fast. Arm order rotates; rows report the deletion phase only.
use fdu_core::{EntryType, FileIdentity, ModifiedTime, NodeId, NodeStatus, Tree};
use fdu_delete::{create_browser_plan, execute, DeleteEvent, OutcomeKind};
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{mpsc, Arc};
use std::time::Instant;

fn cpu(who: i32) -> (f64, f64) {
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::zeroed();
    // SAFETY: the pointer refers to a live, correctly sized output structure.
    let status = unsafe { libc::getrusage(who, usage.as_mut_ptr()) };
    assert_eq!(status, 0);
    // SAFETY: all-zero bytes are a valid rusage, and a successful getrusage filled it.
    let usage = unsafe { usage.assume_init() };
    let ms = |t: libc::timeval| t.tv_sec as f64 * 1000.0 + t.tv_usec as f64 / 1000.0;
    (ms(usage.ru_utime), ms(usage.ru_stime))
}

#[derive(Clone, Copy, PartialEq)]
enum Arm { Rm, Fast }

enum Shape { Flat, Wide, Deep, Mixed, Copy(PathBuf) }

impl Shape {
    fn parse(value: &str) -> Self {
        match value {
            "flat" => Self::Flat,
            "wide" => Self::Wide,
            "deep" => Self::Deep,
            "mixed" => Self::Mixed,
            other => Self::Copy(other.strip_prefix("copy:").unwrap_or_else(|| panic!("unknown shape {other}")).into()),
        }
    }
}

impl Arm {
    fn parse(value: &str) -> Self {
        match value {
            "rm" => Self::Rm,
            "fast" => Self::Fast,
            other => panic!("unknown arm {other}"),
        }
    }
}

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_dir_all(&self.0) {
            eprintln!("cannot remove {}: {error}", self.0.display());
        }
    }
}

fn files(parent: &Path, count: usize) {
    for index in 0..count { fs::write(parent.join(format!("f{index:07}")), b"0123456789abcdef").unwrap(); }
}

fn fixture(root: &Path, shape: &Shape, entries: usize) {
    if let Shape::Copy(source) = shape {
        assert!(std::process::Command::new("/bin/cp").arg("-R").arg(source).arg(root).status().unwrap().success());
        return;
    }
    fs::create_dir(root).unwrap();
    let directories: Vec<(PathBuf, usize)> = match shape {
        Shape::Flat => vec![(root.join("d"), entries)],
        Shape::Wide => { let d = entries.isqrt(); (0..d).map(|i| (root.join(format!("d{i:05}")), entries / d)).collect() }
        Shape::Deep => (0..entries / 1000).flat_map(|chain| {
            let mut path = root.join(format!("c{chain:04}"));
            (0..100).map(move |level| { path = path.join(format!("l{level}")); (path.clone(), 9) }).collect::<Vec<_>>()
        }).collect(),
        Shape::Mixed => {
            let mut left = entries; let mut index = 0usize; let mut all = Vec::new();
            while left > 0 {
                let size = match index % 20 { 0 => 2000, 1..=4 => 150, 5..=10 => 20, _ => 2 }.min(left);
                all.push((root.join(format!("a{}/b{}/c{index:05}", index % 7, index % 31)), size)); left -= size; index += 1;
            }
            all
        }
        Shape::Copy(_) => unreachable!("copied above"),
    };
    for (path, _) in &directories { fs::create_dir_all(path).unwrap(); }
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| for _ in 0..6 { scope.spawn(|| while let Some((path, count)) = directories.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
        files(path, *count);
    }); });
}

fn index(root: &Path) -> (Tree, NodeId) {
    let identity = |m: &fs::Metadata| FileIdentity { device: m.dev(), inode: m.ino() };
    let mut tree = Tree::new(b"root", identity(&fs::symlink_metadata(root).unwrap()), 2).unwrap();
    let mut queue = vec![(tree.root(), root.to_path_buf())];
    let mut selected = None;
    while let Some((parent, path)) = queue.pop() {
        for entry in fs::read_dir(&path).unwrap() {
            let entry = entry.unwrap();
            let metadata = entry.metadata().unwrap();
            let kind = if metadata.is_dir() { EntryType::Directory } else if metadata.is_symlink() { EntryType::Symlink } else { EntryType::RegularFile };
            let bytes = if metadata.is_dir() { 0 } else { metadata.len() };
            let node = tree.append(parent, entry.file_name().as_bytes(), kind, identity(&metadata), metadata.nlink(), bytes, 0, NodeStatus::Complete).unwrap();
            tree.set_modified_time(node, ModifiedTime::from_unix_seconds(metadata.mtime()).unwrap());
            tree.add_to_ancestors(parent, bytes, 0, 1);
            if parent == tree.root() { selected = Some(node); }
            if metadata.is_dir() { queue.push((node, entry.path())); }
        }
    }
    tree.set_state(tree.root(), NodeStatus::Complete);
    (tree, selected.unwrap())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [shape_name, entries, rounds, arms @ ..] = args.as_slice() else { panic!("usage: fast_bench SHAPE ENTRIES ROUNDS ARM...") };
    let shape = Shape::parse(shape_name);
    let entries: usize = entries.parse().expect("ENTRIES is a number");
    let rounds: usize = rounds.parse().expect("ROUNDS is a number");
    let arms: Vec<(&String, Arm)> = arms.iter().map(|name| (name, Arm::parse(name))).collect();
    let scratch = Scratch(std::env::current_dir().unwrap().join(".work/tmp").join(format!("fast-bench-{}", std::process::id())));
    fs::create_dir_all(&scratch.0).unwrap();
    println!("shape,entries,round,arm,wall_ms,user_ms,system_ms");
    for round in 0..rounds {
        for position in 0..arms.len() {
            let shift = if round % 2 == 0 { position } else { arms.len() - 1 - position };
            let (arm_name, arm) = arms[(shift + round / 2) % arms.len()];
            let browser = scratch.0.join("browser");
            fs::create_dir(&browser).unwrap();
            let selected_path = browser.join("selected");
            fixture(&selected_path, &shape, entries);
            let (tree, node) = index(&browser);
            // SAFETY: sync has no arguments or preconditions.
            unsafe { libc::sync() };
            let (wall, before, after) = if arm == Arm::Rm {
                let before = cpu(libc::RUSAGE_CHILDREN);
                let start = Instant::now();
                assert!(std::process::Command::new("/bin/rm").arg("-rf").arg(&selected_path).status().unwrap().success());
                (start.elapsed(), before, cpu(libc::RUSAGE_CHILDREN))
            } else {
                let total = tree.len() - 1;
                let plan = create_browser_plan(Arc::new(tree), &[node]).unwrap().for_idle_tree();
                let fd = fs::File::open(&browser).unwrap().into();
                let (sender, receiver) = mpsc::sync_channel(8);
                let before = cpu(libc::RUSAGE_SELF);
                let start = Instant::now();
                let worker = std::thread::spawn(move || execute(fd, plan, Arc::new(AtomicBool::new(false)), sender));
                let mut outcomes = Vec::new();
                for event in receiver { if let DeleteEvent::Outcomes(batch) = event { outcomes.extend(batch); } }
                worker.join().unwrap();
                let result = (start.elapsed(), before, cpu(libc::RUSAGE_SELF));
                assert_eq!(outcomes.len(), total);
                assert!(outcomes.iter().all(|o| o.kind == OutcomeKind::Deleted));
                result
            };
            assert!(!selected_path.exists());
            fs::remove_dir(&browser).unwrap();
            println!("{shape_name},{entries},{},{arm_name},{:.3},{:.3},{:.3}", round + 1, wall.as_secs_f64() * 1000.0, after.0 - before.0, after.1 - before.1);
        }
    }
}
