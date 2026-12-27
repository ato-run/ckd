use ato_formation::{
    authoring::{BindingContext, bind},
    capsule_toml::parse_capsule_toml,
    exploration::FormationConfig,
    requirements::{
        ExecutionPhase, ExecutionRequirements, NetworkRequirement, PageRequirement, PageUse,
    },
};

fn endpoint(phase: ExecutionPhase, host: &str) -> NetworkRequirement {
    NetworkRequirement {
        phase,
        host: host.into(),
        port: 443,
    }
}

#[test]
fn max_rounds_defaults_to_three_and_rejects_nonpositive_or_fractional_values() {
    assert_eq!(
        serde_json::from_str::<FormationConfig>("{}")
            .unwrap()
            .max_rounds
            .get(),
        3
    );
    for value in ["0", "-1", "1.5", "\"3\"", "4294967296"] {
        assert!(
            serde_json::from_str::<FormationConfig>(&format!("{{\"max_rounds\":{value}}}"))
                .is_err()
        );
    }
    assert_eq!(
        serde_json::from_str::<FormationConfig>("{\"max_rounds\":5}")
            .unwrap()
            .max_rounds
            .get(),
        5
    );
}

#[test]
fn authority_ceiling_is_exact_and_phase_scoped() {
    let ceiling = ExecutionRequirements {
        startup: None,
        network: vec![endpoint(ExecutionPhase::Dependencies, "pypi.org")],
        authority: vec![],
        host: None,
        page: vec![],
    };
    assert!(ceiling.within(&ceiling).is_ok());
    let runtime = ExecutionRequirements {
        startup: None,
        network: vec![endpoint(ExecutionPhase::Runtime, "pypi.org")],
        authority: vec![],
        host: None,
        page: vec![],
    };
    assert_eq!(
        runtime.within(&ceiling).unwrap_err().0,
        "exploration_authority_exceeded"
    );
}

#[test]
fn requirements_change_derivation_digest_without_changing_frozen_contract() {
    let draft = parse_capsule_toml(include_str!("fixtures/proposal-python.toml")).unwrap();
    let (k, mut d) = bind(
        &draft,
        &BindingContext {
            source_closure_ref: &format!("sha256:{}", "a".repeat(64)),
        },
    )
    .unwrap();
    let original_d = d.derivation_ref().unwrap();
    let original_k = k.contract_ref().unwrap();
    assert!(
        serde_json::to_value(&d)
            .unwrap()
            .get("requirements")
            .is_none()
    );
    d.requirements
        .network
        .push(endpoint(ExecutionPhase::Dependencies, "pypi.org"));
    assert_ne!(d.derivation_ref().unwrap(), original_d);
    assert_eq!(k.contract_ref().unwrap(), original_k);
    let dependency_digest = d.derivation_ref().unwrap();
    d.requirements.network[0].phase = ExecutionPhase::Build;
    assert_ne!(d.derivation_ref().unwrap(), dependency_digest);
}

#[test]
fn unsafe_or_ambiguous_endpoint_forms_are_not_requirements() {
    for host in [
        "127.0.0.1",
        "*.pypi.org",
        "PYPI.ORG",
        "pypi.org/",
        "a.localhost",
        "a.local",
        "user:secret@pypi.org",
    ] {
        let requirements = ExecutionRequirements {
            startup: None,
            network: vec![endpoint(ExecutionPhase::Build, host)],
            authority: vec![],
            host: None,
            page: vec![],
        };
        assert!(requirements.validate().is_err(), "{host}");
    }
}

#[test]
fn approvals_and_ceiling_cannot_be_serialized_as_derivation_requirements() {
    assert!(
        serde_json::from_str::<ExecutionRequirements>(
            "{\"network\":[],\"authority\":[],\"approved\":true}"
        )
        .is_err()
    );
    assert!(serde_json::from_str::<ExecutionRequirements>("{\"ceiling\":{}}").is_err());
}

