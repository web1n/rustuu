use std::io;
use std::net::Ipv4Addr;
use std::num::NonZeroU32;

use futures::StreamExt;
use rtnetlink::packet_route::route::RouteAttribute;
use rtnetlink::{new_connection, RouteMessageBuilder};

pub async fn current_egress_v4(destination: Ipv4Addr) -> io::Result<Option<NonZeroU32>> {
    let (connection, handle, _) = new_connection().map_err(io::Error::other)?;
    tokio::spawn(connection);

    let query = RouteMessageBuilder::<Ipv4Addr>::new()
        .destination_prefix(destination, 32)
        .build();
    let mut routes = handle.route().get(query).execute();
    let Some(route) = routes.next().await.transpose().map_err(io::Error::other)? else {
        return Ok(None);
    };
    let interface_index = route
        .attributes
        .iter()
        .find_map(|attribute| match attribute {
            RouteAttribute::Oif(index) => NonZeroU32::new(*index),
            _ => None,
        });
    Ok(interface_index)
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use super::current_egress_v4;

    #[tokio::test]
    async fn route_lookup_uses_unprivileged_rtnetlink_for_loopback() {
        let interface = current_egress_v4(Ipv4Addr::LOCALHOST)
            .await
            .unwrap()
            .expect("loopback route has an output interface");
        let loopback = unsafe { libc::if_nametoindex(c"lo".as_ptr()) };
        assert_eq!(interface.get(), loopback);
    }
}
