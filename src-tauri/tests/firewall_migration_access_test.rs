#[path = "../src/firewall_migration/access.rs"]
mod access;
use access::{AssetOrigin, CallerPolicy};

#[test]
fn origin_is_exact_and_selected_by_native_platform_config() {
    for (asset, good, bad) in [
        (
            AssetOrigin::Tauri,
            "tauri://localhost/",
            "http://tauri.localhost/",
        ),
        (
            AssetOrigin::Http,
            "http://tauri.localhost/",
            "https://tauri.localhost/",
        ),
        (
            AssetOrigin::Https,
            "https://tauri.localhost/",
            "tauri://localhost/",
        ),
    ] {
        let policy = CallerPolicy::production(asset);
        assert!(policy
            .check("firewall_migration_source_open", "main", Some(good))
            .is_ok());
        assert!(policy
            .check("firewall_migration_source_open", "main", Some(bad))
            .is_err());
        for url in [
            None,
            Some(""),
            Some("null"),
            Some("/index.html"),
            Some("https://example.invalid/"),
            Some("http://localhost:1420/"),
            Some("tauri://localhost:80/"),
            Some("tauri://localhost./"),
            Some("tauri://localhost.evil/"),
            Some("tauri://evil@localhost/"),
            Some("tauri://@localhost/"),
            Some("tauri://%6cocalhost/"),
            Some("tauri://localhost%2e/"),
            Some(" tauri://localhost/"),
            Some("tauri://local\nhost/"),
            Some("tauri://localhost\\evil/"),
        ] {
            assert!(
                policy
                    .check("firewall_migration_source_open", "main", url)
                    .is_err(),
                "{url:?}"
            );
        }
    }
}

#[test]
fn native_development_is_debug_only_and_exact_not_any_loopback() {
    let policy = CallerPolicy::native_development(AssetOrigin::Tauri);
    assert_eq!(
        policy
            .check(
                "firewall_migration_source_choose",
                "main",
                Some("http://localhost:1420/index.html")
            )
            .is_ok(),
        cfg!(debug_assertions)
    );
    for raw in [
        "http://127.0.0.1:1420/",
        "http://[::1]:1420/",
        "http://localhost/",
        "http://localhost:1421/",
        "https://localhost:1420/",
        "http://localhost.:1420/",
        "http://%6cocalhost:1420/",
        "http://user@localhost:1420/",
        "http://localhost:1420.evil/",
    ] {
        assert!(policy
            .check("firewall_migration_source_choose", "main", Some(raw))
            .is_err());
    }
    assert!(policy
        .check(
            "firewall_migration_source_choose",
            "browser-1",
            Some("http://localhost:1420/")
        )
        .is_err());
}

#[test]
fn http_authorities_reject_aliases_and_nondefault_ports() {
    for (asset, scheme, default_port) in [
        (AssetOrigin::Http, "http", 80),
        (AssetOrigin::Https, "https", 443),
    ] {
        let policy = CallerPolicy::production(asset);
        for authority in [
            "tauri.localhost.",
            "tauri.localhost.evil",
            "evil-tauri.localhost",
            "evil@tauri.localhost",
            "@tauri.localhost",
            "tauri.localhost@evil",
            "%74auri.localhost",
            "tauri%2elocalhost",
            "tauri.localhost:1420",
            "tauri.localhost:0",
            "tauri.localhost:",
            "tauri.localhost:00080",
        ] {
            let raw = format!("{scheme}://{authority}/");
            assert!(
                policy
                    .check("firewall_migration_uninvented", "main", Some(&raw))
                    .is_err(),
                "{raw}"
            );
        }
        for raw in [
            format!("{scheme}://tauri.localhost:{default_port}/index.html?x=%2F#route"),
            format!("{scheme}://TAURI.LOCALHOST/"),
        ] {
            assert!(
                policy
                    .check("firewall_migration_uninvented", "main", Some(&raw))
                    .is_ok(),
                "{raw}"
            );
        }
    }
}

#[test]
fn whole_prefix_is_protected_and_unrelated_commands_are_unchanged() {
    let policy = CallerPolicy::production(AssetOrigin::Tauri);
    for command in [
        "firewall_migration_",
        "firewall_migration_source_choose",
        "firewall_migration_new_future_operation",
    ] {
        assert!(policy
            .check(command, "browser-1", Some("tauri://localhost/"))
            .is_err());
        assert!(policy.check(command, "main", None).is_err());
        assert!(policy
            .check(command, "main", Some("https://example.invalid/"))
            .is_err());
        assert!(policy
            .check(command, "main", Some("tauri://localhost/"))
            .is_ok());
    }
    for command in [
        "",
        "firewall_migration",
        "other_firewall_migration_source",
        "existing_command",
        "attention_get_state",
    ] {
        assert!(policy.check(command, "attention", None).is_ok());
        assert!(policy
            .check(command, "browser-1", Some("malformed"))
            .is_ok());
    }
}

#[test]
fn errors_have_no_caller_url_label_or_command_data() {
    let err = CallerPolicy::production(AssetOrigin::Tauri)
        .check(
            "firewall_migration_private_marker",
            "main",
            Some("https://private-marker.invalid/sensitive-marker"),
        )
        .unwrap_err();
    assert_eq!(
        err.to_string(),
        "Firewall migration command is not available to this caller"
    );
    assert_eq!(format!("{err:?}"), "CallerDenied");
}

#[test]
fn protected_commands_require_main_and_internal_origin() {
    let policy = CallerPolicy::production(AssetOrigin::Tauri);
    assert!(policy
        .check(
            "firewall_migration_future_command",
            "main",
            Some("tauri://localhost/index.html")
        )
        .is_ok());
    for label in ["browser-1", "attention", "external", "other", "MAIN", ""] {
        assert!(
            policy
                .check(
                    "firewall_migration_future_command",
                    label,
                    Some("tauri://localhost/")
                )
                .is_err(),
            "{label}"
        );
    }
}
