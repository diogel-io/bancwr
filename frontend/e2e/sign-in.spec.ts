// Sign-in (#11), through the real stack: every acceptance criterion of diogel-io/bancwr#11.
import type { Page } from '@playwright/test'
import { continueAsKey, installExtension } from './extension'
import { anonymousTest as test, expect } from './fixtures'
import { generateNsec, npubFromNsec } from './keys'
import { startRemoteSigner } from './remote-signer'
import { cookieJarPost, signInAs } from './sign-in'
import { baseUrl, relayPorts, restartFrontend } from './stack'

async function signInWithExtension(page: Page) {
  await page.getByRole('button', { name: 'Sign in with extension' }).click()
  await continueAsKey(page)
}

test('every page sends a visitor with no session to sign-in, typed URLs included', async ({ page }) => {
  for (const path of ['/', '/config', '/team', '/logs', '/no-access']) {
    await page.goto(path)
    await expect(page, path).toHaveURL('/sign-in')
  }
  await expect(page.getByRole('heading', { name: 'Sign in' })).toBeVisible()
})

test('without an extension, NIP-07 is explained and NIP-46 stays available', async ({ page }) => {
  await page.goto('/sign-in')
  await expect(page.getByText('No Nostr signing extension was found')).toBeVisible()
  await expect(page.getByRole('button', { name: 'Sign in with extension' })).toHaveCount(0)
  await expect(page.getByPlaceholder('bunker://…')).toBeVisible()
})

test('a registered key signs in with NIP-07, and signing out ends the session for good', async ({ page, context }) => {
  await installExtension(page, process.env.E2E_ADMIN_NSEC!)
  await page.goto('/sign-in')
  await signInWithExtension(page)

  await expect(page).toHaveURL('/')
  await expect(page.getByRole('heading', { name: 'Dashboard' })).toBeVisible()
  const admin = npubFromNsec(process.env.E2E_ADMIN_NSEC!)
  const identity = page.getByRole('group', { name: /^Signed in as / })
  await expect(identity).toHaveAttribute('aria-label', `Signed in as ${admin}, Admin`)

  const session = (await context.cookies()).find(c => c.name === 'bancwr-session')!
  expect(session).toMatchObject({ httpOnly: true, secure: true, sameSite: 'Strict' })

  await page.getByRole('button', { name: 'Sign out' }).click()
  await expect(page).toHaveURL('/sign-in')

  // The cookie from before sign-out no longer works, even when put back.
  await context.addCookies([session])
  await page.goto('/team')
  await expect(page).toHaveURL('/sign-in')
  expect((await page.request.get('/api/bunker/team')).status()).toBe(401)
})

test('an unregistered key reaches only the no-access page, which shows its npub', async ({ page }) => {
  const stranger = generateNsec()
  await installExtension(page, stranger)
  await page.goto('/sign-in')
  await signInWithExtension(page)

  await expect(page).toHaveURL('/no-access')
  await expect(page.getByText('This key is not registered with this bunker')).toBeVisible()
  await expect(page.getByTestId('presented-npub')).toHaveText(npubFromNsec(stranger))
  await expect(page.getByText('vault administrator')).toBeVisible()
  // This stack has an administrator, so no first-administrator guidance (#74).
  await expect(page.getByTestId('no-administrator')).toHaveCount(0)

  for (const path of ['/', '/team', '/sign-in']) {
    await page.goto(path)
    await expect(page, path).toHaveURL('/no-access')
  }

  await page.getByRole('button', { name: 'Sign out and try another key' }).click()
  await expect(page).toHaveURL('/sign-in')
})

test('a registered key signs in through a NIP-46 remote signer', async ({ page }) => {
  await page.goto('/sign-in')
  await page.getByPlaceholder('bunker://…').fill(process.env.E2E_NIP46_URI!)
  await page.getByRole('button', { name: 'Connect and sign in' }).click()
  await continueAsKey(page)

  await expect(page).toHaveURL('/', { timeout: 30_000 })
  await expect(page.getByRole('group', { name: /^Signed in as / })).toHaveAttribute('aria-label', /, Signer$/)
})

test('a registered key signs in by scanning the QR code with its signer', async ({ page, context }) => {
  await context.grantPermissions(['clipboard-read', 'clipboard-write'])
  const signer = startRemoteSigner(process.env.E2E_SIGNER_NSEC!, `ws://127.0.0.1:${relayPorts().relay}`)
  try {
    await page.goto('/sign-in')
    await page.getByRole('button', { name: 'Show QR code' }).click()
    await expect(page.getByAltText('QR code for your signer to scan')).toBeVisible()
    await page.getByTestId('copy-code').click()
    await expect(page.getByTestId('copy-code')).toHaveText('Copied')
    await signer.answerCode(await page.evaluate(() => navigator.clipboard.readText()))

    await expect(page.getByTestId('confirm-npub')).toHaveText(npubFromNsec(process.env.E2E_SIGNER_NSEC!))
    await continueAsKey(page)
    await expect(page).toHaveURL('/', { timeout: 30_000 })
  } finally {
    signer.stop()
  }
})

