#[path = "../src/vault/aead.rs"]
pub mod existing_aead;
pub mod vault {
    pub use crate::existing_aead as aead;
}
#[path = "../src/firewall_migration/artifact.rs"]
pub mod artifact;

#[test]
fn context_ids_match_the_frozen_wire_alphabet() {
    for id in ["project.1", "a..b", ".hidden", "trailing."] {
        assert!(artifact::Context::new(id, "snapshot", "s", "a", "source_text", 1).is_err());
        assert!(artifact::Context::new("p", "snapshot", id, "a", "source_text", 1).is_err());
        assert!(artifact::Context::new("p", "snapshot", "s", id, "source_text", 1).is_err());
    }
}

#[test]
fn existing_wire_ids_remain_accepted() {
    for id in ["p", "Project_01-x", "7a381209-57fd-4c35-b9c7-f7fa59206b6a"] {
        assert!(artifact::Context::new(id, "snapshot", id, id, "source_text", 1).is_ok());
    }
}
