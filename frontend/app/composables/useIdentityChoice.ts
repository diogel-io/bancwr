// Choosing the identity a connection signs as, and the member it is for, as issuing a token (#103,
// #137, #142, #147) and connecting from a nostrconnect:// code (#148) both do. With several bunkers
// (#151) the identities are every bunker's, each named with its bunker, and the choice also picks the
// bunker: the members offered are that bunker's team, and the member's role there decides whether
// they choose the member and approvals.
import { npubEncode } from 'nostr-tools/nip19'
import type { Ref } from 'vue'
import { isRole } from '#shared/types/bunker'
import type { BunkerIdentity, TeamMember } from '#shared/types/bunker'
import type { OnBunker } from '~/composables/useBunkers'

export interface IdentityChoiceProps {
  members: OnBunker<TeamMember>[]
  self: string
  administrator?: boolean
  administers?: (bunker: string | undefined) => boolean
  bunkerLabel?: (bunker: string | undefined) => string
  identities?: OnBunker<BunkerIdentity>[]
}

/** A select item's value: an identity on its bunker. Never empty, as a select item cannot be. */
function identityKey(identity: OnBunker<BunkerIdentity>): string {
  return `${identity.bunker ?? ''}|${identity.is_primary ? 'primary' : identity.pubkey}`
}

export function useIdentityChoice(props: IdentityChoiceProps, forPubkey: Ref<string>) {
  // Another member's own key (#138) is never offered, administrators included: only its owner uses it.
  const all = computed(() => (props.identities ?? []).filter(i => !i.owner || i.owner === props.self))
  /** Whether the member administers a bunker: with one, as signed in; with several, there. */
  const administersOn = (bunker: string | undefined) => props.administers ? props.administers(bunker) : !!props.administrator
  // The bunker's own identities, as the bunker counts them for grants: members' own keys (#138) don't count.
  const onBunker = (bunker: string | undefined) => all.value.filter(i => i.bunker === bunker && !i.owner)
  // Untagged members (a single bunker) are on every bunker.
  const membersOf = (bunker: string | undefined) => props.members.filter(m => !bunker || !m.bunker || m.bunker === bunker)

  /** The identity chosen, by identityKey; empty until one is. */
  const identity = ref('')
  const choosesIdentity = computed(() => all.value.length > 1)
  // Only the identities the chosen member may use, as the bunker decides it (`identity_allowed`): an
  // administrator every one, anyone on a bunker with only the primary that one, anyone else those
  // they are granted. The bunker refuses the rest (no_identity_access). A signer's list is already
  // only those they may use, without `members` (#142): offer it whole. With several bunkers, an
  // administrator's choice of member must also be on that bunker's team.
  const identityItems = computed(() => all.value
    .filter((i) => {
      // The member's own key (#138): only for themselves.
      if (i.owner) return forPubkey.value === props.self
      if (!administersOn(i.bunker)) return true
      const member = membersOf(i.bunker).find(m => m.pubkey === forPubkey.value)
      if (props.administers && !member) return false
      return member?.role === 'administrator' || onBunker(i.bunker).length <= 1 || (i.members ?? []).includes(forPubkey.value)
    })
    .map(i => ({ label: props.bunkerLabel ? `${i.label} (${props.bunkerLabel(i.bunker)})` : i.label, value: identityKey(i) })))
  watch(identityItems, (items) => {
    if (items.some(i => i.value === identity.value)) return
    // At first the primary, as a bunker with one identity always signs as it; after, the first left.
    const first = identity.value ? undefined : all.value.find(i => i.is_primary && items.some(item => item.value === identityKey(i)))
    identity.value = first ? identityKey(first) : items[0]?.value ?? ''
  }, { immediate: true })
  /** The identity chosen, once the list has loaded. */
  const chosenIdentity = computed(() => all.value.find(i => identityKey(i) === identity.value))
  /** Whether the member administers the chosen identity's bunker. */
  const administrator = computed(() => administersOn(chosenIdentity.value?.bunker))
  /** Whether the identity chosen is the member's own key (#138): issued on its own route, for them alone. */
  const owned = computed(() => !!chosenIdentity.value?.owner && chosenIdentity.value.owner === props.self)
  // Who manages a connection that signs as it (#147): administrators, and the leads of its department,
  // who choose the member and may require approval; on a member's own key, its owner alone (#138), who
  // may require approval but connects only for themselves. The bunker checks it again.
  const manages = computed(() => owned.value || (!chosenIdentity.value?.owner && (administrator.value || chosenIdentity.value?.my_role === 'lead')))

  /** "Label (npub)" for one of the bunker's keys, with its bunker when there are several. */
  function describe(known: OnBunker<BunkerIdentity>): string {
    const named = `${known.label} (${known.npub ?? npubEncode(known.pubkey)})`
    return props.bunkerLabel ? `${named} on ${props.bunkerLabel(known.bunker)}` : named
  }
  /** "Label (npub)" for a key, or its npub alone when it is not listed. */
  function describeIdentity(pubkey: string): string {
    const known = (chosenIdentity.value?.pubkey === pubkey ? chosenIdentity.value : undefined) ?? all.value.find(i => i.pubkey === pubkey)
    return known ? describe(known) : npubEncode(pubkey)
  }
  // The identity the app will sign as (#137). Undefined while the identities load, or when the
  // member may use none of them; the form then claims no key.
  const signsAs = computed(() => {
    if (!identityItems.value.some(i => i.value === identity.value)) return undefined
    return chosenIdentity.value && describe(chosenIdentity.value)
  })
  const noIdentity = computed(() => all.value.length > 0 && !identityItems.value.length)

  // Only members with a recognised role, who can all sign (#77, #143). A row stored before #24 with
  // another role grants nothing, and the bunker refuses a token for one (member_cannot_sign).
  const memberItems = computed(() => membersOf(chosenIdentity.value?.bunker)
    .filter(m => m.npub && isRole(m.role))
    // A lead issues for the members of the department they chose (#147); an administrator for anyone;
    // on their own key (#138), a member for themselves alone.
    .filter(m => owned.value ? m.pubkey === props.self : administrator.value || (chosenIdentity.value?.members ?? []).includes(m.pubkey))
    .map(m => ({ label: m.pubkey === props.self ? `${m.name} (you)` : m.name, value: m.pubkey })))
  watch(memberItems, (items) => {
    if (!items.some(i => i.value === forPubkey.value)) forPubkey.value = props.self
  })

  /** What to send for the identity: nothing for a primary, as the bunker signs as it by default. */
  const identityRequest = computed(() => chosenIdentity.value && !chosenIdentity.value.is_primary ? { identity: chosenIdentity.value.pubkey } : {})

  return { identity, choosesIdentity, identityItems, chosenIdentity, administrator, owned, manages, describeIdentity, signsAs, noIdentity, memberItems, identityRequest }
}