test('a bunker:// string that is not one is refused before anything is contacted', async ({ page }) => {
  await page.goto('/sign-in')
  await page.getByPlaceholder('bunker://…').fill('alice@example.com')
  await page.getByRole('button', { name: 'Connect and sign in' }).click()
  await expect(page.getByTestId('sign-in-error')).toContainText('bunker://')
})

test('the key is confirmed before anything is signed, and another can be chosen (#70)', async ({ page }) => {
  const nsec = process.env.E2E_SIGNER_NSEC!
  await installExtension(page, nsec)
  await page.goto('/sign-in')
  await page.getByRole('button', { name: 'Sign in with extension' }).click()

  // The extension's key is shown, and nothing is signed yet.
  await expect(page.getByTestId('confirm-npub')).toHaveText(npubFromNsec(nsec))
  await page.getByTestId('confirm-another').click()
  await expect(page.getByTestId('another-key-guidance')).toContainText('disconnect')
  await expect(page).toHaveURL('/sign-in')
  expect((await page.request.get('/api/auth/session')).status()).toBe(401)

  // Continuing signs in as that key, which the pages that edit it then name.
  await page.getByRole('button', { name: 'Sign in with extension' }).click()
  await continueAsKey(page)
  await expect(page).toHaveURL('/')
  await page.goto('/profile')
  await expect(page.getByTestId('signed-in-as')).toContainText(npubFromNsec(nsec))
})

test('the bunker\'s own key is refused, with why and how the first administrator is set (#74)', async ({ page }) => {
  test.skip(!process.env.BUNKER_NSEC, 'The bunker key is unknown: set BUNKER_NSEC when using E2E_BASE_URL.')
  await installExtension(page, process.env.BUNKER_NSEC!)
  await page.goto('/sign-in')
  await signInWithExtension(page)

  const error = page.getByTestId('sign-in-error')
  await expect(error).toContainText('the bunker signs for others')
  await expect(error).toContainText('BANCWR_ADMIN_PUBKEY')
  await expect(page).toHaveURL('/sign-in')
})

// Sessions are kept in a store on disk (#100): every acceptance criterion of diogel-io/bancwr#100.
// They restart the frontend, so they need a stack this run started.
test.describe('across a frontend restart (#100)', () => {
  test.skip(process.env.E2E_STACK_STARTED !== '1', 'restarts the frontend, so needs a stack this run started')

  test('a signed-in user stays signed in after the frontend restarts', async ({ page }) => {
    await installExtension(page, process.env.E2E_ADMIN_NSEC!)
    await page.goto('/sign-in')
    await signInWithExtension(page)
    await expect(page.getByRole('heading', { name: 'Dashboard' })).toBeVisible()

    await restartFrontend()

    await page.goto('/team')
    await expect(page).toHaveURL('/team')
    const admin = npubFromNsec(process.env.E2E_ADMIN_NSEC!)
    await expect(page.getByRole('group', { name: /^Signed in as / })).toHaveAttribute('aria-label', `Signed in as ${admin}, Admin`)
    expect((await page.request.get('/api/bunker/team')).status()).toBe(200)
  })

  test('a copy of the cookie stops working after sign-out, across a restart too', async () => {
    const jar = cookieJarPost()
    expect((await signInAs(process.env.E2E_ADMIN_NSEC!, baseUrl(), jar.post)).status).toBe(200)
    const copy = jar.cookie()
    const session = () => fetch(`${baseUrl()}/api/auth/session`, { headers: { cookie: copy } })

    await restartFrontend()
    expect((await session()).status).toBe(200)

    expect((await fetch(`${baseUrl()}/api/auth/logout`, { method: 'POST', headers: { cookie: copy, Origin: new URL(baseUrl()).origin } })).status).toBe(200)
    expect((await session()).status).toBe(401)

    await restartFrontend()
    expect((await session()).status).toBe(401)
    expect((await fetch(`${baseUrl()}/api/bunker/team`, { headers: { cookie: copy } })).status).toBe(401)
  })
})

// #158: the session is read from its cookie only. A live session's cookie value put in the query
// string, where proxy logs, history and Referer would keep it, signs nobody in.
test('a live session in the query string is no session', async () => {
  const jar = cookieJarPost()
  expect((await signInAs(process.env.E2E_ADMIN_NSEC!, baseUrl(), jar.post)).status).toBe(200)
  const cookie = jar.cookie()
  const [name, value] = [cookie.slice(0, cookie.indexOf('=')), cookie.slice(cookie.indexOf('=') + 1)]
  expect(name).toBe('bancwr-session')
  const query = new URLSearchParams({ [name]: value, session: value, token: value }).toString()

  for (const path of ['/api/auth/session', '/api/bunker/team']) {
    expect((await fetch(`${baseUrl()}${path}?${query}`)).status, path).toBe(401)
    // The same value as a cookie still works, so it was the place that was refused.
    expect((await fetch(`${baseUrl()}${path}`, { headers: { cookie } })).status, path).toBe(200)
  }
})
