use std::net::Ipv4Addr;

use super::super::wire::{decode_varint, parse_fields, text};
use super::super::Field;

/// Summarize protobuf field numbers and wire types without logging field values.
///
/// Acc bodies contain credentials and per-node login material, so diagnostics must
/// never dump the raw protobuf. Counts and value lengths are enough to spot fields
/// that the current parser does not model, including a possible future TPROXY node.
pub(crate) fn summarize_fields(fields: &[Field]) -> Vec<(u32, u8, usize, usize)> {
    let mut summary = Vec::new();
    for field in fields {
        if let Some((_, _, count, total_len)) = summary
            .iter_mut()
            .find(|(number, wire, _, _)| *number == field.number && *wire == field.wire)
        {
            *count += 1;
            *total_len += field.value.len();
        } else {
            summary.push((field.number, field.wire, 1, field.value.len()));
        }
    }
    summary.sort_unstable_by_key(|(number, wire, _, _)| (*number, *wire));
    summary
}

pub(crate) fn safe_field_samples(fields: &[Field]) -> Vec<String> {
    let mut samples = Vec::new();
    for field in fields {
        let marker = if matches!(field.number, 6 | 7) {
            format!("field{}[", field.number)
        } else {
            format!("field{}=", field.number)
        };
        let limit = match field.number {
            6 | 7 => 12,
            16 => 16,
            39 => 32,
            _ => 1,
        };
        let index = samples
            .iter()
            .filter(|value: &&String| value.starts_with(&marker))
            .count();
        if index >= limit {
            continue;
        }
        let value =
            match field.number {
                6 | 7 if field.wire == 2 => Some(format!(
                    "field{}[{}]={:?}",
                    field.number,
                    index,
                    text(&field.value)
                )),
                9 | 14 | 20 | 54 | 55 if field.wire == 2 => {
                    Some(format!("field{}={:?}", field.number, text(&field.value)))
                }
                11 | 12 | 16 | 17 | 18 | 21 | 23 | 24 | 26 | 27 | 28 | 37 | 38 | 39 | 43 | 44
                | 50 if field.wire == 0 => decode_varint(&field.value)
                    .ok()
                    .map(|value| format!("field{}={value}", field.number)),
                1..=4 if field.wire == 2 => Some(format!(
                    "field{}=redacted(len={})",
                    field.number,
                    field.value.len()
                )),
                _ => None,
            };
        if let Some(value) = value {
            samples.push(value);
        }
    }
    samples
}

pub(crate) fn safe_route_value(fields: &[Field]) -> Vec<String> {
    fields
        .iter()
        .filter_map(|field| match field.number {
            1 | 2 if field.wire == 0 => decode_varint(&field.value)
                .ok()
                .map(|value| format!("field{}={value}", field.number)),
            3 | 4 if field.wire == 2 => {
                Some(format!("field{}={:?}", field.number, text(&field.value)))
            }
            _ => None,
        })
        .collect()
}

pub(crate) fn safe_server_value(fields: &[Field]) -> Vec<String> {
    fields
        .iter()
        .filter_map(|field| match field.number {
            2 | 4 if field.wire == 0 => decode_varint(&field.value).ok().map(|value| {
                let ip = Ipv4Addr::from(value as u32);
                format!("field{}={ip}", field.number)
            }),
            3 | 5 | 6 | 8 | 9 | 10 | 11 | 14 | 15 | 17 | 20 | 23 if field.wire == 0 => {
                decode_varint(&field.value)
                    .ok()
                    .map(|value| format!("field{}={value}", field.number))
            }
            7 | 16 if field.wire == 2 => {
                Some(format!("field{}={:?}", field.number, text(&field.value)))
            }
            1 => Some(format!(
                "field{}=redacted(len={})",
                field.number,
                field.value.len()
            )),
            18 | 19 => parse_fields(&field.value)
                .ok()
                .map(|nested| {
                    format!(
                        "field{}=nested({:?})",
                        field.number,
                        summarize_fields(&nested)
                    )
                })
                .or_else(|| {
                    Some(format!(
                        "field{}=redacted(len={})",
                        field.number,
                        field.value.len()
                    ))
                }),
            _ => None,
        })
        .collect()
}
