# Formation disposable container boundary

Status: Draft

## Motivation

Staging needs to run ordinary Formation build jobs inside a disposable Linux
container that holds one job and is discarded afterwards. The Cloudflare staging
container's kernel does not provide Landlock (a probe returned ENOSYS). Today a
worker refuses process and build containment when Landlock cannot enforce the
policy, so no ordinary build runs there. The owner decision is that, when
Landlock is unavailable, the disposable container itself is the outer isolation
boundary and workloads may run under bubblewrap namespaces only.

This is an explicit operator opt-in. The default path stays fail-closed exactly
as it is today.

## Operator opt-in

The worker accepts:

    ato-formation-worker serve --containment-boundary disposable-container

The default is `none`. The one-shot form accepts the same flag. The value is
parsed by the worker only, and on non-Linux hosts `disposable-container` is
refused. The bubblewrap capability probe is still required; without usable
namespaces the worker still refuses to serve.

The selected mode is process-wide for that worker. The process-launch
`SandboxPolicy` serializes it as `landlock_optional: true`; the field has
`#[serde(default)]` and defaults to `false`, so policy files written before the
field existed keep today's meaning and today's failures. Only process-launch
policies carry the opt-in. Build-step policies already set `allow_network:
true` (network denial comes from bubblewrap's network namespace), so they
already tolerate namespace-only.

## What is contained without Landlock

Bubblewrap still gives the workload:

- A mount namespace containing only the explicitly bound paths: the workspace
  read-only at `/app`, declared writable state or cache mounts, the resolved
  toolchain roots, read-only system paths, `/proc`, `/dev`, and a tmpfs at
  `/tmp`. Build source is read-only at `/src`, writable only at `/app`.
  Sensitive host paths are overlaid with empty tmpfs mounts.
- PID, IPC, UTS, user and mount namespaces from `--unshare-all`, plus
  `--die-with-parent` and a new session. A workload cannot see or signal host
  processes or reach host paths outside those mounts.
- Build steps start from `--clearenv` with an allowlisted environment, so the
  worker's ambient credentials are not inherited. Process launches are spawned
  with a cleared environment plus an explicit base environment and their
  resolved guest environment through the shim.
- Network namespaces for steps or launches that do not request `--share-net`;
  this isolation does not depend on Landlock.

Without Landlock, this is **not** contained:

- There is no kernel-enforced file, execute or TCP ruleset. Filesystem exposure
  is whatever bubblewrap's mounts expose; a missing or wrong bind is not caught
  by a second layer. Landlock's TCP bind and connect restrictions are absent.
- Ordinary process candidates, including HTTP apps, are launched with
  `--share-net` under the current Runner topology, so an app can open outbound
  connections and reach the host network. Build steps whose network policy is
  `dependency_resolution` also use `--share-net` and can already open outbound
  connections today; that is not new. Build steps with denied network stay in
  an unshared network namespace.
- A kernel or container escape is outside bubblewrap. Isolation between jobs
  now depends on the outer container being genuinely single-job and discarded.
  Untrusted workloads must not share that container with another job, the
  control-plane credentials, or sensitive host mounts.

## Why one-job-per-container is part of the boundary

Because there is no per-process LSM or TCP isolation, the container is the
security boundary. That only holds if a container never handles a second job:
no cache, process, socket or credential from one job may be inherited by the
next. The worker must therefore stop claiming and the operator must destroy the
container after one job.

`serve --max-jobs <n>` stops claiming after n jobs, then exits 0 once the last
job has finished and its result has been reported. `serve --exit-when-idle`
exits 0 when a poll returns no job, so a container that receives no work can
exit cleanly. Both default to off, preserving today's infinite loop. Exit codes
74 (rollback required/quarantined) and 75 (drained or stopped) keep their
existing meanings.

## Detection and honest recording

Landlock availability uses the existing `ato-sandbox` platform primitive
`is_sandbox_supported()` together with the strict `linux_tcp_sandbox_available()`
probe, which tests filesystem and TCP restrictions together. It is not inferred
from the bubblewrap probe. This matters because the process policy denies
network and needs those TCP rules.

When the mode is on, bubblewrap is available, and Landlock is unavailable, the
worker advertises `formation.containment = bwrap+disposable-container` instead
of `bwrap+landlock`. Without the mode, the advertised value and all acceptance
behaviour are unchanged. The realizer accepts `bwrap+disposable-container` for
build and process lanes only while the worker runs in that mode. Attempt records
that need a durable containment field use the existing
`RealizationEvidence.containment`: it records `bwrap+disposable-container` when
that is the effective boundary, and `bwrap+landlock` otherwise. The capability
label is admission input; the evidence field is what survives in the attempt
record. Planner/search containment requirements also accept both labels; the
worker's realizer remains the gate that enforces the opt-in before a process
lane runs.

In the in-sandbox shim, when Landlock is not fully enforced, errors, or is
unsupported and `landlock_optional` is true, it prints one stderr line saying
the launch is namespace-only under a disposable container boundary and
continues to exec. With the opt-in off, the existing errors and namespace-only
notices remain byte-for-byte and the launch still refuses when required network
isolation could not be applied.
