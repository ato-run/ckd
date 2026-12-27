# ADR-045 — Building unreviewed sources with registry access only

**Status**: proposed
**Context**: ADR-018 (lane 2), ADR-036 (scoped gates)

## Decision

`policy.network` gets a third value, `registry_only`. It is for a source nobody
reviewed. `denied` and `dependency_resolution` keep their behaviour and digests.

| Step | Network |
|---|---|
| Platform provisioning (Node, pnpm, Yarn, Python) | `nodejs.org`, `registry.npmjs.org`, `github.com`, `release-assets.githubusercontent.com` |
| Steps that install dependencies | `registry.npmjs.org`, `registry.yarnpkg.com`, `pypi.org`, `files.pythonhosted.org` |
| Install scripts, build script, verification | none |

The lists are in `lib/formation/src/registry.rs`. A step with this network has
no interface. Its proxy address leads through an owner-only Unix socket to a
netd CONNECT gate in the worker (`apps/formation-worker/src/registry_gateway.rs`),
the mechanism exploration already uses. The gate:

- allows only CONNECT, only a listed name, only port 443;
- resolves the name itself and refuses private, link-local and metadata
  addresses, whatever the name resolves to;
- checks that the TLS ClientHello asks for the CONNECT target, because many
  sites share an address with a registry. A hello with an encrypted server name
  is refused;
- carries 16 tunnels at a time per stage, ends a tunnel after 10 idle seconds,
  and transfers at most 1 GiB per build. The build's 15 minutes apply as before.

TLS is end to end. The gate decrypts nothing.

A provisioning step runs without the source, the workspace and the build cache:
its home and working directory are its own empty `/tmp`. Its command is the
platform's, but `curl`, npm and Yarn read settings from those directories, and
`.yarnrc`, `.yarnrc.yml` and `.npmrc` can name a file to execute. With the
source in place, an unreviewed one would get the wider host list and write
access to the toolchains. All a source decides here is which version is
installed: Node and Python from the worker's list, pnpm and Yarn by an exact
version that is checked before it is written into the command.

## Rules before anything runs

- An unknown policy value is refused (`network_policy_unsupported`).
- `publish_enabled` with `registry_only` is refused, as with
  `dependency_resolution`.
- A server app is refused unless the job asks for `process_workspace`
  (`formation_output_not_admitted`). If it is asked for, its verification run
  has no network either.
- A lockfile that names a Git repository, plain HTTP or another host is refused
  (`dependency_host_not_allowed`), and so is an npm, pnpm or Yarn 1 entry
  without a checksum (`dependency_integrity_missing`). This check exists for the
  message; the gate enforces the host rule.

## Install scripts

The install runs without them, because it has a network. Afterwards, in a
second step with no network, npm packages get theirs one by one, and the app's
own `install`, `prepublish` and `prepare` scripts run (with pnpm and Yarn, only
the app's own). A failing script does not fail the build; the build script
decides whether it was needed. This step has at most 3 minutes.

Packages that ship their binaries on npm work. Packages that download one from
elsewhere, or compile one, do not: the build then ends as
`build_script_failed`.

## What it does not promise

- A registry serves whatever was published there. The build output of a
  malicious package is as untrusted as before.
- An authored step that asks for the network runs the author's command with it.
  It can send data to the listed hosts. There is no secret in a build to send.
- Node and Python downloads are still not compared with a pinned checksum.
- What a client says inside the TLS session, such as its HTTP Host header or
  method, is not visible to the gate.
