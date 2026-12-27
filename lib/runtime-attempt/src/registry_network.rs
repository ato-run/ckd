//! The network a build has under [`NetworkPolicy::RegistryOnly`].
//!
//! [`NetworkPolicy::RegistryOnly`]: crate::build_sandbox::NetworkPolicy::RegistryOnly
//!
//! The gates are the host application's: it owns the proxy, the host lists and
//! the budget. The build only learns which socket a step gets, and afterwards
//! whether the gate is the reason the step failed.

use std::path::Path;

use ato_formation::execution::BuildAction;
use ato_formation::intent::{BuildStepV1, ToolchainAccess};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum RegistryStage {
    /// The platform's own provisioning command. It runs without the source:
    /// the tools it calls would obey a configuration file they find there.
    Toolchain,
    /// A step that installs what the source depends on.
    Dependencies,
}

impl RegistryStage {
    pub(crate) fn of(toolchain: ToolchainAccess) -> Self {
        match toolchain {
            ToolchainAccess::Provision => Self::Toolchain,
            ToolchainAccess::ReadOnly => Self::Dependencies,
        }
    }
}

pub trait RegistryNetwork {
    /// The owner socket that leads to this stage's gate.
    fn socket(&self, stage: RegistryStage) -> &Path;
    /// The failure code for what this stage's gate refused or could not reach,
    /// or `None` when it did neither. Read after a step has failed.
    fn failure(&self, stage: RegistryStage) -> Option<&'static str>;
}

/// How long the install scripts may take. Without a network they are quick,
/// and one that waits for a download must not use up the build's time.
pub(crate) const INSTALL_SCRIPTS_BUDGET: std::time::Duration = std::time::Duration::from_secs(180);

const INSTALL_SCRIPTS: &str = include_str!("install-scripts.cjs");

/// `install` or `ci` of the package manager this step calls directly.
fn manager_install(step: &BuildStepV1) -> Option<&str> {
    let program = step.argv.first()?.rsplit('/').next()?;
    let installs = match step.argv.get(1)?.as_str() {
        "install" => ["npm", "pnpm", "yarn"].contains(&program),
        "ci" => program == "npm",
        _ => false,
    };
    installs.then_some(program)
}

/// The arguments that keep a manager's install from running scripts where its
/// environment settings do not: Yarn 1 has none, and Yarn 2+ applies its one
/// to packages but not to the app's own `postinstall`.
pub(crate) fn without_scripts(step: &BuildStepV1, yarn: Option<&str>) -> Vec<String> {
    let mut argv = step.argv.clone();
    if manager_install(step) == Some("yarn") {
        argv.push(match yarn {
            Some(version) if !version.starts_with("1.") => "--mode=skip-build".to_owned(),
            _ => "--ignore-scripts".to_owned(),
        });
    }
    argv
}

/// The step that runs a dependency install's scripts, offline.
///
/// The install itself runs with scripts off, because it has a network. Some
/// npm packages do need theirs, to pick a prebuilt binary or generate files,
/// and so do apps whose own `postinstall` prepares the build. They run here in
/// the sandbox the build script gets. With pnpm and Yarn only the app's own
/// scripts run. A script that fails does not fail the build: most of those
/// only wanted a download the app may not need.
pub(crate) fn install_scripts_step(
    action: &BuildAction,
    installed: &BuildStepV1,
) -> Option<BuildStepV1> {
    let argv = match (action, installed.argv.as_slice()) {
        // `… cd /app; npm ci`, written by the plan compiler.
        (BuildAction::Prerequisite(_), [shell, flags, script])
            if installed.name == "install-node-dependencies" =>
        {
            let prepared = script.strip_suffix("npm ci")?;
            vec![
                shell.clone(),
                flags.clone(),
                format!("{prepared}exec node -e \"$1\""),
                "install-scripts".to_owned(),
                INSTALL_SCRIPTS.to_owned(),
            ]
        }
        (BuildAction::Authored { .. }, _) if manager_install(installed).is_some() => {
            ["node", "-e", INSTALL_SCRIPTS].map(str::to_owned).to_vec()
        }
        _ => return None,
    };
    Some(BuildStepV1 {
        name: "run-install-scripts".to_owned(),
        argv,
        needs_network: false,
        network_phase: None,
        cwd_relative: installed.cwd_relative.clone(),
        env: installed.env.clone(),
        toolchain_access: ToolchainAccess::ReadOnly,
    })
}

