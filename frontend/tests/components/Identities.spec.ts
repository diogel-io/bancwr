// Identities in the console (#103): the Config section that lists, renames, creates and retires
// them (#146), the team page's departments for a member (#147), the add-member form's choice, and
// the log's "Signed as" column, each shown only once the bunker holds more than one identity.
import { describe, it, expect, beforeEach, afterEach, vi } from 'vitest'
import { mountSuspended, registerEndpoint } from '@nuxt/test-utils/runtime'
import { flushPromises } from '@vue/test-utils'
import { defineComponent, h } from 'vue'
import { createError, getQuery, readBody } from 'h3'
import { UApp } from '#components'
import type { BunkerIdentity, LogEntry } from '#shared/types/bunker'
import type { BunkerSummary } from '#shared/types/bunkers'
import IdentitiesSection from '~/components/identities/IdentitiesSection.vue'
import IdentityAccess from '~/components/identities/IdentityAccess.vue'
import ActivityLog from '~/components/ActivityLog.vue'
import Team from '~/pages/team/index.vue'
import { signInAs } from '../helpers/session'
import { clearNuxtData, useState } from '#imports'

const PRIMARY = 'e'.repeat(64)
const BRAND = '9'.repeat(64)
const SAM = '5'.repeat(64)
const VAULT = '4'.repeat(64)

const state = vi.hoisted(() => ({
  identities: [] as unknown[],
  bunkers: [] as unknown[],
  rootIdentities: [] as unknown[],
  calls: [] as { method: string, path: string, body?: unknown }[],
  createRefusal: undefined as string | undefined
}))

const two = (): BunkerIdentity[] => [
  { pubkey: PRIMARY, npub: 'npub1primary', label: 'Primary', is_primary: true, available: true, members: [SAM] },
  { pubkey: BRAND, npub: 'npub1brand', label: 'Brand B', is_primary: false, available: false, members: [] }
]

// As the bunker lists them: a retired identity only with `?retired=true` (#146).
// One bunker (#151) unless a test lists several: GET /api/bunkers answers at once.
registerEndpoint('/api/bunkers', () => state.bunkers)
registerEndpoint('/api/bunker/identities', {
  method: 'GET',
  handler: event => getQuery(event).retired === 'true'
    ? state.identities
    : (state.identities as BunkerIdentity[]).filter(i => !i.retired_at)
})
registerEndpoint('/api/bunker/identities', {
  method: 'POST',
  handler: async (event) => {
    const body = await readBody(event)
    state.calls.push({ method: 'POST', path: 'identities', body })
    if (state.createRefusal) {
      throw createError({ statusCode: 503, data: { error: state.createRefusal } })
    }
    return { pubkey: 'c'.repeat(64), npub: 'npub1sales', label: body.label, is_primary: false, available: true, members: [], usage: { connections: 0, tokens: 0 } }
  }
})
registerEndpoint(`/api/bunker/identities/${BRAND}`, {
  method: 'PATCH',
  handler: async (event) => {
    state.calls.push({ method: 'PATCH', path: BRAND, body: await readBody(event) })
    return { success: true }
  }
})
registerEndpoint(`/api/bunker/identities/${BRAND}`, {
  method: 'DELETE',
  handler: () => {
    state.calls.push({ method: 'DELETE', path: BRAND })
    return { success: true, connections_revoked: 2, tokens_revoked: 1 }
  }
})
for (const method of ['PUT', 'DELETE'] as const) {
  registerEndpoint(`/api/bunker/identities/${BRAND}/members/${SAM}`, {
    method,
    handler: async (event) => {
      const body = method === 'PUT' ? await readBody(event) : undefined
      state.calls.push({ method, path: `${BRAND}/${SAM}`, ...(body ? { body } : {}) })
      return { success: true }
    }
  })
}
registerEndpoint('/api/bunker/team', {
  method: 'GET',
  handler: () => [{ id: '5', name: 'Sam', pubkey: SAM, npub: 'npub1sam', role: 'signer' }]
})
registerEndpoint('/api/bunker/team', {
  method: 'POST',
  handler: async (event) => {
    state.calls.push({ method: 'POST', path: 'team', body: await readBody(event) })
    return { success: true, message: 'ok' }
  }
})

