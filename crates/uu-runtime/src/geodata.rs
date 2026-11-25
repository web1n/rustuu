use std::{
    collections::{HashMap, HashSet},
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
};

use geosite_rs::{decode_geoip, GeoIpList};
use meow_common::{Metadata, Rule, RuleMatchHelper};
use meow_rules::{
    domain::DomainRule,
    domain_keyword::DomainKeywordRule,
    domain_regex::DomainRegexRule,
    domain_suffix::DomainSuffixRule,
    geosite::GeositeDB,
    ipcidr::IpCidrRule,
    rule_set::{IpCidrRuleSet, RuleSet},
};

pub(crate) struct GeoData {
    /// Custom rules are kept as individual matchers.
    rules: Vec<Box<dyn Rule>>,
    /// GeoSite DAT entries are indexed by meow-rules' domain trie/keyword/
    /// regex buckets instead of being scanned as individual rules.
    geosite: Option<GeositeDB>,
    /// GeoIP entries are coalesced into one interval index per route target.
    geoip_rules: Vec<(IpCidrRuleSet, String)>,
}

impl std::fmt::Debug for GeoData {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("GeoData")
            .field("custom_rule_count", &self.rules.len())
            .field("geoip_target_count", &self.geoip_rules.len())
            .finish()
    }
}

impl GeoData {
    /// Builds a matcher for the configured GeoSite/GeoIP categories. The
    /// matcher is separate from the UU text rules: a geodata hit is an
    /// independent route source, not a generated `!pattern` entry.
    pub(crate) fn from_embedded(
        geosite_tags: &[String],
        geoip_tags: &[String],
        custom_rules: &[(String, String, String)],
    ) -> Result<Self, String> {
        let geosite = if geosite_tags.is_empty() {
            None
        } else {
            let allowed = geosite_tags
                .iter()
                .map(|tag| tag.trim().to_ascii_lowercase())
                .filter(|tag| !tag.is_empty())
                .collect::<HashSet<_>>();
            Some(
                GeositeDB::from_bytes(
                    include_bytes!(concat!(env!("OUT_DIR"), "/geosite.dat")),
                    Some(&allowed),
                )
                .map_err(|error| format!("decode geosite.dat failed: {error}"))?,
            )
        };
        let selected_geoip_tags = geoip_tags
            .iter()
            .map(|tag| tag.trim().to_ascii_lowercase())
            .filter(|tag| !tag.is_empty())
            .collect::<HashSet<_>>();
        let geoip = decode_geoip_if_selected(
            &selected_geoip_tags,
            include_bytes!(concat!(env!("OUT_DIR"), "/geoip.dat")),
        )?;
        Self::from_indexed(geosite, geoip, selected_geoip_tags, custom_rules)
    }

    fn from_indexed(
        geosite: Option<GeositeDB>,
        geoip: Option<GeoIpList>,
        selected_geoip_tags: HashSet<String>,
        custom_rules: &[(String, String, String)],
    ) -> Result<Self, String> {
        let rules = custom_rules
            .iter()
            .map(|(method, value, target)| build_rule(method, value, target))
            .collect::<Result<Vec<_>, _>>()?;
        let mut ranges_by_target = HashMap::<String, Vec<String>>::new();
        if let Some(geoip) = geoip {
            for group in geoip.entry {
                let tag = group.country_code.trim().to_ascii_lowercase();
                if !selected_geoip_tags.contains(&tag) || group.reverse_match {
                    continue;
                }
                let target = format!("geoip:{tag}");
                for cidr in group.cidr {
                    let Some((_, value)) = cidr_rule(&cidr.ip, cidr.prefix) else {
                        continue;
                    };
                    ranges_by_target
                        .entry(target.clone())
                        .or_default()
                        .push(value);
                }
            }
        }
        let geoip_rules = ranges_by_target
            .into_iter()
            .map(|(target, entries)| (IpCidrRuleSet::from_entries(&entries), target))
            .collect();
        Ok(Self {
            rules,
            geosite,
            geoip_rules,
        })
    }

    pub(crate) fn geosite_matches(&self, tag: &str, host: &str) -> bool {
        let host = normalize_host(host);
        if let Some(geosite) = self.geosite.as_ref() {
            return geosite.lookup(&tag.to_ascii_lowercase(), &host);
        }
        let target = format!("geosite:{}", tag.to_ascii_lowercase());
        let metadata = Metadata {
            host: host.into(),
            ..Default::default()
        };
        self.rules
            .iter()
            .filter(|rule| rule.adapter() == target.as_str())
            .any(|rule| rule.match_metadata(&metadata, &RuleMatchHelper))
    }

    pub(crate) fn geoip_matches(&self, tag: &str, ip: IpAddr) -> bool {
        let target = format!("geoip:{}", tag.to_ascii_lowercase());
        let metadata = Metadata {
            dst_ip: Some(ip),
            ..Default::default()
        };
        if let Some((matcher, _)) = self
            .geoip_rules
            .iter()
            .find(|(_, candidate)| candidate == &target)
        {
            return matcher.matches(&metadata, &RuleMatchHelper);
        }
        self.rules
            .iter()
            .filter(|rule| rule.adapter() == target.as_str())
            .any(|rule| rule.match_metadata(&metadata, &RuleMatchHelper))
    }

