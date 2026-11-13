use std::time::Duration;

use comms_domain::{ContentBlock, ConversationKind, Inline, PageCursor, RemoteId};
use comms_provider_api::{
    Capability, ConversationClass, MessagingProvider, OutgoingMessage, PageRequest, ProviderError,
};
use serde_json::json;
use wiremock::matchers::{body_string_contains, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::{SlackProvider, looks_like_token};

const TOKEN: &str = "xoxp-test-token-123";

async fn setup() -> (MockServer, SlackProvider) {
    let server = MockServer::start().await;
    let provider = SlackProvider::with_base_url(TOKEN, &format!("{}/api", server.uri())).unwrap();
    (server, provider)
}

async fn answer(server: &MockServer, api_method: &str, body: serde_json::Value) {
    Mock::given(method("POST"))
        .and(path(format!("/api/{api_method}")))
        .and(header("authorization", format!("Bearer {TOKEN}").as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .mount(server)
        .await;
}

async fn user(server: &MockServer, id: &str, display: &str) {
    Mock::given(method("POST"))
        .and(path("/api/users.info"))
        .and(body_string_contains(format!("user={id}").as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "ok": true,
            "user": {"name": id.to_lowercase(), "profile": {"display_name": display}}
        })))
        .mount(server)
        .await;
}

#[test]
fn token_shape_check() {
    assert!(looks_like_token("xoxp-1234-abcdef"));
    assert!(!looks_like_token("hello world"));
    assert!(!looks_like_token("xoxp"));
    assert!(!looks_like_token(""));
}

#[tokio::test]
async fn debug_output_never_shows_the_token() {
    let (_server, provider) = setup().await;
    assert!(!format!("{:?}", provider.client).contains(TOKEN));
}

#[tokio::test]
async fn rejects_plain_http_to_a_remote_host() {
    let err = SlackProvider::with_base_url(TOKEN, "http://slack.example/api")
        .map(|_| ())
        .unwrap_err();
    assert!(matches!(err, ProviderError::InvalidResponse(_)));
}

#[tokio::test]
async fn current_user_comes_from_auth_test_and_users_info() {
    let (server, p) = setup().await;
    answer(
        &server,
        "auth.test",
        json!({"ok": true, "user_id": "U1", "user": "alice"}),
    )
    .await;
    user(&server, "U1", "Alice A.").await;
    let me = p.current_user().await.unwrap();
    assert_eq!(me.remote_id.as_str(), "U1");
    assert_eq!(me.display_name, "Alice A.");
}

#[tokio::test]
async fn lists_chats_with_resolved_names_and_a_cursor() {
    let (server, p) = setup().await;
    Mock::given(method("POST"))
        .and(path("/api/conversations.list"))
        .and(body_string_contains("types=im%2Cmpim"))
        .and(body_string_contains("cursor=c1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "ok": true,
            "channels": [
                {"id": "D1", "is_im": true, "user": "U2"},
                {"id": "G1", "is_mpim": true, "name": "mpdm-alice--bob--carol-1"}
            ],
            "response_metadata": {"next_cursor": "c2"}
        })))
        .mount(&server)
        .await;
    user(&server, "U2", "Bob").await;

    let page = p
        .list_conversations(
            ConversationClass::Chats,
            PageRequest {
                cursor: Some(PageCursor::new("c1")),
                limit: 50,
            },
        )
        .await
        .unwrap();
    assert_eq!(page.items.len(), 2);
    assert_eq!(page.items[0].kind, ConversationKind::Direct);
    assert_eq!(page.items[0].title, "Bob");
    assert_eq!(page.items[1].kind, ConversationKind::Group);
    assert_eq!(page.items[1].title, "alice, bob, carol");
    assert_eq!(page.next.unwrap().as_str(), "c2");
}

#[tokio::test]
async fn lists_channels_and_an_empty_cursor_ends_paging() {
    let (server, p) = setup().await;
    // Member-only is the default, so channels come from users.conversations.
    Mock::given(method("POST"))
        .and(path("/api/users.conversations"))
        .and(body_string_contains(
            "types=public_channel%2Cprivate_channel",
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "ok": true,
            "channels": [{"id": "C1", "name": "general"}],
            "response_metadata": {"next_cursor": ""}
        })))
        .mount(&server)
        .await;
    let page = p
        .list_conversations(ConversationClass::Channels, PageRequest::first(0))
        .await
        .unwrap();
    assert_eq!(page.items[0].title, "#general");
    assert_eq!(page.items[0].kind, ConversationKind::Channel);
    assert!(page.next.is_none());
}

