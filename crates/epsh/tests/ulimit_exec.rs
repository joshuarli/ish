use std::process::Command;

fn epsh() -> Command {
    Command::new(env!("CARGO_BIN_EXE_epsh"))
}

#[test]
fn descriptor_limits_set_by_the_wrapper_survive_exec_into_the_command() {
    let output = epsh()
        .args(["-c", "ulimit -Sn 27 && ulimit -Hn 27 && exec \"$@\"", "limited", env!("CARGO_BIN_EXE_epsh"), "-c", "ulimit -Sn; ulimit -Hn"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0), "{}", String::from_utf8_lossy(&output.stderr));
    assert_eq!(output.stdout, b"27\n27\n");
}

#[test]
fn raising_the_hard_limit_or_a_bad_number_is_refused_without_running_the_command() {
    let output = epsh()
        .args(["-c", "ulimit -Hn 27 && ulimit -Hn 4096 && echo ran"])
        .output()
        .unwrap();
    assert_ne!(output.status.code(), Some(0));
    assert!(output.stdout.is_empty());
    let output = epsh().args(["-c", "ulimit -n many && echo ran"]).output().unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).contains("bad number"));
}
