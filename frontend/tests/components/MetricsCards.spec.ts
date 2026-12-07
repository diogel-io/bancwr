import { describe, it, expect, beforeEach } from 'vitest'
import { createError } from 'h3'
import { mountSuspended, registerEndpoint } from '@nuxt/test-utils/runtime'
import { clearNuxtData, useState } from '#imports'
import type { BunkerSummary } from '#shared/types/bunkers'
import MetricsCards from '~/components/MetricsCards.vue'

// The bunkers the console manages (#151): none listed is one bunker, as before.
let bunkers: BunkerSummary[] = []
registerEndpoint('/api/bunkers', () => bunkers)
const bunker = (id: string, over: Partial<BunkerSummary> = {}): BunkerSummary => ({
  id, label: id, default: id === 'main', status: 'healthy', pubkey: null, identities: [], role: 'administrator', signedIn: true, ...over
})
const counts = (total: number) => ({ http_requests: 0, nip46_connections: 0, total_signatures: total, nip46_rate_limited: 0, approvals_pending: 0 })

describe('MetricsCards', () => {
  // useFetch caches on its key, so without this each test would see the first test's payload.
  beforeEach(async () => {
    await clearNuxtData()
    bunkers = []
    useState('bunkers').value = []
    useState('bunkers-loaded').value = false
  })

  it('shows the counts the bunker reports', async () => {
    registerEndpoint('/api/bunker/metrics', () => ({
      http_requests: 42,
      nip46_connections: 3,
      total_signatures: 1234,
      nip46_rate_limited: 17,
      approvals_pending: 4
    }))

    const component = await mountSuspended(MetricsCards)

    expect(component.text()).toContain('1234')
    expect(component.text()).toContain('Total Signatures')
    expect(component.text()).toContain('3')
    expect(component.text()).toContain('NIP-46 Connections')
    expect(component.text()).toContain('42')
    expect(component.text()).toContain('HTTP Requests')
    expect(component.text()).toContain('17')
    expect(component.text()).toContain('Requests refused (rate limit)')
    expect(component.text()).toContain('Waiting for approval')
  })

  it('reports a signing total beyond the 100 rows the logs endpoint returns', async () => {
    // The dashboard used to derive this from logs.length, which the backend caps at 100.
    registerEndpoint('/api/bunker/metrics', () => ({
      http_requests: 0,
      nip46_connections: 0,
      total_signatures: 5000,
      nip46_rate_limited: 0,
      approvals_pending: 0
    }))

    const component = await mountSuspended(MetricsCards)

    expect(component.text()).toContain('5000')
  })

  it('falls back to zero when the bunker is unreachable', async () => {
    registerEndpoint('/api/bunker/metrics', () => {
      throw new Error('unreachable')
    })

    const component = await mountSuspended(MetricsCards)

    expect(component.text()).toContain('Total Signatures')
    expect(component.text()).toContain('0')
  })

  it('explains a bunker 403 rather than breaking (#26)', async () => {
    registerEndpoint('/api/bunker/metrics', () => {
      throw createError({ status: 403, data: { error: 'forbidden' } })
    })

    const component = await mountSuspended(MetricsCards)

    expect(component.find('[data-testid="forbidden-notice"]').text()).toContain('Your role no longer allows this page')
  })

  // Several bunkers (#151).

  it('shows each administered bunker\'s metrics under its label, and one that fails as unreachable', async () => {
    bunkers = [bunker('main'), bunker('root'), bunker('down'), bunker('signs', { role: 'signer' })]
    registerEndpoint('/api/bunker/metrics', () => counts(1111))
    registerEndpoint('/api/bunkers/root/metrics', () => counts(2222))
    registerEndpoint('/api/bunkers/down/metrics', () => {
      throw createError({ status: 502, data: { error: 'bunker_unreachable' } })
    })

    const component = await mountSuspended(MetricsCards)

    expect(component.find('[data-bunker="main"]').text()).toContain('1111')
    expect(component.find('[data-bunker="root"]').text()).toContain('2222')
    expect(component.find('[data-bunker="down"] [data-testid="bunker-metrics-unreachable"]').classes()).toContain('text-error')
    // Metrics are administrators' only: none for a bunker the member signs on.
    expect(component.find('[data-bunker="signs"]').exists()).toBe(false)
  })
})
