//! AZET Pass families on Bitwarden's organization wire shape: an organization is a family (5 seats), a collection is
//! a shared vault, a member is a family member (owner/admin = family organizer, guest = one shared vault only).
//! Every key here arrives wrapped by a client; the server checks who may read or change what and never unwraps.
use axum::extract::{Path, State};
use axum::Json;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::sync::Arc;
use uuid::Uuid;
use worker::Env;

use crate::auth::Claims;
use crate::d1_query;
use crate::db;
use crate::error::AppError;
use crate::handlers::azet;

const OWNER: i64 = 0;
const ADMIN: i64 = 1;
const MEMBER: i64 = 2;
const GUEST: i64 = 5;
const MAX_TEAM_SEATS: i64 = 100;
/// A member whose access has not run out (SQL, on the alias `m`).
const LIVE: &str = "(m.access_until IS NULL OR m.access_until > strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))";
const INVITED: i64 = 0;
const ACCEPTED: i64 = 1;
const CONFIRMED: i64 = 2;
const REVOKED: i64 = -1;

fn bad(msg: &str) -> AppError {
    AppError::BadRequest(msg.to_string())
}

fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(|x| x.as_str()).map(|x| x.to_string())
}

fn i(v: &Value, k: &str) -> i64 {
    v.get(k).and_then(|x| x.as_i64()).unwrap_or(0)
}

fn b(v: &Value, k: &str) -> bool {
    v.get(k).and_then(|x| x.as_bool()).unwrap_or(false)
}

fn token() -> Result<String, AppError> {
    let mut buf = [0u8; 24];
    getrandom::fill(&mut buf).map_err(|_| AppError::Internal)?;
    Ok(buf.iter().map(|x| format!("{x:02x}")).collect())
}

async fn member_row(db: &db::Db, org_id: &str, user_id: &str) -> Result<Option<Value>, AppError> {
    Ok(db
        .prepare("SELECT * FROM org_members WHERE org_id = ?1 AND user_id = ?2")
        .bind(&[org_id.into(), user_id.into()])?
        .first(None)
        .await?)
}

/// The caller's confirmed membership, or 404 so outsiders cannot probe family ids.
async fn me(db: &db::Db, org_id: &str, user_id: &str) -> Result<Value, AppError> {
    match member_row(db, org_id, user_id).await? {
        // access that has run out is no membership (the item lists already leave such members out)
        Some(m) if i(&m, "status") == CONFIRMED && s(&m, "access_until").is_none_or(|until| until > db::now_string()) => Ok(m),
        _ => Err(AppError::NotFound("Organization not found".into())),
    }
}

pub(crate) async fn organizer(db: &db::Db, org_id: &str, user_id: &str) -> Result<Value, AppError> {
    let m = me(db, org_id, user_id).await?;
    if i(&m, "type") > ADMIN {
        return Err(AppError::BadRequest("Only a family organizer can do this".into()));
    }
    Ok(m)
}

async fn target(db: &db::Db, org_id: &str, member_id: &str) -> Result<Value, AppError> {
    db.prepare("SELECT * FROM org_members WHERE id = ?1 AND org_id = ?2")
        .bind(&[member_id.into(), org_id.into()])?
        .first(None)
        .await?
        .ok_or_else(|| AppError::NotFound("Member not found".into()))
}

pub(crate) async fn touch_org_users(env: &Env, db: &db::Db, org_id: &str) -> Result<(), AppError> {
    // clients resync when their account revision moves
    d1_query!(db, "UPDATE users SET updated_at = ?1 WHERE id IN (SELECT user_id FROM org_members WHERE org_id = ?2 AND user_id IS NOT NULL)", db::now_string(), org_id)
        .map_err(|_| AppError::Database)?
        .run()
        .await?;
    crate::notifications::publish_org_vault(env.clone(), org_id.to_string());
    Ok(())
}

async fn set_member_collections(db: &db::Db, org_id: &str, member_id: &str, cols: &Value) -> Result<(), AppError> {
    d1_query!(db, "DELETE FROM collection_members WHERE member_id = ?1", member_id)
        .map_err(|_| AppError::Database)?
        .run()
        .await?;
    for c in cols.as_array().cloned().unwrap_or_default() {
        let cid = s(&c, "id").ok_or_else(|| bad("collection id"))?;
        d1_query!(db, "INSERT INTO collection_members (collection_id, member_id, read_only, hide_passwords, manage)
             SELECT id, ?2, ?3, ?4, ?5 FROM collections WHERE id = ?1 AND org_id = ?6",
            cid, member_id, b(&c, "readOnly") as i64, b(&c, "hidePasswords") as i64, b(&c, "manage") as i64, org_id)
            .map_err(|_| AppError::Database)?
            .run()
            .await?;
    }
    Ok(())
}

fn org_json(org: &Value, m: &Value) -> Value {
    let t = i(m, "type");
    json!({
        "object": "profileOrganization",
        "id": org["id"], "name": org["name"], "key": m["akey"], "userId": m["user_id"],
        "organizationUserId": m["id"],
        "status": i(m, "status"), "type": if t == GUEST { MEMBER } else { t }, "azetRole": t,
        "enabled": true, "seats": org["seats"], "maxCollections": null, "maxStorageGb": 1,
        "usePolicies": false, "useGroups": false, "useDirectory": false, "useEvents": false, "useTotp": true,
        "use2fa": true, "useApi": false, "useSso": false, "useKeyConnector": false, "useScim": false,
        "useResetPassword": true, "useCustomPermissions": false, "useActivateAutofillPolicy": false,
        "useSecretsManager": false, "usePasswordManager": true, "useOrganizationDomains": false,
        "selfHost": true, "usersGetPremium": true, "hasPublicAndPrivateKeys": org["public_key"].is_string(),
        "resetPasswordEnrolled": m["reset_password_key"].is_string(), "planProductType": 1,
        // a member was removed or left: the organizer's device changes the vault key next (handlers/rotate.rs)
        "azetKeyChangeDue": t <= ADMIN && org["rotate_due"].as_i64() == Some(1), "productTierType": 1,
        "keyConnectorEnabled": false, "keyConnectorUrl": null, "ssoBound": false, "identifier": null,
        "familySponsorshipAvailable": false, "familySponsorshipFriendlyName": null, "accessSecretsManager": false,
        "limitCollectionCreation": t > ADMIN, "limitCollectionDeletion": t > ADMIN,
        "allowAdminAccessToAllCollectionItems": true, "userIsManagedByOrganization": false,
        "permissions": {
            "accessEventLogs": false, "accessImportExport": t <= ADMIN, "accessReports": t <= ADMIN,
            "createNewCollections": t <= ADMIN, "editAnyCollection": t <= ADMIN, "deleteAnyCollection": t <= ADMIN,
            "manageGroups": false, "managePolicies": false, "manageSso": false, "manageUsers": t <= ADMIN,
            "manageResetPassword": t <= ADMIN, "manageScim": false
        }
    })
}

/// `profile.organizations` for /api/sync and /api/accounts/profile.
pub async fn profile_organizations(db: &db::Db, user_id: &str) -> Result<Vec<Value>, AppError> {
    let rows: Vec<Value> = db
        .prepare(&format!("SELECT m.*, o.name AS o_name, o.seats AS o_seats, o.public_key AS o_public_key, o.rotate_due AS o_rotate_due FROM org_members m JOIN organizations o ON o.id = m.org_id WHERE m.user_id = ?1 AND m.status != ?2 AND {LIVE}"))
        .bind(&[user_id.into(), (REVOKED as f64).into()])?
        .all()
        .await?
        .results()?;
    Ok(rows
        .iter()
        .map(|m| {
            let org = json!({"id": m["org_id"], "name": m["o_name"], "seats": m["o_seats"], "public_key": m["o_public_key"], "rotate_due": m["o_rotate_due"]});
            org_json(&org, m)
        })
        .collect())
}

/// `collections` for /api/sync: every shared vault the user can open.
pub async fn sync_collections(db: &db::Db, user_id: &str) -> Result<Vec<Value>, AppError> {
    let rows: Vec<Value> = db
        .prepare(&format!(
            "SELECT c.id, c.org_id, c.name, c.travel_safe, 0 AS read_only, 0 AS hide_passwords, 1 AS manage
               FROM collections c JOIN org_members m ON m.org_id = c.org_id
              WHERE m.user_id = ?1 AND m.status = 2 AND m.access_all = 1 AND {LIVE}
             UNION
             SELECT c.id, c.org_id, c.name, c.travel_safe, cm.read_only, cm.hide_passwords, cm.manage
               FROM collections c JOIN collection_members cm ON cm.collection_id = c.id
               JOIN org_members m ON m.id = cm.member_id
              WHERE m.user_id = ?1 AND m.status = 2 AND m.access_all = 0 AND {LIVE}",
        ))
        .bind(&[user_id.into()])?
        .all()
        .await?
        .results()?;
    Ok(rows.iter().map(collection_json).collect())
}

