// A licence service with two keys for team-license.sh: a team key (10 seats) and a one-person key. POST /ctl {status} changes the team key's state.
import http from 'node:http'
const KEYS = { 'AZET-TEAM1-00000-00000-00000': { plan: 'pass-team-yearly', seats: 10 }, 'AZET-TEAM2-00000-00000-00000': { plan: 'pass-team-yearly', seats: 10 }, 'AZET-SOLO1-00000-00000-00000': { plan: 'pass-yearly', seats: 1 } }
let status = 'active'
http.createServer((req, res) => {
  let b = ''; req.on('data', (c) => (b += c)).on('end', () => {
    const j = JSON.parse(b || '{}'), k = KEYS[j.license_key], send = (c, o) => { res.writeHead(c, { 'content-type': 'application/json' }); res.end(JSON.stringify(o)) }
    if (req.url === '/ctl') { status = j.status; return send(200, {}) }
    if (!k) return send(404, { ok: false, error: 'invalid_key' })
    send(200, { ok: true, status, expires_at: '2099-01-01T00:00:00.000Z', checked_at: new Date().toISOString(), ...k })
  })
}).listen(Number(process.argv[2]))
