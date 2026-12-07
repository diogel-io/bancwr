// Several bunkers behind one console (#151), through the real stack: compose.e2e.yaml runs a second
// bunker, "root", with its own key, data, proxy secret and first administrator, and member proof on
// for both. A member of both signs in once and reaches each; no bunker's own key signs in; and with
// the root bunker stopped, the main one keeps working and the root bunker's key is still refused.
import { decode } from 'nostr-tools/nip19'
import { getPublicKey } from 'nostr-tools/pure'
import { anonymousTest, contextPost, expect, sameOrigin } from './fixtures'
import { generateNsec, npubFromNsec } from './keys'
import { cookieJarPost, signInAs } from './sign-in'
import { baseUrl, compose } from './stack'
import type { BunkerSummary } from '../shared/types/bunkers'

const test = anonymousTest

test.skip(!process.env.E2E_ROOT_NSEC || !process.env.E2E_ROOT_ADMIN_NSEC, 'needs the stack started here, which runs the second bunker')

const hexOf = (nsec: string) => getPublicKey(decode(nsec).data as Uint8Array)

/** Registers `nsec` on a bunker as its administrator does: the main one, or `root`. */
async function register(nsec: string, bunker: 'main' | 'root', role: 'administrator' | 'signer') {
  const jar = cookieJarPost()
  const admin = bunker === 'main' ? process.env.E2E_ADMIN_NSEC! : process.env.E2E_ROOT_ADMIN_NSEC!
  const login = await signInAs(admin, baseUrl(), jar.post)
  expect(login.status, `${bunker} administrator sign-in: ${JSON.stringify(login.body)}`).toBe(200)
  const base = bunker === 'main' ? '/api/bunker' : '/api/bunkers/root'
  const added = await jar.post(`${baseUrl()}${base}/team`, {
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ name: `e2e ${bunker} ${Date.now()}`, pubkey: npubFromNsec(nsec), role })
  })
  expect(added.status, `registering on ${bunker}`).toBe(200)
}

test('a member of both bunkers signs in once and reaches each, and Config names the bunker', async ({ page }) => {
  const nsec = generateNsec()
  await register(nsec, 'main', 'administrator')
  await register(nsec, 'root', 'administrator')

  const login = await signInAs(nsec, baseUrl(), contextPost(page.request))
  expect(login.status, JSON.stringify(login.body)).toBe(200)

  // One sign-in started a session on each bunker.
  const bunkers = await (await page.request.get('/api/bunkers')).json() as BunkerSummary[]
  expect(bunkers.map(b => [b.id, b.role, b.signedIn])).toEqual([['main', 'administrator', true], ['root', 'administrator', true]])
  expect((await page.request.get('/api/bunker/identities')).status()).toBe(200)
  const rootIdentities = await page.request.get('/api/bunkers/root/identities')
  expect(rootIdentities.status()).toBe(200)
  const rootPrimary = hexOf(process.env.E2E_ROOT_NSEC!)
  expect((await rootIdentities.json() as { pubkey: string }[]).map(i => i.pubkey)).toContain(rootPrimary)

  // Config lists both bunkers' identities, the root bunker's named.
  await page.goto('/config')
  const section = page.getByTestId('identities-section')
  await expect(section.locator(`[data-identity="${rootPrimary}"]`)).toBeVisible()
  await expect(section.locator(`[data-identity="${rootPrimary}"]`)).toContainText('Company root')
  const mainPrimary = decode(process.env.E2E_BUNKER_NPUB!).data as string
  await expect(section.locator(`[data-identity="${mainPrimary}"]`)).toBeVisible()

  // Signing out ends the session, on the console and on each bunker.
  const out = await page.request.post('/api/auth/logout', { headers: sameOrigin })
  expect(out.status()).toBe(200)
  expect((await page.request.get('/api/bunkers/root/identities')).status()).toBe(401)
})

test('a member held only by the root bunker signs in and sees one bunker', async ({ page }) => {
  const nsec = generateNsec()
  await register(nsec, 'root', 'signer')
  const login = await signInAs(nsec, baseUrl(), contextPost(page.request))
  expect(login.status, JSON.stringify(login.body)).toBe(200)
  const bunkers = await (await page.request.get('/api/bunkers')).json() as BunkerSummary[]
  expect(bunkers.find(b => b.id === 'main')?.role).toBeNull()
  expect(bunkers.find(b => b.id === 'root')?.role).toBe('signer')
  // The main bunker started no session for them, so it refuses them before its team is read.
  const main = await page.request.get('/api/bunker/identities')
  expect(main.status()).toBe(401)
  expect(await main.json()).toMatchObject({ data: { reason: 'member_proof_required' } })
  expect((await page.request.get('/api/bunkers/root/identities')).status()).toBe(200)
})

test('no bunker\'s own key signs in, the root bunker\'s included', async ({ page }) => {
  const login = await signInAs(process.env.E2E_ROOT_NSEC!, baseUrl(), contextPost(page.request))
  expect(login.status).toBe(403)
  expect(login.body).toMatchObject({ error: 'forbidden', reason: 'bunker_key' })
})

test('with the root bunker down, the main bunker keeps working and its key is still refused', async ({ page }) => {
  test.skip(process.env.E2E_STACK_STARTED !== '1', 'stops a container of the stack started here')
  test.setTimeout(120_000)
  compose(['stop', 'bunker-root'])
  try {
    const login = await signInAs(process.env.E2E_ADMIN_NSEC!, baseUrl(), contextPost(page.request))
    expect(login.status, JSON.stringify(login.body)).toBe(200)
    const bunkers = await (await page.request.get('/api/bunkers')).json() as BunkerSummary[]
    expect(bunkers.find(b => b.id === 'root')?.status).toBe('unreachable')
    expect((await page.request.get('/api/bunker/identities')).status()).toBe(200)

    // Its keys are remembered from when it last answered.
    const refused = await signInAs(process.env.E2E_ROOT_NSEC!, baseUrl(), cookieJarPost().post)
    expect(refused.status).toBe(403)
  } finally {
    compose(['start', 'bunker-root'])
    await expect.poll(async () => {
      const jar = cookieJarPost()
      await signInAs(process.env.E2E_ROOT_ADMIN_NSEC!, baseUrl(), jar.post)
      const response = await fetch(`${baseUrl()}/api/bunkers`, { headers: { cookie: jar.cookie() } })
      const list = response.ok ? await response.json() as BunkerSummary[] : []
      return list.find(b => b.id === 'root')?.status
    }, { timeout: 60_000 }).toBe('healthy')
  }
})
