use super::super::super::wire::{decode_varint, parse_fields};
use super::super::super::Field;
use super::super::samples::summarize_fields;

/// Inspect length-delimited fields that are not part of the currently modeled
/// Acc schema. The APK has a separate `hybridProxyConfig` response model, so
/// this deliberately reports structure and candidate key names without ever
/// logging credentials, addresses, or key values.
pub(crate) fn unknown_field_candidates(fields: &[Field]) -> Vec<String> {
    let mut output = Vec::new();
    for (index, field) in fields.iter().enumerate() {
        if is_known_acc_field(field.number) {
            continue;
        }
        inspect_unknown_field(
            &format!("field{}[{}]", field.number, index),
            field,
            0,
            &mut output,
        );
        if output.len() >= 128 {
            break;
        }
    }
    output
}

fn is_known_acc_field(number: u32) -> bool {
    matches!(
        number,
        1 | 2
            | 3
            | 4
            | 5
            | 6
            | 7
            | 8
            | 9
            | 11
            | 12
            | 14
            | 16
            | 17
            | 18
            | 21
            | 23
            | 24
            | 26
            | 27
            | 28
            | 37
            | 38
            | 39
            | 43
            | 44
            | 50
            | 54
            | 55
    )
}

fn inspect_unknown_field(path: &str, field: &Field, depth: usize, output: &mut Vec<String>) {
    if output.len() >= 128 || depth > 3 {
        return;
    }
    match field.wire {
        0 => {
            let value = decode_varint(&field.value)
                .map(|value| value.to_string())
                .unwrap_or_else(|_| "invalid".to_string());
            output.push(format!("{path}=varint({value})"));
        }
        2 => inspect_unknown_bytes(path, &field.value, depth, output),
        1 | 5 => output.push(format!(
            "{path}=fixed{}(len={})",
            field.wire,
            field.value.len()
        )),
        _ => output.push(format!(
            "{path}=wire{}(len={})",
            field.wire,
            field.value.len()
        )),
    }
}

fn inspect_unknown_bytes(path: &str, value: &[u8], depth: usize, output: &mut Vec<String>) {
    if let Ok(text_value) = std::str::from_utf8(value) {
        if text_value.chars().all(|character| !character.is_control()) {
            if let Ok(mut json) = serde_json::from_str::<serde_json::Value>(text_value) {
                if let serde_json::Value::String(inner) = &json {
                    if let Ok(inner_json) = serde_json::from_str::<serde_json::Value>(inner) {
                        json = inner_json;
                    }
                }
                let mut keys = Vec::new();
                collect_json_keys(&json, &mut keys);
                let candidates = keys
                    .iter()
                    .filter(|key| is_hybrid_candidate(key))
                    .cloned()
                    .collect::<Vec<_>>();
                output.push(format!(
                    "{path}=json(len={},keys={:?},hybrid_candidates={:?})",
                    value.len(),
                    keys,
                    candidates
                ));
                return;
            }
            if let Some(candidate) = text_value
                .split(|character: char| !character.is_ascii_alphanumeric() && character != '_')
                .find(|token| is_hybrid_candidate(token))
            {
                output.push(format!(
                    "{path}=printable(len={},hybrid_candidate={candidate})",
                    value.len()
                ));
            } else {
                output.push(format!("{path}=printable-redacted(len={})", value.len()));
            }
            return;
        }
    }

    let Ok(nested) = parse_fields(value) else {
        output.push(format!("{path}=bytes(len={})", value.len()));
        return;
    };
    if nested.is_empty() {
        output.push(format!("{path}=bytes(len={})", value.len()));
        return;
    }
    output.push(format!(
        "{path}=protobuf(len={},shape={:?})",
        value.len(),
        summarize_fields(&nested)
    ));
    if depth < 3 {
        for (index, child) in nested.iter().enumerate() {
            inspect_unknown_field(&format!("{path}.{index}"), child, depth + 1, output);
            if output.len() >= 128 {
                break;
            }
        }
    }
}

fn collect_json_keys(value: &serde_json::Value, keys: &mut Vec<String>) {
    if keys.len() >= 64 {
        return;
    }
    match value {
        serde_json::Value::Object(object) => {
            for (key, value) in object {
                keys.push(key.clone());
                collect_json_keys(value, keys);
                if keys.len() >= 64 {
                    break;
                }
            }
        }
        serde_json::Value::Array(values) => {
            for value in values.iter().take(16) {
                collect_json_keys(value, keys);
                if keys.len() >= 64 {
                    break;
                }
            }
        }
        _ => {}
    }
}

fn is_hybrid_candidate(value: &str) -> bool {
    let value = value.to_ascii_lowercase();
    [
        "hybrid",
        "local_tcp",
        "real_ips",
        "sni",
        "header",
        "channel",
        "direct",
        "update",
    ]
    .iter()
    .any(|marker| value.contains(marker))
}
