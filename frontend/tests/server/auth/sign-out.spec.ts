// @vitest-environment node
// Signing out ends each bunker's session too (#151, checked for #158). The console holds one
// session per member-proof bunker; signing out sends each bunker its own logout, as the member,
// signed with that bunker's secret and carrying that bunker's session, so the bunker refuses the
// session at once (backend/tests/integration/member_proof_test.rs, signing_out_ends_that_session_only).
import { mkdtempSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { mockNuxtImport } from '@nuxt/test-utils/runtime'
import { PROXY_HEADERS, proxySignature } from '../../../server/utils/auth/proxy-signature'
import type { LiveSession } from '../../../server/utils/auth/sessions'

const PUBKEY = 'ab'.repeat(32)
const MAIN = 'm'.repeat(40)
const ROOT = 'r'.repeat(40)
const MAIN_SESSION = 'a'.repeat(64)
const ROOT_SESSION = 'c'.repeat(64)
const LOGOUT = '/api/bunker/auth/logout'
const MEMBER_SESSION_HEADER = 'x-bancwr-member-session'

function secretFile(value: string) {
  const file = join(mkdtempSync(join(tmpdir(), 'sign-out-')), 'secret')
  writeFileSync(file, `${value}\n`)
  return file
}

const bunkers = JSON.stringify([
  { id: 'main', label: 'Bancwr', origin: 'http://bunker:3000', secretFile: secretFile(MAIN) },
  { id: 'root', label: 'Company root', origin: 'http://bunker-root:3000', secretFile: secretFile(ROOT) }
])
mockNuxtImport('useRuntimeConfig', () => () => ({ apiBase: 'http://ignored:3000', proxySecret: '', bunkers }))

const $fetch = vi.fn(async (..._args: unknown[]) => ({ ended: true }))

beforeEach(() => {
  $fetch.mockReset()
  $fetch.mockImplementation(async () => ({ ended: true }))
  vi.stubGlobal('$fetch', $fetch)
})

afterEach(() => {
  vi.unstubAllGlobals()
})

/** Imported once the globals are stubbed, as the route handlers are in several-bunkers.spec.ts. */
async function endBunkerSessions(session: LiveSession) {
  const { endBunkerSessions: end } = await import('../../../server/utils/auth/member-proof')
  await end({} as never, session)
}

type Call = [string, { method: string, headers: Record<string, string> }]

function signedWith(secret: string, headers: Record<string, string>) {
  return headers[PROXY_HEADERS.signature] === proxySignature(secret, {
    timestamp: Number(headers[PROXY_HEADERS.timestamp]),
    nonce: headers[PROXY_HEADERS.nonce]!,
    method: 'POST',
    path: LOGOUT,
    identity: headers[PROXY_HEADERS.identity]!,
    body: ''
  })
}

function callTo(origin: string): Call | undefined {
  return ($fetch.mock.calls as unknown as Call[]).find(([url]) => url === `${origin}${LOGOUT}`)
}

describe('signing out of the bunkers', () => {
  it('ends each bunker session as the member, with that bunker\'s secret and session, never in the URL', async () => {
    await endBunkerSessions({ pubkey: PUBKEY, expiresAt: 0, bunkers: { main: MAIN_SESSION, root: ROOT_SESSION } })

    expect($fetch).toHaveBeenCalledTimes(2)
    for (const [origin, secret, session, other] of [
      ['http://bunker:3000', MAIN, MAIN_SESSION, ROOT],
      ['http://bunker-root:3000', ROOT, ROOT_SESSION, MAIN]
    ] as const) {
      const call = callTo(origin)
      expect(call, origin).toBeDefined()
      const [url, options] = call!
      expect(options.method).toBe('POST')
      expect(options.headers[PROXY_HEADERS.identity]).toBe(PUBKEY)
      expect(options.headers[MEMBER_SESSION_HEADER]).toBe(session)
      expect(signedWith(secret, options.headers)).toBe(true)
      expect(signedWith(other, options.headers)).toBe(false)
      // #158: neither the session nor the signature is in the URL.
      expect(new URL(url).search).toBe('')
    }
  })

  it('asks only the bunkers that started a session', async () => {
    await endBunkerSessions({ pubkey: PUBKEY, expiresAt: 0, bunkers: { root: ROOT_SESSION } })
    expect($fetch).toHaveBeenCalledTimes(1)
    expect(callTo('http://bunker-root:3000')).toBeDefined()
  })

  it('still ends the others when one bunker cannot be reached', async () => {
    $fetch.mockImplementation(async (url: unknown) => {
      if (String(url).startsWith('http://bunker:3000')) throw new Error('unreachable')
      return { ended: true }
    })
    await expect(endBunkerSessions({ pubkey: PUBKEY, expiresAt: 0, bunkers: { main: MAIN_SESSION, root: ROOT_SESSION } })).resolves.toBeUndefined()
    expect(callTo('http://bunker-root:3000')).toBeDefined()
  })
})
