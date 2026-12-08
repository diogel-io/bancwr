// Choosing the identity a connection signs as (#103, #138): a member's own key is the bunker's for
// nobody else, so it never makes a single-key bunker count as having several identities.
import { describe, it, expect } from 'vitest'
import { ref } from 'vue'
import type { BunkerIdentity, TeamMember } from '#shared/types/bunker'
import { useIdentityChoice } from '~/composables/useIdentityChoice'

const me = 'a'.repeat(64)
const bob = 'b'.repeat(64)
const members = [
  { id: '1', name: 'Gary', pubkey: me, npub: 'npub1me', role: 'administrator' },
  { id: '2', name: 'Bob', pubkey: bob, npub: 'npub1bob', role: 'signer' }
] as TeamMember[]
// Before grants matter, the primary lists nobody as a member.
const primary: BunkerIdentity = { pubkey: 'e'.repeat(64), npub: 'npub1primary', label: 'Primary', is_primary: true, available: true, members: [] }
const mine: BunkerIdentity = { pubkey: 'f'.repeat(64), npub: 'npub1mine', label: 'My key', is_primary: false, available: true, owner: me }

describe('useIdentityChoice (#138)', () => {
  it('offers an administrator who owns a key the primary for another member on a single-key bunker', () => {
    const choice = useIdentityChoice({ members, self: me, administrator: true, identities: [primary, mine] }, ref(bob))
    expect(choice.identityItems.value.map(i => i.label)).toEqual(['Primary'])
    expect(choice.noIdentity.value).toBe(false)
  })

  it('offers them their own key only for themselves', () => {
    const choice = useIdentityChoice({ members, self: me, administrator: true, identities: [primary, mine] }, ref(me))
    expect(choice.identityItems.value.map(i => i.label)).toEqual(['Primary', 'My key'])
  })
})
