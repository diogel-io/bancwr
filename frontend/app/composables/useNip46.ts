// A NIP-46 remote signer, reached through relays (#11). Client-only: relay I/O never runs during
// SSR (see "Nostr (nostr-tools)" in the README).
//
// The client keypair is disposable and is not the user's key (NIP-46). It lives in this tab's
// sessionStorage, so later signing (#30) can reuse the connection, and is deleted on sign-out,
// after a courtesy `logout` to the signer.
import { BunkerSigner, createNostrConnectURI } from 'nostr-tools/nip46'
import { generateSecretKey, getPublicKey } from 'nostr-tools/pure'
import { bytesToHex, hexToBytes } from 'nostr-tools/utils'
import type { NostrSigner } from '~/utils/nostr-sign-in'
import { codeRelays, parseBunkerUri, type BunkerPointer } from '~/utils/nip46'
import { DEFAULT_PROFILE_RELAYS, parseRelayList } from '~/utils/profile-relays'
/** A NIP-46 signer as the app uses it: signing, and which key it signs with. */
export interface RemoteSigner extends NostrSigner {
  getPublicKey(): Promise<string>
}

const STORAGE_KEY = 'bancwr-nip46'
/** No answer to `connect` in this long: wrong relay, or the signer is offline. */
export const CONNECT_TIMEOUT_MS = 30_000
/** Inside the 120 s window a sign-in event is valid for (ADR rule 5), allowing for the round trip. */
export const SIGN_TIMEOUT_MS = 110_000

/** How long a QR code waits to be scanned and approved. */
export const SCAN_TIMEOUT_MS = 300_000

export type Nip46Phase = 'idle' | 'waiting-for-scan' | 'connecting' | 'signing' | 'awaiting-approval'

export class Nip46Cancelled extends Error {
  constructor() {
    super('Cancelled')
  }
}

export class Nip46Timeout extends Error {}

let live: BunkerSigner | undefined
let cancelLive: (() => void) | undefined

