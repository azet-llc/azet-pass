//! AZET glue: Premium comes from an AZET licence key (CONTRACT.md, product `pass`), not from Bitwarden billing.
//! One seat per account: the account id is the `device_id`, platform `account`.
//! The key is stored so the server can re-check it once a day; it unlocks Premium only and opens no vault data.
use axum::{body::Bytes, extract::State, Json};
use chrono::{DateTime, Duration, Utc};
use serde_json::{json, Value};
use std::sync::Arc;
use worker::{Env, Fetch, Method, Request, RequestInit};

use crate::{auth::Claims, db, error::AppError};

const DEFAULT_SUITE_API: &str = "https://suite-api.azet.io";
const OFFLINE_GRACE_DAYS: i64 = 7; // CONTRACT "Client rules": a cached answer counts for 7 days
const RECHECK_HOURS: i64 = 24; // and is refreshed at most once a day

/// Premium if the last licence answer was active/trial, not past its end, and not older than the 7-day grace.
pub fn premium_from(
    status: Option<&str>,
    expires_at: Option<&str>,
    checked_at: Option<&str>,
    now: DateTime<Utc>,
) -> bool {
    let parse = |s: &str| {
        DateTime::parse_from_rfc3339(s)
            .ok()
            .map(|d| d.with_timezone(&Utc))
    };
    let fresh = checked_at
        .and_then(parse)
        .is_some_and(|c| now - c < Duration::days(OFFLINE_GRACE_DAYS));
    let live = match expires_at {
        None | Some("") => true, // lifetime
        Some(e) => parse(e).is_some_and(|e| e > now),
    };
    matches!(status, Some("active") | Some("trial")) && live && fresh
}

pub fn user_premium(row: &Value) -> bool {
    let s = |k: &str| row.get(k).and_then(|v| v.as_str());
    premium_from(
        s("azet_status"),
        s("azet_expires_at"),
        s("azet_checked_at"),
        Utc::now(),
    )
}

/// Premium from the account's own key, or from a seat in a team whose licence is live.
pub async fn premium_for(env: &Env, user_id: &str) -> bool {
    own_premium(env, user_id).await || team_premium(env, user_id).await
}

async fn team_premium(env: &Env, user_id: &str) -> bool {
    let Ok(db) = db::get_db(env) else {
        return false;
    };
    let Ok(q) = db
        .prepare("SELECT o.id FROM org_members m JOIN organizations o ON o.id = m.org_id WHERE m.user_id = ?1 AND m.status = 2 AND m.type != 5 AND o.azet_license IS NOT NULL AND (m.access_until IS NULL OR m.access_until > strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))")
        .bind(&[user_id.into()])
    else {
        return false;
    };
    let rows = q.all().await.and_then(|r| r.results::<Value>()).unwrap_or_default();
    for r in rows {
        if let Some(id) = r["id"].as_str() {
            if refresh_team(env, id).await {
                return true;
            }
        }
    }
    false
}

pub const FAMILY_SEATS: i64 = 5;

/// Whether a team's licence is live, re-validated at most once a day. The seats follow the answer: the plan's while it
/// is live, a family's 5 once it ended (nobody is removed, only new invites stop). Teams without a key are not touched.
pub async fn refresh_team(env: &Env, org_id: &str) -> bool {
    let Ok(db) = db::get_db(env) else {
        return false;
    };
    let Ok(q) = db
        .prepare("SELECT azet_license, azet_seats, azet_status, azet_expires_at, azet_checked_at FROM organizations WHERE id = ?1 AND azet_license IS NOT NULL")
        .bind(&[org_id.into()])
    else {
        return false;
    };
    let Ok(Some(row)) = q.first::<Value>(None).await else {
        return false;
    };
    let key = row["azet_license"].as_str().unwrap_or("");
    if stale(&row) {
        if let Ok((200, body)) = suite(env, "validate", json!({"product": "pass", "device_id": org_id, "license_key": key})).await {
            return store_team(env, org_id, key, row["azet_seats"].as_i64().unwrap_or(FAMILY_SEATS), &body).await.unwrap_or(false);
        }
    }
    user_premium(&row)
}

