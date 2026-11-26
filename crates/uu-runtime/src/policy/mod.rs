use std::net::IpAddr;
use std::sync::{Arc, OnceLock};

use smallvec::SmallVec;
use uu_control::BoundUserSnapshot;

#[path = "route.rs"]
mod routing;
#[path = "uu.rs"]
mod uu;

use routing::{GeoRouteAction, GeoRoutingPolicy};
use uu::{parse_uu_rule, DomainRule, RuleSymbol};

pub(crate) const GEO_ROUTING_RULES: &[&str] = &["GEOSITE,private,DIRECT", "GEOIP,private,DIRECT"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DomainDecision {
    Accelerate,
    Direct,
    Deny,
    Redirect,
}

#[derive(Clone, Default)]
pub(crate) struct DomainPolicy {
    rules: Vec<DomainRule>,
    routing: Arc<GeoRoutingPolicy>,
    update_sni_port_offset: Option<i32>,
    update_sni_peers: Vec<(IpAddr, u8)>,
}

#[derive(Clone, Copy)]
pub(crate) struct UpdateSniTarget {
    pub(crate) rule_ip: IpAddr,
    pub(crate) matched_ip: IpAddr,
    pub(crate) key: u8,
    pub(crate) port_offset: i32,
}

impl DomainPolicy {
    pub(crate) fn from_snapshot(
        snapshot: &uu_control::AccSnapshot,
        bound_user: Option<&BoundUserSnapshot>,
    ) -> Self {
        let mut rules = Vec::new();
        for (source, values) in [
            ("sni_host", &snapshot.sni_hosts),
            ("resolve_domain", &snapshot.resolve_domains),
        ] {
            for value in values {
                if let Some(rule) = parse_uu_rule(value, source) {
                    rules.push(rule);
                }
            }
        }
        let routing = shared_routing_policy();

        let mut update_sni_peers = Vec::new();
        if let Some(bound_user) = bound_user {
            for entry in &bound_user.sni_ip_keys {
                let (Some(ip), Some(key)) = (&entry.ip, entry.key) else {
                    continue;
                };
                let Ok(ip) = ip.parse::<IpAddr>() else {
                    continue;
                };
                let Ok(key) = u8::try_from(key) else {
                    continue;
                };
                update_sni_peers.push((ip, key));
            }
        }
        Self {
            rules,
            routing,
            update_sni_port_offset: bound_user.and_then(|value| value.sni_encrypt_port_offset),
            update_sni_peers,
        }
    }

    pub(crate) fn update_sni_target(
        &self,
        host: &str,
        target_host: &str,
        port: u16,
    ) -> Option<UpdateSniTarget> {
        if uu_net::is_local_domain(host) {
            return None;
        }
        let mut matching = self.matching(host, port);
        if matching
            .iter()
            .any(|rule| rule.symbol.excluded() || matches!(rule.symbol, RuleSymbol::Redirect))
        {
            return None;
        }
        let route_action =
            self.routing
                .action(Some(host), target_host.parse::<IpAddr>().ok(), port);
        if matches!(
            route_action,
            Some(GeoRouteAction::Direct | GeoRouteAction::Deny)
        ) {
            return None;
        }
        matching.sort_by_key(|rule| rule.symbol.priority());
        let rule = matching
            .into_iter()
            .find(|rule| matches!(rule.symbol, RuleSymbol::Priority));
        if rule.is_none() && !matches!(route_action, Some(GeoRouteAction::UpdateSni)) {
            return None;
        }
        let (matched_ip, key) = self.update_sni_peers.first().copied()?;
        let rule_ip = rule
            .and_then(|rule| rule.mapped.as_deref())
            .and_then(|value| value.parse::<IpAddr>().ok())
            .unwrap_or(matched_ip);
        let port_offset = self.update_sni_port_offset?;
        Some(UpdateSniTarget {
            rule_ip,
            matched_ip,
            key,
            port_offset,
        })
    }

    pub(crate) fn decision(&self, host: &str, port: u16) -> DomainDecision {
        let (domain, ip) = match host.parse::<IpAddr>() {
            Ok(ip) => (None, Some(ip)),
            Err(_) => (Some(host), None),
        };
        self.routing
            .action(domain, ip, port)
            .map_or(DomainDecision::Direct, GeoRouteAction::to_decision)
    }

    pub(crate) fn decision_for_target(
        &self,
        route_host: &str,
        target_host: &str,
        port: u16,
    ) -> DomainDecision {
        if uu_net::is_local_domain(route_host) {
            return DomainDecision::Direct;
        }
        if route_host.parse::<IpAddr>().is_ok() {
            return self.decision(route_host, port);
        }

        self.domain_decision(route_host, target_host, port)
            .unwrap_or(DomainDecision::Direct)
    }

    fn domain_decision(&self, host: &str, target_host: &str, port: u16) -> Option<DomainDecision> {
        let matching = self.matching(host, port);
        if matching.iter().any(|rule| rule.symbol.excluded()) {
            return Some(DomainDecision::Direct);
        }
        if matching
            .iter()
            .any(|rule| matches!(rule.symbol, RuleSymbol::Redirect))
        {
            return Some(DomainDecision::Redirect);
        }
        if let Some(action) =
            self.routing
                .action(Some(host), target_host.parse::<IpAddr>().ok(), port)
        {
            return Some(action.to_decision());
        }
        if matching.iter().any(|rule| rule.symbol.allows()) {
            return Some(DomainDecision::Accelerate);
        }
        if matching.is_empty() {
            None
        } else {
            Some(DomainDecision::Deny)
        }
    }

    pub(crate) fn mapped_address(&self, host: &str, port: u16) -> Option<String> {
        let mut matching = self.matching(host, port);
        if matching.iter().any(|rule| rule.symbol.excluded()) {
            return None;
        }
        matching.sort_by_key(|rule| rule.symbol.priority());
        matching
            .into_iter()
            .find(|rule| rule.symbol.allows() && rule.mapped.is_some())
            .and_then(|rule| rule.mapped.clone())
    }

    pub(crate) fn should_use_tunneled_dns(&self, host: &str) -> bool {
        let normalized = host.trim_end_matches('.').to_ascii_lowercase();
        if uu_net::is_local_domain(&normalized) {
            return false;
        }
        let matching = self.matching_domain(&normalized);

        if matching
            .iter()
            .any(|rule| rule.symbol.excluded() || matches!(rule.symbol, RuleSymbol::Redirect))
        {
            return false;
        }
        if let Some(action) = self.routing.action_for_domain(&normalized) {
            return matches!(
                action,
                GeoRouteAction::Accelerate | GeoRouteAction::UpdateSni
            );
        }
        matching.iter().any(|rule| rule.symbol.allows())
    }

    fn matching(&self, host: &str, port: u16) -> SmallVec<[&DomainRule; 8]> {
        self.matching_domain(host)
            .into_iter()
            .filter(|rule| rule.port.is_none_or(|rule_port| rule_port == port))
            .collect()
    }

    fn matching_domain(&self, host: &str) -> SmallVec<[&DomainRule; 8]> {
        let normalized = host.trim_end_matches('.').to_ascii_lowercase();
        self.rules
            .iter()
            .filter(|rule| rule.pattern.is_match(&normalized))
            .collect()
    }
}

fn shared_routing_policy() -> Arc<GeoRoutingPolicy> {
    static ROUTING: OnceLock<Arc<GeoRoutingPolicy>> = OnceLock::new();
    Arc::clone(ROUTING.get_or_init(|| Arc::new(GeoRoutingPolicy::from_rules(GEO_ROUTING_RULES))))
}

impl GeoRouteAction {
    fn to_decision(self) -> DomainDecision {
        match self {
            Self::Accelerate => DomainDecision::Accelerate,
            Self::UpdateSni => DomainDecision::Accelerate,
            Self::Direct => DomainDecision::Direct,
            Self::Deny => DomainDecision::Deny,
        }
    }
}

#[cfg(test)]
pub(crate) mod test_fixtures {
    use super::{parse_uu_rule, DomainPolicy};

    pub(crate) const ACCELERATED_HOST: &str = "accelerated.example";

    pub(crate) fn accelerated_policy() -> DomainPolicy {
        let rule = parse_uu_rule(&format!("+{ACCELERATED_HOST}"), "sni_host").unwrap();
        DomainPolicy {
            rules: vec![rule],
            ..DomainPolicy::default()
        }
    }
}

#[cfg(test)]
mod tests;