#[test]
fn capsule_requirement_parse_and_canonical_order_agree() {
    let mut text = include_str!("fixtures/proposal-python.toml").to_owned();
    text.push_str("\n[[requirements.network]]\nphase = \"build\"\nhost = \"pypi.org\"\nport = 443\n\n[[requirements.network]]\nphase = \"dependencies\"\nhost = \"files.pythonhosted.org\"\nport = 443\n");
    let draft = parse_capsule_toml(&text).unwrap();
    let (_, d) = bind(
        &draft,
        &BindingContext {
            source_closure_ref: &format!("sha256:{}", "a".repeat(64)),
        },
    )
    .unwrap();
    assert_eq!(
        d.requirements.network[0].phase,
        ExecutionPhase::Dependencies
    );
    assert!(d.derivation_ref().is_ok());
}

const PAGE_ROWS: &str = "\n[[requirements.page]]\nuse = \"style\"\nhost = \"fonts.googleapis.com\"\n\n[[requirements.page]]\nuse = \"font\"\nhost = \"fonts.gstatic.com\"\n";

fn bound(text: &str) -> ato_formation::authoring::BoundDerivation {
    bind(
        &parse_capsule_toml(text).unwrap(),
        &BindingContext {
            source_closure_ref: &format!("sha256:{}", "a".repeat(64)),
        },
    )
    .unwrap()
    .1
}

fn page(usage: PageUse, host: &str) -> ExecutionRequirements {
    ExecutionRequirements {
        page: vec![PageRequirement {
            usage,
            host: host.into(),
        }],
        ..Default::default()
    }
}

#[test]
fn page_rows_are_sealed_sorted_and_change_the_derivation_digest() {
    let base = include_str!("fixtures/proposal-python.toml");
    let without = bound(base);
    let with = bound(&format!("{base}{PAGE_ROWS}"));
    assert_ne!(
        with.derivation_ref().unwrap(),
        without.derivation_ref().unwrap()
    );
    assert_eq!(
        serde_json::to_value(&with).unwrap()["requirements"],
        serde_json::json!({"page": [
            {"use": "font", "host": "fonts.gstatic.com"},
            {"use": "style", "host": "fonts.googleapis.com"}
        ]})
    );
    let other = bound(&format!(
        "{base}{}",
        PAGE_ROWS.replace("fonts.gstatic.com", "fonts.bunny.net")
    ));
    assert_ne!(
        with.derivation_ref().unwrap(),
        other.derivation_ref().unwrap()
    );
    // No page rows: the canonical bytes do not mention them.
    let runtime = ExecutionRequirements {
        network: vec![endpoint(ExecutionPhase::Runtime, "pypi.org")],
        ..Default::default()
    };
    assert_eq!(
        serde_json::to_string(&runtime).unwrap(),
        r#"{"network":[{"phase":"runtime","host":"pypi.org","port":443}]}"#
    );
}

#[test]
fn page_hosts_are_exact_public_names_outside_the_platform() {
    for host in [
        "*.example.com",
        "192.0.2.1",
        "127.1",
        "10.1",
        "0x7f.0.0.1",
        "0177.0.0.1",
        "example.0x7f",
        "localhost",
        "printer.local",
        "Fonts.example.com",
        "fonts.example.com:8443",
        "https://fonts.example.com",
        "openexplore.app",
        "stg-api.openexplore.app",
        "ato.run",
        "x.atousercontent.com",
    ] {
        assert!(page(PageUse::Style, host).validate().is_err(), "{host}");
    }
    // A name that only ends in the same letters is somebody else's.
    page(PageUse::Style, "notato.run").validate().unwrap();
    let mut twice = page(PageUse::Style, "fonts.bunny.net");
    twice.page.push(twice.page[0].clone());
    assert!(twice.validate().is_err());
    twice.page[1].usage = PageUse::Font;
    twice.validate().unwrap();
}

#[test]
fn a_page_row_is_a_requirement_but_never_a_grant_to_the_program() {
    let rows = page(PageUse::Connect, "api.example.com");
    assert!(!rows.is_empty());
    assert!(rows.network.is_empty());
    rows.within(&ExecutionRequirements::default()).unwrap();
    assert!(rows.is_page_only() && rows.declares_outbound_effect());
    let font = page(PageUse::Font, "fonts.bunny.net");
    assert!(font.is_page_only() && !font.declares_outbound_effect());
    let mixed = ExecutionRequirements {
        network: vec![endpoint(ExecutionPhase::Runtime, "api.example.com")],
        ..font
    };
    assert!(!mixed.is_page_only() && mixed.declares_outbound_effect());
}