#[tokio::test]
async fn maps_messages_newest_first_with_mentions_edits_files_and_threads() {
    let (server, p) = setup().await;
    answer(
        &server,
        "conversations.history",
        json!({
            "ok": true,
            "messages": [
                {"ts": "1700000002.000000", "user": "U1", "text": "hey <@U2>, see <https://x.example|this>",
                 "edited": {"user": "U1", "ts": "1700000003.000000"},
                 "files": [{"name": "plan.pdf", "mimetype": "application/pdf", "size": 2048,
                            "url_private_download": "https://files.slack.com/files-pri/T-F/download/plan.pdf",
                            "thumb_480": "https://files.slack.com/files-tmb/T-F/plan_480.png"}]},
                {"ts": "1700000001.000000", "user": "U2", "text": "reply",
                 "thread_ts": "1700000000.000000"},
                {"ts": "1700000000.000000", "user": "U1", "text": "joined", "subtype": "channel_join"},
                {"ts": "1700000000.5", "bot_id": "B1", "username": "ci", "text": "built",
                 "subtype": "bot_message"}
            ],
            "has_more": false
        }),
    )
    .await;
    user(&server, "U1", "Alice").await;
    user(&server, "U2", "Bob").await;

    let page = p
        .get_messages(&RemoteId::new("C1"), PageRequest::first(20))
        .await
        .unwrap();
    assert!(page.next.is_none());
    let m = &page.items;
    assert_eq!(m.len(), 4);

    assert_eq!(m[0].sender.display_name, "Alice");
    assert_eq!(m[0].remote_id.as_str(), "1700000002.000000");
    assert!(m[0].edited_at.is_some());
    assert!(matches!(
        &m[0].content[0],
        ContentBlock::Paragraph { inlines }
            if inlines.contains(&Inline::Mention { name: "Bob".into() })
    ));
    let file = &m[0].attachments[0];
    assert_eq!(file.name, "plan.pdf");
    assert_eq!(file.mime.as_deref(), Some("application/pdf"));
    assert_eq!(file.size, Some(2048));
    assert_eq!(
        file.url.as_deref(),
        Some("https://files.slack.com/files-pri/T-F/download/plan.pdf")
    );
    assert!(file.thumb_url.as_deref().unwrap().ends_with("plan_480.png"));
    assert_eq!(
        m[1].reply_to.as_ref().unwrap().as_str(),
        "1700000000.000000"
    );
    assert!(m[2].is_system);
    assert_eq!(m[3].sender.display_name, "ci");
    assert!(!m[3].is_system);
    assert!(m[0].timestamp > m[1].timestamp);
}

#[tokio::test]
async fn send_posts_the_text_as_the_user_and_returns_the_message() {
    let (server, p) = setup().await;
    answer(
        &server,
        "auth.test",
        json!({"ok": true, "user_id": "U1", "user": "alice"}),
    )
    .await;
    user(&server, "U1", "Alice").await;
    Mock::given(method("POST"))
        .and(path("/api/chat.postMessage"))
        .and(body_string_contains("channel=C1"))
        .and(body_string_contains("text=hello+world"))
        // Posted as the user, not as the app.
        .and(body_string_contains("as_user=true"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "ok": true, "channel": "C1", "ts": "1700000005.000200",
            "message": {"ts": "1700000005.000200", "text": "hello world"}
        })))
        .expect(1)
        .mount(&server)
        .await;
    let sent = p
        .send_message(
            &RemoteId::new("C1"),
            OutgoingMessage {
                text: "hello world".into(),
            },
        )
        .await
        .unwrap();
    assert_eq!(sent.remote_id.as_str(), "1700000005.000200");
    assert_eq!(sent.sender.display_name, "Alice");
}

