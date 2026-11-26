use std::io;
use std::net::Ipv4Addr;
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::thread;

use futures::StreamExt;
use rtnetlink::packet_route::route::{RouteAttribute, RouteMessage};
use rtnetlink::packet_route::rule::{
    RuleAction, RuleAttribute, RuleFlags, RuleHeader, RuleMessage,
};
use rtnetlink::packet_route::AddressFamily;
use rtnetlink::{new_connection, Error as NetlinkError, Handle, RouteMessageBuilder};
use tokio::runtime::Builder;

use super::{
    Egress, ManagedRoute, ManagedRule, RouteBackend, RuleInstall, BYPASS_MARK, CATCH_RULE_PRIORITY,
    MAIN_TABLE, OIF_RULE_PRIORITY, TUN_TABLE,
};

enum NetlinkOperation {
    InterfaceIndex(String),
    InterfaceName(u32),
    AddRoute(ManagedRoute),
    DeleteRoute(ManagedRoute),
    AddRule(ManagedRule),
    DeleteRule(ManagedRule),
    Resolve(Ipv4Addr, u32),
}

enum NetlinkResponse {
    Unit,
    Rule(RuleInstall),
    Index(u32),
    Name(String),
    Egress(Egress),
}

struct NetlinkRequest {
    operation: NetlinkOperation,
    response: SyncSender<io::Result<NetlinkResponse>>,
}

pub(super) struct RtnetlinkBackend {
    sender: Option<SyncSender<NetlinkRequest>>,
    startup_error: Option<String>,
}

impl RtnetlinkBackend {
    pub(super) fn new() -> Self {
        let (sender, receiver) = mpsc::sync_channel(1);
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let worker = thread::Builder::new()
            .name("rustuu-engine-rtnetlink".into())
            .spawn(move || run_netlink_worker(receiver, ready_tx));
        match worker {
            Ok(_) => match ready_rx.recv() {
                Ok(Ok(())) => Self {
                    sender: Some(sender),
                    startup_error: None,
                },
                Ok(Err(error)) => Self {
                    sender: None,
                    startup_error: Some(error),
                },
                Err(error) => Self {
                    sender: None,
                    startup_error: Some(error.to_string()),
                },
            },
            Err(error) => Self {
                sender: None,
                startup_error: Some(error.to_string()),
            },
        }
    }

    fn request(&self, operation: NetlinkOperation) -> io::Result<NetlinkResponse> {
        let sender = self.sender.as_ref().ok_or_else(|| {
            io::Error::other(
                self.startup_error
                    .as_deref()
                    .unwrap_or("rtnetlink worker is unavailable"),
            )
        })?;
        let (response, receiver) = mpsc::sync_channel(1);
        sender
            .send(NetlinkRequest {
                operation,
                response,
            })
            .map_err(|error| io::Error::new(io::ErrorKind::BrokenPipe, error.to_string()))?;
        receiver
            .recv()
            .map_err(|error| io::Error::new(io::ErrorKind::BrokenPipe, error.to_string()))?
    }
}

impl RouteBackend for RtnetlinkBackend {
    fn interface_index(&mut self, interface_name: &str) -> io::Result<u32> {
        match self.request(NetlinkOperation::InterfaceIndex(interface_name.to_owned()))? {
            NetlinkResponse::Index(index) => Ok(index),
            _ => Err(io::Error::other("unexpected rtnetlink response")),
        }
    }

    fn interface_name(&mut self, interface_index: u32) -> io::Result<String> {
        match self.request(NetlinkOperation::InterfaceName(interface_index))? {
            NetlinkResponse::Name(name) => Ok(name),
            _ => Err(io::Error::other("unexpected rtnetlink response")),
        }
    }

    fn add_route(&mut self, route: &ManagedRoute) -> io::Result<()> {
        match self.request(NetlinkOperation::AddRoute(route.clone()))? {
            NetlinkResponse::Unit => Ok(()),
            _ => Err(io::Error::other("unexpected rtnetlink response")),
        }
    }

