//! Local owned fixtures only; no encoder or source/model execution.
#![cfg(target_os = "macos")]
use crate::courses::media::*;
use sha2::{Digest, Sha256};
use std::{
    os::unix::fs::{symlink, PermissionsExt},
    path::Path,
};
fn tool(path: &Path) -> TrustedTool {
    TrustedTool {
        path: path.to_path_buf(),
        sha256: hex::encode(Sha256::digest(std::fs::read(path).unwrap())),
    }
}
fn fixture(root: &Path) -> ToolConfig {
    let parent = root.join("tools");
    std::fs::create_dir(&parent).unwrap();
    let encoder = parent.join("ffmpeg");
    std::fs::write(&encoder, std::fs::read("/usr/bin/true").unwrap()).unwrap();
    std::fs::set_permissions(&encoder, std::fs::Permissions::from_mode(0o500)).unwrap();
    let font = parent.join("font");
    std::fs::write(&font, b"metadata fixture; never rendered").unwrap();
    ToolConfig {
        tools: [
            ("say", tool(Path::new("/usr/bin/say"))),
            ("afconvert", tool(Path::new("/usr/bin/afconvert"))),
            ("ffmpeg", tool(&encoder)),
            ("font", tool(&font)),
        ]
        .into_iter()
        .map(|(k, v)| (k.into(), v))
        .collect(),
        voice: "Samantha".into(),
        license_acknowledged: true,
    }
}
#[test]
fn configuration_rejects_writable_and_symlink_ancestors_and_hardlinked_tools() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let mut config = fixture(&root);
    config.verify().unwrap();
    let parent = root.join("tools");
    std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o777)).unwrap();
    assert!(
        config.verify().is_err(),
        "world-writable ancestor must not authorize executable paths"
    );
    std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o755)).unwrap();
    let original = config.tools["ffmpeg"].path.clone();
    symlink(&parent, root.join("alias")).unwrap();
    config.tools.get_mut("ffmpeg").unwrap().path = root.join("alias/ffmpeg");
    assert!(
        config.verify().is_err(),
        "symlink ancestor must reject even with matching file hash"
    );
    config.tools.get_mut("ffmpeg").unwrap().path = original.clone();
    std::fs::hard_link(&original, parent.join("hardlink")).unwrap();
    assert!(
        config.verify().is_err(),
        "hardlinked configured tool must reject"
    );
}
#[test]
fn configuration_rejects_darwin_allow_acl_even_when_posix_mode_is_safe() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let config = fixture(&root);
    config.verify().unwrap();
    let parent = root.join("tools");
    let status = std::process::Command::new("/bin/chmod")
        .args(["+a", "everyone allow add_file,delete_child"])
        .arg(&parent)
        .status()
        .unwrap();
    assert!(status.success());
    let checked = config.verify();
    let status = std::process::Command::new("/bin/chmod")
        .arg("-N")
        .arg(&parent)
        .status()
        .unwrap();
    assert!(status.success());
    assert!(
        checked.is_err(),
        "extended allow ACL must not bypass mode checks"
    );
    config.verify().unwrap();
}