fn collection_json(c: &Value) -> Value {
    json!({
        "object": "collectionDetails", "id": c["id"], "organizationId": c["org_id"], "name": c["name"],
        "externalId": null, "type": 0, "readOnly": i(c, "read_only") == 1, "hidePasswords": i(c, "hide_passwords") == 1,
        "manage": i(c, "manage") == 1, "travelSafe": i(c, "travel_safe") == 1
    })
}

/// POST /api/organizations — a family with its first shared vault; the caller becomes the owner.
#[worker::send]
pub async fn create(claims: Claims, State(env): State<Arc<Env>>, Json(p): Json<Value>) -> Result<Json<Value>, AppError> {
    let db = db::get_db(&env)?;
    let name = s(&p, "name").ok_or_else(|| bad("name"))?;
    let key = s(&p, "key").ok_or_else(|| bad("key"))?;
    let keys = p.get("keys").cloned().unwrap_or(Value::Null);
    let owned: Option<Value> = db
        .prepare("SELECT 1 FROM org_members WHERE user_id = ?1 AND type = 0 AND status = 2")
        .bind(&[claims.sub.clone().into()])?
        .first(None)
        .await?;
    if owned.is_some() {
        return Err(bad("You already organize a family"));
    }
    // A team is the same thing with more seats (people and AI agent accounts). Not on sale yet: only the
    // organizer addresses in TEAM_OWNERS (comma-separated) may ask for seats; everyone else gets a family of 5.
    let seats = match p.get("seats").and_then(|v| v.as_i64()) {
        None => 5,
        Some(n) => {
            let allowed = env.var("TEAM_OWNERS").map(|v| v.to_string()).unwrap_or_default();
            if !(5..=MAX_TEAM_SEATS).contains(&n) || !allowed.split(',').any(|e| e.trim().eq_ignore_ascii_case(&claims.email)) {
                return Err(bad("seats"));
            }
            n
        }
    };
    let now = db::now_string();
    let org_id = Uuid::new_v4().to_string();
    let member_id = Uuid::new_v4().to_string();
    d1_query!(&db, "INSERT INTO organizations (id, name, billing_email, public_key, private_key, seats, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?7, ?6, ?6)",
        org_id, name, s(&p, "billingEmail").unwrap_or(claims.email.clone()), s(&keys, "publicKey"), s(&keys, "encryptedPrivateKey"), now, seats)
        .map_err(|_| AppError::Database)?.run().await?;
    d1_query!(&db, "INSERT INTO org_members (id, org_id, user_id, email, display_name, status, type, access_all, akey, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, 2, 0, 1, ?6, ?7, ?7)",
        member_id, org_id, claims.sub, claims.email.to_lowercase(), claims.name, key, now)
        .map_err(|_| AppError::Database)?.run().await?;
    if let Some(col) = s(&p, "collectionName") {
        d1_query!(&db, "INSERT INTO collections (id, org_id, name, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?4)",
            Uuid::new_v4().to_string(), org_id, col, now)
            .map_err(|_| AppError::Database)?.run().await?;
    }
    db::touch_user_updated_at(&db, &claims.sub, &now).await?;
    let org: Value = db.prepare("SELECT * FROM organizations WHERE id = ?1").bind(&[org_id.clone().into()])?.first(None).await?.ok_or(AppError::Internal)?;
    let m = target(&db, &org_id, &member_id).await?;
    Ok(Json(org_json(&org, &m)))
}

/// GET /api/organizations/{org_id}
#[worker::send]
pub async fn get(claims: Claims, State(env): State<Arc<Env>>, Path(org_id): Path<String>) -> Result<Json<Value>, AppError> {
    let db = db::get_db(&env)?;
    let m = me(&db, &org_id, &claims.sub).await?;
    let org: Value = db.prepare("SELECT * FROM organizations WHERE id = ?1").bind(&[org_id.into()])?.first(None).await?.ok_or(AppError::Internal)?;
    Ok(Json(org_json(&org, &m)))
}

/// PUT /api/organizations/{org_id} — rename the family.
#[worker::send]
pub async fn rename(claims: Claims, State(env): State<Arc<Env>>, Path(org_id): Path<String>, Json(p): Json<Value>) -> Result<Json<Value>, AppError> {
    let db = db::get_db(&env)?;
    organizer(&db, &org_id, &claims.sub).await?;
    let name = s(&p, "name").ok_or_else(|| bad("name"))?;
    d1_query!(&db, "UPDATE organizations SET name = ?1, updated_at = ?2 WHERE id = ?3", name, db::now_string(), org_id)
        .map_err(|_| AppError::Database)?.run().await?;
    touch_org_users(&env, &db, &org_id).await?;
    Ok(Json(json!({})))
}

/// GET /api/organizations/{org_id}/keys — org public key and the org-key-wrapped private key.
#[worker::send]
pub async fn keys(claims: Claims, State(env): State<Arc<Env>>, Path(org_id): Path<String>) -> Result<Json<Value>, AppError> {
    let db = db::get_db(&env)?;
    me(&db, &org_id, &claims.sub).await?;
    let org: Value = db.prepare("SELECT public_key, private_key FROM organizations WHERE id = ?1").bind(&[org_id.into()])?.first(None).await?.ok_or(AppError::Internal)?;
    Ok(Json(json!({"object": "organizationKeys", "publicKey": org["public_key"], "privateKey": org["private_key"]})))
}

/// GET /api/organizations/{org_id}/public-key — what a joining member wraps their recovery key with.
#[worker::send]
pub async fn public_key(claims: Claims, State(env): State<Arc<Env>>, Path(org_id): Path<String>) -> Result<Json<Value>, AppError> {
    let db = db::get_db(&env)?;
    if member_row(&db, &org_id, &claims.sub).await?.is_none() {
        return Err(AppError::NotFound("Organization not found".into()));
    }
    let org: Value = db.prepare("SELECT public_key FROM organizations WHERE id = ?1").bind(&[org_id.into()])?.first(None).await?.ok_or(AppError::Internal)?;
    Ok(Json(json!({"object": "organizationPublicKey", "publicKey": org["public_key"]})))
}

/// GET /api/organizations/{org_id}/azet/license — seats and the team plan's end; never the key itself.
#[worker::send]
pub async fn team_license(claims: Claims, State(env): State<Arc<Env>>, Path(org_id): Path<String>) -> Result<Json<Value>, AppError> {
    let db = db::get_db(&env)?;
    organizer(&db, &org_id, &claims.sub).await?;
    let live = azet::refresh_team(&env, &org_id).await;
    let o: Value = db
        .prepare("SELECT seats, azet_license, azet_expires_at, (SELECT COUNT(*) FROM org_members WHERE org_id = ?1 AND type != 5) AS used FROM organizations WHERE id = ?1")
        .bind(&[org_id.into()])?
        .first(None)
        .await?
        .ok_or(AppError::Internal)?;
    let state = if live { "active" } else if o["azet_license"].is_string() { "expired" } else { "none" };
    Ok(Json(json!({"seats": o["seats"], "used": o["used"], "state": state, "expiresAt": o["azet_expires_at"], "object": "azetTeamLicense"})))
}

/// POST /api/organizations/{org_id}/azet/license {key} — an organizer enters the team key they bought.
#[worker::send]
pub async fn set_team_license(claims: Claims, State(env): State<Arc<Env>>, Path(org_id): Path<String>, Json(p): Json<Value>) -> Result<Json<Value>, AppError> {
    let db = db::get_db(&env)?;
    organizer(&db, &org_id, &claims.sub).await?;
    azet::activate_team(&env, &org_id, &s(&p, "key").unwrap_or_default()).await?;
    touch_org_users(&env, &db, &org_id).await?;
    team_license(claims, State(env), Path(org_id)).await
}

/// GET /api/organizations/{org_id}/users — the family list (organizers see invite tokens to resend links).
#[worker::send]
pub async fn members(claims: Claims, State(env): State<Arc<Env>>, Path(org_id): Path<String>) -> Result<Json<Value>, AppError> {
    let db = db::get_db(&env)?;
    let caller = me(&db, &org_id, &claims.sub).await?;
    let is_org = i(&caller, "type") <= ADMIN;
    let rows: Vec<Value> = db
        .prepare("SELECT m.*, u.name AS u_name, u.public_key AS u_public_key FROM org_members m LEFT JOIN users u ON u.id = m.user_id WHERE m.org_id = ?1 ORDER BY m.type, m.created_at")
        .bind(&[org_id.clone().into()])?
        .all()
        .await?
        .results()?;
    let mut data = Vec::new();
    for m in rows {
        let cols: Vec<Value> = db
            .prepare("SELECT collection_id AS id, read_only, hide_passwords, manage FROM collection_members WHERE member_id = ?1")
            .bind(&[m["id"].as_str().unwrap_or_default().into()])?
            .all()
            .await?
            .results()?;
        data.push(json!({
            "object": "organizationUserUserDetails", "id": m["id"], "userId": m["user_id"], "email": m["email"],
            "name": m["u_name"].as_str().or(m["display_name"].as_str()), "displayName": m["display_name"],
            "status": i(&m, "status"), "type": if i(&m, "type") == GUEST { MEMBER } else { i(&m, "type") }, "azetRole": i(&m, "type"),
            "accessAll": i(&m, "access_all") == 1, "resetPasswordEnrolled": m["reset_password_key"].is_string(),
            "publicKey": if i(&m, "status") == ACCEPTED { m["u_public_key"].clone() } else { Value::Null },
            "inviteToken": if is_org && i(&m, "status") == INVITED { m["invite_token"].clone() } else { Value::Null },
            "createdAt": m["created_at"], "agent": i(&m, "agent") == 1, "accessUntil": m["access_until"],
            "collections": cols.iter().map(|c| json!({"id": c["id"], "readOnly": i(c, "read_only") == 1, "hidePasswords": i(c, "hide_passwords") == 1, "manage": i(c, "manage") == 1})).collect::<Vec<_>>()
        }));
    }
    Ok(Json(json!({"object": "list", "data": data, "continuationToken": null})))
}

