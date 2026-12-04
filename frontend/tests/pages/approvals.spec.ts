// The approval queue (#102): what an administrator sees of a request waiting (the event as plain
// text, never fetched or rendered as HTML), approving with the event id and a note, rejecting, the
// bunker's refusals, and a signer's read-only view.
import { describe, it, expect, beforeEach, afterEach, vi } from 'vitest'
import { mountSuspended, registerEndpoint } from '@nuxt/test-utils/runtime'
import { flushPromises } from '@vue/test-utils'
import { defineComponent, h } from 'vue'
import { createError, readBody } from 'h3'
import { UApp } from '#components'
import type { PendingApproval, Role } from '#shared/types/bunker'
import { signInAs } from '../helpers/session'
import Approvals from '~/pages/approvals/index.vue'
import { clearNuxtData } from '#imports'

const me = 'a'.repeat(64)

const waiting = (over: Partial<PendingApproval> = {}): PendingApproval => ({
  id: 'p1', member_pubkey: 'b'.repeat(64), member_name: 'Bob', connection_id: 'c1', client_pubkey: 'c'.repeat(64),
  client_name: 'Scheduler', kind: 1, content: 'Launch <b>today</b> https://img.example/x.png', tags: [['t', 'launch']],
  created_at: 1_790_000_000, event_id: 'e'.repeat(64), requested_at: new Date(Date.now() - 60_000).toISOString(),
  expires_at: new Date(Date.now() + 29 * 60_000).toISOString(), ...over
})

const state = vi.hoisted(() => ({
  pending: [] as unknown[],
  decisions: [] as { path: string, body: unknown }[],
  refuse: undefined as string | undefined,
  identities: [] as unknown[]
}))

registerEndpoint('/api/bunker/identities', () => state.identities)

registerEndpoint('/api/bunker/status', () => ({ status: 'healthy', pubkey: 'npub1test', version: '0.1.0', checks: [] }))
registerEndpoint('/api/bunker/approvals', () => state.pending)
for (const decision of ['approve', 'reject']) {
  registerEndpoint(`/api/bunker/approvals/p1/${decision}`, {
    method: 'POST',
    handler: async (event) => {
      // As the proxy rethrows the bunker's refusal: an H3 error, with the bunker's { error, message }
      // under its data.
      if (state.refuse) {
        const statusCode = state.refuse === 'not_found' ? 404 : 409
        throw createError({ statusCode, statusMessage: statusCode === 404 ? 'Not Found' : 'Conflict', data: { error: state.refuse, message: 'no' } })
      }
      state.decisions.push({ path: decision, body: await readBody(event) })
      state.pending = []
      return { success: true }
    }
  })
}

const InApp = defineComponent({ render: () => h(UApp, () => h(Approvals)) })
let mounted: { unmount: () => void }[] = []

async function mount(role: Role) {
  signInAs(role)
  const component = await mountSuspended(InApp, { attachTo: document.body })
  mounted.push(component)
  await flushPromises()
  return component
}

