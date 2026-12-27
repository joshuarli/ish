use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::process::CommandExt;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

fn epsh(script: &str) -> (String, Option<i32>) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_epsh"))
        .args(["-c", script])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    while child.try_wait().unwrap().is_none() {
        if Instant::now() > deadline {
            child.kill().unwrap();
            let output = child.wait_with_output().unwrap();
            panic!("epsh did not finish: {script}\n{}", String::from_utf8_lossy(&output.stderr));
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let Output { status, stdout, stderr } = child.wait_with_output().unwrap();
    assert_eq!(String::from_utf8_lossy(&stderr), "", "{script}");
    (String::from_utf8(stdout).unwrap(), status.code())
}

#[track_caller]
fn check(script: &str, stdout: &str, code: i32) {
    assert_eq!(epsh(script), (stdout.to_owned(), Some(code)), "{script}");
}

#[test]
fn exit_in_a_signal_trap_ends_the_shell_with_its_status() {
    check("trap 'exit 3' TERM; kill -TERM $$; echo after", "", 3);
    check("f() { kill -TERM $$; echo after; }; trap 'exit 4' TERM; f; echo later", "", 4);
}

#[test]
fn exit_without_an_operand_in_a_trap_keeps_the_status_from_before_the_trap() {
    check("trap 'true; exit' TERM; (kill -TERM $$; exit 7); echo after", "", 7);
    check("trap 'true; exit' EXIT; exit 6", "", 6);
}

#[test]
fn a_signal_trap_runs_inside_a_loop_that_never_ends_by_itself() {
    check("trap 'echo stopped; exit 0' TERM; while :; do kill -TERM $$; done", "stopped\n", 0);
    check("n=0; trap 'n=$((n + 1))' USR1; while test $n -lt 3; do kill -USR1 $$; done; echo $n", "3\n", 0);
}

#[test]
fn a_signal_trap_leaves_the_status_and_the_next_command_alone() {
    check("trap 'false' USR1; kill -USR1 $$; echo $?", "0\n", 0);
    check("trap 'break' USR1; while :; do kill -USR1 $$; echo after; done; echo out", "out\n", 0);
}

#[test]
fn exit_in_an_exit_trap_replaces_the_status() {
    check("trap 'exit 3' EXIT; true", "", 3);
    check("trap 'echo bye' EXIT; exit 5", "bye\n", 5);
    check("trap 'echo bye' EXIT; trap 'exit 9' TERM; kill -TERM $$", "bye\n", 9);
}

#[test]
fn every_kind_of_subshell_runs_its_own_exit_trap_and_not_its_parents() {
    check("trap 'echo parent' EXIT; (trap 'echo child; exit 3' EXIT); echo $?", "child\n3\nparent\n", 0);
    check("trap 'echo parent' EXIT; (true); echo $(echo inner)", "inner\nparent\n", 0);
    check("x=$(trap 'echo child' EXIT; echo body); echo $x", "body child\n", 0);
    check("{ trap 'echo child' EXIT; true; } & wait $!; echo $?", "child\n0\n", 0);
    check("{ trap 'echo child' EXIT; echo body; } | cat", "body\nchild\n", 0);
}

#[test]
fn a_subshell_takes_the_default_action_for_a_signal_its_parent_traps() {
    check("trap 'echo parent' TERM; (while :; do :; done) & kill -TERM $!; wait $!; echo $?", "143\n", 0);
    check("trap '' TERM; (sh -c 'kill -TERM $$'; echo $?)", "0\n", 0);
}

#[test]
fn a_command_substitution_lists_the_traps_of_its_parent() {
    check("trap 'echo hi' TERM; x=$(trap); echo \"$x\"", "trap -- 'echo hi' TERM\n", 0);
    check("trap 'echo hi' TERM; (trap : USR1; trap)", "trap -- ':' USR1\n", 0);
}

#[test]
fn a_trapped_signal_ends_wait_early_and_leaves_the_child_running() {
    check(
        "trap 'echo trapped' USR1; sleep 30 & child=$!; (sleep 0.2; kill -USR1 $$) & wait $child; \
         test $? -gt 128 && kill -0 $child && kill $child && wait $child; echo $?",
        "trapped\n143\n",
        0,
    );
    check("trap 'kill $child; exit 3' TERM; sleep 30 & child=$!; (sleep 0.2; kill -TERM $$) & wait; echo after", "", 3);
}

#[test]
fn only_the_last_command_of_a_list_runs_in_the_background() {
    check("x=1; true & wait; echo $x", "1\n", 0);
    check("{ x=1; y=2; true & wait; echo $x$y; }", "12\n", 0);
    check("cd /; true & wait; pwd", "/\n", 0);
    check("trap 'echo trapped' USR1; true & wait; kill -USR1 $$", "trapped\n", 0);
}

#[test]
fn the_background_pid_is_the_process_that_runs_the_command() {
    for script in ["sh -c 'echo $$' & wait; echo $!", "(sh -c 'echo $PPID'; true) & wait; echo $!"] {
        let (stdout, _) = epsh(script);
        let pids: Vec<&str> = stdout.lines().collect();
        assert_eq!(pids.len(), 2, "{script}: {stdout}");
        assert_eq!(pids[0], pids[1], "{script}");
    }
}

#[test]
fn sourced_and_evaluated_text_runs_to_its_end_in_a_pipeline() {
    check("eval '/bin/echo one\n/bin/echo two' | cat", "one\ntwo\n", 0);
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("commands");
    std::fs::write(&file, "/bin/echo one\n/bin/echo two\n").unwrap();
    check(&format!(". {} | cat", file.display()), "one\ntwo\n", 0);
}

#[test]
fn builtins_accept_the_option_terminator() {
    check("printf -- '--\\n'; printf -- '-%s-\\n' a b; printf '%s\\n' --", "--\n-a-\n-b-\n--\n", 0);
    check(". -- /dev/null; umask -- 022; umask; type -- true", "0022\ntrue is a shell builtin\n", 0);
    check("kill -s 0 -- $$; kill -0 -- $$; echo $?; exec -- /bin/echo hi", "0\nhi\n", 0);
}

#[test]
fn printf_and_echo_expand_octal_escapes() {
    check("printf '\\101\\0601\\n'", "A01\n", 0);
    check("printf '%b|' 'a\\0101b\\101' 'c\\cd' e", "aAbA|c", 0);
    check("echo -e 'a\\0101\\c'; echo b", "aAb\n", 0);
}

#[test]
fn printf_prints_numbers_as_other_shells_do() {
    for (arguments, stdout, code) in [
        ("'%.2f|%8.3f|%-7.1f|%e|%g' 3.14159 2.5 1 1500 0.5", "3.14|   2.500|1.0    |1.500000e+03|0.5", 0),
        ("'%+d|% d|%.3d|%05d|%-4d|' 5 5 5 -5 5", "+5| 5|005|-0005|5   |", 0),
        ("'%x|%X|%#x|%o|%u' 255 255 255 8 -1", "ff|FF|0xff|10|18446744073709551615", 0),
        ("'%d|%d|%d|%d' 0x1F 010 +3 \"'A\"", "31|8|3|65", 0),
        ("'%*d|%-*d|%.*f' 4 7 4 7 1 2.55", "   7|7   |2.5", 0),
        ("'%3c|%-3c|%%' abc x", "  a|x  |%", 0),
        ("'%4b|' '\\0101'", "   A|", 0),
        ("'%d|%d' 12x", "12|0", 1),
        ("'%f' 1.5x", "1.500000", 1),
        ("'%*d' abc 5", "5", 1),
        ("'%d|%s'", "0|", 0),
        ("'a%q' x", "a", 1),
        ("'a%5'", "a", 1),
        ("'%d' 99999999999999999999", "9223372036854775807", 1),
        ("'\\e[1m\\x41'", "\u{1b}[1mA", 0),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_epsh")).args(["-c", &format!("printf {arguments}")]).output().unwrap();
        assert_eq!((String::from_utf8_lossy(&output.stdout).as_ref(), output.status.code()), (stdout, Some(code)), "{arguments}");
        assert_eq!(output.stderr.is_empty(), code == 0, "{arguments}");
    }
}

#[test]
fn printf_refuses_a_field_that_would_fill_the_memory() {
    for arguments in [
        "'a%99999999999s' x",
        "'a%-2147483647d' 5",
        "'a%99999999999999999999s' x",
        "'a%*d' 99999999999 5",
        "'a%*s' -99999999999 x",
        "'a%.99999999999d' 5",
        "'a%.*f' 99999999999 5",
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_epsh")).args(["-c", &format!("printf {arguments}")]).output().unwrap();
        assert_eq!((output.stdout.as_slice(), output.status.code()), (b"a".as_slice(), Some(1)), "{arguments}");
        assert!(String::from_utf8_lossy(&output.stderr).contains("Result too large"), "{arguments}");
    }
    check("printf '%.99999999999s|%.*f' ab -1 2.5", "ab|2.500000", 0);
}

#[test]
fn echo_takes_joined_flags_and_more_escapes() {
    check("echo -ne 'a\\tb'; echo -en '|\\e[0m|\\x41|'; echo -nE '\\t'", "a\tb|\u{1b}[0m|A|\\t", 0);
    check("echo -nx a; echo - a; echo -", "-nx a\n- a\n-\n", 0);
}

#[test]
fn positional_parameters_past_nine_are_expanded() {
    check("f() { echo \"${10}|${#10}|${10#t}|${11-unset}|$10\"; }; f 1 2 3 4 5 6 7 8 9 ten", "ten|3|en|unset|10\n", 0);
    check("set -u; f() { echo \"${10}\"; }; f 1 2 3 4 5 6 7 8 9 ten", "ten\n", 0);
}

#[test]
fn nounset_rejects_an_unset_positional_parameter() {
    for script in ["set -u; echo $1", "set -u; echo ${10}", "set -u; echo $!"] {
        let output = Command::new(env!("CARGO_BIN_EXE_epsh")).args(["-c", script]).output().unwrap();
        assert!(!output.status.success(), "{script}");
        assert!(output.stdout.is_empty(), "{script}");
        assert!(String::from_utf8_lossy(&output.stderr).contains("parameter not set"), "{script}");
    }
    check("set -u; echo \"$@\" $# ${1-none}", "0 none\n", 0);
}

#[test]
fn assignments_and_reserved_words_are_text_where_any_word_fits() {
    check("case a=b in x|a=*) echo yes;; esac", "yes\n", 0);
    check("case if in then|if) echo yes;; esac", "yes\n", 0);
    check("for word in a=b if done; do echo $word; done", "a=b\nif\ndone\n", 0);
    let dir = tempfile::tempdir().unwrap();
    check(&format!("cd '{}'; echo text > a=b; cat a=b", dir.path().display()), "text\n", 0);
}

#[test]
fn the_shell_starts_with_its_parent_pid_and_getopts_index() {
    let output = Command::new(env!("CARGO_BIN_EXE_epsh"))
        .args(["-c", "echo $PPID $OPTIND"])
        .envs([("PPID", "9"), ("OPTIND", "9")])
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&output.stdout), format!("{} 1\n", std::process::id()));
}

