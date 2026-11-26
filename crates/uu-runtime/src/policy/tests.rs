use std::net::IpAddr;
use std::sync::Arc;

use uu_control::{AccSnapshot, BoundUserSnapshot, SniIpKeySnapshot};

use super::{DomainDecision, DomainPolicy};

fn encode_varint(mut value: u64, output: &mut Vec<u8>) {
    while value >= 0x80 {
        output.push((value as u8) | 0x80);
        value >>= 7;
    }
    output.push(value as u8);
}

fn string_field(number: u8, value: &str, output: &mut Vec<u8>) {
    encode_varint((u64::from(number) << 3) | 2, output);
    encode_varint(value.len() as u64, output);
    output.extend_from_slice(value.as_bytes());
}

fn snapshot_with_sni_rules(rules: &[&str]) -> AccSnapshot {
    let mut wire = Vec::new();
    for rule in rules {
        string_field(6, rule, &mut wire);
    }
    AccSnapshot::parse(&wire).unwrap()
}

#[test]
fn unmatched_targets_default_to_direct() {
    let policy = DomainPolicy::default();

    assert!(matches!(
        policy.decision_for_target("unmatched.example", "192.0.2.1", 443),
        DomainDecision::Direct
    ));
    assert!(matches!(
        policy.decision("192.0.2.1", 443),
        DomainDecision::Direct
    ));
}

#[test]
fn uu_host_rules_preserve_include_exclude_redirect_and_port_semantics() {
    let snapshot = snapshot_with_sni_rules(&[
        "+allowed.example",
        "-blocked.example",
        ">redirect.example",
        "port.example:8443",
    ]);
    assert_eq!(snapshot.sni_hosts.len(), 4);
    let mut policy = DomainPolicy::from_snapshot(&snapshot, None);
    assert_eq!(policy.rules.len(), 4);
    // Isolate the UU text-rule behavior from the independent static geo policy.
    policy.routing = Arc::new(super::routing::GeoRoutingPolicy::default());

    assert!(matches!(
        policy.decision_for_target("allowed.example.", "target.example", 443),
        DomainDecision::Accelerate
    ));
    assert!(matches!(
        policy.decision_for_target("blocked.example", "target.example", 443),
        DomainDecision::Direct
    ));
    assert!(matches!(
        policy.decision_for_target("redirect.example", "target.example", 443),
        DomainDecision::Redirect
    ));
    assert!(matches!(
        policy.decision_for_target("port.example", "target.example", 8443),
        DomainDecision::Accelerate
    ));
    assert!(matches!(
        policy.decision_for_target("port.example", "target.example", 443),
        DomainDecision::Direct
    ));
}

#[test]
fn trusted_dns_selection_follows_domain_rules_without_a_destination_port() {
    let snapshot = snapshot_with_sni_rules(&[
        "+allowed.example",
        "-blocked.example",
        "port.example:8443",
        "+router.lan",
        "+printer.local",
        "+nas.home.arpa",
        "+device.localdomain",
        "+foo.localhost",
        "+localhost",
    ]);
    let mut policy = DomainPolicy::from_snapshot(&snapshot, None);
    policy.routing = Arc::new(super::routing::GeoRoutingPolicy::default());

    assert!(policy.should_use_tunneled_dns("ALLOWED.EXAMPLE."));
    assert!(policy.should_use_tunneled_dns("port.example"));
    assert!(!policy.should_use_tunneled_dns("blocked.example"));
    assert!(!policy.should_use_tunneled_dns("unmatched.example"));
    assert!(!policy.should_use_tunneled_dns("router.lan"));
    assert!(!policy.should_use_tunneled_dns("printer.local"));
    assert!(!policy.should_use_tunneled_dns("nas.home.arpa"));
    assert!(!policy.should_use_tunneled_dns("device.localdomain"));
    assert!(!policy.should_use_tunneled_dns("foo.localhost"));
    assert!(!policy.should_use_tunneled_dns("localhost"));
    assert!(matches!(
        policy.decision_for_target("allowed.example", "target.example", 443),
        DomainDecision::Accelerate
    ));
    assert!(matches!(
        policy.decision_for_target("port.example", "target.example", 8443),
        DomainDecision::Accelerate
    ));
    assert!(matches!(
        policy.decision_for_target("port.example", "target.example", 443),
        DomainDecision::Direct
    ));
    assert!(matches!(
        policy.decision_for_target("router.lan", "192.0.2.10", 443),
        DomainDecision::Direct
    ));
    assert!(matches!(
        policy.decision_for_target("printer.local", "192.0.2.11", 443),
        DomainDecision::Direct
    ));
}

#[test]
fn direct_routing_rules_keep_domain_queries_on_the_original_dns() {
    let snapshot = snapshot_with_sni_rules(&["+blocked.example"]);
    let mut policy = DomainPolicy::from_snapshot(&snapshot, None);
    policy.routing = Arc::new(super::routing::GeoRoutingPolicy::from_rules(&[
        "DOMAIN,blocked.example,DIRECT",
    ]));

    assert!(!policy.should_use_tunneled_dns("blocked.example"));
}

#[test]
fn update_sni_uses_mapped_rule_ip_but_the_first_valid_bound_peer() {
    let snapshot = snapshot_with_sni_rules(&["!edge.example 198.51.100.9"]);
    assert_eq!(snapshot.sni_hosts.len(), 1);
    let bound_user = BoundUserSnapshot {
        mid: None,
        sni_encrypt_port_offset: Some(7),
        sni_ip_keys: vec![
            SniIpKeySnapshot {
                ip: Some("not-an-ip".to_string()),
                key: Some(1),
            },
            SniIpKeySnapshot {
                ip: Some("203.0.113.8".to_string()),
                key: Some(300),
            },
            SniIpKeySnapshot {
                ip: Some("203.0.113.7".to_string()),
                key: Some(19),
            },
        ],
        pre_acc_domains: Vec::new(),
        pre_acc_extra: None,
        is_bound: Some(true),
    };
    let mut policy = DomainPolicy::from_snapshot(&snapshot, Some(&bound_user));
    policy.routing = Arc::new(super::routing::GeoRoutingPolicy::default());

    let target = policy
        .update_sni_target("edge.example", "target.example", 443)
        .unwrap();
    assert_eq!(target.rule_ip, "198.51.100.9".parse::<IpAddr>().unwrap());
    assert_eq!(target.matched_ip, "203.0.113.7".parse::<IpAddr>().unwrap());
    assert_eq!(target.key, 19);
    assert_eq!(target.port_offset, 7);

    let excluded = snapshot_with_sni_rules(&["!edge.example 198.51.100.9", "-edge.example"]);
    let mut excluded = DomainPolicy::from_snapshot(&excluded, Some(&bound_user));
    excluded.routing = Arc::new(super::routing::GeoRoutingPolicy::default());
    assert!(excluded
        .update_sni_target("edge.example", "target.example", 443)
        .is_none());
}
