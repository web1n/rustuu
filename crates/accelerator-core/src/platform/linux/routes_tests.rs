use std::collections::VecDeque;
use std::io;
use std::net::Ipv4Addr;
use std::num::NonZeroU32;
use std::sync::{Arc, Mutex};

use super::{
    tun_routes, Egress, LinuxRoutes, ManagedRoute, ManagedRule, RouteBackend, RuleInstall,
    BYPASS_MARK, TUN_TABLE,
};
use rtnetlink::packet_route::route::{RouteAddress, RouteAttribute};
use rtnetlink::packet_route::rule::{RuleAction, RuleAttribute, RuleFlags};
use rtnetlink::packet_route::AddressFamily;

#[derive(Default)]
struct FakeBackend {
    events: Arc<Mutex<Vec<String>>>,
    egress: VecDeque<Egress>,
    fail_route_add: Option<usize>,
    route_add_count: usize,
    fail_catch_add: bool,
    existing_oif_rule: bool,
}

impl FakeBackend {
    fn into_routes(self) -> (LinuxRoutes, Arc<Mutex<Vec<String>>>) {
        let events = Arc::clone(&self.events);
        (LinuxRoutes::with_backend(self), events)
    }

    fn record(&self, event: String) {
        self.events.lock().unwrap().push(event);
    }
}

impl RouteBackend for FakeBackend {
    fn interface_index(&mut self, name: &str) -> io::Result<u32> {
        self.record(format!("ifindex {name}"));
        Ok(77)
    }

    fn interface_name(&mut self, index: u32) -> io::Result<String> {
        self.record(format!("ifname {index}"));
        match index {
            2 => Ok("eth0".into()),
            3 => Ok("wlan0".into()),
            _ => Err(io::Error::new(io::ErrorKind::NotFound, "no fake interface")),
        }
    }

    fn add_route(&mut self, route: &ManagedRoute) -> io::Result<()> {
        self.route_add_count += 1;
        self.record(format!("add route {route:?}"));
        if self.fail_route_add == Some(self.route_add_count) {
            return Err(io::Error::other("route add failed"));
        }
        Ok(())
    }

    fn delete_route(&mut self, route: &ManagedRoute) -> io::Result<()> {
        self.record(format!("delete route {route:?}"));
        Ok(())
    }

    fn add_rule(&mut self, rule: &ManagedRule) -> io::Result<RuleInstall> {
        self.record(format!("add rule {rule:?}"));
        if matches!(rule, ManagedRule::CatchUnmarked) && self.fail_catch_add {
            return Err(io::Error::other("catch rule add failed"));
        }
        if matches!(rule, ManagedRule::OutputInterfaceMain(_)) && self.existing_oif_rule {
            return Ok(RuleInstall::AlreadyPresent);
        }
        Ok(RuleInstall::Created)
    }

    fn delete_rule(&mut self, rule: &ManagedRule) -> io::Result<()> {
        self.record(format!("delete rule {rule:?}"));
        Ok(())
    }

    fn resolve(&mut self, destination: Ipv4Addr, mark: u32) -> io::Result<Egress> {
        self.record(format!("resolve {destination} mark={mark:#x}"));
        self.egress
            .pop_front()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no fake route"))
    }
}

fn fake_egress(index: u32, name: &str) -> Egress {
    Egress {
        interface_index: index,
        interface_name: name.into(),
    }
}

#[test]
fn activation_installs_both_tun_routes_before_the_unmarked_catch_rule() {
    let (mut routes, events) = FakeBackend::default().into_routes();

    routes.activate("tun7", &[]).unwrap();

    let events = events.lock().unwrap();
    assert_eq!(events[0], "ifindex tun7");
    assert!(events[1].starts_with("add route"));
    assert!(events[2].starts_with("add route"));
    assert_eq!(events[3], "add rule CatchUnmarked");
    assert_eq!(
        tun_routes(77),
        [
            ManagedRoute::TunPrefix {
                destination: Ipv4Addr::UNSPECIFIED,
                prefix_length: 1,
                interface_index: 77,
            },
            ManagedRoute::TunPrefix {
                destination: Ipv4Addr::new(128, 0, 0, 0),
                prefix_length: 1,
                interface_index: 77,
            },
        ]
    );
}

