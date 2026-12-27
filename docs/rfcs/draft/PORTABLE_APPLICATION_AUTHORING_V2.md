# Portable Application Authoring v2

Status: draft implementation contract  
Date: 2026-09-17

## Decision

`schema = "ckd.capsule/2"` is a new, strict authoring grammar for compiling a
portable Application directly from a source directory. It does not reinterpret
`ckd.capsule/1`, and it does not change any existing v1, wire v2, or wire v3
digest. The compiler produces the existing canonical `BoundContract`,
`ApplicationV2`, `BoundDerivation`, and portable tree objects; it does not add
a second implementation of Contract identity.

An earlier design draft used the integer discriminator `schema = 2`. The
implemented contract uses the namespaced string above so the grammar is
unambiguous beside `ckd.capsule/1`. Readers must reject unknown or mismatched
discriminators instead of falling back to either grammar.

## v0 boundary

The supported shape is deliberately bounded:

- one Application Surface on the logical `app.http` Port;
- exactly one immutable `ckd.workspace@1` input at `.`;
- one to sixteen explicit process or OCI Derivations;
- one serving step and one HTTP Port per Derivation;
- one or more HTTP GET observations combined with `mode = "all"`;
- optional declared Bindings and at most one declared writable filesystem
  state;
- `effects.default = "pure"`, unless a tcp-egress Binding or an
  [outside host](#outside-hosts) needs confirmation.

This is not a claim of arbitrary-language dependency resolution or a general
distributed Application graph. Process routes require a declared Python
runtime. OCI routes require a digest-pinned image and a supported Linux
platform. Runtime availability remains admission state, not bundle validity.
OCI authoring may set `oci.workspace_mount` to an absolute, traversal-free
guest path when an image owns `/app`. Omitting it preserves the original
read-only `/app` workspace mount. A single-container OCI route may also set
`oci.working_dir` (absolute, traversal-free) when the image's own working
directory is not `/app`; omitting it keeps `/app` and existing DerivationRefs.
The working directory and the workspace mount target are independent. Service
groups do not model a working directory and still run in `/app`. Both keys are
realization instructions and therefore part of D, not K.

Every image VOLUME must have a declared mount at exactly its path (the
workspace mount, a declared `[[state]]` slot, or the `/tmp` tmpfs); a mount
above or below the VOLUME path does not count, because Docker creates the
anonymous volume unless a mount has that exact destination. Otherwise the
Adapter refuses the launch before creating a container
(`oci_volume_unauthorized`) instead of letting Docker create an anonymous
writable volume outside the read-only root.

## Identity

The compiler excludes `capsule.toml` and author-facing Derivation labels from
the immutable workspace and semantic objects. A label is only how a human
selects a route during authoring. Renaming it therefore changes neither K nor
D. Changing argv, runtime constraints, environment, Port, workspace content,
or another realization instruction changes the affected D. Changing an HTTP
expectation changes K.

The output is deterministic. The same source bytes and semantic declarations
produce the same `.capsule` bytes, ContractRef, and sorted DerivationRefs.

## Grammar example

```toml
schema = "ckd.capsule/2"

[application]
title = "Example"
surface_path = "/"

[[input]]
id = "workspace"
use = "ckd.workspace@1"
path = "."

[contract]
mode = "all"

[[contract.observation]]
id = "root"
use = "ckd.contract.http@1"
port = "app.http"
method = "GET"
path = "/"
status = 200
body_digest = "sha256:0000000000000000000000000000000000000000000000000000000000000000"

[[derivation]]
id = "python-312-a"
use = "ckd.process@1"
runtimes = { python = "3.12" }
argv = ["python3", "app.py"]
cwd = "."
env = { MODE = "a" }
guest_port = 8000

[[derivation]]
id = "python-312-b"
use = "ckd.process@1"
runtimes = { python = "3.12" }
argv = ["python3", "app.py"]
cwd = "."
env = { MODE = "b" }
guest_port = 8000

[effects]
default = "pure"
```

Unknown fields, duplicate IDs, unsupported protocols, unpinned OCI images,
invalid paths, and invalid digests fail before bundle generation.

## Outside hosts

A route lists the hosts it uses outside the app. There are two tables, because
the page in the browser and the app's own program are different things:

| Table | Who uses the host | Fields |
|---|---|---|
| `[[derivation.page]]` | The page in the browser | `use`: `style` (load a stylesheet), `font` (load a font) or `connect` (`fetch`, XHR, beacon, event stream); `host`. Always https on port 443 |
| `[[derivation.network]]` | The app's own program | `phase`: `dependencies`, `build` or `runtime`; `host`; `port` 80 or 443 |

Write them below their `[[derivation]]`. This page uses Google Fonts:

```toml
[[derivation]]
id = "web"
use = "ckd.browser@1"
runtimes = {}
entry = "index.html"

[[derivation.page]]
use = "style"
host = "fonts.googleapis.com"

[[derivation.page]]
use = "font"
host = "fonts.gstatic.com"
```

`ckd.capsule/1` writes the same rows as `[[requirements.page]]` and
`[[requirements.network]]`.

- A host is one exact public name in lower case. Wildcards, IP addresses in any
  notation (also `127.1` or `0x7f.0.0.1`), invalid `xn--` names, single-word
  names, `.local` and `.localhost` are refused, and so are repeated rows. The
  platform's own domains (`openexplore.app`, `ato.run`, `atousercontent.com` and
  names below them) are refused in both tables of `ckd.capsule/2` and in
  `requirements.page`. `ckd.capsule/1` checks only the plain notation of an
  address in `requirements.network`, and does not check `xn--` names.
- A `connect` row or a `runtime` network row can send out what the user enters,
  so `ckd.capsule/2` requires `effects.default = "requires-confirmation"` (or
  `"non-repeatable"`). Stylesheets, fonts and build steps stay `pure`. With
  several routes, that value is sealed only into those that declare such a row;
  the others are sealed as `pure`. A tcp-egress Binding applies to all of them.
- A static-web route runs no program and takes no `runtime` row. A native route
  takes no page rows, because the platform does not serve its page.
- The rows are part of D, not of K: changing one changes the DerivationRef and
  leaves the ContractRef alone. A route without them keeps the ref it had.
- For a static app the page rows are also sealed into the site manifest as
  `security.connect_src`, `security.style_src` and `security.font_src`. The last
  two are omitted when empty, so manifests without them keep their digest.

A row is a request, not a grant. It never opens a host to the program, and the
control plane decides which hosts an app offered to others may use.

What runs today: a static app whose only requirements are `style` and `font`
rows is formed, and its packed bundle runs with `ckd run`, without a further
authorization. An ordinary Formation and `ckd run` refuse every other row you
write here: `connect`, `network`, and any row of a process route. Accepting the
listed permissions does not change that. (The fixed build hosts of a native
source route are separate; `ckd run` asks about them.) `ckd pack` refuses a
static, process or single OCI route with `connect` or `runtime` rows, because
the portable profile admits only `pure` ones there.

The local server of `ckd run` does not apply the sealed page policy. That is the
job of the host that serves the published app.

## CLI

`ckd pack [SOURCE] --output application.capsule` compiles this grammar. The
command reports the transport SHA-256, ContractRef, and every DerivationRef.
Execution remains a separate explicit operation:

```text
ckd run application.capsule --derivation sha256:... --no-open
```

When more than one D exists, neither CLI nor Hosted execution may silently
choose the first candidate.