#[tokio::test]
async fn edit_and_delete_use_the_message_timestamp() {
    let (server, p) = setup().await;
    Mock::given(method("POST"))
        .and(path("/api/chat.update"))
        .and(body_string_contains("ts=1.5"))
        .and(body_string_contains("text=fixed"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"ok": true})))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/chat.delete"))
        .and(body_string_contains("ts=1.5"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"ok": true})))
        .expect(1)
        .mount(&server)
        .await;
    let (c, m) = (RemoteId::new("C1"), RemoteId::new("1.5"));
    p.edit_message(&c, &m, "fixed".into()).await.unwrap();
    p.delete_message(&c, &m).await.unwrap();
}

#[tokio::test]
async fn slack_error_codes_map_to_retry_safety() {
    let (server, p) = setup().await;
    let c = RemoteId::new("C1");
    let cases = [
        ("invalid_auth", ProviderError::Unauthorized, true),
        ("channel_not_found", ProviderError::NotFound, true),
        (
            "msg_too_long",
            ProviderError::BadRequest("msg_too_long".into()),
            true,
        ),
        (
            "ratelimited",
            ProviderError::RateLimited {
                retry_after: Duration::from_secs(30),
            },
            true,
        ),
        (
            "internal_error",
            ProviderError::Server {
                status: 500,
                message: "internal_error".into(),
            },
            false,
        ),
        (
            "brand_new_error",
            ProviderError::InvalidResponse("unrecognised Slack error `brand_new_error`".into()),
            false,
        ),
    ];
    for (code, expected, safe) in cases {
        server.reset().await;
        answer(&server, "chat.delete", json!({"ok": false, "error": code})).await;
        let err = p
            .delete_message(&c, &RemoteId::new("1.0"))
            .await
            .unwrap_err();
        assert_eq!(err, expected, "{code}");
        assert_eq!(err.request_not_applied(), safe, "{code}");
    }
}

#[tokio::test]
async fn missing_scope_names_the_permission_to_add() {
    let (server, p) = setup().await;
    answer(
        &server,
        "conversations.history",
        json!({"ok": false, "error": "missing_scope", "needed": "im:history", "provided": "x"}),
    )
    .await;
    let err = p
        .get_messages(&RemoteId::new("D1"), PageRequest::first(5))
        .await
        .unwrap_err();
    assert!(
        matches!(&err, ProviderError::Forbidden(m) if m.contains("im:history")),
        "{err:?}"
    );
}

#[tokio::test]
async fn http_429_is_rate_limited_with_the_retry_after_header() {
    let (server, p) = setup().await;
    Mock::given(method("POST"))
        .and(path("/api/conversations.history"))
        .respond_with(ResponseTemplate::new(429).insert_header("Retry-After", "60"))
        .expect(1) // not retried behind the engine's back
        .mount(&server)
        .await;
    let err = p
        .get_messages(&RemoteId::new("C1"), PageRequest::first(5))
        .await
        .unwrap_err();
    assert_eq!(
        err,
        ProviderError::RateLimited {
            retry_after: Duration::from_secs(60)
        }
    );
}

#[tokio::test]
async fn a_5xx_on_send_is_ambiguous_and_never_retried() {
    let (server, p) = setup().await;
    answer(
        &server,
        "auth.test",
        json!({"ok": true, "user_id": "U1", "user": "alice"}),
    )
    .await;
    user(&server, "U1", "Alice").await;
    Mock::given(method("POST"))
        .and(path("/api/chat.postMessage"))
        .respond_with(ResponseTemplate::new(502))
        .expect(1)
        .mount(&server)
        .await;
    let err = p
        .send_message(&RemoteId::new("C1"), OutgoingMessage { text: "x".into() })
        .await
        .unwrap_err();
    assert!(matches!(err, ProviderError::Server { status: 502, .. }));
    assert!(!err.request_not_applied());
}

#[tokio::test]
async fn unsupported_operations_say_so() {
    let (_server, p) = setup().await;
    assert!(matches!(
        p.search_messages("q", PageRequest::first(5)).await,
        Err(ProviderError::Unsupported(Capability::Search))
    ));
    let caps = p.capabilities();
    assert!(caps.channels && caps.direct_messages && caps.edit_messages);
    assert!(!caps.realtime_events && !caps.search);
}

