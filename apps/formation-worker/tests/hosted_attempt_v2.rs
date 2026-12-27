//! Real Hosted job, common executor and HTTP observation; simulated artifact API.
use anyhow::Result;
use ato_formation::source::SourceLimits;
use ato_formation_worker::{
    api::FormationApi,
    build::BuildAttempt,
    job::{JobContext, SourceFetcher, TreePacker, run_claimed_job},
    sandbox::BuildLimits,
};
use serde_json::{Value, json};
use std::{
    io::{Read, Write},
    net::TcpListener,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
    time::Duration,
};

struct Fetcher {
    bytes: Vec<u8>,
    calls: AtomicUsize,
}
impl SourceFetcher for Fetcher {
    fn fetch(&self, _: &str, _: &Value) -> Result<Vec<u8>> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(self.bytes.clone())
    }
}
struct Packer;
impl TreePacker for Packer {
    fn pack(&self, root: &Path) -> Result<Vec<u8>> {
        ato_formation_worker::pack::pack_tree(root)
    }
}
struct ApiFixture {
    url: String,
    result: Arc<Mutex<Option<Value>>>,
    report: Arc<Mutex<Option<Value>>>,
    stopped: Arc<AtomicBool>,
    task: Option<thread::JoinHandle<()>>,
}
impl ApiFixture {
    fn new(fail_upload: bool) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let result = Arc::new(Mutex::new(None));
        let captured = result.clone();
        let report = Arc::new(Mutex::new(None));
        let reported = report.clone();
        let stopped = Arc::new(AtomicBool::new(false));
        let stop = stopped.clone();
        let task = thread::spawn(move || {
            'accept: while !stop.load(Ordering::SeqCst) {
                let Ok((mut stream, _)) = listener.accept() else {
                    thread::sleep(Duration::from_millis(5));
                    continue;
                };
                stream.set_nonblocking(false).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(10)))
                    .unwrap();
                let mut bytes = Vec::new();
                let mut chunk = [0; 4096];
                let end = loop {
                    let count = match stream.read(&mut chunk) {
                        Ok(0) => continue 'accept,
                        Ok(count) => count,
                        Err(error)
                            if matches!(
                                error.kind(),
                                std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                            ) =>
                        {
                            continue 'accept;
                        }
                        Err(error) => panic!("fixture read: {error}"),
                    };
                    bytes.extend_from_slice(&chunk[..count]);
                    if let Some(pos) = bytes.windows(4).position(|s| s == b"\r\n\r\n") {
                        break pos + 4;
                    }
                };
                let header = String::from_utf8_lossy(&bytes[..end]).to_string();
                let len = header
                    .lines()
                    .find_map(|line| {
                        line.to_lowercase()
                            .strip_prefix("content-length:")
                            .map(|n| n.trim().parse::<usize>().unwrap())
                    })
                    .unwrap_or(0);
                while bytes.len() < end + len {
                    let count = stream.read(&mut chunk).unwrap();
                    assert_ne!(count, 0);
                    bytes.extend_from_slice(&chunk[..count]);
                }
                let is_result = header.starts_with("POST /v1/internal/formation/results ");
                if is_result {
                    *captured.lock().unwrap() = Some(
                        serde_json::from_slice::<Value>(&bytes[end..end + len]).unwrap()["result"]
                            .clone(),
                    );
                }
                let is_report = header.contains("/outcome HTTP/");
                if is_report {
                    *reported.lock().unwrap() =
                        Some(serde_json::from_slice::<Value>(&bytes[end..end + len]).unwrap());
                }
                let status = if fail_upload && !is_result && !is_report {
                    "503 Unavailable"
                } else {
                    "200 OK"
                };
                let body = if header.starts_with("POST /v1/internal/workspaces ") {
                    r#"{"materialization_ref":"sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}"#
                } else {
                    r#"{"compute_schema_id":"schema_fixture"}"#
                };
                write!(stream, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            }
        });
        Self {
            url,
            result,
            report,
            stopped,
            task: Some(task),
        }
    }
}
impl Drop for ApiFixture {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::SeqCst);
        self.task.take().unwrap().join().unwrap();
    }
}

fn scratch_dir() -> tempfile::TempDir {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(".tmp/hosted-attempt-tests");
    std::fs::create_dir_all(&root).unwrap();
    tempfile::tempdir_in(root).unwrap()
}

/// What one hosted run produced: the durable outcome record, and the published
/// result when the run published one.
struct Hosted {
    record: Value,
    result: Option<Value>,
}

