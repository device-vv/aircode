use std::{net::SocketAddr, sync::Arc};

use super::tests::{key, read_request};
use super::*;
use crate::{ProviderKind, TrustRequest};
use tokio::{
    io::AsyncWriteExt,
    net::{TcpListener, TcpStream},
    time::timeout,
};

type AgentTask = tokio::task::JoinHandle<Result<(), AiError>>;
type TrustReceiver = mpsc::UnboundedReceiver<TrustRequest>;

const MODEL: &str = "local";
const MODELS: &str = r#"{"data":[{"id":"local","context_length":8192}]}"#;
const STREAM: &str = "data: {\"choices\":[{\"delta\":{\"content\":\"ok\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";

fn config(address: SocketAddr, auto: bool) -> ProviderConfig {
    ProviderConfig {
        kind: ProviderKind::OpenAiCompatible,
        base_url: format!("http://{address}/v1"),
        model: MODEL.into(),
        context_window_tokens: if auto { 0 } else { 8192 },
        ..ProviderConfig::default()
    }
}

fn ok(content_type: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

async fn bounded<F: std::future::Future>(future: F) -> F::Output {
    timeout(Duration::from_secs(2), future)
        .await
        .expect("test operation timed out")
}

async fn accept(listener: &TcpListener) -> (TcpStream, String) {
    let (mut socket, _) = bounded(listener.accept()).await.unwrap();
    let request = bounded(read_request(&mut socket)).await;
    (socket, request)
}

async fn serve(listener: &TcpListener, content_type: &str, body: &str) -> String {
    let (mut socket, request) = accept(listener).await;
    let response = ok(content_type, body);
    socket.write_all(response.as_bytes()).await.unwrap();
    request
}

async fn prompt(trust: &mut TrustReceiver) -> TrustRequest {
    bounded(trust.recv()).await.expect("trust channel closed")
}

async fn assert_no_socket(listener: &TcpListener) {
    assert!(
        timeout(Duration::from_millis(150), listener.accept())
            .await
            .is_err()
    );
}

fn spawn_agent(
    client: &Arc<AiClient>,
    config: ProviderConfig,
    cancel: CancellationToken,
) -> AgentTask {
    let client = Arc::clone(client);
    tokio::spawn(async move {
        let (events, _) = mpsc::unbounded_channel();
        client
            .stream_agent(
                &config,
                &key(),
                &[ChatMessage::user("hi")],
                None,
                cancel,
                events,
            )
            .await
    })
}

async fn finish_without_prompt(task: AgentTask, trust: &mut TrustReceiver) -> Result<(), AiError> {
    bounded(async {
        tokio::select! {
            biased;
            req = trust.recv() => panic!("unexpected trust prompt: {:?}", req.map(|r| r.origin)),
            result = task => result.expect("client task panicked"),
        }
    })
    .await
}

#[tokio::test]
async fn new_without_handler_fails_closed_for_loopback_http() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let client = AiClient::new().unwrap();
    let (events, _) = mpsc::unbounded_channel();
    let config = config(address, false);
    let result = bounded(client.stream_agent(
        &config,
        &key(),
        &[ChatMessage::user("hello")],
        None,
        CancellationToken::new(),
        events,
    ))
    .await;
    assert!(result.is_err());
    assert_no_socket(&listener).await;
}

#[tokio::test]
async fn auto_agent_waits_for_approval_and_reuses_it_for_models_and_posts() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (client, mut trust) = AiClient::with_trust_prompts().unwrap();
    let client = Arc::new(client);
    let config = config(address, true);
    let task = spawn_agent(&client, config.clone(), CancellationToken::new());

    let request = prompt(&mut trust).await;
    assert_eq!(request.origin, format!("http://{address}"));
    assert_eq!(request.sha256, None);
    assert_no_socket(&listener).await;
    request.respond(true);

    assert!(
        serve(&listener, "application/json", MODELS)
            .await
            .starts_with("GET /v1/models ")
    );
    let request = serve(&listener, "text/event-stream", STREAM).await;
    assert!(request.starts_with("POST /v1/chat/completions "));
    finish_without_prompt(task, &mut trust).await.unwrap();

    for _ in 0..2 {
        let task = spawn_agent(&client, config.clone(), CancellationToken::new());
        let request = serve(&listener, "text/event-stream", STREAM).await;
        assert!(request.starts_with("POST /v1/chat/completions "));
        finish_without_prompt(task, &mut trust).await.unwrap();
    }
}

