// Connected apps (#31) over #53's API: the connections and tokens (scoped to the caller by the
// bunker: a signer's own, #142, and a lead's departments', #147), and for administrators and leads
// the vault's members, to name whom each connection is for. With several bunkers (#151) each list is
// every bunker's, each item tagged with its bunker, and each write goes to the bunker that owns it:
// a revoke to the item's, an issue or a nostrconnect code to the chosen identity's.
import type { IssueTokenRequest, IssueTokenResponse, Nip46Connection, Nip46Token, NostrConnectPreview, NostrConnectRequest, TeamMember } from '#shared/types/bunker'

export function useConnections() {
  const auth = useAuth()
  const pubkey = computed(() => auth.state.value.status === 'signed-in' ? auth.state.value.pubkey : '')
  const isAdministrator = computed(() => auth.state.value.status === 'signed-in' && auth.state.value.role === 'administrator')
  const { bunkers, several, base } = useBunkers()

  /**
   * Whether the member administers a bunker. With one, their role as signed in; with several, their
   * role on that bunker, which can differ from the default's (#151).
   */
  function administers(bunker: string | undefined): boolean {
    if (!several.value) return isAdministrator.value
    const id = bunker ?? bunkers.value.find(b => b.default)?.id
    return bunkers.value.find(b => b.id === id)?.role === 'administrator'
  }
  const administersAny = computed(() => isAdministrator.value || (several.value && bunkers.value.some(b => b.role === 'administrator')))

  const connections = useAllBunkers<Nip46Connection>('/connections', 'nip46-connections')
  const tokens = useAllBunkers<Nip46Token>('/connections/tokens', 'nip46-tokens')
  // Each bunker's own team: one that refuses it (the member only signs there) is left out.
  const team = useAllBunkers<TeamMember>('/team', 'nip46-team', { immediate: isAdministrator.value })
  // A department lead (#147) also sees their departments' connections and issues them for its
  // members, so they read the team too, once their departments are known; as does an administrator
  // of a bunker other than the default, once the bunkers are known (#151).
  const { isLead } = useIdentities()
  const managesAny = computed(() => administersAny.value || isLead.value)
  watch(managesAny, (manages) => {
    if (manages && !isAdministrator.value && !team.data.value?.length) void team.execute()
  }, { immediate: true })

  /** A member's name by key: "you", the vault name on any bunker's team read, or a short npub. */
  function memberName(key: string): string {
    if (key === pubkey.value) return 'you'
    const member = team.data.value?.find(m => m.pubkey === key)
    return member?.name ?? `${key.slice(0, 8)}…`
  }

  async function refresh() {
    await Promise.all([connections.refresh(), tokens.refresh()])
  }

  async function revoke(id: string, bunker?: string) {
    await $fetch(`${base(bunker)}/connections/${encodeURIComponent(id)}`, { method: 'DELETE' })
    await refresh()
  }

  async function revokeToken(id: string, bunker?: string) {
    await $fetch(`${base(bunker)}/connections/tokens/${encodeURIComponent(id)}`, { method: 'DELETE' })
    await refresh()
  }

  /**
   * Issues a token on the bunker holding its identity; the response's `uri` is the only time its
   * secret is seen. `own`: on the member's own key (#138), through the route for it alone.
   */
  async function issue(request: IssueTokenRequest, bunker?: string, own = false): Promise<IssueTokenResponse> {
    const route = own ? 'own-tokens' : 'tokens'
    const issued = await $fetch<IssueTokenResponse>(`${base(bunker)}/connections/${route}`, { method: 'POST', body: request })
    await refresh()
    return issued
  }

  /** Reads an app's nostrconnect:// code (#148) on the bunker that would answer it; changes nothing. */
  async function preview(uri: string, bunker?: string): Promise<NostrConnectPreview> {
    return await $fetch<NostrConnectPreview>(`${base(bunker)}/connections/nostrconnect/preview`, { method: 'POST', body: { uri } })
  }

  /** Connects the app in a nostrconnect:// code (#148): the chosen identity's bunker answers it on its relays. */
  async function connectApp(request: NostrConnectRequest, bunker?: string): Promise<Nip46Connection> {
    const connection = await $fetch<Nip46Connection>(`${base(bunker)}/connections/nostrconnect`, { method: 'POST', body: request })
    await refresh()
    return connection
  }

  return { pubkey, isAdministrator, administers, managesAny, severalBunkers: several, connections, tokens, team, memberName, refresh, revoke, revokeToken, issue, preview, connectApp }
}
