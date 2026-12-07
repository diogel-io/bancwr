// The bunkers this console manages (#151), from GET /api/bunkers. With one bunker, as on every
// deployment without NUXT_BUNKERS, or for a member only one bunker holds, `several` is false and
// nothing about bunkers is shown anywhere: every page reads and writes that bunker as before. With several, list pages read every bunker
// that holds the member and name the bunker beside each item, and each write goes to the bunker
// that owns what it changes, at /api/bunkers/<id>/*.
import type { BunkerSummary } from '#shared/types/bunkers'

/** An item read from one bunker, with that bunker's id: the one its writes go to. */
export type OnBunker<T> = T & { bunker?: string }

/** The base path for a bunker's API: the default's for none, or with a single bunker. */
export function bunkerBase(id: string | undefined, list: readonly Pick<BunkerSummary, 'id' | 'default'>[]): string {
  if (!id || list.length <= 1 || list.find(b => b.id === id)?.default) return '/api/bunker'
  return `/api/bunkers/${encodeURIComponent(id)}`
}

export function useBunkers() {
  const requestFetch = useRequestFetch()
  const bunkers = useState<BunkerSummary[]>('bunkers', () => [])
  const loaded = useState<boolean>('bunkers-loaded', () => false)

  /** Reads the list. Unreadable (an older console, or a test without it) reads as one bunker. */
  async function refresh() {
    try {
      bunkers.value = await requestFetch<BunkerSummary[]>('/api/bunkers')
    } catch {
      bunkers.value = []
    }
    loaded.value = true
  }

  async function ensure() {
    if (!loaded.value) await refresh()
  }

  /** The bunkers that hold the signed-in member, whose data they may read. */
  const mine = computed(() => bunkers.value.filter(b => b.role !== null))
  /** Whether more than one bunker holds the member: only then are bunkers named. */
  const several = computed(() => mine.value.length > 1)

  function base(id?: string): string {
    return bunkerBase(id, bunkers.value)
  }

  /** A bunker's label by id, or the id itself when it isn't listed. */
  function label(id: string | undefined): string {
    if (!id) return bunkers.value.find(b => b.default)?.label ?? ''
    return bunkers.value.find(b => b.id === id)?.label ?? id
  }

  return { bunkers, several, mine, ensure, refresh, base, label }
}

/**
 * Reads `path` (after `/api/bunker`) from every bunker that holds the member, each item tagged with
 * its bunker's id, the default's first. With one bunker it is a plain read of `/api/bunker<path>`,
 * as before. A bunker that fails is left out, so one bunker down doesn't empty the page; only when
 * every bunker fails does the read fail.
 */
export function useAllBunkers<T>(path: `/${string}`, key: string, options: { query?: Record<string, string>, immediate?: boolean } = {}) {
  const { bunkers, ensure, base } = useBunkers()
  const requestFetch = useRequestFetch()
  return useAsyncData<OnBunker<T>[]>(key, async () => {
    // The default bunker's answer is read beside the list, so one bunker costs one round trip.
    const fromDefault = requestFetch<T[]>(`/api/bunker${path}`, { query: options.query })
    fromDefault.catch(() => undefined)
    await ensure()
    if (bunkers.value.length <= 1) {
      const items = await fromDefault
      const only = bunkers.value[0]?.id
      return only ? items.map(item => ({ ...item, bunker: only })) : items as OnBunker<T>[]
    }
    const targets = bunkers.value.filter(b => b.role !== null)
    if (targets.length === 0) return []
    const read = await Promise.allSettled(targets.map(async (b): Promise<OnBunker<T>[]> =>
      (await (b.default ? fromDefault : requestFetch<T[]>(`${base(b.id)}${path}`, { query: options.query })))
        .map(item => ({ ...item, bunker: b.id }))
    ))
    const answered: OnBunker<T>[][] = []
    for (const result of read) if (result.status === 'fulfilled') answered.push(result.value)
    if (answered.length === 0) throw (read[0] as PromiseRejectedResult).reason
    return answered.flat()
  }, { default: () => [], immediate: options.immediate ?? true })
}
