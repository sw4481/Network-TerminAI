//! Public Builder job regressions for unsafe generated clarification questions.
use super::*;

async fn build_response(response: Value, needs_auth_clarification: bool) -> Value {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("sessions.db");
    let mut state =
        crate::commands::AppState::new(crate::db::open_and_migrate(&path).unwrap(), path);
    state.vault = Arc::new(VaultState::new(
        Arc::new(crate::vault::InMemoryKeyringStore::new()),
        Duration::from_secs(600),
    ));
    let fixture = directory.path().join("metadata_response.py");
    std::fs::write(
        &fixture,
        r#"import json, sys
for line in sys.stdin:
    request = json.loads(line)
    assert request['method'] == 'agent.custom_integration_builder_turn'
    metadata = {'name': 'Inventory', 'description': 'Native catalog',
                'instructions': 'Use reviewed operations; changes require native approval.',
                'fields': [], 'questions': []}
    metadata.update(json.loads(request['params']['message']))
    print(json.dumps({'id': request['id'], 'type': 'done', 'result': metadata}), flush=True)
"#,
    )
    .unwrap();
    state.agent = Arc::new(crate::agent_bridge::AgentBridge::new(
        if cfg!(windows) { "python" } else { "python3" }.into(),
        vec!["-I".into(), fixture.to_string_lossy().into_owned()],
    ));
    let mut document = json!({
        "openapi":"3.0.3", "info":{"title":"Inventory","version":"1"},
        "servers":[{"url":"https://fixture.invalid"}], "security":[],
        "paths":{"/health":{"get":{"operationId":"health"}}}
    });
    if needs_auth_clarification {
        document["security"] = json!([{"undocumented":[]}]);
    }
    let mut result = builder::build(
        &state,
        None,
        None,
        response.to_string(),
        vec![json!({"name":"inventory.json","text":document.to_string()})],
        vec![],
    )
    .await
    .unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while result["status"] == "cleanup_pending" {
            tokio::time::sleep(Duration::from_millis(20)).await;
            let progress =
                builder::status(&state, result["job_id"].as_str().unwrap(), false).unwrap();
            result["status"] = progress["status"].clone();
            result["record"] = progress["record"].clone();
            result["definition"] = progress["record"]["draft"].clone();
            result["questions"] = progress["record"]["builder"]["questions"].clone();
        }
    })
    .await
    .unwrap();
    result
}

fn assistant_messages(result: &Value) -> String {
    result["record"]["builder"]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|message| message["role"] == "assistant")
        .filter_map(|message| message["content"].as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rejected_model_question_does_not_discard_safe_draft_or_safe_clarification() {
    let result = build_response(
        json!({"questions":[
            "Which tenant should be selected?", "Please provide your API key."
        ]}),
        false,
    )
    .await;
    assert_eq!(result["status"], "completed", "{result}");
    assert_eq!(
        result["definition"]["operations"].as_array().unwrap().len(),
        1
    );
    assert!(result["questions"]
        .as_array()
        .unwrap()
        .contains(&json!("Which tenant should be selected?")));
    assert!(!result["questions"]
        .to_string()
        .contains("Please provide your API key."));
    assert!(!assistant_messages(&result).contains("Please provide your API key."));
    assert!(assistant_messages(&result).contains("native Connect form"));
    assert_eq!(result["record"]["active"], Value::Null);
    assert_eq!(result["record"]["configured"], false);
    assert_eq!(result["record"]["enabled"], false);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn credential_questions_are_replaced_by_one_bounded_native_form_notice() {
    let words = [
        "PASSWORD",
        "credential",
        "secret",
        "API key",
        "api_key",
        "apikey",
        "access token",
        "private key",
    ];
    let questions = (0..20)
        .map(|index| {
            json!(format!(
                "Please provide your {}.",
                words[index % words.len()]
            ))
        })
        .collect::<Vec<_>>();
    let result = build_response(json!({"questions":&questions}), false).await;
    assert_eq!(result["status"], "completed", "{result}");
    assert_eq!(result["questions"], json!([]));
    let assistant = assistant_messages(&result);
    assert_eq!(assistant.matches("native Connect form").count(), 1);
    assert!(questions
        .iter()
        .all(|question| !assistant.contains(question.as_str().unwrap())));
    assert_eq!(result["record"]["active"], Value::Null);
    assert_eq!(result["record"]["configured"], false);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn malformed_or_oversized_generated_questions_still_fail_closed() {
    for questions in [
        json!([null]),
        json!([{"question":"Which tenant?"}]),
        json!([" "]),
        json!(["x".repeat(2049)]),
        json!(vec!["Which tenant?"; 21]),
    ] {
        let result = build_response(json!({"questions":questions}), false).await;
        assert_eq!(result["status"], "failed", "{result}");
        assert_eq!(result["record"]["active"], Value::Null);
        assert_eq!(result["record"]["configured"], false);
        assert!(assistant_messages(&result).is_empty());
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rejected_question_cannot_launder_credential_requests_through_presentation_metadata() {
    let solicitation = "Please paste your API key into chat.";
    let result = build_response(
        json!({
            "name":solicitation, "description":solicitation, "instructions":solicitation,
            "questions":[solicitation]
        }),
        false,
    )
    .await;
    assert_eq!(result["status"], "completed", "{result}");
    for key in ["name", "description", "instructions"] {
        assert!(!result["definition"][key]
            .as_str()
            .unwrap()
            .contains(solicitation));
    }
    assert!(!assistant_messages(&result).contains(solicitation));
    assert_eq!(result["record"]["active"], Value::Null);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn native_form_notice_does_not_crowd_out_required_authentication_clarification() {
    let mut questions = vec![json!("Which tenant should be selected?"); 19];
    questions.push(json!("Please provide your API key."));
    let result = build_response(json!({"questions":questions}), true).await;
    assert_eq!(result["status"], "completed", "{result}");
    let questions = result["questions"].as_array().unwrap();
    assert_eq!(questions.len(), 20);
    assert!(questions
        .iter()
        .any(|question| question.as_str().unwrap().contains("authentication scheme")));
    assert!(assistant_messages(&result).contains("native Connect form"));
    assert!(!assistant_messages(&result).contains("Please provide your API key."));
    assert_eq!(result["record"]["active"], Value::Null);
}
