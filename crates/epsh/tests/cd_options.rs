use std::process::Command;

fn epsh(script: &str) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_epsh")).args(["-c", script]).output().unwrap()
}

#[test]
fn cd_accepts_the_option_terminator_and_the_logical_and_physical_flags() {
    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().canonicalize().unwrap();
    let script = format!("cd -- '{0}' && pwd; cd -L '{0}' && pwd; cd -P -- '{0}' && pwd", real.display());
    let output = epsh(&script);
    assert_eq!(output.status.code(), Some(0), "{}", String::from_utf8_lossy(&output.stderr));
    let expected = format!("{0}\n{0}\n{0}\n", real.display());
    assert_eq!(String::from_utf8_lossy(&output.stdout), expected);
}

#[test]
fn cd_with_the_terminator_still_changes_to_a_directory_whose_name_starts_with_a_dash() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("-odd")).unwrap();
    let output = epsh(&format!("cd '{}' && cd -- -odd && pwd", dir.path().display()));
    assert_eq!(output.status.code(), Some(0), "{}", String::from_utf8_lossy(&output.stderr));
    assert!(String::from_utf8_lossy(&output.stdout).trim_end().ends_with("/-odd"));
}

#[test]
fn cd_to_a_missing_directory_after_the_terminator_fails_naming_it() {
    let output = epsh("cd -- /no/such/directory-for-cd");
    assert_ne!(output.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&output.stderr).contains("/no/such/directory-for-cd"));
}
