// @vitest-environment node
// The e2e harness's check that a run's ports are free before it starts anything (#176).
import { createServer, type Server } from 'node:net'
import { afterEach, describe, expect, it } from 'vitest'
import { ensurePortFree, portTaken } from '../../e2e/stack'

/** Listens on a free port of `host` and returns the server and its port. */
function hold(host: string): Promise<{ server: Server, port: number }> {
  return new Promise((resolve, reject) => {
    const server = createServer()
    server.once('error', reject)
    server.listen(0, host, () => {
      const address = server.address()
      resolve({ server, port: typeof address === 'object' && address ? address.port : 0 })
    })
  })
}

describe('the e2e port check (#176)', () => {
  const held: Server[] = []
  afterEach(async () => {
    await Promise.all(held.splice(0).map(server => new Promise(resolve => server.close(resolve))))
  })

  it('passes for a free port', async () => {
    const { server, port } = await hold('127.0.0.1')
    await new Promise(resolve => server.close(resolve))
    await expect(ensurePortFree(port, 'E2E_PORT')).resolves.toBeUndefined()
  })

  it('fails for a port held on IPv4, naming the variable to set', async () => {
    const { server, port } = await hold('127.0.0.1')
    held.push(server)
    await expect(ensurePortFree(port, 'E2E_PORT')).rejects.toThrow(`Port ${port} is in use`)
    await expect(ensurePortFree(port, 'E2E_PORT')).rejects.toThrow('Set E2E_PORT to a free port')
  })

  it('fails for a port held only on IPv6 loopback, where IPv6 is available', async (context) => {
    let holder: { server: Server, port: number }
    try {
      holder = await hold('::1')
    } catch {
      context.skip()
      return
    }
    held.push(holder.server)
    await expect(ensurePortFree(holder.port, 'E2E_PORT')).rejects.toThrow('Set E2E_PORT')
  })

  it('checks only the given host when one is passed', async () => {
    const { server, port } = await hold('127.0.0.1')
    held.push(server)
    await expect(ensurePortFree(port, 'E2E_INDEXER_PORT', '127.0.0.1')).rejects.toThrow('Set E2E_INDEXER_PORT')
  })

  it('says how to stop a stack for the console port, and what may hold a relay port', () => {
    expect(portTaken(3100, 'E2E_PORT').message).toContain('pnpm test:e2e:stack:down')
    expect(portTaken(3100, 'E2E_PORT').message).toContain('docker compose -p bancwr-e2e down')

    const relay = portTaken(7777, 'E2E_RELAY_PORT').message
    expect(relay).toContain('Playwright process')
    expect(relay).toContain('pnpm test:e2e:stack')
    expect(relay).toContain('Set E2E_RELAY_PORT to a free port')
    expect(relay).not.toContain('docker compose')
  })
})
