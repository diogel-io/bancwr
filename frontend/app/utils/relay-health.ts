// How the health card describes one of the bunker's relays (#157): connected or not, and, once
// the bunker's delivery checks have come back from it, whether it is still delivering requests.
import type { RelayHealth } from '#shared/types/bunker'
import { relativeTime } from '~/utils/connections'

export type RelayTone = 'ok' | 'quiet' | 'down'

export interface RelayState {
  tone: RelayTone
  /** Short text beside the relay's address. */
  label: string
  /** When its last delivery check came back, for a tooltip. Empty when none has. */
  lastCheck: string
}

export function relayState(relay: RelayHealth, now = Date.now()): RelayState {
  const lastCheck = relay.last_echo_at ? `Last delivery check returned ${relativeTime(relay.last_echo_at, now)}` : ''
  if (!relay.connected) return { tone: 'down', label: 'not connected', lastCheck }
  if (relay.delivering === false) return { tone: 'quiet', label: 'connected, not delivering', lastCheck }
  if (relay.delivering === undefined) return { tone: 'ok', label: 'connected, delivery not confirmed yet', lastCheck }
  return { tone: 'ok', label: 'connected', lastCheck }
}
