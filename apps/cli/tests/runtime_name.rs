//! The OSS runtime presents itself as CKD: the only executable is `ckd`, and
//! its version line and build identity name it.

use std::process::{Command, Output};

const CKD: &str = env!("CARGO_BIN_EXE_ckd");

fn stdout(output: Output) -> String {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).expect("stdout is UTF-8")
}

fn run(args: &[&str]) -> Output {
    Command::new(CKD)
        .args(args)
        .output()
        .expect("the CLI binary runs")
}

#[test]
fn the_executable_presents_the_ckd_name() {
    assert_eq!(
        stdout(run(&["--version"])).trim(),
        format!("ckd {}", env!("CARGO_PKG_VERSION"))
    );
    let human = stdout(run(&["version"]));
    assert!(
        human.lines().next().unwrap_or_default().starts_with("ckd "),
        "{human}"
    );
}

#[test]
fn the_version_json_is_parseable() {
    let json: serde_json::Value =
        serde_json::from_str(&stdout(run(&["version", "--json"]))).expect("version JSON");
    assert!(json.is_object(), "{json}");
}