const inApp = (component: unknown, props: Record<string, unknown> = {}) =>
  defineComponent({ render: () => h(UApp, () => h(component as never, props)) })

// Unmounted after each test: they share the identities' useFetch key.
let mounted: { unmount: () => void }[] = []
async function mount(component: ReturnType<typeof defineComponent> | typeof ActivityLog, options: Record<string, unknown> = {}) {
  const wrapper = await mountSuspended(component as never, options)
  mounted.push(wrapper)
  await flushPromises()
  return wrapper
}

describe('Identities', () => {
  afterEach(() => {
    for (const wrapper of mounted) wrapper.unmount()
    mounted = []
  })

  beforeEach(async () => {
    document.body.innerHTML = ''
    await clearNuxtData()
    signInAs('administrator')
    // The bunker list is shared state: back to unread, as on a fresh page load.
    useState('bunkers').value = []
    useState('bunkers-loaded').value = false
    Object.assign(state, { identities: [], bunkers: [], rootIdentities: [], calls: [], createRefusal: undefined })
  })

  it('lists each identity on the Config page, marks the primary and one not loaded yet, and renames', async () => {
    state.identities = two()
    const component = await mount(inApp(IdentitiesSection), { attachTo: document.body })
    const rows = component.findAll('[data-identity]')
    expect(rows.map(r => r.attributes('data-identity'))).toEqual([PRIMARY, BRAND])
    expect(rows[0]!.text()).toContain('Primary')
    expect(rows[1]!.find('[data-testid="identity-not-loaded"]').text()).toBe('Loads when the bunker restarts')
    expect(component.text()).toContain('bunker import-key --add')

    await rows[1]!.find('button').trigger('click')
    await component.find(`[data-identity="${BRAND}"] input`).setValue('Brand Bee')
    await component.findAll(`[data-identity="${BRAND}"] button`).find(b => b.text() === 'Save')!.trigger('click')
    await vi.waitFor(() => expect(state.calls).toEqual([{ method: 'PATCH', path: BRAND, body: { label: 'Brand Bee' } }]))
  })

  it('lists a member\'s own key with its owner, and offers nothing to do with it (#138)', async () => {
    const owned = '3'.repeat(64)
    state.identities = [...two(), { pubkey: owned, npub: 'npub1owned', label: 'Sam', is_primary: false, available: true, owner: SAM }]
    const component = await mount(inApp(IdentitiesSection), { attachTo: document.body })
    const row = component.find(`[data-identity="${owned}"]`)
    expect(row.find('[data-testid="identity-owned"]').text()).toBe('A member\'s own key')
    await vi.waitFor(() => expect(row.find('[data-testid="identity-owner"]').text()).toContain('Only its owner, Sam (npub1'))
    expect(row.find('[data-testid="identity-owner"]').text()).toContain('bunker remove-key --identity')
    expect(row.find('[data-testid="identity-edit-links"]').exists()).toBe(false)
    expect(row.findAll('button')).toHaveLength(0)
  })

  it('links each loaded identity to its profile, follows and relays (#150)', async () => {
    state.identities = two()
    const component = await mount(inApp(IdentitiesSection), { attachTo: document.body })
    const links = component.find(`[data-identity="${PRIMARY}"] [data-testid="identity-edit-links"]`).findAll('a')
    expect(links.map(a => a.attributes('href'))).toEqual(['profile', 'follows', 'relays'].map(page => `/identities/${PRIMARY}/${page}`))
    // One the running bunker has not loaded can't sign, so has nothing to edit yet.
    expect(component.find(`[data-identity="${BRAND}"] [data-testid="identity-edit-links"]`).exists()).toBe(false)
  })

  it('creates an identity from a label alone, and says to take a backup', async () => {
    state.identities = two()
    const component = await mount(inApp(IdentitiesSection), { attachTo: document.body })
    const form = component.find('[data-testid="identity-create"]')
    expect(form.text()).toContain('never shown')
    await form.find('#identity-create-label').setValue('  Sales ')
    await form.trigger('submit')
    await vi.waitFor(() => expect(state.calls).toEqual([{ method: 'POST', path: 'identities', body: { label: 'Sales' } }]))
    await vi.waitFor(() => expect(component.find('[data-testid="identity-created"]').text()).toContain('take a backup now'))
  })

  it('says when the root credential could not be read, and that nothing changed', async () => {
    state.identities = two()
    state.createRefusal = 'root_key_unavailable'
    const component = await mount(inApp(IdentitiesSection), { attachTo: document.body })
    await component.find('#identity-create-label').setValue('Sales')
    await component.find('[data-testid="identity-create"]').trigger('submit')
    await vi.waitFor(() => expect(component.find('[data-testid="identities-error"]').text()).toContain('BANCWR_ROOT_KEY_FILE'))
    expect(component.find('[data-testid="identity-created"]').exists()).toBe(false)
  })

  it('retires an identity only after a confirmation that names it and what it revokes, never the primary', async () => {
    state.identities = two().map(i => i.is_primary ? i : { ...i, usage: { connections: 2, tokens: 1 } })
    const component = await mount(inApp(IdentitiesSection), { attachTo: document.body })
    expect(component.find(`[data-identity="${PRIMARY}"] [data-testid="identity-retire"]`).exists()).toBe(false)

    await component.find(`[data-identity="${BRAND}"] [data-testid="identity-retire"]`).trigger('click')
    const confirm = component.find('[data-testid="identity-retire-confirm"]')
    expect(confirm.text()).toContain('Retire Brand B?')
    expect(confirm.text()).toContain('2 connected apps and 1 unused connection token')
    expect(confirm.text()).toContain('destroys its key')
    expect(state.calls).toEqual([])

    await confirm.findAll('button').find(b => b.text() === 'Retire Brand B')!.trigger('click')
    await vi.waitFor(() => expect(state.calls).toEqual([{ method: 'DELETE', path: BRAND }]))
    await vi.waitFor(() => expect(component.find('[data-testid="identity-retired"]').text()).toContain('Retired Brand B'))
  })

  it('puts a member in and out of departments on their team page, only with several (#147)', async () => {
    state.identities = two()
    const component = await mount(inApp(IdentityAccess, { member: SAM, administrator: false }), { attachTo: document.body })
    expect(component.find('h2').text()).toBe('Departments')
    // Sam holds the primary as a member, and not Brand B.
    expect(component.get(`button[aria-label="Role in Primary"]`).text()).toContain('Member')
    expect(component.get(`button[aria-label="Role in Brand B"]`).text()).toContain('Not in it')
    await component.get(`button[aria-label="Role in Brand B"]`).trigger('click')
    await flushPromises()
    const option = await vi.waitFor(() => {
      const list = [...document.body.querySelectorAll('[role="listbox"]')].pop()
      const found = [...(list?.querySelectorAll('[role="option"]') ?? [])].find(o => o.textContent?.trim() === 'Lead')
      expect(found).toBeDefined()
      return found as HTMLElement
    })
    option.dispatchEvent(new Event('pointerup', { bubbles: true }))
    await vi.waitFor(() => expect(state.calls).toEqual([{ method: 'PUT', path: `${BRAND}/${SAM}`, body: { role: 'lead' } }]))

    // With one identity, nothing is shown.
    component.unmount()
    mounted = []
    state.identities = two().slice(0, 1)
    await clearNuxtData()
    const single = await mount(inApp(IdentityAccess, { member: SAM, administrator: false }))
    expect(single.find('[data-testid="identity-access"]').exists()).toBe(false)
  })

  it('lists administrator only identities apart, with no role to choose (#147)', async () => {
    state.identities = [...two(), { pubkey: 'f'.repeat(64), npub: 'npub1root', label: 'Company root', is_primary: false, available: true, members: [], admin_only: true }]
    const component = await mount(inApp(IdentityAccess, { member: SAM, administrator: false }), { attachTo: document.body })
    expect(component.find('button[aria-label="Role in Company root"]').exists()).toBe(false)
    expect(component.get('[data-testid="identity-access-admin-only"]').text()).toContain('Company root')
  })

  it('offers the identities when adding a member, the primary preselected, and sends them', async () => {
    state.identities = two()
    const component = await mount(inApp(Team), { attachTo: document.body })
    await vi.waitFor(() => expect(component.find('[data-testid="team-member-identities"]').exists()).toBe(true))
    await component.find('#team-member-name').setValue('Pat')
    await component.find('#team-member-pubkey').setValue('npub1pat')
    await component.findAll('button').find(b => b.text().includes('Add Member') || b.text() === 'Add')!.trigger('click')
    await vi.waitFor(() => expect(state.calls.find(c => c.path === 'team')).toBeTruthy())
    expect(state.calls.find(c => c.path === 'team')!.body).toMatchObject({ name: 'Pat', identities: [PRIMARY] })
  })

  it('still names a retired identity in the log, though Config no longer lists it', async () => {
    const rows: LogEntry[] = [{ id: '1', event_id: 'e1', pubkey: 'a'.repeat(64), event_kind: 1, timestamp: '2025-01-01T10:00:00Z', member_pubkey: SAM, member_name: 'Sam', connection_id: 'c1', identity_pubkey: BRAND }]
    state.identities = two().map(i => i.is_primary ? i : { ...i, retired_at: '2026-11-26T10:00:00Z', available: false })
    const log = await mount(ActivityLog, { props: { rows } })
    await vi.waitFor(() => expect(log.find('[data-testid="log-identity"]').text()).toBe('Brand B'))
    const section = await mount(inApp(IdentitiesSection), { attachTo: document.body })
    expect(section.findAll('[data-identity]').map(r => r.attributes('data-identity'))).toEqual([PRIMARY])
  })

  it('names the identity in the log only once there are several', async () => {
    const rows: LogEntry[] = [{ id: '1', event_id: 'e1', pubkey: 'a'.repeat(64), event_kind: 1, timestamp: '2025-01-01T10:00:00Z', member_pubkey: SAM, member_name: 'Sam', connection_id: 'c1', identity_pubkey: BRAND }]
    state.identities = two()
    const several = await mount(ActivityLog, { props: { rows } })
    await vi.waitFor(() => expect(several.find('[data-testid="log-identity"]').text()).toBe('Brand B'))

    several.unmount()
    mounted = []
    state.identities = two().slice(0, 1)
    await clearNuxtData()
    const one = await mount(ActivityLog, { props: { rows } })
    expect(one.find('[data-testid="log-identity"]').exists()).toBe(false)
  })
})

