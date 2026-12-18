# Retiring the `ato` name

Decided 2026-12-18. The runtime and CLI are **CKD**. The hosted service is
**OpenExplore**. Ato, Inc. is the company, and `ato.run` is its site.

## Rules

1. Every name that starts with `ato` goes away. Nothing keeps working under the
   old name: there are no aliases, no fallbacks and no dual reads.
2. A name that belongs to an app, a Capsule or the runtime becomes `ckd`.
   Examples are a format id, a project file, the CLI, an environment variable
   the runtime reads, a header between runtime parts, and a path inside an app.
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

## What changes in this repository

| Old | New |
| --- | --- |
| `ato` executable | `ckd` |
| `ato-object-graph-upload`, `ato-activity-mcp`, `ato-formation-session-mcp`, `ato-runtime-validator`, `ato-portable-validator` | `ckd-…` |
| format and schema ids `ato.<name>/<n>`, `ato.<name>@<n>` | `ckd.<name>/<n>`, `ckd.<name>@<n>` |
| `ato.data.json`, `ato.data.toml`, `ato.operations.yaml`, `ato.lock.json`, `ato.oci.lock.json`, `ato.presentation.json` | `ckd.…` |
| environment variables `ATO_*` | `CKD_*` |
| headers `x-ato-*` | `x-ckd-*` |
| directory `.ato` (per user and per project) | `.ckd` |
| in-app path `/__ato`, globals `window.__ato*` | `/__ckd`, `window.__ckd*` |
| `ato-local://`, `ato-asset://`, `ato-asset-alias://`, `ato-sandbox://`, `ato-remote://` | `ckd-…://` |
| default hosts `api.ato.run`, `staging.api.ato.run`, `app.ato.run` | `api.openexplore.app`, `stg-api.openexplore.app`, `openexplore.app` |

[`ckd-rename-table.tsv`](ckd-rename-table.tsv) lists every name found in this
repository and its status:

- `rename` means it changes now.
- `later` means it changes with a later step.

Past records are left as they were. That covers changelog entries, archived
RFCs and the docs-audit baseline.

## Changes that ship together

The new names only work end to end once every part that speaks them is
updated. These parts have to be released together:

- **The OpenExplore API and web app** accept only the new format ids, headers,
  URI schemes and paths. Stored records that carry old format ids are migrated.
- **The installer** (`openexplore.app/install.sh`) installs `ckd` from the new
  release.
- **The Homebrew formula** installs `ckd`.
- **Published Capsules** are re-packed and re-verified with the new ids,
  including the ones from outside publishers.
- **Runner hosts** move `~/.ato` to `~/.ckd` and `ATO_*` to `CKD_*` in their
  environment files. Their server-side binaries are renamed in the same step.

On a machine that used an earlier release, the new CLI starts from an empty
`~/.ckd`. Installed apps and the sign-in have to be set up again.