/// The package managers' settings for a step that has this network, on top of
/// the proxy variables. In every one of them the environment outranks a
/// configuration file in the source.
pub(crate) fn environment(stage: RegistryStage, cache: &str) -> Vec<(String, String)> {
    let proxy = format!("http://127.0.0.1:{}", crate::network_bridge::PROXY_PORT);
    // The managers the platform installs for itself keep their scripts: pnpm
    // puts its native binary in place with one.
    let ignore_scripts = match stage {
        RegistryStage::Toolchain => "false",
        RegistryStage::Dependencies => "true",
    };
    [
        ("CI", "1"),
        // npm and pnpm up to 10. Fewer connections than the bridge carries.
        ("npm_config_ignore_scripts", ignore_scripts),
        ("npm_config_registry", "https://registry.npmjs.org/"),
        ("npm_config_proxy", &proxy),
        ("npm_config_https_proxy", &proxy),
        ("npm_config_noproxy", ""),
        ("npm_config_strict_ssl", "true"),
        ("npm_config_maxsockets", "8"),
        ("npm_config_network_concurrency", "8"),
        ("npm_config_fetch_retry_maxtimeout", "20000"),
        ("npm_config_audit", "false"),
        ("npm_config_fund", "false"),
        // pnpm 11 and later read their own prefix only.
        ("pnpm_config_ignore_scripts", ignore_scripts),
        ("pnpm_config_registry", "https://registry.npmjs.org/"),
        ("pnpm_config_https_proxy", &proxy),
        ("pnpm_config_network_concurrency", "8"),
        ("pnpm_config_store_dir", &format!("{cache}/pnpm-store")),
        // Yarn 2+, which does not read HTTPS_PROXY. Yarn 1 does. A name that
        // Yarn 2+ does not know stops it, so none of Yarn 1's own is here.
        ("YARN_ENABLE_SCRIPTS", "false"),
        ("YARN_HTTPS_PROXY", &proxy),
        ("YARN_NETWORK_CONCURRENCY", "8"),
        ("YARN_ENABLE_TELEMETRY", "0"),
        // A Python source package runs its own build code to install.
        ("PIP_ONLY_BINARY", ":all:"),
        ("PIP_INDEX_URL", "https://pypi.org/simple"),
        ("PIP_CACHE_DIR", &format!("{cache}/pip")),
        ("UV_NO_BUILD", "1"),
        ("UV_PYTHON_DOWNLOADS", "never"),
        ("UV_CACHE_DIR", &format!("{cache}/uv")),
    ]
    .into_iter()
    .map(|(name, value)| (name.to_owned(), value.to_owned()))
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn step(argv: &[&str]) -> BuildStepV1 {
        BuildStepV1 {
            name: "install".into(),
            argv: argv.iter().map(|arg| (*arg).to_owned()).collect(),
            needs_network: true,
            network_phase: None,
            cwd_relative: "web".into(),
            env: BTreeMap::new(),
            toolchain_access: ToolchainAccess::ReadOnly,
        }
    }

    #[test]
    fn install_scripts_run_offline_after_an_install_and_nothing_else() {
        let mut platform = step(&[
            "/bin/sh",
            "-euc",
            "export PATH=/n/bin:$PATH; cd /app; npm ci",
        ]);
        platform.name = "install-node-dependencies".into();
        let scripts = |action: &BuildAction, step: &BuildStepV1| {
            install_scripts_step(action, step).map(|step| {
                assert!(!step.needs_network);
                (step.argv, step.cwd_relative)
            })
        };
        let (argv, _) = scripts(&BuildAction::Prerequisite(platform.clone()), &platform).unwrap();
        assert!(argv[2].ends_with("cd /app; exec node -e \"$1\""));

        let authored = BuildAction::Authored { step: 0 };
        // An authored step cannot borrow the platform's name.
        assert_eq!(scripts(&authored, &platform), None);
        let (argv, cwd) = scripts(&authored, &step(&["npm", "ci"])).unwrap();
        assert_eq!(
            (&argv[..2], cwd.as_str()),
            (&["node".to_owned(), "-e".to_owned()][..], "web")
        );
        assert_eq!(scripts(&authored, &step(&["npm", "run", "build"])), None);
    }

    #[test]
    fn yarn_is_told_by_argument_to_leave_the_scripts_out() {
        let yarn = step(&["/opt/yarn/bin/yarn", "install", "--immutable"]);
        assert_eq!(
            without_scripts(&yarn, Some("4.6.0"))[3],
            "--mode=skip-build"
        );
        assert_eq!(
            without_scripts(&yarn, Some("1.22.22"))[3],
            "--ignore-scripts"
        );
        let pnpm = step(&["/opt/pnpm/bin/pnpm", "install", "--frozen-lockfile"]);
        assert_eq!(without_scripts(&pnpm, None), pnpm.argv);
    }
}
