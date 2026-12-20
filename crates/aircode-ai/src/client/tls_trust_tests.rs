use super::tests::{key, read_request};
use super::*;
use rcgen::{BasicConstraints, CertificateParams, IsCa, Issuer, KeyPair, date_time_ymd};
use rustls::{ServerConfig, pki_types::PrivatePkcs8KeyDer};
use sha2::{Digest, Sha256};
use std::sync::Arc;
use tokio::{io::AsyncWriteExt, net::TcpListener, time::timeout};
use tokio_rustls::TlsAcceptor;

const LIMIT: Duration = Duration::from_secs(5);

fn certificate(host: &str, expired: bool) -> (TlsAcceptor, String) {
    let mut params = CertificateParams::new(vec![host.to_owned()]).unwrap();
    if expired {
        params.not_after = date_time_ymd(2001, 1, 1);
    }
    let key = KeyPair::generate().unwrap();
    let cert = params.self_signed(&key).unwrap();
    listener_config(cert, key)
}

fn listener_config(cert: rcgen::Certificate, key: KeyPair) -> (TlsAcceptor, String) {
    let fingerprint = Sha256::digest(cert.der())
        .iter()
        .map(|byte| format!("{byte:02X}"))
        .collect::<Vec<_>>()
        .join(":");
    let config = ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(
        vec![cert.der().clone()],
        PrivatePkcs8KeyDer::from(key.serialize_der()).into(),
    )
    .unwrap();
    (TlsAcceptor::from(Arc::new(config)), fingerprint)
}

async fn connect(listener: &TcpListener, server: &TlsAcceptor) -> Option<String> {
    let (tcp, _) = timeout(LIMIT, listener.accept()).await.unwrap().unwrap();
    let mut stream = timeout(LIMIT, server.accept(tcp)).await.unwrap().ok()?;
    let request = timeout(LIMIT, read_request(&mut stream)).await.unwrap();
    stream
        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
        .await
        .unwrap();
    let _ = stream.shutdown().await;
    Some(request)
}

fn send(
    client: &Arc<AiClient>,
    listener: &TcpListener,
    post: bool,
) -> tokio::task::JoinHandle<Result<reqwest::Response, AiError>> {
    let client = client.clone();
    let url = reqwest::Url::parse(&format!(
        "https://{}/v1/{}?secret=hidden",
        listener.local_addr().unwrap(),
        if post { "chat/completions" } else { "models" }
    ))
    .unwrap();
    tokio::spawn(async move {
        let json = serde_json::json!({"query":"private"});
        client
            .transport
            .send(
                &url,
                &key(),
                post.then_some(&json),
                LIMIT,
                &CancellationToken::new(),
            )
            .await
    })
}

#[tokio::test]
async fn trust_is_bound_to_certificate_and_resettable() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (client, mut prompts) = AiClient::with_trust_prompts().unwrap();
    let client = Arc::new(client);
    let (server, fingerprint) = certificate("127.0.0.1", false);
    for allow in [false, true] {
        let mut task = send(&client, &listener, false);
        assert!(connect(&listener, &server).await.is_none());
        let prompt = tokio::select! {
            p = prompts.recv() => p.unwrap(),
            result = &mut task => panic!("missing trust prompt: {result:?}"),
        };
        assert_eq!(
            prompt.origin,
            format!("https://{}", listener.local_addr().unwrap())
        );
        assert_eq!(prompt.sha256.as_ref(), Some(&fingerprint));
        prompt.respond(allow);
        if !allow {
            assert!(matches!(
                timeout(LIMIT, task).await.unwrap().unwrap(),
                Err(AiError::TrustDenied)
            ));
            client.clear_trust();
            continue;
        }
        let request = connect(&listener, &server).await.unwrap();
        assert!(request.starts_with("GET /v1/models"));
        assert!(
            timeout(LIMIT, task)
                .await
                .unwrap()
                .unwrap()
                .unwrap()
                .status()
                .is_success()
        );
    }
    let task = send(&client, &listener, true);
    let request = connect(&listener, &server).await.unwrap();
    assert!(request.starts_with("POST /v1/chat/completions"));
    assert!(request.contains("private"));
    timeout(LIMIT, task).await.unwrap().unwrap().unwrap();
    assert!(prompts.try_recv().is_err());

    let (other, changed) = certificate("127.0.0.1", false);
    let task = send(&client, &listener, true);
    assert!(connect(&listener, &other).await.is_none());
    let p = timeout(LIMIT, prompts.recv()).await.unwrap().unwrap();
    assert_ne!(fingerprint, changed);
    assert_eq!(p.sha256, Some(changed));
    p.respond(true);
    // A second switch during approval must not send the POST.
    assert!(connect(&listener, &server).await.is_none());
    assert!(timeout(LIMIT, task).await.unwrap().unwrap().is_err());
}

#[tokio::test]
async fn issued_certificate_with_matching_issuer_name_is_not_self_signed() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (client, mut prompts) = AiClient::with_trust_prompts().unwrap();
    let client = Arc::new(client);
    // Both names use rcgen's default DN, but the signing keys are different.
    let mut issuer_params = CertificateParams::default();
    issuer_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let issuer = Issuer::new(issuer_params, KeyPair::generate().unwrap());
    let params = CertificateParams::new(vec!["127.0.0.1".to_owned()]).unwrap();
    let key = KeyPair::generate().unwrap();
    let cert = params.signed_by(&key, &issuer).unwrap();
    let (server, _) = listener_config(cert, key);
    let task = send(&client, &listener, true);
    assert!(connect(&listener, &server).await.is_none());
    assert!(timeout(LIMIT, task).await.unwrap().unwrap().is_err());
    assert!(prompts.try_recv().is_err());
}

#[tokio::test]
async fn wrong_name_and_expired_self_signed_certificates_cannot_be_approved() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (client, mut prompts) = AiClient::with_trust_prompts().unwrap();
    let client = Arc::new(client);
    for (host, expired) in [("other.invalid", false), ("127.0.0.1", true)] {
        let (server, _) = certificate(host, expired);
        let task = send(&client, &listener, true);
        assert!(connect(&listener, &server).await.is_none());
        let error = timeout(LIMIT, task).await.unwrap().unwrap().unwrap_err();
        assert!(!error.to_string().contains("hidden"));
        assert!(prompts.try_recv().is_err());
    }
}