/// Writes a licence answer to the team and sets its seats; `Err` when another team already holds the key.
async fn store_team(env: &Env, org_id: &str, key: &str, seats: i64, body: &Value) -> Result<bool, AppError> {
    let db = db::get_db(env)?;
    let now = db::now_string();
    let live = premium_from(body["status"].as_str(), body["expires_at"].as_str(), Some(&now), Utc::now());
    let open = if live { seats } else { FAMILY_SEATS };
    db.prepare("UPDATE organizations SET azet_license = ?1, azet_seats = ?2, azet_status = ?3, azet_expires_at = ?4, azet_checked_at = ?5, seats = ?6 WHERE id = ?7")
        .bind(&[
            key.into(),
            (seats as f64).into(),
            body["status"].as_str().unwrap_or("none").into(),
            body["expires_at"].as_str().map(str::to_string).into(),
            now.into(),
            (open as f64).into(),
            org_id.into(),
        ])?
        .run()
        .await
        .map_err(|_| AppError::BadRequest(KEY_ON_OTHER_TEAM.into()))?;
    Ok(live)
}

const KEY_ON_OTHER_TEAM: &str = "This key already opens another team. One key is for one team.";
const NOT_REACHED: &str = "The license server could not be reached. Nothing was changed. Check the connection and try again.";

fn is_team_plan(plan: &Value) -> bool {
    plan.as_str().is_some_and(|p| p.starts_with("pass-team"))
}

/// The AZET key inside any text (a licence file, a pasted line).
fn key_in(text: &str) -> Result<String, AppError> {
    text.to_uppercase()
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
        .find(|w| w.len() == 28 && w.starts_with("AZET-"))
        .map(str::to_string)
        .ok_or_else(|| AppError::BadRequest(contract_sentence("invalid_key")))
}

/// Puts a team key on a team (the caller has checked that the person organizes it): the plan's seats open.
/// The plan is read first (`seats` changes nothing), so a one-person key is never spent on a team.
pub async fn activate_team(env: &Env, org_id: &str, text: &str) -> Result<(), AppError> {
    let key = key_in(text)?;
    let db = db::get_db(env)?;
    let org: Value = db
        .prepare("SELECT seats, azet_license, (SELECT COUNT(*) FROM organizations WHERE azet_license = ?2 AND id != ?1) AS taken FROM organizations WHERE id = ?1")
        .bind(&[org_id.into(), key.clone().into()])?
        .first(None)
        .await?
        .ok_or(AppError::Internal)?;
    if org["taken"].as_i64().unwrap_or(0) > 0 {
        return Err(AppError::BadRequest(KEY_ON_OTHER_TEAM.into()));
    }
    let seats = org["seats"].as_i64().unwrap_or(0);
    if org["azet_license"].is_null() && seats > FAMILY_SEATS {
        return Err(AppError::BadRequest(format!("This team already has {seats} seats and needs no key.")));
    }
    let unreached = |_| AppError::BadRequest(NOT_REACHED.into());
    let (status, plan) = suite(env, "seats", json!({"license_key": key})).await.map_err(unreached)?;
    if status == 200 && !is_team_plan(&plan["plan"]) {
        return Err(AppError::BadRequest("This key is for one person or a family. A team needs an AZET Pass Team key.".into()));
    }
    let body = json!({"license_key": key, "product": "pass", "device_id": org_id, "device_name": "AZET Pass team", "platform": "account"});
    let (status, answer) = suite(env, "activate", body).await.map_err(unreached)?;
    if status != 200 || !is_team_plan(&answer["plan"]) {
        return Err(AppError::BadRequest(contract_sentence(answer["error"].as_str().unwrap_or("unknown"))));
    }
    store_team(env, org_id, &key, answer["seats"].as_i64().unwrap_or(FAMILY_SEATS), &answer).await?;
    Ok(())
}

