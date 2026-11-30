use std::collections::{BTreeSet, HashSet};
use std::io;
use std::net::Ipv4Addr;
use std::num::NonZeroU32;

#[path = "routes/netlink.rs"]
mod netlink;
use self::netlink::RtnetlinkBackend;
#[cfg(test)]
use self::netlink::{route_message, rule_message};

const TUN_TABLE: u32 = 0x5255;
const MAIN_TABLE: u32 = 254;
const BYPASS_MARK: u32 = 0x5255;
const OIF_RULE_PRIORITY: u32 = 12_000;
const CATCH_RULE_PRIORITY: u32 = 12_001;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Egress {
    pub interface_index: u32,
    /// The RPDB `oif` rule matches the engine's socket when bound to this device.
    pub interface_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ManagedRoute {
    TunPrefix {
        destination: Ipv4Addr,
        prefix_length: u8,
        interface_index: u32,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) enum ManagedRule {
    CatchUnmarked,
    OutputInterfaceMain(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RuleInstall {
    Created,
    AlreadyPresent,
}

pub(super) trait RouteBackend: Send {
    fn interface_index(&mut self, interface_name: &str) -> io::Result<u32>;
    fn interface_name(&mut self, interface_index: u32) -> io::Result<String>;
    fn add_route(&mut self, route: &ManagedRoute) -> io::Result<()>;
    fn delete_route(&mut self, route: &ManagedRoute) -> io::Result<()>;
    fn add_rule(&mut self, rule: &ManagedRule) -> io::Result<RuleInstall>;
    fn delete_rule(&mut self, rule: &ManagedRule) -> io::Result<()>;
    fn resolve(&mut self, destination: Ipv4Addr, mark: u32) -> io::Result<Egress>;
}

#[derive(Default)]
struct RouteState {
    routes: Vec<ManagedRoute>,
    catch_rule: bool,
    oif_rules: Vec<ManagedRule>,
    oif_names: HashSet<String>,
}

pub(crate) struct LinuxRoutes {
    backend: Box<dyn RouteBackend>,
    state: Option<RouteState>,
}

impl LinuxRoutes {
    pub(crate) fn new() -> Self {
        Self::with_backend(RtnetlinkBackend::new())
    }

    fn with_backend<B: RouteBackend + 'static>(backend: B) -> Self {
        Self {
            backend: Box::new(backend),
            state: None,
        }
    }

    pub(crate) fn activate(
        &mut self,
        tun_name: &str,
        egress_interfaces: &[NonZeroU32],
    ) -> io::Result<()> {
        let mut state = self.state.take().unwrap_or_default();
        if state.catch_rule || !state.routes.is_empty() {
            self.state = Some(state);
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "Linux TUN routes are already prepared",
            ));
        }

        let interface_index = match self.backend.interface_index(tun_name) {
            Ok(index) => index,
            Err(error) => {
                self.state = Some(state);
                return Err(error);
            }
        };

        let egress_interfaces = egress_interfaces
            .iter()
            .map(|index| index.get())
            .collect::<BTreeSet<_>>();
        for interface_index in egress_interfaces {
            let interface_name = match self.backend.interface_name(interface_index) {
                Ok(name) => name,
                Err(error) => {
                    self.state = Some(state);
                    return Err(error);
                }
            };
            if let Err(error) = ensure_oif_rule(self.backend.as_mut(), &mut state, interface_name) {
                self.state = Some(state);
                return Err(error);
            }
        }

        for route in tun_routes(interface_index) {
            if let Err(error) = self.backend.add_route(&route) {
                self.state = Some(state);
                return Err(self.rollback_activation(error));
            }
            state.routes.push(route);
        }

        let catch_rule = ManagedRule::CatchUnmarked;
        match self.backend.add_rule(&catch_rule) {
            Ok(RuleInstall::Created) => state.catch_rule = true,
            // The rule uses RustUU's reserved mark, table, and priority. It
            // may remain after an unclean exit, so adopt it and clean it up
            // with this tunnel's routes.
            Ok(RuleInstall::AlreadyPresent) => state.catch_rule = true,
            Err(error) => {
                self.state = Some(state);
                return Err(self.rollback_activation(error));
            }
        }

        self.state = Some(state);
        Ok(())
    }

    pub(crate) fn resolve_egress(&mut self, destination: Ipv4Addr) -> io::Result<Egress> {
        // The inverted catch rule sends unmarked packets to the TUN table.
        // This mark makes RTM_GETROUTE follow the existing RPDB and main table.
        // Resolution also works while the tunnel is Prepared, before the catch
        // rule is installed.
        let state = self.state.get_or_insert_with(RouteState::default);
        let egress = self.backend.resolve(destination, BYPASS_MARK)?;
        ensure_oif_rule(self.backend.as_mut(), state, egress.interface_name.clone())?;
        Ok(egress)
    }

    pub(crate) fn release(&mut self) -> io::Result<()> {
        let Some(mut state) = self.state.take() else {
            return Ok(());
        };

        let mut first_error = None;
        if state.catch_rule {
            match self.backend.delete_rule(&ManagedRule::CatchUnmarked) {
                Ok(()) => state.catch_rule = false,
                Err(error) => {
                    first_error.get_or_insert(error);
                }
            };
        }

        // Keep the OIF rules and table routes if the catch rule remains live.
        if !state.catch_rule {
            let mut remaining_rules = Vec::new();
            for rule in state.oif_rules.drain(..).rev() {
                match self.backend.delete_rule(&rule) {
                    Ok(()) => {
                        if let ManagedRule::OutputInterfaceMain(name) = rule {
                            state.oif_names.remove(&name);
                        }
                    }
                    Err(error) => {
                        first_error.get_or_insert(error);
                        remaining_rules.push(rule);
                    }
                };
            }
            state.oif_rules = remaining_rules.into_iter().rev().collect();

            let mut remaining_routes = Vec::new();
            for route in state.routes.drain(..).rev() {
                match self.backend.delete_route(&route) {
                    Ok(()) => {}
                    Err(error) => {
                        first_error.get_or_insert(error);
                        remaining_routes.push(route);
                    }
                };
            }
            state.routes = remaining_routes.into_iter().rev().collect();
        }

        if state.routes.is_empty() && !state.catch_rule && state.oif_rules.is_empty() {
            self.state = None;
        } else {
            self.state = Some(state);
        }
        first_error.map_or(Ok(()), Err)
    }

    fn rollback_activation(&mut self, original: io::Error) -> io::Error {
        let Some(mut state) = self.state.take() else {
            return original;
        };
        let mut rollback_error = None;
        if state.catch_rule {
            match self.backend.delete_rule(&ManagedRule::CatchUnmarked) {
                Ok(()) => state.catch_rule = false,
                Err(error) => {
                    rollback_error.get_or_insert(error);
                }
            };
        }
        if !state.catch_rule {
            let mut remaining_routes = Vec::new();
            for route in state.routes.drain(..).rev() {
                if let Err(error) = self.backend.delete_route(&route) {
                    rollback_error.get_or_insert(error);
                    remaining_routes.push(route);
                }
            }
            state.routes = remaining_routes.into_iter().rev().collect();
        }

        let result = match rollback_error {
            Some(error) => {
                io::Error::other(format!("{original}; route rollback also failed: {error}"))
            }
            None => original,
        };
        if state.routes.is_empty() && !state.catch_rule && state.oif_rules.is_empty() {
            self.state = None;
        } else {
            self.state = Some(state);
        }
        result
    }
}

fn ensure_oif_rule(
    backend: &mut dyn RouteBackend,
    state: &mut RouteState,
    interface_name: String,
) -> io::Result<()> {
    if state.oif_names.contains(&interface_name) {
        return Ok(());
    }
    let rule = ManagedRule::OutputInterfaceMain(interface_name.clone());
    // Linux 5.7+ allows an unprivileged first SO_BINDTODEVICE operation. The
    // OIF rule keeps those bound sockets on the main table after TUN capture.
    if backend.add_rule(&rule)? == RuleInstall::Created {
        state.oif_rules.push(rule);
    }
    state.oif_names.insert(interface_name);
    Ok(())
}

fn tun_routes(interface_index: u32) -> [ManagedRoute; 2] {
    [
        ManagedRoute::TunPrefix {
            destination: Ipv4Addr::UNSPECIFIED,
            prefix_length: 1,
            interface_index,
        },
        ManagedRoute::TunPrefix {
            destination: Ipv4Addr::new(128, 0, 0, 0),
            prefix_length: 1,
            interface_index,
        },
    ]
}

#[cfg(test)]
#[path = "routes_tests.rs"]
mod tests;
