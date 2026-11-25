use std::net::IpAddr;

use regex::Regex;

#[derive(Clone)]
pub(super) struct DomainRule {
    pub(super) pattern: Regex,
    pub(super) symbol: RuleSymbol,
    pub(super) port: Option<u16>,
    pub(super) mapped: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum RuleSymbol {
    Plain,
    Exclude,
    Include,
    Priority,
    Redirect,
}

impl RuleSymbol {
    pub(super) fn priority(self) -> u8 {
        match self {
            Self::Priority => 0,
            Self::Plain => 1,
            Self::Include => 2,
            Self::Redirect => 3,
            Self::Exclude => 4,
        }
    }

    pub(super) fn excluded(self) -> bool {
        matches!(self, Self::Exclude)
    }

    pub(super) fn allows(self) -> bool {
        !matches!(self, Self::Exclude | Self::Redirect)
    }
}

pub(super) fn parse_uu_rule(value: &str, source: &str) -> Option<DomainRule> {
    let mut raw = value.trim();
    let symbol = raw.chars().next().and_then(|symbol| {
        if source == "sni_host" {
            match symbol {
                '-' => Some(RuleSymbol::Exclude),
                '+' => Some(RuleSymbol::Include),
                '!' => Some(RuleSymbol::Priority),
                '>' => Some(RuleSymbol::Redirect),
                _ => None,
            }
        } else {
            (symbol == '-').then_some(RuleSymbol::Exclude)
        }
    });
    if symbol.is_some() {
        raw = &raw[1..];
    }
    let mut parts = raw.split_whitespace();
    let mut pattern = parts.next()?.to_string();
    let mut port = None;
    if let Some((host, suffix)) = pattern.rsplit_once(':') {
        if let Ok(value) = suffix.parse::<u16>() {
            pattern = host.to_string();
            port = Some(value);
        }
    }
    let regex = domain_regex(&pattern).ok()?;
    let mapped = parts.next().and_then(|value| {
        value
            .parse::<IpAddr>()
            .ok()
            .map(|address| address.to_string())
    });
    Some(DomainRule {
        pattern: regex,
        symbol: symbol.unwrap_or(RuleSymbol::Plain),
        port,
        mapped,
    })
}

fn domain_regex(value: &str) -> Result<Regex, regex::Error> {
    let has_regex = value
        .chars()
        .any(|character| r"\*+?^$[](){}|".contains(character));
    if has_regex {
        Regex::new(&format!("(?:{value})"))
    } else {
        Regex::new(&format!("^{}$", regex::escape(value)))
    }
}
