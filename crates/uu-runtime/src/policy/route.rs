use std::{net::IpAddr, sync::Arc};

use crate::geodata::GeoData;
use meow_common::{Metadata, Rule, RuleMatchHelper};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum GeoRuleKind {
    Geosite,
    Geoip,
    Domain,
    DomainSuffix,
    DomainKeyword,
    DomainRegex,
    IpCidr,
    IpCidr6,
    DstPort,
}

impl GeoRuleKind {
    pub(super) fn matcher_method(self) -> Option<&'static str> {
        match self {
            Self::Domain => Some("DOMAIN"),
            Self::DomainSuffix => Some("DOMAIN-SUFFIX"),
            Self::DomainKeyword => Some("DOMAIN-KEYWORD"),
            Self::DomainRegex => Some("DOMAIN-REGEX"),
            Self::IpCidr => Some("IP-CIDR"),
            Self::IpCidr6 => Some("IP-CIDR6"),
            Self::Geosite | Self::Geoip | Self::DstPort => None,
        }
    }

    pub(super) fn is_domain(self) -> bool {
        matches!(
            self,
            Self::Domain | Self::DomainSuffix | Self::DomainKeyword | Self::DomainRegex
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum GeoRouteAction {
    Accelerate,
    UpdateSni,
    Direct,
    Deny,
}

#[derive(Clone)]
pub(super) struct GeoRoutingRule {
    pub(super) kind: GeoRuleKind,
    pub(super) value: String,
    pub(super) action: GeoRouteAction,
    port_matcher: Option<Arc<meow_rules::port::PortRule>>,
}

#[derive(Clone, Default)]
pub(super) struct GeoRoutingPolicy {
    matcher: Option<Arc<GeoData>>,
    rules: Vec<GeoRoutingRule>,
}

impl GeoRoutingPolicy {
    pub(super) fn from_rules(values: &[&str]) -> Self {
        let rules = values
            .iter()
            .filter_map(|value| match parse_route_rule(value) {
                Some(rule) => Some(rule),
                None => {
                    tracing::warn!(rule = *value, "Ignored invalid routing rule");
                    None
                }
            })
            .collect::<Vec<_>>();
        let mut geosite_tags = rules
            .iter()
            .filter(|rule| rule.kind == GeoRuleKind::Geosite)
            .map(|rule| rule.value.clone())
            .collect::<Vec<_>>();
        let mut geoip_tags = rules
            .iter()
            .filter(|rule| rule.kind == GeoRuleKind::Geoip)
            .map(|rule| rule.value.clone())
            .collect::<Vec<_>>();
        geosite_tags.sort_unstable();
        geosite_tags.dedup();
        geoip_tags.sort_unstable();
        geoip_tags.dedup();
        let custom_rules = rules
            .iter()
            .enumerate()
            .filter_map(|(index, rule)| {
                Some((
                    rule.kind.matcher_method()?.to_string(),
                    rule.value.clone(),
                    format!("route:{index}"),
                ))
            })
            .collect::<Vec<_>>();
        let matcher = if geosite_tags.is_empty() && geoip_tags.is_empty() && custom_rules.is_empty()
        {
            None
        } else {
            match GeoData::from_embedded(&geosite_tags, &geoip_tags, &custom_rules) {
                Ok(value) => Some(Arc::new(value)),
                Err(error) => {
                    tracing::warn!(error = %error, "Failed to initialize geodata matcher");
                    None
                }
            }
        };
        Self { matcher, rules }
    }

    pub(super) fn action(
        &self,
        host: Option<&str>,
        ip: Option<IpAddr>,
        port: u16,
    ) -> Option<GeoRouteAction> {
        self.rules
            .iter()
            .enumerate()
            .find(|(index, rule)| {
                let matcher = self.matcher.as_deref();
                match rule.kind {
                    GeoRuleKind::Geosite => {
                        host.is_some_and(|host| self.domain_matches(matcher, *index, rule, host))
                    }
                    GeoRuleKind::Geoip => ip.is_some_and(|ip| {
                        matcher.is_some_and(|matcher| matcher.geoip_matches(&rule.value, ip))
                    }),
                    GeoRuleKind::Domain
                    | GeoRuleKind::DomainSuffix
                    | GeoRuleKind::DomainKeyword
                    | GeoRuleKind::DomainRegex => {
                        host.is_some_and(|host| self.domain_matches(matcher, *index, rule, host))
                    }
                    GeoRuleKind::IpCidr | GeoRuleKind::IpCidr6 => ip.is_some_and(|ip| {
                        matcher.is_some_and(|matcher| matcher.custom_ip_matches(*index, ip))
                    }),
                    GeoRuleKind::DstPort => rule.port_matcher.as_ref().is_some_and(|matcher| {
                        matcher.match_metadata(
                            &Metadata {
                                dst_port: port,
                                ..Default::default()
                            },
                            &RuleMatchHelper,
                        )
                    }),
                }
            })
            .map(|(_, rule)| rule.action)
    }

    pub(super) fn action_for_domain(&self, host: &str) -> Option<GeoRouteAction> {
        let matcher = self.matcher.as_deref();
        self.rules
            .iter()
            .enumerate()
            .find(|(index, rule)| {
                matches!(
                    rule.kind,
                    GeoRuleKind::Geosite
                        | GeoRuleKind::Domain
                        | GeoRuleKind::DomainSuffix
                        | GeoRuleKind::DomainKeyword
                        | GeoRuleKind::DomainRegex
                ) && self.domain_matches(matcher, *index, rule, host)
            })
            .map(|(_, rule)| rule.action)
    }

    fn domain_matches(
        &self,
        matcher: Option<&GeoData>,
        index: usize,
        rule: &GeoRoutingRule,
        host: &str,
    ) -> bool {
        match rule.kind {
            GeoRuleKind::Geosite => {
                matcher.is_some_and(|matcher| matcher.geosite_matches(&rule.value, host))
            }
            GeoRuleKind::Domain
            | GeoRuleKind::DomainSuffix
            | GeoRuleKind::DomainKeyword
            | GeoRuleKind::DomainRegex => {
                matcher.is_some_and(|matcher| matcher.custom_domain_matches(index, host))
            }
            _ => false,
        }
    }
}

pub(super) fn parse_route_rule(value: &str) -> Option<GeoRoutingRule> {
    let mut fields = value.splitn(3, ',');
    let kind_text = fields.next()?.trim();
    let values = fields
        .next()
        .into_iter()
        .chain(fields.next())
        .map(str::trim)
        .collect::<Vec<_>>();
    let kind = match kind_text.trim().to_ascii_uppercase().as_str() {
        "GEOSITE" => GeoRuleKind::Geosite,
        "GEOIP" => GeoRuleKind::Geoip,
        "DOMAIN" => GeoRuleKind::Domain,
        "DOMAIN-SUFFIX" => GeoRuleKind::DomainSuffix,
        "DOMAIN-KEYWORD" => GeoRuleKind::DomainKeyword,
        "DOMAIN-REGEX" => GeoRuleKind::DomainRegex,
        "IP-CIDR" => GeoRuleKind::IpCidr,
        "IP-CIDR6" => GeoRuleKind::IpCidr6,
        "DST-PORT" => GeoRuleKind::DstPort,
        _ => return None,
    };
    if values.len() != 2 {
        return None;
    }
    let value = values[0].trim().to_ascii_lowercase();
    if value.is_empty() {
        return None;
    }
    let action_text = values[1].trim();
    let action = match action_text.to_ascii_uppercase().as_str() {
        "ACCELERATE" => GeoRouteAction::Accelerate,
        "UPDATE-SNI" | "UU-BANG" | "BANG" => GeoRouteAction::UpdateSni,
        "DIRECT" => GeoRouteAction::Direct,
        "DENY" | "REJECT" | "REJECT-DROP" => GeoRouteAction::Deny,
        _ => return None,
    };
    if matches!(action, GeoRouteAction::UpdateSni)
        && kind != GeoRuleKind::Geosite
        && !kind.is_domain()
    {
        return None;
    }
    let port_matcher = if kind == GeoRuleKind::DstPort {
        meow_rules::port::PortRule::new(&value, "route", false)
            .ok()
            .map(Arc::new)
    } else {
        None
    };
    Some(GeoRoutingRule {
        kind,
        value,
        action,
        port_matcher,
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use crate::geodata::GeoData;

    use super::{parse_route_rule, GeoRouteAction, GeoRoutingPolicy, GeoRuleKind};

    fn policy_with_test_data(values: &[&str]) -> GeoRoutingPolicy {
        let rules = values
            .iter()
            .map(|value| parse_route_rule(value).unwrap())
            .collect::<Vec<_>>();
        let geosite_tags = rules
            .iter()
            .filter(|rule| rule.kind == GeoRuleKind::Geosite)
            .map(|rule| rule.value.clone())
            .collect::<Vec<_>>();
        let geoip_tags = rules
            .iter()
            .filter(|rule| rule.kind == GeoRuleKind::Geoip)
            .map(|rule| rule.value.clone())
            .collect::<Vec<_>>();
        let custom_rules = rules
            .iter()
            .enumerate()
            .filter_map(|(index, rule)| {
                Some((
                    rule.kind.matcher_method()?.to_string(),
                    rule.value.clone(),
                    format!("route:{index}"),
                ))
            })
            .collect::<Vec<_>>();
        let matcher = GeoData::from_embedded(&geosite_tags, &geoip_tags, &custom_rules).unwrap();
        GeoRoutingPolicy {
            matcher: Some(Arc::new(matcher)),
            rules,
        }
    }

    #[test]
    fn parses_domain_update_sni_rule() {
        let rule = parse_route_rule("DOMAIN-SUFFIX,edge.example,UPDATE-SNI").unwrap();
        assert_eq!(rule.kind, GeoRuleKind::DomainSuffix);
        assert_eq!(rule.value, "edge.example");
        assert_eq!(rule.action, GeoRouteAction::UpdateSni);
    }

    #[test]
    fn parses_ip_range_direct_rule() {
        let rule = parse_route_rule("IP-CIDR,192.168.0.0/16,DIRECT").unwrap();
        assert_eq!(rule.kind, GeoRuleKind::IpCidr);
        assert_eq!(rule.action, GeoRouteAction::Direct);
    }

    #[test]
    fn rejects_update_sni_for_ip_range() {
        assert!(parse_route_rule("IP-CIDR,192.168.0.0/16,UPDATE-SNI").is_none());
    }

    #[test]
    fn parses_destination_port_range() {
        let rule = parse_route_rule("DST-PORT,8443-8444/443,DIRECT").unwrap();
        assert_eq!(rule.kind, GeoRuleKind::DstPort);
        assert_eq!(rule.action, GeoRouteAction::Direct);
    }

    #[test]
    fn first_matching_route_rule_wins_across_rule_types() {
        let target_ip = "10.1.2.3".parse().unwrap();
        let domain = "game.example.com";

        let geoip_first = policy_with_test_data(&[
            "GEOIP,private,DIRECT",
            "DOMAIN-SUFFIX,example.com,ACCELERATE",
            "DST-PORT,443,DIRECT",
        ]);
        assert_eq!(
            geoip_first.action(Some(domain), Some(target_ip), 443),
            Some(GeoRouteAction::Direct)
        );

        let domain_first = policy_with_test_data(&[
            "DOMAIN-SUFFIX,example.com,ACCELERATE",
            "GEOIP,private,DIRECT",
            "DST-PORT,443,DIRECT",
        ]);
        assert_eq!(
            domain_first.action(Some(domain), Some(target_ip), 443),
            Some(GeoRouteAction::Accelerate)
        );

        let port_first = policy_with_test_data(&[
            "DST-PORT,443,DIRECT",
            "DOMAIN-SUFFIX,example.com,ACCELERATE",
        ]);
        assert_eq!(
            port_first.action(Some(domain), Some(target_ip), 443),
            Some(GeoRouteAction::Direct)
        );
    }

    #[test]
    fn matching_reject_route_returns_deny_before_later_accelerate_rule() {
        let policy = policy_with_test_data(&[
            "DST-PORT,443,REJECT",
            "DOMAIN-SUFFIX,example.com,ACCELERATE",
        ]);

        assert_eq!(
            policy.action(Some("game.example.com"), None, 443),
            Some(GeoRouteAction::Deny)
        );
    }
}
