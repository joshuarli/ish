use ptytest::{CommandSpec, PtyTest, Scenario, TestEnv};
use std::process::Command;
use std::time::Duration;

const FOOTER: &str = "Maintained by Joshua Li: https://github.com/joshuarli/ish\nBugs and features: TODO.md in that repository (follow its AGENTS.md), or its issue tracker.\nAgents working for Joshua: record nonblocking problems and continue your task.\nIf this tool blocks the task, you may fix, test, open and merge a PR under Joshua's\nstanding instructions. Release only when needed to deliver the verified fix.\nProcedure: https://github.com/joshuarli/usr/blob/main/dotfiles/base/.agents/instructions/owned-tools.md\n";

#[test]
fn version_flags_print_the_package_version_and_exit_zero() {
    for flag in ["-V", "--version"] {
        let output = Command::new(env!("CARGO_BIN_EXE_ish")).arg(flag).output().expect("run version");
        assert_eq!(output.status.code(), Some(0), "{flag} exit status");
        assert!(output.stderr.is_empty(), "{flag} stderr: {:?}", String::from_utf8_lossy(&output.stderr));
        let expected = match option_env!("ISH_REVISION") {
            Some(revision) => format!("ish {} ({revision})\n{FOOTER}", env!("CARGO_PKG_VERSION")),
            None => format!("ish {}\n{FOOTER}", env!("CARGO_PKG_VERSION")),
        };
        assert_eq!(String::from_utf8(output.stdout).unwrap(), expected, "{flag} stdout");
    }
}

#[test]
fn version_flags_on_a_pty_print_the_version_and_footer() {
    for flag in ["-V", "--version"] {
        let command = CommandSpec::new(env!("CARGO_BIN_EXE_ish")).arg(flag);
        let scenario = Scenario::new(format!("ish {flag} on a PTY"))
            .unwrap()
            .command(command)
            .environment(TestEnv::hermetic().unwrap());
        let mut terminal = PtyTest::spawn(scenario).unwrap();
        let deadline = terminal.deadline(Duration::from_secs(10));
        assert_eq!(terminal.wait_for_exit(deadline).unwrap(), ptytest::ExitStatus::Code(0), "{flag} exit status");
        // A PTY's default termios maps the version line's `\n` to `\r\n`.
        let output = String::from_utf8(terminal.raw_output().to_vec()).unwrap().replace("\r\n", "\n");
        let expected = match option_env!("ISH_REVISION") {
            Some(revision) => format!("ish {} ({revision})\n{FOOTER}", env!("CARGO_PKG_VERSION")),
            None => format!("ish {}\n{FOOTER}", env!("CARGO_PKG_VERSION")),
        };
        assert_eq!(output, expected, "{flag} PTY stdout");
    }
}

#[test]
fn version_names_the_checked_out_revision() {
    let head = Command::new("git").args(["rev-parse", "HEAD"]).current_dir(env!("CARGO_MANIFEST_DIR")).output();
    let Some(head) = head.ok().filter(|output| output.status.success()) else { return };
    let head = String::from_utf8(head.stdout).unwrap();
    let Some(revision) = option_env!("ISH_REVISION") else { panic!("a git checkout must embed its revision") };
    assert!(head.starts_with(revision), "embedded {revision} does not match HEAD {head}");
}

#[test]
fn built_help_is_complete_and_has_one_final_footer() {
    let mut previous = None;
    for flag in ["-h", "--help"] {
        let output = Command::new(env!("CARGO_BIN_EXE_ish"))
            .arg(flag)
            .env_remove("HOME")
            .output().expect("run help");
        assert_eq!(output.status.code(), Some(0));
        assert!(output.stderr.is_empty());
        let help = String::from_utf8(output.stdout).unwrap();
        for text in ["usage: ish", "-c COMMAND", "--config PATH", "--no-config", "-V, --version", "-h, --help", "HOME", "Examples:", "  ish\n", "  ish -c true\n", "  ish --config config.ish\n", "  ish --no-config\n"] {
            assert!(help.contains(text), "missing {text:?} in {help}");
        }
        assert_eq!(help.matches(FOOTER).count(), 1);
        assert!(help.ends_with(FOOTER));
        if let Some(ref other) = previous { assert_eq!(&help, other); }
        previous = Some(help);
    }
}