#[tokio::test]
async fn workspace_name_and_icon_come_from_team_info_without_the_token_on_the_download() {
    let (server, provider) = setup().await;
    answer(
        &server,
        "team.info",
        json!({"ok": true, "team": {"name": "Lab", "icon": {
            "image_default": false,
            "image_132": format!("{}/icon.png", server.uri())
        }}}),
    )
    .await;
    Mock::given(method("GET"))
        .and(path("/icon.png"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(vec![1u8, 2, 3]))
        .mount(&server)
        .await;

    let ws = provider.workspace().await.unwrap();
    assert_eq!(ws.name, "Lab");
    assert_eq!(ws.icon, Some(vec![1, 2, 3]));

    let requests = server.received_requests().await.unwrap();
    let download = requests
        .iter()
        .find(|r| r.url.path() == "/icon.png")
        .unwrap();
    assert!(download.headers.get("authorization").is_none());
}

#[tokio::test]
async fn the_default_icon_and_a_failed_download_leave_just_the_name() {
    let (server, provider) = setup().await;
    answer(
        &server,
        "team.info",
        json!({"ok": true, "team": {"name": "Lab", "icon": {
            "image_default": true, "image_132": "https://example.invalid/x.png"
        }}}),
    )
    .await;
    let ws = provider.workspace().await.unwrap();
    assert_eq!((ws.name.as_str(), ws.icon.is_none()), ("Lab", true));

    let (server, provider) = setup().await;
    answer(
        &server,
        "team.info",
        json!({"ok": true, "team": {"name": "Lab", "icon": {
            "image_132": format!("{}/gone.png", server.uri())
        }}}),
    )
    .await;
    Mock::given(method("GET"))
        .and(path("/gone.png"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;
    let ws = provider.workspace().await.unwrap();
    assert!(ws.icon.is_none() && ws.name == "Lab");
}

#[tokio::test]
async fn team_info_without_the_scope_says_which_one_is_missing() {
    let (server, provider) = setup().await;
    answer(
        &server,
        "team.info",
        json!({"ok": false, "error": "missing_scope", "needed": "team:read"}),
    )
    .await;
    let err = provider.workspace().await.unwrap_err();
    assert!(err.to_string().contains("team:read"), "{err}");
}

#[tokio::test]
async fn channels_come_from_users_conversations_unless_all_are_wanted() {
    let (server, provider) = setup().await;
    answer(
        &server,
        "users.conversations",
        json!({"ok": true, "channels": [{"id": "C1", "name": "joined"}]}),
    )
    .await;
    answer(
        &server,
        "conversations.list",
        json!({"ok": true, "channels": [{"id": "C1", "name": "joined"}, {"id": "C2", "name": "other"}]}),
    )
    .await;
    let page = provider
        .list_conversations(ConversationClass::Channels, PageRequest::first(0))
        .await
        .unwrap();
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].title, "#joined");

    let all = SlackProvider::with_base_url(TOKEN, &format!("{}/api", server.uri()))
        .unwrap()
        .member_only(false);
    let page = all
        .list_conversations(ConversationClass::Channels, PageRequest::first(0))
        .await
        .unwrap();
    assert_eq!(page.items.len(), 2);
}

#[tokio::test]
async fn chats_carry_the_time_of_their_latest_message_and_it_is_cached() {
    let (server, provider) = setup().await;
    answer(
        &server,
        "conversations.list",
        json!({"ok": true, "channels": [
            {"id": "D1", "is_im": true, "user": "U1"},
            {"id": "D2", "is_im": true, "user": "U2"}
        ]}),
    )
    .await;
    user(&server, "U1", "Ada").await;
    user(&server, "U2", "Bob").await;
    for (chan, ts) in [("D1", "1700000000.000100"), ("D2", "1700009999.000100")] {
        Mock::given(method("POST"))
            .and(path("/api/conversations.history"))
            .and(body_string_contains(format!("channel={chan}").as_str()))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "ok": true, "messages": [{"ts": ts, "user": "U1", "text": "hi"}]
            })))
            .mount(&server)
            .await;
    }
    let list = || async {
        provider
            .list_conversations(ConversationClass::Chats, PageRequest::first(0))
            .await
            .unwrap()
            .items
    };
    let items = list().await;
    let at = |id: &str| {
        items
            .iter()
            .find(|c| c.remote_id.as_str() == id)
            .unwrap()
            .last_activity
            .unwrap()
    };
    assert!(at("D2") > at("D1"));

    let _ = list().await;
    let history_calls = server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.url.path() == "/api/conversations.history")
        .count();
    assert_eq!(history_calls, 2, "a second listing must use the cache");
}

