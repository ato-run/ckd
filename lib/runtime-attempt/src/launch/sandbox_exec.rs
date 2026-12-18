//! The in-sandbox Landlock shim.
//!
//! Not a user-facing subcommand. `bwrap` execs the Runner's own binary as
//!
//! ```text
//! /.ato/runner sandbox-exec --policy /.ato/sandbox-policy.json -- <workload argv...>
//! ```
//!
//! after it has finished setting up the namespaces. The shim applies Landlock
//! to ITSELF and then `exec`s the workload, so the restriction lands on the
//! workload rather than on the bwrap wrapper.
//!
//! ## Why the shim exists at all
//!
//! Landlock must be applied by the process that will `exec` the workload,
//! because `restrict_self` survives `exec`. Applying it to bwrap instead
//! breaks bwrap's own setup: bwrap writes `/proc/self/uid_map` to map the
//! unprivileged user namespace, and a policy that correctly withholds write
//! access to `/proc` denies that write — bwrap then fails before the workload
//! ever runs. Running Landlock after bwrap's setup avoids the ordering hazard.
//!
//! Taken from nacelle's `sandbox-exec`, which solved this first.

use std::path::Path;

use anyhow::{Context, Result, anyhow};
use ato_sandbox::{SandboxPolicy, apply_sandbox, is_sandbox_supported};

/// Apply the serialized policy, then `exec` the workload.
///
/// Only returns on error; on success the process image is replaced.
pub fn run(policy_path: &Path, argv: &[String]) -> Result<()> {
    run_with(policy_path, argv, &[], None)
}

/// The host-boundary shim: become the workload user, then restrict and exec.
///
/// There is no bwrap in front of this call, so nothing has changed user and
/// nothing isolates the workload but what happens here. Every step is
/// therefore required: a failure to change user, to set `no_new_privs`, or to
/// apply Landlock fully is a refusal, never a degraded launch. (The namespace
/// shim tolerates a missing Landlock because bwrap already contains the
/// workload; here it is the containment.)
pub fn run_host_boundary(
    policy_path: &Path,
    argv: &[String],
    uid: u32,
    gid: u32,
    workload_cwd: &Path,
) -> Result<()> {
    let (program, arguments) = argv
        .split_first()
        .ok_or_else(|| anyhow!("sandbox-exec: no workload to execute"))?;
    // Read the policy while still able to: it lives in the Runner's files.
    let policy = read_policy(policy_path)?;
    ato_sandbox::drop_to_user(uid, gid)
        .context("sandbox-exec: could not become the workload user")?;
    ato_sandbox::set_no_new_privs()
        .context("sandbox-exec: PR_SET_NO_NEW_PRIVS is required in host-boundary mode")?;
    let applied = apply_sandbox(&policy)
        .context("sandbox-exec: Landlock is required in host-boundary mode")?;
    if !applied.fully_enforced {
        return Err(anyhow!(
            "sandbox-exec: Landlock is not fully enforced: {}",
            applied.message
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        let error = std::process::Command::new(program)
            .args(arguments)
            .current_dir(workload_cwd)
            .exec();
        Err(anyhow!("sandbox-exec: failed to exec {program}: {error}"))
    }
    #[cfg(not(unix))]
    {
        let _ = (program, arguments, workload_cwd);
        Err(anyhow!("sandbox-exec is only available on Unix"))
    }
}

/// What the platform Landlock primitive reported.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LandlockOutcome {
    FullyEnforced,
    NotFullyEnforced,
    ApplyFailed,
    Unsupported,
}

/// Today's namespace-only notices, kept byte-for-byte when the opt-in is off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LegacyNotice {
    NotApplied,
    Unsupported,
}

/// The opt-in notice, worded by why Landlock was unavailable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DisposableNotice {
    NotFullyEnforced,
    NotApplied,
    Unsupported,
}

/// The pure shim decision: what to do given the Landlock result and policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ShimDecision {
    Continue,
    LegacyNamespaceOnly(LegacyNotice),
    DisposableNamespaceOnly(DisposableNotice),
    RefuseNetworkNotFullyEnforced,
    RefuseApplyWithContext,
}

