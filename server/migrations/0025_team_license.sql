-- AZET Pass teams: seats come from an AZET licence key of a `pass-team-*` plan. One key opens one team.
ALTER TABLE organizations ADD COLUMN azet_license TEXT;
ALTER TABLE organizations ADD COLUMN azet_seats INTEGER;
ALTER TABLE organizations ADD COLUMN azet_status TEXT;
ALTER TABLE organizations ADD COLUMN azet_expires_at TEXT;
ALTER TABLE organizations ADD COLUMN azet_checked_at TEXT;
CREATE UNIQUE INDEX IF NOT EXISTS idx_organizations_azet_license ON organizations(azet_license) WHERE azet_license IS NOT NULL;