describe('Approvals page', () => {
  afterEach(() => {
    for (const component of mounted) component.unmount()
    mounted = []
  })

  beforeEach(async () => {
    document.body.innerHTML = ''
    await clearNuxtData()
    Object.assign(state, { pending: [], decisions: [], refuse: undefined, identities: [] })
  })

  it('says when nothing is waiting', async () => {
    const component = await mount('administrator')
    expect(component.find('[data-testid="approvals-empty"]').text()).toBe('Nothing is waiting for approval.')
  })

  it('shows the event as plain text, with who asked and which app', async () => {
    state.pending = [waiting()]
    const component = await mount('administrator')
    const card = component.find('[data-approval="p1"]')
    expect(card.text()).toContain('Sign 1 Note')
    expect(card.text()).toContain('From Scheduler (unverified), connected for Bob')
    const content = card.find('[data-testid="approval-content"]')
    expect(content.text()).toBe('Launch <b>today</b> https://img.example/x.png')
    expect(content.find('b').exists()).toBe(false)
    expect(card.find('img').exists()).toBe(false)
    expect(card.find('a').exists()).toBe(false)
    expect(card.find('[data-testid="approval-tags"]').text()).toContain('["t","launch"]')
    expect(card.find('[data-testid="approval-event-id"]').text()).toBe('e'.repeat(64))
  })

  it('approves with the event id shown and the note', async () => {
    state.pending = [waiting()]
    const component = await mount('administrator')
    await component.find('input[maxlength="280"]').setValue('Ship it')
    await component.find('[data-testid="approval-approve"]').trigger('click')
    await vi.waitFor(() => expect(state.decisions).toHaveLength(1))
    expect(state.decisions[0]).toEqual({ path: 'approve', body: { event_id: 'e'.repeat(64), note: 'Ship it' } })
    await vi.waitFor(() => expect(component.find('[data-testid="approval-decided"]').text()).toContain('Approved'))
  })

  it('rejects, with no note when none was given', async () => {
    state.pending = [waiting()]
    const component = await mount('administrator')
    await component.find('[data-testid="approval-reject"]').trigger('click')
    await vi.waitFor(() => expect(state.decisions).toHaveLength(1))
    expect(state.decisions[0]).toEqual({ path: 'reject', body: {} })
  })

  it('explains why the bunker refused a decision', async () => {
    state.pending = [waiting()]
    state.refuse = 'connection_ended'
    const component = await mount('administrator')
    await component.find('[data-testid="approval-approve"]').trigger('click')
    await vi.waitFor(() => expect(component.find('[data-testid="approval-error"]').text()).toBe('The app\'s connection has ended, or may no longer ask for this, so nothing was done.'))
  })

  // Requests the app isn't granted (#163).

  it('marks a request the app isn\'t granted, and approves it once with the event id', async () => {
    state.pending = [waiting({ kind: 0, ungranted: true, can_approve_always: true, method: 'sign_event' })]
    const component = await mount('administrator')
    const card = component.find('[data-approval="p1"]')
    expect(card.find('[data-testid="approval-ungranted"]').text()).toBe('Not granted')
    expect(card.find('[data-testid="approval-ungranted-note"]').text()).toContain('isn\'t allowed to sign 0 Profile')
    expect(card.find('[data-testid="approval-approve"]').text()).toBe('Approve once')
    await card.find('[data-testid="approval-approve"]').trigger('click')
    await vi.waitFor(() => expect(state.decisions).toHaveLength(1))
    expect(state.decisions[0]).toEqual({ path: 'approve', body: { event_id: 'e'.repeat(64) } })
    await vi.waitFor(() => expect(component.find('[data-testid="approval-decided"]').text()).toContain('Approved once'))
  })

  it('approves always with the scope, and says the app may now do it without asking', async () => {
    state.pending = [waiting({ kind: 0, ungranted: true, can_approve_always: true, method: 'sign_event' })]
    const component = await mount('administrator')
    await component.find('[data-testid="approval-approve-always"]').trigger('click')
    await vi.waitFor(() => expect(state.decisions).toHaveLength(1))
    expect(state.decisions[0]).toEqual({ path: 'approve', body: { event_id: 'e'.repeat(64), scope: 'always' } })
    await vi.waitFor(() => expect(component.find('[data-testid="approval-decided"]').text()).toContain('The app may now do this without asking'))
  })

  it('never offers approve always for a login, or for a request held for an approval kind', async () => {
    state.pending = [waiting({ kind: 27235, ungranted: true, can_approve_always: false, method: 'sign_event' })]
    let component = await mount('administrator')
    expect(component.find('[data-testid="approval-approve-always"]').exists()).toBe(false)
    expect(component.find('[data-testid="approval-approve"]').text()).toBe('Approve once')
    component.unmount()
    mounted = []
    await clearNuxtData()
    state.pending = [waiting()]
    component = await mount('administrator')
    expect(component.find('[data-testid="approval-approve-always"]').exists()).toBe(false)
    expect(component.find('[data-testid="approval-ungranted"]').exists()).toBe(false)
    expect(component.find('[data-testid="approval-approve"]').text()).toBe('Approve and sign')
  })

  it('shows an encryption call\'s method, other party and text, warns about decrypting always, and approves with its digest', async () => {
    const peer = '1'.repeat(64)
    state.pending = [waiting({
      method: 'nip44_decrypt', ungranted: true, can_approve_always: true, kind: null, content: null, tags: null, created_at: null, event_id: null,
      peer_pubkey: peer, payload: 'AgCipher<b>text</b>', digest: 'd'.repeat(64)
    })]
    const component = await mount('administrator')
    const card = component.find('[data-approval="p1"]')
    expect(card.text()).toContain('Read encrypted messages (NIP-44)')
    expect(card.find('[data-testid="approval-peer"]').text()).toMatch(/^With npub1/)
    const payload = card.find('[data-testid="approval-payload"]')
    expect(payload.text()).toBe('AgCipher<b>text</b>')
    expect(payload.find('b').exists()).toBe(false)
    expect(card.text()).toContain('You won\'t see what it decrypts to')
    expect(card.find('[data-testid="approval-event-id"]').exists()).toBe(false)
    expect(card.find('[data-testid="approval-decrypt-warning"]').text()).toContain('decrypt anything sent to this identity')
    await card.find('[data-testid="approval-approve"]').trigger('click')
    await vi.waitFor(() => expect(state.decisions).toHaveLength(1))
    expect(state.decisions[0]).toEqual({ path: 'approve', body: { digest: 'd'.repeat(64) } })
  })

  it('does not warn about decrypting when the call encrypts', async () => {
    state.pending = [waiting({
      method: 'nip44_encrypt', ungranted: true, can_approve_always: true, kind: null, content: null, tags: null, created_at: null, event_id: null,
      peer_pubkey: '1'.repeat(64), payload: 'hello', digest: 'd'.repeat(64)
    })]
    const component = await mount('administrator')
    expect(component.find('[data-testid="approval-decrypt-warning"]').exists()).toBe(false)
    expect(component.text()).toContain('The text to encrypt.')
  })

  it('shows a signer their own requests waiting, without the buttons', async () => {
    state.pending = [waiting({ member_pubkey: me, member_name: 'Gary' })]
    const component = await mount('signer')
    const card = component.find('[data-approval="p1"]')
    expect(card.text()).toContain('connected for you')
    expect(component.find('[data-testid="approval-approve"]').exists()).toBe(false)
    expect(component.find('[data-testid="approval-reject"]').exists()).toBe(false)
    expect(component.find('[data-testid="approvals-explainer"]').text()).toContain('An administrator must approve these')
  })

  it('lets a department lead decide their department\'s requests, and only see another\'s own (#147)', async () => {
    const sales = '7'.repeat(64)
    const support = '6'.repeat(64)
    state.identities = [
      { pubkey: sales, npub: 'npub1sales', label: 'Sales', is_primary: false, available: true, members: [me], leads: [me], my_role: 'lead' },
      { pubkey: support, npub: 'npub1support', label: 'Support', is_primary: false, available: true, my_role: 'member' }
    ]
    state.pending = [waiting({ identity_pubkey: sales }), waiting({ id: 'p2', identity_pubkey: support, member_pubkey: me, member_name: 'Gary' })]
    const component = await mount('signer')
    await vi.waitFor(() => expect(component.find('[data-approval="p1"] [data-testid="approval-approve"]').exists()).toBe(true))
    expect(component.find('[data-approval="p2"] [data-testid="approval-approve"]').exists()).toBe(false)
    expect(component.find('[data-testid="approvals-explainer"]').text()).toContain('an administrator or a lead of its department')
    await component.find('[data-approval="p1"] [data-testid="approval-approve"]').trigger('click')
    await vi.waitFor(() => expect(state.decisions).toEqual([{ path: 'approve', body: { event_id: 'e'.repeat(64) } }]))
  })
})
