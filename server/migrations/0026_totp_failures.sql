-- Wrong authenticator codes at sign-in: ten within an hour close the second step for that hour (handlers/identity.rs).
ALTER TABLE users ADD COLUMN totp_failures INTEGER NOT NULL DEFAULT 0;
ALTER TABLE users ADD COLUMN totp_failed_at TEXT;
