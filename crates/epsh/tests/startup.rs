use std::path::Path;
use std::process::{Command, Output, Stdio};

fn epsh(cwd: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_epsh"));
    command.args(args).current_dir(cwd).env_remove("PWD").stdin(Stdio::null());
    command
}

fn stdout(output: &Output) -> &str {
    assert_eq!(output.status.code(), Some(0), "{}", String::from_utf8_lossy(&output.stderr));
    std::str::from_utf8(&output.stdout).unwrap()
}

#[test]
fn pwd_is_set_and_exported_when_the_parent_gives_none() {
    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().canonicalize().unwrap();
    let output = epsh(&real, &["-u", "-c", "printf '%s\n' \"$PWD\"; env"]).output().unwrap();
    let lines: Vec<_> = stdout(&output).lines().collect();
    assert_eq!(lines[0], real.to_str().unwrap());
    assert!(lines[1..].contains(&format!("PWD={}", real.display()).as_str()), "{lines:?}");
}

#[test]
fn an_inherited_pwd_is_kept_only_when_it_names_the_current_directory_plainly() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let real = root.join("real");
    let link = root.join("link");
    std::fs::create_dir(&real).unwrap();
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let physical = real.to_str().unwrap().to_owned();
    let logical = link.to_str().unwrap().to_owned();
    let cases = [
        (logical.clone(), &logical),
        (root.to_str().unwrap().to_owned(), &physical),
        (format!("{physical}/."), &physical),
        (format!("{physical}/../real"), &physical),
        ("real".to_owned(), &physical),
        (String::new(), &physical),
        (format!("{physical}/missing"), &physical),
    ];
    for (inherited, expected) in cases {
        let output = epsh(&real, &["-c", "printf '%s' \"$PWD\""]).env("PWD", &inherited).output().unwrap();
        assert_eq!(stdout(&output), expected, "inherited {inherited:?}");
    }
}

#[test]
fn login_requests_run_the_command_with_its_arguments() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(".profile"), "printf profile\n").unwrap();
    for args in [&["-l", "-c"][..], &["-lc"], &["-cl"]] {
        let mut argv = args.to_vec();
        argv.extend(["printf '%s:%s' \"$0\" \"$1\"", "zero", "one"]);
        let output = epsh(dir.path(), &argv).env("HOME", dir.path()).output().unwrap();
        assert_eq!(stdout(&output), "zero:one", "{args:?}");
    }
}

#[test]
fn combined_options_apply_before_the_command() {
    let dir = tempfile::tempdir().unwrap();
    let output = epsh(dir.path(), &["-lec", "false; printf late"]).output().unwrap();
    assert_eq!(output.status.code(), Some(1), "{}", String::from_utf8_lossy(&output.stderr));
    assert!(output.stdout.is_empty());
    let output = epsh(dir.path(), &["-lc"]).output().unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("-c requires an argument"));
    let output = epsh(dir.path(), &["-lz", "true"]).output().unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("unknown option: -z"));
}
