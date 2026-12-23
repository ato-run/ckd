const DOCKERFILE: &str = include_str!("../fixtures/linux-x11-pixel/Dockerfile");
const START_SCRIPT: &str = include_str!("../fixtures/linux-x11-pixel/start-pixel-fixture.sh");
const HEALTH_SCRIPT: &str = include_str!("../fixtures/linux-x11-pixel/health.py");

#[test]
fn fixture_pins_linux_image_and_declares_the_curated_mvp_stack() {
    let first_line = DOCKERFILE.lines().next().expect("Dockerfile has FROM");
    assert!(first_line.starts_with("FROM docker.io/library/ubuntu:24.04@sha256:"));
    for component in ["xvfb", "openbox", "tigervnc-scraping-server", "xterm"] {
        assert!(
            DOCKERFILE.to_ascii_lowercase().contains(component),
            "missing {component}"
        );
    }
    assert!(START_SCRIPT.contains("1280x720x24"));
    assert!(START_SCRIPT.contains("setxkbmap -display \"$DISPLAY\" us"));
}

#[test]
fn build_readiness_is_bound_to_the_target_window_and_framebuffer() {
    for evidence in [
        "kill -0 \"$APP_PID\"",
        "--pid \"$APP_PID\"",
        "--class AtoPixelFixture",
        "WM_CLASS",
        "Map State: IsViewable",
        "BEFORE_HASH",
        "AFTER_HASH",
    ] {
        assert!(
            START_SCRIPT.contains(evidence),
            "missing readiness {evidence}"
        );
    }
    assert!(HEALTH_SCRIPT.contains("os.kill(APP_PID, 0)"));
    assert!(HEALTH_SCRIPT.contains("AtoPixelFixture"));
    assert!(HEALTH_SCRIPT.contains("Map State: IsViewable"));
}

#[test]
fn fixture_generates_no_session_or_vnc_credentials_before_seal() {
    let executable_fixture = format!("{DOCKERFILE}\n{START_SCRIPT}\n{HEALTH_SCRIPT}");
    for forbidden_marker in [
        "VNC_PASSWORD",
        "-rfbauth",
        "app_view_token",
        "websocket_token",
        "session_secret",
    ] {
        assert!(
            !executable_fixture.contains(forbidden_marker),
            "fixture must not generate or embed {forbidden_marker}"
        );
    }
    // TigerVNC's scraping server: no password prompt path at all; the
    // credential-free contract is the explicit no-auth security type (the
    // host gateway owns session authorization after restore).
    assert!(START_SCRIPT.contains("-SecurityTypes None"));
}

#[test]
fn fixture_does_not_run_the_gui_processes_as_root() {
    // Regression for Trivy DS-0002: every process in the pixel-stream fixture
    // must run as the non-root `ato` user (health, Xvfb, window manager, xterm,
    // and the RFB server all inherit the image user).
    assert!(
        DOCKERFILE.contains("USER ato"),
        "fixture must run as the non-root ato user, not root"
    );
    assert!(
        !DOCKERFILE.contains("USER root") && !DOCKERFILE.contains("USER 0"),
        "fixture must not switch back to root"
    );
    // The service user is created before the last USER switch.
    let useradd = DOCKERFILE
        .find("useradd")
        .expect("Dockerfile creates the ato user");
    let last_user = DOCKERFILE
        .rfind("USER ato")
        .expect("Dockerfile sets USER ato");
    assert!(
        useradd < last_user,
        "USER ato is set after the user is created"
    );
}
