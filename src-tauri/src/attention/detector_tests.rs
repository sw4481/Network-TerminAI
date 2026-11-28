use super::*;

fn request(d: &mut Detector, bytes: &[u8], kind: RequestKind) -> u64 {
    match d.push_output(bytes).as_slice() {
        [Transition::Request {
            kind: actual,
            incident_id,
        }] if *actual == kind => *incident_id,
        other => panic!("expected request, got {other:?}"),
    }
}

#[test]
fn split_utf8_ansi_and_prompt() {
    let mut d = Detector::new();
    for b in "\u{1b}]0;Password:\u{7}é\r\u{1b}[2KPassword".as_bytes() {
        assert!(d.push_output(&[*b]).is_empty());
    }
    request(&mut d, b":", RequestKind::Password);
    assert_eq!(d.tail_byte_len(), b"Password:".len());
}

#[test]
fn only_current_line_not_history_normal_prompts_or_silence() {
    let mut d = Detector::new();
    for bytes in [
        b"Password:\r\nRouter#".as_slice(),
        b"",
        b"\r\npassword policy enabled\r\nRouter#",
        b"\r\n--More-- historical",
    ] {
        assert!(d.push_output(bytes).is_empty());
    }
}

#[test]
fn cr_backspace_moves_without_deleting_and_erase_works() {
    let mut d = Detector::new();
    request(&mut d, b"Password:\x08", RequestKind::Password);
    assert!(d.push_output(b" ").is_empty());
    assert_eq!(d.tail_byte_len(), b"Password ".len());
    d.reset();
    assert!(d.push_output(b"Password:\rXXXXXXXXX").is_empty());
    assert!(d.push_output(b"\r\x1b[2KRouter#").is_empty());
}

#[test]
fn tail_and_escape_buffers_are_bounded() {
    let mut d = Detector::new();
    d.push_output(&vec![b'x'; 200_000]);
    assert!(d.tail_byte_len() <= 4096);
    d.push_output("é".repeat(4000).as_bytes());
    assert!(d.tail_byte_len() <= 4096);
    d.push_output(b"\x1b]");
    d.push_output(&vec![b'x'; 200_000]);
    assert!(d.tail_byte_len() <= 4096);
    assert!(d.push_output(b"\x07\r\x1b[2K").is_empty());
    request(&mut d, b"Password:", RequestKind::Password);
}

#[test]
fn typed_keys_failed_input_and_echo_do_not_clear() {
    let mut d = Detector::new();
    let id = request(&mut d, b"Password:", RequestKind::Password);
    assert!(d.push_output(b"Password:").is_empty());
    assert!(d.push_output(b"typed").is_empty()); // failed write: no input note
    d.note_successful_input(b"secret");
    assert!(d.push_output(b"secret").is_empty());
    d.note_successful_input(b"\r");
    assert!(d.push_output(b"\r\n").is_empty());
    assert_eq!(
        d.push_output(b"Router#"),
        vec![Transition::Resumed { incident_id: id }]
    );
}

#[test]
fn pager_erasure_dedup_and_later_incident() {
    let mut d = Detector::new();
    let id = request(&mut d, b"--More--", RequestKind::Pager);
    assert!(d.push_output(b"\r--More--").is_empty());
    d.note_successful_input(b" ");
    assert!(d
        .push_output(b"\x08\x08\x08\x08\x08\x08\x08\x08        ")
        .is_empty());
    assert_eq!(
        d.push_output(b"\r\nnext page\r\n"),
        vec![Transition::Resumed { incident_id: id }]
    );
    let next = request(&mut d, b"--More--", RequestKind::Pager);
    assert_ne!(id, next);
}

#[test]
fn next_page_and_marker_in_one_chunk_is_new_incident() {
    let mut d = Detector::new();
    let id = request(&mut d, b"--More--", RequestKind::Pager);
    d.note_successful_input(b" ");
    let transitions = d.push_output(b"\r\x1b[2Knext page\r\n--More--");
    assert_eq!(transitions.len(), 2);
    assert_eq!(transitions[0], Transition::Resumed { incident_id: id });
    assert!(
        matches!(transitions[1], Transition::Request { kind: RequestKind::Pager, incident_id } if incident_id != id)
    );
}

