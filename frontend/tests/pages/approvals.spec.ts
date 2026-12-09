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
import type { BunkerSummary } from '#shared/types/bunkers'
import { signInAs } from '../helpers/session'
import Approvals from '~/pages/approvals/index.vue'
import { clearNuxtData, useState } from '#imports'
import { npubEncode } from 'nostr-tools/nip19'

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
  identities: [] as unknown[],
  bunkers: [] as unknown[],
  rootPending: [] as unknown[]
}))

registerEndpoint('/api/bunker/identities', () => state.identities)
registerEndpoint('/api/bunkers', () => state.bunkers)
// A second bunker (#151), reached at /api/bunkers/root/*.
registerEndpoint('/api/bunkers/root/identities', () => [])
registerEndpoint('/api/bunkers/root/approvals', () => state.rootPending)
registerEndpoint('/api/bunkers/root/approvals/p2/approve', {
  method: 'POST',
  handler: async (event) => {
    state.decisions.push({ path: 'root/approve', body: await readBody(event) })
    state.rootPending = []
    return { success: true }
  }
})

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
    // Set rather than cleared: a page still mounted reads it (#151).
    useState('bunkers').value = []
    useState('bunkers-loaded').value = false
    Object.assign(state, { pending: [], decisions: [], refuse: undefined, identities: [], bunkers: [], rootPending: [] })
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

  it('lets a member decide the requests held on their own key, and nobody else see them (#138)', async () => {
    const mine = '6'.repeat(64)
    state.identities = [
      { pubkey: 'e'.repeat(64), npub: 'npub1e', label: 'Primary', is_primary: true, available: true },
      { pubkey: mine, npub: 'npub1mine', label: 'Gary', is_primary: false, available: true, owner: me }
    ]
    state.pending = [waiting({ identity_pubkey: mine, member_pubkey: me, member_name: 'Gary' })]
    const component = await mount('signer')
    await vi.waitFor(() => expect(component.find('[data-approval="p1"] [data-testid="approval-approve"]').exists()).toBe(true))
    expect(component.find('[data-testid="approvals-explainer"]').text()).toContain('You decide the requests held on your own key')
    await component.find('[data-approval="p1"] [data-testid="approval-approve"]').trigger('click')
    await vi.waitFor(() => expect(state.decisions).toEqual([{ path: 'approve', body: { event_id: 'e'.repeat(64) } }]))
  })

  it('tells an administrator who keeps their own key that its requests are theirs alone (#138)', async () => {
    const mine = '6'.repeat(64)
    state.identities = [
      { pubkey: 'e'.repeat(64), npub: 'npub1e', label: 'Primary', is_primary: true, available: true },
      { pubkey: mine, npub: 'npub1mine', label: 'Gary', is_primary: false, available: true, owner: me }
    ]
    state.pending = [waiting({ identity_pubkey: mine, member_pubkey: me, member_name: 'Gary' })]
    const component = await mount('administrator')
    await vi.waitFor(() => expect(component.find('[data-testid="approvals-explainer"]').text()).toContain('You decide the requests held on your own key'))
    expect(component.find('[data-testid="approvals-explainer"]').text()).toContain('an administrator or a lead of its department decides the rest')
  })

  it('gives an administrator no buttons on a request held on a member\'s own key (#138)', async () => {
    // The bunker never lists one to them; were it to, the console still offers no decision.
    const theirs = '5'.repeat(64)
    state.identities = [{ pubkey: theirs, npub: 'npub1bobs', label: 'Bob\'s key', is_primary: false, available: true, owner: 'b'.repeat(64) }]
    state.pending = [waiting({ identity_pubkey: theirs })]
    const component = await mount('administrator')
    await flushPromises()
    expect(component.find('[data-approval="p1"]').exists()).toBe(true)
    expect(component.find('[data-approval="p1"] [data-testid="approval-approve"]').exists()).toBe(false)
  })

  // What the approver reads is what would be signed (#156).

  it('shows hidden and direction-changing characters as markers, with a warning, and approves the event id shown', async () => {
    state.pending = [waiting({ content: 'Pay to invoice‮fdp.exe​ now', tags: [['t', 'launch⁦']], client_name: 'Sched‮uler' })]
    const component = await mount('administrator')
    const card = component.find('[data-approval="p1"]')
    expect(card.find('[data-testid="approval-hidden-warning"]').text()).toContain('This request contains 4 hidden characters.')
    const content = card.find('[data-testid="approval-content"]')
    expect(content.text()).toBe('Pay to invoice[U+202E]fdp.exe[U+200B] now')
    expect(content.text()).not.toContain('‮')
    expect(content.findAll('[data-testid="hidden-character"]').map(marker => marker.attributes('title'))).toEqual(['right-to-left override', 'zero-width space'])
    expect(content.find('b').exists()).toBe(false)
    expect(card.find('[data-testid="approval-tags"]').text()).toContain('["t","launch[U+2066]"]')
    expect(card.text()).toContain('From Sched[U+202E]uler (unverified)')
    await card.find('[data-testid="approval-approve"]').trigger('click')
    await vi.waitFor(() => expect(state.decisions).toEqual([{ path: 'approve', body: { event_id: 'e'.repeat(64) } }]))
  })

  it('shows ordinary content, emoji included, with no warning or markers', async () => {
    state.pending = [waiting({ content: 'Launch 👨‍👩‍👧 ❤️‍🔥 today' })]
    const component = await mount('administrator')
    const card = component.find('[data-approval="p1"]')
    expect(card.find('[data-testid="approval-hidden-warning"]').exists()).toBe(false)
    expect(card.find('[data-testid="hidden-character"]').exists()).toBe(false)
    expect(card.find('[data-testid="approval-content"]').text()).toBe('Launch 👨‍👩‍👧 ❤️‍🔥 today')
  })

  it('marks an encrypt\'s text, but shows a decrypt\'s ciphertext as it is', async () => {
    state.pending = [waiting({ method: 'nip44_encrypt', ungranted: true, kind: null, content: null, tags: null, created_at: null, event_id: null, peer_pubkey: 'd'.repeat(64), payload: 'hi‮you', digest: 'f'.repeat(64) })]
    const component = await mount('administrator')
    expect(component.find('[data-testid="approval-payload"]').text()).toBe('hi[U+202E]you')
    expect(component.find('[data-testid="approval-hidden-warning"]').exists()).toBe(true)
  })

  it('shows the site, path and method a login is for', async () => {
    state.pending = [waiting({ kind: 27235, content: '', tags: [['u', 'https://exämple.com/api/login?next=/'], ['method', 'POST']] })]
    const component = await mount('administrator')
    const login = component.find('[data-testid="approval-http-auth"]')
    expect(login.text()).toContain('This is a login to a website (HTTP auth)')
    expect(login.find('[data-testid="approval-http-auth-target"]').text()).toBe('POST https://xn--exmple-cua.com/api/login?next=/')
  })

  it('says when a login doesn\'t name one site', async () => {
    state.pending = [waiting({ kind: 27235, content: '', tags: [['method', 'GET']] })]
    const component = await mount('administrator')
    expect(component.find('[data-testid="approval-http-auth"]').text()).toContain('It has no u tag')
  })

  it('shows the npub of a p tag', async () => {
    const pubkey = 'd'.repeat(64)
    state.pending = [waiting({ tags: [['p', pubkey], ['t', 'launch']] })]
    const component = await mount('administrator')
    expect(component.findAll('[data-testid="approval-tag-npub"]').map(npub => npub.text())).toEqual([npubEncode(pubkey)])
  })

  it('flags an event dated more than a day from when the bunker received it', async () => {
    const requested = new Date(Date.now() - 60_000)
    state.pending = [waiting({ requested_at: requested.toISOString(), created_at: Math.floor(requested.getTime() / 1000) - 3 * 24 * 60 * 60 })]
    let component = await mount('administrator')
    expect(component.find('[data-testid="approval-clock-skew"]').text()).toBe('3 days before it was received')
    component.unmount()
    mounted = []
    await clearNuxtData()
    state.pending = [waiting({ requested_at: requested.toISOString(), created_at: Math.floor(requested.getTime() / 1000) })]
    component = await mount('administrator')
    expect(component.find('[data-testid="approval-clock-skew"]').exists()).toBe(false)
  })

  it('cuts long content until asked, and counts a hidden character beyond the cut', async () => {
    state.pending = [waiting({ content: `${'a'.repeat(4999)}‮` })]
    const component = await mount('administrator')
    const card = component.find('[data-approval="p1"]')
    expect(card.find('[data-testid="approval-content"]').text()).toHaveLength(2000)
    expect(card.find('[data-testid="approval-cut"]').text()).toContain('3000 more characters not shown.')
    expect(card.find('[data-testid="approval-hidden-warning"]').text()).toContain('1 hidden character.')
    await card.find('[data-testid="approval-show-all"]').trigger('click')
    expect(card.find('[data-testid="approval-content"]').text()).toBe(`${'a'.repeat(4999)}[U+202E]`)
    expect(card.find('[data-testid="approval-cut"]').exists()).toBe(false)
  })

  // Several bunkers (#151).

  const bunker = (id: string, over: Partial<BunkerSummary> = {}): BunkerSummary => ({
    id, label: id === 'main' ? 'Main' : 'Root', default: id === 'main', status: 'healthy', pubkey: null, identities: [], role: 'administrator', signedIn: true, ...over
  })

  it('lists every bunker\'s held requests, names the bunker, and decides each on its own', async () => {
    state.bunkers = [bunker('main'), bunker('root')]
    state.pending = [waiting()]
    state.rootPending = [waiting({ id: 'p2', client_name: 'Rooted' })]
    const component = await mount('administrator')
    await vi.waitFor(() => expect(component.find('[data-approval="p2"]').exists()).toBe(true))
    expect(component.find('[data-approval="p1"] [data-testid="approval-bunker"]').text()).toBe('as its primary identity on Main')
    expect(component.find('[data-approval="p2"] [data-testid="approval-bunker"]').text()).toBe('as its primary identity on Root')
    await component.find('[data-approval="p2"] [data-testid="approval-approve"]').trigger('click')
    await vi.waitFor(() => expect(state.decisions).toHaveLength(1))
    expect(state.decisions[0]).toEqual({ path: 'root/approve', body: { event_id: 'e'.repeat(64) } })
  })

  it('offers no decision on a bunker the member only signs on', async () => {
    state.bunkers = [bunker('main', { role: 'signer' }), bunker('root')]
    state.pending = [waiting()]
    state.rootPending = [waiting({ id: 'p2' })]
    const component = await mount('signer')
    await vi.waitFor(() => expect(component.find('[data-approval="p2"]').exists()).toBe(true))
    expect(component.find('[data-approval="p1"] [data-testid="approval-approve"]').exists()).toBe(false)
    expect(component.find('[data-approval="p2"] [data-testid="approval-approve"]').exists()).toBe(true)
  })

  it('names no bunker when the member is on one', async () => {
    state.bunkers = [bunker('main'), bunker('root', { role: null })]
    state.pending = [waiting()]
    const component = await mount('administrator')
    expect(component.find('[data-approval="p1"]').exists()).toBe(true)
    expect(component.find('[data-testid="approval-bunker"]').exists()).toBe(false)
  })
})
