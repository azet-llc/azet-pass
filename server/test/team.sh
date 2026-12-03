#!/usr/bin/env bash
# Team sharing with an AI agent account, end to end on a local Worker: scripts/team.mjs makes the team and moves the
# team key (wrapped), the official Bitwarden CLI (`bw`) writes a shared item as the owner and reads it as the agent.
# A read-only agent cannot change it, a wrong fingerprint shares nothing, seats are enforced, and neither the wire
# log nor the D1 files contain any secret the test used. Any hit fails.
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH=/opt/homebrew/opt/rustup/bin:$HOME/.cargo/bin:$PATH
W=$(mktemp -d); trap 'kill $(jobs -p) 2>/dev/null || true' EXIT
RUN=$RANDOM$RANDOM
OWNER="team-owner-$RUN@example.com"; AGENT="team-agent-$RUN@example.com"; OUT="team-outsider-$RUN@example.com"
PW_O="Owner-Sentinel-$RUN-pw"; PW_A="Agent-Sentinel-$RUN-pw"; PW_X="Out-Sentinel-$RUN-pw"
S_NAME="Deploy-Key-Sentinel-$RUN"; S_USER="deploy-sentinel-$RUN"; S_PASS="Team-Secret-Sentinel-$RUN!"

worker-build --release --locked >/dev/null
printf 'JWT_SECRET=%s\nJWT_REFRESH_SECRET=%s\nALLOWED_EMAILS=*\nTEAM_OWNERS=%s\n' "$(openssl rand -hex 32)" "$(openssl rand -hex 32)" "someone@example.com, $OWNER" > .dev.vars
rm -rf .wrangler/state; mkdir -p public/web-vault
sed -e '/^\[build\]/,/^command/d' -e 's|^main = "src/private.js"|main = "src/entry.js"|' -e 's|simple = { limit = 5, period = 60 }|simple = { limit = 1000, period = 60 }|' wrangler.toml > wrangler.test.toml
for f in sql/schema.sql migrations/001[5-9]_*.sql migrations/002*.sql; do
  D1_DATABASE_ID=00000000-0000-0000-0000-000000000000 npx -y wrangler@4 d1 execute vault1 -c wrangler.test.toml --local --file "$f" >/dev/null 2>&1
done
D1_DATABASE_ID=00000000-0000-0000-0000-000000000000 npx -y wrangler@4 dev -c wrangler.test.toml --local --port 48807 >"$W/dev.log" 2>&1 &
openssl req -x509 -newkey rsa:2048 -nodes -days 1 -subj /CN=localhost -addext subjectAltName=IP:127.0.0.1 -keyout "$W/k.pem" -out "$W/c.pem" 2>/dev/null
export NODE_EXTRA_CA_CERTS="$W/c.pem"
node test/wire-proxy.mjs 48808 http://127.0.0.1:48807 "$W/wire.log" "$W/k.pem" "$W/c.pem" &
for i in $(seq 60); do curl -sf -o /dev/null http://127.0.0.1:48807/api/alive && break; sleep 1; done
URL=https://127.0.0.1:48808
team() { local e=$1 p=$2; shift 2; AZET_PASS_URL=$URL AZET_PASS_EMAIL=$e AZET_PASS_PASSWORD=$p node scripts/team.mjs "$@"; }
no() { if "$@" >"$W/no.out" 2>&1; then echo "FAIL: expected a refusal: $*"; cat "$W/no.out"; exit 1; fi; }

node test/register.mjs $URL "$OWNER" "$PW_O"; node test/register.mjs $URL "$OUT" "$PW_X"
# 1 only a listed organizer gets team seats
no team "$OUT" "$PW_X" create "Outsider team" 12
T=$(team "$OWNER" "$PW_O" create "AZET team" 7); ORG=$(jq -r .org <<<"$T"); VAULT=$(jq -r .vault <<<"$T")
[ "$(jq -r .seats <<<"$T")" = 7 ] && echo "1 team of 7 seats, outsider refused: ok"

