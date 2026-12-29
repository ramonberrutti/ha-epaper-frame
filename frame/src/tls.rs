//! The frame's certificate, and who may connect to it.

use std::error::Error;
use std::sync::Arc;

use rcgen::{CertificateParams, DnType, KeyPair, date_time_ymd};
use rustls::client::danger::HandshakeSignatureValid;
use rustls::crypto::{CryptoProvider, ring, verify_tls12_signature, verify_tls13_signature};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, UnixTime};
use rustls::server::ParsedCertificate;
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::{
    CertificateError, DigitallySignedStruct, DistinguishedName, ServerConfig, SignatureScheme,
};

#[derive(Clone)]
pub struct Certificate {
    /// Both in DER form.
    pub certificate: Vec<u8>,
    pub key: Vec<u8>,
}

impl Certificate {
    pub fn create() -> Result<Self, rcgen::Error> {
        let key = KeyPair::generate()?;
        let mut params = CertificateParams::default();
        params
            .distinguished_name
            .push(DnType::CommonName, "E-paper frame");
        // Neither side trusts the clock, so this only has to be long.
        params.not_before = date_time_ymd(2000, 1, 1);
        params.not_after = date_time_ymd(2099, 12, 31);
        Ok(Self {
            certificate: params.self_signed(&key)?.der().to_vec(),
            key: key.serialize_der(),
        })
    }
}

/// Whether this is a certificate that could be used to connect.
pub fn is_certificate(der: &[u8]) -> bool {
    ParsedCertificate::try_from(&CertificateDer::from(der)).is_ok()
}

/// Its replacement needs a C cross-compiler to build for the Pi. What it lacks,
/// protection against future quantum computers, doesn't matter for this.
#[expect(deprecated)]
fn provider() -> CryptoProvider {
    ring::default_provider()
}

/// Accepts only connections that use the `allowed` certificate, or any
/// connection if there is none.
pub fn server(
    own: &Certificate,
    allowed: Option<Vec<u8>>,
) -> Result<Arc<ServerConfig>, Box<dyn Error + Send + Sync>> {
    let provider = Arc::new(provider());
    let builder = ServerConfig::builder_with_provider(provider.clone())
        .with_protocol_versions(&[&rustls::version::TLS13])?;
    let builder = match allowed {
        Some(certificate) => builder.with_client_cert_verifier(Arc::new(Only {
            certificate,
            provider,
        })),
        None => builder.with_no_client_auth(),
    };
    let config = builder.with_single_cert(
        vec![CertificateDer::from(own.certificate.clone())],
        PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(own.key.clone())),
    )?;
    Ok(Arc::new(config))
}

/// Trusts one saved certificate, whatever its dates or issuer. The handshake
/// signature is still checked, because it proves the other side has the key.
#[derive(Debug)]
struct Only {
    certificate: Vec<u8>,
    provider: Arc<CryptoProvider>,
}

impl ClientCertVerifier for Only {
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }

    fn verify_client_cert(
        &self,
        certificate: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: UnixTime,
    ) -> Result<ClientCertVerified, rustls::Error> {
        if certificate.as_ref() == self.certificate {
            Ok(ClientCertVerified::assertion())
        } else {
            Err(CertificateError::ApplicationVerificationFailure.into())
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        let algorithms = &self.provider.signature_verification_algorithms;
        verify_tls12_signature(message, certificate, signature, algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        let algorithms = &self.provider.signature_verification_algorithms;
        verify_tls13_signature(message, certificate, signature, algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}
