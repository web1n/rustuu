use super::super::super::wire::parse_fields;
use super::super::samples::summarize_fields;

pub(crate) fn safe_blob_preview(number: u32, value: &[u8]) -> Option<String> {
    if let Ok(text_value) = std::str::from_utf8(value) {
        if text_value.chars().all(|character| !character.is_control()) {
            if let Ok(mut json) = serde_json::from_str::<serde_json::Value>(text_value) {
                if let serde_json::Value::String(inner) = &json {
                    if let Ok(inner_json) = serde_json::from_str::<serde_json::Value>(inner) {
                        json = inner_json;
                    }
                }
                redact_sensitive_json(&mut json);
                let preview = safe_json_shape(&json);
                return Some(format!("field{number}=json({preview:?})"));
            }
            return Some(format!(
                "field{number}=printable-redacted(len={})",
                value.len()
            ));
        }
    }
    let nested = parse_fields(value).ok()?;
    Some(format!(
        "field{number}=nested({:?})",
        summarize_fields(&nested)
    ))
}

pub(crate) fn safe_json_detail(number: u32, value: &[u8]) -> Option<String> {
    let text_value = std::str::from_utf8(value).ok()?;
    let mut json = serde_json::from_str::<serde_json::Value>(text_value).ok()?;
    if let serde_json::Value::String(inner) = &json {
        json = serde_json::from_str(inner).ok()?;
    }
    match number {
        29 => {
            let object = json.as_object()?;
            let flags = [
                "game_server_allow_ping",
                "localproxy_enable_dual_stack",
                "localproxy_use_pure_grp",
                "mock_ping",
                "tun2proxy_use_pure_grp",
            ]
            .into_iter()
            .filter_map(|key| {
                object
                    .get(key)
                    .map(|value| format!("{key}={}", json_scalar_detail(value)))
            })
            .collect::<Vec<_>>();
            let list_len = |key: &str| {
                object
                    .get(key)
                    .and_then(serde_json::Value::as_array)
                    .map_or(0, Vec::len)
            };
            let multi_src_port = object
                .get("multi_src_port")
                .map(json_scalar_detail)
                .unwrap_or_else(|| "<missing>".to_string());
            Some(format!(
                "field29=flags=[{}],multi_src_port={multi_src_port},tcp_whitelist_len={},udp_whitelist_len={}",
                flags.join(","),
                list_len("tcp_whitelist"),
                list_len("udp_whitelist")
            ))
        }
        57 => {
            let entries = json.get("speed_test")?.as_array()?;
            let mut details = Vec::new();
            for entry in entries.iter().take(8) {
                let object = entry.as_object()?;
                let kind = object
                    .get("type")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("<missing>");
                let ports = object
                    .get("ports")
                    .and_then(serde_json::Value::as_array)
                    .map(|ports| {
                        ports
                            .iter()
                            .filter_map(serde_json::Value::as_u64)
                            .take(32)
                            .map(|port| port.to_string())
                            .collect::<Vec<_>>()
                            .join(",")
                    })
                    .unwrap_or_default();
                details.push(format!("{{type={kind},ports=[{ports}]}}"));
            }
            Some(format!("field57=speed_test=[{}]", details.join(",")))
        }
        56 => {
            let object = json.as_object()?;
            let cdn_info_keys = object
                .get("cdn_info")
                .and_then(serde_json::Value::as_object)
                .map(|value| value.keys().cloned().collect::<Vec<_>>().join(","))
                .unwrap_or_default();
            let proxy_hosts_len = object
                .get("proxy_hosts")
                .and_then(serde_json::Value::as_array)
                .map_or(0, Vec::len);
            Some(format!(
                "field56=cdn_info_keys=[{cdn_info_keys}],proxy_hosts_len={proxy_hosts_len}"
            ))
        }
        _ => None,
    }
}

fn json_scalar_detail(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::Bool(value) => value.to_string(),
        serde_json::Value::Number(value) => value.to_string(),
        serde_json::Value::String(_) => "string(redacted)".to_string(),
        serde_json::Value::Null => "null".to_string(),
        serde_json::Value::Array(values) => format!("array(len={})", values.len()),
        serde_json::Value::Object(object) => format!("object(keys={})", object.len()),
    }
}

fn safe_json_shape(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::Object(object) => {
            let keys = object.keys().cloned().collect::<Vec<_>>().join(",");
            format!("object keys=[{keys}]")
        }
        serde_json::Value::Array(values) => format!("array len={}", values.len()),
        serde_json::Value::String(_) => "string(redacted)".to_string(),
        serde_json::Value::Number(_) => "number".to_string(),
        serde_json::Value::Bool(_) => "bool".to_string(),
        serde_json::Value::Null => "null".to_string(),
    }
}

fn redact_sensitive_json(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Object(object) => {
            for (key, value) in object.iter_mut() {
                let lower = key.to_ascii_lowercase();
                if [
                    "password",
                    "token",
                    "route_key",
                    "session",
                    "credential",
                    "secret",
                    "username",
                    "encrypt_key",
                    "xor_key",
                ]
                .iter()
                .any(|marker| lower.contains(marker))
                {
                    *value = serde_json::Value::String("<redacted>".to_string());
                } else {
                    redact_sensitive_json(value);
                }
            }
        }
        serde_json::Value::Array(values) => {
            for value in values {
                redact_sensitive_json(value);
            }
        }
        _ => {}
    }
}
