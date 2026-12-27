//! Token refresh against a local relay, with a real database.
//!
//! Codex spends its refresh token on every use, so each test asks one question:
//! is the newest token the one that ends up stored?

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use router_db::Db;
use router_db::repos::connections;
use router_sse::credentials::Credentials;
use router_sse::executors::get_executor;
use router_sse::executors::http::ProxyOptions;
use router_sse::services::auth::mark_account_unavailable;
use router_sse::services::token_refresh::{
    refresh_and_save, refresh_rejected, update_provider_credentials,
};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// A relay that waits `delay`, then issues `<name>-1`, `<name>-2`, … Returns the
/// proxy options that route through it and the request heads it saw.
async fn relay(name: &'static str, delay: Duration) -> (ProxyOptions, Arc<Mutex<Vec<String>>>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/relay", listener.local_addr().unwrap());
    let heads: Arc<Mutex<Vec<String>>> = Arc::default();
    let (seen, issued) = (Arc::clone(&heads), Arc::new(AtomicUsize::new(0)));
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let (seen, issued) = (Arc::clone(&seen), Arc::clone(&issued));
            tokio::spawn(async move {
                let mut raw = vec![0u8; 8192];
                let read = socket.read(&mut raw).await.unwrap();
                seen.lock()
                    .unwrap()
                    .push(String::from_utf8_lossy(&raw[..read]).to_lowercase());
                tokio::time::sleep(delay).await;
                let n = issued.fetch_add(1, Ordering::SeqCst) + 1;
                let body = json!({"access_token": format!("at-{name}-{n}"), "refresh_token": format!("{name}-{n}"), "expires_in": 3600}).to_string();
                let head = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                    body.len()
                );
                let _ = socket.write_all((head + &body).as_bytes()).await;
            });
        }
    });
    let options = ProxyOptions {
        vercel_relay_url: Some(url),
        ..Default::default()
    };
    (options, heads)
}

fn memory() -> Db {
    let db = Db::open(":memory:", 1).unwrap();
    db.with_conn(router_db::migrations::ensure_schema).unwrap();
    db
}

fn database(path: &std::path::Path) -> Db {
    let db = Db::open(path, 4).unwrap();
    db.with_conn(router_db::migrations::ensure_schema).unwrap();
    db
}

fn account(db: &Db, id: &str, refresh_token: &str) -> Credentials {
    let row = json!({
        "id": id, "provider": "codex", "authType": "oauth", "isActive": true,
        "accessToken": "at-old", "refreshToken": refresh_token,
        "providerSpecificData": {"chatgptAccountId": "acc", "proxyPoolId": "pool"},
    });
    db.write(|tx| connections::upsert(tx, &row)).unwrap();
    Credentials {
        connection_id: Some(id.into()),
        access_token: Some("at-old".into()),
        refresh_token: Some(refresh_token.into()),
        ..Default::default()
    }
}

fn stored(db: &Db, id: &str) -> Value {
    db.with_conn(|conn| connections::get_provider_connection_by_id(conn, id))
        .unwrap()
        .unwrap()
}

#[tokio::test]
async fn a_relay_gets_the_headers_it_routes_by() {
    let db = memory();
    let (proxy, heads) = relay("headers", Duration::ZERO).await;
    let credentials = account(&db, "headers", "headers-0");
    let outcome = refresh_and_save(&db, "codex", &credentials, &proxy, true).await;
    assert!(outcome.patch.is_some());
    assert_eq!(stored(&db, "headers")["refreshToken"], json!("headers-1"));
    let heads = heads.lock().unwrap();
    assert!(heads[0].contains("x-relay-target: https://auth.openai.com\r\n"));
    assert!(heads[0].contains("x-relay-path: /oauth/token\r\n"));
}

#[tokio::test]
async fn a_client_that_hangs_up_does_not_lose_the_new_token() {
    let db = memory();
    let (proxy, _) = relay("hangup", Duration::from_millis(150)).await;
    let credentials = account(&db, "hangup", "hangup-0");
    let request = refresh_and_save(&db, "codex", &credentials, &proxy, true);
    assert!(
        tokio::time::timeout(Duration::from_millis(40), request)
            .await
            .is_err()
    );
    for _ in 0..40 {
        tokio::time::sleep(Duration::from_millis(50)).await;
        if stored(&db, "hangup")["refreshToken"] == json!("hangup-1") {
            return;
        }
    }
    panic!("the new token was dropped");
}

/// Two requests that both got a 401 hold the same single-use token.
#[tokio::test]
async fn parallel_rejections_spend_the_refresh_token_once() {
    let (proxy, heads) = relay("parallel", Duration::from_millis(80)).await;
    let retry = || async {
        let mut credentials = Credentials {
            connection_id: Some("c1".into()),
            refresh_token: Some("parallel-0".into()),
            ..Default::default()
        };
        let executor = get_executor("codex");
        assert!(refresh_rejected("codex", executor, &mut credentials, &proxy, |_| {}).await);
        credentials.refresh_token
    };
    let (a, b) = tokio::join!(retry(), retry());
    assert_eq!(heads.lock().unwrap().len(), 1);
    assert_eq!(
        (a.as_deref(), b.as_deref()),
        (Some("parallel-1"), Some("parallel-1"))
    );
}

/// A cooldown rewrites the whole account row, so it must not run on a copy that
/// is older than a token another request just stored.
#[test]
fn a_cooldown_never_restores_an_old_token() {
    let dir = tempfile::tempdir().unwrap();
    let db = database(&dir.path().join("data.sqlite"));
    account(&db, "c1", "rt-0");
    let cooling = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let worker = std::thread::spawn({
        let (db, cooling) = (db.clone(), Arc::clone(&cooling));
        move || {
            while cooling.load(Ordering::SeqCst) {
                mark_account_unavailable(&db, "c1", 429, "busy", Some("codex"), Some("m"), None);
            }
        }
    });
    for n in 1..=150 {
        let token = format!("rt-{n}");
        assert!(update_provider_credentials(
            &db,
            "c1",
            &json!({"accessToken": "a", "refreshToken": token})
        ));
        std::thread::sleep(Duration::from_millis(1));
        assert_eq!(stored(&db, "c1")["refreshToken"], json!(token));
    }
    cooling.store(false, Ordering::SeqCst);
    worker.join().unwrap();
}

/// A request carries the proxy its pool resolved to. That copy is not the
/// account's own setting.
#[test]
fn a_refresh_does_not_save_the_pool_address_on_the_account() {
    let db = memory();
    account(&db, "c1", "rt-0");
    let patch = json!({"accessToken": "a", "providerSpecificData": {
        "chatgptAccountId": "acc", "proxyPoolId": "pool", "agentKeyId": "k",
        "connectionProxyEnabled": true, "connectionProxyUrl": "http://pool:1", "vercelRelayUrl": "",
    }});
    assert!(update_provider_credentials(&db, "c1", &patch));
    assert_eq!(
        stored(&db, "c1")["providerSpecificData"],
        json!({"chatgptAccountId": "acc", "proxyPoolId": "pool", "agentKeyId": "k"})
    );
}