#[test]
fn echoed_submission_and_newline_alone_do_not_resume() {
    let mut d = Detector::new();
    request(&mut d, b"Password:", RequestKind::Password);
    d.note_successful_input(b"secret\r");
    assert!(d.push_output(b"secret\r\n").is_empty());
}

#[test]
fn oversized_csi_recovers_at_its_final_byte() {
    let mut d = Detector::new();
    let mut bytes = b"\x1b[".to_vec();
    bytes.extend_from_slice(&[b'1'; 33]);
    bytes.extend_from_slice(b"mPassword:");
    request(&mut d, &bytes, RequestKind::Password);
}

#[test]
fn pager_q_echo_alone_is_not_output_progression() {
    let mut d = Detector::new();
    let id = request(&mut d, b"--More--", RequestKind::Pager);
    d.note_successful_input(b"q");
    assert!(d.push_output(b"q").is_empty());
    assert!(d.push_output(b"\r\n").is_empty());
    assert_eq!(
        d.push_output(b"Router#"),
        vec![Transition::Resumed { incident_id: id }]
    );
}

#[test]
fn redrawn_pager_and_q_echo_keep_the_same_incident() {
    let mut d = Detector::new();
    let id = request(&mut d, b"--More--", RequestKind::Pager);
    d.note_successful_input(b"q");
    assert!(d.push_output(b"\r--More--q").is_empty());
    assert_eq!(d.pending_request(), Some((RequestKind::Pager, id)));
    assert!(d.push_output(b"\r\n").is_empty());
    assert_eq!(
        d.push_output(b"Router#"),
        vec![Transition::Resumed { incident_id: id }]
    );
}

#[test]
fn successful_submission_and_rewritten_new_prompt_changes_incident() {
    let mut d = Detector::new();
    let id = request(&mut d, b"Password:", RequestKind::Password);
    d.note_successful_input(b"\r");
    let transitions = d.push_output(b"\r\x1b[2KProceed? [yes/no]:");
    assert_eq!(transitions.len(), 2);
    assert_eq!(transitions[0], Transition::Resumed { incident_id: id });
    assert!(
        matches!(transitions[1], Transition::Request { kind: RequestKind::Confirmation, incident_id } if incident_id != id)
    );
}

#[test]
fn ctrl_c_requires_a_bounded_cli_prompt_not_echo_or_an_existing_request() {
    for (bytes, kind) in [
        (b"Password:".as_slice(), RequestKind::Password),
        (b"--More--".as_slice(), RequestKind::Pager),
    ] {
        let mut d = Detector::new();
        let id = request(&mut d, bytes, kind);
        d.note_successful_input(b"\x03");
        assert!(d.push_output(b"^C\r\n").is_empty());
        assert!(d.push_output(bytes).is_empty());
        assert!(d.push_output(b"\r\x1b[2Knot a prompt#").is_empty());
        assert!(d.push_output(b"\r\x1b[2Kbad$#").is_empty());
        assert_eq!(
            d.push_output(b"\r\x1b[2KSW-1(config-if)#"),
            vec![Transition::Resumed { incident_id: id }]
        );
    }
    let mut d = Detector::new();
    request(&mut d, b"Password:", RequestKind::Password);
    d.note_successful_input(b"\x1b[A");
    assert!(d.push_output(b"\r\nRouter#").is_empty());
}

#[test]
fn confirmation_and_interrupt_disarm_submission() {
    let mut d = Detector::new();
    let id = request(&mut d, b"Proceed? [yes/no]:", RequestKind::Confirmation);
    d.note_successful_input(b"\r");
    d.note_successful_input(b"\x03");
    assert!(d.push_output(b"^C\r\n").is_empty());
    assert_eq!(
        d.push_output(b"Router#"),
        vec![Transition::Resumed { incident_id: id }]
    );
    assert_eq!(d.pending_request(), None);
    d.reset();
    assert_eq!(d.pending_request(), None);
    request(&mut d, b"Erase? [confirm]", RequestKind::Confirmation);
}
