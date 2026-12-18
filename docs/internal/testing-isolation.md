# Testing Isolation

Status: current; hermetic test isolation.

Hermetic verification in this repo is driven by one root switch: `CKD_HOME`.
All global ckd state under `.ckd/` should follow that root. For CLI and desktop flows that still need OS-level config locations, pair it with isolated `HOME`, `XDG_CONFIG_HOME`, and `XDG_CACHE_HOME`.

Use a fresh hermetic environment root for each verification run by default. Do not reuse the same `CKD_HOME` across retries unless you are explicitly debugging state carry-over.

## Fixture model

- `CKD_HOME` moves the canonical ckd state tree: `run`, `logs`, `store`, `cache`, `trust`, `apps`, desktop config, desktop tabs, secrets, and MCP discovery.
- `HOME` is still relevant for APIs that are intentionally outside `.ckd/`, such as login keychains or default XDG expansion.
- `XDG_CONFIG_HOME` and `XDG_CACHE_HOME` isolate canonical auth metadata and cache roots that are not stored under `.ckd/`.

## Fast path

Use [scripts/ato-test-shell.sh](../../scripts/ato-test-shell.sh) to enter an isolated shell:

```bash
./scripts/ato-test-shell.sh
```

Each invocation creates a new `.tmp/ato-test-shell/env.XXXXXX` root by default.
To reuse an existing hermetic root intentionally, set both `CKD_TEST_REUSE_ENV_ROOT=1` and `CKD_TEST_ENV_ROOT=<existing-root>`.

Run a single command in isolation:

```bash
./scripts/ato-test-shell.sh --print-env ./target/debug/ato run .tmp/getting-started/static.capsule --no-open
```

## MCP verification

Desktop and MCP must share the same `CKD_HOME`.

Preferred flow: open one fresh hermetic shell and run both commands inside it.

```bash
./scripts/ato-test-shell.sh --print-env

CKD_HOME="$CKD_HOME" cargo run --manifest-path apps/desktop/Cargo.toml --bin ato-desktop
CKD_HOME="$CKD_HOME" cargo run --manifest-path apps/desktop/Cargo.toml --bin ato-desktop-mcp
```

If you need separate command invocations, allocate one fresh root first and then opt into reuse for that single verification run:

```bash
env_root="$(./scripts/ato-test-shell.sh --print-env true | sed -n 's/^CKD_TEST_ENV_ROOT=//p')"

CKD_TEST_REUSE_ENV_ROOT=1 CKD_TEST_ENV_ROOT="$env_root" \
	./scripts/ato-test-shell.sh cargo run --manifest-path apps/desktop/Cargo.toml --bin ato-desktop

CKD_TEST_REUSE_ENV_ROOT=1 CKD_TEST_ENV_ROOT="$env_root" \
	./scripts/ato-test-shell.sh cargo run --manifest-path apps/desktop/Cargo.toml --bin ato-desktop-mcp
```

Do not call `./scripts/ato-test-shell.sh` twice without the explicit reuse flags above; each invocation creates a different fresh root by default.

The discovery socket and `ato-desktop-current.json` will be created under `$CKD_HOME/run/`, not the developer's real `~/.ckd/run/`.

## Manual suite

Every script under [tests/manual](../../tests/manual) sources [tests/manual/config.sh](../../tests/manual/config.sh).
That helper now creates a fresh per-suite environment root by default and exports:

- `CKD_HOME`
- `HOME`
- `XDG_CONFIG_HOME`
- `XDG_CACHE_HOME`

Set `CKD_TEST_HERMETIC=0` only if you intentionally need to run against your real local state.
Set `CKD_TEST_REUSE_ENV_ROOT=1` only if you intentionally need to rerun against the same hermetic root.

## Guard

The former `scripts/check-ato-home-paths.sh` guard is absent from this checkout.
Do not report that guard as executed. Review direct `HOME -> .ckd` path
derivations against the current environment-root implementation.