#[test]
fn the_authorize_link_carries_pkce_and_the_user_scopes_but_no_secret() {
    let url = crate::oauth::authorize_url("111.222", "http://localhost:8765/callback", "st", "ch");
    let parsed = url::Url::parse(&url).unwrap();
    let q: std::collections::HashMap<_, _> = parsed.query_pairs().into_owned().collect();
    assert_eq!(q["client_id"], "111.222");
    assert_eq!(q["code_challenge"], "ch");
    assert_eq!(q["code_challenge_method"], "S256");
    assert_eq!(q["state"], "st");
    assert_eq!(q["redirect_uri"], "http://localhost:8765/callback");
    assert!(q["user_scope"].contains("chat:write") && q["user_scope"].contains("team:read"));
    assert!(!q.contains_key("client_secret") && !q.contains_key("scope"));
}

#[tokio::test]
async fn a_code_is_exchanged_for_the_user_token_without_a_client_secret() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/oauth.v2.access"))
        .and(body_string_contains("code=abc"))
        .and(body_string_contains("code_verifier=ver"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "ok": true,
            "authed_user": {"id": "U1", "access_token": "xoxp-user-token-123", "token_type": "user"}
        })))
        .mount(&server)
        .await;
    let token = crate::oauth::exchange_code(
        &format!("{}/api", server.uri()),
        "111.222",
        "abc",
        "http://localhost:8765/callback",
        "ver",
    )
    .await
    .unwrap();
    assert_eq!(token, "xoxp-user-token-123");
    let body =
        String::from_utf8(server.received_requests().await.unwrap()[0].body.clone()).unwrap();
    assert!(!body.contains("client_secret"), "{body}");
}

#[tokio::test]
async fn a_refused_code_or_a_bot_only_answer_is_an_error() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/oauth.v2.access"))
        .and(body_string_contains("code=bad"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"ok": false, "error": "invalid_code"})),
        )
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/oauth.v2.access"))
        .and(body_string_contains("code=bot"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"ok": true, "access_token": "xoxb-1234567890", "authed_user": {"id": "U1"}}),
        ))
        .mount(&server)
        .await;
    let base = format!("{}/api", server.uri());
    let r = "http://localhost:8765/callback";
    let err = crate::oauth::exchange_code(&base, "1.2", "bad", r, "v")
        .await
        .unwrap_err();
    assert!(err.to_string().contains("invalid_code"), "{err}");
    let err = crate::oauth::exchange_code(&base, "1.2", "bot", r, "v")
        .await
        .unwrap_err();
    assert!(matches!(err, ProviderError::InvalidResponse(_)), "{err}");
}

#[tokio::test]
async fn a_reply_is_posted_into_the_thread_and_comes_back_as_a_reply() {
    let (server, p) = setup().await;
    answer(
        &server,
        "auth.test",
        json!({"ok": true, "user_id": "U1", "user": "alice"}),
    )
    .await;
    user(&server, "U1", "Alice").await;
    Mock::given(method("POST"))
        .and(path("/api/chat.postMessage"))
        .and(body_string_contains("thread_ts=1700000000.000100"))
        .and(body_string_contains("as_user=true"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "ok": true, "channel": "C1", "ts": "1700000009.000300"
        })))
        .expect(1)
        .mount(&server)
        .await;
    let root = RemoteId::new("1700000000.000100");
    let sent = p
        .send_reply(
            &RemoteId::new("C1"),
            &root,
            OutgoingMessage { text: "yes".into() },
        )
        .await
        .unwrap();
    assert_eq!(sent.reply_to.as_ref(), Some(&root));
}

