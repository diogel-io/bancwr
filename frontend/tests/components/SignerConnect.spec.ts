import { describe, it, expect, vi, beforeEach } from 'vitest'
import { mockNuxtImport, mountSuspended } from '@nuxt/test-utils/runtime'
import { flushPromises } from '@vue/test-utils'
import { ref } from 'vue'
import SignerConnect from '~/components/SignerConnect.vue'

const { extension, connect, connectByCode, cancel } = vi.hoisted(() => ({
  extension: { getPublicKey: vi.fn(), signEvent: vi.fn() },
  connect: vi.fn(),
  connectByCode: vi.fn(),
  cancel: vi.fn()
}))
mockNuxtImport('useNip07', () => () => ({ available: ref(true), signer: () => extension }))
mockNuxtImport('useNip46', () => () => ({ phase: ref('idle'), approvalUrl: ref(undefined), connect, connectByCode, cancel, settle: vi.fn() }))

const mine = 'ab'.repeat(32)
const theirs = 'cd'.repeat(32)

describe('SignerConnect, reconnecting the member\'s signer (#30)', () => {
  beforeEach(() => {
    for (const fn of [extension.getPublicKey, connect, connectByCode, cancel]) fn.mockReset()
  })

  it('hands over an extension holding the signed-in key', async () => {
    extension.getPublicKey.mockResolvedValue(mine)
    const use = vi.fn(async () => undefined)
    const component = await mountSuspended(SignerConnect, { props: { use, expectedPubkey: mine } })
    await component.findAll('button').find(b => b.text() === 'Use extension')!.trigger('click')
    await flushPromises()
    expect(use).toHaveBeenCalledWith(extension, 'nip07')
  })

  it('refuses an extension holding another key, before anything is signed', async () => {
    extension.getPublicKey.mockResolvedValue(theirs)
    const use = vi.fn(async () => undefined)
    const component = await mountSuspended(SignerConnect, { props: { use, expectedPubkey: mine } })
    await component.findAll('button').find(b => b.text() === 'Use extension')!.trigger('click')
    await flushPromises()
    expect(use).not.toHaveBeenCalled()
    expect(component.find('[data-testid="signer-error"]').text()).toContain('not the key you are signed in with')
  })

  it('refuses and disconnects a remote signer holding another key', async () => {
    connect.mockResolvedValue({ getPublicKey: async () => theirs, signEvent: vi.fn() })
    const use = vi.fn(async () => undefined)
    const component = await mountSuspended(SignerConnect, { props: { use, expectedPubkey: mine } })
    await component.find('input').setValue(`bunker://${'ef'.repeat(32)}?relay=wss://relay.example`)
    await component.findAll('button').find(b => b.text() === 'Connect')!.trigger('click')
    await flushPromises()
    expect(use).not.toHaveBeenCalled()
    expect(cancel).toHaveBeenCalled()
    expect(component.find('[data-testid="signer-error"]').text()).toContain('not the key you are signed in with')
  })
})

describe('SignerConnect, connecting a signer by QR code', () => {
  const URI = `nostrconnect://${'ef'.repeat(32)}?relay=wss%3A%2F%2Frelay.example&secret=s`

  beforeEach(() => {
    for (const fn of [connectByCode, cancel]) fn.mockReset()
  })

  /** Shows the code, and returns how the signer answers it. */
  async function showCode(props: Record<string, unknown>) {
    let answer!: (signer: unknown) => void
    connectByCode.mockImplementation((show: (uri: string) => void) => {
      show(URI)
      return new Promise(resolve => (answer = resolve))
    })
    const component = await mountSuspended(SignerConnect, { props: props as never })
    await component.find('[data-testid="show-code"]').trigger('click')
    await flushPromises()
    return { component, answer }
  }

  it('shows the code until a signer answers, then asks to confirm its key', async () => {
    const use = vi.fn(async () => undefined)
    const { component, answer } = await showCode({ use, confirmKey: true })
    expect(component.find('[data-testid="connect-code"] img').attributes('src')).toMatch(/^data:image\/svg\+xml/)

    answer({ getPublicKey: async () => mine, signEvent: vi.fn() })
    await flushPromises()
    expect(component.find('[data-testid="connect-code"]').exists()).toBe(false)
    expect(component.find('[data-testid="confirm-key"]').exists()).toBe(true)
    expect(use).not.toHaveBeenCalled()
  })

  it('refuses a signer that scanned it with another key', async () => {
    const use = vi.fn(async () => undefined)
    const { component, answer } = await showCode({ use, expectedPubkey: mine })
    answer({ getPublicKey: async () => theirs, signEvent: vi.fn() })
    await flushPromises()
    expect(use).not.toHaveBeenCalled()
    expect(cancel).toHaveBeenCalled()
    expect(component.find('[data-testid="signer-error"]').text()).toContain('not the key you are signed in with')
  })

  it('stops waiting when it is closed with a code on screen', async () => {
    const { component } = await showCode({ use: vi.fn(async () => undefined) })
    component.unmount()
    expect(cancel).toHaveBeenCalled()
  })
})
