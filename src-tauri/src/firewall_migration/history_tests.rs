//! Query-only synthetic metadata tests. No app profile, keys, worker, or protected body.
use super::COMPLETED_ANALYSES_QUERY;
use rusqlite::{params, Connection};

fn fixture() -> Connection {
    // Query-only fixture, not an authorization or publication test.
    let c = Connection::open_in_memory().unwrap();
    c.execute_batch(include_str!(
        "../../migrations/V0041__vault_and_recordings.sql"
    ))
    .unwrap();
    c.execute_batch(include_str!(
        "../../migrations/V0110__firewall_migration.sql"
    ))
    .unwrap();
    c.execute_batch(include_str!(
        "../../migrations/V0111__firewall_migration_bootstrap.sql"
    ))
    .unwrap();
    c.execute("INSERT INTO vault_envelopes(id,name,kdf_params_json,salt_blob) VALUES ('vault','Synthetic','{}',?1)",[vec![0u8;16]]).unwrap();
    c.execute(
        "INSERT INTO fw_migration_projects(id,envelope_id,key_version) VALUES ('p','vault',1)",
        [],
    )
    .unwrap();
    c.execute(
        "INSERT INTO fw_migration_owners(id,project_id,kind) VALUES ('snapshot','p','snapshot')",
        [],
    )
    .unwrap();
    let sha = "a".repeat(64);
    artifact(&c, "source", "source_text", &sha);
    artifact(&c, "inputs", "analysis_inputs", &sha);
    c.execute("INSERT INTO fw_migration_history(id,project_id,kind,artifact_id,content_sha256) VALUES ('snapshot','p','snapshot','source',?1)", [&sha]).unwrap();
    c
}
fn artifact(c: &Connection, id: &str, format: &str, sha: &str) {
    c.execute("INSERT INTO fw_migration_artifacts(id,project_id,owner_id,owner_kind,format,format_version,envelope_id,key_version,plaintext_bytes,plaintext_sha256,cipher_sha256,cipher_bytes,state) VALUES (?1,'p','snapshot','snapshot',?2,1,'vault',1,3,?3,?3,47,'finished')", params![id,format,sha]).unwrap();
}
fn attempt(c: &Connection, id: &str, kind: &str, state: &str, completed: i64, corrupt: bool) {
    let sha = "a".repeat(64);
    let output = format!("output_{id}");
    let format = if kind == "analyze" {
        "source_assessment"
    } else {
        "source_inventory"
    };
    artifact(
        c,
        &output,
        format,
        &if corrupt { "b".repeat(64) } else { sha.clone() },
    );
    c.execute("INSERT INTO fw_migration_bootstrap_attempts(project_id,job_id,attempt,generation,process_token,kind,snapshot_id,source_artifact_id,source_sha256,source_bytes,analysis_inputs_artifact_id,expected_revision_no,output_slot_id,output_artifact_id,output_format,state,result_artifact_id,result_sha256,updated_at) VALUES ('p',?1,1,1,?2,?3,'snapshot','source',?4,3,?5,?6,?7,?8,?9,?10,?11,?12,?13)", params![id,format!("process_{id}"),kind,sha,if kind=="analyze" {Some("inputs")} else {None},if kind=="analyze" {Some(0)} else {None},format!("slot_{id}"),output,format,state,if state=="finished" {Some(output.as_str())} else {None},if state=="finished" {Some(sha.as_str())} else {None},completed]).unwrap();
    if state == "finished" {
        c.execute("INSERT INTO fw_migration_bootstrap_outputs(slot_id,project_id,job_id,attempt,artifact_id,format,plaintext_bytes,plaintext_sha256,worker_sequence) VALUES (?1,'p',?2,1,?3,?4,3,?5,1)",params![format!("slot_{id}"),id,output,format,sha]).unwrap();
    }
}
fn listed(c: &Connection) -> Vec<String> {
    c.prepare(COMPLETED_ANALYSES_QUERY)
        .unwrap()
        .query_map([], |r| r.get(2))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}
#[test]
fn older_completed_analyses_survive_newer_discovery_and_failure() {
    let c = fixture();
    attempt(&c, "old_analysis", "analyze", "finished", 100, false);
    attempt(&c, "new_analysis", "analyze", "finished", 200, false);
    attempt(&c, "discovery", "discover", "finished", 300, false);
    attempt(&c, "failed", "analyze", "failed", 400, false);
    assert_eq!(listed(&c), vec!["new_analysis", "old_analysis"]);
    assert_eq!(
        c.query_row(
            "SELECT count(*) FROM fw_migration_bootstrap_attempts",
            [],
            |r| r.get::<_, u32>(0)
        )
        .unwrap(),
        4
    );
}
#[test]
fn broken_saved_result_is_not_advertised_as_openable() {
    let c = fixture();
    attempt(&c, "valid", "analyze", "finished", 100, false);
    attempt(&c, "mismatch", "analyze", "finished", 200, true);
    assert_eq!(listed(&c), vec!["valid"]);
}
#[test]
fn query_keeps_one_overflow_record_for_explicit_history_limit() {
    let c = fixture();
    for n in 0..1005 {
        attempt(&c, &format!("job_{n}"), "analyze", "finished", n, false);
    }
    let rows = listed(&c);
    assert_eq!(rows.len(), 1001);
    assert_eq!(rows[0], "job_1004");
}
