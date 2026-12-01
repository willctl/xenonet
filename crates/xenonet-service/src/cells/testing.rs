//! Made-up ChatGPT sessions for the tests of this crate, as consistent as
//! `check_session` demands: the id token and the access token name one account
//! and one user, as the file's own account field does.

use base64::Engine as _;
use serde_json::{json, Value};

fn b(bytes: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

/// A made-up JWT with these claims and a signature made of `sig`.
pub fn jwt(claims: &Value, sig: &str) -> String {
    format!("{}.{}.{}", b(br#"{"alg":"none"}"#), b(claims.to_string().as_bytes()), b(sig.as_bytes()))
}

/// A made-up session of `account` and `user`, one line, whose tokens carry `tag`.
pub fn session_for(account: &str, user: &str, tag: &str) -> String {
    let auth = json!({ "https://api.openai.com/auth": { "chatgpt_plan_type": "plus", "chatgpt_user_id": user, "chatgpt_account_id": account } });
    json!({
        "auth_mode": "chatgpt", "OPENAI_API_KEY": null,
        "tokens": {
            "id_token": jwt(&auth, &format!("made-up-id-{tag}")),
            "access_token": jwt(&auth, &format!("made-up-access-{tag}")),
            "refresh_token": format!("made-up-refresh-{tag}"),
            "oauth_provenance": { "issuer": "https://auth.openai.com", "client_id": "app_EMoamEEZ73f0CkXaXp7hrann" },
            "account_id": account,
        },
        "last_refresh": "2026-11-30T09:15:00Z",
    })
    .to_string()
}

/// The usual one.
pub fn session(tag: &str) -> String {
    session_for("acct-made-up-1", "user-made-up-1", tag)
}
