// On aarch64 musl rustc passes `-no-pie` to clang, which reports it unused. `CARGO_BUILD_WARNINGS=deny`
// would fail the lint on that linker output; `-D warnings` never covered it.
#![allow(linker_messages)]

use std::path::{Path, PathBuf};

fn main() {
    let manifest_dir = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR"));
    let epsh = std::env::var_os("CARGO_PKG_NAME").is_some_and(|name| name == "epsh");
    let script = if epsh { manifest_dir.join("build.rs") } else { manifest_dir.join("crates/epsh/build.rs") };
    let checkout = if epsh { manifest_dir.join("../..") } else { manifest_dir };
    let dot_git = checkout.join(".git");
    println!("cargo:rerun-if-changed={}", script.display());
    if dot_git.is_file() {
        println!("cargo:rerun-if-changed={}", dot_git.display());
    }
    if let Some(revision) = revision(&dot_git) {
        println!("cargo:rustc-env=ISH_REVISION={revision}");
    }
}

// Reads the checkout's HEAD without running git, so builds inside containers
// whose git rejects the checkout owner still embed the revision.
fn revision(dot_git: &Path) -> Option<String> {
    let git_dir = git_dir(dot_git)?;
    let common_dir = match std::fs::read_to_string(git_dir.join("commondir")) {
        Ok(relative) => git_dir.join(relative.trim()),
        Err(_) => git_dir.clone(),
    };
    let head_path = git_dir.join("HEAD");
    println!("cargo:rerun-if-changed={}", head_path.display());
    let head = std::fs::read_to_string(&head_path).ok()?;
    let head = head.trim();
    let id = match head.strip_prefix("ref: ") {
        Some(reference) => resolve(&common_dir, reference)?,
        None => head.to_owned(),
    };
    let is_object_id = id.len() >= 40 && id.bytes().all(|byte| byte.is_ascii_hexdigit());
    is_object_id.then(|| id[..12].to_owned())
}

fn git_dir(dot_git: &Path) -> Option<PathBuf> {
    if dot_git.is_dir() {
        return Some(dot_git.to_path_buf());
    }
    let pointer = std::fs::read_to_string(dot_git).ok()?;
    let target = pointer.trim().strip_prefix("gitdir: ")?;
    Some(dot_git.parent()?.join(target))
}

fn resolve(common_dir: &Path, reference: &str) -> Option<String> {
    let loose = common_dir.join(reference);
    let packed = common_dir.join("packed-refs");
    println!("cargo:rerun-if-changed={}", loose.display());
    println!("cargo:rerun-if-changed={}", packed.display());
    if let Ok(id) = std::fs::read_to_string(&loose) {
        return Some(id.trim().to_owned());
    }
    let packed = std::fs::read_to_string(&packed).ok()?;
    packed.lines().find_map(|line| {
        let (id, name) = line.split_once(' ')?;
        (name == reference).then(|| id.to_owned())
    })
}
