use std::net::Ipv4Addr;

use super::{AccServer, AccTproxyServer, Field};
use crate::error::ControlError;

pub(super) fn parse_server(data: &[u8]) -> Result<AccServer, ControlError> {
    let fields = parse_fields(data)?;
    let raw_ip = first_varint(&fields, 2)
        .ok_or_else(|| ControlError::Acc("server entry has no IPv4 address".to_string()))?;
    let host = Ipv4Addr::from(
        u32::try_from(raw_ip)
            .map_err(|_| ControlError::Acc("IPv4 address is out of range".to_string()))?,
    );
    let ports = fields
        .iter()
        .filter(|field| field.wire == 0 && matches!(field.number, 3 | 20 | 23))
        .filter_map(|field| decode_varint(&field.value).ok())
        .filter_map(|value| u16::try_from(value).ok())
        .collect::<Vec<_>>();
    let data_port = ports
        .iter()
        .copied()
        .find(|port| (10000..10100).contains(port));
    let control_port = fields
        .iter()
        .filter(|field| field.wire == 0 && matches!(field.number, 20 | 23))
        .filter_map(|field| decode_varint(&field.value).ok())
        .find_map(|port| u16::try_from(port).ok());
    Ok(AccServer {
        host,
        data_port,
        control_port,
        server_id: first_bytes(&fields, 16).map(|value| text(&value)),
    })
}

pub(super) fn parse_tproxy_server(data: &[u8]) -> Result<AccTproxyServer, ControlError> {
    let fields = parse_fields(data)?;
    let raw_ip = first_varint(&fields, 2)
        .ok_or_else(|| ControlError::Acc("TPROXY server entry has no IPv4 address".to_string()))?;
    let host = Ipv4Addr::from(
        u32::try_from(raw_ip)
            .map_err(|_| ControlError::Acc("TPROXY IPv4 address is out of range".to_string()))?,
    );
    let port = first_varint(&fields, 3)
        .and_then(|value| u16::try_from(value).ok())
        .ok_or_else(|| ControlError::Acc("TPROXY server entry has no port".to_string()))?;
    let parse_u16 =
        |number| first_varint(&fields, number).and_then(|value| u16::try_from(value).ok());
    let ping_server = first_varint(&fields, 4)
        .and_then(|value| u32::try_from(value).ok())
        .map(Ipv4Addr::from);
    Ok(AccTproxyServer {
        host,
        port,
        ping_server,
        online: first_varint(&fields, 8).map(|value| value != 0),
        netask_port: parse_u16(15),
        tls_port: parse_u16(20),
        quic_port: parse_u16(23),
        server_id: first_bytes(&fields, 16).map(|value| text(&value)),
        carrier_name: first_bytes(&fields, 7).map(|value| text(&value)),
        mode: first_varint(&fields, 6).and_then(|value| u32::try_from(value).ok()),
        // The router binary uses a separate internal line/helper value.  The
        // protobuf field carrying it has not been proven; field 8 is the
        // online flag and must not be exposed as a line number.
        line: None,
    })
}

pub(super) fn parse_fields(data: &[u8]) -> Result<Vec<Field>, ControlError> {
    let mut fields = Vec::new();
    let mut offset = 0;
    while offset < data.len() {
        let key = read_varint(data, &mut offset)?;
        let number = u32::try_from(key >> 3)
            .map_err(|_| ControlError::Acc("field number overflow".to_string()))?;
        let wire = (key & 7) as u8;
        let value = match wire {
            0 => {
                let start = offset;
                read_varint(data, &mut offset)?;
                data[start..offset].to_vec()
            }
            1 => take(data, &mut offset, 8)?.to_vec(),
            2 => {
                let length = usize::try_from(read_varint(data, &mut offset)?)
                    .map_err(|_| ControlError::Acc("field length overflow".to_string()))?;
                take(data, &mut offset, length)?.to_vec()
            }
            5 => take(data, &mut offset, 4)?.to_vec(),
            _ => return Err(ControlError::Acc(format!("unsupported wire type {wire}"))),
        };
        fields.push(Field {
            number,
            wire,
            value,
        });
    }
    Ok(fields)
}

