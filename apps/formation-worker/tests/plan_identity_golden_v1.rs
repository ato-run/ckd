//! Routes without `exec` keep their identities bit for bit.
//!
//! The first three were measured with the code from before routes could hold
//! `exec` steps (feb839e6: main c0de5efb plus #1387, which does not touch
//! planning); the two routes with `exec` steps on main 7824422e, before the
//! generic process lane and declared toolchains existed. Adding step networks, step cwd/env on build steps and
//! the projection of preparation steps must not move any of them: a changed
//! `DerivationRef` would re-identify every recorded route, and a changed plan
//! digest every formation key.

use std::collections::BTreeMap;

use ato_formation::capsule_toml::parse_capsule_toml;
use ato_formation::detect::detect;
use ato_formation::source::{RESOLVER_CONTRACT_V1, SourceClosureRef};
#[path = "support/legacy_plan.rs"]
mod legacy_plan;
use legacy_plan::plan_candidate;

fn tree(files: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("tempdir");
    for (name, contents) in files {
        let path = dir.path().join(name);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        std::fs::write(path, contents).expect("write");
    }
    dir
}

/// `(derivation_ref, intent_digest, plan_digest)` of an authored route.
fn identities(files: &[(&str, &str)]) -> (String, String, String) {
    let dir = tree(files);
    let text = files
        .iter()
        .find(|(name, _)| *name == "capsule.toml")
        .expect("an authored route")
        .1;
    let draft = parse_capsule_toml(text).expect("parses");
    let closure = SourceClosureRef::derive(
        "sha256:1111111111111111111111111111111111111111111111111111111111111111",
        "",
        RESOLVER_CONTRACT_V1,
    )
    .expect("closure");
    let evidence = detect(dir.path()).expect("detects");
    let planned = plan_candidate(
        &draft,
        &closure,
        &evidence,
        BTreeMap::new(),
        "/app",
        "x86_64-linux-gnu",
    )
    .expect("plans");
    (
        planned.derivation_ref,
        planned.intent_digest,
        planned.plan_digest,
    )
}

const PROCESS: &str = r#"
schema = "ckd.capsule/1"

[[input]]
id = "workspace"
use = "ckd.workspace@1"
path = "."

[[runtime]]
name = "python"
version = "3.12.7"

[[derive.step]]
id = "app"
use = "ckd.process@1"
op = "serve"
argv = ["/opt/ato/toolchains/python/3.12.7/bin/python3", "-B", "app.py", "a b"]
cwd = "server"

[derive.step.env]
APP_MODE = "production"

[[port]]
id = "app.http"
use = "ckd.http@1"
from = "app"
guest_port = 8000

[[contract.require]]
id = "app-responds"
use = "ckd.contract.http@1"
port = "app.http"
method = "GET"
path = "/health"

[contract.require.expect]
status = 200
"#;

const STATIC: &str = r#"
schema = "ckd.capsule/1"

[[input]]
id = "workspace"
use = "ckd.workspace@1"
path = "."

[[derive.step]]
id = "site"
use = "ckd.browser@1"
op = "serve"
source = "workspace"
entry = "index.html"
spa_fallback = false

[[port]]
id = "app.http"
use = "ckd.http@1"
from = "site"

[[contract.require]]
id = "root"
use = "ckd.contract.http@1"
port = "app.http"
method = "GET"
path = "/"

[contract.require.expect]
status = 200
"#;

#[test]
fn a_process_route_with_pip_dependencies_keeps_its_identities() {
    let got = identities(&[
        ("capsule.toml", PROCESS),
        ("requirements.txt", "flask==3.0.0\n"),
        ("app.py", "print('x')\n"),
    ]);
    assert_eq!(got, (PIP.0.to_owned(), PIP.1.to_owned(), PIP.2.to_owned()));
}

#[test]
fn a_process_route_with_a_uv_lock_keeps_its_identities() {
    let got = identities(&[
        ("capsule.toml", PROCESS),
        (
            "pyproject.toml",
            "[project]\nname = \"a\"\nrequires-python = \">=3.12\"\n",
        ),
        ("uv.lock", "version = 1\n"),
        ("app.py", "print('x')\n"),
    ]);
    assert_eq!(got, (UV.0.to_owned(), UV.1.to_owned(), UV.2.to_owned()));
}

#[test]
fn a_static_route_keeps_its_identities() {
    let got = identities(&[("capsule.toml", STATIC), ("index.html", "<!doctype html>")]);
    assert_eq!(
        got,
        (
            STATIC_IDS.0.to_owned(),
            STATIC_IDS.1.to_owned(),
            STATIC_IDS.2.to_owned()
        )
    );
}

