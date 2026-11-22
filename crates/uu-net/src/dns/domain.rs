const LOCAL_SUFFIXES: &[&str] = &["local", "localhost", "localdomain", "home.arpa", "lan"];

pub fn is_local_domain(hostname: &str) -> bool {
    let hostname = hostname.trim_end_matches('.').to_ascii_lowercase();
    LOCAL_SUFFIXES.iter().any(|suffix| {
        hostname == *suffix
            || hostname
                .strip_suffix(suffix)
                .is_some_and(|prefix| prefix.ends_with('.'))
    })
}

#[cfg(test)]
mod tests {
    use super::is_local_domain;

    #[test]
    fn recognizes_local_host_suffixes_case_insensitively() {
        for hostname in [
            "router.lan",
            "printer.local.",
            "nas.home.arpa",
            "device.localdomain",
            "printer.localhost",
            "localhost",
        ] {
            assert!(is_local_domain(hostname), "{hostname}");
        }
        assert!(!is_local_domain("notlan"));
        assert!(!is_local_domain("example.lan.com"));
        assert!(!is_local_domain("example.com"));
    }
}
