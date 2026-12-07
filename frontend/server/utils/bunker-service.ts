// Calls a bunker as the frontend itself (the `service` identity, #25), for what sign-in needs
// before anyone is signed in: the bunker's own pubkey (GET /api/bunker/status), a key lookup
// (GET /api/bunker/team/by-pubkey/:pubkey) and, on a member-proof bunker, a challenge and a proof
// (POST /api/bunker/auth/challenge and /proof, #151). The bunker refuses the service identity
// anything else. Each call goes to one bunker, the default unless named, signed with that bunker's
// own secret.
import type { H3Event } from 'h3'
import { proxyHeaders, SERVICE_IDENTITY } from './auth/proxy-signature'
import { defaultBunker, type BunkerTarget } from './bunkers'

export interface ServiceFetchOptions {
  bunker?: BunkerTarget
  method?: 'GET' | 'POST'
  /** Sent as JSON. The signature covers the exact string sent. */
  body?: unknown
}

export async function bunkerServiceFetch<T>(event: H3Event, path: `/api/bunker/${string}`, options: ServiceFetchOptions = {}): Promise<T> {
  const bunker = options.bunker ?? defaultBunker(useRuntimeConfig(event))
  const method = options.method ?? 'GET'
  const body = options.body === undefined ? '' : JSON.stringify(options.body)
  const headers: Record<string, string> = bunker.secret ? { ...proxyHeaders(bunker.secret, SERVICE_IDENTITY, method, path, body) } : {}
  if (body) headers['Content-Type'] = 'application/json'
  // An absolute URL to the bunker, not a Nitro route, so Nitro's typed-route inference does not
  // apply; the caller states the response type.
  return await $fetch<T>(`${bunker.origin}${path}`, { method, headers, body: body || undefined }) as T
}