/// Decide whether to continue, report or refuse.
///
/// `landlock_optional` is the operator's disposable-container opt-in carried
/// in the policy file. When it is false this must reproduce the existing
/// fail-closed decisions exactly; when true, any unavailable Landlock prints
/// one namespace-only-under-a-disposable-container-boundary line and continues.
fn decide_landlock(
    outcome: LandlockOutcome,
    allow_network: bool,
    landlock_optional: bool,
) -> ShimDecision {
    use DisposableNotice::{
        NotApplied as DisposableNotApplied, NotFullyEnforced as DisposablePartial,
    };
    use LegacyNotice::{NotApplied, Unsupported as LegacyUnsupported};
    match outcome {
        LandlockOutcome::FullyEnforced => ShimDecision::Continue,
        LandlockOutcome::NotFullyEnforced if landlock_optional => {
            ShimDecision::DisposableNamespaceOnly(DisposablePartial)
        }
        LandlockOutcome::NotFullyEnforced if !allow_network => {
            ShimDecision::RefuseNetworkNotFullyEnforced
        }
        // A network-allowed policy already tolerates a missing ruleset.
        LandlockOutcome::NotFullyEnforced => ShimDecision::Continue,
        LandlockOutcome::ApplyFailed if landlock_optional => {
            ShimDecision::DisposableNamespaceOnly(DisposableNotApplied)
        }
        LandlockOutcome::ApplyFailed if !allow_network => ShimDecision::RefuseApplyWithContext,
        LandlockOutcome::ApplyFailed => ShimDecision::LegacyNamespaceOnly(NotApplied),
        LandlockOutcome::Unsupported if landlock_optional => {
            ShimDecision::DisposableNamespaceOnly(DisposableNotice::Unsupported)
        }
        LandlockOutcome::Unsupported => ShimDecision::LegacyNamespaceOnly(LegacyUnsupported),
    }
}

const DISPOSABLE_BOUNDARY_NOTICE: &str = "namespace-only under a disposable container boundary";

fn disposable_notice(kind: DisposableNotice, detail: Option<&str>) -> String {
    let reason = match kind {
        DisposableNotice::NotFullyEnforced => "Landlock not fully enforced",
        DisposableNotice::NotApplied => "Landlock not applied",
        DisposableNotice::Unsupported => "Landlock unsupported on this kernel",
    };
    match detail.map(single_line).filter(|detail| !detail.is_empty()) {
        Some(detail) => format!("[sandbox-exec] {reason} ({detail}); {DISPOSABLE_BOUNDARY_NOTICE}"),
        None => format!("[sandbox-exec] {reason}; {DISPOSABLE_BOUNDARY_NOTICE}"),
    }
}

fn single_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// [`run`], with environment and a working directory for the WORKLOAD only.
///
/// Both are applied by the `exec` itself, after the policy is in force: this
/// process never has `workload_env` in its own environment and never runs
/// from `workload_cwd`, so a variable such as `LD_PRELOAD` or `PATH` reaches
/// what the workload runs and never the shim that restricts it.
pub fn run_with(
    policy_path: &Path,
    argv: &[String],
    workload_env: &[(String, String)],
    workload_cwd: Option<&Path>,
) -> Result<()> {
    let (program, arguments) = argv
        .split_first()
        .ok_or_else(|| anyhow!("sandbox-exec: no workload to execute"))?;

    // Landlock needs either CAP_SYS_ADMIN or PR_SET_NO_NEW_PRIVS, and the flag
    // is inherited across the coming exec. The primitive itself lives in
    // `ato-sandbox`, because this crate denies `unsafe_code`.
    if let Err(error) = ato_sandbox::set_no_new_privs() {
        eprintln!("[sandbox-exec] PR_SET_NO_NEW_PRIVS failed: {error}");
    }

    if is_sandbox_supported() {
        let policy = read_policy(policy_path)?;
        // Landlock is defence in depth on top of the bubblewrap namespace and
        // bind mounts, which are already in force and are what actually
        // contains the workload. A kernel that cannot apply it is not a reason
        // to fail the Run — but it IS recorded, so "namespace-only" is never
        // silently reported as fully sandboxed.
        match apply_sandbox(&policy) {
            Ok(applied) => {
                let outcome = if applied.fully_enforced {
                    LandlockOutcome::FullyEnforced
                } else {
                    LandlockOutcome::NotFullyEnforced
                };
                match decide_landlock(outcome, policy.allow_network, policy.landlock_optional) {
                    ShimDecision::Continue => {}
                    ShimDecision::DisposableNamespaceOnly(kind) => {
                        eprintln!(
                            "{}",
                            disposable_notice(kind, Some(&single_line(&applied.message)))
                        );
                    }
                    ShimDecision::RefuseNetworkNotFullyEnforced => {
                        return Err(anyhow!(
                            "sandbox-exec: network isolation is not fully enforced: {}",
                            applied.message
                        ));
                    }
                    other => unreachable!("unexpected decision for applied Landlock: {other:?}"),
                }
            }
            Err(error) => {
                match decide_landlock(
                    LandlockOutcome::ApplyFailed,
                    policy.allow_network,
                    policy.landlock_optional,
                ) {
                    ShimDecision::Continue => {}
                    ShimDecision::LegacyNamespaceOnly(LegacyNotice::NotApplied) => {
                        eprintln!("[sandbox-exec] Landlock not applied (namespace-only): {error}");
                    }
                    ShimDecision::DisposableNamespaceOnly(kind) => {
                        eprintln!(
                            "{}",
                            disposable_notice(kind, Some(&single_line(&error.to_string())))
                        );
                    }
                    ShimDecision::RefuseApplyWithContext => {
                        return Err(error).context(
                            "sandbox-exec: required network isolation could not be applied",
                        );
                    }
                    other => unreachable!("unexpected decision for failed Landlock: {other:?}"),
                }
            }
        }
    } else {
        // Unsupported today printed one diagnostic and continued. The opt-in
        // is read only to select the honest wording; an unreadable policy keeps
        // today's line rather than inventing a new failure in this branch.
        let landlock_optional = read_policy(policy_path)
            .map(|policy| policy.landlock_optional)
            .unwrap_or(false);
        match decide_landlock(LandlockOutcome::Unsupported, true, landlock_optional) {
            ShimDecision::LegacyNamespaceOnly(LegacyNotice::Unsupported) => {
                eprintln!("[sandbox-exec] Landlock unsupported on this kernel; namespace-only");
            }
            ShimDecision::DisposableNamespaceOnly(kind) => {
                eprintln!("{}", disposable_notice(kind, None));
            }
            other => unreachable!("unexpected decision for unsupported Landlock: {other:?}"),
        }
    }

    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        let mut command = std::process::Command::new(program);
        command
            .args(arguments)
            .envs(workload_env.iter().map(|(name, value)| (name, value)));
        if let Some(cwd) = workload_cwd {
            command.current_dir(cwd);
        }
        let error = command.exec();
        Err(anyhow!("sandbox-exec: failed to exec {program}: {error}"))
    }
    #[cfg(not(unix))]
    {
        let _ = (program, arguments, workload_env, workload_cwd);
        Err(anyhow!("sandbox-exec is only available on Unix"))
    }
}