fn stale(row: &Value) -> bool {
    row["azet_checked_at"]
        .as_str()
        .and_then(|c| DateTime::parse_from_rfc3339(c).ok())
        .map_or(true, |c| Utc::now() - c.with_timezone(&Utc) > Duration::hours(RECHECK_HOURS))
}

/// Looks the account's licence state up, re-validating with the licence service when the cache is a day old.
async fn own_premium(env: &Env, user_id: &str) -> bool {
    let Ok(db) = db::get_db(env) else {
        return false;
    };
    let Ok(q) = db
        .prepare("SELECT azet_license, azet_status, azet_expires_at, azet_checked_at FROM users WHERE id = ?1")
        .bind(&[user_id.into()])
    else {
        return false;
    };
    let Ok(Some(row)) = q.first::<Value>(None).await else {
        return false;
    };
    let key = row
        .get("azet_license")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if !key.is_empty() && stale(&row) {
        // A failed check does not move "last checked" (CONTRACT), so the grace runs from the last good answer.
        if let Ok((200, body)) = suite(
            env,
            "validate",
            json!({"product": "pass", "device_id": user_id, "license_key": key}),
        )
        .await
        {
            store(env, user_id, Some(key), &body).await;
            return premium_from(
                body["status"].as_str(),
                body["expires_at"].as_str(),
                Some(&db::now_string()),
                Utc::now(),
            );
        }
    }
    user_premium(&row)
}

async fn suite(env: &Env, path: &str, body: Value) -> Result<(u16, Value), AppError> {
    let base = env
        .var("SUITE_API_URL")
        .map(|v| v.to_string())
        .unwrap_or_else(|_| DEFAULT_SUITE_API.into());
    let mut init = RequestInit::new();
    init.with_method(Method::Post)
        .with_body(Some(body.to_string().into()));
    let mut req = Request::new_with_init(&format!("{base}/suite/v1/{path}"), &init)?;
    req.headers_mut()?.set("Content-Type", "application/json")?;
    let mut res = Fetch::Request(req).send().await?;
    let status = res.status_code();
    Ok((status, res.json::<Value>().await.unwrap_or(Value::Null)))
}

async fn store(env: &Env, user_id: &str, key: Option<&str>, body: &Value) {
    if let Ok(db) = db::get_db(env) {
        let status = body["status"].as_str().unwrap_or("none").to_string();
        let expires = body["expires_at"].as_str().map(str::to_string);
        let q = db
            .prepare("UPDATE users SET azet_license = ?1, azet_status = ?2, azet_expires_at = ?3, azet_checked_at = ?4 WHERE id = ?5")
            .bind(&[key.into(), status.into(), expires.into(), db::now_string().into(), user_id.into()]);
        if let Ok(q) = q {
            let _ = q.run().await;
        }
    }
}

/// POST /api/accounts/license — the self-hosted "Premium" page uploads a licence file here.
/// Any upload (file or plain text) containing an AZET key works; the key is activated for this account.
#[worker::send]
pub async fn post_license(
    claims: Claims,
    State(env): State<Arc<Env>>,
    body: Bytes,
) -> Result<Json<Value>, AppError> {
    let key = key_in(&String::from_utf8_lossy(&body))?;
    // a team key belongs on a team: reading its plan changes nothing
    if let Ok((200, k)) = suite(&env, "seats", json!({"license_key": key})).await {
        if is_team_plan(&k["plan"]) {
            return Err(AppError::BadRequest("This is a team key. Enter it at pass.azet.io/team; everyone in the team gets Premium.".into()));
        }
    }
    let (status, answer) = suite(
        &env,
        "activate",
        json!({"license_key": key, "product": "pass", "device_id": claims.sub, "device_name": "AZET Pass account", "platform": "account"}),
    )
    .await
    .map_err(|_| AppError::BadRequest(NOT_REACHED.into()))?;
    if status != 200 {
        return Err(AppError::BadRequest(contract_sentence(
            answer["error"].as_str().unwrap_or("unknown"),
        )));
    }
    store(&env, &claims.sub, Some(&key), &answer).await;
    Ok(Json(
        json!({"ok": true, "status": answer["status"], "plan": answer["plan"], "expires_at": answer["expires_at"]}),
    ))
}