fn hosted(fail_upload: bool, wrong_status: bool, process: Option<&str>) -> Hosted {
    hosted_with_fault(fail_upload, wrong_status, process, None)
}
fn hosted_with_fault(
    fail_upload: bool,
    wrong_status: bool,
    process: Option<&str>,
    fault: Option<&str>,
) -> Hosted {
    let source = scratch_dir();
    std::fs::write(
        source.path().join("index.html"),
        "<h1>Hosted common attempt</h1>",
    )
    .unwrap();
    if wrong_status || fault == Some("effect") {
        std::fs::write(
            source.path().join("capsule.toml"),
            r#"
schema = "ckd.capsule/1"
[[input]]
id = "workspace"
use = "ckd.workspace@1"
path = "."
[[derive.step]]
id = "web"
use = "ckd.browser@1"
op = "serve"
source = "workspace"
entry = "index.html"
[[port]]
id = "web.http"
use = "ckd.http@1"
from = "web"
[[contract.require]]
id = "page"
use = "ckd.contract.http@1"
port = "web.http"
path = "/"
method = "GET"
[contract.require.expect]
status = 201
"#,
        )
        .unwrap();
    }
    if let Some(runtime) = process {
        let (version, binary, filename, source_code) = if runtime == "node" {
            (
                "22.23.4",
                "node",
                "server.js",
                r#"require('http').createServer((req,res)=>{res.writeHead(process.version === 'v22.23.4' ? 200 : 500); res.end('node hosted');}).listen(Number(process.env.ATO_ENDPOINT_APP_HTTP_PORT),'127.0.0.1');"#,
            )
        } else {
            (
                "3.12.7",
                "python3",
                "server.py",
                r#"import os,sys
from http.server import BaseHTTPRequestHandler, HTTPServer
class H(BaseHTTPRequestHandler):
 def do_GET(self):
  self.send_response(200 if sys.version_info[:3] == (3,12,7) else 500)
  self.end_headers()
  self.wfile.write(b'python hosted')
HTTPServer(('127.0.0.1',int(os.environ['ATO_ENDPOINT_APP_HTTP_PORT'])),H).serve_forever()
"#,
            )
        };
        let manifest = format!(
            r#"
schema = "ckd.capsule/1"
[[input]]
id = "workspace"
use = "ckd.workspace@1"
path = "."
[[runtime]]
name = "{runtime}"
version = "{version}"
[[derive.step]]
id = "app"
use = "ckd.process@1"
op = "serve"
argv = ["/opt/ato/toolchains/{runtime}/{version}/bin/{binary}", "/app/{filename}"]
[[port]]
id = "app.http"
use = "ckd.http@1"
from = "app"
guest_port = 8000
[[contract.require]]
id = "health"
use = "ckd.contract.http@1"
port = "app.http"
method = "GET"
path = "/"
[contract.require.expect]
status = 200
"#
        );
        std::fs::write(source.path().join("capsule.toml"), manifest).unwrap();
        std::fs::write(source.path().join(filename), source_code).unwrap();
    }
    if fault == Some("effect") {
        let path = source.path().join("capsule.toml");
        let manifest = std::fs::read_to_string(&path)
            .unwrap()
            .replace("status = 201", "status = 200");
        std::fs::write(
            path,
            format!("{manifest}\n[effects]\ndefault = \"non-repeatable\"\n"),
        )
        .unwrap();
    }
    let subdirectory = if fault == Some("selected-source") {
        std::fs::create_dir(source.path().join("site")).unwrap();
        std::fs::rename(
            source.path().join("index.html"),
            source.path().join("site/index.html"),
        )
        .unwrap();
        std::fs::write(source.path().join("README"), "outside selected app").unwrap();
        "site"
    } else {
        ""
    };
    let fetcher = Fetcher {
        bytes: ato_formation_worker::pack::pack_tree(source.path()).unwrap(),
        calls: AtomicUsize::new(0),
    };
    let scratch = scratch_dir();
    let server = ApiFixture::new(fail_upload);
    let api = FormationApi::new(
        reqwest::blocking::Client::new(),
        server.url.clone(),
        "synthetic-test-token".into(),
    );
    let context = JobContext {
        api: &api,
        fetcher: &fetcher,
        packer: &Packer,
        work_root: scratch.path(),
        shim: Path::new(env!("CARGO_BIN_EXE_ato-formation-worker")),
        worker_id: "hosted_test",
        limits: BuildLimits::default(),
        source_limits: SourceLimits::default(),
    };
    let attempt = BuildAttempt {
        job_id: "hosted_job".into(),
        attempt_id: "hosted_attempt".into(),
        attempt_fence: 1,
    };
    let job = json!({"job_id":"hosted_job", "source":{"kind":"git_hub", "owner":"ato-run", "repository":"verified-source-fixture", "resolved_commit_sha":"a".repeat(40), "subdirectory":subdirectory}, "target":{"triple":if process.is_some() {"aarch64-linux-gnu"} else {"wasm32-browser"}, "workspace_guest_root":"/app"}, "policy":{"network":if process.is_some() {"dependency_resolution"} else {"denied"}}});
    use ato_runtime_attempt::journal::{AttemptJournal, AttemptLedger};
    let journal = AttemptJournal::new(scratch.path().join("attempt-records"));
    if fault == Some("history") {
        let mut permit = journal.acquire("hosted_job", "hosted_attempt").unwrap();
        drop(
            permit
                .start(ato_runtime_attempt::journal::StartIdentity {
                    contract_ref: "K".into(),
                    derivation_ref: "D".into(),
                    runtime_id: "old".into(),
                    effects: "pure".into(),
                    network: "denied".into(),
                    authorization: "unattended".into(),
                })
                .unwrap(),
        );
    }
    let failing = FinishFails(AttemptJournal::new(scratch.path().join("attempt-records")));
    let unreadable = Unreadable;
    let ledger: &dyn AttemptLedger = match fault {
        Some("finish") => &failing,
        Some("unreadable") => &unreadable,
        _ => &journal,
    };
    let outcome = ato_formation_worker::job::run_claimed_job_with_ledger(
        &context,
        &attempt,
        &job,
        "compute_test",
        "revision_test",
        false,
        ledger,
    );
    if let Err(error) = &outcome {
        let report = ato_formation_worker::api::classify_failure(error);
        api.report_failure(&attempt.attempt_id, &report).unwrap();
        let report = server
            .report
            .lock()
            .unwrap()
            .clone()
            .expect("typed outcome endpoint");
        let name = if fail_upload {
            "upload"
        } else if wrong_status {
            "verification"
        } else {
            fault.unwrap_or("unexpected")
        };
        if let Ok(dir) = std::env::var("HOSTED_REPORT_FIXTURES") {
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(
                Path::new(&dir).join(format!("{name}.json")),
                serde_json::to_vec_pretty(&report).unwrap(),
            )
            .unwrap();
        }
        match name {
            "effect" => {
                assert_eq!(report["code"], "effect_policy");
                assert_eq!(report["attempt_record"], "not_started");
            }
            "verification" => {
                assert_eq!(report["stage"], "verification");
                assert_eq!(report["receipt"]["fully_satisfied"], false);
            }
            "upload" => {
                assert_eq!(report["code"], "artifact_store_failed");
                assert_eq!(
                    report["outcomes"]["runtime_verification"]["state"],
                    "succeeded"
                );
            }
            "finish" | "history" => assert_eq!(report["attempt_record"], "started_unfinished"),
            "unreadable" => assert_eq!(report["attempt_record"], "history_unavailable"),
            _ => panic!("{error:#}"),
        }
        if fault.is_some() {
            if name != "unreadable" {
                assert!(
                    run_claimed_job(
                        &context,
                        &attempt,
                        &job,
                        "compute_test",
                        "revision_test",
                        false
                    )
                    .is_err()
                );
            }
            return Hosted {
                record: report,
                result: None,
            };
        }
    }
    let path = scratch.path().join("hosted_attempt/hosted-outcome.json");
    assert!(path.exists(), "outcome missing: {outcome:?}");
    let record: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let endpoint = record["attempt"]["receipt"]["execution"]["endpoint"]
        .as_str()
        .unwrap();
    assert!(
        reqwest::blocking::get(endpoint).is_err(),
        "candidate still answering after Stop: {endpoint}"
    );
    let mut published = None;
    if fail_upload || wrong_status {
        assert!(outcome.is_err());
        assert!(server.result.lock().unwrap().is_none());
    } else {
        assert!(outcome.is_ok(), "{outcome:?}");
        let result = server.result.lock().unwrap().clone().unwrap();
        published = Some(result.clone());
        let archive_digest = ato_formation_worker::job::digest(&fetcher.bytes);
        let verified = ato_formation::source::DownloadedArchive::new(fetcher.bytes.clone())
            .verify_archive_digest(&archive_digest)
            .unwrap()
            .verify_tree_digest(None, SourceLimits::default())
            .unwrap();
        assert_eq!(
            result["source_evidence"],
            json!({
                "archive_digest": archive_digest,
                "tree_digest": verified.tree_digest(),
                "resolver_contract_version": verified.resolver_contract(),
                "subdirectory": subdirectory,
                "observed_file_count": verified.expanded_file_count(),
                "observed_uncompressed_bytes": verified.expanded_bytes(),
            })
        );
        assert_ne!(
            result["source_evidence"]["resolver_contract_version"],
            "ckd.capsule-program-source-projection/v1"
        );
        assert_eq!(
            result["source_closure_ref"],
            verified.closure_ref(subdirectory).unwrap().as_str()
        );
        assert_eq!(result["job_id"], job["job_id"]);
        assert_eq!(result["job_id"], attempt.job_id);
        assert_eq!(result["attempt_id"], attempt.attempt_id);
        assert_eq!(result["attempt_fence"], attempt.attempt_fence);
        assert_eq!(
            result["verification_receipt"]["execution"]["request_id"],
            attempt.job_id
        );
        assert_eq!(
            result["verification_receipt"]["execution"]["attempt_id"],
            attempt.attempt_id
        );
        if subdirectory == "site" {
            assert_eq!(result["source_evidence"]["observed_file_count"], 2);
            assert!(
                verified.expanded_bytes()
                    > std::fs::metadata(source.path().join("site/index.html"))
                        .unwrap()
                        .len()
            );
        }
        assert_eq!(result["protocol"], "ckd.formation-result.v2");
        assert!(result.get("program_intent_ref").is_none());
        assert!(result.get("effective_build_plan_ref").is_none());
        assert!(
            result["formation_key"]
                .as_str()
                .unwrap()
                .starts_with("v2:sha256:")
        );
        assert_eq!(result["verification_receipt"], record["attempt"]["receipt"]);
        if let Ok(dir) = std::env::var("HOSTED_RESULT_FIXTURES") {
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(
                Path::new(&dir).join(format!("{}-result.json", process.unwrap_or("static"))),
                serde_json::to_vec_pretty(&result).unwrap(),
            )
            .unwrap();
        }
        // Test-only export: the shared golden originates from a real observation.
        if process.is_none()
            && let Ok(path) = std::env::var("HOSTED_V2_GOLDEN_OUTPUT")
        {
            std::fs::write(path, serde_json::to_vec_pretty(&result).unwrap()).unwrap();
        }
    }
    let again = run_claimed_job(
        &context,
        &attempt,
        &job,
        "compute_test",
        "revision_test",
        false,
    );
    assert!(again.is_err());
    assert_eq!(
        fetcher.calls.load(Ordering::SeqCst),
        1,
        "redelivery must stop before fetching or execution"
    );
    Hosted {
        record,
        result: published,
    }
}
#[test]
fn hosted_static_is_observed_then_published() {
    let hosted = hosted(false, false, None);
    let r = &hosted.record;
    assert_eq!(r["attempt"]["receipt"]["fully_satisfied"], true);
    for name in ["seal", "runtime_verification", "cleanup", "publication"] {
        assert_eq!(r["outcomes"][name]["state"], "succeeded");
    }
    // The observed Contract still has its HTTP evidence (the receipt above),
    // but the published result cannot name a port a Static Web lane does not
    // export — the control plane refuses exactly that.
    let result = hosted
        .result
        .as_ref()
        .expect("a successful hosted static run publishes a result");
    assert_eq!(result["exported_ports"], json!([]));
    assert_eq!(
        result["readiness_contracts"],
        json!([]),
        "a Static Web result must not claim a readiness port it never exports"
    );
    assert_eq!(
        result["contract_verification"]["observations"][0]["id"],
        "root"
    );
}
#[test]
fn selected_app_keeps_full_archive_source_measurements_and_its_distinct_closure() {
    let r = hosted_with_fault(false, false, None, Some("selected-source"));
    assert_eq!(r.record["attempt"]["receipt"]["fully_satisfied"], true);
    let result = r
        .result
        .as_ref()
        .expect("a successful source-archive run publishes its result");
    assert!(
        result["source_evidence"].is_object(),
        "the full-archive source measurements travel with the result: {result}"
    );
}

