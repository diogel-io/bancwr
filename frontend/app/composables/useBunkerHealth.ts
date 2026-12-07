// The bunker's health for the navbar indicator and the dashboard card (#28), from #27's status
// response. One shared state and, in the browser, one poll however many indicators are mounted.
// With several bunkers (#151) it is the worst of theirs, with each bunker as one check.
import type { BunkerStatus, CheckStatus, HealthCheck, HealthState } from '#shared/types/bunker'
import type { BunkerSummary } from '#shared/types/bunkers'

/** `unknown` until the first answer, so the indicator never starts green. */
export type IndicatorState = 'unknown' | HealthState

export interface BunkerHealth {
  state: IndicatorState
  checks: HealthCheck[]
  pubkey?: string
  /** Epoch milliseconds of the last answer, or of the last failed attempt. */
  checkedAt?: number
}

export const HEALTH_POLL_MS = 30_000

/** A bunker that is down cannot say so itself: no answer is red, with this as its only check. */
export const NO_ANSWER: HealthCheck = {
  name: 'bunker',
  status: 'fail',
  detail: 'The bunker did not answer. It may be stopped, or the frontend cannot reach it.'
}

const ORDER: HealthState[] = ['healthy', 'degraded', 'unhealthy']
const AS_CHECK: Record<BunkerSummary['status'], { status: CheckStatus, detail: string }> = {
  healthy: { status: 'pass', detail: 'Healthy.' },
  degraded: { status: 'warn', detail: 'Degraded: open its Config page for each check.' },
  unhealthy: { status: 'fail', detail: 'Down: open its Config page for each check.' },
  unreachable: { status: 'fail', detail: 'Did not answer. It may be stopped, or the console cannot reach it.' }
}

/** Several bunkers' health: the worst of theirs, each bunker one check, named by its label (#151). */
export function combinedHealth(bunkers: readonly Pick<BunkerSummary, 'id' | 'label' | 'status'>[]): { state: HealthState, checks: HealthCheck[] } {
  const states = bunkers.map(b => b.status === 'unreachable' ? 'unhealthy' : b.status)
  const state = states.reduce<HealthState>((worst, s) => ORDER.indexOf(s) > ORDER.indexOf(worst) ? s : worst, 'healthy')
  return { state, checks: bunkers.map(b => ({ name: b.label, ...AS_CHECK[b.status] })) }
}

export function useBunkerHealth() {
  const health = useState<BunkerHealth>('bunker-health', () => ({ state: 'unknown', checks: [] }))
  const requestFetch = useRequestFetch()

  const bunkerList = useBunkers()

  async function refresh() {
    // The default bunker's status and the bunker list side by side, so one bunker costs one round trip.
    let status = requestFetch<BunkerStatus>('/api/bunker/status')
    status.catch(() => undefined)
    await bunkerList.refresh()
    // A member one bunker holds sees that bunker's own checks, as with one bunker; a member of
    // several sees the worst of every bunker's health, each bunker one check.
    const only = bunkerList.mine.value.length === 1 ? bunkerList.mine.value[0]! : undefined
    if (only && !only.default) {
      status = requestFetch<BunkerStatus>(`${bunkerList.base(only.id)}/status`)
      status.catch(() => undefined)
    }
    if (bunkerList.several.value) {
      const combined = combinedHealth(bunkerList.bunkers.value)
      const pubkey = bunkerList.bunkers.value.find(b => b.default)?.pubkey ?? health.value.pubkey
      health.value = { ...combined, pubkey: pubkey ?? undefined, checkedAt: Date.now() }
      return
    }
    try {
      const answered = await status
      health.value = { state: answered.status, checks: answered.checks ?? [], pubkey: answered.pubkey, checkedAt: Date.now() }
    } catch (error) {
      const code = (error as { statusCode?: number, status?: number }).statusCode ?? (error as { status?: number }).status
      // The session or the role, not the bunker's health: the middleware's next navigation deals
      // with it, and showing "Down" to someone whose session expired would be wrong.
      if (code === 401 || code === 403) return
      health.value = { state: 'unhealthy', checks: [NO_ANSWER], pubkey: health.value.pubkey, checkedAt: Date.now() }
    }
  }

  /** Fetches once if nothing has answered yet: during server rendering, or on a client-only mount. */
  async function ensure() {
    if (health.value.state === 'unknown') await refresh()
  }

  return { health, refresh, ensure }
}

// The browser's single poll, shared by every mounted indicator.
let subscribers = 0
let timer: ReturnType<typeof setInterval> | undefined
let poll: (() => Promise<void>) | undefined

function startTimer() {
  stopTimer()
  timer = setInterval(() => poll?.(), HEALTH_POLL_MS)
}

function stopTimer() {
  if (timer) clearInterval(timer)
  timer = undefined
}

// Paused while the tab is hidden; on return, checked at once rather than up to 30 s later.
function onVisibilityChange() {
  if (document.visibilityState === 'hidden') {
    stopTimer()
  } else {
    poll?.()
    startTimer()
  }
}

/** Starts polling while at least one caller is mounted. Call from onMounted; call the result on unmount. */
export function subscribeToBunkerHealth(refresh: () => Promise<void>): () => void {
  poll = refresh
  if (subscribers++ === 0) {
    document.addEventListener('visibilitychange', onVisibilityChange)
    if (document.visibilityState !== 'hidden') startTimer()
  }
  let subscribed = true
  return () => {
    if (!subscribed) return
    subscribed = false
    if (--subscribers === 0) {
      stopTimer()
      document.removeEventListener('visibilitychange', onVisibilityChange)
    }
  }
}
