#[test]
fn test_build_intake_is_send_and_sync_for_native_managed_state() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<super::Intake>();
}