const PIP: (&str, &str, &str) = (
    "sha256:11ae9ebabad58cba191443833037baf33e1c73136bd0c844b9c6985b787064c4",
    "sha256:9e47bb39735080e80b8396b4c5ff4199196ab16950d829d121a3b9ceab3417fe",
    "sha256:7a53fc046b1f5398877f5ad5bad1292a5c3319e0aa85e92ae430091f256a95fb",
);
const UV: (&str, &str, &str) = (
    "sha256:11ae9ebabad58cba191443833037baf33e1c73136bd0c844b9c6985b787064c4",
    "sha256:66fc7f90712163ecfe54256ba6c5f3faa74845abd382e9ad2a068c741a8d9b2f",
    "sha256:ce2772521ad5c72f7feda057763e2af7896129b085043f59502b64d11ee38baa",
);
const STATIC_IDS: (&str, &str, &str) = (
    "sha256:792efb7c150077d0bfe808320e7c48def7f9ca90c6156de557314403a7bdab6c",
    "sha256:a5f0f55cfce6ff96f9a19435bda31f2e282fa4e3db7b79bbe5d3eebb0f6c625f",
    "sha256:d49e13962c674e9099b353c8845826f7315ac3726c695b9ef67e7e911f3f5a38",
);

const PYTHON_EXEC: &str = r#"
schema = "ckd.capsule/1"

[[input]]
id = "workspace"
use = "ckd.workspace@1"
path = "."

[[runtime]]
name = "python"
version = "3.12.7"

[[derive.step]]
id = "install"
use = "ckd.process@1"
op = "exec"
argv = ["/opt/ato/toolchains/python/3.12.7/bin/python3", "-m", "pip", "install", "--target", "deps", "-r", "requirements.txt"]
network = "dependency-resolution"

[[derive.step]]
id = "generate"
use = "ckd.process@1"
op = "exec"
argv = ["/opt/ato/toolchains/python/3.12.7/bin/python3", "gen.py", "a b"]
cwd = "tools"

[derive.step.env]
EXPECTED = "x y"

[[derive.step]]
id = "app"
use = "ckd.process@1"
op = "serve"
argv = ["/opt/ato/toolchains/python/3.12.7/bin/python3", "-B", "app.py"]

[[port]]
id = "app.http"
use = "ckd.http@1"
from = "app"
guest_port = 8000

[[contract.require]]
id = "app-responds"
use = "ckd.contract.http@1"
port = "app.http"
method = "GET"
path = "/health"

[contract.require.expect]
status = 200
"#;

const STATIC_EXEC: &str = r#"
schema = "ckd.capsule/1"

[[input]]
id = "workspace"
use = "ckd.workspace@1"
path = "."

[[derive.step]]
id = "build"
use = "ckd.process@1"
op = "exec"
argv = ["/bin/sh", "-c", "mkdir -p dist && cp page.html dist/index.html"]

[[derive.step]]
id = "site"
use = "ckd.browser@1"
op = "serve"
source = "workspace"
root = "dist"
entry = "index.html"

[[port]]
id = "app.http"
use = "ckd.http@1"
from = "site"

[[contract.require]]
id = "root"
use = "ckd.contract.http@1"
port = "app.http"
method = "GET"
path = "/"

[contract.require.expect]
status = 200
"#;

#[test]
fn a_python_route_with_exec_steps_keeps_its_identities() {
    let got = identities(&[
        ("capsule.toml", PYTHON_EXEC),
        ("requirements.txt", "flask==3.0.0\n"),
        ("app.py", "print('x')\n"),
        ("tools/gen.py", "print('g')\n"),
    ]);
    assert_eq!(
        got,
        (
            PY_EXEC.0.to_owned(),
            PY_EXEC.1.to_owned(),
            PY_EXEC.2.to_owned()
        )
    );
}

#[test]
fn a_static_route_with_an_exec_build_keeps_its_identities() {
    let got = identities(&[
        ("capsule.toml", STATIC_EXEC),
        ("page.html", "<!doctype html>"),
        (
            "package.json",
            r#"{"name":"s","private":true,"scripts":{"build":"vite build"}}"#,
        ),
    ]);
    assert_eq!(
        got,
        (
            ST_EXEC.0.to_owned(),
            ST_EXEC.1.to_owned(),
            ST_EXEC.2.to_owned()
        )
    );
}

const PY_EXEC: (&str, &str, &str) = (
    "sha256:6f6c81bb12eb90130d4e44ca67b120e1a6296aa626b1f303e493bc669520d8ce",
    "sha256:435531581348be9d1874b61bb008d114a0786100638d46d2c1a01532ba3c0a5f",
    "sha256:8fe5714b73f3a331c9c78b7136f40de13c12d3fc4c8c829863193065ac12c7ac",
);
const ST_EXEC: (&str, &str, &str) = (
    "sha256:e972683b614929720e8cd5659c123c8911a54a26ff9f29be3c40d1fa9e57ad71",
    "sha256:38852cd53aa7d47f051c00bd220b5a5663e5f0ea9ed62955b15bb7b8b4f186b8",
    "sha256:c1a04879f82b0bd94d8e55aceeb4bb4f487014295b97e748e504afa50270b741",
);
