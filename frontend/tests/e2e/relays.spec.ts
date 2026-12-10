// @vitest-environment node
// The e2e harness's in-process relays, which the test run and `test:e2e:stack` both start (#180).
import { createServer } from 'node:net'
import { afterEach, describe, expect, it } from 'vitest'
import { ensurePortFree, ensureRelayPortsFree, relayPorts, startRelays } from '../../e2e/stack'

/** A port free on every interface just now. */
function freePort(): Promise<number> {
  return new Promise((resolve, reject) => {
    const server = createServer()
    server.once('error', reject)
    server.listen(0, () => {
      const address = server.address()
      const port = typeof address === 'object' && address ? address.port : 0
      server.close(() => resolve(port))
    })
  })
}

describe('the e2e relays (#180)', () => {
  const saved = { relay: process.env.E2E_RELAY_PORT, indexer: process.env.E2E_INDEXER_PORT }
  afterEach(() => {
    if (saved.relay === undefined) delete process.env.E2E_RELAY_PORT
    else process.env.E2E_RELAY_PORT = saved.relay
    if (saved.indexer === undefined) delete process.env.E2E_INDEXER_PORT
    else process.env.E2E_INDEXER_PORT = saved.indexer
  })

  it('defaults to 7777 and 7778', () => {
    delete process.env.E2E_RELAY_PORT
    delete process.env.E2E_INDEXER_PORT
    expect(relayPorts()).toEqual({ relay: 7777, indexer: 7778 })
  })

  it('listens on both ports until stopped, then frees them', async () => {
    process.env.E2E_RELAY_PORT = String(await freePort())
    process.env.E2E_INDEXER_PORT = String(await freePort())
    const { relay, indexer } = relayPorts()

    const stop = await startRelays()
    try {
      await expect(ensurePortFree(relay, 'E2E_RELAY_PORT')).rejects.toThrow('Set E2E_RELAY_PORT')
      await expect(ensurePortFree(indexer, 'E2E_INDEXER_PORT', '127.0.0.1')).rejects.toThrow('Set E2E_INDEXER_PORT')
      await expect(ensureRelayPortsFree()).rejects.toThrow(`Port ${relay} is in use`)
    } finally {
      await stop()
    }
    await expect(ensureRelayPortsFree()).resolves.toBeUndefined()
  })

  it('leaves nothing running when the indexer cannot start', async () => {
    process.env.E2E_RELAY_PORT = String(await freePort())
    process.env.E2E_INDEXER_PORT = String(await freePort())
    const { relay, indexer } = relayPorts()
    const holder = createServer()
    await new Promise<void>(resolve => holder.listen(indexer, '127.0.0.1', () => resolve()))
    try {
      await expect(startRelays()).rejects.toThrow()
      await expect(ensurePortFree(relay, 'E2E_RELAY_PORT')).resolves.toBeUndefined()
    } finally {
      await new Promise(resolve => holder.close(resolve))
    }
  })
})
