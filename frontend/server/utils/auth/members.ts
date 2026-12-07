// What sign-in asks the bunkers, as the `service` identity (#25): their own keys, and who a key is.
// Since #151 a console may manage several bunkers (server/utils/bunkers.ts): rule 10 refuses every
// bunker's keys, and a member's role is the highest any bunker gives them.
import type { H3Event } from 'h3'
import { decode } from 'nostr-tools/nip19'
import { ROLES } from '#shared/types/bunker'
import type { BunkerStatus, Role, TeamMember } from '#shared/types/bunker'
import { bunkerServiceFetch } from '../bunker-service'
import { configuredBunkers, type BunkerTarget } from '../bunkers'
import { sessionRegistry } from './sessions'

/** A bunker that can't be asked for its keys, and has never reported them to this console. */
export class BunkerKeysUnknown extends Error {
  constructor(readonly bunkerId: string) {
    super(`The bunker "${bunkerId}" can't be reached and has never reported its keys, so no one can sign in until it can`)
  }
}

/** One bunker's primary pubkey and every identity it holds (#103), hex, kept for when it's down. */
async function oneBunkersKeys(event: H3Event, bunker: BunkerTarget): Promise<string[]> {
  let status: BunkerStatus
  try {
    status = await bunkerServiceFetch<BunkerStatus>(event, '/api/bunker/status', { bunker })
  } catch {
    const kept = await sessionRegistry.keptBunkerKeys(bunker.id)
    if (!kept) throw new BunkerKeysUnknown(bunker.id)
    return kept
  }
  const decoded = decode(status.pubkey)
  if (decoded.type !== 'npub') throw new Error(`The bunker "${bunker.id}" reported a pubkey that is not an npub`)
  const keys = [decoded.data, ...(status.identities ?? [])]
  await sessionRegistry.keepBunkerKeys(bunker.id, keys)
  return keys
}

/**
 * Every bunker's primary pubkey and every identity it holds, hex: none of them may sign in (ADR
 * rule 10), since anyone a bunker signs for as one could otherwise sign in as it. `primary` is the
 * default bunker's. A bunker that doesn't answer is judged by the keys it last reported (#151);
 * one that never has fails sign-in with BunkerKeysUnknown, since its keys can't be refused unseen.
 */
export async function bunkerPubkeys(event: H3Event): Promise<{ primary: string, identities: string[] }> {
  const all = await Promise.all(configuredBunkers(useRuntimeConfig(event)).map(bunker => oneBunkersKeys(event, bunker)))
  return { primary: all[0]![0]!, identities: [...new Set(all.flat())] }
}

/**
 * Whether the bunker has no administrator (#74): its `administrator` health check warns. Then
 * nobody can register keys, and an unregistered key should be told how the first administrator is
 * set (BANCWR_ADMIN_PUBKEY), not to ask an administrator who doesn't exist.
 */
export function lacksAdministrator(status: Pick<BunkerStatus, 'checks'>): boolean {
  return status.checks.some(check => check.name === 'administrator' && check.status === 'warn')
}

/** Asks the bunker whether it has no administrator. Best effort: an unreadable status says no. */
export async function bunkerLacksAdministrator(event: H3Event): Promise<boolean> {
  try {
    return lacksAdministrator(await bunkerServiceFetch<BunkerStatus>(event, '/api/bunker/status'))
  } catch {
    return false
  }
}

/** The member's role on one bunker, or undefined when it doesn't hold them with a valid role. */
async function roleOn(event: H3Event, bunker: BunkerTarget, pubkey: string): Promise<Role | undefined> {
  try {
    const member = await bunkerServiceFetch<TeamMember>(event, `/api/bunker/team/by-pubkey/${pubkey}`, { bunker })
    return ROLES.includes(member.role as Role) ? member.role as Role : undefined
  } catch (error) {
    if ((error as { statusCode?: number }).statusCode === 404) return undefined
    throw error
  }
}

/** The highest of two roles, ROLES being highest first. */
export function higherRole(a: Role | undefined, b: Role | undefined): Role | undefined {
  if (!a) return b
  if (!b) return a
  return ROLES.indexOf(a) <= ROLES.indexOf(b) ? a : b
}

/**
 * The member's role: the highest any bunker gives them (#151), or undefined when none holds them
 * with a valid role. It decides what the console shows; each bunker still checks its own role on
 * every request. With one bunker, that bunker's role, and its failure is the caller's. With
 * several, a bunker that can't be reached gives none, so one bunker down doesn't sign everyone out.
 */
export async function memberRole(event: H3Event, pubkey: string): Promise<Role | undefined> {
  const bunkers = configuredBunkers(useRuntimeConfig(event))
  if (bunkers.length === 1) return await roleOn(event, bunkers[0]!, pubkey)
  const roles = await Promise.all(bunkers.map(bunker => roleOn(event, bunker, pubkey).catch(() => undefined)))
  return roles.reduce<Role | undefined>(higherRole, undefined)
}