#[tokio::test]
async fn plain_messages_carry_no_thread_timestamp() {
    let (server, p) = setup().await;
    answer(
        &server,
        "auth.test",
        json!({"ok": true, "user_id": "U1", "user": "alice"}),
    )
    .await;
    user(&server, "U1", "Alice").await;
    Mock::given(method("POST"))
        .and(path("/api/chat.postMessage"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "ok": true, "channel": "C1", "ts": "1700000009.000300"
        })))
        .mount(&server)
        .await;
    let sent = p
        .send_message(&RemoteId::new("C1"), OutgoingMessage { text: "hi".into() })
        .await
        .unwrap();
    assert!(sent.reply_to.is_none());
    let bodies: Vec<String> = server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.url.path().ends_with("chat.postMessage"))
        .map(|r| String::from_utf8_lossy(&r.body).into_owned())
        .collect();
    assert!(
        bodies.iter().all(|b| !b.contains("thread_ts")),
        "{bodies:?}"
    );
}

#[tokio::test]
async fn get_thread_reads_replies_page_by_page() {
    let (server, p) = setup().await;
    user(&server, "U1", "Alice").await;
    let msg = |ts: &str, thread: &str, text: &str| json!({"ts": ts, "user": "U1", "text": text, "thread_ts": thread});
    Mock::given(method("POST"))
        .and(path("/api/conversations.replies"))
        .and(body_string_contains("ts=1.0"))
        .and(body_string_contains("channel=C1"))
        .and(wiremock::matchers::body_string(
            "channel=C1&ts=1.0&limit=200",
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "ok": true,
            "messages": [msg("1.0", "1.0", "root"), msg("2.0", "1.0", "first")],
            "response_metadata": {"next_cursor": "NEXT"}
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/conversations.replies"))
        .and(body_string_contains("cursor=NEXT"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "ok": true,
            "messages": [msg("3.0", "1.0", "second")],
            "response_metadata": {"next_cursor": ""}
        })))
        .expect(1)
        .mount(&server)
        .await;
    let got = p
        .get_thread(&RemoteId::new("C1"), &RemoteId::new("1.0"))
        .await
        .unwrap();
    let ids: Vec<&str> = got.iter().map(|m| m.remote_id.as_str()).collect();
    assert_eq!(ids, ["1.0", "2.0", "3.0"]);
    assert!(got[0].reply_to.is_none(), "the root is not a reply");
    assert!(
        got[1..]
            .iter()
            .all(|m| m.reply_to.as_ref().map(RemoteId::as_str) == Some("1.0"))
    );
}

#[tokio::test]
async fn files_download_with_the_token_only_from_the_files_host_and_within_the_limit() {
    let (server, p) = setup().await;
    Mock::given(method("GET"))
        .and(path("/files-pri/T/doc.txt"))
        .and(header("authorization", format!("Bearer {TOKEN}").as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(b"hello file".to_vec()))
        .mount(&server)
        .await;
    let url = format!("{}/files-pri/T/doc.txt", server.uri());
    assert_eq!(p.download_file(&url, 100).await.unwrap(), b"hello file");
    // Over the limit: refused, nothing kept.
    assert!(matches!(
        p.download_file(&url, 4).await,
        Err(ProviderError::InvalidResponse(m)) if m.contains("too large")
    ));
    // Another host never receives the token, even on a look-alike port.
    for bad in [
        "https://evil.example/files-pri/T/doc.txt",
        "https://files.slack.com.evil.example/x",
        "http://files.slack.com/x",
        "https://user:pw@files.slack.com/x",
        "file:///etc/passwd",
    ] {
        assert!(
            matches!(
                p.download_file(bad, 100).await,
                Err(ProviderError::InvalidResponse(_))
            ),
            "{bad}"
        );
    }
    // Nothing was sent anywhere but the mock files host.
    let seen = server.received_requests().await.unwrap();
    assert!(seen.iter().all(|r| r.url.path().starts_with("/files-pri")));
}

#[tokio::test]
async fn a_redirect_from_the_files_host_is_not_followed() {
    let (server, p) = setup().await;
    Mock::given(method("GET"))
        .and(path("/files-pri/T/go"))
        .respond_with(
            ResponseTemplate::new(302).insert_header("location", "https://evil.example/steal"),
        )
        .mount(&server)
        .await;
    let url = format!("{}/files-pri/T/go", server.uri());
    assert!(p.download_file(&url, 100).await.is_err());
}
