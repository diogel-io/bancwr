import { describe, it, expect, vi } from 'vitest'
import { signInWithNostr } from '~/utils/nostr-sign-in'

const origin = 'https://bancwr.example'
const json = (status: number, body: unknown) => new Response(JSON.stringify(body), { status })
const signer = () => ({
  signEvent: vi.fn(async (template: object) => ({ ...template, id: 'id', pubkey: 'pk', sig: 'sig' }) as never)
})

describe('signInWithNostr refusals', () => {
  it('signs nothing when the challenge is refused for the page\'s address', async () => {
    const used = signer()
    const fetchImpl = vi.fn(async () => json(403, { statusCode: 403, data: { error: 'forbidden', reason: 'bad_origin' } }))
    expect(await signInWithNostr(used, origin, fetchImpl)).toEqual({ status: 403, error: 'forbidden', reason: 'bad_origin' })
    expect(used.signEvent).not.toHaveBeenCalled()
  })

  it('reports an unreachable bunker, also when a proxy answers with something other than JSON', async () => {
    const answers = [json(503, { statusCode: 503, data: { error: 'bunker_unreachable', bunker: 'main' } }), new Response('<html>', { status: 503 })]
    for (const answer of answers) {
      const fetchImpl = vi.fn().mockResolvedValueOnce(json(200, { challenge: 'c' })).mockResolvedValueOnce(answer)
      expect(await signInWithNostr(signer(), origin, fetchImpl)).toMatchObject({ status: 503 })
    }
  })

  it('still reads a refusal the login route answers itself', async () => {
    const fetchImpl = vi.fn().mockResolvedValueOnce(json(200, { challenge: 'c' })).mockResolvedValueOnce(json(401, { error: 'not_authenticated', reason: 'bad_signature' }))
    expect(await signInWithNostr(signer(), origin, fetchImpl)).toEqual({ status: 401, error: 'not_authenticated', reason: 'bad_signature' })
  })
})