// Several bunkers (#151): the default, Main office, and Root vault, which the member administers,
// and Archive, where they only sign.
const summary = (id: string, label: string, role: string, isDefault = false): BunkerSummary =>
  ({ id, label, default: isDefault, status: 'healthy', pubkey: `npub1${id}`, identities: [], role, signedIn: true })
const several = (): BunkerSummary[] => [
  summary('main', 'Main office', 'administrator', true),
  summary('root', 'Root vault', 'administrator'),
  summary('archive', 'Archive', 'signer')
]
const onRoot = (): BunkerIdentity[] => [
  { pubkey: VAULT, npub: 'npub1vault', label: 'Vault', is_primary: true, available: true, members: [SAM] }
]

registerEndpoint('/api/bunkers/root/identities', { method: 'GET', handler: () => state.rootIdentities })
registerEndpoint('/api/bunkers/archive/identities', { method: 'GET', handler: () => [] })
registerEndpoint('/api/bunkers/root/identities', {
  method: 'POST',
  handler: async (event) => {
    const body = await readBody(event)
    state.calls.push({ method: 'POST', path: 'root/identities', body })
    return { pubkey: 'd'.repeat(64), npub: 'npub1ops', label: body.label, is_primary: false, available: true, members: [] }
  }
})
registerEndpoint(`/api/bunkers/root/identities/${VAULT}`, {
  method: 'PATCH',
  handler: async (event) => {
    state.calls.push({ method: 'PATCH', path: `root/${VAULT}`, body: await readBody(event) })
    return { success: true }
  }
})

