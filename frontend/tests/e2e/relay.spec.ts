// @vitest-environment node
// The e2e harness's in-process relay. `test:e2e:stack` holds it on every interface, so a frame
// that is not well formed must not end the process (#180).
import { createServer } from 'node:net'
import { afterEach, describe, expect, it } from 'vitest'
import { WebSocket } from 'ws'
import { startRelay } from '../../e2e/relay'

function freePort(): Promise<number> {
  return new Promise((resolve, reject) => {
    const server = createServer()
    server.once('error', reject)
    server.listen(0, '127.0.0.1', () => {
      const address = server.address()
      const port = typeof address === 'object' && address ? address.port : 0
      server.close(() => resolve(port))
    })
  })
}

describe('the e2e relay', () => {
  let stop: (() => Promise<void>) | undefined
  afterEach(async () => {
    await stop?.()
    stop = undefined
  })

  it('drops malformed frames and keeps serving', async () => {
    const port = await freePort()
    stop = await startRelay(port)
    const socket = new WebSocket(`ws://127.0.0.1:${port}`)
    await new Promise((resolve, reject) => {
      socket.once('open', resolve)
      socket.once('error', reject)
    })
    const received: unknown[][] = []
    const eose = new Promise<void>((resolve) => {
      socket.on('message', (data) => {
        const frame = JSON.parse(String(data)) as unknown[]
        received.push(frame)
        if (frame[0] === 'EOSE' && frame[1] === 'good') resolve()
      })
    })

    const event = { id: 'a'.repeat(64), pubkey: 'b'.repeat(64), kind: 1, created_at: 1, tags: [['p', 'c'.repeat(64)]] }
    const malformed: unknown[] = [
      'not json',
      {},
      null,
      7,
      [],
      ['EVENT'],
      ['EVENT', null],
      ['EVENT', { id: 'x' }],
      ['EVENT', { ...event, tags: [null] }],
      ['REQ'],
      ['REQ', 5, {}],
      ['REQ', 'bad', null],
      ['REQ', 'bad', { kinds: 1 }],
      ['REQ', 'bad', { '#p': 'p' }],
      ['CLOSE'],
      ['CLOSE', {}]
    ]
    for (const frame of malformed) socket.send(typeof frame === 'string' ? frame : JSON.stringify(frame))
    socket.send(JSON.stringify(['EVENT', event]))
    socket.send(JSON.stringify(['REQ', 'good', { kinds: [1], '#p': ['c'.repeat(64)] }]))
    await eose
    socket.close()

    expect(received).toEqual([
      ['OK', event.id, true, ''],
      ['EVENT', 'good', event],
      ['EOSE', 'good']
    ])
  })
})
