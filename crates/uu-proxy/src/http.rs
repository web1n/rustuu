use std::{convert::Infallible, error::Error, sync::Arc};

use bytes::Bytes;
use http_body_util::{combinators::BoxBody, BodyExt, Empty, Full};
use hyper::{
    body::Incoming,
    header::{HeaderName, CONNECTION, HOST, PROXY_AUTHORIZATION},
    server::conn::http1,
    service::service_fn,
    Method, Request, Response, StatusCode, Uri,
};
use hyper_util::rt::TokioIo;
use tokio::net::TcpStream;

use crate::backend::Backend;
use crate::bridge::bridge;
use crate::error::ProxyError;
use crate::sniff::inspect_client_stream;
use crate::types::Endpoint;

type BoxError = Box<dyn Error + Send + Sync>;
type HttpBody = BoxBody<Bytes, BoxError>;

pub(crate) async fn handle(client: TcpStream, backend: Arc<dyn Backend>) -> Result<(), ProxyError> {
    let service = service_fn(move |request| handle_request(request, backend.clone()));
    http1::Builder::new()
        .serve_connection(TokioIo::new(client), service)
        .with_upgrades()
        .await
        .map_err(|error| ProxyError::Protocol(Box::new(error)))
}

async fn handle_request(
    request: Request<Incoming>,
    backend: Arc<dyn Backend>,
) -> Result<Response<HttpBody>, Infallible> {
    let response = if request.method() == Method::CONNECT {
        handle_connect(request, backend).await
    } else {
        handle_forward(request, backend).await
    };
    Ok(response)
}

async fn handle_connect(
    request: Request<Incoming>,
    backend: Arc<dyn Backend>,
) -> Response<HttpBody> {
    let target = match endpoint_from_request(&request, 443) {
        Ok(target) => target,
        Err(error) => return error_response(StatusCode::BAD_REQUEST, error),
    };
    let on_upgrade = hyper::upgrade::on(request);
    tokio::spawn(async move {
        match on_upgrade.await {
            Ok(upgraded) => {
                let client = TokioIo::new(upgraded);
                let result = async {
                    let (client, sni) = inspect_client_stream(client).await?;
                    let upstream = backend.open_with_sni(target, sni.as_deref()).await?;
                    bridge(client, upstream).await
                }
                .await;
                if let Err(error) = result {
                    tracing::debug!(error = %error, "HTTP CONNECT bridge failed");
                }
            }
            Err(error) => tracing::debug!(error = %error, "HTTP CONNECT upgrade failed"),
        }
    });
    response(StatusCode::OK)
}

async fn handle_forward(
    request: Request<Incoming>,
    backend: Arc<dyn Backend>,
) -> Response<HttpBody> {
    let target = match endpoint_from_request(&request, default_port(request.uri())) {
        Ok(target) => target,
        Err(error) => return error_response(StatusCode::BAD_REQUEST, error),
    };
    let (mut parts, body) = request.into_parts();
    parts.uri = match origin_uri(&parts.uri) {
        Ok(uri) => uri,
        Err(error) => return error_response(StatusCode::BAD_REQUEST, error),
    };
    strip_hop_by_hop_headers(&mut parts.headers);
    let upstream = match backend.open(target).await {
        Ok(upstream) => upstream,
        Err(error) => return error_response(StatusCode::BAD_GATEWAY, error.to_string()),
    };
    let (mut sender, connection) =
        match hyper::client::conn::http1::handshake(TokioIo::new(upstream)).await {
            Ok(parts) => parts,
            Err(error) => return error_response(StatusCode::BAD_GATEWAY, error.to_string()),
        };
    tokio::spawn(async move {
        if let Err(error) = connection.await {
            tracing::debug!(error = %error, "HTTP upstream connection failed");
        }
    });
    match sender.send_request(Request::from_parts(parts, body)).await {
        Ok(response) => response.map(|body| body.map_err(box_error).boxed()),
        Err(error) => error_response(StatusCode::BAD_GATEWAY, error.to_string()),
    }
}

fn strip_hop_by_hop_headers(headers: &mut hyper::HeaderMap) {
    let connection_headers = headers
        .get_all(CONNECTION)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .filter_map(|name| HeaderName::from_bytes(name.trim().as_bytes()).ok())
        .collect::<Vec<_>>();

    for name in connection_headers {
        headers.remove(name);
    }
    for name in [
        CONNECTION,
        PROXY_AUTHORIZATION,
        HeaderName::from_static("proxy-connection"),
        HeaderName::from_static("keep-alive"),
        HeaderName::from_static("transfer-encoding"),
        HeaderName::from_static("te"),
        HeaderName::from_static("trailer"),
        HeaderName::from_static("upgrade"),
    ] {
        headers.remove(name);
    }
}

fn endpoint_from_request(
    request: &Request<Incoming>,
    default_port: u16,
) -> Result<Endpoint, String> {
    let authority = request
        .uri()
        .authority()
        .map(ToString::to_string)
        .or_else(|| {
            request
                .headers()
                .get(HOST)
                .and_then(|value| value.to_str().ok())
                .map(str::to_owned)
        })
        .ok_or_else(|| "missing HTTP target authority".to_string())?;
    let authority = authority
        .parse::<hyper::http::uri::Authority>()
        .map_err(|error| format!("invalid HTTP target authority: {error}"))?;
    Ok(Endpoint {
        host: authority.host().to_string(),
        port: authority.port_u16().unwrap_or(default_port),
    })
}

fn default_port(uri: &Uri) -> u16 {
    match uri.scheme_str() {
        Some("https") => 443,
        _ => 80,
    }
}

fn origin_uri(uri: &Uri) -> Result<Uri, String> {
    if uri.authority().is_none() {
        return Ok(uri.clone());
    }
    let path = uri
        .path_and_query()
        .ok_or_else(|| "HTTP request has no path".to_string())?;
    path.as_str()
        .parse()
        .map_err(|error| format!("invalid HTTP request path: {error}"))
}

fn response(status: StatusCode) -> Response<HttpBody> {
    let mut response = Response::new(empty_body());
    *response.status_mut() = status;
    response
}

fn error_response(status: StatusCode, message: impl Into<String>) -> Response<HttpBody> {
    let mut response = Response::new(full_body(Bytes::from(message.into())));
    *response.status_mut() = status;
    response.headers_mut().insert(
        hyper::header::CONNECTION,
        hyper::header::HeaderValue::from_static("close"),
    );
    response
}

fn empty_body() -> HttpBody {
    Empty::<Bytes>::new()
        .map_err(|never| -> BoxError { match never {} })
        .boxed()
}

fn full_body(body: Bytes) -> HttpBody {
    Full::new(body)
        .map_err(|never| -> BoxError { match never {} })
        .boxed()
}

fn box_error(error: hyper::Error) -> BoxError {
    Box::new(error)
}

#[cfg(test)]
#[path = "http/tests.rs"]
mod tests;
