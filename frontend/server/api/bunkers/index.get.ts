// GET /api/bunkers (#151): the bunkers this console manages, for the signed-in member: each one's id
// and label, whether it is the default (the one /api/bunker/* reaches), its health, the member's
// role there (none when it doesn't hold them) and whether it holds a bunker session for them. A
// bunker that doesn't answer is listed as unreachable rather than failing the list.
import type { BunkerStatus, TeamMember } from '#shared/types/bunker'
import type { BunkerSummary } from '#shared/types/bunkers'
import { liveSession } from '../../utils/auth/session'
import { bunkerServiceFetch } from '../../utils/bunker-service'
import { configuredBunkers } from '../../utils/bunkers'

export default defineEventHandler(async (event): Promise<BunkerSummary[]> => {
  const session = await liveSession(event)
  if (!session) throw createError({ statusCode: 401, statusMessage: 'Not signed in', data: { error: 'not_authenticated' } })
  return await Promise.all(configuredBunkers(useRuntimeConfig(event)).map(async (bunker, index) => {
    const status = await bunkerServiceFetch<BunkerStatus>(event, '/api/bunker/status', { bunker }).catch(() => undefined)
    const member = status
      ? await bunkerServiceFetch<TeamMember>(event, `/api/bunker/team/by-pubkey/${session.pubkey}`, { bunker }).catch(() => undefined)
      : undefined
    return {
      id: bunker.id,
      label: bunker.label,
      default: index === 0,
      status: status?.status ?? 'unreachable',
      pubkey: status?.pubkey ?? null,
      identities: status?.identities ?? [],
      role: member?.role ?? null,
      signedIn: Boolean(session.bunkers[bunker.id])
    }
  }))
})