# 2 the agent account joins from the invite (it did not exist before), read-only
INV=$(team "$OWNER" "$PW_O" invite "$ORG" "$AGENT" --read-only --agent --days 30 --name "Deploy agent")
MID=$(jq -r .member <<<"$INV"); TOK=$(jq -r .token <<<"$INV")
no team "$OUT" "$PW_X" join "$ORG" "$MID" "$TOK"
FP=$(team "$AGENT" "$PW_A" join "$ORG" "$MID" "$TOK" | jq -r .fingerprint)
no team "$OWNER" "$PW_O" confirm "$ORG" "$AGENT" "00000-00000-00000-00000"
grep -q "Fingerprint mismatch" "$W/no.out"
team "$OWNER" "$PW_O" confirm "$ORG" "$AGENT" "$FP" >/dev/null
[ "$(team "$OWNER" "$PW_O" members "$ORG" | jq -r --arg e "$AGENT" '.[]|select(.email==$e)|.status')" = confirmed ] && echo "2 invite → join → fingerprint → confirm: ok"

# 3 the owner writes a shared item with the official CLI
export BITWARDENCLI_APPDATA_DIR="$W/bw-owner"
bw config server $URL >/dev/null
export BW_SESSION=$(bw login "$OWNER" "$PW_O" --raw)
ITEM=$(bw get template item | jq -c --arg n "$S_NAME" --arg u "$S_USER" --arg p "$S_PASS" --arg o "$ORG" --arg v "$VAULT" \
  '.name=$n | .notes=null | .organizationId=$o | .collectionIds=[$v] | .login={username:$u,password:$p,totp:null,uris:[]}')
