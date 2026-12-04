//! TLS configuration for talking to Bambu printers and the Bambu cloud.
//!
//! Printers present a certificate chain `CN=<serial>` ← `BBL CA` (self-signed root shipped
//! with Bambu Studio in `resources/cert/printer.cer`, embedded here as `certs/bbl_ca.pem`).
//! The leaf has no subjectAltName, so standard hostname verification cannot be used; instead
//! [`PrinterVerifier`] validates the chain against the BBL roots and then checks that the
//! leaf's common name equals the expected serial number. Printers speak TLS 1.2 only
//! (observed: `ECDHE-RSA-AES256-GCM-SHA384` on ports 8883, 990 and 6000).

use std::sync::{Arc, OnceLock};

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, DigitallySignedStruct, RootCertStore, SignatureScheme};

/// PEM bundle of the BBL printer CAs (BBL CA, BBL CA2 RSA, BBL CA2 ECC).
pub const BBL_CA_PEM: &str = include_str!("../certs/bbl_ca.pem");

/// The rustls crypto provider used everywhere in this crate (ring).
pub fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    static P: OnceLock<Arc<rustls::crypto::CryptoProvider>> = OnceLock::new();
    #[allow(deprecated)]
    P.get_or_init(|| Arc::new(rustls::crypto::ring::default_provider())).clone()
}

fn bbl_roots() -> Vec<CertificateDer<'static>> {
    let mut rd = std::io::Cursor::new(BBL_CA_PEM.as_bytes());
    rustls_pemfile::certs(&mut rd).filter_map(Result::ok).collect()
}

/// How strictly a printer's TLS certificate is checked.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PrinterTrust {
    /// Chain must lead to a BBL CA and the leaf CN must equal this serial.
    Serial(String),
    /// Chain must lead to a BBL CA; any CN is accepted (serial unknown yet).
    AnyBblDevice,
    /// Accept any certificate (for debugging / third-party firmware).
    Insecure,
}

/// A rustls verifier for printer certificates. See the module docs.
#[derive(Debug)]
pub struct PrinterVerifier {
    roots: Vec<CertificateDer<'static>>,
    trust: PrinterTrust,
    provider: Arc<rustls::crypto::CryptoProvider>,
}

impl PrinterVerifier {
    /// Create a verifier with the given trust policy.
    pub fn new(trust: PrinterTrust) -> Self {
        Self { roots: bbl_roots(), trust, provider: provider() }
    }
}