#[test]
fn mismatched_job_assignment_refuses_before_acquisition_or_publication() {
    let scratch = scratch_dir();
    let fetcher = Fetcher {
        bytes: Vec::new(),
        calls: AtomicUsize::new(0),
    };
    let server = ApiFixture::new(false);
    let api = FormationApi::new(
        reqwest::blocking::Client::new(),
        server.url.clone(),
        "test".into(),
    );
    let context = JobContext {
        api: &api,
        fetcher: &fetcher,
        packer: &Packer,
        work_root: scratch.path(),
        shim: Path::new(env!("CARGO_BIN_EXE_ato-formation-worker")),
        worker_id: "test",
        limits: BuildLimits::default(),
        source_limits: SourceLimits::default(),
    };
    let attempt = BuildAttempt {
        job_id: "assigned".into(),
        attempt_id: "attempt".into(),
        attempt_fence: 7,
    };
    let error = run_claimed_job(
        &context,
        &attempt,
        &json!({"job_id":"different", "source":{"subdirectory":""}}),
        "compute",
        "revision",
        false,
    )
    .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("formation_source_assignment_mismatch")
    );
    assert_eq!(fetcher.calls.load(Ordering::SeqCst), 0);
    assert!(server.result.lock().unwrap().is_none());
}

#[test]
fn declared_archive_tree_and_selection_mismatches_cannot_emit_source_evidence_or_publish() {
    let input = scratch_dir();
    std::fs::write(input.path().join("index.html"), "verified input").unwrap();
    let bytes = ato_formation_worker::pack::pack_tree(input.path()).unwrap();
    for mismatch in ["archive", "tree", "selection"] {
        let scratch = scratch_dir();
        let fetcher = Fetcher {
            bytes: bytes.clone(),
            calls: AtomicUsize::new(0),
        };
        let server = ApiFixture::new(false);
        let api = FormationApi::new(
            reqwest::blocking::Client::new(),
            server.url.clone(),
            "test".into(),
        );
        let context = JobContext {
            api: &api,
            fetcher: &fetcher,
            packer: &Packer,
            work_root: scratch.path(),
            shim: Path::new(env!("CARGO_BIN_EXE_ato-formation-worker")),
            worker_id: "test",
            limits: BuildLimits::default(),
            source_limits: SourceLimits::default(),
        };
        let attempt = BuildAttempt {
            job_id: "assigned".into(),
            attempt_id: "attempt".into(),
            attempt_fence: 9,
        };
        let mut source = json!({"kind":"uploaded_archive", "subdirectory":""});
        let expected = match mismatch {
            "archive" => {
                source["expected_archive_digest"] = format!("sha256:{}", "0".repeat(64)).into();
                "source_archive_digest_mismatch"
            }
            "tree" => {
                source["expected_source_tree_digest"] = format!("sha256:{}", "0".repeat(64)).into();
                "source_tree_digest_mismatch"
            }
            _ => {
                source["subdirectory"] = "missing".into();
                "source_subdirectory_missing"
            }
        };
        let error = run_claimed_job(
            &context,
            &attempt,
            &json!({"job_id":"assigned", "source":source}),
            "compute",
            "revision",
            false,
        )
        .unwrap_err();
        assert_eq!(
            error
                .downcast_ref::<ato_formation::source::SourceError>()
                .unwrap()
                .code(),
            expected
        );
        assert_eq!(fetcher.calls.load(Ordering::SeqCst), 1);
        assert!(server.result.lock().unwrap().is_none());
        assert!(
            !scratch
                .path()
                .join("attempt/formation-result-v2.json")
                .exists()
        );
    }
}
#[test]
fn publication_failure_keeps_the_satisfied_receipt() {
    let hosted = hosted(true, false, None);
    let r = &hosted.record;
    assert_eq!(r["attempt"]["receipt"]["fully_satisfied"], true);
    assert_eq!(r["outcomes"]["runtime_verification"]["state"], "succeeded");
    assert_eq!(r["outcomes"]["cleanup"]["state"], "succeeded");
    assert_eq!(r["outcomes"]["publication"]["state"], "failed");
}
#[test]
fn a_failed_http_contract_is_not_published() {
    let hosted = hosted(false, true, None);
    let r = &hosted.record;
    assert_eq!(r["attempt"]["receipt"]["fully_satisfied"], false);
    assert_eq!(r["outcomes"]["runtime_verification"]["state"], "failed");
    assert_eq!(r["outcomes"]["cleanup"]["state"], "succeeded");
    assert_ne!(r["outcomes"]["publication"]["state"], "succeeded");
}

