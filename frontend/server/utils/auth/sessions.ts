// The server-side list of live sessions (#11). The session cookie is sealed, but a sealed cookie is
// stateless: without this list, signing out could not stop a copy of the cookie working until it
// expired. The cookie carries only a random session id; this list says whose it is and whether it
// is still live.
//
// The list is kept in a store (#100): files in NUXT_SESSION_STORE_DIR, which compose puts at
// ./sessions on the host, so a restart or upgrade of the frontend signs nobody out. Each entry is
// filed under the SHA-256 of its id, never the id itself, so whoever can read the directory still
// cannot rebuild a cookie (which is sealed with NUXT_SESSION_PASSWORD besides). Without the setting
// (pnpm dev, the unit tests) the store is in memory, as it was before. One frontend instance only,
// as compose.yaml runs it.
//
// Since #151 each entry also holds the session every member-proof bunker started for the member,
// by bunker id: bearer tokens for that bunker, so whoever reads this store holds them until they
// expire (12 h; threat model A13). An entry from before #151 has none, and is ended when read, so
// the member signs in again and each bunker checks them. The store also keeps the keys each bunker
// last reported holding, so sign-in can refuse them (ADR rule 10) while that bunker is down.
import { createHash, randomBytes } from 'node:crypto'
import { createStorage, type Storage } from 'unstorage'
import memoryDriver from 'unstorage/drivers/memory'
import { SESSION_MAX_AGE_SECONDS } from './constants'

export interface LiveSession {
  pubkey: string
  expiresAt: number
  /** The session each member-proof bunker started for this member, by bunker id (#151). */
  bunkers: Record<string, string>
}

const STORE_KEY = /^[0-9a-f]{64}$/
/**
 * Where a bunker's last reported keys are kept: not an entry, so the sweep leaves it. No `:`, which
 * the file store would turn into a directory.
 */
const KEYS_PREFIX = 'bunker-keys-'

/** The store key for a session id: its SHA-256, so the store never holds a usable id. */
export function sessionStoreKey(id: string): string {
  return createHash('sha256').update(id).digest('hex')
}

function liveSession(value: unknown): LiveSession | undefined {
  if (typeof value !== 'object' || value === null) return undefined
  const { pubkey, expiresAt, bunkers } = value as Partial<LiveSession>
  if (typeof pubkey !== 'string' || typeof expiresAt !== 'number') return undefined
  // An entry from before #151 holds no bunker sessions: unreadable now, so it is ended.
  if (typeof bunkers !== 'object' || bunkers === null || Array.isArray(bunkers)) return undefined
  const tokens = Object.entries(bunkers).filter((pair): pair is [string, string] => typeof pair[1] === 'string')
  return { pubkey, expiresAt, bunkers: Object.fromEntries(tokens) }
}

export class SessionRegistry {
  constructor(
    private storage: Storage = createStorage({ driver: memoryDriver() }),
    private readonly maxAgeSeconds = SESSION_MAX_AGE_SECONDS,
    private readonly now: () => number = () => Math.floor(Date.now() / 1000)
  ) {}

  /** Keeps the sessions in this store from now on (the server plugin, at startup). */
  useStorage(storage: Storage) {
    this.storage = storage
  }

  /** Starts a session for this pubkey, with each bunker's own session for it, and returns its id. */
  async create(pubkey: string, bunkers: Record<string, string> = {}): Promise<string> {
    await this.sweep()
    const id = randomBytes(32).toString('hex')
    const session: LiveSession = { pubkey, expiresAt: this.now() + this.maxAgeSeconds, bunkers }
    await this.storage.setItem(sessionStoreKey(id), session)
    return id
  }

  /** The session's pubkey, if the id is live. An expired or unreadable entry is removed. */
  async pubkey(id: string | undefined): Promise<string | undefined> {
    return (await this.live(id))?.pubkey
  }

  /** The session, with its bunker sessions, if the id is live. */
  async live(id: string | undefined): Promise<LiveSession | undefined> {
    if (!id) return undefined
    const key = sessionStoreKey(id)
    const stored = await this.storage.getItem(key)
    if (stored === null) return undefined
    const session = liveSession(stored)
    if (!session || session.expiresAt < this.now()) {
      await this.storage.removeItem(key)
      return undefined
    }
    return session
  }

  /** Keeps the keys a bunker reported holding, for when it next can't be asked (#151). */
  async keepBunkerKeys(bunkerId: string, keys: string[]) {
    await this.storage.setItem(`${KEYS_PREFIX}${bunkerId}`, keys)
  }

  /** The keys a bunker last reported holding, or undefined when it never has. */
  async keptBunkerKeys(bunkerId: string): Promise<string[] | undefined> {
    const kept = await this.storage.getItem(`${KEYS_PREFIX}${bunkerId}`)
    return Array.isArray(kept) && kept.every(k => typeof k === 'string') ? kept as string[] : undefined
  }

  /** Ends the session. The entry is gone once this resolves, so a copy of its cookie fails. */
  async revoke(id: string | undefined) {
    if (id) await this.storage.removeItem(sessionStoreKey(id))
  }

  /** Removes expired and unreadable entries. Anything in the store that is not an entry is left. */
  async sweep() {
    const now = this.now()
    for (const key of await this.storage.getKeys()) {
      if (!STORE_KEY.test(key)) continue
      const session = liveSession(await this.storage.getItem(key))
      if (!session || session.expiresAt < now) await this.storage.removeItem(key)
    }
  }
}

export const sessionRegistry = new SessionRegistry()
