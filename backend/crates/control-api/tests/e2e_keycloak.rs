#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! End-to-end against a real OpenID Connect provider. Ignored by default because it starts
//! Keycloak; run it with `cargo test -p control-api --test e2e_keycloak -- --ignored`.

use std::sync::Arc;

use auth::JwtAuthenticator;
use control_api::{AppState, router};
use serde_json::Value;
use test_support::TestDb;
use test_support::keycloak::TestKeycloak;

const AUDIENCE: &str = "axtrelia-api";

async fn get_json(client: &reqwest::Client, url: &str) -> Value {
    client
        .get(url)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap()
}

/// The password grant is enabled only in the development realm, to get tokens without a browser.
async fn sign_in(client: &reqwest::Client, token_url: &str, client_id: &str) -> Value {
    client
        .post(token_url)
        .form(&[
            ("grant_type", "password"),
            ("client_id", client_id),
            ("username", "ada"),
            ("password", "ada-dev-only"),
            ("scope", "openid"),
        ])
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap()
}

#[tokio::test]
#[ignore = "starts Keycloak in Docker"]
async fn keycloak_access_tokens_sign_in_and_other_tokens_do_not() {
    let (db, keycloak) = tokio::join!(TestDb::start(), TestKeycloak::start());
    let client = reqwest::Client::new();

    // Configured exactly as the README describes: discovery gives the issuer and the JWKS.
    let discovery = get_json(
        &client,
        &format!("{}/.well-known/openid-configuration", keycloak.realm_url),
    )
    .await;
    let issuer = discovery["issuer"].as_str().unwrap();
    let token_url = discovery["token_endpoint"].as_str().unwrap();
    let jwks = get_json(&client, discovery["jwks_uri"].as_str().unwrap()).await;
    let authenticator = JwtAuthenticator::from_jwks(issuer, AUDIENCE, &jwks.to_string()).unwrap();

    // Keycloak also publishes an encryption key, which must not be able to verify anything.
    let published = jwks["keys"].as_array().unwrap();
    let signing = published.iter().filter(|k| k["use"] == "sig").count();
    assert!(published.len() > signing, "expected a non-signing key");
    assert_eq!(authenticator.key_count(), signing);

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let state = AppState::new(db.app.clone(), Arc::new(authenticator));
    tokio::spawn(async move { axum::serve(listener, router(state)).await.unwrap() });
    let me = |token: &str| {
        client
            .get(format!("{base}/api/v1/me"))
            .bearer_auth(token)
            .send()
    };

    let tokens = sign_in(&client, token_url, "axtrelia-dev-cli").await;
    let response = me(tokens["access_token"].as_str().unwrap()).await.unwrap();
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["data"]["user"]["display_name"], "Ada Lovelace");

    // The ID token is addressed to the client, and the refresh token is not for APIs at all.
    for kind in ["id_token", "refresh_token"] {
        let response = me(tokens[kind].as_str().unwrap()).await.unwrap();
        assert_eq!(response.status(), 401, "{kind} was accepted");
    }

    // A token the same realm issued to an application without the audience mapper.
    let other = sign_in(&client, token_url, "unrelated-app").await;
    let response = me(other["access_token"].as_str().unwrap()).await.unwrap();
    assert_eq!(response.status(), 401);
}
