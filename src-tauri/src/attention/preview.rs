//! Small, fail-closed presentation excerpt; never a transcript or a durable record.
use regex::Regex;
use std::sync::OnceLock;

pub(super) fn excerpt(text: &str) -> Option<String> {
    if text.len() > 16_000
        || text.chars().any(|c| {
            c == '\u{1b}' || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
    {
        return None;
    }
    let mut redactor = crate::recording::redactor::Redactor::new(&[]).ok()?;
    if redactor.feed(text.as_bytes()) != text.as_bytes() {
        return None;
    }
    static SENSITIVE: OnceLock<Regex> = OnceLock::new();
    let sensitive = SENSITIVE.get_or_init(|| Regex::new(r"(?i)\b(?:[a-z0-9]+[_-])*(?:password|passwd|secret|api[_ -]?key|access[_ -]?token|refresh[_ -]?token|auth(?:entication)?[_ -]?token|authorization)(?:[_-][a-z0-9]+)*\b|https?://[^\s/]+@|[A-Za-z0-9_+/=-]{40,}").expect("static preview filter"));
    if sensitive.is_match(text) {
        return None;
    }
    let clean = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let clean: String = clean.chars().filter(|c| !c.is_control()).collect();
    if clean.is_empty() {
        return None;
    }
    let mut preview: String = clean.chars().take(320).collect();
    if clean.chars().count() > 320 {
        preview.pop();
        preview.push('…');
    }
    Some(preview)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn opt_in_and_current_run_are_required_and_opt_out_erases_only_text() {
        use crate::attention::*;
        let manager = AttentionManager::new();
        let active = manager.set_enabled(true);
        let mut p = AttentionPublication {
            epoch: active.epoch,
            source: AttentionSource::AgentPanel {
                tab_id: "synthetic-tab".into(),
                agent_id: "general".into(),
            },
            run_id: "first".into(),
            sequence: 1,
            signal: AttentionSignal::Started,
            incident_id: None,
            reason: None,
        };
        manager.publish(p.clone()).unwrap();
        p.signal = AttentionSignal::Finished;
        p.sequence = 2;
        assert!(manager
            .publish_with_preview(p.clone(), Some("OSPF completed"))
            .unwrap()
            .notices[0]
            .preview
            .is_none());
        manager.set_response_previews_enabled(true);
        p.run_id = "second".into();
        p.signal = AttentionSignal::Started;
        p.sequence = 3;
        manager.publish(p.clone()).unwrap();
        p.signal = AttentionSignal::Finished;
        p.sequence = 4;
        let visible = manager
            .publish_with_preview(p.clone(), Some("OSPF completed"))
            .unwrap();
        assert_eq!(
            visible.notices[0].preview.as_deref(),
            Some("OSPF completed")
        );
        let id = visible.notices[0].notice_id.clone();
        assert!(manager
            .publish_with_preview(p, Some("stale replacement"))
            .is_err());
        let hidden = manager.set_response_previews_enabled(false);
        assert_eq!(hidden.notices[0].notice_id, id);
        assert!(hidden.notices[0].preview.is_none());
        assert!(!hidden.response_previews_enabled);
        manager.set_response_previews_enabled(true);
        assert!(
            manager.snapshot().notices[0].preview.is_none(),
            "no old text may return after opt-out"
        );
    }

    #[test]
    fn preview_preference_is_off_by_default_and_durable() {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        assert!(!crate::commands::attention::read_response_preview_preference(&db).unwrap());
        crate::commands::attention::write_response_preview_preference(&db, true).unwrap();
        assert!(crate::commands::attention::read_response_preview_preference(&db).unwrap());
        crate::commands::attention::write_response_preview_preference(&db, false).unwrap();
        assert!(!crate::commands::attention::read_response_preview_preference(&db).unwrap());
    }

    #[test]
    fn failed_opt_out_save_still_clears_memory() {
        use crate::attention::*;
        let db = rusqlite::Connection::open_in_memory().unwrap();
        let manager = AttentionManager::new();
        crate::commands::attention::persist_response_previews(&db, &manager, true).unwrap();
        let active = manager.set_enabled(true);
        let mut p = AttentionPublication {
            epoch: active.epoch,
            source: AttentionSource::AgentPanel {
                tab_id: "synthetic".into(),
                agent_id: "general".into(),
            },
            run_id: "run".into(),
            sequence: 1,
            signal: AttentionSignal::Started,
            incident_id: None,
            reason: None,
        };
        manager.publish(p.clone()).unwrap();
        p.sequence = 2;
        p.signal = AttentionSignal::Finished;
        assert!(manager
            .publish_with_preview(p, Some("OSPF ready"))
            .unwrap()
            .notices[0]
            .preview
            .is_some());
        db.execute_batch("PRAGMA query_only=ON").unwrap();
        assert!(
            crate::commands::attention::persist_response_previews(&db, &manager, false).is_err()
        );
        let hidden = manager.snapshot();
        assert!(!hidden.response_previews_enabled);
        assert!(hidden.notices[0].preview.is_none());
        db.execute_batch("PRAGMA query_only=OFF").unwrap();
        assert!(
            crate::commands::attention::read_response_preview_preference(&db).unwrap(),
            "failed save is not represented as durable"
        );
    }

    #[test]
    fn bounded_plain_text_and_sensitive_responses() {
        assert_eq!(
            excerpt("OSPF\n builds  a topology."),
            Some("OSPF builds a topology.".into())
        );
        assert!(excerpt(&"a ".repeat(400)).unwrap().chars().count() <= 320);
        for value in [
            "password is synthetic",
            "Authorization: Bearer synthetic",
            "NOD_AUTH_TOKEN=synthetic",
            "https://user:synthetic@example.org",
        ] {
            assert!(
                excerpt(value).is_none(),
                "sensitive response must be omitted"
            );
        }
        assert!(excerpt(&"x".repeat(16_001)).is_none());
        assert!(excerpt("\u{1b}[31mprivate").is_none());
        assert!(excerpt("\u{202e}spoof").is_none());
        assert_eq!(
            excerpt("<b>plain text</b>"),
            Some("<b>plain text</b>".into())
        );
    }
}