#[test]
fn activation_registers_bound_interfaces_before_the_catch_rule() {
    let (mut routes, events) = FakeBackend::default().into_routes();

    routes
        .activate(
            "tun7",
            &[
                NonZeroU32::new(2).unwrap(),
                NonZeroU32::new(2).unwrap(),
                NonZeroU32::new(3).unwrap(),
            ],
        )
        .unwrap();

    let events = events.lock().unwrap();
    let first_oif = events
        .iter()
        .position(|event| event == "add rule OutputInterfaceMain(\"eth0\")")
        .unwrap();
    let second_oif = events
        .iter()
        .position(|event| event == "add rule OutputInterfaceMain(\"wlan0\")")
        .unwrap();
    let catch = events
        .iter()
        .position(|event| event == "add rule CatchUnmarked")
        .unwrap();
    assert!(first_oif < catch);
    assert!(second_oif < catch);
    assert_eq!(
        events
            .iter()
            .filter(|event| event.starts_with("add rule OutputInterfaceMain"))
            .count(),
        2
    );
}

#[test]
fn route_add_failure_rolls_back_previously_added_routes_in_reverse_order() {
    let backend = FakeBackend {
        fail_route_add: Some(2),
        ..FakeBackend::default()
    };
    let (mut routes, events) = backend.into_routes();

    assert!(routes.activate("tun7", &[]).is_err());

    let events = events.lock().unwrap();
    assert!(events[1].starts_with("add route"));
    assert!(events[2].starts_with("add route"));
    assert!(events[3].starts_with("delete route"));
    assert!(routes.state.is_none());
}

#[test]
fn activation_failure_keeps_prepared_egress_rules_without_reporting_rollback_failure() {
    let backend = FakeBackend {
        egress: VecDeque::from([fake_egress(2, "eth0")]),
        fail_route_add: Some(1),
        ..FakeBackend::default()
    };
    let mut routes = LinuxRoutes::with_backend(backend);
    routes.resolve_egress(Ipv4Addr::new(1, 1, 1, 1)).unwrap();

    let error = routes.activate("tun7", &[]).unwrap_err();

    assert_eq!(error.to_string(), "route add failed");
    let state = routes.state.as_ref().unwrap();
    assert!(state.routes.is_empty());
    assert!(!state.catch_rule);
    assert!(state.oif_names.contains("eth0"));
    assert_eq!(state.oif_rules.len(), 1);
}

#[test]
fn catch_rule_failure_rolls_back_routes_in_reverse_order() {
    let backend = FakeBackend {
        fail_catch_add: true,
        ..FakeBackend::default()
    };
    let (mut routes, events) = backend.into_routes();

    assert!(routes.activate("tun7", &[]).is_err());

    let events = events.lock().unwrap();
    assert_eq!(events[3], "add rule CatchUnmarked");
    assert!(events[4].starts_with("delete route"));
    assert!(events[5].starts_with("delete route"));
    assert!(routes.state.is_none());
}

#[test]
fn resolve_uses_the_bypass_mark_and_adds_one_main_rule_per_egress_interface() {
    let backend = FakeBackend {
        egress: VecDeque::from([
            fake_egress(2, "eth0"),
            fake_egress(2, "eth0"),
            fake_egress(3, "wlan0"),
        ]),
        ..FakeBackend::default()
    };
    let (mut routes, events) = backend.into_routes();
    routes.activate("tun7", &[]).unwrap();

    assert_eq!(
        routes.resolve_egress(Ipv4Addr::new(1, 1, 1, 1)).unwrap(),
        fake_egress(2, "eth0")
    );
    routes.resolve_egress(Ipv4Addr::new(8, 8, 8, 8)).unwrap();
    routes.resolve_egress(Ipv4Addr::new(9, 9, 9, 9)).unwrap();

    let events = events.lock().unwrap();
    assert!(events.contains(&format!("resolve 1.1.1.1 mark={BYPASS_MARK:#x}")));
    assert_eq!(
        events
            .iter()
            .filter(|event| event.starts_with("add rule OutputInterfaceMain"))
            .count(),
        2
    );
    assert!(routes.state.as_ref().unwrap().oif_names.contains("eth0"));
    assert!(routes.state.as_ref().unwrap().oif_names.contains("wlan0"));
}