fn read_policy(path: &Path) -> Result<SandboxPolicy> {
    let bytes = std::fs::read(path)
        .with_context(|| format!("sandbox-exec: cannot read policy {}", path.display()))?;
    serde_json::from_slice(&bytes).context("sandbox-exec: policy is malformed")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shim_decision_matrix_keeps_the_default_fail_closed_and_the_opt_in_open() {
        for optional in [false, true] {
            for allow_network in [false, true] {
                assert_eq!(
                    decide_landlock(LandlockOutcome::FullyEnforced, allow_network, optional),
                    ShimDecision::Continue
                );
                for outcome in [
                    LandlockOutcome::NotFullyEnforced,
                    LandlockOutcome::ApplyFailed,
                    LandlockOutcome::Unsupported,
                ] {
                    let expected = if optional {
                        let notice = match outcome {
                            LandlockOutcome::NotFullyEnforced => DisposableNotice::NotFullyEnforced,
                            LandlockOutcome::ApplyFailed => DisposableNotice::NotApplied,
                            LandlockOutcome::Unsupported => DisposableNotice::Unsupported,
                            LandlockOutcome::FullyEnforced => unreachable!(),
                        };
                        ShimDecision::DisposableNamespaceOnly(notice)
                    } else {
                        match (outcome, allow_network) {
                            (LandlockOutcome::NotFullyEnforced, false) => {
                                ShimDecision::RefuseNetworkNotFullyEnforced
                            }
                            (LandlockOutcome::NotFullyEnforced, true) => ShimDecision::Continue,
                            (LandlockOutcome::ApplyFailed, false) => {
                                ShimDecision::RefuseApplyWithContext
                            }
                            (LandlockOutcome::ApplyFailed, true) => {
                                ShimDecision::LegacyNamespaceOnly(LegacyNotice::NotApplied)
                            }
                            (LandlockOutcome::Unsupported, _) => {
                                ShimDecision::LegacyNamespaceOnly(LegacyNotice::Unsupported)
                            }
                            (LandlockOutcome::FullyEnforced, _) => unreachable!(),
                        }
                    };
                    assert_eq!(
                        decide_landlock(outcome, allow_network, optional),
                        expected,
                        "{outcome:?} allow_network={allow_network} optional={optional}"
                    );
                }
            }
        }
    }

    #[test]
    fn disposable_notice_is_one_line_and_names_the_boundary() {
        let cases = [
            (
                DisposableNotice::NotFullyEnforced,
                Some("Landlock sandbox not enforced\n(on this kernel)"),
            ),
            (
                DisposableNotice::NotApplied,
                Some("Failed to create Landlock ruleset: ENOSYS"),
            ),
            (DisposableNotice::Unsupported, None),
        ];
        for (kind, detail) in cases {
            let message = disposable_notice(kind, detail);
            assert_eq!(message.lines().count(), 1, "{message}");
            assert!(!message.contains('\n'), "{message}");
            assert!(message.contains(DISPOSABLE_BOUNDARY_NOTICE), "{message}");
            assert!(message.starts_with("[sandbox-exec] "), "{message}");
        }
    }
}