pub(super) fn take<'a>(
    data: &'a [u8],
    offset: &mut usize,
    length: usize,
) -> Result<&'a [u8], ControlError> {
    let end = offset
        .checked_add(length)
        .ok_or_else(|| ControlError::Acc("field length overflow".to_string()))?;
    if end > data.len() {
        return Err(ControlError::Acc("truncated field".to_string()));
    }
    let value = &data[*offset..end];
    *offset = end;
    Ok(value)
}

pub(super) fn read_varint(data: &[u8], offset: &mut usize) -> Result<u64, ControlError> {
    let start = *offset;
    let Some(input) = data.get(start..) else {
        return Err(ControlError::Acc("truncated varint".to_string()));
    };
    let mut remaining = input;
    match prost::encoding::decode_varint(&mut remaining) {
        Ok(value) => {
            *offset = data.len() - remaining.len();
            Ok(value)
        }
        Err(_) => {
            *offset = start;
            if let Some(tenth) = input
                .get(9)
                .copied()
                .filter(|byte| (2..0x80).contains(byte))
            {
                // Preserve the legacy decoder's u64 wrapping behavior for a
                // terminating tenth byte greater than one. It is outside the
                // protobuf u64 range, but existing responses used to decode
                // it by retaining only the low bit at bit 63.
                let mut compatible = [0; 10];
                compatible[..9].copy_from_slice(&input[..9]);
                compatible[9] = tenth & 1;
                let mut remaining = &compatible[..];
                if let Ok(value) = prost::encoding::decode_varint(&mut remaining) {
                    *offset = start + 10;
                    return Ok(value);
                }
            }
            if input.get(9).is_some_and(|byte| *byte & 0x80 != 0) {
                Err(ControlError::Acc("varint is too long".to_string()))
            } else {
                Err(ControlError::Acc("truncated varint".to_string()))
            }
        }
    }
}

pub(super) fn decode_varint(data: &[u8]) -> Result<u64, ControlError> {
    let mut offset = 0;
    read_varint(data, &mut offset)
}

pub(super) fn first_bytes(fields: &[Field], number: u32) -> Option<Vec<u8>> {
    fields
        .iter()
        .find(|field| field.number == number && field.wire == 2)
        .map(|field| field.value.clone())
}

pub(super) fn repeated_bytes(fields: &[Field], number: u32) -> Vec<Vec<u8>> {
    fields
        .iter()
        .filter(|field| field.number == number && field.wire == 2)
        .map(|field| field.value.clone())
        .collect()
}

pub(super) fn first_varint(fields: &[Field], number: u32) -> Option<u64> {
    fields
        .iter()
        .find(|field| field.number == number && field.wire == 0)
        .and_then(|field| decode_varint(&field.value).ok())
}

pub(super) fn encode_field(output: &mut Vec<u8>, field: &Field) {
    encode_varint(
        output,
        (u64::from(field.number) << 3) | u64::from(field.wire),
    );
    match field.wire {
        0 | 1 | 2 | 5 => {
            if field.wire == 2 {
                encode_varint(output, field.value.len() as u64);
            }
            output.extend_from_slice(&field.value);
        }
        _ => {}
    }
}

pub(super) fn encode_bytes(output: &mut Vec<u8>, number: u32, value: &[u8]) {
    encode_varint(output, (u64::from(number) << 3) | 2);
    encode_varint(output, value.len() as u64);
    output.extend_from_slice(value);
}

pub(super) fn encode_varint_field(output: &mut Vec<u8>, number: u32, value: u64) {
    encode_varint(output, u64::from(number) << 3);
    encode_varint(output, value);
}

pub(super) fn encode_varint(output: &mut Vec<u8>, value: u64) {
    prost::encoding::encode_varint(value, output);
}

pub(super) fn text(value: &[u8]) -> String {
    String::from_utf8_lossy(value).into_owned()
}
