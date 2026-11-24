use reqwest::header::{HeaderMap, HeaderName, HeaderValue};

use crate::error::AccountError;

pub(crate) fn common_headers() -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert("SystemType", HeaderValue::from_static("android"));
    headers.insert("Client-Origin", HeaderValue::from_static("3001"));
    headers
}

pub(crate) fn router_headers(session: &str) -> Result<HeaderMap, AccountError> {
    let mut headers = common_headers();
    headers.insert(
        "sess",
        HeaderValue::try_from(session)
            .map_err(|_| AccountError::Response("invalid router session header".to_string()))?,
    );
    headers.insert(
        "Cookie",
        HeaderValue::try_from(format!("sess={session}"))
            .map_err(|_| AccountError::Response("invalid router cookie".to_string()))?,
    );
    Ok(headers)
}

pub(super) fn add_headers(
    headers: &mut HeaderMap,
    values: &[(&str, &str)],
) -> Result<(), AccountError> {
    for (name, value) in values {
        headers.insert(
            HeaderName::from_bytes(name.as_bytes())
                .map_err(|_| AccountError::Response("invalid header".to_string()))?,
            HeaderValue::try_from(*value)
                .map_err(|_| AccountError::Response("invalid header value".to_string()))?,
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{add_headers, router_headers};

    #[test]
    fn router_session_is_sent_as_both_header_and_cookie() {
        let headers = router_headers("session-123").unwrap();
        assert_eq!(headers.get("sess").unwrap(), "session-123");
        assert_eq!(headers.get("cookie").unwrap(), "sess=session-123");
        assert_eq!(headers.get("systemtype").unwrap(), "android");
        assert_eq!(headers.get("client-origin").unwrap(), "3001");
    }

    #[test]
    fn invalid_header_name_and_line_break_are_rejected() {
        let mut headers = super::common_headers();
        assert!(add_headers(&mut headers, &[("bad header", "value")]).is_err());
        assert!(add_headers(&mut headers, &[("X-Test", "line\nbreak")]).is_err());
    }
}