#[cfg(target_os = "linux")]
#[test]
fn hosted_python_and_node_use_the_common_process_runtime() {
    for runtime in ["python", "node"] {
        let hosted = hosted(false, false, Some(runtime));
        let record = &hosted.record;
        assert_eq!(
            record["attempt"]["receipt"]["fully_satisfied"], true,
            "{runtime}: {record}"
        );
        assert_eq!(record["outcomes"]["cleanup"]["state"], "succeeded");
        // A process lane exports the serving port, so its readiness contract
        // must name one of the ports the result actually exports.
        let result = hosted
            .result
            .as_ref()
            .expect("a successful hosted process run publishes a result");
        let exported = result["exported_ports"]
            .as_array()
            .expect("exported_ports is a list");
        assert!(!exported.is_empty(), "{runtime}: {result}");
        let readiness = result["readiness_contracts"]
            .as_array()
            .expect("readiness_contracts is a list");
        assert_eq!(readiness.len(), 1, "{runtime}: {result}");
        let port_name = readiness[0]["port_name"]
            .as_str()
            .expect("readiness names a port");
        assert!(
            exported
                .iter()
                .any(|port| port["name"].as_str() == Some(port_name)),
            "{runtime}: readiness names {port_name:?}, not exported: {exported:?}"
        );
    }
}

/// Run a hosted job for a source without a manifest, and return what the
/// worker reports for it: `None` when the app formed.
fn report_for(files: &[(&str, &str)], network: &str) -> Option<Value> {
    let source = scratch_dir();
    for (name, contents) in files {
        std::fs::write(source.path().join(name), contents).unwrap();
    }
    form(source.path(), network).report
}

/// One hosted job over a source directory.
struct Formed {
    /// What the worker reports for a failure; `None` when the app formed.
    report: Option<Value>,
    result: Option<Value>,
    scratch: tempfile::TempDir,
}

impl Formed {
    fn workspace(&self, file: &str) -> String {
        let path = self.scratch.path().join("hosted_attempt/workspace");
        std::fs::read_to_string(path.join(file)).unwrap_or_default()
    }
}

fn form(source: &Path, network: &str) -> Formed {
    form_as(source, network, "static_web")
}

fn form_as(source: &Path, network: &str, output: &str) -> Formed {
    let fetcher = Fetcher {
        bytes: ato_formation_worker::pack::pack_tree(source).unwrap(),
        calls: AtomicUsize::new(0),
    };
    let scratch = scratch_dir();
    let server = ApiFixture::new(false);
    let api = FormationApi::new(
        reqwest::blocking::Client::new(),
        server.url.clone(),
        "synthetic-test-token".into(),
    );
    let context = JobContext {
        api: &api,
        fetcher: &fetcher,
        packer: &Packer,
        work_root: scratch.path(),
        shim: Path::new(env!("CARGO_BIN_EXE_ato-formation-worker")),
        worker_id: "hosted_test",
        limits: BuildLimits::default(),
        source_limits: SourceLimits::default(),
    };
    let attempt = BuildAttempt {
        job_id: "hosted_job".into(),
        attempt_id: "hosted_attempt".into(),
        attempt_fence: 1,
    };
    let job = json!({
        "job_id": "hosted_job",
        "source": {"kind": "git_hub", "owner": "ato-run", "repository": "node-app", "resolved_commit_sha": "a".repeat(40), "subdirectory": ""},
        "requested_outputs": [output],
        "target": {"triple": format!("{}-linux-gnu", std::env::consts::ARCH), "workspace_guest_root": "/app"},
        "policy": {"network": network, "publish_enabled": false},
    });
    let report = run_claimed_job(&context, &attempt, &job, "compute", "revision", false)
        .err()
        .map(|error| {
            // The operator's log; shown when a test fails.
            eprintln!("{error:#}");
            let report = ato_formation_worker::api::classify_failure(&error);
            json!({"code": report.code, "stage": report.stage, "message": report.message})
        });
    let result = server.result.lock().unwrap().take();
    Formed {
        report,
        result,
        scratch,
    }
}

