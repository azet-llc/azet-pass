use axum::{
    routing::{delete, get, post, put},
    Router,
};
use std::sync::Arc;
use worker::Env;

use crate::handlers::{
    accounts, attachments, auth_requests, azet, ciphers, config, devices, domains,
    emergency_access, family, folders, identity, import, login_recipes, meta, rotate, sends, sync, twofactor, webauth,
};

pub fn api_router(env: Env) -> Router {
    let app_state = Arc::new(env);

    Router::new()
        // Identity/Auth routes
        .route("/identity/accounts/prelogin", post(accounts::prelogin))
        .route(
            "/identity/accounts/prelogin/password",
            post(accounts::prelogin),
        )
        .route("/identity/accounts/register", post(accounts::register))
        .route(
            "/identity/accounts/register/finish",
            post(accounts::register),
        )
        .route("/identity/connect/token", post(identity::token))
        // Main data sync route
        .route("/api/sync", get(sync::get_sync_data))
        // For on-demand sync checks
        .route("/api/accounts/revision-date", get(accounts::revision_date))
        .route("/api/accounts/password-hint", post(accounts::password_hint))
        .route("/api/accounts/subscription", get(accounts::subscription))
        .route(
            "/api/accounts/verify-password",
            post(accounts::verify_password),
        )
        .route("/api/accounts/email-token", post(accounts::email_token))
        .route("/api/accounts/email", post(accounts::change_email))
        .route("/api/accounts/api-key", post(accounts::api_key))
        .route(
            "/api/accounts/rotate-api-key",
            post(accounts::rotate_api_key),
        )
        .route("/api/accounts/license", post(azet::post_license))
        .route("/icons/{domain}/icon.png", get(azet::icon))
        .route("/api/plans/premium", get(azet::premium_plan))
        .route("/api/azet/terms", get(azet::get_terms).post(azet::post_terms))
        .route(
            "/api/accounts/key-management/user-key-id",
            post(azet::post_user_key_id),
        )
        .route("/api/tasks", get(accounts::get_tasks))
        .route("/api/accounts/profile", get(accounts::get_profile))
        .route("/api/accounts/profile", post(accounts::post_profile))
        .route("/api/accounts/profile", put(accounts::put_profile))
        .route("/api/accounts/avatar", put(accounts::put_avatar))
        // Delete account
        .route("/api/accounts", delete(accounts::delete_account))
        .route("/api/accounts/delete", post(accounts::delete_account))
        // Set KDF
        .route("/api/accounts/kdf", post(accounts::post_kdf))
        // Change password
        .route("/api/accounts/password", post(accounts::post_password))
        // Log out all sessions via security stamp rotation
        .route("/api/accounts/security-stamp", post(accounts::post_sstamp))
        // Rotate encryption keys
        .route(
            "/api/accounts/key-management/rotate-user-account-keys",
            post(accounts::post_rotatekey),
        )
        // Auth requests (login with device)
        .route(
            "/api/auth-requests",
            get(auth_requests::get_auth_requests).post(auth_requests::post_auth_request),
        )
        .route(
            "/api/auth-requests/pending",
            get(auth_requests::get_auth_requests_pending),
        )
        .route(
            "/api/auth-requests/{id}/response",
            get(auth_requests::get_auth_request_response),
        )
        .route(
            "/api/auth-requests/{id}",
            get(auth_requests::get_auth_request).put(auth_requests::put_auth_request),
        )
        // Ciphers CRUD
        .route("/api/ciphers", get(ciphers::list_ciphers))
        .route("/api/ciphers", post(ciphers::create_cipher_simple))
        .route("/api/ciphers/create", post(ciphers::create_cipher))
        .route("/api/ciphers/import", post(import::import_data))
        .route("/api/ciphers/{id}", get(ciphers::get_cipher))
        .route(
            "/api/ciphers/{id}/details",
            get(ciphers::get_cipher_details),
        )
        // Attachments
        .route(
            "/api/ciphers/{id}/attachment/v2",
            post(attachments::create_attachment_v2),
        )
        // Note: Azure upload/download routes are intercepted in handlers::streaming (zero-copy)
        // PUT /api/ciphers/{id}/attachment/{attachment_id}/azure-upload
        // GET /api/ciphers/{id}/attachment/{attachment_id}/download?token=...
        .route(
            "/api/ciphers/{id}/attachment",
            post(attachments::upload_attachment_legacy),
        )
        .route(
            "/api/ciphers/{id}/attachment/{attachment_id}",
            post(attachments::upload_attachment_v2_data),
        )
        .route(
            "/api/ciphers/{id}/attachment/{attachment_id}",
            get(attachments::get_attachment),
        )
        .route(
            "/api/ciphers/{id}/attachment/{attachment_id}",
            delete(attachments::delete_attachment),
        )
        .route(
            "/api/ciphers/{id}/attachment/{attachment_id}/delete",
            post(attachments::delete_attachment_post),
        )
        .route("/api/ciphers/{id}", put(ciphers::update_cipher))
        .route("/api/ciphers/{id}", post(ciphers::update_cipher))
        // Cipher soft delete (PUT sets deleted_at timestamp)
        .route("/api/ciphers/{id}/delete", put(ciphers::soft_delete_cipher))
        // Cipher hard delete (DELETE/POST permanently removes cipher)
        .route("/api/ciphers/{id}", delete(ciphers::hard_delete_cipher))
        .route(
            "/api/ciphers/{id}/delete",
            post(ciphers::hard_delete_cipher),
        )
        // Partial update for folder/favorite
        .route(
            "/api/ciphers/{id}/partial",
            put(ciphers::update_cipher_partial),
        )
        .route(
            "/api/ciphers/{id}/partial",
            post(ciphers::update_cipher_partial),
        )
        // Cipher bulk soft delete
        .route(
            "/api/ciphers/delete",
            put(ciphers::soft_delete_ciphers_bulk),
        )
        // Cipher bulk hard delete
        .route(
            "/api/ciphers/delete",
            post(ciphers::hard_delete_ciphers_bulk),
        )
        .route("/api/ciphers", delete(ciphers::hard_delete_ciphers_bulk))
        // Cipher restore (clears deleted_at)
        .route("/api/ciphers/{id}/restore", put(ciphers::restore_cipher))
        // Cipher bulk restore
        .route("/api/ciphers/restore", put(ciphers::restore_ciphers_bulk))
        // Cipher archive (sets archived_at)
        .route("/api/ciphers/{id}/archive", put(ciphers::archive_cipher))
        .route(
            "/api/ciphers/{id}/unarchive",
            put(ciphers::unarchive_cipher),
        )
        // Cipher bulk archive
        .route("/api/ciphers/archive", put(ciphers::archive_ciphers_bulk))
        .route(
            "/api/ciphers/unarchive",
            put(ciphers::unarchive_ciphers_bulk),
        )
        // Move ciphers to folder
        .route("/api/ciphers/move", post(ciphers::move_cipher_selected))
        .route("/api/ciphers/move", put(ciphers::move_cipher_selected))
        // Purge vault - delete all ciphers and folders (requires password verification)
        .route("/api/ciphers/purge", post(ciphers::purge_vault))
        // Folders CRUD
        .route("/api/folders", get(folders::list_folders))
        .route("/api/folders", post(folders::create_folder))
        .route("/api/folders/{id}", get(folders::get_folder))
        .route("/api/folders/{id}", put(folders::update_folder))
        .route("/api/folders/{id}", delete(folders::delete_folder))
        .route("/api/folders/{id}/delete", post(folders::delete_folder))
        // Sends
        .route("/api/sends", get(sends::list_sends))
        .route("/api/sends", post(sends::create_text_send))
        .route("/api/sends/file/v2", post(sends::create_file_send_v2))
        .route("/api/sends/file", post(sends::create_file_send_legacy))
        .route(
            "/api/sends/{send_id}/file/{file_id}",
            post(sends::upload_file_send_direct),
        )
        .route("/api/sends/{send_id}", get(sends::get_send))
        .route("/api/sends/{send_id}", put(sends::update_send))
        .route("/api/sends/{send_id}", delete(sends::delete_send))
        .route(
            "/api/sends/{send_id}/remove-password",
            put(sends::remove_password),
        )
        // Send anonymous access with a short-lived Bearer token.
        .route("/api/sends/access", post(sends::access_send_with_token))
        .route(
            "/api/sends/access/file/{file_id}",
            post(sends::access_file_send_with_token),
        )
        // Legacy Send anonymous access (body password behavior is retained).
        .route("/api/sends/access/{access_id}", post(sends::access_send))
        .route(
            "/api/sends/{send_id}/access/file/{file_id}",
            post(sends::access_file_send),
        )
        .route("/api/config", get(config::config))
        .route("/api/login-recipes", get(login_recipes::login_recipes))
        // Meta endpoints (mirrors a subset of vaultwarden core/mod.rs)
        .route("/api/alive", get(meta::alive))
        .route("/api/now", get(meta::now))
        .route("/api/version", get(meta::version))
        .route("/api/hibp/breach", get(meta::hibp_breach))
        // Settings (stubbed)
        .route("/api/settings/domains", get(domains::get_domains))
        .route("/api/settings/domains", post(domains::post_domains))
        .route("/api/settings/domains", put(domains::put_domains))
        // Emergency access (handlers/emergency_access.rs)
        .route("/api/emergency-access/trusted", get(emergency_access::get_trusted_contacts))
        .route("/api/emergency-access/granted", get(emergency_access::get_granted_access))
        .route("/api/emergency-access/invite", post(emergency_access::invite))
        .route(
            "/api/emergency-access/{id}",
            get(emergency_access::get_one)
                .put(emergency_access::update)
                .post(emergency_access::update)
                .delete(emergency_access::delete),
        )
        .route("/api/emergency-access/{id}/delete", post(emergency_access::delete))
        .route("/api/emergency-access/{id}/reinvite", post(emergency_access::reinvite))
        .route("/api/emergency-access/{id}/accept", post(emergency_access::accept))
        .route("/api/emergency-access/{id}/confirm", post(emergency_access::confirm))
        .route("/api/emergency-access/{id}/initiate", post(emergency_access::initiate))
        .route("/api/emergency-access/{id}/approve", post(emergency_access::approve))
        .route("/api/emergency-access/{id}/reject", post(emergency_access::reject))
        .route("/api/emergency-access/{id}/view", post(emergency_access::view))
        .route("/api/emergency-access/{id}/takeover", post(emergency_access::takeover))
        .route("/api/emergency-access/{id}/password", post(emergency_access::password))
        .route("/api/emergency-access/{id}/policies", get(emergency_access::policies))
        // Devices (stub - device tracking not implemented, JWT-based auth)
        .route("/api/azet/device-approval", get(devices::approval_status).post(devices::set_approval))
        .route("/api/azet/device-approval/{identifier}/approve", post(devices::approve_device))
        .route("/api/azet/device-approval/{identifier}/deny", post(devices::deny_device))
        .route("/api/devices", get(devices::get_devices))
        .route("/api/devices/{id}/deactivate", post(devices::deactivate))
        .route("/api/devices/knowndevice", get(devices::get_known_device))
        .route(
            "/api/devices/identifier/{device_id}",
            get(devices::get_device),
        )
        .route(
            "/api/devices/identifier/{device_id}/token",
            post(devices::post_device_token),
        )
        .route(
            "/api/devices/identifier/{device_id}/token",
            put(devices::put_device_token),
        )
        .route(
            "/api/devices/identifier/{device_id}/clear-token",
            put(devices::put_clear_device_token),
        )
        .route(
            "/api/devices/identifier/{device_id}/clear-token",
            post(devices::post_clear_device_token),
        )
        // Passkey sign-in to the account (handlers/webauth.rs)
        .route(
            "/api/webauthn",
            get(webauth::get_webauthn_credentials).post(webauth::save_credential).put(webauth::update_credential),
        )
        .route("/api/webauthn/attestation-options", post(webauth::attestation_options))
        .route("/api/webauthn/assertion-options", post(webauth::update_assertion_options))
        .route("/api/webauthn/{id}/delete", post(webauth::delete_credential))
        .route("/identity/accounts/webauthn/assertion-options", get(webauth::login_assertion_options))
        // Two-factor authentication
        .route("/api/two-factor", get(twofactor::get_twofactor))
        .route(
            "/api/two-factor/get-authenticator",
            post(twofactor::get_authenticator),
        )
        .route(
            "/api/two-factor/authenticator",
            post(twofactor::activate_authenticator),
        )
        .route(
            "/api/two-factor/authenticator",
            put(twofactor::activate_authenticator_put),
        )
        .route(
            "/api/two-factor/authenticator",
            delete(twofactor::disable_authenticator),
        )
        .route(
            "/api/two-factor/disable",
            post(twofactor::disable_twofactor),
        )
        .route(
            "/api/two-factor/disable",
            put(twofactor::disable_twofactor_put),
        )
        .route("/api/two-factor/get-recover", post(twofactor::get_recover))
        // AZET families (Bitwarden organization wire shape)
        .route("/api/organizations", post(family::create))
        .route("/api/organizations/{org_id}", get(family::get).put(family::rename))
        .route("/api/organizations/{org_id}/keys", get(family::keys))
        .route("/api/organizations/{org_id}/public-key", get(family::public_key))
        .route("/api/organizations/{org_id}/leave", post(family::leave))
        .route("/api/organizations/{org_id}/users", get(family::members))
        // the Admin Console's vault dialogs ask for the short member list; the full one carries every field it reads
        .route("/api/organizations/{org_id}/users/mini-details", get(family::members))
        .route("/api/organizations/{org_id}/users/invite", post(family::invite))
        .route("/api/organizations/{org_id}/users/{member_id}", put(family::update_member).delete(family::remove))
        .route("/api/organizations/{org_id}/users/{member_id}/reinvite", post(family::reinvite))
        .route("/api/organizations/{org_id}/users/{member_id}/accept", post(family::accept))
        .route("/api/organizations/{org_id}/users/{member_id}/confirm", post(family::confirm))
        .route("/api/organizations/{org_id}/users/{member_id}/revoke", put(family::revoke))
        .route("/api/organizations/{org_id}/users/{member_id}/restore", put(family::restore))
        .route("/api/organizations/{org_id}/users/{member_id}/reset-password-enrollment", put(family::enroll_recovery))
        .route("/api/organizations/{org_id}/users/{member_id}/reset-password-details", get(family::recovery_details))
        .route("/api/organizations/{org_id}/users/{member_id}/reset-password", put(family::recover))
        .route("/api/organizations/{org_id}/collections", get(family::collections).post(family::create_collection))
        .route("/api/organizations/{org_id}/collections/{cid}", put(family::update_collection).delete(family::delete_collection))
        .route("/api/organizations/{org_id}/collections/details", get(family::collections_details))
        .route("/api/organizations/{org_id}/users/{member_id}/azet/access", put(family::set_access))
        .route("/api/organizations/{org_id}/azet/access-log", get(family::access_log))
        .route("/api/organizations/{org_id}/azet/license", get(family::team_license).post(family::set_team_license))
        .route("/api/organizations/{org_id}/azet/rotation", get(rotate::rotation))
        .route("/api/organizations/{org_id}/azet/rotate-key", post(rotate::rotate))
        .route("/api/organizations/{org_id}/azet/pins", put(rotate::set_pins))
        .route("/api/organizations/{org_id}/azet/access-log/checkpoint", put(family::log_checkpoint))
        .route("/api/organizations/{org_id}/collections/{cid}/details", get(family::collection_details))
        .route("/api/organizations/{org_id}/groups", get(family::empty_list))
        .route("/api/organizations/{org_id}/two-factor", get(family::empty_list))
        .route("/api/organizations/{org_id}/events", get(family::empty_list))
        .route("/api/organizations/{org_id}/subscription", get(family::subscription))
        .route("/api/organizations/{org_id}/billing/vnext/self-host/metadata", get(family::subscription))
        .route("/api/ciphers/organization-details", get(ciphers::organization_details))
        .route("/api/users/{user_id}/public-key", get(family::user_public_key))
        .route("/api/azet/invites/{member_id}/{token}", get(family::invite_preview))
        .route("/api/azet/travel-mode", post(family::travel_mode))
        // Bitwarden's Admin Console calls the "-admin" twins of the item routes; an organizer already has every team
        // item through cipher_access, so they are the same handlers.
        .route("/api/ciphers/admin", post(ciphers::create_cipher))
        .route("/api/ciphers/{id}/admin", get(ciphers::get_cipher).put(ciphers::update_cipher).post(ciphers::update_cipher).delete(ciphers::hard_delete_cipher))
        .route("/api/ciphers/{id}/delete-admin", put(ciphers::soft_delete_cipher))
        .route("/api/ciphers/{id}/restore-admin", put(ciphers::restore_cipher))
        .route("/api/ciphers/{id}/collections-admin", put(family::cipher_collections).post(family::cipher_collections))
        .route("/api/ciphers/share", put(family::share_ciphers).post(family::share_ciphers))
        .route("/api/ciphers/{id}/share", put(family::share_cipher).post(family::share_cipher))
        .route("/api/ciphers/{id}/unshare", put(family::unshare_cipher))
        .route("/api/ciphers/{id}/collections", put(family::cipher_collections).post(family::cipher_collections))
        .route("/api/ciphers/{id}/collections_v2", put(family::cipher_collections_v2).post(family::cipher_collections_v2))
        .route("/api/ciphers/{id}/travel-safe", put(family::travel_safe))
        .with_state(app_state)
}
