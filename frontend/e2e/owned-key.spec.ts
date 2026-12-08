// A member's own key (#138). Global setup registers an owner and adds their key with
// `bunker import-key --add --owner`. The owner sees it under My key on Connections, issues a token
// for it there, and a real NIP-46 client (nostr-tools' BunkerSigner) signs as that key over the
// relay. An administrator sees that the key exists but can't issue on it.
import type { Browser, Page } from '@playwright/test'
import { BunkerSigner } from 'nostr-tools/nip46'
import { decode } from 'nostr-tools/nip19'
import { generateSecretKey } from 'nostr-tools/pure'
import { contextPost, sameOrigin, test, expect } from './fixtures'
import { signInAs } from './sign-in'
import { baseUrl } from './stack'

test.skip(!process.env.E2E_OWNER_NSEC || !process.env.E2E_OWN_NPUB, 'needs the stack started here, which registers the owner')

const relay = `ws://127.0.0.1:${process.env.E2E_RELAY_PORT || 7777}`

function within<T>(work: Promise<T>, ms = 15_000): Promise<T> {
  return Promise.race([work, new Promise<T>((_, reject) => setTimeout(() => reject(new Error('timed out')), ms))])
}

function hexOf(npub: string): string {
  const decoded = decode(npub)
  if (decoded.type !== 'npub') throw new Error('not an npub')
  return decoded.data
}

async function asOwner(browser: Browser): Promise<Page> {
  const context = await browser.newContext({ baseURL: baseUrl() })
  const page = await context.newPage()
  const login = await signInAs(process.env.E2E_OWNER_NSEC!, baseUrl(), contextPost(page.request))
  expect(login.status).toBe(200)
  return page
}

test('a member issues a token for their own key and an app signs as it over the relay', async ({ browser }) => {
  const own = process.env.E2E_OWN_NPUB!
  const owner = await asOwner(browser)
  await owner.goto('/connections')

  const card = owner.getByTestId('own-key-section')
  await expect(card).toContainText('My key')
  await expect(card).toContainText('e2e own key')
  await expect(card).toContainText(own)

  const form = owner.getByTestId('issue-token')
  await form.getByTestId('issue-token-identity').getByRole('combobox').click()
  await owner.getByRole('option', { name: 'e2e own key' }).click()
  await expect(form.getByTestId('issue-token-signs-as')).toContainText(own)
  await form.getByLabel('Label').fill('e2e app on my own key')
  await form.getByRole('button', { name: 'Issue token' }).click()
  const uri = (await owner.getByTestId('issued-uri').textContent())!.trim()
  await expect(owner.getByTestId('issued-identity')).toContainText(own)
  await owner.getByRole('button', { name: 'Done' }).click()

  const url = new URL(uri)
  expect(url.hostname).toBe(hexOf(own))
  const app = BunkerSigner.fromBunker(generateSecretKey(), { pubkey: url.hostname, relays: [relay], secret: url.searchParams.get('secret') })
  await within(app.connect())
  const signed = await within(app.signEvent({ kind: 1, created_at: Math.floor(Date.now() / 1000), tags: [], content: 'from my own key' }))
  expect(signed.pubkey).toBe(hexOf(own))
  await app.close()
})

test('an administrator sees a member\'s own key but cannot issue a token on it', async ({ page }) => {
  await page.goto('/config')
  await expect(page.getByTestId('identity-owned').first()).toBeVisible()

  await page.goto('/connections')
  await page.getByTestId('issue-token').getByTestId('issue-token-identity').getByRole('combobox').click()
  await expect(page.getByRole('option', { name: 'e2e own key' })).toHaveCount(0)
  await page.keyboard.press('Escape')

  const issued = await page.request.post('/api/bunker/connections/tokens', {
    headers: sameOrigin,
    data: { identity: process.env.E2E_OWN_NPUB, label: 'not mine', kinds: [1] }
  })
  expect(issued.status()).toBe(403)
  // The console's proxy passes the bunker's refusal on as `data`.
  expect((await issued.json()).data.error).toBe('owned_identity')
})