/// Frees the account's seat when the account is deleted (never refused by the licence service).
pub async fn release_seat(env: &Env, user_id: &str) {
    let _ = suite(
        env,
        "deactivate",
        json!({"product": "pass", "device_id": user_id}),
    )
    .await;
}

/// POST /api/accounts/key-management/user-key-id — 2026.9 clients record the id (never the key) of the account's
/// user key. It is kept and handed back in the sync (`userDecryption.userKeyId`); answering without keeping it made
/// the clients ask again after every sync, hundreds of times a minute.
#[worker::send]
pub async fn post_user_key_id(claims: Claims, State(env): State<Arc<Env>>, Json(p): Json<Value>) -> Result<Json<Value>, AppError> {
    let id = p
        .as_object()
        .and_then(|o| o.values().find_map(|v| v.as_str()))
        .filter(|s| !s.is_empty() && s.len() <= 64 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
        .ok_or_else(|| AppError::BadRequest("userKeyId".into()))?;
    let db = db::get_db(&env)?;
    db.prepare("UPDATE users SET user_key_id = ?1 WHERE id = ?2").bind(&[id.into(), claims.sub.into()])?.run().await?;
    Ok(Json(json!({})))
}

// CONTRACT.md "When activating": one sentence per answer.
fn contract_sentence(code: &str) -> String {
    match code {
        "invalid_key" => "This key was not recognised. Keys look like AZET-XXXXX-XXXXX-XXXXX-XXXXX. Check it against your order email.".into(),
        "wrong_product" => "This key is for another AZET product. Use the key from your AZET Pass or AZET One order.".into(),
        "seat_limit" => "This key is in use on all of its accounts. Release one at azet.io/devices and this account is activated.".into(),
        "expired" => "This license has ended, so it was not activated. Renew it on azet.io, then enter the key again.".into(),
        "revoked" => "This license was cancelled, for example after a refund. If that is a mistake, write to hello@azet.io.".into(),
        "rate_limited" => "Too many attempts from this network. Nothing was changed. Try again later.".into(),
        c => format!("The license server answered with an error ({c}). Nothing was changed. Try again in a moment."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn team_keys() {
        assert!(is_team_plan(&json!("pass-team-yearly")) && !is_team_plan(&json!("pass-family-yearly")) && !is_team_plan(&Value::Null));
        assert_eq!(key_in("key: azet-abcde-12345-fghjk-6789m\n").ok().as_deref(), Some("AZET-ABCDE-12345-FGHJK-6789M"));
        assert!(key_in("AZET-short").is_err());
    }
    #[test]
    fn premium_rules() {
        let now = DateTime::parse_from_rfc3339("2026-10-06T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let fresh = Some("2026-10-05T00:00:00Z");
        assert!(premium_from(Some("active"), None, fresh, now)); // lifetime
        assert!(premium_from(
            Some("active"),
            Some("2027-01-01T00:00:00Z"),
            fresh,
            now
        ));
        assert!(!premium_from(
            Some("active"),
            Some("2026-10-01T00:00:00Z"),
            fresh,
            now
        )); // ended
        assert!(!premium_from(Some("expired"), None, fresh, now));
        assert!(!premium_from(None, None, None, now)); // free plan
        assert!(premium_from(
            Some("active"),
            None,
            Some("2026-09-30T00:00:00Z"),
            now
        )); // offline, day 6
        assert!(!premium_from(
            Some("active"),
            None,
            Some("2026-09-28T00:00:00Z"),
            now
        )); // offline past 7 days
    }
}

/// GET /icons/{domain}/icon.png — website icons for vault items. Bitwarden runs its own icon service; we fetch the
/// icon from DuckDuckGo's public favicon service and return it from our own host (clients only allow images from the
/// configured icons URL). The domain is the only input and is already public; no account data is involved.
#[worker::send]
pub async fn icon(
    axum::extract::Path(domain): axum::extract::Path<String>,
) -> axum::response::Response {
    use axum::{http::StatusCode, response::IntoResponse};
    let ok = !domain.is_empty()
        && domain.len() <= 253
        && domain.contains('.')
        && domain
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
    if !ok {
        return StatusCode::NOT_FOUND.into_response();
    }
    let Ok(req) = Request::new(
        &format!("https://icons.duckduckgo.com/ip3/{domain}.ico"),
        Method::Get,
    ) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    match Fetch::Request(req).send().await {
        Ok(mut r) if r.status_code() == 200 => match r.bytes().await {
            Ok(b) if !b.is_empty() && b.len() <= 100_000 => (
                [
                    ("content-type", "image/x-icon"),
                    ("cache-control", "public, max-age=604800"),
                ],
                b,
            )
                .into_response(),
            _ => StatusCode::NOT_FOUND.into_response(),
        },
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

/// GET /api/plans/premium — the Premium page reads its price and storage here.
/// Price = catalog.json `pass-yearly` (USD 18.99); storage 1 GB as Bitwarden Premium. No Stripe: the id names the AZET plan.
#[worker::send]
pub async fn premium_plan() -> Json<Value> {
    Json(json!({
        "seat": {"stripePriceId": "azet:pass-yearly", "price": 18.99, "provided": 1},
        "storage": {"stripePriceId": "azet:storage", "price": 0, "provided": 1},
        "object": "premiumPlan"
    }))
}

/// GET /api/azet/terms — the terms version this account accepted and when; the current one is in /api/config
/// ("azet"."terms"), so an app compares the two and asks the person again when they differ.
#[worker::send]
pub async fn get_terms(claims: Claims, State(env): State<Arc<Env>>) -> Result<Json<Value>, AppError> {
    let db = db::get_db(&env)?;
    let row: Option<Value> = db
        .prepare("SELECT terms_version, terms_accepted_at FROM users WHERE id = ?1")
        .bind(&[claims.sub.into()])?
        .first(None)
        .await?;
    let field = |k: &str| row.as_ref().and_then(|r| r.get(k)).cloned().unwrap_or(Value::Null);
    Ok(Json(json!({ "version": field("terms_version"), "acceptedAt": field("terms_accepted_at"), "object": "azetTerms" })))
}

/// POST /api/azet/terms {"version"} — the person accepted that version (asked by the app, never assumed).
#[worker::send]
pub async fn post_terms(claims: Claims, State(env): State<Arc<Env>>, Json(p): Json<Value>) -> Result<Json<Value>, AppError> {
    let version = terms_version(&p).ok_or_else(|| AppError::BadRequest("version".into()))?;
    let at = Utc::now().format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string();
    let db = db::get_db(&env)?;
    db.prepare("UPDATE users SET terms_version = ?1, terms_accepted_at = ?2 WHERE id = ?3")
        .bind(&[version.clone().into(), at.clone().into(), claims.sub.into()])?
        .run()
        .await?;
    Ok(Json(json!({ "version": version, "acceptedAt": at, "object": "azetTerms" })))
}

/// A version is a short label such as "2026-11-22" or "3".
fn terms_version(p: &Value) -> Option<String> {
    p.get("version")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty() && s.len() <= 32 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.'))
        .map(str::to_string)
}

#[cfg(test)]
mod terms_tests {
    use super::terms_version;
    use serde_json::json;
    #[test]
    fn takes_short_labels_only() {
        assert_eq!(terms_version(&json!({"version": "2026-11-22"})).as_deref(), Some("2026-11-22"));
        assert_eq!(terms_version(&json!({"version": ""})), None);
        assert_eq!(terms_version(&json!({"version": "a b"})), None);
        assert_eq!(terms_version(&json!({})), None);
    }
}
