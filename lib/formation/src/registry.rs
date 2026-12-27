//! What a build under the `registry_only` network policy may download, and
//! from where.
//!
//! The host lists are the policy: a build reaches these names on port 443 and
//! nothing else, whatever its source asks for. They are enforced by the gate
//! outside the build sandbox. The lockfile check below enforces nothing. It
//! reads the same rule from the source before anything runs, so an uploader is
//! told which rule a dependency breaks instead of that an install failed.

use std::path::Path;

use crate::execution::{BuildAction, ExecutionPlan};
use crate::failure::{DEPENDENCY_HOST_NOT_ALLOWED, DEPENDENCY_INTEGRITY_MISSING};

/// Where the platform's own provisioning steps download from: Node, the exact
/// pnpm or Yarn a source declares, and the pinned Python build, whose release
/// download redirects to the second GitHub name.
pub const TOOLCHAIN_HOSTS: &[&str] = &[
    "nodejs.org",
    "registry.npmjs.org",
    "github.com",
    "release-assets.githubusercontent.com",
];

/// Where a step that installs dependencies downloads from. No Git host is
/// here: a dependency comes from a package registry or not at all.
pub const DEPENDENCY_HOSTS: &[&str] = &[
    "registry.npmjs.org",
    "registry.yarnpkg.com",
    "pypi.org",
    "files.pythonhosted.org",
];

/// Why this plan's dependencies cannot be installed from the registries, as a
/// failure code, or `None` when its lockfile names nothing else.
///
/// A file this cannot read is left to the package manager and the gate.
pub fn dependency_refusal(plan: &ExecutionPlan, source_root: &Path) -> Option<&'static str> {
    let read = |name: &str| std::fs::read_to_string(source_root.join(name)).ok();
    let runs = |step: &str| {
        plan.actions
            .iter()
            .any(|action| matches!(action, BuildAction::Prerequisite(s) if s.name == step))
    };
    if runs("install-node-dependencies") {
        // npm prefers the shrinkwrap when both are there.
        let lock = read("npm-shrinkwrap.json").or_else(|| read("package-lock.json"))?;
        return npm_lock(&serde_json::from_str(&lock).ok()?).err();
    }
    if runs("pip-install") {
        return requirements(&read("requirements.txt")?).err();
    }
    match plan.package_manager.as_ref()?.name.as_str() {
        "pnpm" => pnpm_lock(&read("pnpm-lock.yaml")?).err(),
        "yarn" => yarn_lock(&read("yarn.lock")?).err(),
        _ => None,
    }
}

type Checked = Result<(), &'static str>;

/// `https://<listed host>/…`, with no port, user or password.
fn listed(url: &str) -> bool {
    url.strip_prefix("https://")
        .and_then(|rest| rest.split_once('/'))
        .is_some_and(|(authority, _)| DEPENDENCY_HOSTS.contains(&authority))
}

fn from_registry(url: &str) -> Checked {
    // npm replaces the registry's own address, so an old lockfile that still
    // says `http://registry.npmjs.org/` is fetched over https.
    if listed(url) || url.starts_with("http://registry.npmjs.org/") {
        Ok(())
    } else {
        Err(DEPENDENCY_HOST_NOT_ALLOWED)
    }
}

fn npm_lock(lock: &serde_json::Value) -> Checked {
    let flag = |entry: &serde_json::Value, name: &str| entry[name].as_bool() == Some(true);
    let Some(packages) = lock["packages"].as_object() else {
        return npm_lock_v1(lock);
    };
    for (at, entry) in packages {
        // The app itself, its workspaces, links to them, and packages shipped
        // inside another package's tarball are not downloads.
        if !at.contains("node_modules/") || flag(entry, "link") || flag(entry, "inBundle") {
            continue;
        }
        npm_entry(entry["resolved"].as_str(), entry["integrity"].as_str())?;
    }
    Ok(())
}

/// lockfileVersion 1: a tree, where a source that is not a registry stands in
/// `version`.
fn npm_lock_v1(tree: &serde_json::Value) -> Checked {
    for entry in tree["dependencies"]
        .as_object()
        .into_iter()
        .flat_map(|d| d.values())
    {
        if entry["bundled"].as_bool() != Some(true) {
            let version = entry["version"].as_str().unwrap_or_default();
            let elsewhere = version.contains(':') && !version.starts_with("npm:");
            let resolved = entry["resolved"]
                .as_str()
                .or_else(|| elsewhere.then_some(version));
            npm_entry(resolved, entry["integrity"].as_str())?;
        }
        npm_lock_v1(entry)?;
    }
    Ok(())
}

