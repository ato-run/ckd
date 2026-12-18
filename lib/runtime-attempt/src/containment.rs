//! Operator-selected containment boundary for a Formation worker.
//!
//! The default boundary is Landlock on top of bubblewrap namespaces. When the
//! operator runs the worker in a disposable, one-job-per-container host, they
//! may opt into using that outer container as the isolation boundary and let
//! the worker run under bubblewrap namespaces alone. The choice is explicit:
//! `--containment-boundary disposable-container` on the worker, carried into
//! each process launch policy as `SandboxPolicy::landlock_optional`.
//!
//! Nothing here selects the mode by itself. Without the flag the default is
//! `None`, which keeps today's fail-closed behaviour.

use std::sync::OnceLock;

use anyhow::{Result, bail};

/// The capability key a Runtime advertises for build and process containment.
pub const CAPABILITY_KEY: &str = "formation.containment";
/// Bubblewrap namespaces with Landlock on top.
pub const BWRAP_LANDLOCK: &str = "bwrap+landlock";
/// Bubblewrap namespaces under an externally managed disposable container.
pub const BWRAP_DISPOSABLE_CONTAINER: &str = "bwrap+disposable-container";

/// How this worker was told to contain work.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ContainmentBoundary {
    /// Fail closed exactly as before: a missing Landlock application refuses.
    #[default]
    None,
    /// The disposable container is the outer boundary; namespace-only is allowed.
    DisposableContainer,
}

impl ContainmentBoundary {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "none" => Some(Self::None),
            "disposable-container" => Some(Self::DisposableContainer),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::DisposableContainer => "disposable-container",
        }
    }
}

static ACTIVE: OnceLock<ContainmentBoundary> = OnceLock::new();

/// Select the process-wide boundary. Call once, before serving work.
pub fn enable(boundary: ContainmentBoundary) -> Result<()> {
    if boundary == ContainmentBoundary::DisposableContainer && !cfg!(target_os = "linux") {
        bail!("the disposable-container containment boundary is only available on Linux");
    }
    match ACTIVE.set(boundary) {
        Ok(()) => Ok(()),
        Err(_) if ACTIVE.get() == Some(&boundary) => Ok(()),
        Err(_) => bail!("the containment boundary was already enabled with a different mode"),
    }
}

/// The boundary this process runs under. Defaults to `None`.
pub fn active() -> ContainmentBoundary {
    ACTIVE.get().copied().unwrap_or_default()
}

/// Whether a process launch policy should permit namespace-only containment.
pub fn landlock_optional() -> bool {
    active() == ContainmentBoundary::DisposableContainer
}

/// Whether Landlock can enforce the filesystem and TCP rules this Runtime needs.
///
/// The process policy denies network access and therefore asks Landlock for
/// TCP restrictions too (ABI V4). `is_sandbox_supported` is the platform
/// primitive, and `linux_tcp_sandbox_available` is the strict existing probe
/// in `ato-sandbox` for that combination: it fails on a kernel that lacks
/// Landlock rather than reporting a best-effort filesystem ruleset as
/// supported. It is not inferred from the bubblewrap probe.
pub fn landlock_available() -> bool {
    ato_sandbox::is_sandbox_supported() && ato_sandbox::linux_tcp_sandbox_available()
}

/// The containment capability this Runtime advertises.
///
/// Without the disposable-container opt-in the label is exactly what it was
/// before: bubblewrap alone still advertises `bwrap+landlock`, because the
/// default launch path remains fail-closed when Landlock cannot be applied.
pub fn containment_capability(
    bubblewrap: bool,
    landlock: bool,
    boundary: ContainmentBoundary,
) -> &'static str {
    if !bubblewrap {
        return "none";
    }
    if boundary == ContainmentBoundary::DisposableContainer && !landlock {
        return BWRAP_DISPOSABLE_CONTAINER;
    }
    BWRAP_LANDLOCK
}

/// The capability label for this host, using the real probes.
pub fn formation_containment_label() -> &'static str {
    containment_capability(
        ato_sandbox::bubblewrap_containment_available(),
        landlock_available(),
        active(),
    )
}

