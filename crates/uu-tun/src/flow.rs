use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TunFlowProtocol {
    Tcp,
    Udp,
}

/// Full transport 5-tuple. Distinct local sockets to the same remote remain
/// separate flows, which is especially important for UDP reply mapping.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TunFlowKey {
    pub protocol: TunFlowProtocol,
    pub source: SocketAddr,
    pub destination: SocketAddr,
}

/// Destination metadata recovered from DNS and, for TCP, the ClientHello.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TunFlowTarget {
    pub original_ip: IpAddr,
    pub port: u16,
    pub hostname: Option<String>,
    pub sni: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlowTableConfigError {
    ZeroCapacity,
    ZeroIdleTimeout,
}

#[derive(Debug)]
struct Entry<V> {
    value: V,
    last_seen: Instant,
}

/// Bounded per-session flow state with explicit idle expiration.
#[derive(Debug)]
pub struct TunFlowTable<V> {
    entries: HashMap<TunFlowKey, Entry<V>>,
    capacity: usize,
    idle_timeout: Duration,
}

impl<V> TunFlowTable<V> {
    pub fn new(capacity: usize, idle_timeout: Duration) -> Result<Self, FlowTableConfigError> {
        if capacity == 0 {
            return Err(FlowTableConfigError::ZeroCapacity);
        }
        if idle_timeout.is_zero() {
            return Err(FlowTableConfigError::ZeroIdleTimeout);
        }

        Ok(Self {
            entries: HashMap::with_capacity(capacity),
            capacity,
            idle_timeout,
        })
    }

    pub fn insert(&mut self, key: TunFlowKey, value: V, now: Instant) -> Result<(), V> {
        if self.entries.contains_key(&key) || self.entries.len() >= self.capacity {
            return Err(value);
        }
        self.entries.insert(
            key,
            Entry {
                value,
                last_seen: now,
            },
        );
        Ok(())
    }

    pub fn get_mut(&mut self, key: &TunFlowKey, now: Instant) -> Option<&mut V> {
        self.entries.get_mut(key).map(|entry| {
            entry.last_seen = now;
            &mut entry.value
        })
    }

    pub fn remove(&mut self, key: &TunFlowKey) -> Option<V> {
        self.entries.remove(key).map(|entry| entry.value)
    }

    pub fn expire_idle(&mut self, now: Instant) -> usize {
        let previous_len = self.entries.len();
        let idle_timeout = self.idle_timeout;
        self.entries
            .retain(|_, entry| now.saturating_duration_since(entry.last_seen) < idle_timeout);
        previous_len - self.entries.len()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use std::net::{IpAddr, Ipv4Addr, SocketAddr};
    use std::time::{Duration, Instant};

    use super::{FlowTableConfigError, TunFlowKey, TunFlowProtocol, TunFlowTable};

    fn key(source_port: u16) -> TunFlowKey {
        TunFlowKey {
            protocol: TunFlowProtocol::Udp,
            source: SocketAddr::from(([10, 0, 0, 2], source_port)),
            destination: SocketAddr::from(([203, 0, 113, 8], 443)),
        }
    }

    #[test]
    fn flow_keys_keep_concurrent_local_sockets_separate() {
        let now = Instant::now();
        let mut table = TunFlowTable::new(2, Duration::from_secs(30)).unwrap();

        table.insert(key(40000), "first", now).unwrap();
        table.insert(key(40001), "second", now).unwrap();

        assert_eq!(table.get_mut(&key(40000), now).copied(), Some("first"));
        assert_eq!(table.get_mut(&key(40001), now).copied(), Some("second"));
    }

    #[test]
    fn flow_table_enforces_capacity_and_idle_expiration() {
        let start = Instant::now();
        let mut table = TunFlowTable::new(1, Duration::from_secs(30)).unwrap();
        table.insert(key(40000), 1, start).unwrap();
        assert_eq!(table.insert(key(40001), 2, start), Err(2));

        assert_eq!(table.expire_idle(start + Duration::from_secs(29)), 0);
        assert_eq!(
            table
                .get_mut(&key(40000), start + Duration::from_secs(29))
                .copied(),
            Some(1)
        );
        assert_eq!(table.expire_idle(start + Duration::from_secs(58)), 0);
        assert_eq!(table.expire_idle(start + Duration::from_secs(59)), 1);
        assert!(table.is_empty());
    }

    #[test]
    fn invalid_flow_table_limits_are_rejected() {
        assert_eq!(
            TunFlowTable::<()>::new(0, Duration::from_secs(1)).unwrap_err(),
            FlowTableConfigError::ZeroCapacity
        );
        assert_eq!(
            TunFlowTable::<()>::new(1, Duration::ZERO).unwrap_err(),
            FlowTableConfigError::ZeroIdleTimeout
        );
    }

    #[test]
    fn flow_target_keeps_original_ip_even_with_name_metadata() {
        let target = super::TunFlowTarget {
            original_ip: IpAddr::V4(Ipv4Addr::new(203, 0, 113, 8)),
            port: 443,
            hostname: Some("game.example".to_string()),
            sni: Some("game.example".to_string()),
        };
        assert_eq!(
            target.original_ip,
            IpAddr::V4(Ipv4Addr::new(203, 0, 113, 8))
        );
        assert_eq!(target.hostname.as_deref(), Some("game.example"));
    }
}
