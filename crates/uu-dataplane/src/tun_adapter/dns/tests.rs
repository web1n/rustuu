use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use hickory_resolver::proto::op::{Message, MessageType, OpCode, Query, ResponseCode};
use hickory_resolver::proto::rr::rdata::{A, AAAA, CNAME};
use hickory_resolver::proto::rr::{Name, RData, Record, RecordType};
use uu_proxy::{Backend, BoxStream, Endpoint, ProxyError};

use super::{resolve_query, TunDnsCache};
use uu_tun::{TunFlowKey, TunFlowProtocol};

struct QueryBackend {
    calls: AtomicUsize,
}

#[async_trait]
impl Backend for QueryBackend {
    async fn open(&self, _target: Endpoint) -> Result<BoxStream, ProxyError> {
        Err(ProxyError::Unsupported("unused in DNS test".into()))
    }

    async fn resolve_dns_query(&self, _query: &[u8]) -> Result<Option<Vec<u8>>, ProxyError> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        Ok(Some(vec![1, 2, 3]))
    }
}

#[tokio::test]
async fn built_in_hosts_are_answered_before_the_backend_dns_resolver() {
    let cache = TunDnsCache::default();
    let backend = QueryBackend {
        calls: AtomicUsize::new(0),
    };
    let flow = flow();
    let request = query(53, Name::from_ascii("example.ruu").unwrap(), RecordType::A)
        .to_vec()
        .unwrap();
    cache.observe_query(&request, flow);

    let response = resolve_query(&backend, &request).await.unwrap().unwrap();
    cache.observe_response(&response, flow);
    let response = Message::from_vec(&response).unwrap();

    assert_eq!(backend.calls.load(Ordering::Relaxed), 0);
    assert!(matches!(
        response.answers[0].data,
        RData::A(address) if address.0 == Ipv4Addr::new(11, 4, 5, 14)
    ));
    assert_eq!(
        cache.hostname_for(IpAddr::V4(Ipv4Addr::new(11, 4, 5, 14))),
        Some("example.ruu".to_owned())
    );
}

#[tokio::test]
async fn non_host_queries_delegate_to_the_backend_resolver() {
    let backend = QueryBackend {
        calls: AtomicUsize::new(0),
    };
    let request = query(54, Name::from_ascii("game.example").unwrap(), RecordType::A)
        .to_vec()
        .unwrap();

    assert_eq!(
        resolve_query(&backend, &request).await.unwrap(),
        Some(vec![1, 2, 3])
    );
    assert_eq!(backend.calls.load(Ordering::Relaxed), 1);
}

#[test]
fn dns_answer_maps_a_records_to_the_question_name() {
    let cache = TunDnsCache::default();
    let name = Name::from_ascii("game.example").unwrap();
    let mut response = response(name.clone(), RecordType::A);
    response.add_answer(Record::from_rdata(
        name.clone(),
        60,
        RData::A(A::new(203, 0, 113, 8)),
    ));

    observe_answer(&cache, &response, name, RecordType::A);

    assert_eq!(
        cache.hostname_for(IpAddr::V4(Ipv4Addr::new(203, 0, 113, 8))),
        Some("game.example".to_owned())
    );
}

#[test]
fn endpoint_lookup_uses_cached_name_and_preserves_port() {
    let cache = TunDnsCache::default();
    let ip = IpAddr::V4(Ipv4Addr::new(203, 0, 113, 13));
    cache.insert_at(ip, "game.example", 60, Instant::now());

    assert_eq!(
        cache.endpoint_for(ip, 443),
        uu_proxy::Endpoint {
            host: "game.example".to_owned(),
            port: 443,
        }
    );
}

#[test]
fn endpoint_lookup_without_cache_keeps_the_original_ip() {
    let cache = TunDnsCache::default();
    let ip = IpAddr::V4(Ipv4Addr::new(203, 0, 113, 15));

    assert_eq!(
        cache.endpoint_for(ip, 443),
        uu_proxy::Endpoint {
            host: ip.to_string(),
            port: 443,
        }
    );
}

#[test]
fn dns_upstream_endpoint_stays_an_ip() {
    let cache = TunDnsCache::default();
    let ip = IpAddr::V4(Ipv4Addr::new(203, 0, 113, 16));
    cache.insert_at(ip, "resolver.example", 60, Instant::now());

    assert_eq!(
        cache.endpoint_for(ip, 53),
        uu_proxy::Endpoint {
            host: ip.to_string(),
            port: 53,
        }
    );
}

#[test]
fn dns_answer_maps_aaaa_records_to_the_question_name() {
    let cache = TunDnsCache::default();
    let name = Name::from_ascii("v6.game.example").unwrap();
    let ip = "2001:db8::15".parse().unwrap();
    let mut response = response(name.clone(), RecordType::AAAA);
    response.add_answer(Record::from_rdata(name.clone(), 60, RData::AAAA(AAAA(ip))));

    observe_answer(&cache, &response, name, RecordType::AAAA);

    assert_eq!(
        cache.hostname_for(IpAddr::V6(ip)),
        Some("v6.game.example".to_owned())
    );
}

#[test]
fn dns_ttl_is_capped_at_one_hour() {
    let cache = TunDnsCache::default();
    let now = Instant::now();
    let ip = IpAddr::V4(Ipv4Addr::new(203, 0, 113, 14));
    cache.insert_at(ip, "game.example", 7200, now);

    assert_eq!(
        cache.hostname_for_at(ip, now + Duration::from_secs(3599)),
        Some("game.example".to_owned())
    );
    assert_eq!(
        cache.hostname_for_at(ip, now + Duration::from_secs(3601)),
        None
    );
}

