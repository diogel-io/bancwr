// The bunkers a console manages (#151): one bunker reads as before; several are read side by side,
// each item tagged with its bunker, a bunker that fails left out, and the header's health is the
// worst of theirs.
import { describe, it, expect, beforeEach } from 'vitest'
import { registerEndpoint } from '@nuxt/test-utils/runtime'
import { createError } from 'h3'
import type { BunkerSummary } from '#shared/types/bunkers'
import { bunkerBase, useAllBunkers, useBunkers } from '~/composables/useBunkers'
import { combinedHealth, useBunkerHealth } from '~/composables/useBunkerHealth'
import { clearNuxtData, useState } from '#imports'

const summary = (id: string, extra: Partial<BunkerSummary> = {}): BunkerSummary => ({
  id, label: id === 'main' ? 'Bancwr' : 'Company root', default: id === 'main', status: 'healthy',
  pubkey: `npub1${id}`, identities: [], role: 'administrator', signedIn: true, ...extra
})

const state: { bunkers: BunkerSummary[], rootFails: boolean } = { bunkers: [], rootFails: false }
registerEndpoint('/api/bunkers', () => state.bunkers)
registerEndpoint('/api/bunker/items', () => [{ name: 'a' }])
registerEndpoint('/api/bunkers/root/items', () => {
  if (state.rootFails) throw createError({ status: 502 })
  return [{ name: 'b' }]
})
registerEndpoint('/api/bunker/status', () => ({ status: 'healthy', pubkey: 'npub1main', version: '0.2.0', checks: [] }))

beforeEach(async () => {
  useState('bunkers').value = []
  useState('bunkers-loaded').value = false
  useState('bunker-health').value = { state: 'unknown', checks: [] }
  await clearNuxtData()
  state.rootFails = false
})

describe('bunkerBase', () => {
  it('is the default proxy for one bunker, the default or none, and the named one otherwise', () => {
    const two = [summary('main'), summary('root')]
    expect(bunkerBase(undefined, two)).toBe('/api/bunker')
    expect(bunkerBase('main', two)).toBe('/api/bunker')
    expect(bunkerBase('root', two)).toBe('/api/bunkers/root')
    expect(bunkerBase('root', [summary('root')])).toBe('/api/bunker')
  })
})

describe('useAllBunkers', () => {
  it('reads one bunker as before', async () => {
    state.bunkers = [summary('main')]
    const { data } = await useAllBunkers<{ name: string }>('/items', 'items-one')
    expect(data.value).toEqual([{ name: 'a', bunker: 'main' }])
    expect(useBunkers().several.value).toBe(false)
  })

  it('reads every bunker that holds the member, each item tagged with its bunker', async () => {
    state.bunkers = [summary('main'), summary('root')]
    const { data } = await useAllBunkers<{ name: string }>('/items', 'items-two')
    expect(data.value).toEqual([{ name: 'a', bunker: 'main' }, { name: 'b', bunker: 'root' }])
  })

  it('leaves out a bunker that fails, and one that does not hold the member', async () => {
    state.bunkers = [summary('main'), summary('root')]
    state.rootFails = true
    const failing = await useAllBunkers<{ name: string }>('/items', 'items-failing')
    expect(failing.data.value).toEqual([{ name: 'a', bunker: 'main' }])

    await clearNuxtData()
    useState('bunkers-loaded').value = false
    state.rootFails = false
    state.bunkers = [summary('main', { role: null }), summary('root')]
    const rootOnly = await useAllBunkers<{ name: string }>('/items', 'items-root-only')
    expect(rootOnly.data.value).toEqual([{ name: 'b', bunker: 'root' }])
  })
})

describe('combinedHealth', () => {
  it('is the worst bunker\'s, each bunker one check, an unreachable one failing', () => {
    expect(combinedHealth([summary('main'), summary('root')]).state).toBe('healthy')
    expect(combinedHealth([summary('main'), summary('root', { status: 'degraded' })]).state).toBe('degraded')
    const down = combinedHealth([summary('main', { status: 'degraded' }), summary('root', { status: 'unreachable' })])
    expect(down.state).toBe('unhealthy')
    expect(down.checks.map(c => [c.name, c.status])).toEqual([['Bancwr', 'warn'], ['Company root', 'fail']])
  })

  it('is what the header shows with several bunkers', async () => {
    state.bunkers = [summary('main'), summary('root', { status: 'unreachable', pubkey: null })]
    const { health, refresh } = useBunkerHealth()
    await refresh()
    expect(health.value.state).toBe('unhealthy')
    expect(health.value.pubkey).toBe('npub1main')
    expect(health.value.checks).toHaveLength(2)
  })
})
