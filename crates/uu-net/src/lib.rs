mod dns;
mod interface;
mod platform;
pub use interface::{
    clear_egress_resolver_if, egress_interface_v4, install_egress_resolver_and_snapshot,
    set_egress_resolver, EgressResolver,
};