describe('Identities on several bunkers (#151)', () => {
  afterEach(() => {
    for (const wrapper of mounted) wrapper.unmount()
    mounted = []
  })

  beforeEach(async () => {
    document.body.innerHTML = ''
    await clearNuxtData()
    // The bunker list is shared state: back to unread, as on a fresh page load.
    useState('bunkers').value = []
    useState('bunkers-loaded').value = false
    signInAs('administrator')
    Object.assign(state, { identities: two(), bunkers: several(), rootIdentities: onRoot(), calls: [], createRefusal: undefined })
  })

  it('names each identity\'s bunker, and renames one on the bunker that holds it', async () => {
    const component = await mount(inApp(IdentitiesSection), { attachTo: document.body })
    await vi.waitFor(() => expect(component.findAll('[data-identity]').length).toBe(3))
    expect(component.get(`[data-identity="${PRIMARY}"] [data-testid="identity-bunker"]`).text()).toBe('Main office')
    expect(component.get(`[data-identity="${VAULT}"] [data-testid="identity-bunker"]`).text()).toBe('Root vault')

    await component.findAll(`[data-identity="${VAULT}"] button`).find(b => b.text() === 'Rename')!.trigger('click')
    await component.find(`[data-identity="${VAULT}"] input`).setValue('Company vault')
    await component.findAll(`[data-identity="${VAULT}"] button`).find(b => b.text() === 'Save')!.trigger('click')
    await vi.waitFor(() => expect(state.calls).toEqual([{ method: 'PATCH', path: `root/${VAULT}`, body: { label: 'Company vault' } }]))
  })

  it('creates an identity on the bunker picked, from those the member administers, the default first', async () => {
    const component = await mount(inApp(IdentitiesSection), { attachTo: document.body })
    const choice = await vi.waitFor(() => component.get('button[aria-label="Bunker to create it on"]'))
    expect(choice.text()).toContain('Main office')
    await choice.trigger('click')
    await flushPromises()
    const options = await vi.waitFor(() => {
      const list = [...document.body.querySelectorAll('[role="listbox"]')].pop()
      const found = [...(list?.querySelectorAll('[role="option"]') ?? [])] as HTMLElement[]
      expect(found.length).toBeGreaterThan(0)
      return found
    })
    // Archive is left out: the member only signs there.
    expect(options.map(o => o.textContent?.trim())).toEqual(['Main office', 'Root vault'])
    options[1]!.dispatchEvent(new Event('pointerup', { bubbles: true }))
    await flushPromises()

    await component.find('#identity-create-label').setValue('Operations')
    await component.find('[data-testid="identity-create"]').trigger('submit')
    await vi.waitFor(() => expect(state.calls).toEqual([{ method: 'POST', path: 'root/identities', body: { label: 'Operations' } }]))
  })

  it('shows no bunker and offers no choice with one bunker', async () => {
    state.bunkers = []
    const component = await mount(inApp(IdentitiesSection), { attachTo: document.body })
    await vi.waitFor(() => expect(component.findAll('[data-identity]').length).toBe(2))
    expect(component.find('[data-testid="identity-bunker"]').exists()).toBe(false)
    expect(component.find('[data-testid="identity-create-bunker"]').exists()).toBe(false)
  })

  it('offers only the default bunker\'s identities on its team pages', async () => {
    const access = await mount(inApp(IdentityAccess, { member: SAM, administrator: false }), { attachTo: document.body })
    await vi.waitFor(() => expect(access.find('button[aria-label="Role in Brand B"]').exists()).toBe(true))
    expect(access.find('button[aria-label="Role in Vault"]').exists()).toBe(false)

    const team = await mount(inApp(Team), { attachTo: document.body })
    await vi.waitFor(() => expect(team.find('[data-testid="team-member-identities"]').exists()).toBe(true))
    expect(team.get('[data-testid="team-member-identities"]').text()).toContain('Brand B')
    expect(team.get('[data-testid="team-member-identities"]').text()).not.toContain('Vault')
  })
})