/// POST /api/organizations/{org_id}/users/invite {emails, type, accessAll, collections, displayName}
/// There is no invite mail: the response carries the link token the organizer sends themselves (KakaoTalk, SMS).
#[worker::send]
pub async fn invite(claims: Claims, State(env): State<Arc<Env>>, Path(org_id): Path<String>, Json(p): Json<Value>) -> Result<Json<Value>, AppError> {
    let db = db::get_db(&env)?;
    let caller = organizer(&db, &org_id, &claims.sub).await?;
    let t = i(&p, "type");
    if !(t == ADMIN || t == MEMBER || t == GUEST || (t == OWNER && i(&caller, "type") == OWNER)) {
        return Err(bad("type"));
    }
    let emails: Vec<String> = p.get("emails").and_then(|e| e.as_array()).cloned().unwrap_or_default().iter().filter_map(|e| e.as_str().map(|x| x.trim().to_lowercase())).collect();
    if emails.is_empty() {
        return Err(bad("emails"));
    }
    azet::refresh_team(&env, &org_id).await;
    let used: Value = db.prepare("SELECT COUNT(*) AS n, (SELECT seats FROM organizations WHERE id = ?1) AS seats FROM org_members WHERE org_id = ?1 AND type != 5").bind(&[org_id.clone().into()])?.first(None).await?.ok_or(AppError::Internal)?;
    if t != GUEST && i(&used, "n") + emails.len() as i64 > i(&used, "seats") {
        return Err(bad(&if i(&used, "seats") == 5 { "A family has 5 people. Remove someone or invite as a guest.".to_string() } else { format!("This team has {} seats. Remove someone or invite as a guest.", i(&used, "seats")) }));
    }
    let now = db::now_string();
    let end = until(&p)?;
    let access_all = (t <= ADMIN || b(&p, "accessAll")) as i64;
    let mut out = Vec::new();
    for email in emails {
        let id = Uuid::new_v4().to_string();
        let tok = token()?;
        d1_query!(&db, "INSERT INTO org_members (id, org_id, email, display_name, status, type, access_all, invite_token, invited_by, created_at, updated_at, agent, access_until) VALUES (?1, ?2, ?3, ?4, 0, ?5, ?6, ?7, ?8, ?9, ?9, ?10, ?11)",
            id, org_id, email, s(&p, "displayName"), t, access_all, tok, claims.sub, now, b(&p, "agent") as i64, end)
            .map_err(|_| bad("Already invited"))?.run().await.map_err(|_| bad("Already invited"))?;
        if let Some(cols) = p.get("collections") {
            set_member_collections(&db, &org_id, &id, cols).await?;
        }
        out.push(json!({"id": id, "email": email, "token": tok}));
    }
    Ok(Json(json!({"object": "list", "data": out})))
}

/// POST /api/organizations/{org_id}/users/{member_id}/reinvite — a fresh link (the old one stops working).
#[worker::send]
pub async fn reinvite(claims: Claims, State(env): State<Arc<Env>>, Path((org_id, member_id)): Path<(String, String)>) -> Result<Json<Value>, AppError> {
    let db = db::get_db(&env)?;
    organizer(&db, &org_id, &claims.sub).await?;
    let tok = token()?;
    d1_query!(&db, "UPDATE org_members SET invite_token = ?1, updated_at = ?2 WHERE id = ?3 AND org_id = ?4 AND status = 0", tok, db::now_string(), member_id, org_id)
        .map_err(|_| AppError::Database)?.run().await?;
    Ok(Json(json!({"id": member_id, "token": tok})))
}

/// GET /api/azet/invites/{member_id}?token= — what the invite link shows before sign-in (family and inviter name).
#[worker::send]
pub async fn invite_preview(State(env): State<Arc<Env>>, Path((member_id, tok)): Path<(String, String)>) -> Result<Json<Value>, AppError> {
    let db = db::get_db(&env)?;
    let row: Value = db
        .prepare("SELECT m.org_id, m.email, m.display_name, m.type, o.name AS org_name, u.name AS inviter FROM org_members m JOIN organizations o ON o.id = m.org_id LEFT JOIN users u ON u.id = m.invited_by WHERE m.id = ?1 AND m.invite_token = ?2 AND m.status = 0 AND datetime(m.updated_at) > datetime('now', '-5 days')")
        .bind(&[member_id.into(), tok.into()])?
        .first(None)
        .await?
        .ok_or_else(|| AppError::NotFound("This invite link has expired. Ask for a new one.".into()))?;
    Ok(Json(json!({"organizationId": row["org_id"], "email": row["email"], "displayName": row["display_name"], "organizationName": row["org_name"], "invitedBy": row["inviter"], "type": row["type"]})))
}

/// POST /api/organizations/{org_id}/users/{member_id}/accept {token, resetPasswordKey}
/// The signed-in account must own the invited email. Recovery enrolment comes with joining (1Password Families: an
/// organizer can always help a member back in).
#[worker::send]
pub async fn accept(claims: Claims, State(env): State<Arc<Env>>, Path((org_id, member_id)): Path<(String, String)>, Json(p): Json<Value>) -> Result<Json<Value>, AppError> {
    let db = db::get_db(&env)?;
    let m = target(&db, &org_id, &member_id).await?;
    // An invite lasts five days from when it was sent or sent again.
    let fresh: Option<Value> = db.prepare("SELECT 1 FROM org_members m WHERE m.id = ?1 AND datetime(m.updated_at) > datetime('now', '-5 days')").bind(&[member_id.clone().into()])?.first(None).await?;
    if fresh.is_none() || i(&m, "status") != INVITED || s(&m, "invite_token") != s(&p, "token") || s(&p, "token").is_none() {
        return Err(bad("This invite link has expired. Ask for a new one."));
    }
    if s(&m, "email").unwrap_or_default() != claims.email.to_lowercase() {
        return Err(bad("This invite is for another email address"));
    }
    if member_row(&db, &org_id, &claims.sub).await?.is_some() {
        return Err(bad("Already in this family"));
    }
    d1_query!(&db, "UPDATE org_members SET user_id = ?1, status = 1, invite_token = NULL, reset_password_key = ?2, updated_at = ?3 WHERE id = ?4",
        claims.sub, s(&p, "resetPasswordKey"), db::now_string(), member_id)
        .map_err(|_| AppError::Database)?.run().await?;
    touch_org_users(&env, &db, &org_id).await?;
    Ok(Json(json!({})))
}

/// POST /api/organizations/{org_id}/users/{member_id}/confirm {key} — the organizer, after comparing the
/// fingerprint words with the member, hands over the family key wrapped to the member's public key.
#[worker::send]
pub async fn confirm(claims: Claims, State(env): State<Arc<Env>>, Path((org_id, member_id)): Path<(String, String)>, Json(p): Json<Value>) -> Result<Json<Value>, AppError> {
    let db = db::get_db(&env)?;
    organizer(&db, &org_id, &claims.sub).await?;
    let m = target(&db, &org_id, &member_id).await?;
    if i(&m, "status") != ACCEPTED {
        return Err(bad("Member has not accepted the invite yet"));
    }
    let key = s(&p, "key").ok_or_else(|| bad("key"))?;
    d1_query!(&db, "UPDATE org_members SET akey = ?1, status = 2, updated_at = ?2 WHERE id = ?3", key, db::now_string(), member_id)
        .map_err(|_| AppError::Database)?.run().await?;
    touch_org_users(&env, &db, &org_id).await?;
    Ok(Json(json!({})))
}