    fn delete_route(&mut self, route: &ManagedRoute) -> io::Result<()> {
        match self.request(NetlinkOperation::DeleteRoute(route.clone())) {
            Ok(NetlinkResponse::Unit) => Ok(()),
            Err(error) if is_missing_kernel_entry(&error) => Ok(()),
            Ok(_) => Err(io::Error::other("unexpected rtnetlink response")),
            Err(error) => Err(error),
        }
    }

    fn add_rule(&mut self, rule: &ManagedRule) -> io::Result<RuleInstall> {
        match self.request(NetlinkOperation::AddRule(rule.clone()))? {
            NetlinkResponse::Rule(result) => Ok(result),
            _ => Err(io::Error::other("unexpected rtnetlink response")),
        }
    }

    fn delete_rule(&mut self, rule: &ManagedRule) -> io::Result<()> {
        match self.request(NetlinkOperation::DeleteRule(rule.clone())) {
            Ok(NetlinkResponse::Unit) => Ok(()),
            Err(error) if is_missing_kernel_entry(&error) => Ok(()),
            Ok(_) => Err(io::Error::other("unexpected rtnetlink response")),
            Err(error) => Err(error),
        }
    }

    fn resolve(&mut self, destination: Ipv4Addr, mark: u32) -> io::Result<Egress> {
        match self.request(NetlinkOperation::Resolve(destination, mark))? {
            NetlinkResponse::Egress(egress) => Ok(egress),
            _ => Err(io::Error::other("unexpected rtnetlink response")),
        }
    }
}

fn run_netlink_worker(receiver: Receiver<NetlinkRequest>, ready: SyncSender<Result<(), String>>) {
    let runtime = match Builder::new_current_thread().enable_all().build() {
        Ok(runtime) => runtime,
        Err(error) => {
            let _ = ready.send(Err(error.to_string()));
            return;
        }
    };
    let (connection, handle, _) = match runtime.block_on(async { new_connection() }) {
        Ok(connection) => connection,
        Err(error) => {
            let _ = ready.send(Err(error.to_string()));
            return;
        }
    };
    runtime.spawn(connection);
    if ready.send(Ok(())).is_err() {
        return;
    }

    while let Ok(request) = receiver.recv() {
        let result = runtime.block_on(execute(&handle, request.operation));
        let _ = request.response.send(result);
    }
}