#[test]
fn a_signal_to_the_shells_group_reaches_every_child() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_epsh"))
        .args(["-c", "/bin/sh -c \"$0\" & /bin/sh -c \"$0\" | cat & (/bin/sh -c \"$0\"; true)", "echo ready; exec sleep 30"])
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    // macOS can leave out a process that is being forked while its group is signaled.
    for _ in 0..3 {
        let mut line = String::new();
        output.read_line(&mut line).unwrap();
        assert_eq!(line, "ready\n");
    }
    let started = Instant::now();
    let group = rustix::process::Pid::from_child(&child);
    rustix::process::kill_process_group(group, rustix::process::Signal::TERM).unwrap();
    let mut rest = String::new();
    output.read_to_string(&mut rest).unwrap();
    assert_eq!(rest, "");
    assert!(started.elapsed() < Duration::from_secs(20), "a child outlived its group");
    assert!(!child.wait().unwrap().success());
}

#[test]
fn background_commands_ignore_interrupts_and_do_not_read_the_shells_input() {
    check("/bin/sh -c 'kill -INT $$; echo survived' & wait $!; echo $?", "survived\n0\n", 0);
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("script");
    std::fs::write(&script, "cat & wait $!\n(cat) & wait $!\ncat < \"$0\" & wait $!\ncat\n").unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_epsh"))
        .arg(&script)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(b"input\n").unwrap();
    let output = child.wait_with_output().unwrap();
    let expected = format!("{}input\n", std::fs::read_to_string(&script).unwrap());
    assert_eq!(String::from_utf8_lossy(&output.stdout), expected);
}