#[tokio::test]
async fn rejected_approval_does_not_connect() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (client, mut trust) = AiClient::with_trust_prompts().unwrap();
    let client = Arc::new(client);
    let task = spawn_agent(&client, config(address, true), CancellationToken::new());
    let request = prompt(&mut trust).await;
    assert_eq!(request.origin, format!("http://{address}"));
    request.respond(false);
    assert!(bounded(task).await.unwrap().is_err());
    assert_no_socket(&listener).await;
}

#[tokio::test]
async fn cancelled_approval_does_not_connect() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (client, mut trust) = AiClient::with_trust_prompts().unwrap();
    let client = Arc::new(client);
    let cancel = CancellationToken::new();
    let task = spawn_agent(&client, config(address, false), cancel.clone());
    let request = prompt(&mut trust).await;
    assert_eq!(request.origin, format!("http://{address}"));
    cancel.cancel();
    let result = bounded(task).await.unwrap();
    drop(request);
    assert!(result.is_err());
    assert_no_socket(&listener).await;
}

#[tokio::test]
async fn simultaneous_completion_and_agent_share_one_decision_until_reset() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let config = config(listener.local_addr().unwrap(), false);
    let (client, mut prompts) = AiClient::with_trust_prompts().unwrap();
    let client = Arc::new(client);
    let agent = spawn_agent(&client, config.clone(), CancellationToken::new());
    let completion = tokio::spawn({
        let client = client.clone();
        let config = config.clone();
        async move {
            crate::request_completion(
                &client,
                &config,
                &key(),
                &[ChatMessage::user("complete")],
                CancellationToken::new(),
            )
            .await
            .map(|_| ())
        }
    });
    prompt(&mut prompts).await.respond(false);
    let again = spawn_agent(&client, config.clone(), CancellationToken::new());
    for task in [agent, completion, again] {
        assert!(matches!(
            finish_without_prompt(task, &mut prompts).await,
            Err(AiError::TrustDenied)
        ));
    }
    client.clear_trust();
    let task = spawn_agent(&client, config.clone(), CancellationToken::new());
    let stale = prompt(&mut prompts).await;
    client.clear_trust();
    stale.respond(true);
    assert!(matches!(
        bounded(task).await.unwrap(),
        Err(AiError::Cancelled)
    ));
    assert_no_socket(&listener).await;
    let next = spawn_agent(&client, config, CancellationToken::new());
    prompt(&mut prompts).await.respond(true);
    serve(&listener, "text/event-stream", STREAM).await;
    finish_without_prompt(next, &mut prompts).await.unwrap();
}

#[tokio::test]
async fn new_port_requires_a_new_approval() {
    let first = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let second = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let first_address = first.local_addr().unwrap();
    let second_address = second.local_addr().unwrap();
    let (client, mut trust) = AiClient::with_trust_prompts().unwrap();
    let client = Arc::new(client);
    let task = spawn_agent(
        &client,
        config(first_address, false),
        CancellationToken::new(),
    );
    let request = prompt(&mut trust).await;
    assert_eq!(request.origin, format!("http://{first_address}"));
    request.respond(true);
    serve(&first, "text/event-stream", STREAM).await;
    finish_without_prompt(task, &mut trust).await.unwrap();

    let task = spawn_agent(
        &client,
        config(second_address, false),
        CancellationToken::new(),
    );
    let request = prompt(&mut trust).await;
    assert_eq!(request.origin, format!("http://{second_address}"));
    assert_no_socket(&second).await;
    request.respond(true);
    serve(&second, "text/event-stream", STREAM).await;
    finish_without_prompt(task, &mut trust).await.unwrap();
}

#[tokio::test]
async fn loopback_307_redirect_is_not_followed() {
    let origin = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let target = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin_address = origin.local_addr().unwrap();
    let target_address = target.local_addr().unwrap();
    let (client, mut trust) = AiClient::with_trust_prompts().unwrap();
    let client = Arc::new(client);
    let task = spawn_agent(
        &client,
        config(origin_address, false),
        CancellationToken::new(),
    );
    let request = prompt(&mut trust).await;
    assert_eq!(request.origin, format!("http://{origin_address}"));
    request.respond(true);
    let (mut socket, request) = accept(&origin).await;
    assert!(request.starts_with("POST /v1/chat/completions "));
    let redirect = format!(
        "HTTP/1.1 307 Temporary Redirect\r\nLocation: http://{target_address}/v1/chat/completions\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    );
    socket.write_all(redirect.as_bytes()).await.unwrap();
    drop(socket);
    assert!(finish_without_prompt(task, &mut trust).await.is_err());
    assert_no_socket(&target).await;
}