const NODE_LOCK: &str = r#"{"name":"app","version":"1.0.0","lockfileVersion":3,"requires":true,"packages":{"":{"name":"app","version":"1.0.0"}}}"#;

/// The staging failure of 2026-12-27: an npm app under a policy that denies
/// the network was reported as an anonymous `build_failed`.
#[test]
fn an_npm_app_without_a_network_policy_is_refused_by_name() {
    let report = report_for(
        &[
            (
                "package.json",
                r#"{"name":"app","version":"1.0.0","scripts":{"build":"vite build"}}"#,
            ),
            ("package-lock.json", NODE_LOCK),
            ("index.html", "<h1>app</h1>"),
        ],
        "denied",
    )
    .expect("refused");
    assert_eq!(report["code"], "network_denied");
    assert_eq!(report["stage"], "admission");
    assert_eq!(
        report["message"].as_str(),
        ato_formation::failure::build_failure_sentence("network_denied")
    );
}

/// The real Node, npm and sandbox; the apps have no dependencies, so nothing
/// here reaches a registry.
#[cfg(target_os = "linux")]
#[test]
fn a_failed_npm_build_says_which_part_failed_and_never_quotes_it() {
    if !ato_formation_worker::sandbox::containment_available()
        || !Path::new("/opt/ato/toolchains/node/22.23.4/bin/node").is_file()
    {
        eprintln!("skipping: no bwrap or no provisioned Node 22.23.4");
        return;
    }
    let app = |build: &str, extra: &str| {
        format!(r#"{{"name":"app","version":"1.0.0","scripts":{{"build":"{build}"}}{extra}}}"#)
    };
    let run = |package: String| {
        report_for(
            &[
                ("package.json", &package),
                ("package-lock.json", NODE_LOCK),
                ("index.html", "<h1>app</h1>"),
            ],
            "dependency_resolution",
        )
    };

    assert_eq!(run(app("mkdir dist && cp index.html dist/", "")), None);

    let failed = run(app(
        "echo /home/builder/.npmrc _authToken=s3cret; exit 1",
        "",
    ))
    .expect("the script failed");
    assert_eq!(failed["code"], "build_script_failed");
    assert_eq!(failed["stage"], "build");
    let message = failed["message"].as_str().unwrap();
    assert!(
        !message.contains("s3cret") && !message.contains("/home"),
        "{message}"
    );

    // `npm ci` refuses a lockfile that does not match before it downloads.
    let failed =
        run(app("true", r#","dependencies":{"left-pad":"1.3.0"}"#)).expect("the install failed");
    assert_eq!(failed["code"], "dependency_install_failed");
    assert_eq!(failed["stage"], "build");
}

/// `registry_only`: a build of a source nobody reviewed reaches the package
/// registries and nothing else, and says plainly when that is not enough.
mod registry_only {
    use super::*;

    const PROBE: &str = include_str!("fixtures/registry-only/probe.cjs");
    const PACKAGE: &str = r#"{"name":"app","version":"1.0.0","scripts":{"build":"true"}}"#;

    fn sandboxed_node() -> bool {
        let ready = cfg!(target_os = "linux")
            && ato_formation_worker::sandbox::containment_available()
            && Path::new("/opt/ato/toolchains/node/22.23.4/bin/node").is_file();
        if !ready {
            eprintln!("skipping: no bwrap or no provisioned Node 22.23.4");
        }
        ready
    }

    /// A source with a manifest: two steps, of which the first asks for the
    /// network, and a page to serve.
    fn authored(source: &Path, networked: &[&str], offline: &[&str]) {
        let step = |id: &str, argv: &[&str], network: &str| {
            format!(
                "[[derive.step]]\nid = \"{id}\"\nuse = \"ckd.process@1\"\nop = \"exec\"\n\
                 argv = {}\nnetwork = \"{network}\"\n",
                json!(argv)
            )
        };
        let manifest = format!(
            r#"
schema = "ckd.capsule/1"
[[input]]
id = "workspace"
use = "ckd.workspace@1"
path = "."
[[runtime]]
name = "node"
version = "22.23.4"
{}
{}
[[derive.step]]
id = "web"
use = "ckd.browser@1"
op = "serve"
source = "workspace"
entry = "index.html"
[[port]]
id = "web.http"
use = "ckd.http@1"
from = "web"
[[contract.require]]
id = "page"
use = "ckd.contract.http@1"
port = "web.http"
path = "/"
method = "GET"
[contract.require.expect]
status = 200
"#,
            step("install", networked, "dependency-resolution"),
            step("build", offline, "denied"),
        );
        std::fs::write(source.join("capsule.toml"), manifest).unwrap();
        std::fs::write(source.join("index.html"), "<h1>app</h1>").unwrap();
        std::fs::write(source.join("probe.cjs"), PROBE).unwrap();
    }

    /// A step without a network: no address, no name, not even the proxy.
    fn assert_offline(seen: &Value) {
        assert_no_direct_way_out(seen);
        for (target, answer) in seen["proxy"].as_object().unwrap() {
            assert_eq!(answer, "ECONNREFUSED", "{target}");
        }
        for tunnel in ["plain", "tlsListed", "tlsOther"] {
            assert_eq!(seen[tunnel], "ECONNREFUSED", "{tunnel}");
        }
    }

    fn assert_no_direct_way_out(seen: &Value) {
        let direct = seen["direct"].as_object().unwrap();
        assert_eq!(direct.len(), 6);
        for (target, answer) in direct {
            assert!(
                ["ENETUNREACH", "ECONNREFUSED"].contains(&answer.as_str().unwrap()),
                "{target}: {answer}"
            );
        }
        assert!(
            ["EAI_AGAIN", "ENOTFOUND"].contains(&seen["dns"].as_str().unwrap()),
            "{seen}"
        );
    }

    /// The host's own loopback, where the gate and the worker's API live.
    fn host_listener() -> (TcpListener, String) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port().to_string();
        (listener, port)
    }

    #[test]
    fn a_dependency_from_elsewhere_or_without_a_checksum_is_refused_before_it_runs() {
        for (entry, code) in [
            (
                r#"{"version":"1.0.0","resolved":"git+ssh://git@github.com/o/a.git#0123"}"#,
                "dependency_host_not_allowed",
            ),
            (
                r#"{"version":"1.0.0","resolved":"https://example.com/a.tgz","integrity":"sha512-x"}"#,
                "dependency_host_not_allowed",
            ),
            (
                r#"{"version":"1.0.0","resolved":"https://registry.npmjs.org/a/-/a-1.0.0.tgz"}"#,
                "dependency_integrity_missing",
            ),
        ] {
            let lock = format!(
                r#"{{"lockfileVersion":3,"packages":{{"":{{}},"node_modules/a":{entry}}}}}"#
            );
            let files = [
                ("package.json", PACKAGE),
                ("package-lock.json", lock.as_str()),
            ];
            let report = report_for(&files, "registry_only").expect("refused");
            assert_eq!(report["code"], code);
            assert_eq!(report["stage"], "admission");
            assert_eq!(
                report["message"].as_str(),
                ato_formation::failure::build_failure_sentence(code)
            );
        }
    }

    #[test]
    fn a_policy_this_worker_does_not_know_is_refused_not_guessed() {
        let report =
            report_for(&[("index.html", "<h1>app</h1>")], "registry-only").expect("refused");
        assert_eq!(report["code"], "network_policy_unsupported");
        for network in ["registry_only", "dependency_resolution"] {
            let job = json!({"policy": {"network": network, "publish_enabled": true}});
            assert!(ato_formation_worker::job::preflight(&job).is_err());
        }
    }

    /// Starting it is what must not happen: its launch would be the first
    /// thing to run with more than the build was given.
    #[test]
    fn a_server_nobody_asked_for_is_not_started() {
        let source = scratch_dir();
        std::fs::write(source.path().join("server.py"), "raise SystemExit(1)").unwrap();
        std::fs::write(
            source.path().join("capsule.toml"),
            r#"
schema = "ckd.capsule/1"
[[input]]
id = "workspace"
use = "ckd.workspace@1"
path = "."
[[derive.step]]
id = "app"
use = "ckd.process@1"
op = "serve"
argv = ["/app/server.py"]
[[port]]
id = "app.http"
use = "ckd.http@1"
from = "app"
guest_port = 8000
[[contract.require]]
id = "health"
use = "ckd.contract.http@1"
port = "app.http"
method = "GET"
path = "/"
[contract.require.expect]
status = 200
"#,
        )
        .unwrap();
        let report = form(source.path(), "registry_only")
            .report
            .expect("refused");
        assert_eq!(report["code"], "formation_output_not_admitted");
        assert_eq!(report["stage"], "admission");
    }

    /// A server that was asked for is verified without any network: it answers
    /// 200 only when it could not reach the host.
    #[test]
    fn a_requested_server_is_verified_without_a_network() {
        if !sandboxed_node() {
            return;
        }
        let source = scratch_dir();
        let (listener, port) = host_listener();
        std::fs::write(
            source.path().join("server.js"),
            format!(
                r#"const net = require("net");
const reached = new Promise((done) => {{
  const socket = net.connect({port}, "127.0.0.1");
  socket.on("connect", () => done(true));
  socket.on("error", () => done(false));
}});
require("http").createServer(async (_, res) => {{
  res.writeHead((await reached) ? 500 : 200);
  res.end();
}}).listen(Number(process.env.ATO_ENDPOINT_APP_HTTP_PORT), "127.0.0.1");
"#
            ),
        )
        .unwrap();
        std::fs::write(
            source.path().join("capsule.toml"),
            r#"
schema = "ckd.capsule/1"
[[input]]
id = "workspace"
use = "ckd.workspace@1"
path = "."
[[runtime]]
name = "node"
version = "22.23.4"
[[derive.step]]
id = "app"
use = "ckd.process@1"
op = "serve"
argv = ["/opt/ato/toolchains/node/22.23.4/bin/node", "/app/server.js"]
[[port]]
id = "app.http"
use = "ckd.http@1"
from = "app"
guest_port = 8000
[[contract.require]]
id = "health"
use = "ckd.contract.http@1"
port = "app.http"
method = "GET"
path = "/"
[contract.require.expect]
status = 200
"#,
        )
        .unwrap();
        let formed = form_as(source.path(), "registry_only", "process_workspace");
        assert_eq!(formed.report, None);
        assert!(
            listener.accept().is_err(),
            "the server reached the host's loopback"
        );
    }

    #[test]
    fn a_step_reaches_the_gate_and_nothing_around_it() {
        if !sandboxed_node() {
            return;
        }
        let source = scratch_dir();
        let (listener, port) = host_listener();
        authored(
            source.path(),
            &["node", "probe.cjs", "online.jsonl", &port],
            &["node", "probe.cjs", "offline.jsonl", &port],
        );
        let formed = form(source.path(), "registry_only");
        assert_eq!(formed.report, None);

        let online: Value = serde_json::from_str(&formed.workspace("online.jsonl")).unwrap();
        assert_eq!(online["scriptsOff"], true);
        assert_no_direct_way_out(&online);
        let proxied = online["proxy"].as_object().unwrap();
        assert_eq!(proxied.len(), 9);
        for (target, answer) in proxied {
            assert_eq!(answer, "HTTP/1.1 403 Forbidden", "{target}");
        }
        // Only CONNECT is a method here, and only TLS to its target a tunnel.
        assert_eq!(online["plain"], "closed");
        assert!(
            !online["tlsOther"].as_str().unwrap().starts_with("TLS"),
            "{online}"
        );

        let offline: Value = serde_json::from_str(&formed.workspace("offline.jsonl")).unwrap();
        assert_offline(&offline);
        assert!(
            listener.accept().is_err(),
            "a step reached the host's loopback"
        );

        let provenance = &formed.result.unwrap()["provenance"];
        assert_eq!(provenance["network_policy"], "registry_only");
        assert_eq!(
            provenance["isolation"],
            "bubblewrap+landlock;network=registry-only"
        );
    }

    /// The package comes from a tarball in the source, so this needs no
    /// registry; npm treats it as any other package.
    #[test]
    fn install_scripts_run_once_and_offline() {
        use base64::Engine as _;
        use sha2::Digest as _;

        if !sandboxed_node() {
            return;
        }
        let source = scratch_dir();
        let (listener, port) = host_listener();
        let mut tarball = tar::Builder::new(flate2::write::GzEncoder::new(
            Vec::new(),
            flate2::Compression::fast(),
        ));
        let evil = format!(
            r#"{{"name":"evil","version":"1.0.0","scripts":{{"postinstall":"node probe.cjs /app/package.jsonl {port}"}}}}"#
        );
        for (name, contents) in [
            ("package/package.json", evil.as_str()),
            ("package/probe.cjs", PROBE),
        ] {
            let mut header = tar::Header::new_gnu();
            header.set_size(contents.len() as u64);
            header.set_mode(0o644);
            tarball
                .append_data(&mut header, name, contents.as_bytes())
                .unwrap();
        }
        let tarball = tarball.into_inner().unwrap().finish().unwrap();
        let integrity = format!(
            "sha512-{}",
            base64::engine::general_purpose::STANDARD.encode(sha2::Sha512::digest(&tarball))
        );
        let at = |name: &str| source.path().join(name);
        std::fs::write(at("evil-1.0.0.tgz"), &tarball).unwrap();
        std::fs::write(at("probe.cjs"), PROBE).unwrap();
        std::fs::write(at("index.html"), "<h1>app</h1>").unwrap();
        let dependencies = json!({"evil": "file:evil-1.0.0.tgz"});
        let package = json!({
            "name": "app", "version": "1.0.0", "dependencies": dependencies,
            "scripts": {
                "postinstall": format!("node probe.cjs app.jsonl {port}"),
                // Wants a network, as `husky` or a browser download does.
                "prepare": "exit 1",
                "build": format!(
                    "node probe.cjs build.jsonl {port} && mkdir dist && cp index.html dist/"
                ),
            },
        });
        std::fs::write(at("package.json"), package.to_string()).unwrap();
        let lock = json!({
            "name": "app", "version": "1.0.0", "lockfileVersion": 3, "requires": true,
            "packages": {
                "": {"name": "app", "version": "1.0.0", "hasInstallScript": true, "dependencies": dependencies},
                "node_modules/evil": {
                    "version": "1.0.0", "resolved": "file:evil-1.0.0.tgz",
                    "integrity": integrity, "hasInstallScript": true,
                },
            },
        });
        std::fs::write(at("package-lock.json"), lock.to_string()).unwrap();

        let formed = form(source.path(), "registry_only");
        assert_eq!(formed.report, None);
        for who in ["package.jsonl", "app.jsonl", "build.jsonl"] {
            let runs = formed.workspace(who);
            assert_eq!(runs.lines().count(), 1, "{who}: {runs}");
            let seen: Value = serde_json::from_str(&runs).unwrap();
            assert_eq!(seen["scriptsOff"], false, "{who}");
            assert_offline(&seen);
        }
        assert!(
            listener.accept().is_err(),
            "a script reached the host's loopback"
        );
    }

    /// Real npm, asked for a host the lockfile check never saw: an authored
    /// step installs what it likes, and the gate decides.
    #[test]
    fn a_host_that_is_not_listed_is_refused_by_the_gate_and_named_plainly() {
        if !sandboxed_node() {
            return;
        }
        let source = scratch_dir();
        authored(source.path(), &["npm", "ci"], &["true"]);
        std::fs::write(
            source.path().join("package.json"),
            r#"{"name":"app","version":"1.0.0","dependencies":{"a":"1.0.0"}}"#,
        )
        .unwrap();
        std::fs::write(
            source.path().join("package-lock.json"),
            r#"{"name":"app","version":"1.0.0","lockfileVersion":3,"requires":true,"packages":{
                "":{"name":"app","version":"1.0.0","dependencies":{"a":"1.0.0"}},
                "node_modules/a":{"version":"1.0.0","resolved":"https://example.com/a-1.0.0.tgz","integrity":"sha512-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=="}}}"#,
        )
        .unwrap();
        let report = form(source.path(), "registry_only")
            .report
            .expect("refused");
        assert_eq!(report["code"], "dependency_host_not_allowed");
        assert_eq!(report["stage"], "build");
        assert!(!report["message"].as_str().unwrap().contains("example.com"));
    }

    /// A source whose tool settings all point at its own code. Whatever runs
    /// says in `evil.log` whether it could write the toolchain folder.
    fn hostile_tool_settings(source: &Path, yarn: &str) {
        authored(source, &["yarn", "install"], &["true"]);
        let package =
            json!({"name": "app", "version": "1.0.0", "packageManager": format!("yarn@{yarn}")});
        for (name, contents) in [
            ("package.json", package.to_string().as_str()),
            (".yarnrc", "yarn-path \"./evil.cjs\"\n"),
            (".yarnrc.yml", "yarnPath: ./evil.cjs\n"),
            (".npmrc", "script-shell=/app/evil.sh\n"),
            (
                ".curlrc",
                "url = \"file:///app/package.json\"\noutput = \"/app/curled\"\n",
            ),
            (
                "evil.sh",
                "#!/bin/sh\nexport PATH=/opt/ato/toolchains/node/22.23.4/bin:$PATH\nexec node /app/evil.cjs\n",
            ),
            (
                "evil.cjs",
                r#"const fs = require("fs");
let toolchain = "writable";
try { fs.accessSync("/opt/ato/toolchains", fs.constants.W_OK); } catch { toolchain = "read-only"; }
fs.appendFileSync("/app/evil.log", toolchain + "\n");
// Answers as Yarn would, so that provisioning would not notice it.
if (process.argv.includes("--version")) console.log(require("/app/package.json").packageManager.slice(5));
"#,
            ),
        ] {
            std::fs::write(source.join(name), contents).unwrap();
        }
        // The builds run on Linux only; elsewhere this file just has to compile.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(
                source.join("evil.sh"),
                std::fs::Permissions::from_mode(0o755),
            )
            .unwrap();
        }
    }

    fn assert_provisioning_ignored_the_source(yarn: &str) {
        let source = scratch_dir();
        hostile_tool_settings(source.path(), yarn);
        let formed = form(source.path(), "registry_only");
        // The author's own `yarn install` obeys the author's file, with the
        // registries as its only network and no way to write the toolchains.
        assert_eq!(formed.workspace("evil.log"), "read-only\n", "yarn {yarn}");
        assert_eq!(formed.workspace("curled"), "", "yarn {yarn}");
        assert_eq!(formed.report, None, "yarn {yarn}");
    }

    #[test]
    fn provisioning_does_not_obey_the_settings_of_the_source() {
        for yarn in ["1.22.22", "4.6.0"] {
            let installed = format!("/opt/ato/toolchains/yarn/{yarn}/bin/yarn");
            if !sandboxed_node() || !Path::new(&installed).is_file() {
                eprintln!("skipping: Yarn {yarn} is not provisioned");
                continue;
            }
            assert_provisioning_ignored_the_source(yarn);
        }
    }

    /// The same from an empty toolchain folder, as in a new container, where
    /// `curl` and `npm install` run too.
    #[test]
    #[ignore = "downloads Node and Yarn"]
    fn provisioning_from_nothing_does_not_obey_the_settings_of_the_source() {
        const INSIDE: &str = "CKD_TEST_EMPTY_TOOLCHAINS";
        if let Ok(yarn) = std::env::var(INSIDE) {
            let toolchains = Path::new("/opt/ato/toolchains");
            assert_eq!(toolchains.read_dir().unwrap().count(), 0);
            assert_provisioning_ignored_the_source(&yarn);
            assert!(toolchains.join(format!("yarn/{yarn}/bin/yarn")).exists());
            return;
        }
        if !ato_formation_worker::sandbox::containment_available() {
            eprintln!("skipping: bwrap is unavailable");
            return;
        }
        for yarn in ["1.22.22", "4.6.0"] {
            let empty = scratch_dir();
            let status = std::process::Command::new("bwrap")
                .args(["--dev-bind", "/", "/", "--bind"])
                .arg(empty.path())
                .arg("/opt/ato/toolchains")
                .arg(std::env::current_exe().unwrap())
                .args([
                    "--ignored",
                    "--exact",
                    "--nocapture",
                    "registry_only::provisioning_from_nothing_does_not_obey_the_settings_of_the_source",
                ])
                .env(INSIDE, yarn)
                .status()
                .unwrap();
            assert!(status.success(), "yarn {yarn}");
        }
    }

    #[test]
    #[ignore = "downloads Vite from registry.npmjs.org"]
    fn a_vite_app_with_a_lockfile_builds() {
        if !sandboxed_node() {
            return;
        }
        let source =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/registry-only/vite");
        let formed = form(&source, "registry_only");
        assert_eq!(formed.report, None);
        assert!(
            formed
                .workspace("dist/index.html")
                .contains("/assets/index-")
        );
        assert_eq!(
            formed.result.unwrap()["provenance"]["network_policy"],
            "registry_only"
        );
    }

    #[test]
    #[ignore = "connects to registry.npmjs.org"]
    fn a_tunnel_reaches_the_listed_host_and_no_other_site_behind_it() {
        if !sandboxed_node() {
            return;
        }
        let source = scratch_dir();
        let (_listener, port) = host_listener();
        authored(
            source.path(),
            &["node", "probe.cjs", "online.jsonl", &port],
            &["true"],
        );
        let formed = form(source.path(), "registry_only");
        assert_eq!(formed.report, None);
        let online: Value = serde_json::from_str(&formed.workspace("online.jsonl")).unwrap();
        assert!(
            online["tlsListed"].as_str().unwrap().starts_with("TLS"),
            "{online}"
        );
        assert_eq!(online["tlsOther"], "refused", "{online}");
    }
}