fn npm_entry(resolved: Option<&str>, integrity: Option<&str>) -> Checked {
    match resolved {
        Some(local) if local.starts_with("file:") => return Ok(()),
        Some(url) => from_registry(url)?,
        None => {}
    }
    if integrity.is_none_or(|value| value.trim().is_empty()) {
        return Err(DEPENDENCY_INTEGRITY_MISSING);
    }
    Ok(())
}

/// pnpm writes one flow mapping per package: `resolution: {integrity: …}`.
fn pnpm_lock(lock: &str) -> Checked {
    for line in lock.lines() {
        let Some(resolution) = line.trim().strip_prefix("resolution:") else {
            continue;
        };
        if resolution.contains("type: directory") {
            continue;
        }
        if let Some((_, tarball)) = resolution.split_once("tarball:") {
            let url = tarball.trim_start().trim_start_matches(['\'', '"']);
            if !url.starts_with("file:") {
                from_registry(url)?;
            }
        } else if resolution.contains("repo:") {
            return Err(DEPENDENCY_HOST_NOT_ALLOWED);
        }
        if !resolution.contains("integrity:") {
            return Err(DEPENDENCY_INTEGRITY_MISSING);
        }
    }
    Ok(())
}

fn yarn_lock(lock: &str) -> Checked {
    let unquoted = |value: &str| value.trim().trim_matches('"').to_owned();
    if lock.contains("__metadata:") {
        // Yarn 2+: `resolution: "name@protocol:reference"`.
        for line in lock.lines() {
            let Some(value) = line.trim().strip_prefix("resolution:") else {
                continue;
            };
            let value = unquoted(value);
            let reference = value
                .get(1..)
                .and_then(|rest| rest.split_once('@'))
                .map_or("", |(_, reference)| reference);
            const LOCAL_OR_REGISTRY: [&str; 6] =
                ["npm:", "workspace:", "patch:", "link:", "portal:", "file:"];
            if !LOCAL_OR_REGISTRY.iter().any(|p| reference.starts_with(p)) {
                return Err(DEPENDENCY_HOST_NOT_ALLOWED);
            }
        }
        return Ok(());
    }
    // Yarn 1: blocks separated by blank lines. A lockfile from before the
    // `integrity` field carries the tarball's SHA-1 behind `#`, which Yarn
    // checks.
    for block in lock.split("\n\n") {
        let field = |name: &str| {
            block
                .lines()
                .find_map(|line| line.trim().strip_prefix(name).map(unquoted))
        };
        let Some(resolved) = field("resolved ") else {
            continue;
        };
        from_registry(&resolved)?;
        let sha1 = resolved
            .rsplit_once('#')
            .is_some_and(|(_, hash)| hash.len() == 40);
        if !sha1 && field("integrity ").is_none() {
            return Err(DEPENDENCY_INTEGRITY_MISSING);
        }
    }
    Ok(())
}

