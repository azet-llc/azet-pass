// node --test test/signup.test.mjs — the sign-up token: right address and in time only.
import test from 'node:test'
import assert from 'node:assert/strict'
import { makeSignupToken, checkSignupToken, ticketEmail } from '../src/signup.js'

test('signup token', async () => {
  const t = await makeSignupToken('s3cret', 'A@Example.com', 1000)
  assert.equal(await checkSignupToken('s3cret', 'a@example.com', t, 2000), 'ok')
  assert.equal(await checkSignupToken('s3cret', 'b@example.com', t, 2000), 'invalid')
  assert.equal(await checkSignupToken('other', 'a@example.com', t, 2000), 'invalid')
  assert.equal(await checkSignupToken('s3cret', 'a@example.com', t, 1000 + 24 * 3600e3 + 1), 'expired')
  assert.equal(await checkSignupToken('s3cret', 'a@example.com', 'fixed-token-to-mock', 2000), 'invalid')
  assert.equal(await checkSignupToken('s3cret', 'a@example.com', t.replace(/.$/, (c) => (c === 'A' ? 'B' : 'A')), 2000), 'invalid')
  assert.equal(await checkSignupToken('s3cret', 'a@example.com', undefined, 2000), 'invalid')
})

test('AZET account ticket: its own address, its own purpose, in time, signed by login.azet.io', async () => {
  const make = async () => crypto.subtle.generateKey({ name: 'ECDSA', namedCurve: 'P-256' }, true, ['sign', 'verify'])
  const ours = await make(), theirs = await make()
  const keys = async () => [{ ...(await crypto.subtle.exportKey('jwk', ours.publicKey)), kid: 'k1' }]
  const b = (o) => Buffer.from(typeof o === 'string' ? o : JSON.stringify(o)).toString('base64url')
  const sign = async (claims, pair = ours, head = { alg: 'ES256', kid: 'k1' }) => {
    const input = `${b(head)}.${b({ iss: 'https://login.azet.io', aud: 'azet-pass-signup', email: 'A@x.io', exp: 100, ...claims })}`
    return `${input}.${Buffer.from(await crypto.subtle.sign({ name: 'ECDSA', hash: 'SHA-256' }, pair.privateKey, Buffer.from(input))).toString('base64url')}`
  }
  const read = (t, at = 50_000) => ticketEmail(t, keys, at)
  const good = await sign({})
  assert.equal(await read(good), 'a@x.io')
  assert.equal(await read(good, 100_000), null, 'expired')
  assert.equal(await read(await sign({}, theirs)), null, 'another signer')
  assert.equal(await read(await sign({ aud: 'orca-relay' })), null, 'a relay token is no ticket')
  assert.equal(await read(await sign({ iss: 'https://evil.example' })), null)
  assert.equal(await read(await sign({}, ours, { alg: 'none', kid: 'k1' })), null)
  assert.equal(await read(await sign({}, ours, { alg: 'ES256', kid: 'k2' })), null)
  assert.equal(await read(good.split('.').slice(0, 2).join('.') + '.'), null)
  assert.equal(await read(undefined), null)
})
