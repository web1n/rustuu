use std::sync::Arc;

use base64::{engine::general_purpose::STANDARD, Engine};
use ring::rand::{SecureRandom, SystemRandom};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio_rustls::rustls::{
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    crypto::CryptoProvider,
    pki_types::{CertificateDer, ServerName, UnixTime},
    CertificateError, ClientConfig, DigitallySignedStruct, RootCertStore, SignatureScheme,
};
use tokio_rustls::TlsConnector;

const PINNED_MAINLINK_CERTIFICATE_SHA256: &str =
    "22b6cb13e0c8de284da1cc04ed527139a9ad6976601d4f80b00689603e6e1025";

pub(super) trait MainlinkIo: AsyncRead + AsyncWrite + Unpin + Send {}

impl<T> MainlinkIo for T where T: AsyncRead + AsyncWrite + Unpin + Send {}

pub(super) async fn random_prefix() -> Result<Vec<u8>, crate::error::MainlinkError> {
    tokio::task::spawn_blocking(generate_random_prefix)
        .await
        .map_err(|_| crate::error::MainlinkError::Random)?
}

fn generate_random_prefix() -> Result<Vec<u8>, crate::error::MainlinkError> {
    let random = SystemRandom::new();
    let mut seed_bytes = [0; 4];
    random
        .fill(&mut seed_bytes)
        .map_err(|_| crate::error::MainlinkError::Random)?;
    let seed = u32::from_le_bytes(seed_bytes);
    let length = 16 + (seed % 48) as usize;
    let mut output = vec![0u8; length + 3];
    output[0] = 0x80 | (((!seed) & 0x0f) << 3) as u8;
    output[1..3].copy_from_slice(&(length as u16).to_be_bytes());
    random
        .fill(&mut output[3..])
        .map_err(|_| crate::error::MainlinkError::Random)?;
    Ok(output)
}

pub(super) fn tls_connector() -> TlsConnector {
    let _ = tokio_rustls::rustls::crypto::ring::default_provider().install_default();
    let roots = RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let config = ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth();
    TlsConnector::from(Arc::new(config))
}

pub(super) fn pinned_tls_connector() -> TlsConnector {
    let _ = tokio_rustls::rustls::crypto::ring::default_provider().install_default();
    let verifier = PinnedServerVerifier::new();
    let config = ClientConfig::builder()
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_no_client_auth();
    TlsConnector::from(Arc::new(config))
}

#[derive(Debug)]
struct PinnedServerVerifier {
    crypto_provider: Arc<CryptoProvider>,
}

impl PinnedServerVerifier {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            crypto_provider: Arc::new(tokio_rustls::rustls::crypto::ring::default_provider()),
        })
    }
}

impl ServerCertVerifier for PinnedServerVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, tokio_rustls::rustls::Error> {
        let leaf_sha256 = ring::digest::digest(&ring::digest::SHA256, end_entity.as_ref());
        let leaf_fingerprint = hex::encode(leaf_sha256.as_ref());
        if leaf_fingerprint != PINNED_MAINLINK_CERTIFICATE_SHA256 {
            log_rejected_certificate_chain(
                server_name,
                end_entity,
                intermediates,
                &leaf_fingerprint,
                PINNED_MAINLINK_CERTIFICATE_SHA256,
                "pin_mismatch",
            );
            return Err(tokio_rustls::rustls::Error::InvalidCertificate(
                CertificateError::ApplicationVerificationFailure,
            ));
        }

        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, tokio_rustls::rustls::Error> {
        tokio_rustls::rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.crypto_provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, tokio_rustls::rustls::Error> {
        tokio_rustls::rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.crypto_provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.crypto_provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

fn log_rejected_certificate_chain(
    server_name: &ServerName<'_>,
    end_entity: &CertificateDer<'_>,
    intermediates: &[CertificateDer<'_>],
    leaf_fingerprint: &str,
    expected_fingerprint: &str,
    reason: &'static str,
) {
    for (index, certificate) in std::iter::once(end_entity)
        .chain(intermediates.iter())
        .enumerate()
    {
        let role = if index == 0 { "leaf" } else { "intermediate" };
        let sha256 = ring::digest::digest(&ring::digest::SHA256, certificate.as_ref());
        let pem = certificate_pem(certificate);
        tracing::warn!(
            ?server_name,
            index,
            role,
            certificate_sha256 = %hex::encode(sha256.as_ref()),
            certificate_pem = %pem,
            "Mainlink peer certificate rejected"
        );
    }
    tracing::error!(
        ?server_name,
        reason,
        actual_certificate_sha256 = %leaf_fingerprint,
        expected_certificate_sha256 = %expected_fingerprint,
        "Mainlink TLS certificate verification failed"
    );
}

fn certificate_pem(certificate: &CertificateDer<'_>) -> String {
    let encoded = STANDARD.encode(certificate.as_ref());
    let mut pem = String::with_capacity(encoded.len() + encoded.len() / 64 + 48);
    pem.push_str("-----BEGIN CERTIFICATE-----\n");
    for line in encoded.as_bytes().chunks(64) {
        pem.push_str(&String::from_utf8_lossy(line));
        pem.push('\n');
    }
    pem.push_str("-----END CERTIFICATE-----");
    pem
}
