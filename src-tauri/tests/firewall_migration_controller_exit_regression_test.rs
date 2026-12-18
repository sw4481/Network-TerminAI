//! A valid error frame does not turn signal termination into a normal worker error exit.
#[path = "../src/vault/aead.rs"]
pub mod existing_aead;
pub mod vault {
    pub use crate::existing_aead as aead;
}
#[expect(
    dead_code,
    reason = "This exit harness borrows the codec without body JSON helpers"
)]
#[path = "../src/firewall_migration/analysis_protocol.rs"]
pub mod analysis_protocol;
#[path = "../src/firewall_migration/artifact.rs"]
pub mod artifact;
#[cfg_attr(
    unix,
    expect(unused_imports, reason = "Exit harness omits review transport")
)]
#[cfg_attr(
    unix,
    expect(
        dead_code,
        reason = "Exit harness borrows controller without review transport"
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
        analysis_protocol::{
            ArtifactRef, ErrorCode, Hello, Identity, OutputFormat, OutputSlot, Purpose,
        },
        controller::{Controller, Error, Timeouts},
    };
    use sha2::{Digest, Sha256};
    use std::{
        fs,
        os::unix::fs::PermissionsExt,
        path::{Path, PathBuf},
        sync::{atomic::AtomicBool, Arc},
        time::Duration,
    };
    fn runtime() -> PathBuf {
        let f = Path::new(file!());
        let repo = if f.is_absolute() {
            f.parent()
                .unwrap()
                .parent()
                .unwrap()
                .parent()
                .unwrap()
                .to_owned()
        } else {
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .parent()
                .unwrap()
                .to_owned()
        };
        repo.join("sidecar/.venv/bin/python")
            .canonicalize()
            .expect("existing runtime only; no installation")
    }
    fn run(mode: &str) -> Error {
        let temp = tempfile::Builder::new()
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir()
            .unwrap();
        let path = temp.path().join("trusted-exit-peer");
        let script = format!(
            "#!{} -I\nimport sys\nsys.dont_write_bytecode=True\nMODE={}\n{}",
            runtime().display(),
            serde_json::to_string(mode).unwrap(),
            PEER
        );
        fs::write(&path, script).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        let identity = Identity {
            project_id: "project".into(),
            snapshot_id: "snapshot".into(),
            job_id: "job".into(),
            process_token: "native_token".into(),
            attempt: 1,
            generation: 1,
        };
        let source = b"abc";
        let hello = Hello {
            purpose: Purpose::Discover,
            source: ArtifactRef {
                artifact_id: "source".into(),
                sha256: hex::encode(Sha256::digest(source)),
                byte_length: 3,
            },
            analysis_inputs: None,
            output_slot: OutputSlot {
                artifact_id: "planned_output".into(),
                format: OutputFormat::SourceInventory,
            },
        };
        let mut session = Controller::new(path)
            .unwrap()
            .begin(
                &identity,
                hello,
                source,
                None,
                Timeouts {
                    startup: Duration::from_secs(2),
                    overall: Duration::from_secs(5),
                },
                Arc::new(AtomicBool::new(false)),
            )
            .unwrap();
        session.receive_header().unwrap_err()
    }
    const PEER: &str = r#"
import os,json,struct,signal
def exact(n):
 b=b''
 while len(b)<n:
  q=os.read(0,n-len(b))
  if not q:raise SystemExit(80)
  b+=q
 return b
def read(tag):
 h=exact(13)
 if h[:4]!=b'FWA1' or h[4:5]!=tag:raise SystemExit(81)
 return exact(struct.unpack('>Q',h[5:])[0])
h=json.loads(read(b'J'))
def emit(kind,seq,payload):
 d={k:h[k] for k in ['version','project_id','snapshot_id','job_id','process_token','attempt','generation']}
 d.update(kind=kind,sequence=seq,payload=payload)
 b=json.dumps(d,separators=(',',':')).encode();os.write(1,b'FWA1J'+struct.pack('>Q',len(b))+b)
emit('ready',0,{})
read(b'B')
if os.read(0,1)!=b'':raise SystemExit(82)
emit('error',1,{'code':'invalid_source'})
if MODE=='signal':os.kill(os.getpid(),signal.SIGTERM)
raise SystemExit(2 if MODE=='nonzero' else 0)
"#;
    #[test]
    fn valid_error_and_real_nonzero_exit_remain_typed_worker_error() {
        assert_eq!(run("nonzero"), Error::Worker(ErrorCode::InvalidSource));
    }
    #[test]
    fn valid_error_then_signal_termination_is_abnormal_not_worker_error() {
        assert_eq!(run("signal"), Error::Exit);
    }
    #[test]
    fn valid_error_then_zero_exit_is_not_normal_error_protocol() {
        assert_eq!(run("zero"), Error::Exit);
    }
}
