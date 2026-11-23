use sni_sniff::{tls, Sniff};

pub(super) enum ProbeResult {
    Matched { sni: Option<String> },
    NeedMore,
    NoMatch,
}

pub(super) fn probe(payload: &[u8]) -> ProbeResult {
    // Keep this on sni-sniff's TLS-only entry point. Its generic stream
    // detector also recognizes HTTP/1, which is unrelated to SNI routing.
    match tls::stream(payload) {
        Sniff::Done(named) => ProbeResult::Matched { sni: named.name },
        Sniff::NeedMore => ProbeResult::NeedMore,
        Sniff::NotIt => ProbeResult::NoMatch,
    }
}
