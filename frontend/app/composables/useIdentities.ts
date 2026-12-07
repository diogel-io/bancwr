// The identities this bunker signs as (#103), or with several bunkers every bunker's (#151), each
// tagged with the bunker that holds it. With only the primary, as on every single-key
// bunker, nothing about identities is shown anywhere: `several` is false. Each is a department
// (#147) unless it is administrator only; `led` are those the signed-in member leads.
import type { BunkerIdentity } from '#shared/types/bunker'

//
// With `retired`, retired identities (#146) are listed too, for an administrator, so the log can
// still name an identity that signed before it was retired. Signers get the same list either way.
export function useIdentities(options: { retired?: boolean } = {}) {
  // Every bunker's identities, each with its bunker's id (#151): one list, as with one bunker.
  const identities = options.retired
    ? useAllBunkers<BunkerIdentity>('/identities', 'bunker-identities-retired', { query: { retired: 'true' } })
    : useAllBunkers<BunkerIdentity>('/identities', 'bunker-identities')
  const list = computed(() => identities.data.value ?? [])
  const several = computed(() => list.value.length > 1)
  /** The identities whose departments the signed-in member leads (#147). */
  const led = computed(() => list.value.filter(i => i.my_role === 'lead'))
  const isLead = computed(() => led.value.length > 0)
  /** The signed-in member's own keys held by a bunker (#138): only they use each. */
  const auth = useAuth()
  const self = computed(() => auth.state.value.status === 'signed-in' ? auth.state.value.pubkey : '')
  const mine = computed(() => list.value.filter(i => !!i.owner && i.owner === self.value))

  /** Whether the signed-in member leads the department of this identity (None: the primary). */
  function leads(pubkey: string | null | undefined): boolean {
    const identity = pubkey ? list.value.find(i => i.pubkey === pubkey) : list.value.find(i => i.is_primary)
    return identity?.my_role === 'lead'
  }

  /** An identity's label by key, or a short npub when it is not listed. */
  function label(pubkey: string | null | undefined): string {
    if (!pubkey) return list.value.find(i => i.is_primary)?.label ?? 'Primary'
    const identity = list.value.find(i => i.pubkey === pubkey)
    return identity?.label ?? `${pubkey.slice(0, 8)}…`
  }

  return { identities, list, several, label, led, isLead, leads, mine }
}
