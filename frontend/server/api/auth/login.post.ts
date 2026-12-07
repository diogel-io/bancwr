// POST /api/auth/login: sign in with a NIP-98 event (ADR "Sign-in"). 200 starts a session;
// 401 not_authenticated with a reason sends the user back to sign-in; 403 forbidden bunker_key
// refuses the bunker's own key; 403 not_registered with the npub sends them to the no-access page.
//
// A key that proves itself but is not in the vault still gets a session, one that grants nothing:
// /api/auth/session answers 403 not_registered and the bunker refuses every proxied call. Without
// it, the no-access page could not survive a navigation or offer sign-out, and a key registered
// later would have to sign in again. (Amends ADR rule 11, which said no session; see #11.)
import { npubEncode } from 'nostr-tools/nip19'
import { challengeStore } from '../../utils/auth/challenges'
import { LoginError, verifyLoginRequest } from '../../utils/auth/login-event'
import { bunkerSessions } from '../../utils/auth/member-proof'
import { BunkerKeysUnknown, bunkerLacksAdministrator, bunkerPubkeys, memberRole } from '../../utils/auth/members'
import { startSession } from '../../utils/auth/session'

export default defineEventHandler(async (event) => {
  const config = useRuntimeConfig(event)

  let pubkey: string
  const authorization = getHeader(event, 'authorization')
  const body = (await readRawBody(event, 'utf8')) ?? ''
  try {
    const bunker = await bunkerPubkeys(event)
    pubkey = verifyLoginRequest({
      authorization,
      method: event.method,
      body,
      siteOrigin: config.siteOrigin,
      bunkerPubkey: bunker.primary,
      identityPubkeys: bunker.identities,
      challenges: challengeStore
    })
  } catch (error) {
    if (error instanceof LoginError) {
      setResponseStatus(event, error.statusCode)
      return error.statusCode === 401
        ? { error: 'not_authenticated', reason: error.code }
        : { error: 'forbidden', reason: error.code }
    }
    if (error instanceof BunkerKeysUnknown) {
      throw createError({ statusCode: 503, statusMessage: error.message, data: { error: 'bunker_unreachable', bunker: error.bunkerId } })
    }
    throw error
  }

  const npub = npubEncode(pubkey)
  // The same event and body to each member-proof bunker, which checks them itself (#151). The
  // console's own checks passed, so the header is there.
  await startSession(event, pubkey, await bunkerSessions(event, authorization!, body))
  const role = await memberRole(event, pubkey)
  if (!role) {
    setResponseStatus(event, 403)
    // With no administrator, the no-access page explains how the first one is set (#74).
    return (await bunkerLacksAdministrator(event))
      ? { error: 'not_registered', npub, noAdministrator: true }
      : { error: 'not_registered', npub }
  }
  return { pubkey, npub, role }
})
