// The session: h3's own sealed cookie (decided in #23; nuxt-auth-utils wraps the same primitive),
// holding nothing but a session id that the server-side registry resolves to a pubkey (#11). The
// registry keeps its entries on disk (#100), so every call to it is awaited: signing out has
// removed the entry before the response goes.
import type { H3Event } from 'h3'
import { useSession } from 'h3'
import { SESSION_MAX_AGE_SECONDS } from './constants'
import { endBunkerSessions } from './member-proof'
import { sessionRegistry, type LiveSession } from './sessions'

/** The session cookie's name. The origin check (middleware/origin.ts) looks for it too. */
export const SESSION_COOKIE = 'bancwr-session'

interface SessionCookie {
  sid?: string
}

function cookieSession(event: H3Event) {
  return useSession<SessionCookie>(event, {
    name: SESSION_COOKIE,
    password: useRuntimeConfig(event).sessionPassword,
    maxAge: SESSION_MAX_AGE_SECONDS,
    cookie: { httpOnly: true, secure: true, sameSite: 'strict', path: '/' }
  })
}

/** The signed-in pubkey (hex), or undefined. */
export async function sessionPubkey(event: H3Event): Promise<string | undefined> {
  const session = await cookieSession(event)
  return await sessionRegistry.pubkey(session.data.sid)
}

/** The signed-in pubkey and the session each member-proof bunker started for it (#151). */
export async function liveSession(event: H3Event): Promise<LiveSession | undefined> {
  const session = await cookieSession(event)
  return await sessionRegistry.live(session.data.sid)
}

/**
 * Starts a new session for this pubkey, with each bunker's session for it, ending any earlier one
 * in this browser. The earlier one's bunker sessions are ended there too.
 */
export async function startSession(event: H3Event, pubkey: string, bunkers: Record<string, string> = {}) {
  await endSession(event)
  const session = await cookieSession(event)
  await session.update({ sid: await sessionRegistry.create(pubkey, bunkers) })
}

/**
 * Ends the session: the id is revoked, so a copy of the cookie stops working too, and each bunker
 * that started a session for it ends that one (#151), best effort: a bunker that can't be reached
 * lets its session expire.
 */
export async function endSession(event: H3Event) {
  const session = await cookieSession(event)
  const live = await sessionRegistry.live(session.data.sid)
  await sessionRegistry.revoke(session.data.sid)
  await session.clear()
  if (live) await endBunkerSessions(event, live)
}
