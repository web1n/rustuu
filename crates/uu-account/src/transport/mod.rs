mod headers;
mod plain;
mod request;

pub(crate) use self::headers::router_headers;
pub(crate) use self::plain::{check_ok, check_session_status, decode_json};

pub(crate) const BASE_URL: &str = "https://router.uu.163.com";