/// PUT /api/organizations/{org_id}/users/{member_id} {type, accessAll, collections}
#[worker::send]
pub async fn update_member(claims: Claims, State(env): State<Arc<Env>>, Path((org_id, member_id)): Path<(String, String)>, Json(p): Json<Value>) -> Result<Json<Value>, AppError> {
    let db = db::get_db(&env)?;
    let caller = organizer(&db, &org_id, &claims.sub).await?;
    let m = target(&db, &org_id, &member_id).await?;
    let t = p.get("type").and_then(|x| x.as_i64()).unwrap_or(i(&m, "type"));
    // only the roles that exist: any other number (e.g. -1) would rank above an owner in organizer()/recoverable()
    if ![OWNER, ADMIN, MEMBER, GUEST].contains(&t) {
        return Err(bad("type"));
    }
    if (i(&m, "type") == OWNER || t == OWNER) && i(&caller, "type") != OWNER {
        return Err(AppError::BadRequest("Only the family owner can change an owner".into()));
    }
    // a guest takes no seat; becoming a member does
    if i(&m, "type") == GUEST && t != GUEST {
        let used: Value = db.prepare("SELECT COUNT(*) AS n, (SELECT seats FROM organizations WHERE id = ?1) AS seats FROM org_members WHERE org_id = ?1 AND type != 5").bind(&[org_id.clone().into()])?.first(None).await?.ok_or(AppError::Internal)?;
        if i(&used, "n") >= i(&used, "seats") {
            return Err(bad("No free seat. Remove someone first."));
        }
    }
    if i(&m, "type") == OWNER && t != OWNER {
        let owners: Value = db.prepare("SELECT COUNT(*) AS n FROM org_members WHERE org_id = ?1 AND type = 0 AND status = 2").bind(&[org_id.clone().into()])?.first(None).await?.ok_or(AppError::Internal)?;
        if i(&owners, "n") <= 1 {
            return Err(bad("A family needs at least one owner"));
        }
    }
    let access_all = (t <= ADMIN || b(&p, "accessAll")) as i64;
    d1_query!(&db, "UPDATE org_members SET type = ?1, access_all = ?2, updated_at = ?3 WHERE id = ?4", t, access_all, db::now_string(), member_id)
        .map_err(|_| AppError::Database)?.run().await?;
    if let Some(cols) = p.get("collections") {
        set_member_collections(&db, &org_id, &member_id, cols).await?;
    }
    touch_org_users(&env, &db, &org_id).await?;
    Ok(Json(json!({})))
}

async fn set_status(env: &Env, claims: &Claims, org_id: &str, member_id: &str, status: i64) -> Result<Json<Value>, AppError> {
    let db = db::get_db(env)?;
    let caller = organizer(&db, org_id, &claims.sub).await?;
    let m = target(&db, org_id, member_id).await?;
    if s(&m, "user_id").as_deref() == Some(claims.sub.as_str()) || (i(&m, "type") == OWNER && i(&caller, "type") != OWNER) {
        return Err(AppError::BadRequest("Not allowed".into()));
    }
    // restore puts a member back to "accepted" when they never had the key, otherwise straight to confirmed
    let next = if status == REVOKED { REVOKED } else if m["akey"].is_string() { CONFIRMED } else { ACCEPTED };
    d1_query!(&db, "UPDATE org_members SET status = ?1, updated_at = ?2 WHERE id = ?3", next, db::now_string(), member_id)
        .map_err(|_| AppError::Database)?.run().await?;
    touch_org_users(&env, &db, org_id).await?;
    log_event(&db, org_id, member_id, if next == REVOKED { "revoke" } else { "grant" }, None, 1, None).await?;
    Ok(Json(json!({})))
}

/// PUT /api/organizations/{org_id}/users/{member_id}/revoke — suspend (1Password: suspend a family member).
#[worker::send]
pub async fn revoke(claims: Claims, State(env): State<Arc<Env>>, Path((org_id, member_id)): Path<(String, String)>) -> Result<Json<Value>, AppError> {
    set_status(&env, &claims, &org_id, &member_id, REVOKED).await
}

/// PUT /api/organizations/{org_id}/users/{member_id}/restore
#[worker::send]
pub async fn restore(claims: Claims, State(env): State<Arc<Env>>, Path((org_id, member_id)): Path<(String, String)>) -> Result<Json<Value>, AppError> {
    set_status(&env, &claims, &org_id, &member_id, CONFIRMED).await
}

/// DELETE /api/organizations/{org_id}/users/{member_id}
#[worker::send]
pub async fn remove(claims: Claims, State(env): State<Arc<Env>>, Path((org_id, member_id)): Path<(String, String)>) -> Result<Json<Value>, AppError> {
    let db = db::get_db(&env)?;
    let caller = organizer(&db, &org_id, &claims.sub).await?;
    let m = target(&db, &org_id, &member_id).await?;
    if i(&m, "type") == OWNER && i(&caller, "type") != OWNER {
        return Err(AppError::BadRequest("Not allowed".into()));
    }
    if s(&m, "user_id").as_deref() == Some(claims.sub.as_str()) {
        return Err(bad("Use leave to remove yourself"));
    }
    touch_org_users(&env, &db, &org_id).await?;
    d1_query!(&db, "DELETE FROM org_members WHERE id = ?1", member_id).map_err(|_| AppError::Database)?.run().await?;
    // The one who is gone has seen the vault key: the organizer's device changes it next (handlers/rotate.rs).
    d1_query!(&db, "UPDATE organizations SET rotate_due = 1 WHERE id = ?1", org_id).map_err(|_| AppError::Database)?.run().await?;
    Ok(Json(json!({})))
}

/// POST /api/organizations/{org_id}/leave
#[worker::send]
pub async fn leave(claims: Claims, State(env): State<Arc<Env>>, Path(org_id): Path<String>) -> Result<Json<Value>, AppError> {
    let db = db::get_db(&env)?;
    let m = member_row(&db, &org_id, &claims.sub).await?.ok_or_else(|| AppError::NotFound("Organization not found".into()))?;
    if i(&m, "type") == OWNER {
        let owners: Value = db.prepare("SELECT COUNT(*) AS n FROM org_members WHERE org_id = ?1 AND type = 0 AND status = 2").bind(&[org_id.clone().into()])?.first(None).await?.ok_or(AppError::Internal)?;
        if i(&owners, "n") <= 1 {
            return Err(bad("Make someone else the owner before leaving"));
        }
    }
    d1_query!(&db, "DELETE FROM org_members WHERE id = ?1", s(&m, "id")).map_err(|_| AppError::Database)?.run().await?;
    // The one who is gone has seen the vault key: the organizer's device changes it next (handlers/rotate.rs).
    d1_query!(&db, "UPDATE organizations SET rotate_due = 1 WHERE id = ?1", org_id).map_err(|_| AppError::Database)?.run().await?;
    db::touch_user_updated_at(&db, &claims.sub, &db::now_string()).await?;
    Ok(Json(json!({})))
}

/// GET /api/users/{user_id}/public-key — only for people who share a family with the caller.
#[worker::send]
pub async fn user_public_key(claims: Claims, State(env): State<Arc<Env>>, Path(user_id): Path<String>) -> Result<Json<Value>, AppError> {
    let db = db::get_db(&env)?;
    let row: Value = db
        .prepare("SELECT u.public_key FROM users u WHERE u.id = ?1 AND (u.id = ?2 OR EXISTS (SELECT 1 FROM org_members a JOIN org_members b ON a.org_id = b.org_id WHERE a.user_id = ?1 AND b.user_id = ?2 AND b.status = 2) OR EXISTS (SELECT 1 FROM emergency_access ea WHERE ea.grantor_id = ?2 AND ea.grantee_id = ?1))")
        .bind(&[user_id.clone().into(), claims.sub.into()])?
        .first(None)
        .await?
        .ok_or_else(|| AppError::NotFound("User not found".into()))?;
    Ok(Json(json!({"object": "userKey", "userId": user_id, "publicKey": row["public_key"]})))
}

/// `accessDays` in a request → the moment access ends (1 to 365 days from now); absent or null = no end date.
fn until(p: &Value) -> Result<Option<String>, AppError> {
    match p.get("accessDays").and_then(|v| v.as_i64()) {
        None => Ok(None),
        Some(n) if (1..=365).contains(&n) => Ok(Some((chrono::Utc::now() + chrono::Duration::days(n)).format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string())),
        Some(_) => Err(bad("accessDays")),
    }
}