export function useNip46() {
  const phase = useState<Nip46Phase>('nip46-phase', () => 'idle')
  /** A URL the signer asked the user to open to approve (NIP-46 auth_url); never opened for them. */
  const approvalUrl = useState<string | undefined>('nip46-approval-url', () => undefined)
  const config = useRuntimeConfig().public

  /** Connects to the signer in `uri` and returns a NostrSigner that signs through it. */
  async function connect(uri: string): Promise<RemoteSigner> {
    const pointer = parseBunkerUri(uri)
    if ('error' in pointer) throw new Error(pointer.error)

    await close()
    const clientKey = generateSecretKey()
    sessionStorage.setItem(STORAGE_KEY, JSON.stringify({ clientKey: bytesToHex(clientKey), pointer }))
    const signer = BunkerSigner.fromBunker(clientKey, pointer, { onauth })
    live = signer

    phase.value = 'connecting'
    await guarded(signer.connect(), CONNECT_TIMEOUT_MS, 'The signer did not answer. Check the relay in the connection string, and that the signer is online.')

    return wrap(signer)
  }

  /**
   * Connects to whichever signer scans a fresh `nostrconnect://` code, which `show` is given to
   * display. Anyone who sees the code can answer it with their own key, so the caller must check or
   * confirm the key before using the signer. No permissions are asked for: the signer's user
   * approves each request.
   */
  async function connectByCode(show: (uri: string) => void): Promise<RemoteSigner> {
    await close()
    const configured = parseRelayList(config.profileRelays)
    const relays = codeRelays(configured.length ? configured : DEFAULT_PROFILE_RELAYS)
    const clientKey = generateSecretKey()
    const uri = createNostrConnectURI({
      clientPubkey: getPublicKey(clientKey),
      relays,
      secret: bytesToHex(crypto.getRandomValues(new Uint8Array(16))),
      name: 'Bancwr',
      url: window.location.origin
    })

    phase.value = 'waiting-for-scan'
    show(uri)
    const waiting = new AbortController()
    try {
      const signer = await guarded(
        BunkerSigner.fromURI(clientKey, uri, { onauth, skipSwitchRelays: true }, waiting.signal).catch(() => {
          throw new Error('The connection to the relays was lost before a signer answered. Show a new code and try again.')
        }),
        SCAN_TIMEOUT_MS,
        'No signer answered the code in time. Show a new code and try again.'
      )
      live = signer
      // The secret has done its work, and resuming needs only the signer's key and relays.
      const pointer: BunkerPointer = { pubkey: signer.bp.pubkey, relays: signer.bp.relays, secret: null }
      sessionStorage.setItem(STORAGE_KEY, JSON.stringify({ clientKey: bytesToHex(clientKey), pointer }))
      // Signers commonly ask their user before saying which key they hold.
      phase.value = 'awaiting-approval'
      return wrap(signer, SIGN_TIMEOUT_MS)
    } catch (failure) {
      // Stop listening, so a signer that answers late connects to nothing.
      waiting.abort()
      throw failure
    }
  }

  /**
   * This tab's signer from the stored connection, for signing after sign-in (#30), or undefined
   * when there is none (another tab, or signed in with NIP-07). The signer already approved this
   * client key at sign-in, so there is no new `connect`.
   */
  function resume(): RemoteSigner | undefined {
    if (!import.meta.client) return undefined
    if (!live) {
      const stored = sessionStorage.getItem(STORAGE_KEY)
      if (!stored) return undefined
      const { clientKey, pointer } = JSON.parse(stored) as { clientKey: string, pointer: BunkerPointer }
      live = BunkerSigner.fromBunker(hexToBytes(clientKey), pointer, { onauth })
    }
    return wrap(live)
  }

  function onauth(url: string) {
    approvalUrl.value = url
    phase.value = 'awaiting-approval'
  }

  function wrap(signer: BunkerSigner, keyTimeout = CONNECT_TIMEOUT_MS): RemoteSigner {
    return {
      signEvent: async (template) => {
        phase.value = 'signing'
        approvalUrl.value = undefined
        try {
          return await guarded(signer.signEvent(template), SIGN_TIMEOUT_MS, 'The signer did not sign in time. Approve the request in your signer, then try again.')
        } finally {
          // Back to idle once answered, so a later wait (a save, an upload) starts clean.
          if (phase.value === 'signing' || phase.value === 'awaiting-approval') phase.value = 'idle'
        }
      },
      getPublicKey: () => guarded(signer.getPublicKey(), keyTimeout, 'The signer did not answer.')
    }
  }

  /** Stops waiting: closes the connection. The key stays only if the user is signed in. */
  async function cancel() {
    cancelLive?.()
    await close()
    sessionStorage.removeItem(STORAGE_KEY)
  }

  /** After a sign-in attempt, successful or not. */
  function settle() {
    phase.value = 'idle'
    approvalUrl.value = undefined
  }

  /** On sign-out: tell the signer, best effort, then delete the client key. */
  async function forget() {
    const stored = import.meta.client ? sessionStorage.getItem(STORAGE_KEY) : null
    if (stored && !live) {
      const { clientKey, pointer } = JSON.parse(stored) as { clientKey: string, pointer: BunkerPointer }
      live = BunkerSigner.fromBunker(hexToBytes(clientKey), pointer)
    }
    if (live) {
      await Promise.race([live.logout().catch(() => undefined), new Promise(resolve => setTimeout(resolve, 3000))])
    }
    await close()
    if (import.meta.client) sessionStorage.removeItem(STORAGE_KEY)
    settle()
  }

  async function close() {
    const signer = live
    live = undefined
    await signer?.close().catch(() => undefined)
  }

  function guarded<T>(work: Promise<T>, ms: number, timeoutMessage: string): Promise<T> {
    return new Promise<T>((resolve, reject) => {
      const timer = setTimeout(() => reject(new Nip46Timeout(timeoutMessage)), ms)
      cancelLive = () => {
        clearTimeout(timer)
        reject(new Nip46Cancelled())
      }
      work.then(resolve, reject).finally(() => {
        clearTimeout(timer)
        cancelLive = undefined
      })
    })
  }

  return { phase, approvalUrl, connect, connectByCode, resume, cancel, settle, forget }
}