ID=$(echo "$ITEM" | bw encode | bw create item | jq -r .id)
# 3a the CLI's "item-collections" (PUT /api/ciphers/{id}/collections_v2) takes the server's answer
[ "$(echo "[\"$VAULT\"]" | bw encode | bw edit item-collections "$ID" --organizationid "$ORG" | jq -r '.collectionIds[0]')" = "$VAULT" ] \
  && echo "3a bw edit item-collections: ok" || { echo "FAIL: bw edit item-collections"; exit 1; }
# 3b one by one: a personal item is in nobody else's vault until the owner moves it into the shared vault, and the
# client must be told the move worked (the answer is the whole item)
P1=$(bw get template item | jq -c --arg n "$S_NAME-private" '.name=$n | .login={username:"p",password:"private-one",totp:null,uris:[]}' | bw encode | bw create item | jq -r .id)
P2=$(bw get template item | jq -c --arg n "$S_NAME-kept" '.name=$n | .login={username:"k",password:"kept-two",totp:null,uris:[]}' | bw encode | bw create item | jq -r .id)
echo "[\"$VAULT\"]" | bw encode | bw move "$P1" "$ORG" >/dev/null || { echo "FAIL: the client was told the share failed"; exit 1; }
bw logout >/dev/null; unset BW_SESSION
echo "3 owner stored a team item with bw, 3b moved one personal item into the shared vault: ok"

# 4 the agent reads it with the official CLI, and cannot change it
export BITWARDENCLI_APPDATA_DIR="$W/bw-agent"
bw config server $URL >/dev/null
export BW_SESSION=$(BW_PASSWORD=$PW_A bw login "$AGENT" --passwordenv BW_PASSWORD --raw)
GOT=$(bw get item "$ID" | jq -r '[.name,.login.username,.login.password]|join("|")')
[ "$GOT" = "$S_NAME|$S_USER|$S_PASS" ] && echo "4 agent decrypts the team item with bw: ok" || { echo "FAIL: agent read $GOT"; exit 1; }
[ "$(bw get password "$S_NAME-private")" = private-one ] && ! bw get item "$P2" >/dev/null 2>&1 && [ "$(bw list items | jq length)" = 2 ] \
  && echo "4a the agent holds the shared item and the moved one, and not the owner's other item: ok" || { echo "FAIL: one-by-one sharing"; exit 1; }
no bash -c "bw get item $ID | jq '.login.password=\"changed\"' | bw encode | bw edit item $ID"
bw sync >/dev/null
[ "$(bw get item "$ID" | jq -r .login.password)" = "$S_PASS" ] && echo "4b read-only agent cannot change it: ok" || { echo "FAIL: read-only item changed"; exit 1; }
# 4b2 while the agent stays signed in: what the owner shares next, and what the owner takes away, reach it on an
# ordinary sync (the kind every app runs by itself), not only on a fresh sign-in
AGENT_SESSION=$BW_SESSION
ow() { BITWARDENCLI_APPDATA_DIR="$W/bw-owner2" BW_SESSION="$OWNER_SESSION" bw "$@"; }
BITWARDENCLI_APPDATA_DIR="$W/bw-owner2" bw config server $URL >/dev/null
OWNER_SESSION=$(BITWARDENCLI_APPDATA_DIR="$W/bw-owner2" bw login "$OWNER" "$PW_O" --raw)
LATE=$(ow get template item | jq -c --arg n "$S_NAME-late" --arg o "$ORG" --arg v "$VAULT" '.name=$n | .organizationId=$o | .collectionIds=[$v] | .login={username:"l",password:"late-three",totp:null,uris:[]}' | ow encode | ow create item | jq -r .id)
bw sync >/dev/null; [ "$(bw get password "$S_NAME-late" 2>/dev/null)" = late-three ] || { echo "FAIL: a newly shared item did not reach the signed-in agent"; exit 1; }
ow delete item "$LATE" >/dev/null
bw sync >/dev/null; [ "$(bw list items --search "$S_NAME-late" | jq length)" = 0 ] && echo "4b2 a signed-in agent gets a new share and loses a removed one on an ordinary sync: ok" || { echo "FAIL: a removed item stayed with the signed-in agent"; exit 1; }
# 4b0 a wrong password is answered the way the apps read it (they showed "unexpected error" for a bare 401)
WRONG=$(curl -sk -o "$W/wrong" -w '%{http_code}' "$URL/identity/connect/token" -H 'content-type: application/x-www-form-urlencoded' --data-urlencode grant_type=password --data-urlencode "username=$OWNER" --data-urlencode password=AAAA --data-urlencode 'scope=api offline_access' --data-urlencode client_id=cli --data-urlencode deviceType=8 --data-urlencode deviceIdentifier=00000000-0000-4000-8000-000000000009 --data-urlencode deviceName=t)
[ "$WRONG" = 400 ] && grep -q invalid_grant "$W/wrong" && echo "4b0 wrong password: 400 invalid_grant: ok" || { echo "FAIL: wrong password answer: $WRONG $(head -c 200 "$W/wrong")"; exit 1; }
# 4b3 one by one, the other way: the owner takes the moved item back; the signed-in agent loses it on an ordinary
# sync, and the owner's own app still opens it (re-encrypted from the team key to the owner's key)
team "$OWNER" "$PW_O" take-back "$ORG" "$P1" >/dev/null
no team "$AGENT" "$PW_A" take-back "$ORG" "$ID"
bw sync >/dev/null; [ "$(bw list items --search "$S_NAME-private" | jq length)" = 0 ] || { echo "FAIL: a taken-back item stayed with the agent"; exit 1; }
ow sync >/dev/null; [ "$(ow get password "$S_NAME-private")" = private-one ] && [ "$(ow get item "$P1" | jq -r .organizationId)" = null ] \
  && echo "4b3 the owner takes one item back: the agent loses it, the owner still opens it: ok" || { echo "FAIL: the owner cannot open the taken-back item"; exit 1; }
echo "[\"$VAULT\"]" | ow encode | ow move "$P1" "$ORG" >/dev/null # shared again for the steps below
ow delete item "$LATE" --permanent >/dev/null 2>&1 || true; ow logout >/dev/null
bw logout >/dev/null; unset BW_SESSION

# 4c what the agent read is in the access log, and the log checks out
DBF() { find .wrangler/state/v3/d1 -name '*.sqlite' ! -name metadata.sqlite | head -1; }
L=$(team "$OWNER" "$PW_O" log "$ORG")
[ "$(jq -r .verified <<<"$L")" = true ] && [ "$(jq -r .last7days.read <<<"$L")" -ge 1 ] && [ "$(jq -r '[.events[]|select(.kind=="read" and .who=="Deploy agent")]|length' <<<"$L")" -ge 1 ] \
  && echo "4c agent reads are in the access log, verified: ok" || { echo "FAIL: access log $L"; exit 1; }
# 4d a row removed on the server is noticed
sqlite3 "$(DBF)" "DELETE FROM org_events WHERE seq = (SELECT MIN(seq) + 1 FROM org_events);"
no team "$OWNER" "$PW_O" log "$ORG"
grep -q "ACCESS LOG CHANGED" "$W/no.out" && echo "4d a removed log row is detected: ok"
# 4e access that has run out gives the agent nothing; extending it gives the items back
sqlite3 "$(DBF)" "UPDATE org_members SET access_until = '2020-01-01T00:00:00.000Z' WHERE email = '$AGENT';"
export BITWARDENCLI_APPDATA_DIR="$W/bw-agent2"
bw config server $URL >/dev/null
export BW_SESSION=$(BW_PASSWORD=$PW_A bw login "$AGENT" --passwordenv BW_PASSWORD --raw)
[ "$(bw list items | jq length)" = 0 ] && echo "4e expired access: the agent gets no items: ok" || { echo "FAIL: expired agent still reads"; exit 1; }
team "$OWNER" "$PW_O" access "$ORG" "$AGENT" 30 >/dev/null
bw sync >/dev/null
[ "$(bw list items | jq length)" = 2 ] && echo "4f access extended 30 days: the items are back: ok" || { echo "FAIL: extended agent reads nothing"; exit 1; }
team "$OWNER" "$PW_O" access "$ORG" "$AGENT" off >/dev/null
bw sync >/dev/null
[ "$(bw list items | jq length)" = 0 ] && echo "4g access turned off: nothing again: ok" || { echo "FAIL: suspended agent still reads"; exit 1; }
team "$OWNER" "$PW_O" access "$ORG" "$AGENT" on >/dev/null
# 4h the refused change in 4b left no "write" record; once the agent may edit, its change is recorded
[ "$(sqlite3 "$(DBF)" "SELECT COUNT(*) FROM org_events WHERE kind = 'write'")" = 0 ] || { echo "FAIL: refused write was logged"; exit 1; }
sqlite3 "$(DBF)" "UPDATE collection_members SET read_only = 0 WHERE member_id = (SELECT id FROM org_members WHERE email = '$AGENT');"
bw sync >/dev/null
bw get item "$ID" | jq '.notes="rotated"' | bw encode | bw edit item "$ID" >/dev/null
[ "$(sqlite3 "$(DBF)" "SELECT COUNT(*) FROM org_events WHERE kind = 'write' AND cipher_id = '$ID'")" = 1 ] && echo "4h an editing agent's change is in the log: ok" || { echo "FAIL: agent write not logged"; exit 1; }
# 4i an editing agent may put an item of its own into the vault, on the record; once its time has run out it may not
own_item() { bw get template item | jq -c --arg n "$1" '.name=$n | .login={username:"a",password:"agent-own",totp:null,uris:[]}' | bw encode | bw create item | jq -r .id; }
MINE=$(own_item "$S_NAME-agent-own"); MINE2=$(own_item "$S_NAME-agent-late")
echo "[\"$VAULT\"]" | bw encode | bw move "$MINE" "$ORG" >/dev/null || { echo "FAIL: an editing agent could not share its item"; exit 1; }
[ "$(sqlite3 "$(DBF)" "SELECT COUNT(*) FROM org_events WHERE kind = 'write' AND cipher_id = '$MINE'")" = 1 ] || { echo "FAIL: agent share not logged"; exit 1; }
sqlite3 "$(DBF)" "UPDATE org_members SET access_until = '2020-01-01T00:00:00.000Z' WHERE email = '$AGENT';"
no bash -c "echo '[\"$VAULT\"]' | bw encode | bw move $MINE2 $ORG"
[ "$(sqlite3 "$(DBF)" "SELECT organization_id IS NULL FROM ciphers WHERE id = '$MINE2'")" = 1 ] && echo "4i an editing agent's share is logged; after its time ran out it cannot share: ok" || { echo "FAIL: an expired agent moved an item into the vault"; exit 1; }
sqlite3 "$(DBF)" "UPDATE org_members SET access_until = NULL WHERE email = '$AGENT';"
bw logout >/dev/null; unset BW_SESSION

# 5 the outsider sees nothing
export BITWARDENCLI_APPDATA_DIR="$W/bw-out"
bw config server $URL >/dev/null
export BW_SESSION=$(bw login "$OUT" "$PW_X" --raw)
[ "$(bw list items | jq length)" = 0 ] && echo "5 outsider sees no items: ok" || { echo "FAIL: outsider sees items"; exit 1; }
bw logout >/dev/null; unset BW_SESSION

# 6 seats: owner + agent + 5 more = 7, the 8th is refused
for n in 1 2 3 4 5; do team "$OWNER" "$PW_O" invite "$ORG" "team-m$n-$RUN@example.com" >/dev/null; done
no team "$OWNER" "$PW_O" invite "$ORG" "team-m6-$RUN@example.com"
grep -q "7 seats" "$W/no.out" && echo "6 seven seats enforced: ok"

# 7 a member is removed and the team key is changed: what they held opens nothing new, the others keep everything
LEAVER="team-leaver-$RUN@example.com"; PW_L="Leaver-$RUN-pw-long"
sqlite3 "$(DBF)" "DELETE FROM org_members WHERE email LIKE 'team-m%-$RUN@example.com';" # the seat test's invites
LI=$(team "$OWNER" "$PW_O" invite "$ORG" "$LEAVER" --name "Leaver")
LFP=$(team "$LEAVER" "$PW_L" join "$ORG" "$(jq -r .member <<<"$LI")" "$(jq -r .token <<<"$LI")" | jq -r .fingerprint)
team "$OWNER" "$PW_O" confirm "$ORG" "$LEAVER" "$LFP" >/dev/null
OLDKEY=$(AZET_PASS_URL=$URL AZET_PASS_EMAIL=$LEAVER AZET_PASS_PASSWORD=$PW_L node test/old-key.mjs key "$ORG")
row() { sqlite3 "$(DBF)" "SELECT json_extract(data, '$.$2') FROM ciphers WHERE id = '$1'"; }
# what the team key itself seals in an item: the item's own key when it has one, otherwise its name
probe() { local k; k=$(row "$1" key); [ -n "$k" ] && echo "$k" || row "$1" name; }
N=$(sqlite3 "$(DBF)" "SELECT COUNT(*) FROM ciphers WHERE organization_id = '$ORG'")
node test/old-key.mjs opens "$OLDKEY" "$(probe "$P1")" && node test/old-key.mjs opens "$OLDKEY" "$(probe "$ID")" || { echo "FAIL: the test's old key does not open the item before the change"; exit 1; }
BEFORE="$(row "$ID" name)|$(row "$ID" key)|$(sqlite3 "$(DBF)" "SELECT private_key || public_key FROM organizations WHERE id = '$ORG'")"
# a device that signed in before the change and does not sync
export BITWARDENCLI_APPDATA_DIR="$W/bw-agent3"
bw config server $URL >/dev/null
export BW_SESSION=$(BW_PASSWORD=$PW_A bw login "$AGENT" --passwordenv BW_PASSWORD --raw)
# an incomplete request (one item left out) is refused and changes nothing
OTOK=$(AZET_PASS_URL=$URL AZET_PASS_EMAIL=$OWNER AZET_PASS_PASSWORD=$PW_O node test/old-key.mjs token)
PART=$(curl -sk "$URL/api/organizations/$ORG/azet/rotation" -H "authorization: Bearer $OTOK" | jq -c '{keyGen, keys: {publicKey, encryptedPrivateKey: .privateKey}, checkpoint, pins: .privateKey, members: [.members[] | {id, key: null}], collections, ciphers: .ciphers[1:], attachments: []}')
[ "$(curl -sk -o "$W/part.out" -w '%{http_code}' -X POST "$URL/api/organizations/$ORG/azet/rotate-key" -H "authorization: Bearer $OTOK" -H 'content-type: application/json' -d "$PART")" = 400 ] \
  && [ "$BEFORE" = "$(row "$ID" name)|$(row "$ID" key)|$(sqlite3 "$(DBF)" "SELECT private_key || public_key FROM organizations WHERE id = '$ORG'")" ] \
  && [ "$(sqlite3 "$(DBF)" "SELECT key_gen FROM organizations WHERE id = '$ORG'")" = 1 ] && echo "7a a key change that leaves an item out is refused and nothing changes: ok" || { echo "FAIL: partial key change $(cat "$W/part.out")"; exit 1; }
R=$(team "$OWNER" "$PW_O" remove "$ORG" "$LEAVER")
[ "$(jq -r '[.rotated,.keyGeneration,.items,(.needConfirmAgain|length),.firstPinning]|join(" ")' <<<"$R")" = "true 2 $N 0 false" ] || { echo "FAIL: remove + key change said $R"; exit 1; }
AFTER="$(row "$ID" name)|$(row "$ID" key)|$(sqlite3 "$(DBF)" "SELECT private_key || public_key FROM organizations WHERE id = '$ORG'")"
[ "$BEFORE" != "$AFTER" ] && ! node test/old-key.mjs opens "$OLDKEY" "$(probe "$P1")" && ! node test/old-key.mjs opens "$OLDKEY" "$(probe "$ID")" \
  && [ "$(sqlite3 "$(DBF)" "SELECT COUNT(*) FROM org_members WHERE email = '$LEAVER'")" = 0 ] \
  && echo "7b removed: the key the leaver held opens no item and no item key in the database any more: ok" || { echo "FAIL: the old key still opens something"; exit 1; }
# the device that has not synced still holds the old key: what it would save nobody could open, so it is refused
NEW=$(bw get template item | jq -c --arg n "$S_NAME-stale" --arg o "$ORG" --arg v "$VAULT" '.name=$n | .organizationId=$o | .collectionIds=[$v] | .login={username:"s",password:"stale",totp:null,uris:[]}' | bw encode)
no bash -c "echo '$NEW' | bw create item"
grep -q "key of this shared vault was changed" "$W/no.out" || { echo "FAIL: a device with the old key was not told to sync: $(cat "$W/no.out")"; exit 1; }
bw sync >/dev/null
[ "$(bw get item "$ID" | jq -r '[.name,.login.password]|join("|")')" = "$S_NAME|$S_PASS" ] && [ "$(bw get password "$S_NAME-private")" = private-one ] \
  && [ -n "$(echo "$NEW" | bw create item | jq -r .id)" ] && echo "7c a device with the old key is refused until it syncs; then it reads every item and saves: ok" || { echo "FAIL: the agent after the key change"; exit 1; }
bw logout >/dev/null; unset BW_SESSION
export BITWARDENCLI_APPDATA_DIR="$W/bw-owner7"
bw config server $URL >/dev/null
export BW_SESSION=$(bw login "$OWNER" "$PW_O" --raw)
[ "$(bw get item "$ID" | jq -r '.login.password')" = "$S_PASS" ] && [ "$(bw list items --organizationid "$ORG" | jq length)" = $((N + 1)) ] && echo "7d the organizer reads all of it with the new key: ok" || { echo "FAIL: the organizer after the key change"; exit 1; }
bw logout >/dev/null; unset BW_SESSION
[ "$(sqlite3 "$(DBF)" "SELECT COUNT(*) FROM org_events WHERE kind = 'rotate' AND org_id = '$ORG'")" = 1 ] && echo "7e the key change is in the access log: ok" || { echo "FAIL: the key change is not in the access log"; exit 1; }

DB=$(find .wrangler/state/v3/d1 -name '*.sqlite' ! -name metadata.sqlite | head -1)
sqlite3 "$DB" "PRAGMA wal_checkpoint(FULL);" >/dev/null 2>&1 || true
fail=0
pw=$(grep -c -F -- "$AGENT" "$W/wire.log" || true); pd=$(cat .wrangler/state/v3/d1/*/* | grep -a -c -F -- "$AGENT" || true)
printf '%-44s wire=%s d1=%s (control, must be >0)\n' "$AGENT" "$pw" "$pd"; [ "$pw" -gt 0 ] && [ "$pd" -gt 0 ] || fail=1
for s in "$PW_O" "$PW_A" "$S_NAME" "$S_USER" "$S_PASS"; do
  w=$(grep -c -F -- "$s" "$W/wire.log" || true); d=$(cat .wrangler/state/v3/d1/*/* 2>/dev/null | grep -a -c -F -- "$s" || true)
  printf '%-44s wire=%s d1=%s\n' "$s" "$w" "$d"; [ "$w$d" = "00" ] || fail=1
done
[ $fail = 0 ] && echo "PASS: team sharing with an agent account, no plaintext reached the server" || { echo "FAIL: plaintext reached the server"; exit 1; }
