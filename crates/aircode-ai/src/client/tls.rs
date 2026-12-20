use std::{error::Error, fmt, sync::Arc};

use rustls::{
    CertificateError, DigitallySignedStruct, Error as TlsError, SignatureScheme,
    client::{
        danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
        verify_server_name,
    },
    pki_types::{CertificateDer, ServerName, UnixTime},
    server::ParsedCertificate,
};
use sha2::{Digest, Sha256};
use x509_parser::{parse_x509_certificate, time::ASN1Time};

use super::AiError;

pub(super) type Fingerprint = [u8; 32];

// A typed handshake failure binds the prompt to this particular request, even
// when several providers are connecting concurrently. No HTTP bytes were sent.
#[derive(Debug)]
struct SelfSigned(Fingerprint);
impl fmt::Display for SelfSigned {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Self-signed API certificate")
    }
}
impl Error for SelfSigned {}

pub(super) fn handshake_failure(error: &reqwest::Error) -> Option<&TlsError> {
    if !error.is_connect() {
        return None;
    }
    let mut cause: &(dyn Error + 'static) = error;
    loop {
        if let Some(tls) = cause.downcast_ref::<TlsError>() {
            return Some(tls);
        }
        // io::Error::source skips the wrapped error itself.
        cause = if let Some(io) = cause.downcast_ref::<std::io::Error>() {
            io.get_ref()?
        } else {
            cause.source()?
        };
    }
}

pub(super) fn candidate(error: &TlsError) -> Option<Fingerprint> {
    match error {
        TlsError::Other(e) => e.0.downcast_ref::<SelfSigned>().map(|e| e.0),
        _ => None,
    }
}

#[derive(Debug)]
struct Verifier {
    system: rustls_platform_verifier::Verifier,
    pin: Option<Fingerprint>,
}

pub(super) fn client(pin: Option<Fingerprint>) -> Result<reqwest::Client, AiError> {
    let provider = rustls::crypto::CryptoProvider::get_default()
        .cloned()
        .unwrap_or_else(|| Arc::new(rustls::crypto::aws_lc_rs::default_provider()));
    let system = rustls_platform_verifier::Verifier::new(provider.clone())
        .map_err(|e| AiError::Transport(e.to_string()))?;
    let mut config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| AiError::Transport(e.to_string()))?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(Verifier { system, pin }))
        .with_no_client_auth();
    if pin.is_some() {
        config.resumption = rustls::client::Resumption::disabled();
    }
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    reqwest::Client::builder()
        .tls_backend_preconfigured(config)
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(concat!("AIRcode/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(std::time::Duration::from_secs(30))
        .read_timeout(std::time::Duration::from_secs(120))
        .build()
        .map_err(|e| AiError::Transport(e.to_string()))
}

fn valid_self_signed(der: &CertificateDer<'_>, name: &ServerName<'_>, now: UnixTime) -> bool {
    let Ok(([], cert)) = parse_x509_certificate(der.as_ref()) else {
        return false;
    };
    let Ok(time) = ASN1Time::from_timestamp(now.as_secs() as i64) else {
        return false;
    };
    cert.issuer() == cert.subject()
        && cert.signature_algorithm == cert.tbs_certificate.signature
        && cert.validity().is_valid_at(time)
        && cert.extensions_map().is_ok()
        && cert
            .key_usage()
            .is_ok_and(|ku| ku.is_none_or(|k| k.value.digital_signature()))
        && cert
            .extended_key_usage()
            .is_ok_and(|eku| eku.is_none_or(|e| e.value.server_auth))
        && ParsedCertificate::try_from(der)
            .and_then(|parsed| verify_server_name(&parsed, name))
            .is_ok()
        && cert.verify_signature(None).is_ok()
}

// rustls-platform-verifier 0.7 wraps unmapped Apple OSStatus codes as
// "<localized message>: <code>". Match only the final errSecNotTrusted code.
// The message may contain the certificate name, so never search its contents.
#[cfg(any(target_os = "macos", test))]
fn apple_untrusted(message: &str) -> bool {
    message.ends_with(": -67843")
}

fn can_check_leaf(error: &CertificateError) -> bool {
    match error {
        CertificateError::UnknownIssuer => true,
        #[cfg(target_os = "macos")]
        CertificateError::Other(other) if apple_untrusted(&other.0.to_string()) => true,
        // Some self-signed server certificates have the CA flag. Linux webpki
        // reports that before checking the issuer. Only pin this exact leaf,
        // never accept descendants or install it as a new root.
        CertificateError::Other(other) => matches!(
            other.0.downcast_ref::<webpki::Error>(),
            Some(webpki::Error::CaUsedAsEndEntity)
        ),
        _ => false,
    }
}

impl ServerCertVerifier for Verifier {
    fn verify_server_cert(
        &self,
        end: &CertificateDer<'_>,
        chain: &[CertificateDer<'_>],
        name: &ServerName<'_>,
        ocsp: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, TlsError> {
        match self.system.verify_server_cert(end, chain, name, ocsp, now) {
            Err(TlsError::InvalidCertificate(ref error))
                if chain.is_empty()
                    && can_check_leaf(error)
                    && valid_self_signed(end, name, now) =>
            {
                let fingerprint = Sha256::digest(end.as_ref()).into();
                if self.pin == Some(fingerprint) {
                    Ok(ServerCertVerified::assertion())
                } else {
                    Err(TlsError::Other(rustls::OtherError(Arc::new(SelfSigned(
                        fingerprint,
                    )))))
                }
            }
            result => result,
        }
    }

    fn verify_tls12_signature(
        &self,
        msg: &[u8],
        cert: &CertificateDer<'_>,
        sig: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, TlsError> {
        self.system.verify_tls12_signature(msg, cert, sig)
    }

    fn verify_tls13_signature(
        &self,
        msg: &[u8],
        cert: &CertificateDer<'_>,
        sig: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, TlsError> {
        self.system.verify_tls13_signature(msg, cert, sig)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.system.supported_verify_schemes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rcgen::{
        BasicConstraints, CertificateParams, ExtendedKeyUsagePurpose, IsCa, Issuer, KeyPair,
    };

    #[test]
    fn apple_untrusted_matches_only_the_final_osstatus() {
        assert!(apple_untrusted(
            "“rcgen self signed cert” certificate is not trusted: -67843"
        ));
        assert!(apple_untrusted("Нет доверия к сертификату: -67843"));
        for error in [
            "“cert: -67843” certificate revoked: -67820",
            "Trust explicitly denied: -67654",
            "Host name mismatch: -67602",
            "Unknown error: -678430",
            "Unknown error",
        ] {
            assert!(!apple_untrusted(error));
        }
    }

    #[test]
    fn ordinary_https_uses_platform_root_and_hostname_validation() {
        let mut ca_params = CertificateParams::default();
        ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        ca_params
            .distinguished_name
            .push(rcgen::DnType::CommonName, "Test root");
        let key = KeyPair::generate().unwrap();
        let root = ca_params.self_signed(&key).unwrap();
        let signer = Issuer::new(ca_params, key);
        let mut params = CertificateParams::new(vec!["local.example".to_owned()]).unwrap();
        params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
        params.not_before = rcgen::date_time_ymd(2026, 1, 1);
        params.not_after = rcgen::date_time_ymd(2026, 3, 1);
        let leaf = params
            .signed_by(&KeyPair::generate().unwrap(), &signer)
            .unwrap();
        let system = rustls_platform_verifier::Verifier::new_with_extra_roots(
            [root.der().clone()],
            Arc::new(rustls::crypto::aws_lc_rs::default_provider()),
        )
        .unwrap();
        let verifier = Verifier { system, pin: None };
        let check = |host: &'static str| {
            verifier.verify_server_cert(
                leaf.der(),
                &[],
                &ServerName::try_from(host).unwrap(),
                &[],
                UnixTime::since_unix_epoch(std::time::Duration::from_secs(1_769_904_000)),
            )
        };
        check("local.example").unwrap();
        assert!(candidate(&check("other.example").unwrap_err()).is_none());
    }
}
