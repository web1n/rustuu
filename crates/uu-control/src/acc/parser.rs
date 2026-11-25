use std::convert::TryFrom;

use crate::error::ControlError;

use super::diagnostics::{
    safe_blob_preview, safe_field_samples, safe_json_detail, safe_route_value, safe_server_value,
    summarize_fields, unknown_field_candidates,
};
use super::wire::{
    first_bytes, first_varint, parse_fields, parse_server, parse_tproxy_server, repeated_bytes,
    text,
};
use super::AccSnapshot;

impl AccSnapshot {
    pub fn parse(body: &[u8]) -> Result<Self, ControlError> {
        let fields = parse_fields(body)?;
        let device_info = first_bytes(&fields, 2);
        let device_fields = device_info
            .as_deref()
            .and_then(|value| parse_fields(value).ok());
        let server_entries = repeated_bytes(&fields, 5);
        let tproxy_entries = repeated_bytes(&fields, 30);
        let route_entries = repeated_bytes(&fields, 8);
        let sni_host_entries = repeated_bytes(&fields, 6);
        let resolve_domain_entries = repeated_bytes(&fields, 7);
        let servers = server_entries
            .iter()
            .filter_map(|entry| parse_server(entry).ok())
            .collect();
        let tproxy_servers = tproxy_entries
            .iter()
            .filter_map(|entry| parse_tproxy_server(entry).ok())
            .collect();
        log_parse_diagnostics(&fields, &server_entries, &route_entries);
        Ok(Self {
            mid: first_bytes(&fields, 1).map(|value| text(&value)),
            device_mac: device_fields
                .as_deref()
                .and_then(|value| first_bytes(value, 2))
                .map(|value| text(&value)),
            game_id: first_bytes(&fields, 9).map(|value| text(&value)),
            servers,
            tproxy_servers,
            routelist_count: route_entries.len(),
            sni_hosts: sni_host_entries
                .into_iter()
                .map(|value| text(&value))
                .collect(),
            resolve_domains: resolve_domain_entries
                .into_iter()
                .map(|value| text(&value))
                .collect(),
            dual_channel: first_varint(&fields, 44).map(|value| value != 0),
            game: first_bytes(&fields, 54).map(|value| text(&value)),
            zone: first_bytes(&fields, 55).map(|value| text(&value)),
            update_sni_port: first_varint(&fields, 23).and_then(|value| u16::try_from(value).ok()),
            reply_mid: first_bytes(&fields, 1),
            device_info,
            username: first_bytes(&fields, 3).map(|value| text(&value)),
            password: first_bytes(&fields, 4).map(|value| text(&value)),
        })
    }
}

fn log_parse_diagnostics(
    fields: &[super::Field],
    server_entries: &[Vec<u8>],
    route_entries: &[Vec<u8>],
) {
    if !tracing::enabled!(tracing::Level::DEBUG) {
        return;
    }

    let server_field_shapes = server_entries
        .iter()
        .take(8)
        .filter_map(|entry| parse_fields(entry).ok())
        .map(|entry| summarize_fields(&entry))
        .collect::<Vec<_>>();
    let safe_field_values = safe_field_samples(fields);
    let route_samples = route_entries
        .iter()
        .take(8)
        .filter_map(|entry| parse_fields(entry).ok())
        .map(|entry| safe_route_value(&entry))
        .collect::<Vec<_>>();
    let server_samples = server_entries
        .iter()
        .take(8)
        .filter_map(|entry| parse_fields(entry).ok())
        .map(|entry| safe_server_value(&entry))
        .collect::<Vec<_>>();
    let extended_field_shapes = summarize_fields(fields)
        .into_iter()
        .filter(|(number, _, _, _)| {
            matches!(
                *number,
                13 | 19 | 29 | 30 | 32 | 33 | 34 | 46 | 47 | 56 | 57
            )
        })
        .collect::<Vec<_>>();
    let extended_node_samples = [29, 30]
        .into_iter()
        .flat_map(|number| {
            repeated_bytes(fields, number)
                .into_iter()
                .take(4)
                .enumerate()
                .filter_map(move |(index, value)| {
                    parse_fields(&value).ok().map(|nested| {
                        format!("field{number}[{index}]={:?}", safe_server_value(&nested))
                    })
                })
        })
        .collect::<Vec<_>>();
    let extended_previews = fields
        .iter()
        .filter(|field| {
            matches!(
                field.number,
                13 | 19 | 29 | 30 | 32 | 33 | 34 | 46 | 47 | 56 | 57
            )
        })
        .filter_map(|field| safe_blob_preview(field.number, &field.value))
        .take(16)
        .collect::<Vec<_>>();
    let extended_json_details = fields
        .iter()
        .filter(|field| matches!(field.number, 29 | 56 | 57) && field.wire == 2)
        .filter_map(|field| safe_json_detail(field.number, &field.value))
        .collect::<Vec<_>>();
    let unknown_field_candidates = unknown_field_candidates(fields);
    tracing::debug!(
        top_level_field_shapes = ?summarize_fields(fields),
        server_field_shapes = ?server_field_shapes,
        safe_field_values = ?safe_field_values,
        route_samples = ?route_samples,
        server_samples = ?server_samples,
        extended_field_shapes = ?extended_field_shapes,
        extended_node_samples = ?extended_node_samples,
        extended_previews = ?extended_previews,
        extended_json_details = ?extended_json_details,
        unknown_field_candidates = ?unknown_field_candidates,
        "Parsed Acc protobuf field inventory"
    );
}
