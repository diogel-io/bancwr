// What the Approvals page reads out of a held event (#156).
import { describe, it, expect } from 'vitest'
import { npubEncode } from 'nostr-tools/nip19'
import { clockSkew, describeSkew, httpAuthTarget, preview, PREVIEW_CHARACTERS, PREVIEW_LINES, pTagNpub, SKEW_LIMIT_MS } from '~/utils/approval-preview'

describe('httpAuthTarget', () => {
  it('reads the method, origin, path and payload of a NIP-98 event', () => {
    expect(httpAuthTarget([['u', 'https://api.example.com/v1/upload?x=1'], ['method', 'POST'], ['payload', 'ab'.repeat(32)]])).toEqual({
      method: 'POST', origin: 'https://api.example.com', path: '/v1/upload?x=1', payload: 'ab'.repeat(32)
    })
    expect(httpAuthTarget([['u', 'http://localhost:3000/login']])).toEqual({
      method: null, origin: 'http://localhost:3000', path: '/login', payload: null
    })
  })

  it('shows an internationalised host in punycode', () => {
    const found = httpAuthTarget([['u', 'https://exämple.com/login'], ['method', 'GET']])
    expect(found).toMatchObject({ origin: 'https://xn--exmple-cua.com' })
  })

  it('says why when there is no single http or https URL', () => {
    expect(httpAuthTarget([])).toMatchObject({ problem: expect.stringContaining('no u tag') })
    expect(httpAuthTarget(null)).toMatchObject({ problem: expect.stringContaining('no u tag') })
    expect(httpAuthTarget([['u', 'https://a.example'], ['u', 'https://b.example']])).toMatchObject({ problem: expect.stringContaining('more than one u tag') })
    expect(httpAuthTarget([['u', 'not a url']])).toMatchObject({ problem: 'Its u tag isn\'t a URL.' })
    expect(httpAuthTarget([['u', 'javascript:alert(1)']])).toMatchObject({ problem: expect.stringContaining('http or https') })
  })
})

describe('pTagNpub', () => {
  it('gives the npub of a p tag with a hex pubkey', () => {
    const pubkey = 'b'.repeat(64)
    expect(pTagNpub(['p', pubkey])).toBe(npubEncode(pubkey))
    expect(pTagNpub(['p', pubkey, 'wss://relay.example.com'])).toBe(npubEncode(pubkey))
  })

  it('gives nothing for other tags or values', () => {
    expect(pTagNpub(['e', 'b'.repeat(64)])).toBeNull()
    expect(pTagNpub(['p', 'npub1xyz'])).toBeNull()
    expect(pTagNpub(['p', 'B'.repeat(64)])).toBeNull()
    expect(pTagNpub(['p'])).toBeNull()
  })
})

describe('clockSkew', () => {
  const received = '2026-12-01T12:00:00.000Z'
  const at = (offset: number) => (Date.parse(received) + offset) / 1000

  it('flags a date more than 24 hours either side of when the request was received', () => {
    expect(clockSkew(at(-2 * SKEW_LIMIT_MS), received)).toBe(-2 * SKEW_LIMIT_MS)
    expect(clockSkew(at(SKEW_LIMIT_MS + 1000), received)).toBe(SKEW_LIMIT_MS + 1000)
  })

  it('does not flag a date within 24 hours, or a missing one', () => {
    expect(clockSkew(at(0), received)).toBeNull()
    expect(clockSkew(at(-SKEW_LIMIT_MS), received)).toBeNull()
    expect(clockSkew(at(SKEW_LIMIT_MS), received)).toBeNull()
    expect(clockSkew(null, received)).toBeNull()
    expect(clockSkew(at(0), 'not a date')).toBeNull()
  })

  it('says the skew in hours, or days past 2 days', () => {
    expect(describeSkew(-30 * 60 * 60 * 1000)).toBe('30 hours before')
    expect(describeSkew(3 * SKEW_LIMIT_MS)).toBe('3 days after')
  })
})

describe('preview', () => {
  it('shows short text whole', () => {
    expect(preview('short')).toEqual({ shown: 'short', cut: 0 })
  })

  it('cuts long text at the character limit, never inside a character', () => {
    const text = '😀'.repeat(PREVIEW_CHARACTERS + 5)
    const { shown, cut } = preview(text)
    expect(Array.from(shown)).toHaveLength(PREVIEW_CHARACTERS)
    expect(cut).toBe(5)
  })

  it('cuts at the line limit', () => {
    const lines = Array.from({ length: PREVIEW_LINES + 10 }, (_, i) => `line ${i}`)
    const { shown, cut } = preview(lines.join('\n'))
    expect(shown).toBe(lines.slice(0, PREVIEW_LINES).join('\n'))
    expect(cut).toBeGreaterThan(0)
  })
})
