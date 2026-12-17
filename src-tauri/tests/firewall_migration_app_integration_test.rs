#[path = "../src/firewall_migration/access.rs"]
mod access;
use access::{AssetOrigin, CallerPolicy};

#[test]
fn navigation_uses_the_same_exact_origin_policy_as_the_protected_broker() {
    for (asset, allowed) in [
        (AssetOrigin::Tauri, "tauri://localhost/index.html"),
        (AssetOrigin::Http, "http://tauri.localhost/index.html"),
        (AssetOrigin::Https, "https://tauri.localhost/index.html"),
    ] {
        let policy = CallerPolicy::production(asset);
        assert!(policy.allows_navigation(allowed));
        assert!(policy
            .check("firewall_migration_call", "main", Some(allowed))
            .is_ok());
        assert!(policy
            .check("firewall_migration_call", "browser-1", Some(allowed))
            .is_err());
        for denied in [
            "about:blank",
            "",
            "https://example.invalid/",
            "http://localhost:1420/",
            "http://127.0.0.1:1420/",
        ] {
            assert!(!policy.allows_navigation(denied), "{denied}");
            assert!(policy
                .check("firewall_migration_call", "main", Some(denied))
                .is_err());
        }
        assert!(policy
            .check("unrelated_existing_command", "browser-1", None)
            .is_ok());
    }
}

#[test]
fn native_startup_registers_state_before_creating_the_guarded_main_and_keeps_attention_guard() {
    let source = include_str!("../src/lib.rs");
    let context = source
        .find("let mut context = tauri::generate_context!();")
        .unwrap();
    let disable_auto = source
        .find("guarded_main_config(&mut context.config_mut().app.windows)")
        .unwrap();
    let managed = source.find(".manage(migration_state)").unwrap();
    let setup = source.find(".setup(move |app|").unwrap();
    let guarded_creation = source
        .find("tauri::WebviewWindowBuilder::from_config(app, config)?")
        .unwrap();
    let navigation = source[guarded_creation..].find(".on_navigation(").unwrap() + guarded_creation;
    let create = source[navigation..].find(".build()?;").unwrap() + navigation;
    let assets = source.find("crate::macos_icon::set_dock_icon()").unwrap();
    assert!(context < disable_auto && disable_auto < managed && managed < setup);
    assert!(
        setup < guarded_creation
            && guarded_creation < navigation
            && navigation < create
            && create < assets
    );
    assert!(source.contains(".build(context)"));
    assert!(!source.contains(".build(tauri::generate_context!())"));
    assert!(source.contains("config| config.create"));
    assert!(source.contains("attention::access::allows_custom_command("));
}

#[test]
fn debug_navigation_only_admits_the_native_checked_development_origin() {
    let policy = CallerPolicy::native_development(AssetOrigin::Tauri);
    assert_eq!(
        policy.allows_navigation("http://localhost:1420/index.html"),
        cfg!(debug_assertions)
    );
    for url in [
        "about:blank",
        "http://localhost:1421/",
        "http://localhost.evil:1420/",
        "http://127.0.0.1:1420/",
    ] {
        assert!(!policy.allows_navigation(url));
    }
}
