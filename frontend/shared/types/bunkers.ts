// The bunkers a console manages (#151), as GET /api/bunkers lists them for the signed-in member.
import type { BunkerStatus } from './bunker'

export interface BunkerSummary {
  /** The path segment in /api/bunkers/<id>/…. */
  id: string
  label: string
  /** The bunker /api/bunker/* reaches, and the console's own sign-in questions are asked of. */
  default: boolean
  /** Its health, or `unreachable` when it didn't answer. */
  status: BunkerStatus['status'] | 'unreachable'
  /** Its primary identity's npub, or null when unreachable. */
  pubkey: string | null
  /** Every identity it holds, hex. */
  identities: string[]
  /** The member's role there, or null when it doesn't hold them. */
  role: string | null
  /** Whether it started a bunker session for this member (member proof). */
  signedIn: boolean
}
