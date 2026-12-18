//! Unix transport/process fixtures only; no body-schema approval or real manager access.
#[path = "../src/vault/aead.rs"]
pub mod existing_aead;
pub mod vault {
    pub use crate::existing_aead as aead;
}
#[expect(
    dead_code,
    reason = "This supervisor harness borrows the codec without body JSON helpers"
)]
#[path = "../src/firewall_migration/analysis_protocol.rs"]
pub mod analysis_protocol;
#[path = "../src/firewall_migration/artifact.rs"]
pub mod artifact;
#[cfg_attr(
    unix,
    expect(unused_imports, reason = "Supervisor harness omits review transport")
)]
#[cfg_attr(
    unix,
    expect(
        dead_code,
        reason = "Supervisor harness borrows controller without review transport"
    )
)]
#[path = "../src/firewall_migration/controller.rs"]
pub mod controller;
pub mod firewall_migration {
    pub use crate::{analysis_protocol, artifact, controller};
}

#[cfg(all(test, unix))]
mod tests {
    use super::{
        analysis_protocol::{ArtifactRef, Hello, Identity, OutputFormat, OutputSlot, Purpose},
        controller::*,
    };
    use sha2::{Digest, Sha256};
    use std::{
        fs,
        os::unix::fs::PermissionsExt,
        path::{Path, PathBuf},
        sync::{
            atomic::{AtomicBool, Ordering},
            Arc,
        },
        time::Duration,
    };
    const SOURCE: &[u8] = b"abc";
    fn identity() -> Identity {
        Identity {
            project_id: "project".into(),
            snapshot_id: "snapshot".into(),
            job_id: "job".into(),
            process_token: "native_token".into(),
            attempt: 1,
            generation: 1,
        }
    }
    fn hello() -> Hello {
        Hello {
            purpose: Purpose::Discover,
            source: ArtifactRef {
                artifact_id: "source".into(),
                sha256: hex::encode(Sha256::digest(SOURCE)),
                byte_length: SOURCE.len() as u64,
            },
            analysis_inputs: None,
            output_slot: OutputSlot {
                artifact_id: "planned_native_output".into(),
                format: OutputFormat::SourceInventory,
            },
        }
    }
    fn limits() -> Timeouts {
        Timeouts {
            startup: Duration::from_secs(2),
            overall: Duration::from_secs(3),
        }
    }
    fn repo() -> PathBuf {
        let f = Path::new(file!());
        if f.is_absolute() {
            f.parent()
                .unwrap()
                .parent()
                .unwrap()
                .parent()
                .unwrap()
                .into()
        } else {
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .parent()
                .unwrap()
                .into()
        }
    }
    struct Peer {
        _root: tempfile::TempDir,
        path: PathBuf,
        report: PathBuf,
        pid: PathBuf,
        child: PathBuf,
        admit: PathBuf,
    }
    impl Peer {
        fn new(mode: &str) -> Self {
            let root = tempfile::Builder::new()
                .permissions(fs::Permissions::from_mode(0o700))
                .tempdir()
                .unwrap();
            let path = root.path().join("trusted-peer");
            let report = root.path().join("metadata.json");
            let pid = root.path().join("pid");
            let child = root.path().join("descendant");
            let admit = root.path().join("admitted");
            let runtime = repo()
                .join("sidecar/.venv/bin/python")
                .canonicalize()
                .expect("preinstalled runtime required; never installed by tests");
            let script=format!("#!{} -I\nimport sys\nsys.dont_write_bytecode=True\nMODE={}\nREPORT={}\nPID={}\nCHILD={}\nADMIT={}\n{}",runtime.display(),serde_json::to_string(mode).unwrap(),serde_json::to_string(report.to_str().unwrap()).unwrap(),serde_json::to_string(pid.to_str().unwrap()).unwrap(),serde_json::to_string(child.to_str().unwrap()).unwrap(),serde_json::to_string(admit.to_str().unwrap()).unwrap(),PEER);
            fs::write(&path, script).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
            Self {
                _root: root,
                path,
                report,
                pid,
                child,
                admit,
            }
        }
        fn start(&self, t: Timeouts, cancel: Arc<AtomicBool>) -> Result<Session, Error> {
            Controller::new(self.path.clone())?.begin(&identity(), hello(), SOURCE, None, t, cancel)
        }
        fn pid(&self) -> i32 {
            fs::read_to_string(&self.pid).unwrap().parse().unwrap()
        }
    }
    // Trusted STATIC adversarial peer script, not source code or a production script API.
    // Only PID/environment/stdio booleans are written; received source/results NEVER go to files.
    const PEER: &str = r#"
import os,json,struct,hashlib,time,select
with open(PID+'.new','w') as f:f.write(str(os.getpid()))
os.replace(PID+'.new',PID) # metadata-only PID publication is atomic under timeout/kill
def exact(n):
 b=b''
 while len(b)<n:
  q=os.read(0,n-len(b))
  if not q: raise SystemExit(80)
  b+=q
 return b
def read(tag):
 h=exact(13)
 if h[:4]!=b'FWA1' or h[4:5]!=tag: raise SystemExit(81)
 return exact(struct.unpack('>Q',h[5:])[0])
h=json.loads(read(b'J'))
def emit(kind,seq,payload,wrong=False):
 d={k:h[k] for k in ['version','project_id','snapshot_id','job_id','process_token','attempt','generation']}
 d.update(kind=kind,sequence=seq,payload=payload)
 if wrong:d['process_token']='foreign'
 b=json.dumps(d,separators=(',',':')).encode();os.write(1,b'FWA1J'+struct.pack('>Q',len(b))+b)
allowed_env={'LC_ALL','LC_CTYPE'}
if sys.platform=='darwin':allowed_env.add('__CF_USER_TEXT_ENCODING') # platform/runtime-added locale metadata
report={'argv_ok':sys.argv[1:]==['-I','-B','-u','-m','ccie_sidecar.firewall_migration.analysis_worker'],'env_ok':not(set(os.environ)-allowed_env),'cwd_empty':not os.listdir('.'),'private_stdio':not os.isatty(0) and not os.isatty(1),'own_group':os.getpid()==os.getpgrp()}
if MODE=='before_ready':
 report['source_early']=bool(select.select([0],[],[],0.08)[0])
report['env_extra_names']=sorted(set(os.environ)-allowed_env)
open(REPORT,'w').write(json.dumps(report))
if MODE=='stall_ready':time.sleep(30)
if MODE=='wrong_ready':
 emit('ready',0,{},True);time.sleep(30)
emit('ready',0,{})
if MODE=='stall_input':
 exact(13) # consume ONLY B header; source body must block in parent private pipe
 report['input_header_seen']=True
 with open(REPORT,'w') as f:f.write(json.dumps(report))
 time.sleep(30)
source=read(b'B')
if h['payload']['analysis_inputs'] is not None:read(b'B')
if os.read(0,1)!=b'':raise SystemExit(82)
if MODE=='stall_output':time.sleep(30)
if MODE=='error':emit('error',1,{'code':'invalid_source'});raise SystemExit(2)
if MODE=='fork':
 p=os.fork()
 if p==0:
  f=os.open('/dev/null',os.O_RDWR)
  for n in [0,1,2]:os.dup2(f,n)
  time.sleep(30);os._exit(0)
 open(CHILD,'w').write(str(p))
body=b'{}';digest=hashlib.sha256(body).hexdigest()
if MODE=='bad_hash':digest='a'*64
emit('output',1,{'artifact_id':h['payload']['output_slot']['artifact_id'],'format':h['payload']['output_slot']['format'],'byte_length':len(body),'sha256':digest},MODE=='wrong_output')
if MODE=='gate_body':
 while not os.path.exists(ADMIT):time.sleep(0.005)
if MODE=='stall_body':time.sleep(30)
os.write(1,b'FWA1B'+struct.pack('>Q',len(body)))
if MODE=='truncated':os.write(1,body[:1]);raise SystemExit(0)
os.write(1,body);emit('completed',2,{'result_sha256':digest})
if MODE=='extra':os.write(1,b'\n')
if MODE=='stall_exit':time.sleep(30)
raise SystemExit(7 if MODE=='nonzero' else 0)
"#;
    fn reaped(pid: i32) {
        let mut status = 0;
        assert_eq!(
            unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) },
            -1
        );
        assert_eq!(
            std::io::Error::last_os_error().raw_os_error(),
            Some(libc::ECHILD)
        );
    }
    fn no_live_descendant(pid: i32) {
        if unsafe { libc::kill(pid, 0) } < 0 {
            return;
        }
        let state = std::process::Command::new("/bin/ps")
            .args(["-o", "stat=", "-p", &pid.to_string()])
            .output()
            .unwrap();
        let state = String::from_utf8_lossy(&state.stdout);
        assert!(
            state.trim().is_empty() || state.trim().starts_with('Z'),
            "owned descendant still running"
        );
    }
    #[test]
    fn exact_exchange_uses_private_cwd_environment_fixed_argv_and_owned_group() {
        let peer = Peer::new("before_ready");
        let mut session = peer
            .start(limits(), Arc::new(AtomicBool::new(false)))
            .unwrap();
        let header = session.receive_header().unwrap();
        assert_eq!(header.artifact_id, "planned_native_output");
        let received = session.read_output().unwrap();
        assert_eq!(received.bytes.as_slice(), b"{}");
        assert_eq!(received.output.sha256, hex::encode(Sha256::digest(b"{}")));
        let report: serde_json::Value =
            serde_json::from_slice(&fs::read(&peer.report).unwrap()).unwrap();
        for key in [
            "argv_ok",
            "env_ok",
            "cwd_empty",
            "private_stdio",
            "own_group",
        ] {
            assert_eq!(
                report[key], true,
                "failed native fixture property {key}; extra environment names {:?}",
                report["env_extra_names"]
            );
        }
        assert_eq!(report["source_early"], false);
        reaped(peer.pid());
    }
    #[test]
    fn header_is_returned_before_body_so_native_caller_can_persist_admission() {
        let peer = Peer::new("gate_body");
        let mut session = peer
            .start(limits(), Arc::new(AtomicBool::new(false)))
            .unwrap();
        let header = session.receive_header().unwrap();
        assert_eq!(header.byte_length, 2);
        fs::write(&peer.admit, b"native admission marker, not source/result").unwrap();
        assert_eq!(session.read_output().unwrap().bytes.as_slice(), b"{}");
        reaped(peer.pid());
    }
    #[test]
    fn source_hash_mismatch_and_bad_native_configuration_reject_before_spawn() {
        let peer = Peer::new("success");
        let controller = Controller::new(peer.path.clone()).unwrap();
        let mut bad = hello();
        bad.source.sha256 = "a".repeat(64);
        assert_eq!(
            controller
                .begin(
                    &identity(),
                    bad,
                    SOURCE,
                    None,
                    limits(),
                    Arc::new(AtomicBool::new(false))
                )
                .err()
                .unwrap(),
            Error::Input
        );
        assert!(!peer.pid.exists());
        assert!(Controller::new(PathBuf::from("python")).is_err());
        assert!(Controller::new(peer._root.path().into()).is_err());
    }
    #[test]
    fn wrong_ready_and_output_identity_reject_and_reap_without_body_acceptance() {
        let peer = Peer::new("wrong_ready");
        assert_eq!(
            peer.start(limits(), Arc::new(AtomicBool::new(false)))
                .err()
                .unwrap(),
            Error::Protocol
        );
        reaped(peer.pid());
        let peer = Peer::new("wrong_output");
        let mut session = peer
            .start(limits(), Arc::new(AtomicBool::new(false)))
            .unwrap();
        assert_eq!(session.receive_header().unwrap_err(), Error::Protocol);
        drop(session);
        reaped(peer.pid());
    }
    #[test]
    fn body_digest_truncation_extra_bytes_and_nonzero_exit_never_return_payload() {
        for mode in ["bad_hash", "truncated", "extra", "nonzero"] {
            let peer = Peer::new(mode);
            let mut session = peer
                .start(limits(), Arc::new(AtomicBool::new(false)))
                .unwrap();
            session.receive_header().unwrap();
            assert!(session.read_output().is_err(), "accepted {mode}");
            reaped(peer.pid());
        }
    }
    #[test]
    fn safe_worker_error_requires_terminal_exchange_and_is_not_a_result() {
        let peer = Peer::new("error");
        let mut session = peer
            .start(limits(), Arc::new(AtomicBool::new(false)))
            .unwrap();
        assert!(matches!(session.receive_header(), Err(Error::Worker(_))));
        drop(session);
        reaped(peer.pid());
    }
    #[test]
    fn startup_body_exit_and_caller_admission_wait_share_finite_deadlines() {
        let short = Timeouts {
            startup: Duration::from_secs(1),
            overall: Duration::from_secs(2),
        };
        let peer = Peer::new("stall_ready");
        assert_eq!(
            peer.start(short, Arc::new(AtomicBool::new(false)))
                .err()
                .unwrap(),
            Error::Timeout
        );
        if peer.pid.is_file() {
            reaped(peer.pid());
        } // startup may expire before fixture reports PID
        for mode in ["stall_body", "stall_exit"] {
            let peer = Peer::new(mode);
            let mut session = peer.start(short, Arc::new(AtomicBool::new(false))).unwrap();
            session.receive_header().unwrap();
            assert_eq!(session.read_output().err().unwrap(), Error::Timeout);
            reaped(peer.pid());
        }
        let peer = Peer::new("success");
        let mut session = peer.start(short, Arc::new(AtomicBool::new(false))).unwrap();
        session.receive_header().unwrap();
        std::thread::sleep(Duration::from_millis(2100));
        assert_eq!(session.read_output().err().unwrap(), Error::Timeout);
        reaped(peer.pid());
    }
    #[test]
    fn observed_cancel_is_sticky_and_drop_synchronously_reaps() {
        let peer = Peer::new("stall_output");
        let cancel = Arc::new(AtomicBool::new(false));
        let mut session = peer.start(limits(), cancel.clone()).unwrap();
        cancel.store(true, Ordering::Release);
        assert_eq!(session.receive_header().unwrap_err(), Error::Cancelled);
        cancel.store(false, Ordering::Release);
        assert_eq!(session.receive_header().unwrap_err(), Error::Cancelled);
        drop(session);
        reaped(peer.pid());
        let peer = Peer::new("stall_output");
        let session = peer
            .start(limits(), Arc::new(AtomicBool::new(false)))
            .unwrap();
        let pid = peer.pid();
        drop(session);
        reaped(pid);
    }
    #[test]
    fn silent_peer_cancel_is_polled_and_owned_group_descendants_are_killed() {
        let peer = Peer::new("stall_body");
        let cancel = Arc::new(AtomicBool::new(false));
        let mut session = peer.start(limits(), cancel.clone()).unwrap();
        session.receive_header().unwrap();
        let stop = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            cancel.store(true, Ordering::Release);
        });
        assert_eq!(session.read_output().err().unwrap(), Error::Cancelled);
        stop.join().unwrap();
        reaped(peer.pid());
        let peer = Peer::new("fork");
        let mut session = peer
            .start(limits(), Arc::new(AtomicBool::new(false)))
            .unwrap();
        session.receive_header().unwrap();
        let received = session.read_output().unwrap();
        assert_eq!(received.group_signal, GroupSignal::Delivered);
        reaped(peer.pid());
        let descendant = fs::read_to_string(&peer.child).unwrap().parse().unwrap();
        no_live_descendant(descendant);
    }
    #[test]
    fn actual_preinstalled_isolated_worker_discovery_returns_transport_not_approval() {
        let runtime = repo().join("sidecar/.venv/bin/python");
        assert!(runtime.is_file());
        let source=b"config firewall address\n edit a\n  set subnet 192.0.2.1 255.255.255.255\n next\nend\n";
        let mut h = hello();
        h.source.byte_length = source.len() as u64;
        h.source.sha256 = hex::encode(Sha256::digest(source));
        let mut session = Controller::new(runtime)
            .unwrap()
            .begin(
                &identity(),
                h,
                source,
                None,
                Timeouts {
                    startup: Duration::from_secs(10),
                    overall: Duration::from_secs(20),
                },
                Arc::new(AtomicBool::new(false)),
            )
            .unwrap();
        session.receive_header().unwrap();
        let result = session.read_output().unwrap();
        let body: serde_json::Value = serde_json::from_slice(&result.bytes).unwrap();
        assert_eq!(body["kind"], "source_discovery");
        assert_eq!(body["assessment_only"], true);
        assert_eq!(body["execution_admitted"], false);
        assert_eq!(body["effective_resolved"], false);
    }
    #[test]
    fn actual_worker_invalid_source_has_safe_error_and_no_payload() {
        let runtime = repo().join("sidecar/.venv/bin/python");
        let source = b"\xff";
        let mut h = hello();
        h.source.byte_length = 1;
        h.source.sha256 = hex::encode(Sha256::digest(source));
        let mut session = Controller::new(runtime)
            .unwrap()
            .begin(
                &identity(),
                h,
                source,
                None,
                Timeouts {
                    startup: Duration::from_secs(10),
                    overall: Duration::from_secs(20),
                },
                Arc::new(AtomicBool::new(false)),
            )
            .unwrap();
        assert!(matches!(
            session.receive_header(),
            Err(Error::Worker(
                super::analysis_protocol::ErrorCode::InvalidSource
            ))
        ));
    }
    #[test]
    fn native_nonreaping_observation_preserves_pid_until_terminal_group_cleanup() {
        use std::os::unix::process::CommandExt;
        let mut child = std::process::Command::new("/usr/bin/true")
            .process_group(0)
            .spawn()
            .unwrap();
        for _ in 0..2 {
            loop {
                let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
                let n = unsafe {
                    libc::waitid(
                        libc::P_PID,
                        child.id(),
                        &mut info,
                        libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
                    )
                };
                assert_eq!(n, 0);
                let pid = unsafe { info.si_pid() };
                if pid != 0 {
                    assert_eq!(pid, child.id() as i32);
                    break;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        let n = unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL) };
        if n < 0 {
            let errno = std::io::Error::last_os_error().raw_os_error();
            assert!(
                errno == Some(libc::ESRCH)
                    || (cfg!(target_os = "macos") && errno == Some(libc::EPERM))
            );
        }
        assert!(child.wait().unwrap().success());
    }
    #[test]
    fn leader_only_group_permission_is_reported_as_uncertain_not_tree_proof() {
        let peer = Peer::new("success");
        let mut session = peer
            .start(limits(), Arc::new(AtomicBool::new(false)))
            .unwrap();
        session.receive_header().unwrap();
        let received = session.read_output().unwrap();
        if cfg!(target_os = "macos") {
            assert_eq!(received.group_signal, GroupSignal::PermissionUnconfirmed);
        } else {
            assert!(matches!(
                received.group_signal,
                GroupSignal::Delivered | GroupSignal::Absent
            ));
        }
        reaped(peer.pid());
    }
    #[test]
    fn externally_reaped_leader_is_not_reused_as_signal_authority() {
        let peer = Peer::new("success");
        let mut session = peer
            .start(limits(), Arc::new(AtomicBool::new(false)))
            .unwrap();
        session.receive_header().unwrap();
        let pid = peer.pid();
        let mut status = 0;
        assert_eq!(unsafe { libc::waitpid(pid, &mut status, 0) }, pid);
        assert_eq!(session.read_output().err().unwrap(), Error::Cleanup);
        reaped(pid);
    }
    #[test]
    fn blocked_input_writes_obey_deadline_and_cancel_without_source_files() {
        for cancelling in [false, true] {
            let peer = Peer::new("stall_input");
            let bytes = vec![7; 1024 * 1024];
            let mut h = hello();
            h.source.byte_length = bytes.len() as u64;
            h.source.sha256 = hex::encode(Sha256::digest(&bytes));
            let flag = Arc::new(AtomicBool::new(false));
            let handle = if cancelling {
                let f = flag.clone();
                let report = peer.report.clone();
                Some(std::thread::spawn(move || {
                    let deadline = std::time::Instant::now() + Duration::from_secs(2);
                    loop {
                        let seen = fs::read(&report)
                            .ok()
                            .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
                            .is_some_and(|v| v["input_header_seen"] == true);
                        if seen || std::time::Instant::now() >= deadline {
                            f.store(true, Ordering::Release);
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(5));
                    }
                }))
            } else {
                None
            };
            let result = Controller::new(peer.path.clone()).unwrap().begin(
                &identity(),
                h,
                &bytes,
                None,
                Timeouts {
                    startup: Duration::from_secs(2),
                    overall: Duration::from_secs(3),
                },
                flag,
            );
            assert_eq!(
                result.err().unwrap(),
                if cancelling {
                    Error::Cancelled
                } else {
                    Error::Timeout
                }
            );
            if let Some(handle) = handle {
                handle.join().unwrap();
            }
            let report: serde_json::Value =
                serde_json::from_slice(&fs::read(&peer.report).unwrap()).unwrap();
            assert_eq!(report["input_header_seen"], true); // actual blocked B write, not startup delay
            reaped(peer.pid());
        }
    }
    #[test]
    fn cancelled_and_invalid_deadlines_fail_before_child_creation() {
        let peer = Peer::new("success");
        let controller = Controller::new(peer.path.clone()).unwrap();
        assert_eq!(
            controller
                .begin(
                    &identity(),
                    hello(),
                    SOURCE,
                    None,
                    limits(),
                    Arc::new(AtomicBool::new(true))
                )
                .err()
                .unwrap(),
            Error::Cancelled
        );
        for invalid in [
            Timeouts {
                startup: Duration::ZERO,
                overall: Duration::from_secs(1),
            },
            Timeouts {
                startup: Duration::MAX,
                overall: Duration::MAX,
            },
        ] {
            assert_eq!(
                controller
                    .begin(
                        &identity(),
                        hello(),
                        SOURCE,
                        None,
                        invalid,
                        Arc::new(AtomicBool::new(false))
                    )
                    .err()
                    .unwrap(),
                Error::Input
            );
        }
        assert!(!peer.pid.exists());
    }
    #[test]
    fn controller_errors_are_owned_and_do_not_format_raw_io_or_source() {
        for e in [
            Error::Input,
            Error::Unsupported,
            Error::Startup,
            Error::Protocol,
            Error::Io,
            Error::Timeout,
            Error::Cancelled,
            Error::Exit,
            Error::Cleanup,
            Error::State,
        ] {
            assert!(e.to_string().starts_with("FW_CONTROLLER_"));
            assert_eq!(format!("{e:?}"), e.to_string());
        }
    }
}
#[cfg(all(test, not(unix)))]
#[test]
fn no_unsafe_nonunix_process_fallback() {
    assert!(matches!(
        controller::Controller::new("unused".into()),
        Err(controller::Error::Unsupported)
    ));
}
