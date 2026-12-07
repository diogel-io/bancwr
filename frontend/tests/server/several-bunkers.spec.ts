// @vitest-environment node
// /api/bunkers/<id>/* (#151): each bunker is reached at its own origin, signed with its own secret,
// with the member's session on that bunker when it started one, and an unknown id is refused.
import { mkdtempSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { mockNuxtImport } from '@nuxt/test-utils/runtime'
import { PROXY_HEADERS, proxySignature } from '../../server/utils/auth/proxy-signature'

const PUBKEY = 'ab'.repeat(32)
const MAIN = 'm'.repeat(40)
const ROOT = 'r'.repeat(40)
const ROOT_SESSION = 'c'.repeat(64)

vi.mock('../../server/utils/auth/session', () => ({
  liveSession: vi.fn(async () => ({ pubkey: 'ab'.repeat(32), expiresAt: 0, bunkers: { root: 'c'.repeat(64) } }))
}))

function secretFile(value: string) {
  const file = join(mkdtempSync(join(tmpdir(), 'several-bunkers-')), 'secret')
  writeFileSync(file, `${value}\n`)
  return file
}

const bunkers = JSON.stringify([
  { id: 'main', label: 'Bancwr', origin: 'http://bunker:3000', secretFile: secretFile(MAIN) },
  { id: 'root', label: 'Company root', origin: 'http://bunker-root:3000', secretFile: secretFile(ROOT) }
])
mockNuxtImport('useRuntimeConfig', () => () => ({ apiBase: 'http://ignored:3000', proxySecret: '', bunkers }))

let path = ''
const $fetch = vi.fn(async (..._args: unknown[]) => ({ ok: true }))

beforeEach(() => {
  $fetch.mockClear()
  vi.stubGlobal('defineEventHandler', (handler: unknown) => handler)
  vi.stubGlobal('getRequestURL', () => new URL(`http://console.example${path}`))
  vi.stubGlobal('getRouterParam', () => path.split('/')[3])
  vi.stubGlobal('getMethod', () => 'GET')
  vi.stubGlobal('getHeader', () => undefined)
  vi.stubGlobal('createError', (input: { statusCode: number }) => Object.assign(new Error('error'), input))
  vi.stubGlobal('$fetch', $fetch)
})

afterEach(() => {
  vi.unstubAllGlobals()
})

async function call(to: string) {
  path = to
  const { default: handler } = await import('../../server/api/bunkers/[id]/[...]')
  return await (handler as (event: unknown) => Promise<unknown>)({})
}

function signedWith(secret: string, headers: Record<string, string>, target: string) {
  return headers[PROXY_HEADERS.signature] === proxySignature(secret, {
    timestamp: Number(headers[PROXY_HEADERS.timestamp]),
    nonce: headers[PROXY_HEADERS.nonce]!,
    method: 'GET',
    path: target,
    identity: headers[PROXY_HEADERS.identity]!,
    body: ''
  })
}

describe('/api/bunkers/<id>/*', () => {
  it('reaches the bunker named, as /api/bunker/*, with its own secret and the member session there', async () => {
    await call('/api/bunkers/root/identities?x=1')
    const [url, options] = $fetch.mock.calls[0] as [string, { headers: Record<string, string> }]
    expect(url).toBe('http://bunker-root:3000/api/bunker/identities?x=1')
    expect(options.headers[PROXY_HEADERS.identity]).toBe(PUBKEY)
    expect(signedWith(ROOT, options.headers, '/api/bunker/identities?x=1')).toBe(true)
    expect(signedWith(MAIN, options.headers, '/api/bunker/identities?x=1')).toBe(false)
    expect(options.headers['x-bancwr-member-session']).toBe(ROOT_SESSION)
  })

  it('sends no member session to a bunker that started none', async () => {
    await call('/api/bunkers/main/identities')
    const [url, options] = $fetch.mock.calls[0] as [string, { headers: Record<string, string> }]
    expect(url).toBe('http://bunker:3000/api/bunker/identities')
    expect(signedWith(MAIN, options.headers, '/api/bunker/identities')).toBe(true)
    expect(options.headers['x-bancwr-member-session']).toBeUndefined()
  })

  it('refuses a bunker it does not manage', async () => {
    await expect(call('/api/bunkers/elsewhere/identities')).rejects.toMatchObject({ statusCode: 404 })
    expect($fetch).not.toHaveBeenCalled()
  })
})