    pub(crate) fn custom_domain_matches(&self, route_index: usize, host: &str) -> bool {
        let host = normalize_host(host);
        let metadata = Metadata {
            host: host.into(),
            ..Default::default()
        };
        self.custom_rule_matches(route_index, &metadata)
    }

    pub(crate) fn custom_ip_matches(&self, route_index: usize, ip: IpAddr) -> bool {
        let metadata = Metadata {
            dst_ip: Some(ip),
            ..Default::default()
        };
        self.custom_rule_matches(route_index, &metadata)
    }

    fn custom_rule_matches(&self, route_index: usize, metadata: &Metadata) -> bool {
        let target = format!("route:{route_index}");
        self.rules
            .iter()
            .find(|rule| rule.adapter() == target.as_str())
            .is_some_and(|rule| rule.match_metadata(metadata, &RuleMatchHelper))
    }
}

fn decode_geoip_if_selected(
    selected_tags: &HashSet<String>,
    data: &[u8],
) -> Result<Option<GeoIpList>, String> {
    if selected_tags.is_empty() {
        return Ok(None);
    }
    decode_geoip(data)
        .map(Some)
        .map_err(|error| format!("decode geoip.dat failed: {error}"))
}

fn build_rule(method: &str, value: &str, target: &str) -> Result<Box<dyn Rule>, String> {
    match method {
        "DOMAIN" => Ok(Box::new(DomainRule::new(value, target))),
        "DOMAIN-SUFFIX" => Ok(Box::new(DomainSuffixRule::new(value, target))),
        "DOMAIN-KEYWORD" => Ok(Box::new(DomainKeywordRule::new(value, target))),
        "DOMAIN-REGEX" => DomainRegexRule::new(value, target)
            .map(|rule| Box::new(rule) as Box<dyn Rule>)
            .map_err(|error| format!("invalid DOMAIN-REGEX pattern {value:?}: {error}")),
        "IP-CIDR" | "IP-CIDR6" => IpCidrRule::new(value, target, false, true)
            .map(|rule| Box::new(rule) as Box<dyn Rule>)
            .map_err(|error| format!("invalid {method} range {value:?}: {error}")),
        _ => Err(format!("unsupported generated rule method {method}")),
    }
}

fn cidr_rule(ip: &[u8], prefix: u32) -> Option<(&'static str, String)> {
    match ip {
        [a, b, c, d] if prefix <= 32 => Some((
            "IP-CIDR",
            format!("{}/{}", Ipv4Addr::new(*a, *b, *c, *d), prefix),
        )),
        _ if ip.len() == 16 && prefix <= 128 => {
            let address: [u8; 16] = ip.try_into().ok()?;
            Some((
                "IP-CIDR6",
                format!("{}/{}", Ipv6Addr::from(address), prefix),
            ))
        }
        _ => None,
    }
}

fn normalize_host(value: &str) -> String {
    value.trim().trim_end_matches('.').to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::net::IpAddr;

    use super::{decode_geoip_if_selected, GeoData};

    #[test]
    fn skips_geoip_decode_without_selected_tags() {
        assert!(decode_geoip_if_selected(&HashSet::new(), &[0xff])
            .unwrap()
            .is_none());
    }

    #[test]
    fn embedded_matchers_cover_the_production_geosite_and_geoip_indexes() {
        let geosite = vec!["private".to_string()];
        let geoip = vec!["private".to_string()];
        let data = GeoData::from_embedded(&geosite, &geoip, &[]).unwrap();

        assert!(data.geosite_matches("private", "localhost"));
        assert!(!data.geosite_matches("private", "example.com"));
        assert!(data.geoip_matches("private", "10.1.2.3".parse::<IpAddr>().unwrap()));
        assert!(!data.geoip_matches("private", "11.1.2.3".parse::<IpAddr>().unwrap()));
    }

    #[test]
    fn embedded_custom_domain_and_ip_rules_match_their_route_ids() {
        let custom_rules = vec![
            (
                "DOMAIN-SUFFIX".to_string(),
                "example.com".to_string(),
                "route:4".to_string(),
            ),
            (
                "IP-CIDR".to_string(),
                "192.0.2.0/24".to_string(),
                "route:5".to_string(),
            ),
        ];
        let data = GeoData::from_embedded(&[], &[], &custom_rules).unwrap();

        assert!(data.custom_domain_matches(4, "www.example.com"));
        assert!(!data.custom_domain_matches(4, "notexample.com"));
        assert!(data.custom_ip_matches(5, "192.0.2.9".parse().unwrap()));
        assert!(!data.custom_ip_matches(4, "192.0.2.9".parse().unwrap()));
    }
}