#[test]
fn cname_chain_maps_the_original_question_name() {
    let cache = TunDnsCache::default();
    let alias = Name::from_ascii("play.example").unwrap();
    let canonical = Name::from_ascii("edge.cdn.example").unwrap();
    let mut response = response(alias.clone(), RecordType::A);
    response.add_answer(Record::from_rdata(
        alias.clone(),
        120,
        RData::CNAME(CNAME(canonical.clone())),
    ));
    response.add_answer(Record::from_rdata(
        canonical,
        60,
        RData::A(A::new(198, 51, 100, 9)),
    ));

    observe_answer(&cache, &response, alias, RecordType::A);

    assert_eq!(
        cache.hostname_for(IpAddr::V4(Ipv4Addr::new(198, 51, 100, 9))),
        Some("play.example".to_owned())
    );
}

#[test]
fn shared_ip_is_unmapped_until_only_one_name_remains() {
    let cache = TunDnsCache::default();
    let now = Instant::now();
    let ip = IpAddr::V4(Ipv4Addr::new(198, 51, 100, 10));
    cache.insert_at(ip, "one.example", 30, now);
    cache.insert_at(ip, "two.example", 5, now);

    assert_eq!(cache.hostname_for_at(ip, now), None);
    assert_eq!(
        cache.hostname_for_at(ip, now + Duration::from_secs(6)),
        Some("one.example".to_owned())
    );
}

#[test]
fn zero_ttl_and_negative_dns_answers_are_not_cached() {
    let cache = TunDnsCache::default();
    let name = Name::from_ascii("temporary.example").unwrap();
    let ip = IpAddr::V4(Ipv4Addr::new(203, 0, 113, 12));
    let mut zero_ttl = response(name.clone(), RecordType::A);
    zero_ttl.add_answer(Record::from_rdata(
        name.clone(),
        0,
        RData::A(A::new(203, 0, 113, 12)),
    ));
    observe_answer(&cache, &zero_ttl, name.clone(), RecordType::A);
    assert_eq!(cache.hostname_for(ip), None);

    let mut negative = response(name.clone(), RecordType::A);
    negative.metadata.response_code = ResponseCode::NXDomain;
    negative.add_answer(Record::from_rdata(
        name.clone(),
        60,
        RData::A(A::new(203, 0, 113, 12)),
    ));
    observe_answer(&cache, &negative, name, RecordType::A);
    assert_eq!(cache.hostname_for(ip), None);
}

#[test]
fn dns_answer_must_match_pending_flow_id_and_question() {
    let cache = TunDnsCache::default();
    let name = Name::from_ascii("game.example").unwrap();
    let ip = IpAddr::V4(Ipv4Addr::new(203, 0, 113, 20));
    let flow = flow();
    let mut response = response(name.clone(), RecordType::A);
    response.add_answer(Record::from_rdata(
        name.clone(),
        60,
        RData::A(A::new(203, 0, 113, 20)),
    ));
    let response_bytes = response.to_vec().unwrap();
    cache.observe_query(
        &query(7, Name::from_ascii("game.example").unwrap(), RecordType::A)
            .to_vec()
            .unwrap(),
        flow,
    );

    let other_flow = TunFlowKey {
        source: SocketAddr::from((Ipv4Addr::new(192, 0, 2, 99), 53001)),
        ..flow
    };
    cache.observe_response(&response_bytes, other_flow);
    let mut wrong_id = response.clone();
    wrong_id.metadata.id = 8;
    cache.observe_response(&wrong_id.to_vec().unwrap(), flow);
    let mut wrong_question = response.clone();
    wrong_question.queries[0] =
        Query::query(Name::from_ascii("other.example").unwrap(), RecordType::A);
    cache.observe_response(&wrong_question.to_vec().unwrap(), flow);
    assert_eq!(cache.hostname_for(ip), None);

    cache.observe_response(&response_bytes, flow);
    assert_eq!(cache.hostname_for(ip), Some("game.example".to_owned()));
}

#[test]
fn pending_dns_queries_are_limited_to_one_hundred() {
    let cache = TunDnsCache::default();
    let flow = flow();

    for id in 0..101 {
        cache.observe_query(
            &query(
                id,
                Name::from_ascii(format!("query-{id}.example")).unwrap(),
                RecordType::A,
            )
            .to_vec()
            .unwrap(),
            flow,
        );
    }

    assert_eq!(cache.pending.lock().unwrap().len(), 100);
}

fn observe_answer(
    cache: &TunDnsCache,
    response: &Message,
    question: Name,
    record_type: RecordType,
) {
    let flow = flow();
    let request = query(response.metadata.id, question, record_type);
    cache.observe_query(&request.to_vec().unwrap(), flow);
    cache.observe_response(&response.to_vec().unwrap(), flow);
}

fn flow() -> TunFlowKey {
    TunFlowKey {
        protocol: TunFlowProtocol::Udp,
        source: SocketAddr::from((Ipv4Addr::new(192, 0, 2, 2), 53000)),
        destination: SocketAddr::from((Ipv4Addr::new(198, 51, 100, 53), 53)),
    }
}

fn query(id: u16, name: Name, record_type: RecordType) -> Message {
    let mut message = Message::new(id, MessageType::Query, OpCode::Query);
    message.add_query(Query::query(name, record_type));
    message
}

fn response(name: Name, record_type: RecordType) -> Message {
    let mut message = Message::new(7, MessageType::Response, OpCode::Query);
    message.add_query(Query::query(name, record_type));
    message
}