async fn execute(handle: &Handle, operation: NetlinkOperation) -> io::Result<NetlinkResponse> {
    match operation {
        NetlinkOperation::InterfaceIndex(name) => {
            let path = std::path::Path::new("/sys/class/net")
                .join(name)
                .join("ifindex");
            let index = std::fs::read_to_string(path)?
                .trim()
                .parse()
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
            Ok(NetlinkResponse::Index(index))
        }
        NetlinkOperation::InterfaceName(index) => Ok(NetlinkResponse::Name(interface_name(index)?)),
        NetlinkOperation::AddRoute(route) => {
            handle
                .route()
                .add(route_message(&route))
                .execute()
                .await
                .map_err(netlink_error)?;
            Ok(NetlinkResponse::Unit)
        }
        NetlinkOperation::DeleteRoute(route) => {
            handle
                .route()
                .del(route_message(&route))
                .execute()
                .await
                .map_err(netlink_error)?;
            Ok(NetlinkResponse::Unit)
        }
        NetlinkOperation::AddRule(rule) => {
            let mut request = match &rule {
                ManagedRule::CatchUnmarked => handle
                    .rule()
                    .add()
                    .v4()
                    .action(RuleAction::ToTable)
                    .priority(CATCH_RULE_PRIORITY)
                    .fw_mark(BYPASS_MARK)
                    .table_id(TUN_TABLE),
                ManagedRule::OutputInterfaceMain(name) => handle
                    .rule()
                    .add()
                    .v4()
                    .action(RuleAction::ToTable)
                    .priority(OIF_RULE_PRIORITY)
                    .output_interface(name.clone())
                    .table_id(MAIN_TABLE),
            };
            if matches!(rule, ManagedRule::CatchUnmarked) {
                request.message_mut().header.flags.insert(RuleFlags::Invert);
            }
            match request.execute().await {
                Ok(()) => Ok(NetlinkResponse::Rule(RuleInstall::Created)),
                Err(NetlinkError::NetlinkError(error))
                    if error.to_io().kind() == io::ErrorKind::AlreadyExists =>
                {
                    Ok(NetlinkResponse::Rule(RuleInstall::AlreadyPresent))
                }
                Err(error) => Err(netlink_error(error)),
            }
        }
        NetlinkOperation::DeleteRule(rule) => {
            handle
                .rule()
                .del(rule_message(&rule))
                .execute()
                .await
                .map_err(netlink_error)?;
            Ok(NetlinkResponse::Unit)
        }
        NetlinkOperation::Resolve(destination, mark) => {
            let query = RouteMessageBuilder::<Ipv4Addr>::new()
                .destination_prefix(destination, 32)
                .mark(mark)
                .build();
            let mut results = handle.route().get(query).execute();
            let route = results
                .next()
                .await
                .transpose()
                .map_err(netlink_error)?
                .ok_or_else(|| {
                    io::Error::new(io::ErrorKind::NotFound, "no route to destination")
                })?;
            let interface_index = route
                .attributes
                .iter()
                .find_map(|attribute| match attribute {
                    RouteAttribute::Oif(index) => Some(*index),
                    _ => None,
                })
                .ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::NotFound,
                        "route lookup did not return an output interface",
                    )
                })?;
            let interface_name = interface_name(interface_index)?;
            Ok(NetlinkResponse::Egress(Egress {
                interface_index,
                interface_name,
            }))
        }
    }
}

pub(super) fn route_message(route: &ManagedRoute) -> RouteMessage {
    match route {
        ManagedRoute::TunPrefix {
            destination,
            prefix_length,
            interface_index,
        } => RouteMessageBuilder::<Ipv4Addr>::new()
            .destination_prefix(*destination, *prefix_length)
            .output_interface(*interface_index)
            .table_id(TUN_TABLE)
            .build(),
    }
}

pub(super) fn rule_message(rule: &ManagedRule) -> RuleMessage {
    let mut header = RuleHeader {
        family: AddressFamily::Inet,
        table: MAIN_TABLE as u8,
        action: RuleAction::ToTable,
        ..RuleHeader::default()
    };
    let mut attributes = Vec::new();
    match rule {
        ManagedRule::CatchUnmarked => {
            header.flags.insert(RuleFlags::Invert);
            attributes.push(RuleAttribute::Priority(CATCH_RULE_PRIORITY));
            attributes.push(RuleAttribute::FwMark(BYPASS_MARK));
            attributes.push(RuleAttribute::Table(TUN_TABLE));
        }
        ManagedRule::OutputInterfaceMain(name) => {
            attributes.push(RuleAttribute::Priority(OIF_RULE_PRIORITY));
            attributes.push(RuleAttribute::Oifname(name.clone()));
        }
    }
    let mut message = RuleMessage::default();
    message.header = header;
    message.attributes = attributes;
    message
}

fn interface_name(interface_index: u32) -> io::Result<String> {
    for entry in std::fs::read_dir("/sys/class/net")? {
        let entry = entry?;
        let index = std::fs::read_to_string(entry.path().join("ifindex"))?;
        if index.trim().parse::<u32>().ok() == Some(interface_index) {
            return entry.file_name().into_string().map_err(|_| {
                io::Error::new(io::ErrorKind::InvalidData, "interface name is not UTF-8")
            });
        }
    }
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        format!("network interface index {interface_index} was not found"),
    ))
}

fn netlink_error(error: NetlinkError) -> io::Error {
    match error {
        NetlinkError::NetlinkError(message) => message.into(),
        error => io::Error::other(error),
    }
}

fn is_missing_kernel_entry(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::NotFound || error.raw_os_error() == Some(libc::ESRCH)
}
