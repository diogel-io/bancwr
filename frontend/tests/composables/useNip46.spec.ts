import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest'
import { CONNECT_TIMEOUT_MS, Nip46Cancelled, Nip46Timeout, SCAN_TIMEOUT_MS, SIGN_TIMEOUT_MS, useNip46 } from '~/composables/useNip46'

const { signer, fromBunker, fromURI } = vi.hoisted(() => {
  const signer = {
    bp: { pubkey: 'cd'.repeat(32), relays: ['wss://relay.damus.io/'], secret: 'used' },
    getPublicKey: vi.fn(),
    connect: vi.fn(),
    signEvent: vi.fn(),
    logout: vi.fn(),
    close: vi.fn()
  }
  return { signer, fromBunker: vi.fn(() => signer), fromURI: vi.fn() }
})
vi.mock('nostr-tools/nip46', async original => ({
  ...await original<typeof import('nostr-tools/nip46')>(),
  BunkerSigner: { fromBunker, fromURI }
}))

const URI = `bunker://${'ab'.repeat(32)}?relay=wss://relay.example`
const never = () => new Promise(() => {})

describe('useNip46', () => {
  beforeEach(() => {
    vi.useFakeTimers()
    sessionStorage.clear()
    for (const fn of [signer.getPublicKey, signer.connect, signer.signEvent, signer.logout, signer.close]) fn.mockReset()
    fromURI.mockReset()
    signer.close.mockResolvedValue(undefined)
    signer.logout.mockResolvedValue(undefined)
    fromBunker.mockClear()
  })
  afterEach(() => vi.useRealTimers())

  it('refuses anything but a bunker:// string, without contacting anyone', async () => {
    await expect(useNip46().connect('alice@example.com')).rejects.toThrow('bunker://')
    expect(fromBunker).not.toHaveBeenCalled()
  })

  it('times out a signer that never answers connect, with a message', async () => {
    signer.connect.mockImplementation(never)
    const attempt = useNip46().connect(URI)
    const expectation = expect(attempt).rejects.toBeInstanceOf(Nip46Timeout)
    await vi.advanceTimersByTimeAsync(CONNECT_TIMEOUT_MS)
    await expectation
    await expect(attempt).rejects.toThrow('did not answer')
  })

  it('times out signing inside the 120 s window', async () => {
    signer.connect.mockResolvedValue(undefined)
    signer.signEvent.mockImplementation(never)
    const remote = await useNip46().connect(URI)
    const attempt = remote.signEvent({ kind: 27235, created_at: 0, tags: [], content: '' })
    const expectation = expect(attempt).rejects.toBeInstanceOf(Nip46Timeout)
    await vi.advanceTimersByTimeAsync(SIGN_TIMEOUT_MS)
    await expectation
    expect(SIGN_TIMEOUT_MS).toBeLessThan(120_000)
  })

  it('can be cancelled while waiting, and forgets the client key', async () => {
    signer.connect.mockImplementation(never)
    const nip46 = useNip46()
    const attempt = nip46.connect(URI)
    const expectation = expect(attempt).rejects.toBeInstanceOf(Nip46Cancelled)
    await vi.advanceTimersByTimeAsync(10)
    expect(sessionStorage.getItem('bancwr-nip46')).not.toBeNull()
    await nip46.cancel()
    await expectation
    expect(signer.close).toHaveBeenCalled()
    expect(sessionStorage.getItem('bancwr-nip46')).toBeNull()
  })

  it('shows, but never opens, the signer\'s approval URL', async () => {
    const open = vi.spyOn(window, 'open')
    signer.connect.mockImplementation(never)
    const nip46 = useNip46()
    nip46.connect(URI).catch(() => {})
    // connect() first closes any earlier connection, so the signer is created a tick later.
    await vi.advanceTimersByTimeAsync(0)
    const params = (fromBunker.mock.calls[0] as unknown[])[2] as { onauth: (url: string) => void }
    params.onauth('https://signer.example/approve/1')
    expect(nip46.approvalUrl.value).toBe('https://signer.example/approve/1')
    expect(nip46.phase.value).toBe('awaiting-approval')
    expect(open).not.toHaveBeenCalled()
    await nip46.cancel()
  })

  it('on sign-out, tells the signer and deletes the client key', async () => {
    signer.connect.mockResolvedValue(undefined)
    const nip46 = useNip46()
    await nip46.connect(URI)
    await nip46.forget()
    expect(signer.logout).toHaveBeenCalled()
    expect(sessionStorage.getItem('bancwr-nip46')).toBeNull()
  })

  describe('connecting by QR code', () => {
    /** Starts waiting, and returns the code shown and the signal that ends the wait. */
    async function show() {
      const nip46 = useNip46()
      let uri = ''
      const attempt = nip46.connectByCode(shown => (uri = shown))
      attempt.catch(() => {})
      await vi.advanceTimersByTimeAsync(0)
      return { nip46, attempt, uri: new URL(uri), signal: fromURI.mock.calls[0]![3] as AbortSignal }
    }

    it('shows a code a signer accepts: wss:// relays, a fresh secret and who is asking', async () => {
      fromURI.mockImplementation(never)
      const first = await show()
      expect(first.uri.protocol).toBe('nostrconnect:')
      expect(first.uri.hostname).toMatch(/^[0-9a-f]{64}$/)
      const relays = first.uri.searchParams.getAll('relay')
      expect(relays.length).toBeGreaterThan(0)
      expect(relays.length).toBeLessThanOrEqual(3)
      expect(relays.every(relay => relay.startsWith('wss://'))).toBe(true)
      expect(first.uri.searchParams.get('secret')).toMatch(/^[0-9a-f]{32}$/)
      expect(first.uri.searchParams.get('name')).toBe('Bancwr')
      expect(first.uri.searchParams.get('url')).toBe(window.location.origin)
      expect(first.uri.searchParams.has('perms')).toBe(false)
      expect(first.nip46.phase.value).toBe('waiting-for-scan')
      await first.nip46.cancel()

      fromURI.mockClear()
      const second = await show()
      expect(second.uri.hostname).not.toBe(first.uri.hostname)
      expect(second.uri.searchParams.get('secret')).not.toBe(first.uri.searchParams.get('secret'))
      await second.nip46.cancel()
    })

    it('keeps the connection for later signing, without the used secret', async () => {
      fromURI.mockResolvedValue(signer)
      const { nip46, attempt, signal } = await show()
      signer.getPublicKey.mockResolvedValue('ef'.repeat(32))
      expect(await (await attempt).getPublicKey()).toBe('ef'.repeat(32))
      expect(signal.aborted).toBe(false)
      const stored = JSON.parse(sessionStorage.getItem('bancwr-nip46')!)
      expect(stored.pointer).toEqual({ pubkey: signer.bp.pubkey, relays: signer.bp.relays, secret: null })
      await nip46.cancel()
      expect(signer.close).toHaveBeenCalled()
      expect(sessionStorage.getItem('bancwr-nip46')).toBeNull()
    })

    it('stops listening when cancelled, so a late answer connects to nothing', async () => {
      fromURI.mockImplementation(never)
      const { nip46, attempt, signal } = await show()
      await nip46.cancel()
      await expect(attempt).rejects.toBeInstanceOf(Nip46Cancelled)
      expect(signal.aborted).toBe(true)
      expect(sessionStorage.getItem('bancwr-nip46')).toBeNull()
    })

    it('gives up on a code nobody scans', async () => {
      fromURI.mockImplementation(never)
      const { attempt, signal } = await show()
      await vi.advanceTimersByTimeAsync(SCAN_TIMEOUT_MS)
      await expect(attempt).rejects.toBeInstanceOf(Nip46Timeout)
      expect(signal.aborted).toBe(true)
    })

    it('says so when the relays drop the connection', async () => {
      fromURI.mockRejectedValue(new Error('subscription closed before connection was established.'))
      await expect((await show()).attempt).rejects.toThrow('relays was lost')
    })
  })
})
