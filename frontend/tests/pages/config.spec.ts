import { describe, it, expect, beforeEach } from 'vitest'
import { createError } from 'h3'
import { mountSuspended, registerEndpoint } from '@nuxt/test-utils/runtime'
import { flushPromises } from '@vue/test-utils'
import Config from '../../app/pages/config.vue'
import type { ConfigResponse } from '#shared/types/bunker'
import type { BunkerSummary } from '#shared/types/bunkers'
import { clearNuxtData, useState } from '#imports'

// One bunker (#151) unless a test lists several: GET /api/bunkers answers at once.
let bunkers: BunkerSummary[] = []
registerEndpoint('/api/bunkers', () => bunkers)
const summary = (id: string, label: string, role: string | null, isDefault = false): BunkerSummary =>
  ({ id, label, default: isDefault, status: 'healthy', pubkey: `npub1${id}`, identities: [], role, signedIn: true })

// The real ConfigResponse: the backend never returns the key, or where it is stored (#94).
const fromEnv: ConfigResponse = { pubkey: 'npub1test', key_storage: 'encrypted' }

describe('Config page', () => {
  // useFetch caches by key across mounts; each test must fetch its own response.
  beforeEach(async () => {
    await clearNuxtData()
    // The bunker list is shared state: back to unread, as on a fresh page load.
    useState('bunkers').value = []
    useState('bunkers-loaded').value = false
    bunkers = []
  })

  it('lists the bunker\'s identities (#103)', async () => {
    registerEndpoint('/api/bunker/config', () => fromEnv)
    registerEndpoint('/api/bunker/identities', () => [
      { pubkey: 'e'.repeat(64), npub: 'npub1primary', label: 'Primary', is_primary: true, available: true, members: [] },
      { pubkey: '9'.repeat(64), npub: 'npub1brand', label: 'Brand B', is_primary: false, available: true, members: [] }
    ])

    const component = await mountSuspended(Config)
    await flushPromises()

    const section = component.find('[data-testid="identities-section"]')
    expect(section.exists()).toBe(true)
    expect(section.findAll('[data-identity]')).toHaveLength(2)
    expect(section.text()).toContain('Brand B')
  })

  it('shows the bunker public key', async () => {
    registerEndpoint('/api/bunker/config', () => fromEnv)

    const component = await mountSuspended(Config)

    expect(component.text()).toContain('Bunker Configuration')
    expect(component.text()).toContain('Current Pubkey')
    expect(component.text()).toContain('npub1test')
  })

  it('says the key is encrypted at rest, and names no plain key or path (#94)', async () => {
    registerEndpoint('/api/bunker/config', () => fromEnv)

    const component = await mountSuspended(Config)

    expect(component.find('[data-testid="key-storage"]').text()).toBe('Encrypted at rest')
    expect(component.text()).not.toContain('BUNKER_NSEC')
    expect(component.text()).not.toContain('/run/secrets')
  })

  it('is read-only: no inputs, no save button, and it explains how to change the key', async () => {
    registerEndpoint('/api/bunker/config', () => fromEnv)

    const component = await mountSuspended(Config)

    // The one input is a new identity's label (#146): the bunker generates its key, so no key is
    // ever typed here.
    expect(component.findAll('input').map(i => i.attributes('id'))).toEqual(['identity-create-label'])
    expect(component.findAll('button').filter(b => /save/i.test(b.text()))).toHaveLength(0)
    expect(component.text()).toContain('It is imported once with bunker import-key')
  })

  it('never sends anything to the config endpoint', async () => {
    const methods: string[] = []
    registerEndpoint('/api/bunker/config', (event) => {
      methods.push(event.method)
      return fromEnv
    })

    await mountSuspended(Config)

    expect(methods.length).toBeGreaterThan(0)
    expect(methods.every(m => m === 'GET')).toBe(true)
  })

  it('explains a bunker 403 rather than breaking (#26)', async () => {
    registerEndpoint('/api/bunker/config', () => {
      throw createError({ status: 403, data: { error: 'forbidden' } })
    })

    const component = await mountSuspended(Config)

    expect(component.find('[data-testid="forbidden-notice"]').text()).toContain('Your role no longer allows this page')
  })

  it('shows the bunker\'s own relays below the key (#78), read-only when NIP46_RELAYS sets them', async () => {
    registerEndpoint('/api/bunker/config', () => fromEnv)
    registerEndpoint('/api/bunker/relays', () => ({ source: 'environment', nip46_enabled: true, relays: [{ url: 'wss://env.example', connected: true }] }))

    const component = await mountSuspended(Config)

    const section = component.find('[data-testid="bunker-relays-section"]')
    expect(section.text()).toContain('Bunker relays')
    expect(section.text()).toContain('wss://env.example')
    expect(section.find('[data-testid="bunker-relays-read-only"]').exists()).toBe(true)
    expect(section.findAll('input')).toHaveLength(0)
  })

  it('shows each administered bunker\'s own relays under its label, with several bunkers (#151)', async () => {
    bunkers = [summary('main', 'Main office', 'administrator', true), summary('root', 'Root vault', 'administrator'), summary('archive', 'Archive', 'signer')]
    registerEndpoint('/api/bunker/config', () => fromEnv)
    registerEndpoint('/api/bunker/relays', () => ({ source: 'console', nip46_enabled: true, relays: [{ url: 'wss://main.example', connected: true }] }))
    registerEndpoint('/api/bunkers/root/relays', () => ({ source: 'console', nip46_enabled: true, relays: [{ url: 'wss://root.example', connected: true }] }))

    const component = await mountSuspended(Config)
    await flushPromises()

    const sections = component.findAll('[data-testid="bunker-relays-section"]')
    // Archive is left out: the member only signs there.
    expect(sections.map(s => s.attributes('data-bunker'))).toEqual(['main', 'root'])
    expect(sections[0]!.find('h2').text()).toBe('Bunker relays: Main office')
    expect(sections[0]!.text()).toContain('wss://main.example')
    expect(sections[1]!.find('h2').text()).toBe('Bunker relays: Root vault')
    expect(sections[1]!.text()).toContain('wss://root.example')
    expect(sections[1]!.text()).not.toContain('wss://main.example')
  })

  it('shows one relays section, named as before, with one bunker (#151)', async () => {
    registerEndpoint('/api/bunker/config', () => fromEnv)
    registerEndpoint('/api/bunker/relays', () => ({ source: 'console', nip46_enabled: true, relays: [{ url: 'wss://main.example', connected: true }] }))

    const component = await mountSuspended(Config)
    await flushPromises()

    const sections = component.findAll('[data-testid="bunker-relays-section"]')
    expect(sections).toHaveLength(1)
    expect(sections[0]!.find('h2').text()).toBe('Bunker relays')
  })
})
