use super::*;
use aircode_ai::TrustRequest;

impl Workspace {
    pub(super) fn connection_client(cx: &mut Context<Self>) -> Arc<AiClient> {
        let (client, mut prompts) =
            AiClient::with_trust_prompts().expect("failed to initialize HTTP client");
        cx.spawn(async move |this, cx| {
            while let Some(prompt) = prompts.recv().await {
                let finished = prompt.finished();
                if finished.is_cancelled() {
                    continue;
                }
                if this
                    .update(cx, |ws, cx| {
                        ws.pending_trust = Some(prompt);
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
                // Stops, tab changes and dropped background completions must not
                // leave an orphaned permission dialog blocking the editor.
                finished.cancelled().await;
                if this
                    .update(cx, |ws, cx| {
                        if ws.pending_trust.take().is_some() {
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        Arc::new(client)
    }

    pub(super) fn respond_trust(&mut self, allow: bool, cx: &mut Context<Self>) {
        if let Some(prompt) = self.pending_trust.take() {
            prompt.respond(allow);
            cx.notify();
        }
    }

    pub(super) fn trust_panel(
        &self,
        request: &TrustRequest,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (title, warning, allow) = if request.sha256.is_some() {
            ("trust_https", "trust_https_warning", "trust_allow_https")
        } else {
            ("trust_http", "trust_http_warning", "trust_allow_http")
        };
        // URL origins are ASCII (including punycode). Keep the entire host
        // visible, including the final labels and port of long hostnames.
        let origin = request
            .origin
            .as_bytes()
            .chunks(36)
            .map(|part| String::from_utf8_lossy(part).into_owned())
            .collect::<Vec<_>>()
            .join("\n");
        let fingerprint = request.sha256.as_ref().map(|hash| {
            hash.split(':')
                .collect::<Vec<_>>()
                .chunks(16)
                .map(|row| row.join(":"))
                .collect::<Vec<_>>()
                .join("\n")
        });
        div()
            .id("api-trust-shield")
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .p_3()
            .bg(gpui::rgba(0x00000080))
            .child(
                div()
                    .id("api-trust")
                    .debug_selector(|| "api-trust".to_string())
                    .flex()
                    .flex_col()
                    .w_full()
                    .max_w(px(500.0))
                    .max_h_full()
                    .gap_3()
                    .p_4()
                    .rounded_xl()
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.surface)
                    .shadow_lg()
                    .child(
                        div()
                            .flex_none()
                            .font_weight(FontWeight::SEMIBOLD)
                            .whitespace_normal()
                            .child(self.tr(title)),
                    )
                    .child(
                        div()
                            .id("api-trust-details")
                            .flex()
                            .flex_col()
                            .min_h(px(0.0))
                            .gap_3()
                            .overflow_y_scroll()
                            .text_sm()
                            .whitespace_normal()
                            .child(
                                div()
                                    .flex_none()
                                    .font_family(editor_font())
                                    .text_color(theme.yellow)
                                    .child(origin),
                            )
                            .child(div().flex_none().child(self.tr(warning)))
                            .when_some(fingerprint, |body, hash| {
                                body.child(
                                    div()
                                        .flex_none()
                                        .rounded_md()
                                        .p_2()
                                        .bg(theme.raised)
                                        .font_family(editor_font())
                                        .text_xs()
                                        .child(hash),
                                )
                            })
                            .child(
                                div()
                                    .flex_none()
                                    .text_xs()
                                    .text_color(theme.muted)
                                    .child(self.tr("trust_scope")),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .flex_wrap()
                            .justify_end()
                            .gap_2()
                            .child(
                                action_button(self.tr("trust_deny"), "trust-deny", true, theme)
                                    .on_click(
                                        cx.listener(|ws, _, _, cx| ws.respond_trust(false, cx)),
                                    ),
                            )
                            .child(
                                action_button(self.tr(allow), "trust-allow", false, theme)
                                    .on_click(
                                        cx.listener(|ws, _, _, cx| ws.respond_trust(true, cx)),
                                    ),
                            ),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{AvailableSpace, size};
    use std::{
        net::TcpListener,
        time::{Duration, Instant},
    };

    #[gpui::test]
    fn connection_permission_blocks_until_choice_and_closes_on_cancel(
        cx: &mut gpui::TestAppContext,
    ) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let (view, cx) = cx.add_window_view(|_, cx| Workspace::new_for_testing(cx));
        cx.simulate_resize(size(px(960.0), px(640.0)));
        let wait_for = |cx: &mut gpui::VisualTestContext, visible: bool| {
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                cx.run_until_parked();
                if cx.update(|_, app| view.read(app).pending_trust.is_some()) == visible {
                    break;
                }
                assert!(
                    Instant::now() < deadline,
                    "permission dialog visibility did not change"
                );
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        for (language, action) in [
            (Language::Russian, None),
            (Language::Russian, Some("escape")),
            (Language::English, Some("trust-deny")),
            (Language::Russian, Some("trust-allow")),
        ] {
            let cancel = CancellationToken::new();
            let request = view.update(cx, |ws, cx| {
                ws.set_language(language, cx);
                ws.client.clear_trust();
                let client = ws.client.clone();
                let mut config = ProviderConfig::new(ProviderKind::OpenAiCompatible);
                config.base_url = format!("{origin}/v1");
                config.model = "local".into();
                let stop = cancel.clone();
                ws.runtime.spawn(async move {
                    let (events, _) = mpsc::unbounded_channel();
                    let key = ApiKey::new("mock-loopback".into()).unwrap();
                    client
                        .stream_chat(&config, &key, &[ChatMessage::user("hi")], stop, events)
                        .await
                })
            });
            wait_for(cx, true);
            cx.draw(
                point(px(0.0), px(0.0)),
                size(
                    AvailableSpace::Definite(px(960.0)),
                    AvailableSpace::Definite(px(640.0)),
                ),
                |_, _| view.clone().into_any_element(),
            );
            let panel = cx.debug_bounds("api-trust").unwrap();
            for selector in ["trust-deny", "trust-allow"] {
                let bounds = cx.debug_bounds(selector).unwrap();
                assert!(bounds.left() >= panel.left() && bounds.right() <= panel.right());
                assert!(bounds.bottom() <= panel.bottom() && bounds.bottom() <= px(640.0));
            }
            assert_eq!(
                listener.accept().unwrap_err().kind(),
                std::io::ErrorKind::WouldBlock
            );
            if action == Some("escape") {
                cx.update(|window, app| window.focus(&view.read(app).focus_handle));
                cx.simulate_keystrokes("escape");
            } else if let Some(selector) = action {
                let center = cx.debug_bounds(selector).unwrap().center();
                cx.simulate_click(center, gpui::Modifiers::default());
            } else {
                cancel.cancel();
            }
            wait_for(cx, false);
            if action == Some("trust-allow") {
                let deadline = Instant::now() + Duration::from_secs(5);
                let _connection = loop {
                    if let Ok(connection) = listener.accept() {
                        break connection;
                    }
                    assert!(Instant::now() < deadline, "approved request was never sent");
                    std::thread::sleep(Duration::from_millis(5));
                };
                cancel.cancel();
            }
            let result = view.update(cx, |ws, _| ws.runtime.block_on(request).unwrap());
            if matches!(action, Some("trust-deny" | "escape")) {
                assert!(matches!(result, Err(aircode_ai::AiError::TrustDenied)));
            } else {
                assert!(matches!(result, Err(aircode_ai::AiError::Cancelled)));
            }
        }
    }
}
