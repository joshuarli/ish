//! Opt-in native PTY benchmark. No real filesystem path is accepted as input.
#[path = "fdu_support.rs"]
mod fdu_support;

use fdu_support::TempDir;
use ptytest::{CommandSpec, ExitStatus, Key, PtyTest, Scenario, Size, TestEnv};
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const ORDERS: [[&str; 3]; 6] = [
    ["base", "candidate", "rm"],
    ["candidate", "rm", "base"],
    ["rm", "base", "candidate"],
    ["rm", "candidate", "base"],
    ["candidate", "base", "rm"],
    ["base", "rm", "candidate"],
];

struct Sample {
    confirm_ms: f64,
    scan_inclusive_ms: Option<f64>,
    cpu_ms: f64,
    scan_ms: Option<f64>,
    plan_render_ms: Option<f64>,
    worker_ms: Option<f64>,
    apply_ms: Option<f64>,
}

fn cpu_ms(output: &str) -> f64 {
    let value = |key| {
        output.lines().rev().find_map(|line| {
            let mut fields = line.split_ascii_whitespace();
            (fields.next()? == key).then(|| fields.next()?.parse::<f64>().ok())?
        }).unwrap_or_else(|| panic!("missing /usr/bin/time -p {key} result"))
    };
    1000.0 * (value("user") + value("sys"))
}

fn fdu_sample(clock: &Path, binary: &Path, fixture: &Path, expected: usize) -> Sample {
    let home = fixture.join("home");
    fs::create_dir(&home).unwrap();
    let command = CommandSpec::new(clock)
        .arg("-p")
        .arg(binary)
        .current_dir(fixture)
        .env("HOME", home)
        .env("USER", "fdu-bench")
        .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
        .env("LC_ALL", "C")
        .env("FDU_PROFILE", "1");
    let scenario = Scenario::new("native-fdu-apfs-sweep").unwrap()
        .command(command)
        .size(Size::new(120, 28).unwrap())
        .environment(TestEnv::hermetic().unwrap());
    let mut terminal = PtyTest::spawn(scenario).unwrap();
    let deadline = terminal.deadline(Duration::from_secs(90));
    let prompt = |screen: &ptytest::ScreenSnapshot| {
        let cursor = screen.cursor();
        screen.row(usize::from(cursor.row)).is_some_and(|row| {
            row.get(..usize::from(cursor.column)).is_some_and(|prefix| prefix.ends_with("$ "))
        })
    };
    terminal.wait_for_screen(deadline, "initial prompt", &prompt).unwrap();
    let started = Instant::now();
    terminal.send_bytes(deadline, b"fdu --interactive browser\r").unwrap();
    let ready = format!("{expected} entries ");
    terminal.wait_for_screen(deadline, "indexed fixture", |screen| {
        screen.row(screen.row_count() - 1).is_some_and(|row| row.trim_start().starts_with(&ready))
    }).unwrap();
    terminal.send_bytes(deadline, b"d").unwrap();
    terminal.wait_for_screen(deadline, "one marked item", |s| s.contains("Marked 1 item")).unwrap();
    terminal.send_key(deadline, Key::Tab).unwrap();
    let planning = Instant::now();
    terminal.send_key(deadline, Key::Ctrl('r')).unwrap();
    terminal.wait_for_screen(deadline, "confirm selection", |s| s.contains("Permanently delete")).unwrap();
    let plan_render_ms = planning.elapsed().as_secs_f64() * 1000.0;
    let confirm = Instant::now();
    terminal.send_key(deadline, Key::Enter).unwrap();
    let deleted = format!("Deleted {expected}");
    terminal.wait_for_screen(deadline, "completed exact selection", |s| s.contains(&deleted)).unwrap();
    let finished = Instant::now();
    terminal.send_bytes(deadline, b"q").unwrap();
    terminal.wait_for_screen(deadline, "prompt after deletion", &prompt).unwrap();
    terminal.send_bytes(deadline, b"exit\r").unwrap();
    assert_eq!(terminal.wait_for_exit(deadline).unwrap(), ExitStatus::Code(0));
    let output = String::from_utf8_lossy(terminal.raw_output());
    let profile = output.lines().find_map(|line| line.split_once("fdu-profile ").map(|(_, rest)| rest))
        .expect("fdu profile receipt");
    let profile_ms = |key| {
        profile.split_ascii_whitespace().filter_map(|field| field.split_once('='))
            .find(|(found, _)| *found == key).unwrap().1.parse::<f64>().unwrap()
    };
    Sample {
        confirm_ms: finished.duration_since(confirm).as_secs_f64() * 1000.0,
        scan_inclusive_ms: Some(finished.duration_since(started).as_secs_f64() * 1000.0),
        cpu_ms: cpu_ms(&output),
        scan_ms: Some(profile_ms("initial_scan_settled_ms")),
        plan_render_ms: Some(plan_render_ms),
        worker_ms: Some(profile_ms("delete_worker_ms")),
        apply_ms: Some(profile_ms("delete_apply_ms")),
    }
}