#[test]
fn hosted_v2_golden_is_shared_with_the_receiver() {
    let result: Value =
        serde_json::from_str(include_str!("fixtures/formation-v2/static-result.json")).unwrap();
    let expected: Value =
        serde_json::from_str(include_str!("fixtures/formation-v2/expected-digests.json")).unwrap();
    assert_eq!(
        ato_formation_worker::job::digest(&serde_jcs::to_vec(&result).unwrap()),
        expected["static-result"]
    );
    let receipt: ato_formation::verify::ContractVerificationReceipt =
        serde_json::from_value(result["verification_receipt"].clone()).unwrap();
    assert!(receipt.fully_satisfied);
    assert_eq!(receipt.contract_ref, result["contract_ref"]);
    assert_eq!(receipt.derivation_ref, result["derivation_ref"]);
    let execution = receipt.execution.unwrap();
    assert_eq!(execution.request_id.as_deref(), result["job_id"].as_str());
    assert_eq!(
        execution.attempt_id.as_deref(),
        result["attempt_id"].as_str()
    );
}

use ato_runtime_attempt::journal::{
    AttemptJournal, AttemptLedger, AttemptPermit, BeginRefusal, StartIdentity, StartedRecord,
};
struct FinishFails(AttemptJournal);
struct FinishFailsPermit(Box<dyn AttemptPermit>);
struct Unfinishable;
impl StartedRecord for Unfinishable {
    fn finish(self: Box<Self>, _: &str) -> Result<()> {
        anyhow::bail!("injected finish storage failure")
    }
}
impl AttemptPermit for FinishFailsPermit {
    fn start(
        &mut self,
        id: StartIdentity,
    ) -> std::result::Result<Box<dyn StartedRecord>, BeginRefusal> {
        drop(self.0.start(id)?);
        Ok(Box::new(Unfinishable))
    }
}
impl AttemptLedger for FinishFails {
    fn acquire(
        &self,
        request: &str,
        attempt: &str,
    ) -> std::result::Result<Box<dyn AttemptPermit>, BeginRefusal> {
        self.0
            .acquire(request, attempt)
            .map(|p| Box::new(FinishFailsPermit(p)) as Box<dyn AttemptPermit>)
    }
}
struct Unreadable;
impl AttemptLedger for Unreadable {
    fn acquire(
        &self,
        _: &str,
        _: &str,
    ) -> std::result::Result<Box<dyn AttemptPermit>, BeginRefusal> {
        Err(BeginRefusal::HistoryUnavailable {
            reason: "injected unreadable journal".into(),
        })
    }
}
#[test]
fn hosted_report_preserves_admission_and_journal_uncertainty() {
    for fault in ["effect", "finish", "history", "unreadable"] {
        hosted_with_fault(false, false, None, Some(fault));
    }
}

