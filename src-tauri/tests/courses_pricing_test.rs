//! User-entered pricing, never guessed from provider names or endpoint location.
use ccie_terminal_lib::courses::engine::PricingPolicy;

#[test]
fn fractional_micros_reserve_upwards_and_unknown_usage_stays_unknown() {
    let policy: PricingPolicy = serde_json::from_value(serde_json::json!({"kind":"metered","currency":"USD","input_micros_per_million":1,"output_micros_per_million":2,"provenance":"user supplied tariff"})).unwrap();
    assert_eq!(policy.cost_micros(Some(1), Some(1)).unwrap(), Some(1));
    assert_eq!(
        policy
            .cost_micros(Some(1_000_000), Some(1_000_000))
            .unwrap(),
        Some(3)
    );
    assert_eq!(policy.cost_micros(None, Some(1)).unwrap(), None);
    assert!(policy.reservation_micros(0, 4096).is_err());
}

#[test]
fn free_policy_requires_explicit_acknowledgement_and_safe_integer_inputs() {
    let mut value = serde_json::json!({"kind":"no_provider_charge","currency":"USD","provenance":"operator attests own local service incurs no provider charge","acknowledged":false});
    let policy: PricingPolicy = serde_json::from_value(value.clone()).unwrap();
    assert!(policy.validate().is_err());
    value["acknowledged"] = true.into();
    let policy: PricingPolicy = serde_json::from_value(value).unwrap();
    assert_eq!(policy.cost_micros(None, None).unwrap(), Some(0));
    assert_eq!(policy.reservation_micros(100, 4096).unwrap(), 0);
    let huge: PricingPolicy = serde_json::from_value(serde_json::json!({"kind":"metered","currency":"USD","input_micros_per_million":9007199254740992u64,"output_micros_per_million":0,"provenance":"unsafe"})).unwrap();
    assert!(huge.validate().is_err());
}