fn rm_sample(clock: &Path, selected: &Path) -> Sample {
    let start = Instant::now();
    let reply = std::process::Command::new(clock)
        .args(["-p", "/bin/rm", "-rf"])
        .arg(selected)
        .env("LC_ALL", "C")
        .output().unwrap();
    let confirm_ms = start.elapsed().as_secs_f64() * 1000.0;
    assert!(reply.status.success(), "native rm failed: {:?}", reply.status);
    Sample {
        confirm_ms,
        scan_inclusive_ms: Some(confirm_ms),
        cpu_ms: cpu_ms(&String::from_utf8_lossy(&reply.stderr)),
        scan_ms: None,
        plan_render_ms: None,
        worker_ms: None,
        apply_ms: None,
    }
}

fn run(clock: &Path, binary: Option<&Path>, directories: usize, files: usize) -> Sample {
    let fixture = TempDir::new().unwrap();
    let browser = fixture.0.join("browser");
    let selected = browser.join("selected");
    let sentinel = fixture.0.join("outside-browser");
    fs::create_dir_all(&selected).unwrap();
    fs::write(&sentinel, b"keep").unwrap();
    for d in 0..directories {
        let parent = selected.join(format!("d{d:04}"));
        fs::create_dir(&parent).unwrap();
        for f in 0..files {
            fs::write(parent.join(format!("f{f:05}")), b"0123456789abcdef").unwrap();
        }
    }
    let expected = directories * (files + 1) + 1;
    let sample = if let Some(ish) = binary {
        fdu_sample(clock, ish, &fixture.0, expected)
    } else {
        rm_sample(clock, &selected)
    };
    assert!(!selected.try_exists().unwrap());
    assert!(browser.is_dir() && fs::read_dir(&browser).unwrap().next().is_none());
    assert_eq!(fs::read(sentinel).unwrap(), b"keep");
    sample
}

#[test]
#[ignore = "opt-in native filesystem benchmark; see docs/fdu-apfs-handoff.md"]
fn fdu_matched_pty_vs_native_rm() {
    let baseline = PathBuf::from(std::env::var_os("ISH_FDU_BASELINE").expect("absolute stock ish path"));
    let candidate = PathBuf::from(std::env::var_os("ISH_FDU_CANDIDATE")
        .unwrap_or_else(|| OsString::from(env!("CARGO_BIN_EXE_ish"))));
    let clock = PathBuf::from(std::env::var_os("ISH_FDU_TIME")
        .unwrap_or_else(|| OsString::from("/usr/bin/time")));
    for path in [&baseline, &candidate, &clock] {
        assert!(path.is_absolute() && path.is_file(), "expected an absolute executable path");
    }
    let rounds: usize = std::env::var("ISH_FDU_ROUNDS").ok()
        .map_or(6, |value| value.parse().expect("numeric ISH_FDU_ROUNDS"));
    assert!((1..=18).contains(&rounds));
    let shapes = if std::env::var_os("ISH_FDU_SMOKE").is_some() {
        [("flat", 1, 8), ("wide", 2, 4)]
    } else {
        [("flat", 1, 4096), ("wide", 64, 64)]
    };
    let mut failed = 0;
    println!("shape,round,arm,confirm_or_rm_process_ms,scan_inclusive_ms,full_cpu_ms,scan_ms,plan_render_ms,worker_ms,apply_ms,failed");
    let format = |value: Option<f64>| value.map_or_else(String::new, |n| format!("{n:.3}"));
    for (shape, directories, files) in shapes {
        for round in 0..rounds {
            for arm in ORDERS[round % ORDERS.len()] {
                let binary = match arm {
                    "base" => Some(baseline.as_path()),
                    "candidate" => Some(candidate.as_path()),
                    "rm" => None,
                    _ => unreachable!(),
                };
                match std::panic::catch_unwind(|| run(&clock, binary, directories, files)) {
                    Ok(s) => println!(
                        "{shape},{},{arm},{:.3},{},{:.3},{},{},{},{},false",
                        round + 1, s.confirm_ms, format(s.scan_inclusive_ms), s.cpu_ms,
                        format(s.scan_ms), format(s.plan_render_ms), format(s.worker_ms), format(s.apply_ms),
                    ),
                    Err(_) => {
                        failed += 1;
                        println!("{shape},{},{arm},,,,,,,,true", round + 1);
                    }
                }
            }
        }
    }
    assert_eq!(failed, 0, "a failed arm prevents qualification");
}