/// Verify that `leaf` was issued (directly or via one of `intermediates`/the bundled CA2
/// intermediates) by a BBL CA root and is currently valid. Printer leaf certificates are
/// X.509 v1 (no extensions), which webpki refuses, so the signature check is done with
/// x509-parser + ring.
pub fn verify_bbl_chain(
    leaf: &CertificateDer<'_>,
    intermediates: &[CertificateDer<'_>],
    roots: &[CertificateDer<'static>],
    now: UnixTime,
) -> Result<(), rustls::Error> {
    use x509_parser::prelude::*;
    let err = |m: String| rustls::Error::General(m);
    fn parse(d: &[u8]) -> Option<X509Certificate<'_>> {
        parse_x509_certificate(d).ok().map(|(_, c)| c)
    }
    let pool: Vec<X509Certificate<'_>> =
        intermediates.iter().map(|c| c.as_ref()).chain(roots.iter().map(|c| c.as_ref())).filter_map(parse).collect();
    let root_certs: Vec<X509Certificate<'_>> = roots.iter().filter_map(|c| parse(c.as_ref())).collect();
    let mut cur = parse(leaf.as_ref()).ok_or_else(|| err("unparseable printer certificate".into()))?;
    let t = ASN1Time::from_timestamp(now.as_secs() as i64).map_err(|e| err(format!("{e:?}")))?;
    for _depth in 0..4 {
        if !cur.validity().is_valid_at(t) {
            return Err(err(format!("certificate {} expired or not yet valid", cur.subject())));
        }
        // Reached a trusted root?
        if root_certs.iter().any(|r| r.tbs_certificate.as_ref() == cur.tbs_certificate.as_ref()) {
            return Ok(());
        }
        let issuer = pool
            .iter()
            .filter(|c| c.subject().as_raw() == cur.issuer().as_raw())
            .find(|c| cur.verify_signature(Some(c.public_key())).is_ok())
            .ok_or_else(|| err(format!("no BBL CA issued certificate {}", cur.subject())))?;
        if root_certs.iter().any(|r| r.tbs_certificate.as_ref() == issuer.tbs_certificate.as_ref()) {
            return Ok(());
        }
        cur = issuer.clone();
    }
    Err(err("printer certificate chain too long".into()))
}

/// Verify a handshake signature using the certificate's raw public key. Needed because
/// rustls' helpers parse the certificate with webpki, which rejects the printers' X.509 v1
/// leaf certificates.
fn verify_signature_any_version(
    message: &[u8],
    cert: &CertificateDer<'_>,
    dss: &DigitallySignedStruct,
    provider: &rustls::crypto::CryptoProvider,
) -> Result<HandshakeSignatureValid, rustls::Error> {
    let (_, x) = x509_parser::parse_x509_certificate(cert.as_ref())
        .map_err(|e| rustls::Error::General(format!("bad certificate: {e}")))?;
    let spki = rustls::pki_types::SubjectPublicKeyInfoDer::from(x.tbs_certificate.subject_pki.raw);
    let key = webpki::RawPublicKeyEntity::try_from(&spki)
        .map_err(|e| rustls::Error::General(format!("bad public key: {e:?}")))?;
    let algs = provider
        .signature_verification_algorithms
        .mapping
        .iter()
        .find(|(scheme, _)| *scheme == dss.scheme)
        .map(|(_, algs)| *algs)
        .ok_or(rustls::Error::PeerMisbehaved(rustls::PeerMisbehaved::SignedHandshakeWithUnadvertisedSigScheme))?;
    for alg in algs {
        if key.verify_signature(*alg, message, dss.signature()).is_ok() {
            return Ok(HandshakeSignatureValid::assertion());
        }
    }
    Err(rustls::Error::InvalidCertificate(rustls::CertificateError::BadSignature))
}

/// Extract the subject common name from a DER certificate.
pub fn cert_common_name(der: &[u8]) -> Option<String> {
    let (_, cert) = x509_parser::parse_x509_certificate(der).ok()?;
    cert.subject().iter_common_name().next().and_then(|cn| cn.as_str().ok()).map(str::to_string)
}

impl ServerCertVerifier for PrinterVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        if self.trust == PrinterTrust::Insecure {
            return Ok(ServerCertVerified::assertion());
        }
        verify_bbl_chain(end_entity, intermediates, &self.roots, now)?;
        if let PrinterTrust::Serial(serial) = &self.trust {
            let cn = cert_common_name(end_entity).unwrap_or_default();
            if !cn.eq_ignore_ascii_case(serial) {
                return Err(rustls::Error::General(format!(
                    "printer cert CN {cn:?} does not match serial {serial:?}"
                )));
            }
        }
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_signature_any_version(message, cert, dss, &self.provider)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_signature_any_version(message, cert, dss, &self.provider)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider.signature_verification_algorithms.supported_schemes()
    }
}

/// A client config for connecting to a printer (MQTT 8883, FTPS 990, camera 6000).
pub fn printer_client_config(trust: PrinterTrust) -> Arc<ClientConfig> {
    let cfg = ClientConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .expect("protocol versions")
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(PrinterVerifier::new(trust)))
        .with_no_client_auth();
    Arc::new(cfg)
}

/// A client config for public Bambu cloud endpoints (MQTT brokers), using the Mozilla roots.
pub fn public_client_config() -> Arc<ClientConfig> {
    let mut roots = RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let cfg = ClientConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .expect("protocol versions")
        .with_root_certificates(roots)
        .with_no_client_auth();
    Arc::new(cfg)
}

/// The TLS server name used when connecting to a printer by IP. Printers don't check SNI.
pub fn printer_server_name(host: &str) -> ServerName<'static> {
    ServerName::try_from(host.to_string()).unwrap_or_else(|_| ServerName::try_from("bambulab.local").unwrap())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bbl_roots_parse() {
        let roots = bbl_roots();
        assert!(roots.len() >= 3, "expected BBL CA bundle, got {}", roots.len());
        let names: Vec<_> = roots.iter().filter_map(|c| cert_common_name(c)).collect();
        assert!(names.iter().any(|n| n == "BBL CA"), "{names:?}");
    }
}
