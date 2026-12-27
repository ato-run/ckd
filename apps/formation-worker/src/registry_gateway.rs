//! The two gates of a `registry_only` build, and the sockets that lead to
//! them.
//!
//! A step's sandbox has no network interface. Its proxy address leads through
//! an owner-only Unix socket to netd's CONNECT gate in this process, which
//! allows the hosts of [`ato_formation::registry`] on port 443, resolves them
//! itself, refuses private, link-local and metadata addresses, and checks that
//! the TLS session asks for the host the CONNECT named. This is the mechanism
//! exploration uses (`runtime_network::exploration`), with a fixed list. It
//! needs a loopback listener and a Unix socket, and no privilege.
use std::path::Path;

use anyhow::Result;

/// What one build may transfer, in both directions and over all its steps.
pub const MAX_TRANSFER_BYTES: u64 = 1024 * 1024 * 1024;

#[cfg(unix)]
pub use gated::RegistryGateway;

#[cfg(unix)]
mod gated {
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::time::Duration;

    use anyhow::Context;
    use ato_formation::failure;
    use ato_formation::registry::{DEPENDENCY_HOSTS, TOOLCHAIN_HOSTS};
    use ato_runtime_attempt::network_bridge::HostBridge;
    use ato_runtime_attempt::registry_network::{RegistryNetwork, RegistryStage};
    use netd::egress::gate::{EgressAllowance, EgressGate, EgressReport};
    use netd::egress::policy::TransferBudget;

    use super::*;

    struct StageGate {
        // Dropped first: it holds connections to the gate.
        _bridge: HostBridge,
        gate: EgressGate,
        socket: PathBuf,
    }

    impl StageGate {
        fn start(socket: PathBuf, hosts: &[&str], budget: &Arc<TransferBudget>) -> Result<Self> {
            let gate = EgressGate::start_tls_only(
                "127.0.0.1:0".parse()?,
                EgressAllowance {
                    hosts: hosts.iter().map(|host| (*host).to_owned()).collect(),
                    ports: vec![443],
                    max_transfer_bytes: budget.limit(),
                },
                budget.clone(),
            )?;
            Ok(Self {
                _bridge: HostBridge::start(&socket, gate.address())?,
                gate,
                socket,
            })
        }
    }

    pub struct RegistryGateway {
        toolchain: StageGate,
        dependencies: StageGate,
    }

    impl RegistryGateway {
        /// Start both gates, with their sockets in `control`: a directory no
        /// build step can reach.
        pub fn start(control: &Path) -> Result<Self> {
            Self::start_within(control, MAX_TRANSFER_BYTES)
        }

        pub fn start_within(control: &Path, max_transfer_bytes: u64) -> Result<Self> {
            std::fs::create_dir_all(control)?;
            let control = control
                .canonicalize()
                .context("cannot resolve the registry gate directory")?;
            let budget = Arc::new(TransferBudget::new(max_transfer_bytes));
            Ok(Self {
                toolchain: StageGate::start(
                    control.join("toolchain.sock"),
                    TOOLCHAIN_HOSTS,
                    &budget,
                )?,
                dependencies: StageGate::start(
                    control.join("registry.sock"),
                    DEPENDENCY_HOSTS,
                    &budget,
                )?,
            })
        }

        fn stage(&self, stage: RegistryStage) -> &StageGate {
            match stage {
                RegistryStage::Toolchain => &self.toolchain,
                RegistryStage::Dependencies => &self.dependencies,
            }
        }

        pub fn report(&self, stage: RegistryStage) -> EgressReport {
            self.stage(stage).gate.report()
        }

        /// One line for the operator log: which hosts, how often, how much.
        pub fn log_line(&self) -> String {
            serde_json::json!({
                "event": "registry_gateway_report",
                "toolchain": self.report(RegistryStage::Toolchain),
                "dependencies": self.report(RegistryStage::Dependencies),
            })
            .to_string()
        }
    }

    impl RegistryNetwork for RegistryGateway {
        fn socket(&self, stage: RegistryStage) -> &Path {
            &self.stage(stage).socket
        }

        fn failure(&self, stage: RegistryStage) -> Option<&'static str> {
            // The gate answers a client before it records the decision.
            std::thread::sleep(Duration::from_millis(100));
            failure_of(&self.report(stage), stage)
        }
    }

    fn failure_of(report: &EgressReport, stage: RegistryStage) -> Option<&'static str> {
        if report.budget_exhausted {
            return Some(failure::DEPENDENCY_DOWNLOAD_TOO_LARGE);
        }
        // The platform chose what a provisioning step asks for, so a refusal
        // there says nothing about the app.
        if stage == RegistryStage::Toolchain {
            return None;
        }
        let refused = |stages: &[&str]| {
            report
                .refused
                .iter()
                .any(|target| stages.contains(&target.stage.as_str()))
        };
        if refused(&["hostname", "port", "tls"]) {
            Some(failure::DEPENDENCY_HOST_NOT_ALLOWED)
        } else if refused(&["dns", "cidr", "connect"]) {
            Some(failure::DEPENDENCY_DOWNLOAD_FAILED)
        } else {
            None
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use netd::egress::gate::EgressTarget;

        fn report(stage: &str, exhausted: bool) -> EgressReport {
            EgressReport {
                allowance: EgressAllowance {
                    hosts: vec![],
                    ports: vec![],
                    max_transfer_bytes: 1,
                },
                transferred_bytes: 0,
                budget_exhausted: exhausted,
                allowed: vec![],
                refused: vec![EgressTarget {
                    target: "example.com".into(),
                    port: 443,
                    stage: stage.into(),
                    count: 1,
                }],
                evidence_truncated: false,
            }
        }

        #[test]
        fn a_gate_report_is_named_for_the_uploader() {
            let of = |stage| failure_of(&report(stage, false), RegistryStage::Dependencies);
            assert_eq!(of("hostname"), Some("dependency_host_not_allowed"));
            assert_eq!(of("tls"), Some("dependency_host_not_allowed"));
            assert_eq!(of("dns"), Some("dependency_download_failed"));
            assert_eq!(
                failure_of(&report("connect", true), RegistryStage::Toolchain),
                Some("dependency_download_too_large")
            );
            assert_eq!(
                failure_of(&report("hostname", false), RegistryStage::Toolchain),
                None
            );
        }
    }
}

/// This platform has no gated sandbox, and never falls back to an open one.
#[cfg(not(unix))]
pub struct RegistryGateway(std::convert::Infallible);

#[cfg(not(unix))]
impl RegistryGateway {
    pub fn start(_control: &Path) -> Result<Self> {
        anyhow::bail!("a registry_only build requires Unix")
    }
    pub fn log_line(&self) -> String {
        match self.0 {}
    }
}

#[cfg(not(unix))]
impl ato_runtime_attempt::registry_network::RegistryNetwork for RegistryGateway {
    fn socket(&self, _: ato_runtime_attempt::registry_network::RegistryStage) -> &Path {
        match self.0 {}
    }
    fn failure(
        &self,
        _: ato_runtime_attempt::registry_network::RegistryStage,
    ) -> Option<&'static str> {
        match self.0 {}
    }
}