#[test]
fn release_removes_session_rules_before_routes_in_reverse_order() {
    let backend = FakeBackend {
        egress: VecDeque::from([fake_egress(2, "eth0"), fake_egress(3, "wlan0")]),
        ..FakeBackend::default()
    };
    let (mut routes, events) = backend.into_routes();
    routes.activate("tun7", &[]).unwrap();
    routes.resolve_egress(Ipv4Addr::new(1, 1, 1, 1)).unwrap();
    routes.resolve_egress(Ipv4Addr::new(8, 8, 8, 8)).unwrap();

    routes.release().unwrap();

    let events = events.lock().unwrap();
    let release_start = events
        .iter()
        .position(|event| event == "delete rule CatchUnmarked")
        .unwrap();
    assert_eq!(
        events[release_start + 1],
        "delete rule OutputInterfaceMain(\"wlan0\")"
    );
    assert_eq!(
        events[release_start + 2],
        "delete rule OutputInterfaceMain(\"eth0\")"
    );
    assert!(events[release_start + 3].starts_with("delete route"));
    assert!(events[release_start + 4].starts_with("delete route"));
    assert!(routes.state.is_none());
}

#[test]
fn preexisting_oif_rule_is_used_but_not_owned_or_removed() {
    let backend = FakeBackend {
        egress: VecDeque::from([fake_egress(2, "eth0"), fake_egress(2, "eth0")]),
        existing_oif_rule: true,
        ..FakeBackend::default()
    };
    let (mut routes, events) = backend.into_routes();
    routes.activate("tun7", &[]).unwrap();
    routes.resolve_egress(Ipv4Addr::new(1, 1, 1, 1)).unwrap();
    routes.resolve_egress(Ipv4Addr::new(8, 8, 8, 8)).unwrap();

    routes.release().unwrap();

    let events = events.lock().unwrap();
    assert_eq!(
        events
            .iter()
            .filter(|event| event.starts_with("add rule OutputInterfaceMain"))
            .count(),
        1
    );
    assert!(!events
        .iter()
        .any(|event| { event == "delete rule OutputInterfaceMain(\"eth0\")" }));
}

#[test]
fn resolve_while_prepared_keeps_the_oif_rule_for_activation_and_release() {
    let backend = FakeBackend {
        egress: VecDeque::from([fake_egress(2, "eth0")]),
        ..FakeBackend::default()
    };
    let mut routes = LinuxRoutes::with_backend(backend);

    routes.resolve_egress(Ipv4Addr::new(1, 1, 1, 1)).unwrap();
    routes.activate("tun7", &[]).unwrap();
    assert!(routes.state.as_ref().unwrap().oif_names.contains("eth0"));

    routes.release().unwrap();
    assert!(routes.state.is_none());
}

#[test]
fn rtnetlink_messages_keep_tun_routes_private_and_order_oif_before_catch() {
    let routes = tun_routes(19);
    let route = super::route_message(&routes[0]);
    assert_eq!(route.header.table, 254);
    assert!(route.attributes.contains(&RouteAttribute::Table(TUN_TABLE)));
    assert!(route.attributes.contains(&RouteAttribute::Oif(19)));
    assert!(route
        .attributes
        .contains(&RouteAttribute::Destination(RouteAddress::Inet(
            Ipv4Addr::UNSPECIFIED
        ))));

    let catch = super::rule_message(&ManagedRule::CatchUnmarked);
    assert_eq!(catch.header.family, AddressFamily::Inet);
    assert_eq!(catch.header.table, 254);
    assert_eq!(catch.header.action, RuleAction::ToTable);
    assert!(catch.header.flags.contains(RuleFlags::Invert));
    assert!(catch
        .attributes
        .contains(&RuleAttribute::FwMark(BYPASS_MARK)));
    assert!(catch.attributes.contains(&RuleAttribute::Table(TUN_TABLE)));

    let oif = super::rule_message(&ManagedRule::OutputInterfaceMain("eth0".into()));
    assert_eq!(oif.header.table, 254);
    assert!(oif
        .attributes
        .contains(&RuleAttribute::Oifname("eth0".into())));

    let rule_priority = |attributes: &[RuleAttribute]| {
        attributes
            .iter()
            .find_map(|attribute| match attribute {
                RuleAttribute::Priority(priority) => Some(*priority),
                _ => None,
            })
            .expect("netlink rule should have a priority")
    };
    assert!(rule_priority(&oif.attributes) < rule_priority(&catch.attributes));
}
