# Changelog

All notable changes to `ckd` are documented in this file.

`ckd` is the CLI that was `ato` (the `ato-cli` package). It starts its own
version line at 0.1.0 and succeeds ato-cli 0.9.x: ckd 0.1.0 replaces every
ato-cli release even though its number is lower. The ato-cli history (0.9.x
and earlier) is kept as it was in [CHANGELOG-ato-cli.md](CHANGELOG-ato-cli.md).

## [0.1.0] - Unreleased

### Changed (breaking)

- The CLI is its own package, `ckd`, versioned from 0.1.0.
  - Release archives are `ckd-<target>.tar.xz` (`.zip` on Windows), the shell
    installer is `ckd-installer.sh`, the Windows installer is
    `ckd-x86_64-pc-windows-msvc.msi`, and the Homebrew formula is `ckd` in the
    `ato-run/ato` tap.
  - The `ckd` MSI is a different product from the ato-cli MSI. It installs
    beside an old ato-cli install instead of being refused as a downgrade.
  - Release lookups take only releases that carry `ckd-<target>` archives, so
    the old ato-cli v0.9.x releases are never treated as newer versions of
    ckd. A stable ckd release is marked as GitHub's latest release.
- The `ato` name is retired; there are no compatibility aliases.
  - The CLI executable is `ckd` (the `ato` executable is gone), and so are
    `ckd-object-graph-upload`, `ckd-activity-mcp`, `ckd-formation-session-mcp`,
    `ckd-runtime-validator` and `ckd-portable-validator`.
  - Format identifiers and schema ids `ato.*` are now `ckd.*`
    (for example `ckd.contract/…`, `ckd.capsule/2`), and so are the project
    files (`ckd.data.json`, `ckd.operations.yaml`, `ckd.lock.json`, …).
  - Environment variables `ATO_*` are now `CKD_*`; headers `x-ato-*` are
    `x-ckd-*`.
  - The per-user and per-project directory `.ato` is now `.ckd`.
  - The runtime API that app code calls keeps its `ato` name for now: the
    in-app path `/__ato` and the `__ato*` page globals, the URI schemes
    `ato-local://`, `ato-asset://`, `ato-asset-alias://`, `ato-sandbox://`
    and `ato-remote://`, the `x-ato-state-token` header, and the environment
    variables an app process receives (`ATO_ENDPOINT_<NAME>_PORT`,
    `ATO_STATE_PATH_<KEY>`, `ATO_INPUT_PATH_<ID>`, `ATO_BINDING_<ID>`,
    `ATO_OUTPUT_DIR`, `ATO_INPUT_ASSETS_DIR`, `ATO_DATA_DIR`,
    `ATO_NATIVE_PORT`, `ATO_RUNTIME_DIR`). Authored variables may not start
    with `ATO_` or `CKD_`.
  - Default service hosts moved to `api.openexplore.app` and
    `openexplore.app`.
  See `docs/ckd-rename.md`.
