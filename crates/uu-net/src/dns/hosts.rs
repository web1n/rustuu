use std::net::{IpAddr, Ipv4Addr, SocketAddr};

use hickory_resolver::proto::op::{Message, MessageType, OpCode};
use hickory_resolver::proto::rr::rdata::{A, AAAA};
use hickory_resolver::proto::rr::{DNSClass, RData, Record, RecordType};

const HOST_TTL: u32 = 60;

struct HostEntry {
    hostname: &'static str,
    addresses: &'static [IpAddr],
}

const EXAMPLE_RUU: &[IpAddr] = &[IpAddr::V4(Ipv4Addr::new(11, 4, 5, 14))];
const HOSTS: &[HostEntry] = &[HostEntry {
    hostname: "example.ruu",
    addresses: EXAMPLE_RUU,
}];

pub fn host_addresses(hostname: &str) -> Option<&'static [IpAddr]> {
    let hostname = hostname.trim_end_matches('.').to_ascii_lowercase();
    HOSTS
        .iter()
        .find(|entry| entry.hostname == hostname)
        .map(|entry| entry.addresses)
}

pub fn host_dns_response(query_bytes: &[u8]) -> Option<Vec<u8>> {
    let query = Message::from_vec(query_bytes).ok()?;
    if query.metadata.message_type != MessageType::Query
        || query.metadata.op_code != OpCode::Query
        || query.metadata.truncation
        || query.queries.len() != 1
        || query.queries[0].query_class() != DNSClass::IN
    {
        return None;
    }

    let question = &query.queries[0];
    let hostname = question.name().to_ascii();
    let addresses = host_addresses(&hostname)?;

    let mut response = Message::response(query.metadata.id, OpCode::Query);
    response.metadata.recursion_desired = query.metadata.recursion_desired;
    response.queries.clone_from(&query.queries);
    response.edns.clone_from(&query.edns);
    let name = question.name().clone();
    match question.query_type() {
        RecordType::A => response.add_answers(addresses.iter().filter_map(|address| {
            let IpAddr::V4(address) = address else {
                return None;
            };
            Some(Record::from_rdata(
                name.clone(),
                HOST_TTL,
                RData::A(A::new(
                    address.octets()[0],
                    address.octets()[1],
                    address.octets()[2],
                    address.octets()[3],
                )),
            ))
        })),
        RecordType::AAAA => response.add_answers(addresses.iter().filter_map(|address| {
            let IpAddr::V6(address) = address else {
                return None;
            };
            Some(Record::from_rdata(
                name.clone(),
                HOST_TTL,
                RData::AAAA(AAAA(*address)),
            ))
        })),
        _ => return None,
    };
    response.to_vec().ok()
}

pub(super) fn resolve_host_override(hostname: &str, port: u16) -> Option<Vec<SocketAddr>> {
    let addresses = host_addresses(hostname)?;
    Some(
        addresses
            .iter()
            .filter_map(|address| match address {
                IpAddr::V4(address) => Some(SocketAddr::new((*address).into(), port)),
                IpAddr::V6(_) => None,
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use std::net::{IpAddr, Ipv4Addr, SocketAddr};

    use hickory_resolver::proto::op::{Message, MessageType, OpCode, Query};
    use hickory_resolver::proto::rr::{Name, RData, RecordType};

    use super::{host_addresses, host_dns_response, resolve_host_override};

    #[test]
    fn built_in_hosts_are_case_insensitive_and_ignore_a_trailing_dot() {
        assert_eq!(
            host_addresses("EXAMPLE.RUU."),
            Some(&[IpAddr::V4(Ipv4Addr::new(11, 4, 5, 14))][..])
        );
    }

    #[test]
    fn host_resolution_preserves_the_requested_port() {
        assert_eq!(
            resolve_host_override("example.ruu", 443),
            Some(vec![SocketAddr::from(([11, 4, 5, 14], 443))])
        );
    }

    #[test]
    fn host_dns_response_uses_the_shared_mapping_and_preserves_the_question() {
        let mut request = Message::new(51, MessageType::Query, OpCode::Query);
        request.add_query(Query::query(
            Name::from_ascii("EXAMPLE.RUU.").unwrap(),
            RecordType::A,
        ));

        let response =
            Message::from_vec(&host_dns_response(&request.to_vec().unwrap()).unwrap()).unwrap();

        assert_eq!(response.metadata.id, 51);
        assert_eq!(response.queries, request.queries);
        assert!(matches!(
            response.answers[0].data,
            RData::A(address) if address.0 == Ipv4Addr::new(11, 4, 5, 14)
        ));
    }

    #[test]
    fn host_dns_response_leaves_unsupported_record_types_to_the_upstream() {
        let mut request = Message::new(52, MessageType::Query, OpCode::Query);
        request.add_query(Query::query(
            Name::from_ascii("example.ruu").unwrap(),
            RecordType::TXT,
        ));

        assert!(host_dns_response(&request.to_vec().unwrap()).is_none());
    }
}