/// Any address in a requirements file, as a requirement or an index option.
fn requirements(text: &str) -> Checked {
    for line in text.lines() {
        let line = line.split(" #").next().unwrap_or_default();
        if line.trim_start().starts_with('#') {
            continue;
        }
        for word in line.split(|c: char| c.is_whitespace() || c == '=' || c == '@') {
            if word.contains("://") {
                // An index address may end without a path.
                if !listed(word) && !listed(&format!("{word}/")) {
                    return Err(DEPENDENCY_HOST_NOT_ALLOWED);
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const HOST: Checked = Err(DEPENDENCY_HOST_NOT_ALLOWED);
    const INTEGRITY: Checked = Err(DEPENDENCY_INTEGRITY_MISSING);

    #[test]
    fn an_npm_lockfile_may_name_the_registries_only() {
        let lock = |entry: serde_json::Value| {
            npm_lock(&json!({"lockfileVersion": 3, "packages": {
                "": {"name": "app"}, "node_modules/a": entry
            }}))
        };
        let of = |url: &str| lock(json!({"resolved": url, "integrity": "sha512-x"}));
        assert_eq!(of("https://registry.npmjs.org/a/-/a-1.0.0.tgz"), Ok(()));
        assert_eq!(of("https://registry.yarnpkg.com/a/-/a-1.0.0.tgz"), Ok(()));
        assert_eq!(of("http://registry.npmjs.org/a/-/a-1.0.0.tgz"), Ok(()));
        assert_eq!(of("file:vendor/a.tgz"), Ok(()));
        for refused in [
            "git+ssh://git@github.com/o/a.git#0123",
            "https://codeload.github.com/o/a/tar.gz/0123",
            "http://example.com/a.tgz",
            "https://registry.npmjs.org.evil.example/a.tgz",
            "https://registry.npmjs.org:8443/a.tgz",
            "https://registry.npmjs.org@evil.example/a.tgz",
            "https://169.254.169.254/latest",
        ] {
            assert_eq!(of(refused), HOST, "{refused}");
        }
        assert_eq!(
            lock(json!({"resolved": "https://registry.npmjs.org/a/-/a-1.0.0.tgz"})),
            INTEGRITY
        );
        assert_eq!(lock(json!({"version": "1.0.0"})), INTEGRITY);
        assert_eq!(lock(json!({"version": "1.0.0", "inBundle": true})), Ok(()));
        assert_eq!(
            lock(json!({"resolved": "packages/a", "link": true})),
            Ok(())
        );
    }

    #[test]
    fn an_old_npm_lockfile_is_read_through_its_tree() {
        let lock = |inner: serde_json::Value| {
            npm_lock(&json!({"lockfileVersion": 1, "dependencies": {"a": {
                "version": "1.0.0", "integrity": "sha1-x",
                "resolved": "https://registry.npmjs.org/a/-/a-1.0.0.tgz",
                "dependencies": {"b": inner}
            }}}))
        };
        assert_eq!(lock(json!({"version": "2.0.0", "bundled": true})), Ok(()));
        assert_eq!(
            lock(json!({"version": "github:o/b#0123", "from": "github:o/b"})),
            HOST
        );
        assert_eq!(lock(json!({"version": "2.0.0"})), INTEGRITY);
    }

    #[test]
    fn a_pnpm_lockfile_may_name_the_registries_only() {
        let lock = |r: &str| pnpm_lock(&format!("packages:\n\n  a@1.0.0:\n    resolution: {r}\n"));
        assert_eq!(lock("{integrity: sha512-x}"), Ok(()));
        assert_eq!(lock("{directory: packages/a, type: directory}"), Ok(()));
        assert_eq!(
            lock("{integrity: sha512-x, tarball: https://registry.npmjs.org/a.tgz}"),
            Ok(())
        );
        assert_eq!(
            lock("{tarball: https://codeload.github.com/o/a/tar.gz/0123}"),
            HOST
        );
        assert_eq!(
            lock("{commit: 0123, repo: git@github.com:o/a.git, type: git}"),
            HOST
        );
        assert_eq!(lock("{}"), INTEGRITY);
    }

    #[test]
    fn a_yarn_lockfile_may_name_the_registries_only() {
        let one = |resolved: &str, rest: &str| {
            yarn_lock(&format!(
                "# yarn lockfile v1\n\n\na@^1:\n  version \"1.0.0\"\n  resolved \"{resolved}\"\n{rest}"
            ))
        };
        let registry = "https://registry.yarnpkg.com/a/-/a-1.0.0.tgz";
        assert_eq!(one(registry, "  integrity sha512-x\n"), Ok(()));
        assert_eq!(one(&format!("{registry}#{}", "a".repeat(40)), ""), Ok(()));
        assert_eq!(one(registry, ""), INTEGRITY);
        assert_eq!(one("git+https://github.com/o/a.git#0123", ""), HOST);

        let berry = |resolution: &str| {
            yarn_lock(&format!(
                "__metadata:\n  version: 8\n\n\"a@x\":\n  resolution: \"{resolution}\"\n"
            ))
        };
        assert_eq!(berry("a@npm:1.0.0"), Ok(()));
        assert_eq!(berry("@s/a@workspace:."), Ok(()));
        assert_eq!(berry("@s/a@https://github.com/o/a.git#commit=0123"), HOST);
    }

    #[test]
    fn a_requirements_file_may_name_the_index_only() {
        assert_eq!(
            requirements("# see http://example.com\nflask==3.0  # https://example.com\n"),
            Ok(())
        );
        assert_eq!(
            requirements("--index-url https://pypi.org/simple\n"),
            Ok(())
        );
        assert_eq!(requirements("a @ git+https://github.com/o/a\n"), HOST);
        assert_eq!(
            requirements("--extra-index-url=https://example.com/simple\n"),
            HOST
        );
        assert_eq!(
            requirements("a @ http://files.pythonhosted.org/a.whl\n"),
            HOST
        );
    }
}
