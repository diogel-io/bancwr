import { describe, it, expect } from 'vitest'
import { relayState } from '~/utils/relay-health'

// How the health card describes each relay (#157): delivering, connected but quiet, not
// connected, or not confirmed yet.
describe('relayState', () => {
  const now = Date.parse('2026-11-28T12:00:00Z')
  const twoMinutesAgo = '2026-11-28T11:58:00Z'

  it('says a relay that returns the delivery checks is connected, with when the last came back', () => {
    expect(relayState({ url: 'wss://a.example', connected: true, delivering: true, last_echo_at: twoMinutesAgo }, now))
      .toEqual({ tone: 'ok', label: 'connected', lastCheck: 'Last delivery check returned 2 minutes ago' })
  })

  it('marks a connected relay that has stopped delivering', () => {
    expect(relayState({ url: 'wss://a.example', connected: true, delivering: false, last_echo_at: twoMinutesAgo }, now))
      .toMatchObject({ tone: 'quiet', label: 'connected, not delivering' })
  })

  it('does not claim delivery before any check has come back', () => {
    expect(relayState({ url: 'wss://a.example', connected: true }, now))
      .toEqual({ tone: 'ok', label: 'connected, delivery not confirmed yet', lastCheck: '' })
  })

  it('puts not connected ahead of anything the checks found', () => {
    expect(relayState({ url: 'wss://a.example', connected: false, delivering: false, last_echo_at: twoMinutesAgo }, now))
      .toMatchObject({ tone: 'down', label: 'not connected' })
  })
})
