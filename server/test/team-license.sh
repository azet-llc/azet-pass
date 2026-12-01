#!/usr/bin/env bash
# The team plan end to end on a local Worker with a stand-in licence service: a free vault stops at 5 people, a team key
# opens 10 and gives members Premium, one key opens one team, a one-person key and an outsider are refused, a team key
# is refused on an account, and when the plan ends new invites stop while members stay.
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH=/opt/homebrew/opt/rustup/bin:$HOME/.cargo/bin:$PATH
W=$(mktemp -d); trap 'kill $(jobs -p) 2>/dev/null || true' EXIT
RUN=$RANDOM$RANDOM; PORT=48827; LIC=48828; URL=http://127.0.0.1:$PORT
OWNER="lic-owner-$RUN@example.com"; MATE="lic-mate-$RUN@example.com"; OTHER="lic-other-$RUN@example.com"; PW="Lic-$RUN-long-pw"
node test/team-license.mjs $LIC &
worker-build --release --locked >/dev/null
printf 'JWT_SECRET=%s\nJWT_REFRESH_SECRET=%s\nALLOWED_EMAILS=*\nSUITE_API_URL=http://127.0.0.1:%s\n' "$(openssl rand -hex 32)" "$(openssl rand -hex 32)" $LIC > .dev.vars
rm -rf .wrangler/state; mkdir -p public/web-vault
sed -e '/^\[build\]/,/^command/d' -e 's|^main = "src/private.js"|main = "src/entry.js"|' -e 's|simple = { limit = 5, period = 60 }|simple = { limit = 1000, period = 60 }|' wrangler.toml > wrangler.test.toml
for f in sql/schema.sql migrations/001[5-9]_*.sql migrations/002*.sql; do
  D1_DATABASE_ID=00000000-0000-0000-0000-000000000000 npx -y wrangler@4 d1 execute vault1 -c wrangler.test.toml --local --file "$f" >/dev/null 2>&1
done
D1_DATABASE_ID=00000000-0000-0000-0000-000000000000 npx -y wrangler@4 dev -c wrangler.test.toml --local --port $PORT >"$W/dev.log" 2>&1 &
for i in $(seq 60); do curl -sf -o /dev/null $URL/api/alive && break; sleep 1; done
team() { local e=$1; shift; AZET_PASS_URL=$URL AZET_PASS_EMAIL=$e AZET_PASS_PASSWORD=$PW node scripts/team.mjs "$@"; }
tok() { AZET_PASS_URL=$URL AZET_PASS_EMAIL=$1 AZET_PASS_PASSWORD=$PW node test/old-key.mjs token; }
DBF() { find .wrangler/state/v3/d1 -name '*.sqlite' ! -name metadata.sqlite | head -1; }
put() { curl -s -o "$W/out" -w '%{http_code}' -X POST "$URL/api/organizations/$2/azet/license" -H "authorization: Bearer $1" -H 'content-type: application/json' -d "{\"key\":\"$3\"}"; }
lic() { curl -sf "$URL/api/organizations/$ORG/azet/license" -H "authorization: Bearer $TO"; }
is() { [ "$1" = "$2" ] || { echo "FAIL $3: got '$1', want '$2'"; cat "$W/out" 2>/dev/null; exit 1; }; }
premium() { curl -sf "$URL/api/accounts/profile" -H "authorization: Bearer $1" | jq -r .premium; }
old_check() { sqlite3 "$(DBF)" "UPDATE organizations SET azet_checked_at = '2020-01-01T00:00:00.000Z' WHERE azet_license IS NOT NULL"; }

for e in "$OWNER" "$OTHER"; do node test/register.mjs $URL "$e" "$PW"; done
ORG=$(team "$OWNER" create "Lic team" | jq -r .org); OORG=$(team "$OTHER" create "Other team" | jq -r .org); TO=$(tok "$OWNER"); TX=$(tok "$OTHER")
I=$(team "$OWNER" invite "$ORG" "$MATE"); FP=$(team "$MATE" join "$ORG" "$(jq -r .member <<<"$I")" "$(jq -r .token <<<"$I")" | jq -r .fingerprint); team "$OWNER" confirm "$ORG" "$MATE" "$FP" >/dev/null
TM=$(tok "$MATE")
for n in 1 2 3; do team "$OWNER" invite "$ORG" "x$n-$RUN@example.com" >/dev/null; done
team "$OWNER" invite "$ORG" "x4-$RUN@example.com" >/dev/null 2>&1 && { echo "FAIL: a sixth person in a free vault"; exit 1; }
is "$(lic | jq -r '"\(.seats) \(.used) \(.state)"')" "5 5 none" free; is "$(premium "$TM")" false free-premium; echo "1 a free vault stops at 5 people: ok"
is "$(put "$TO" "$ORG" AZET-SOLO1-00000-00000-00000)" 400 solo; is "$(put "$TO" "$ORG" AZET-NOPE0-00000-00000-00000)" 400 unknown; is "$(put "$TO" "$ORG" nonsense)" 400 text
is "$(put "$TM" "$ORG" AZET-TEAM1-00000-00000-00000)" 400 member; is "$(put "$TX" "$ORG" AZET-TEAM1-00000-00000-00000)" 404 outsider
is "$(lic | jq -r .seats)" 5 refused; echo "2 one-person, unknown and unreadable keys, a member and an outsider are refused: ok"
is "$(curl -s -o "$W/out" -w '%{http_code}' -X POST $URL/api/accounts/license -H "authorization: Bearer $TO" -d 'AZET-TEAM1-00000-00000-00000')" 400 account; echo "3 a team key is refused on an account: ok"
is "$(put "$TO" "$ORG" 'key: azet-team1-00000-00000-00000')" 200 enter; is "$(lic | jq -r '"\(.seats) \(.used) \(.state)"')" "10 5 active" open; grep -q 'TEAM1' "$W/out" && { echo "FAIL: the key came back"; exit 1; }
for n in 4 5 6 7 8; do team "$OWNER" invite "$ORG" "x$n-$RUN@example.com" >/dev/null; done
team "$OWNER" invite "$ORG" "x9-$RUN@example.com" >/dev/null 2>&1 && { echo "FAIL: an eleventh person"; exit 1; }
is "$(premium "$TM")" true member-premium; is "$(premium "$TX")" false outsider-premium; echo "4 a team key opens 10 seats and Premium for members only: ok"
is "$(put "$TX" "$OORG" AZET-TEAM1-00000-00000-00000)" 400 twice; is "$(put "$TX" "$OORG" AZET-TEAM2-00000-00000-00000)" 200 second; echo "5 one key opens one team: ok"
curl -sf -X POST http://127.0.0.1:$LIC/ctl -d '{"status":"expired"}' >/dev/null; old_check
is "$(lic | jq -r '"\(.seats) \(.used) \(.state)"')" "5 10 expired" ended; is "$(premium "$TM")" false ended-premium
team "$OWNER" invite "$ORG" "y-$RUN@example.com" >/dev/null 2>&1 && { echo "FAIL: an invite after the plan ended"; exit 1; }
is "$(sqlite3 "$(DBF)" "SELECT COUNT(*) FROM org_members WHERE org_id = '$ORG'")" 10 stay
curl -sf -X POST http://127.0.0.1:$LIC/ctl -d '{"status":"active"}' >/dev/null; old_check
is "$(lic | jq -r '"\(.seats) \(.state)"')" "10 active" renewed; echo "6 when the plan ends nobody is removed and new invites stop; a renewal opens the seats again: ok"
echo "team-license: all ok"
