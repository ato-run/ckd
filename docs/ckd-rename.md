# Retiring the `ato` name

Decided 2026-12-18. The runtime and CLI are **CKD**. The hosted service is
**OpenExplore**. Ato, Inc. is the company, and `ato.run` is its site.

## Rules

1. Every name that starts with `ato` goes away, except the app-facing runtime
   API in rule 6. Nothing keeps working under an old name: there are no
   aliases, no fallbacks and no dual reads.
2. A name that belongs to an app, a Capsule or the runtime becomes `ckd`.
   Examples are a format id, a project file, the CLI, an environment variable
   the runtime reads, and a header between runtime parts.
3. A name that belongs to the hosted service becomes `openexplore`. Examples
   are a session cookie and an MCP token prefix. Those live in the service, not
   in this repository.
4. Names nobody outside the project sees are renamed later. Examples are crate
   and package names (`ato-cli`, `ato_*`), repository names, server-side
   binaries and their service units, container and image labels (`ato.dev/*`,
   `org.ato.*`, `io.ato.*`), internal scripts and agent skills.
5. These stay as they are: `ato.run` and identifiers derived from it (such as
   the `run.ato.*` bundle identifiers), `atousercontent.com`, Ato, Inc., the
   `.capsule` file format, and host names in test certificates.
6. For now, the runtime API that app code calls keeps its `ato` name, so
   publishers do not have to change their app's source. These names are:
   - the app-page namespace `__ato`: globals such as `window.__atoInstanceState`,
     DOM ids, document events, and the in-app HTTP path `/__ato/...`;
   - the URI schemes `ato-local://`, `ato-asset://`, `ato-asset-alias://`,
     `ato-sandbox://` and `ato-remote://`;
   - the header `x-ato-state-token` on the in-app endpoint
     `/__ato/instance-state/local-storage`;
   - the environment variables the runtime sets for an app process:
     `ATO_ENDPOINT_<NAME>_PORT`, `ATO_STATE_PATH_<KEY>`,
     `ATO_INPUT_PATH_<ID>`, `ATO_BINDING_<ID>`, `ATO_OUTPUT_DIR`,
     `ATO_INPUT_ASSETS_DIR`, `ATO_DATA_DIR`, `ATO_NATIVE_PORT` and
     `ATO_RUNTIME_DIR`.

   Authored variables may not start with `ATO_` or `CKD_`: both prefixes
   belong to the runtime. Files a developer writes, such as
   `ckd.operations.yaml`, and format ids still use `ckd`.

## What changes in this repository

| Old | New |
| --- | --- |
| `ato` executable | `ckd` |
| `ato-object-graph-upload`, `ato-activity-mcp`, `ato-formation-session-mcp`, `ato-runtime-validator`, `ato-portable-validator` | `ckd-…` |
| format and schema ids `ato.<name>/<n>`, `ato.<name>@<n>` | `ckd.<name>/<n>`, `ckd.<name>@<n>` |
| `ato.data.json`, `ato.data.toml`, `ato.operations.yaml`, `ato.lock.json`, `ato.oci.lock.json`, `ato.presentation.json` | `ckd.…` |
| environment variables `ATO_*`, except those an app process receives (rule 6) | `CKD_*` |
| headers `x-ato-*`, except `x-ato-state-token` | `x-ckd-*` |
| directory `.ato` (per user and per project) | `.ckd` |
| default hosts `api.ato.run`, `staging.api.ato.run`, `app.ato.run` | `api.openexplore.app`, `stg-api.openexplore.app`, `openexplore.app` |

[`ckd-rename-table.tsv`](ckd-rename-table.tsv) lists every name found in this
repository and its status:

- `rename` means it changes now.
- `later` means it changes with a later step.
- `keep` means it stays for now (rule 6).

Past records are left as they were. That covers changelog entries, archived
RFCs and the docs-audit baseline.

## Changes that ship together

The new names only work end to end once every part that speaks them is
updated. These parts have to be released together:

- **The OpenExplore API and web app** accept only the new format ids and
  headers. They keep the app-facing names in rule 6. Stored records that carry
  old format ids are migrated.
- **The installer** (`openexplore.app/install.sh`) installs `ckd` from the new
  release.
- **The Homebrew formula** installs `ckd`.
- **Published Capsules** are re-packed and re-verified with the new ids,
  including the ones from outside publishers. App source that uses the names
  in rule 6 does not change.
- **Runner hosts** move `~/.ato` to `~/.ckd` and `ATO_*` to `CKD_*` in their
  environment files. Their server-side binaries are renamed in the same step.

On a machine that used an earlier release, the new CLI starts from an empty
`~/.ckd`. Installed apps and the sign-in have to be set up again.
