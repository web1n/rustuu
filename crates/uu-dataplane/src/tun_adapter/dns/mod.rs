use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use hickory_resolver::proto::op::{Message, MessageType, OpCode, ResponseCode};
use hickory_resolver::proto::rr::{DNSClass, RData, Record, RecordType};
use uu_proxy::{Backend, Endpoint, ProxyError};
use uu_tun::TunFlowKey;

mod tcp;

pub(super) use tcp::relay_dns_tcp_flow;

const MAX_DNS_ADDRESSES: usize = 4096;
const MAX_NAMES_PER_ADDRESS: usize = 8;
const MAX_DNS_TTL: Duration = Duration::from_secs(3600);
const MAX_CNAME_DEPTH: usize = 8;
const MAX_PENDING_DNS_QUERIES: usize = 100;
const DNS_QUERY_TIMEOUT: Duration = Duration::from_secs(10);

pub(super) async fn resolve_query(
    backend: &dyn Backend,
    query: &[u8],
) -> Result<Option<Vec<u8>>, ProxyError> {
    backend.resolve_dns(query).await
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PendingQuestion {
    hostname: String,
    query_type: RecordType,
}

#[derive(Debug)]
struct PendingQuery {
    questions: Vec<PendingQuestion>,
    expires: Instant,
}

#[derive(Default)]
struct DnsAnswerIndex {
    addresses: HashMap<String, Vec<(IpAddr, u32, RecordType)>>,
    aliases: HashMap<String, (String, u32)>,
}

impl DnsAnswerIndex {
    fn from_records(records: &[Record]) -> Self {
        let mut index = Self::default();
        for record in records {
            if record.dns_class != DNSClass::IN {
                continue;
            }
            let owner = normalize_name(record.name.to_ascii());
            match &record.data {
                RData::A(address) => index.addresses.entry(owner).or_default().push((
                    IpAddr::V4(address.0),
                    record.ttl,
                    RecordType::A,
                )),
                RData::AAAA(address) => index.addresses.entry(owner).or_default().push((
                    IpAddr::V6(address.0),
                    record.ttl,
                    RecordType::AAAA,
                )),
                RData::CNAME(target) => {
                    index
                        .aliases
                        .insert(owner, (normalize_name(target.0.to_ascii()), record.ttl));
                }
                _ => {}
            }
        }
        index
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct PendingKey {
    flow: TunFlowKey,
    transaction_id: u16,
}

#[derive(Default)]
pub(super) struct TunDnsCache {
    entries: Mutex<HashMap<IpAddr, HashMap<String, Instant>>>,
    pending: Mutex<HashMap<PendingKey, PendingQuery>>,
}

impl TunDnsCache {
    /// Returns a name only when the IP has exactly one active DNS association.
    /// Shared addresses stay unmapped so policy does not guess between domains.
    pub(super) fn hostname_for(&self, ip: IpAddr) -> Option<String> {
        self.hostname_for_at(ip, Instant::now())
    }

    pub(super) fn endpoint_for(&self, ip: IpAddr, port: u16) -> Endpoint {
        Endpoint {
            host: if port == 53 {
                ip.to_string()
            } else {
                self.hostname_for(ip).unwrap_or_else(|| ip.to_string())
            },
            port,
        }
    }

    fn hostname_for_at(&self, ip: IpAddr, now: Instant) -> Option<String> {
        let mut entries = self
            .entries
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let names = entries.get_mut(&ip)?;
        names.retain(|_, expires| *expires > now);
        if names.is_empty() {
            entries.remove(&ip);
            return None;
        }
        (names.len() == 1)
            .then(|| names.keys().next().cloned())
            .flatten()
    }

    pub(super) fn observe_query(&self, payload: &[u8], flow: TunFlowKey) {
        let Ok(message) = Message::from_vec(payload) else {
            return;
        };
        if flow.destination.port() != 53
            || message.metadata.message_type != MessageType::Query
            || message.metadata.op_code != OpCode::Query
            || message.metadata.truncation
        {
            return;
        }
        let Some(questions) = parse_questions(&message) else {
            return;
        };

        let now = Instant::now();
        let key = PendingKey {
            flow,
            transaction_id: message.metadata.id,
        };
        let mut pending = self
            .pending
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        pending.retain(|_, query| query.expires > now);
        if !pending.contains_key(&key) && pending.len() >= MAX_PENDING_DNS_QUERIES {
            if let Some(eviction_key) = pending.keys().next().copied() {
                pending.remove(&eviction_key);
            }
        }
        pending.insert(
            key,
            PendingQuery {
                questions,
                expires: now + DNS_QUERY_TIMEOUT,
            },
        );
    }

    pub(super) fn observe_response(&self, payload: &[u8], flow: TunFlowKey) {
        let Ok(message) = Message::from_vec(payload) else {
            return;
        };
        if message.metadata.message_type != MessageType::Response
            || message.metadata.op_code != OpCode::Query
        {
            return;
        }
        let Some(questions) = parse_questions(&message) else {
            return;
        };
        let now = Instant::now();
        let key = PendingKey {
            flow,
            transaction_id: message.metadata.id,
        };
        {
            let mut pending = self
                .pending
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            pending.retain(|_, query| query.expires > now);
            let Some(query) = pending.get(&key) else {
                return;
            };
            if query.questions != questions {
                return;
            }
            pending.remove(&key);
        }
        if message.metadata.response_code != ResponseCode::NoError || message.metadata.truncation {
            return;
        }

        let answers = DnsAnswerIndex::from_records(&message.answers);
        self.prune_at(now);
        for question in questions {
            self.cache_question_answers(&question, &answers, now);
        }
    }

    fn cache_question_answers(
        &self,
        question: &PendingQuestion,
        answers: &DnsAnswerIndex,
        now: Instant,
    ) {
        let mut owner = question.hostname.clone();
        let mut ttl = u32::MAX;
        for _ in 0..=MAX_CNAME_DEPTH {
            if let Some(records) = answers.addresses.get(&owner) {
                for (ip, record_ttl, record_type) in records {
                    if *record_type == question.query_type {
                        self.insert_at(*ip, &question.hostname, ttl.min(*record_ttl), now);
                    }
                }
            }
            let Some((target, alias_ttl)) = answers.aliases.get(&owner) else {
                break;
            };
            ttl = ttl.min(*alias_ttl);
            owner = target.clone();
        }
    }

    fn insert_at(&self, ip: IpAddr, hostname: &str, ttl: u32, now: Instant) {
        let hostname = normalize_name(hostname.to_owned());
        let ttl = Duration::from_secs(u64::from(ttl)).min(MAX_DNS_TTL);
        if hostname.is_empty() || ttl.is_zero() {
            return;
        }

        let mut entries = self
            .entries
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let remove_ip = entries.get_mut(&ip).is_some_and(|names| {
            names.retain(|_, expires| *expires > now);
            names.is_empty()
        });
        if remove_ip {
            entries.remove(&ip);
        }
        if !entries.contains_key(&ip) && entries.len() >= MAX_DNS_ADDRESSES {
            if let Some(eviction_key) = entries.keys().next().copied() {
                entries.remove(&eviction_key);
            }
        }

        let names = entries.entry(ip).or_default();
        if !names.contains_key(&hostname) && names.len() >= MAX_NAMES_PER_ADDRESS {
            return;
        }
        names.insert(hostname, now + ttl);
    }

    fn prune_at(&self, now: Instant) {
        let mut entries = self
            .entries
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        entries.retain(|_, names| {
            names.retain(|_, expires| *expires > now);
            !names.is_empty()
        });
    }
}

fn parse_questions(message: &Message) -> Option<Vec<PendingQuestion>> {
    if message.queries.is_empty() {
        return None;
    }
    let mut questions = Vec::with_capacity(message.queries.len());
    for query in &message.queries {
        if query.query_class() != DNSClass::IN
            || !matches!(query.query_type(), RecordType::A | RecordType::AAAA)
        {
            return None;
        }
        let hostname = normalize_name(query.name().to_ascii());
        if hostname.is_empty() {
            return None;
        }
        questions.push(PendingQuestion {
            hostname,
            query_type: query.query_type(),
        });
    }
    Some(questions)
}

fn normalize_name(name: String) -> String {
    name.trim_end_matches('.').to_ascii_lowercase()
}

#[cfg(test)]
mod tests;