/// Whether an advertised capability admits a process lane under this boundary.
///
/// `bwrap+landlock` is accepted as before. `bwrap+disposable-container` is
/// accepted only while this worker actually runs in that opted-in mode.
pub fn process_containment_accepted(
    advertised: Option<&str>,
    boundary: ContainmentBoundary,
) -> bool {
    match advertised {
        Some(BWRAP_LANDLOCK) => true,
        Some(BWRAP_DISPOSABLE_CONTAINER) => boundary == ContainmentBoundary::DisposableContainer,
        _ => false,
    }
}

/// What the attempt evidence records for a process realization.
///
/// Default behaviour stays `bwrap+landlock`. When the worker is opted into the
/// disposable container boundary and Landlock is unavailable, the record names
/// the containment that actually applies.
pub fn realization_containment_for(boundary: ContainmentBoundary, landlock: bool) -> &'static str {
    if boundary == ContainmentBoundary::DisposableContainer && !landlock {
        BWRAP_DISPOSABLE_CONTAINER
    } else {
        BWRAP_LANDLOCK
    }
}

pub fn realization_containment() -> &'static str {
    realization_containment_for(active(), landlock_available())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boundary_names_parse_exactly() {
        assert_eq!(
            ContainmentBoundary::parse("none"),
            Some(ContainmentBoundary::None)
        );
        assert_eq!(
            ContainmentBoundary::parse("disposable-container"),
            Some(ContainmentBoundary::DisposableContainer)
        );
        for bad in ["", "disposable", "bwrap+landlock", "DISPOSABLE-CONTAINER"] {
            assert!(ContainmentBoundary::parse(bad).is_none(), "{bad:?}");
        }
        assert_eq!(ContainmentBoundary::default(), ContainmentBoundary::None);
    }

    #[test]
    fn capability_is_only_downgraded_when_the_operator_opted_in() {
        use ContainmentBoundary::{DisposableContainer, None as DefaultBoundary};
        assert_eq!(
            containment_capability(false, false, DefaultBoundary),
            "none"
        );
        assert_eq!(
            containment_capability(false, false, DisposableContainer),
            "none"
        );
        assert_eq!(
            containment_capability(true, false, DefaultBoundary),
            BWRAP_LANDLOCK,
            "without the opt-in the old label stays, and launches stay fail-closed"
        );
        assert_eq!(
            containment_capability(true, true, DefaultBoundary),
            BWRAP_LANDLOCK
        );
        assert_eq!(
            containment_capability(true, false, DisposableContainer),
            BWRAP_DISPOSABLE_CONTAINER
        );
        assert_eq!(
            containment_capability(true, true, DisposableContainer),
            BWRAP_LANDLOCK,
            "Landlock available means the stronger boundary is advertised"
        );
    }

    #[test]
    fn disposable_capability_is_accepted_only_in_the_opted_in_mode() {
        use ContainmentBoundary::{DisposableContainer, None as DefaultBoundary};
        assert!(process_containment_accepted(
            Some(BWRAP_LANDLOCK),
            DefaultBoundary
        ));
        assert!(process_containment_accepted(
            Some(BWRAP_LANDLOCK),
            DisposableContainer
        ));
        assert!(!process_containment_accepted(
            Some(BWRAP_DISPOSABLE_CONTAINER),
            DefaultBoundary
        ));
        assert!(process_containment_accepted(
            Some(BWRAP_DISPOSABLE_CONTAINER),
            DisposableContainer
        ));
        for missing in [None, Some("none"), Some("bwrap")] {
            assert!(!process_containment_accepted(missing, DefaultBoundary));
            assert!(!process_containment_accepted(missing, DisposableContainer));
        }
    }

    #[test]
    fn realization_evidence_names_the_disposable_boundary_only_in_that_mode() {
        use ContainmentBoundary::{DisposableContainer, None as DefaultBoundary};
        assert_eq!(
            realization_containment_for(DefaultBoundary, false),
            BWRAP_LANDLOCK
        );
        assert_eq!(
            realization_containment_for(DisposableContainer, false),
            BWRAP_DISPOSABLE_CONTAINER
        );
        assert_eq!(
            realization_containment_for(DisposableContainer, true),
            BWRAP_LANDLOCK
        );
    }
}
