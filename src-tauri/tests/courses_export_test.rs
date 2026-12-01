pub use ccie_terminal_lib::courses::media;
use ccie_terminal_lib::courses::{artifacts, engine, store};

#[path = "../src/courses/export.rs"]
pub mod export;

#[cfg(unix)]
use std::collections::BTreeMap;

#[cfg(unix)]
fn bundle() -> BTreeMap<String, Vec<u8>> {
    BTreeMap::from([
        ("index.html".into(), b"safe offline course".to_vec()),
        ("manifest.json".into(), b"{}".to_vec()),
    ])
}

#[test]
fn escape_untrusted_prose_not_html_or_markdown_links() {
    let prose = "<script>alert('x')</script> [go](https://remote.invalid) ![x](file:///private)";
    let html = export::html_page(
        "<untrusted>",
        &format!("<pre>{}</pre>", export::escape_html(prose)),
    );
    assert!(!html.contains("<script>"));
    assert!(html.contains("&lt;untrusted&gt;"));
    assert!(html.contains("default-src 'none'"));
    let markdown = export::escape_markdown(prose);
    assert!(!markdown.contains("<script>"));
    assert!(markdown.contains("\\[go\\]\\("));
}

#[cfg(unix)]
#[test]
fn replacement_requires_consent_and_preserves_added_user_files() {
    let temp = tempfile::tempdir().unwrap();
    let destination = temp.path().canonicalize().unwrap().join("course");
    export::publish_bundle(bundle(), &destination, false).unwrap();
    std::fs::write(destination.join("personal.txt"), "must survive").unwrap();
    assert!(export::publish_bundle(bundle(), &destination, false).is_err());
    export::publish_bundle(bundle(), &destination, true).unwrap();
    let backup = std::fs::read_dir(temp.path())
        .unwrap()
        .map(Result::unwrap)
        .find(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with(".course-backup-")
        })
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(backup.path().join("personal.txt")).unwrap(),
        "must survive"
    );
    assert!(destination.join("index.html").is_file());
}

#[cfg(unix)]
#[test]
fn reject_symlink_ancestors_targets_traversal_and_noncourse_overwrite() {
    use std::os::unix::fs::symlink;
    let temp = tempfile::tempdir().unwrap();
    let real = temp.path().join("real");
    std::fs::create_dir(&real).unwrap();
    let alias = temp.path().join("alias");
    symlink(&real, &alias).unwrap();
    assert!(export::publish_bundle(bundle(), &alias.join("course"), false).is_err());
    assert!(export::publish_bundle(bundle(), &alias, true).is_err());
    assert!(export::publish_bundle(bundle(), &real, true).is_err());
    assert!(export::publish_bundle(bundle(), &real.join("../escape"), false).is_err());
    let mut evil = bundle();
    evil.insert("../escape".into(), vec![1]);
    assert!(export::publish_bundle(evil, &temp.path().join("course"), false).is_err());
    assert_eq!(std::fs::read_dir(&real).unwrap().count(), 0);
}