/// Appends one row to a team's access log. Each row's hash covers the row before it, so a row cannot be removed
/// or changed without breaking every hash after it; the organizer's device keeps an encrypted checkpoint to compare.
pub async fn log_event(db: &db::Db, org_id: &str, member_id: &str, kind: &str, cipher_id: Option<&str>, count: i64, detail: Option<&str>) -> Result<(), AppError> {
    let last: Option<Value> = db.prepare("SELECT hash FROM org_events WHERE org_id = ?1 ORDER BY seq DESC LIMIT 1").bind(&[org_id.into()])?.first(None).await?;
    let prev = last.and_then(|v| s(&v, "hash")).unwrap_or_default();
    let now = db::now_string();
    let line = [prev.as_str(), org_id, member_id, kind, cipher_id.unwrap_or(""), &count.to_string(), detail.unwrap_or(""), &now].join("|");
    let hash = hex::encode(Sha256::digest(line.as_bytes()));
    d1_query!(db, "INSERT INTO org_events (org_id, member_id, kind, cipher_id, count, detail, created_at, prev, hash) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        org_id, member_id, kind, cipher_id, count, detail, now, prev, hash)
        .map_err(|_| AppError::Database)?.run().await?;
    Ok(())
}

/// What an AI agent account was just handed: every team item on a sync (`cipher_id` None), or the one item it asked for.
pub async fn log_agent_read(db: &db::Db, user_id: &str, cipher_id: Option<&str>) -> Result<(), AppError> {
    let rows: Vec<Value> = db
        .prepare(&format!(
            "SELECT m.id, m.org_id,
                    (SELECT COUNT(*) FROM cipher_access ca JOIN ciphers c ON c.id = ca.cipher_id
                      WHERE ca.user_id = ?1 AND c.organization_id = m.org_id AND c.deleted_at IS NULL AND (?2 IS NULL OR c.id = ?2)) AS n
               FROM org_members m WHERE m.user_id = ?1 AND m.agent = 1 AND m.status = 2 AND {LIVE}"))
        .bind(&[user_id.into(), cipher_id.map(wasm_bindgen::JsValue::from).unwrap_or(wasm_bindgen::JsValue::NULL)])?
        .all()
        .await?
        .results()?;
    for m in rows.iter().filter(|m| i(m, "n") > 0) {
        log_event(db, m["org_id"].as_str().unwrap_or_default(), m["id"].as_str().unwrap_or_default(), "read", cipher_id, i(m, "n"), None).await?;
    }
    Ok(())
}

/// An AI agent account is about to add, change or remove a team item it may edit (`kind` = write | delete).
pub async fn log_agent_write(db: &db::Db, user_id: &str, org_id: Option<&str>, kind: &str, cipher_id: &str) -> Result<(), AppError> {
    let Some(org_id) = org_id else { return Ok(()) };
    let m: Option<Value> = db
        .prepare(&format!(
            "SELECT m.id FROM org_members m WHERE m.user_id = ?1 AND m.org_id = ?2 AND m.agent = 1 AND m.status = 2 AND {LIVE}
                AND EXISTS (SELECT 1 FROM cipher_access ca WHERE ca.cipher_id = ?3 AND ca.user_id = ?1 AND ca.can_edit = 1)"))
        .bind(&[user_id.into(), org_id.into(), cipher_id.into()])?
        .first(None)
        .await?;
    if let Some(m) = m {
        log_event(db, org_id, m["id"].as_str().unwrap_or_default(), kind, Some(cipher_id), 1, None).await?;
    }
    Ok(())
}

/// PUT /api/organizations/{org_id}/users/{member_id}/azet/access {accessDays} — how long this member's access lasts
/// from now (absent = no end date). Written to the log with the new end date.
#[worker::send]
pub async fn set_access(claims: Claims, State(env): State<Arc<Env>>, Path((org_id, member_id)): Path<(String, String)>, Json(p): Json<Value>) -> Result<Json<Value>, AppError> {
    let db = db::get_db(&env)?;
    let caller = organizer(&db, &org_id, &claims.sub).await?;
    let m = target(&db, &org_id, &member_id).await?;
    // an expiry on an owner would end their membership (me()): only an owner sets one
    if i(&m, "type") == OWNER && i(&caller, "type") != OWNER {
        return Err(AppError::BadRequest("Not allowed".into()));
    }
    let end = until(&p)?;
    d1_query!(&db, "UPDATE org_members SET access_until = ?1, updated_at = ?2 WHERE id = ?3 AND org_id = ?4", end, db::now_string(), member_id, org_id)
        .map_err(|_| AppError::Database)?.run().await?;
    touch_org_users(&env, &db, &org_id).await?;
    log_event(&db, &org_id, &member_id, "grant", None, 1, end.as_deref()).await?;
    Ok(Json(json!({"accessUntil": end})))
}

/// GET /api/organizations/{org_id}/azet/access-log — the newest 1,000 rows, oldest first, with the organizer's checkpoint.
#[worker::send]
pub async fn access_log(claims: Claims, State(env): State<Arc<Env>>, Path(org_id): Path<String>) -> Result<Json<Value>, AppError> {
    let db = db::get_db(&env)?;
    organizer(&db, &org_id, &claims.sub).await?;
    let rows: Vec<Value> = db
        .prepare("SELECT * FROM (SELECT seq, member_id, kind, cipher_id, count, detail, created_at, prev, hash FROM org_events WHERE org_id = ?1 ORDER BY seq DESC LIMIT 1000) ORDER BY seq")
        .bind(&[org_id.clone().into()])?
        .all()
        .await?
        .results()?;
    let cp: Option<Value> = db.prepare("SELECT log_checkpoint FROM organizations WHERE id = ?1").bind(&[org_id.clone().into()])?.first(None).await?;
    Ok(Json(json!({
        "organizationId": org_id, "checkpoint": cp.map(|v| v["log_checkpoint"].clone()).unwrap_or(Value::Null),
        "events": rows.iter().map(|e| json!({"seq": e["seq"], "memberId": e["member_id"], "kind": e["kind"], "cipherId": e["cipher_id"], "count": e["count"],
            "detail": e["detail"], "createdAt": e["created_at"], "prev": e["prev"], "hash": e["hash"]})).collect::<Vec<_>>()
    })))
}

/// PUT /api/organizations/{org_id}/azet/access-log/checkpoint {value} — what the organizer's device has checked so far,
/// encrypted with the team key.
#[worker::send]
pub async fn log_checkpoint(claims: Claims, State(env): State<Arc<Env>>, Path(org_id): Path<String>, Json(p): Json<Value>) -> Result<Json<Value>, AppError> {
    let db = db::get_db(&env)?;
    organizer(&db, &org_id, &claims.sub).await?;
    let v = s(&p, "value").ok_or_else(|| bad("value"))?;
    d1_query!(&db, "UPDATE organizations SET log_checkpoint = ?1 WHERE id = ?2", v, org_id).map_err(|_| AppError::Database)?.run().await?;
    Ok(Json(json!({})))
}

/// GET /api/organizations/{org_id}/collections
#[worker::send]
pub async fn collections(claims: Claims, State(env): State<Arc<Env>>, Path(org_id): Path<String>) -> Result<Json<Value>, AppError> {
    let db = db::get_db(&env)?;
    me(&db, &org_id, &claims.sub).await?;
    let all = sync_collections(&db, &claims.sub).await?;
    let data: Vec<Value> = all.into_iter().filter(|c| c["organizationId"].as_str() == Some(org_id.as_str())).collect();
    Ok(Json(json!({"object": "list", "data": data, "continuationToken": null})))
}

/// Bitwarden's collectionAccessDetails: a vault with who can open it. `mine` = the caller's own row in it, if any.
async fn collection_details_json(db: &db::Db, c: &Value, caller: &Value) -> Result<Value, AppError> {
    let users: Vec<Value> = db
        .prepare("SELECT member_id AS id, read_only, hide_passwords, manage FROM collection_members WHERE collection_id = ?1")
        .bind(&[c["id"].as_str().unwrap_or_default().into()])?
        .all()
        .await?
        .results()?;
    let mine = users.iter().find(|u| u["id"] == caller["id"]);
    let all = i(caller, "access_all") == 1;
    let flag = |k: &str| mine.map(|u| i(u, k) == 1).unwrap_or(false);
    Ok(json!({
        "object": "collectionAccessDetails", "id": c["id"], "organizationId": c["org_id"], "name": c["name"], "externalId": null,
        "type": 0, "travelSafe": i(c, "travel_safe") == 1, "groups": [], "unmanaged": false,
        "users": users.iter().map(|u| json!({"id": u["id"], "readOnly": i(u, "read_only") == 1, "hidePasswords": i(u, "hide_passwords") == 1, "manage": i(u, "manage") == 1})).collect::<Vec<_>>(),
        "assigned": all || mine.is_some(), "readOnly": !all && flag("read_only"), "hidePasswords": !all && flag("hide_passwords"), "manage": all || flag("manage"),
    }))
}

/// GET /api/organizations/{org_id}/collections/details — organizers see every vault, members the ones they are in.
#[worker::send]
pub async fn collections_details(claims: Claims, State(env): State<Arc<Env>>, Path(org_id): Path<String>) -> Result<Json<Value>, AppError> {
    let db = db::get_db(&env)?;
    let caller = me(&db, &org_id, &claims.sub).await?;
    let rows: Vec<Value> = db
        .prepare("SELECT c.* FROM collections c WHERE c.org_id = ?1 AND (?2 = 1 OR EXISTS (SELECT 1 FROM collection_members cm WHERE cm.collection_id = c.id AND cm.member_id = ?3)) ORDER BY c.created_at")
        .bind(&[org_id.into(), (i(&caller, "access_all") as f64).into(), caller["id"].as_str().unwrap_or_default().into()])?
        .all()
        .await?
        .results()?;
    let mut data = Vec::new();
    for c in &rows {
        data.push(collection_details_json(&db, c, &caller).await?);
    }
    Ok(Json(json!({"object": "list", "data": data, "continuationToken": null})))
}

/// GET /api/organizations/{org_id}/collections/{cid}/details
#[worker::send]
pub async fn collection_details(claims: Claims, State(env): State<Arc<Env>>, Path((org_id, cid)): Path<(String, String)>) -> Result<Json<Value>, AppError> {
    let db = db::get_db(&env)?;
    let caller = me(&db, &org_id, &claims.sub).await?;
    let c: Value = db
        .prepare("SELECT c.* FROM collections c WHERE c.id = ?1 AND c.org_id = ?2 AND (?3 = 1 OR EXISTS (SELECT 1 FROM collection_members cm WHERE cm.collection_id = c.id AND cm.member_id = ?4))")
        .bind(&[cid.into(), org_id.into(), (i(&caller, "access_all") as f64).into(), caller["id"].as_str().unwrap_or_default().into()])?
        .first(None)
        .await?
        .ok_or_else(|| AppError::NotFound("Collection not found".into()))?;
    Ok(Json(collection_details_json(&db, &c, &caller).await?))
}

/// The lists Bitwarden's Admin Console asks for that AZET Pass has nothing in yet (groups, organization two-step
/// providers, event logs): empty, so the screens load instead of spinning.
#[worker::send]
pub async fn empty_list(claims: Claims, State(env): State<Arc<Env>>, Path(org_id): Path<String>) -> Result<Json<Value>, AppError> {
    let db = db::get_db(&env)?;
    me(&db, &org_id, &claims.sub).await?;
    Ok(Json(json!({"object": "list", "data": [], "continuationToken": null})))
}

/// GET /api/organizations/{org_id}/subscription and …/billing/vnext/self-host/metadata — seats in use, no invoices:
/// AZET Pass is paid for with an AZET license key, not through this screen.
#[worker::send]
pub async fn subscription(claims: Claims, State(env): State<Arc<Env>>, Path(org_id): Path<String>) -> Result<Json<Value>, AppError> {
    let db = db::get_db(&env)?;
    organizer(&db, &org_id, &claims.sub).await?;
    let o: Value = db
        .prepare("SELECT o.*, (SELECT COUNT(*) FROM org_members WHERE org_id = o.id AND type != 5) AS used FROM organizations o WHERE o.id = ?1")
        .bind(&[org_id.into()])?
        .first(None)
        .await?
        .ok_or_else(|| AppError::NotFound("Organization not found".into()))?;
    Ok(Json(json!({
        "object": "organizationSubscription", "id": o["id"], "name": o["name"], "billingEmail": o["billing_email"],
        "seats": o["seats"], "occupiedSeats": o["used"], "organizationOccupiedSeats": o["used"], "isOnSecretsManagerStandalone": false,
        "maxCollections": null, "maxStorageGb": 1, "storageName": null, "storageGb": 0, "planType": 0, "selfHost": true,
        "usePolicies": false, "useGroups": false, "useEvents": false, "useTotp": true, "use2fa": true, "useApi": false, "useResetPassword": true,
        "usersGetPremium": true, "hasPublicAndPrivateKeys": true, "expiration": null, "expirationWithoutGracePeriod": null,
        "subscription": null, "upcomingInvoice": null, "customerDiscount": null,
        "plan": {"object": "plan", "type": 0, "productTier": 1, "name": "AZET Pass", "isAnnual": true, "nameLocalizationKey": "planNameTeams", "descriptionLocalizationKey": "planDescTeams",
                 "canBeUsedByBusiness": true, "hasSelfHost": true, "hasPolicies": false, "hasGroups": false, "hasDirectory": false, "hasEvents": false, "hasTotp": true, "has2fa": true,
                 "hasApi": false, "hasSso": false, "hasResetPassword": true, "usersGetPremium": true, "upgradeSortOrder": 0, "displaySortOrder": 0, "legacyYear": null, "disabled": false,
                 "PasswordManager": {"baseSeats": o["seats"], "maxSeats": o["seats"], "hasAdditionalSeatsOption": false, "hasAdditionalStorageOption": false, "hasPremiumAccessOption": false,
                                     "basePrice": 0, "seatPrice": 0, "premiumAccessOptionPrice": 0, "additionalStoragePricePerGb": 0, "baseStorageGb": 1, "maxCollections": null, "allowSeatAutoscale": false},
                 "SecretsManager": null}
    })))
}

async fn write_collection(env: &Env, db: &db::Db, org_id: &str, cid: &str, p: &Value) -> Result<(), AppError> {
    // The vault must be this family's: an organizer of one family cannot rewrite who sees another family's vault.
    let own: Option<Value> = db.prepare("SELECT 1 FROM collections WHERE id = ?1 AND org_id = ?2").bind(&[cid.into(), org_id.into()])?.first(None).await?;
    if own.is_none() {
        return Err(bad("Vault not found"));
    }
    if let Some(users) = p.get("users").and_then(|u| u.as_array()) {
        d1_query!(db, "DELETE FROM collection_members WHERE collection_id = ?1", cid).map_err(|_| AppError::Database)?.run().await?;
        for u in users {
            let mid = s(u, "id").ok_or_else(|| bad("user id"))?;
            d1_query!(db, "INSERT INTO collection_members (collection_id, member_id, read_only, hide_passwords, manage) SELECT ?1, id, ?3, ?4, ?5 FROM org_members WHERE id = ?2 AND org_id = ?6",
                cid, mid, b(u, "readOnly") as i64, b(u, "hidePasswords") as i64, b(u, "manage") as i64, org_id)
                .map_err(|_| AppError::Database)?.run().await?;
        }
    }
    touch_org_users(env, db, org_id).await
}

/// POST /api/organizations/{org_id}/collections {name, users:[{id, readOnly}], travelSafe}
#[worker::send]
pub async fn create_collection(claims: Claims, State(env): State<Arc<Env>>, Path(org_id): Path<String>, Json(p): Json<Value>) -> Result<Json<Value>, AppError> {
    let db = db::get_db(&env)?;
    let caller = me(&db, &org_id, &claims.sub).await?;
    if i(&caller, "type") == GUEST {
        return Err(AppError::BadRequest("Guests cannot create vaults".into()));
    }
    let cid = Uuid::new_v4().to_string();
    let now = db::now_string();
    let name = s(&p, "name").filter(|n| crate::models::cipher::is_ciphertext(n)).ok_or_else(|| bad("The vault name is missing or not encrypted"))?;
    super::rotate::key_current(&db, Some(&org_id), &claims.device).await?;
    d1_query!(&db, "INSERT INTO collections (id, org_id, name, travel_safe, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?5)",
        cid, org_id, name, b(&p, "travelSafe") as i64, now)
        .map_err(|_| AppError::Database)?.run().await?;
    // a member who makes a vault can always open and manage it
    if i(&caller, "access_all") == 0 {
        let mut p2 = p.clone();
        let mut users = p.get("users").and_then(|u| u.as_array()).cloned().unwrap_or_default();
        users.retain(|u| u["id"] != caller["id"]);
        users.push(json!({"id": caller["id"], "readOnly": false, "manage": true}));
        p2["users"] = Value::Array(users);
        write_collection(&env, &db, &org_id, &cid, &p2).await?;
    } else {
        write_collection(&env, &db, &org_id, &cid, &p).await?;
    }
    let c: Value = db.prepare("SELECT *, 0 AS read_only, 0 AS hide_passwords, 1 AS manage FROM collections WHERE id = ?1").bind(&[cid.into()])?.first(None).await?.ok_or(AppError::Internal)?;
    Ok(Json(collection_json(&c)))
}

async fn may_manage(db: &db::Db, org_id: &str, cid: &str, user_id: &str) -> Result<(), AppError> {
    let m = me(db, org_id, user_id).await?;
    if i(&m, "type") <= ADMIN {
        return Ok(());
    }
    let ok: Option<Value> = db.prepare("SELECT 1 FROM collection_members WHERE collection_id = ?1 AND member_id = ?2 AND manage = 1").bind(&[cid.into(), m["id"].as_str().unwrap_or_default().into()])?.first(None).await?;
    ok.map(|_| ()).ok_or_else(|| AppError::BadRequest("You cannot manage this vault".into()))
}

/// PUT /api/organizations/{org_id}/collections/{cid}
#[worker::send]
pub async fn update_collection(claims: Claims, State(env): State<Arc<Env>>, Path((org_id, cid)): Path<(String, String)>, Json(p): Json<Value>) -> Result<Json<Value>, AppError> {
    let db = db::get_db(&env)?;
    may_manage(&db, &org_id, &cid, &claims.sub).await?;
    if let Some(name) = s(&p, "name") {
        if !crate::models::cipher::is_ciphertext(&name) {
            return Err(bad("The vault name is not encrypted"));
        }
        super::rotate::key_current(&db, Some(&org_id), &claims.device).await?;
    }
    d1_query!(&db, "UPDATE collections SET name = COALESCE(?1, name), travel_safe = COALESCE(?2, travel_safe), updated_at = ?3 WHERE id = ?4 AND org_id = ?5",
        s(&p, "name"), p.get("travelSafe").and_then(|x| x.as_bool()).map(|x| x as i64), db::now_string(), cid, org_id)
        .map_err(|_| AppError::Database)?.run().await?;
    write_collection(&env, &db, &org_id, &cid, &p).await?;
    Ok(Json(json!({"id": cid})))
}

/// DELETE /api/organizations/{org_id}/collections/{cid} — its items move to the trash of nobody: they are deleted
/// with the vault like in 1Password, so the app asks first.
#[worker::send]
pub async fn delete_collection(claims: Claims, State(env): State<Arc<Env>>, Path((org_id, cid)): Path<(String, String)>) -> Result<Json<Value>, AppError> {
    let db = db::get_db(&env)?;
    may_manage(&db, &org_id, &cid, &claims.sub).await?;
    d1_query!(&db, "DELETE FROM ciphers WHERE organization_id = ?1 AND id IN (SELECT cipher_id FROM collection_ciphers WHERE collection_id = ?2) AND id NOT IN (SELECT cipher_id FROM collection_ciphers WHERE collection_id != ?2)", org_id, cid)
        .map_err(|_| AppError::Database)?.run().await?;
    d1_query!(&db, "DELETE FROM collections WHERE id = ?1 AND org_id = ?2", cid, org_id).map_err(|_| AppError::Database)?.run().await?;
    touch_org_users(&env, &db, &org_id).await?;
    Ok(Json(json!({})))
}

/// Checks that the user may put items into every listed collection of the organization.
pub async fn check_collections_writable(db: &db::Db, org_id: &str, user_id: &str, ids: &[String]) -> Result<(), AppError> {
    let m = me(db, org_id, user_id).await?;
    if ids.is_empty() {
        return Err(bad("Pick a shared vault"));
    }
    for cid in ids {
        let ok: Option<Value> = if i(&m, "access_all") == 1 {
            db.prepare("SELECT 1 FROM collections WHERE id = ?1 AND org_id = ?2").bind(&[cid.as_str().into(), org_id.into()])?.first(None).await?
        } else {
            db.prepare("SELECT 1 FROM collection_members cm JOIN collections c ON c.id = cm.collection_id WHERE cm.collection_id = ?1 AND c.org_id = ?2 AND cm.member_id = ?3 AND cm.read_only = 0")
                .bind(&[cid.as_str().into(), org_id.into(), m["id"].as_str().unwrap_or_default().into()])?.first(None).await?
        };
        if ok.is_none() {
            return Err(AppError::BadRequest("You cannot add items to this vault".into()));
        }
    }
    Ok(())
}

pub async fn set_cipher_collections(db: &db::Db, cipher_id: &str, ids: &[String]) -> Result<(), AppError> {
    d1_query!(db, "DELETE FROM collection_ciphers WHERE cipher_id = ?1", cipher_id).map_err(|_| AppError::Database)?.run().await?;
    for cid in ids {
        d1_query!(db, "INSERT INTO collection_ciphers (collection_id, cipher_id) VALUES (?1, ?2)", cid, cipher_id).map_err(|_| AppError::Database)?.run().await?;
    }
    Ok(())
}

/// PUT /api/ciphers/{id}/share {cipher, collectionIds} — a personal item moves into a shared vault. The client has
/// Moves one personal item of `user` into an organization's vaults; the answer is the whole item.
async fn share_one(env: &Env, db: &db::Db, claims: &Claims, id: &str, cipher: &Value, ids: &[String]) -> Result<Value, AppError> {
    let user = claims.sub.as_str();
    let org_id = s(cipher, "organizationId").ok_or_else(|| bad("organizationId"))?;
    super::rotate::key_current(db, Some(&org_id), &claims.device).await?;
    check_collections_writable(db, &org_id, user, ids).await?;
    let owned: Option<Value> = db.prepare("SELECT 1 FROM ciphers WHERE id = ?1 AND user_id = ?2 AND organization_id IS NULL").bind(&[id.into(), user.into()])?.first(None).await?;
    if owned.is_none() {
        return Err(AppError::NotFound("Cipher not found".into()));
    }
    let data = crate::models::cipher::CipherData::from_share_payload(cipher)?;
    let now = db::now_string();
    d1_query!(db, "UPDATE ciphers SET user_id = NULL, organization_id = ?1, data = ?2, folder_id = NULL, updated_at = ?3 WHERE id = ?4 AND user_id = ?5 AND organization_id IS NULL",
        org_id, data, now, id, user)
        .map_err(|_| AppError::Database)?.run().await?;
    set_cipher_collections(db, id, ids).await?;
    touch_org_users(env, db, &org_id).await?;
    log_agent_write(db, user, Some(&org_id), "write", id).await?; // an AI account putting something into the vault is on the record
    // The clients read the answer as the whole item (type, name, fields…): a bare id made them report "failed to
    // share" for a share that had worked.
    let shared: crate::models::cipher::Cipher = super::ciphers::fetch_cipher_for_user(db, id, user).await?.into();
    let mut answer = serde_json::to_value(shared).map_err(|_| AppError::Internal)?;
    answer["collectionIds"] = json!(ids);
    Ok(answer)
}

fn collection_ids(p: &Value) -> Vec<String> {
    p.get("collectionIds").and_then(|c| c.as_array()).cloned().unwrap_or_default().iter().filter_map(|x| x.as_str().map(String::from)).collect()
}

/// PUT|POST /api/ciphers/{id}/share {cipher, collectionIds} — a personal item becomes a shared one.
#[worker::send]
pub async fn share_cipher(claims: Claims, State(env): State<Arc<Env>>, Path(id): Path<String>, Json(p): Json<Value>) -> Result<Json<Value>, AppError> {
    let db = db::get_db(&env)?;
    let cipher = p.get("cipher").cloned().ok_or_else(|| bad("cipher"))?;
    Ok(Json(share_one(&env, &db, &claims, &id, &cipher, &collection_ids(&p)).await?))
}

/// PUT|POST /api/ciphers/share {ciphers: [{id, …}], collectionIds} — what the web vault's "Assign to collections" sends.
#[worker::send]
pub async fn share_ciphers(claims: Claims, State(env): State<Arc<Env>>, Json(p): Json<Value>) -> Result<Json<Value>, AppError> {
    let db = db::get_db(&env)?;
    let ids = collection_ids(&p);
    let mut data = Vec::new();
    for cipher in p.get("ciphers").and_then(|c| c.as_array()).cloned().unwrap_or_default() {
        let id = s(&cipher, "id").ok_or_else(|| bad("id"))?;
        data.push(share_one(&env, &db, &claims, &id, &cipher, &ids).await?);
    }
    Ok(Json(json!({"object": "list", "data": data, "continuationToken": null})))
}

/// PUT /api/ciphers/{id}/unshare {cipher} — an organizer takes one shared item back into their own vault. The client
/// re-encrypts it from the team key to the organizer's own key; from then on no other member receives it.
#[worker::send]
pub async fn unshare_cipher(claims: Claims, State(env): State<Arc<Env>>, Path(id): Path<String>, Json(p): Json<Value>) -> Result<Json<Value>, AppError> {
    let db = db::get_db(&env)?;
    let row: Value = db.prepare("SELECT organization_id FROM ciphers WHERE id = ?1").bind(&[id.clone().into()])?.first(None).await?
        .ok_or_else(|| AppError::NotFound("Cipher not found".into()))?;
    let org_id = s(&row, "organization_id").ok_or_else(|| bad("Not a shared item"))?;
    organizer(&db, &org_id, &claims.sub).await?;
    // attachment keys are wrapped with the item's key and are not part of this payload: refuse rather than orphan them
    let files: Option<Value> = db.prepare("SELECT 1 FROM attachments WHERE cipher_id = ?1 LIMIT 1").bind(&[id.clone().into()])?.first(None).await?;
    if files.is_some() {
        return Err(bad("This item has attachments"));
    }
    let cipher = p.get("cipher").cloned().ok_or_else(|| bad("cipher"))?;
    let data = crate::models::cipher::CipherData::from_share_payload(&cipher)?;
    // folder and favourite on a shared item are shared fields: the personal item starts without them
    d1_query!(&db, "UPDATE ciphers SET user_id = ?1, organization_id = NULL, data = ?2, folder_id = NULL, favorite = 0, updated_at = ?3 WHERE id = ?4 AND organization_id = ?5",
        claims.sub, data, db::now_string(), id, org_id)
        .map_err(|_| AppError::Database)?.run().await?;
    set_cipher_collections(&db, &id, &[]).await?;
    touch_org_users(&env, &db, &org_id).await?; // after the change: a member who syncs now already misses the item
    Ok(Json(json!({"id": id})))
}

/// Puts a shared item into exactly `collectionIds`. Every vault added or taken away must be one the caller may write
/// to; vaults the caller cannot write to are left as they are (clients send them back unchanged). Returns whether the
/// caller still has the item afterwards.
async fn assign_collections(env: &Env, db: &db::Db, user: &str, id: &str, p: &Value) -> Result<bool, AppError> {
    let row: Value = db.prepare("SELECT organization_id FROM ciphers WHERE id = ?1 AND id IN (SELECT cipher_id FROM cipher_access WHERE user_id = ?2 AND can_edit = 1)")
        .bind(&[id.into(), user.into()])?.first(None).await?.ok_or_else(|| AppError::NotFound("Cipher not found".into()))?;
    let org_id = s(&row, "organization_id").ok_or_else(|| bad("Not a shared item"))?;
    let mut ids = collection_ids(p);
    ids.sort();
    ids.dedup();
    if ids.is_empty() {
        return Err(bad("Pick a shared vault"));
    }
    let current: Vec<String> = db.prepare("SELECT collection_id FROM collection_ciphers WHERE cipher_id = ?1").bind(&[id.into()])?.all().await?.results::<Value>()?
        .iter().filter_map(|r| s(r, "collection_id")).collect();
    let changed: Vec<String> = ids.iter().filter(|c| !current.contains(c)).chain(current.iter().filter(|c| !ids.contains(c))).cloned().collect();
    if !changed.is_empty() {
        check_collections_writable(db, &org_id, user, &changed).await?;
    }
    log_agent_write(db, user, Some(&org_id), "write", id).await?;
    set_cipher_collections(db, id, &ids).await?;
    d1_query!(db, "UPDATE ciphers SET updated_at = ?1 WHERE id = ?2", db::now_string(), id).map_err(|_| AppError::Database)?.run().await?;
    touch_org_users(env, db, &org_id).await?;
    let still: Option<Value> = db.prepare("SELECT 1 FROM cipher_access WHERE cipher_id = ?1 AND user_id = ?2").bind(&[id.into(), user.into()])?.first(None).await?;
    Ok(still.is_some())
}

/// PUT|POST /api/ciphers/{id}/collections {collectionIds} (and the Admin Console's collections-admin)
#[worker::send]
pub async fn cipher_collections(claims: Claims, State(env): State<Arc<Env>>, Path(id): Path<String>, Json(p): Json<Value>) -> Result<Json<Value>, AppError> {
    let db = db::get_db(&env)?;
    assign_collections(&env, &db, &claims.sub, &id, &p).await?;
    Ok(Json(json!({})))
}

/// PUT /api/ciphers/{id}/collections_v2 {collectionIds} — what the web vault and desktop (Bitwarden SDK) send for
/// "Assign to collections"; the answer is Bitwarden's OptionalCipherDetails.
#[worker::send]
pub async fn cipher_collections_v2(claims: Claims, State(env): State<Arc<Env>>, Path(id): Path<String>, Json(p): Json<Value>) -> Result<Json<Value>, AppError> {
    let db = db::get_db(&env)?;
    if !assign_collections(&env, &db, &claims.sub, &id, &p).await? {
        return Ok(Json(json!({"object": "optionalCipherDetails", "unavailable": true, "cipher": null})));
    }
    let mut cipher: crate::models::cipher::Cipher = super::ciphers::fetch_cipher_for_user(&db, &id, &claims.sub).await?.into();
    super::ciphers::set_access_flags(&db, &mut cipher, &claims.sub).await?;
    let mut ids = collection_ids(&p);
    ids.sort();
    ids.dedup();
    cipher.collection_ids = Some(ids);
    Ok(Json(json!({"object": "optionalCipherDetails", "unavailable": false, "cipher": cipher})))
}

/// PUT /api/organizations/{org_id}/users/{user_id}/reset-password-enrollment {resetPasswordKey, masterPasswordHash}
#[worker::send]
pub async fn enroll_recovery(claims: Claims, State(env): State<Arc<Env>>, Path((org_id, user_id)): Path<(String, String)>, Json(p): Json<Value>) -> Result<Json<Value>, AppError> {
    if user_id != claims.sub {
        return Err(AppError::BadRequest("Not allowed".into()));
    }
    let db = db::get_db(&env)?;
    let m = member_row(&db, &org_id, &claims.sub).await?.ok_or_else(|| AppError::NotFound("Organization not found".into()))?;
    let key = s(&p, "resetPasswordKey");
    if key.is_some() {
        crate::handlers::accounts::checked_user(&db, &claims.sub, &s(&p, "masterPasswordHash").unwrap_or_default()).await?;
    }
    d1_query!(&db, "UPDATE org_members SET reset_password_key = ?1, updated_at = ?2 WHERE id = ?3", key, db::now_string(), s(&m, "id"))
        .map_err(|_| AppError::Database)?.run().await?;
    Ok(Json(json!({})))
}

async fn recoverable(db: &db::Db, org_id: &str, member_id: &str, caller_id: &str) -> Result<Value, AppError> {
    let caller = organizer(db, org_id, caller_id).await?;
    let m = target(db, org_id, member_id).await?;
    if !m["reset_password_key"].is_string() || i(&m, "status") != CONFIRMED {
        return Err(bad("This member has not turned on family recovery"));
    }
    if i(&m, "type") < i(&caller, "type") || (i(&m, "type") == OWNER && i(&caller, "type") != OWNER) || s(&m, "user_id").as_deref() == Some(caller_id) {
        return Err(AppError::BadRequest("Not allowed".into()));
    }
    Ok(m)
}

/// GET /api/organizations/{org_id}/users/{member_id}/reset-password-details
#[worker::send]
pub async fn recovery_details(claims: Claims, State(env): State<Arc<Env>>, Path((org_id, member_id)): Path<(String, String)>) -> Result<Json<Value>, AppError> {
    let db = db::get_db(&env)?;
    let m = recoverable(&db, &org_id, &member_id, &claims.sub).await?;
    let u: Value = db.prepare("SELECT u.kdf_type, u.kdf_iterations, u.kdf_memory, u.kdf_parallelism, u.email, o.private_key FROM users u, organizations o WHERE u.id = ?1 AND o.id = ?2")
        .bind(&[m["user_id"].as_str().unwrap_or_default().into(), org_id.into()])?.first(None).await?.ok_or(AppError::Internal)?;
    Ok(Json(json!({"object": "organizationUserResetPasswordDetails", "organizationUserId": member_id, "email": u["email"],
        "kdf": u["kdf_type"], "kdfIterations": u["kdf_iterations"], "kdfMemory": u["kdf_memory"], "kdfParallelism": u["kdf_parallelism"],
        "resetPasswordKey": m["reset_password_key"], "encryptedPrivateKey": u["private_key"]})))
}

/// PUT /api/organizations/{org_id}/users/{member_id}/reset-password {newMasterPasswordHash, key}
/// The organizer sets a temporary account password for the member (the member's user key, re-wrapped with it).
/// All of the member's sessions end; the app asks them to choose their own password on next unlock.
#[worker::send]
pub async fn recover(claims: Claims, State(env): State<Arc<Env>>, Path((org_id, member_id)): Path<(String, String)>, Json(p): Json<Value>) -> Result<Json<Value>, AppError> {
    let db = db::get_db(&env)?;
    let m = recoverable(&db, &org_id, &member_id, &claims.sub).await?;
    let hash = s(&p, "newMasterPasswordHash").ok_or_else(|| bad("newMasterPasswordHash"))?;
    let key = s(&p, "key").ok_or_else(|| bad("key"))?;
    let salt = crate::crypto::generate_salt()?;
    let iters = crate::handlers::server_password_iterations(&env);
    let stored = crate::crypto::hash_password_for_storage(&hash, &salt, iters).await?;
    let uid = s(&m, "user_id").unwrap_or_default();
    d1_query!(&db, "UPDATE users SET master_password_hash = ?1, password_salt = ?2, password_iterations = ?3, key = ?4, api_key = NULL, security_stamp = ?5, updated_at = ?6 WHERE id = ?7",
        stored, salt, iters as i64, key, Uuid::new_v4().to_string(), db::now_string(), uid)
        .map_err(|_| AppError::Database)?.run().await?;
    d1_query!(&db, "DELETE FROM devices WHERE user_id = ?1", uid).map_err(|_| AppError::Database)?.run().await?;
    Ok(Json(json!({})))
}

/// POST /api/azet/travel-mode {enabled, masterPasswordHash} — while on, only travel-safe items and vaults sync.
#[worker::send]
pub async fn travel_mode(claims: Claims, State(env): State<Arc<Env>>, Json(p): Json<Value>) -> Result<Json<Value>, AppError> {
    let db = db::get_db(&env)?;
    crate::handlers::accounts::checked_user(&db, &claims.sub, &s(&p, "masterPasswordHash").unwrap_or_default()).await?;
    let now = db::now_string();
    d1_query!(&db, "UPDATE users SET travel_mode = ?1, updated_at = ?2 WHERE id = ?3", b(&p, "enabled") as i64, now, claims.sub)
        .map_err(|_| AppError::Database)?.run().await?;
    Ok(Json(json!({"travelMode": b(&p, "enabled")})))
}

/// PUT /api/ciphers/{id}/travel-safe {travelSafe} — personal items (shared vaults are marked as a whole).
#[worker::send]
pub async fn travel_safe(claims: Claims, State(env): State<Arc<Env>>, Path(id): Path<String>, Json(p): Json<Value>) -> Result<Json<Value>, AppError> {
    let db = db::get_db(&env)?;
    let now = db::now_string();
    d1_query!(&db, "UPDATE ciphers SET travel_safe = ?1, updated_at = ?2 WHERE id = ?3 AND user_id = ?4", b(&p, "travelSafe") as i64, now, id, claims.sub)
        .map_err(|_| AppError::Database)?.run().await?;
    db::touch_user_updated_at(&db, &claims.sub, &now).await?;
    Ok(Json(json!({})))
}