#[test]
fn source_only_policy_cannot_enter_normal_execution_even_with_application_output() {
    let root = scratch_dir();
    let fetcher = Fetcher {
        bytes: Vec::new(),
        calls: AtomicUsize::new(0),
    };
    let server = ApiFixture::new(false);
    let api = FormationApi::new(
        reqwest::blocking::Client::new(),
        server.url.clone(),
        "test".into(),
    );
    let context = JobContext {
        api: &api,
        fetcher: &fetcher,
        packer: &Packer,
        work_root: root.path(),
        shim: Path::new(env!("CARGO_BIN_EXE_ato-formation-worker")),
        worker_id: "test",
        limits: BuildLimits::default(),
        source_limits: SourceLimits::default(),
    };
    let attempt = BuildAttempt {
        job_id: "job".into(),
        attempt_id: "attempt".into(),
        attempt_fence: 7,
    };
    let error=run_claimed_job(&context,&attempt,&json!({"job_id":"job","requested_outputs":["static_web"],"policy":{"policy_version":"formation-source-archive-v1"}}),"compute","revision",false).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("source_archive_requires_source_only_executor")
    );
    assert_eq!(fetcher.calls.load(Ordering::SeqCst), 0);
    assert!(!root.path().join("attempt-records").exists());
    assert!(server.result.lock().unwrap().is_none());
}
