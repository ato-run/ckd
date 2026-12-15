//! The OSS runtime presents itself as CKD and keeps the `ato` executable as a
//! compatible alias. Both executables must be the same product: same build
//! identity, same behavior, and a name that follows how it was invoked.

use std::process::{Command, Output};

const ATO: &str = env!("CARGO_BIN_EXE_ato");
const CKD: &str = env!("CARGO_BIN_EXE_ckd");

fn run(binary: &str, args: &[&str]) -> Output {
    Command::new(binary)
        .args(args)
        .output()
        .expect("the CLI binary runs")
}

fn stdout(output: Output) -> String {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).expect("stdout is UTF-8")
}

#[test]
fn each_executable_reports_its_own_invocation_name() {
    let ckd = stdout(run(CKD, &["--version"]));
    assert_eq!(
        ckd.trim(),
        format!("ckd {}", env!("CARGO_PKG_VERSION")),
        "the CKD executable must present the CKD name"
    );

    let ato = stdout(run(ATO, &["--version"]));
    assert_eq!(
        ato.trim(),
        format!("ato {}", env!("CARGO_PKG_VERSION")),
        "the compatible ato executable keeps its historical version line"
    );
}

#[test]
fn both_executables_share_one_build_identity() {
    let ato_json: serde_json::Value =
        serde_json::from_str(&stdout(run(ATO, &["version", "--json"]))).expect("ato JSON");
    let ckd_json: serde_json::Value =
        serde_json::from_str(&stdout(run(CKD, &["version", "--json"]))).expect("ckd JSON");
    assert_eq!(
        ato_json, ckd_json,
        "the alias must report exactly the same build identity"
    );

    // The human-readable form names the invoked executable but reports the
    // same version and commit.
    let ato_human = stdout(run(ATO, &["version"]));
    let ckd_human = stdout(run(CKD, &["version"]));
    let version = env!("CARGO_PKG_VERSION");
    assert_eq!(
        ato_human.lines().next().unwrap_or_default(),
        format!("ato {version}")
    );
    assert_eq!(
        ckd_human.lines().next().unwrap_or_default(),
        format!("ckd {version}")
    );
    assert_eq!(
        ato_human.lines().skip(1).collect::<Vec<_>>(),
        ckd_human.lines().skip(1).collect::<Vec<_>>(),
        "commit, dirtiness, and profile must agree"
    );
}

#[test]
fn help_describes_ckd_and_keeps_the_ato_alias_discoverable() {
    let help = stdout(run(CKD, &["--help"]));
    assert!(help.contains("CKD"), "CKD branding missing: {help}");
    assert!(
        help.contains("Usage: ckd"),
        "usage must name the invoked executable: {help}"
    );
    assert!(
        help.contains("ckd --help-all"),
        "the help-all hint must follow the invocation: {help}"
    );
    assert!(
        help.contains("ato"),
        "the compatibility alias must stay discoverable: {help}"
    );
    assert!(help.contains("ckd run ./application.capsule"), "{help}");

    for (binary, name) in [(CKD, "ckd"), (ATO, "ato")] {
        let run_help = stdout(run(binary, &["run", "--help"]));
        assert!(
            run_help.contains(&format!("{name} run ./application.capsule")),
            "{run_help}"
        );
        let status = run(binary, &["status"]);
        assert!(String::from_utf8_lossy(&status.stderr).contains(&format!("{name} app list")));
    }

    let ato_help = stdout(run(ATO, &["--help"]));
    assert!(
        ato_help.contains("Usage: ato"),
        "the ato executable keeps its historical usage: {ato_help}"
    );
    assert!(
        ato_help.contains("ato --help-all"),
        "the ato help-all hint stays ato: {ato_help}"
    );
    assert!(
        ato_help.contains("ato run ./application.capsule"),
        "{ato_help}"
    );
}

#[test]
fn usage_errors_exit_the_same_way_for_both_names() {
    for binary in [ATO, CKD] {
        let output = run(binary, &["definitely-not-a-command"]);
        assert_eq!(
            output.status.code(),
            Some(2),
            "a malformed invocation is a usage error"
        );
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(
            error.contains("unrecognized subcommand 'definitely-not-a-command'"),
            "{error}"
        );
    }
}
