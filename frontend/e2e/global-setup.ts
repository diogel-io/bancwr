import { randomBytes } from 'node:crypto'
import { generateNsec, npubFromNsec } from './keys'
import { startRelay } from './relay'
import { startRemoteSigner } from './remote-signer'
import { cookieJarPost, signInAs } from './sign-in'
import { runId } from './run-id'
import { addOwnedKey, baseUrl, DEFAULT_PORT, down, ensurePortFree, up, waitForStack } from './stack'

/**
 * Starts the e2e stack with throwaway keys and secrets (unless E2E_BASE_URL points at one already
 * running), waits until an administrator can sign in, then starts a relay and a NIP-46 remote
 * signer for the sign-in specs and registers that signer's key as a `signer`, and registers one more
 * key as a `signer` for the role specs (#26, #77, #143).
 *
 * The stack, its images and its key storage are this checkout's own, named by the run id (#176,
 * run-id.ts): E2E_RUN_ID, or a hash of the checkout's path. The stack and its key storage carry the
 * console port too. Two checkouts can run at once if their ports differ; a port already in use fails here, before anything starts, naming the variable to set.
 *
 * The specs read what they need from the environment set here: the workers Playwright starts
 * after global setup inherit it.
 *   E2E_RUN_ID       this run's id
 *   E2E_BUNKER_NPUB  the bunker's npub
 *   E2E_ADMIN_NSEC   the seeded administrator, which the signed-in fixture signs in as
 *   E2E_NIP46_URI    a bunker:// string for the remote signer, whose key is a registered `signer`
 *   E2E_SIGNER_NSEC  a registered `signer`, for the role specs
 *   E2E_BRAND_NSEC   a second identity the bunker holds (#103), and E2E_BRAND_NPUB its npub
 *   E2E_ROOT_NSEC    the second bunker's primary (#151), and E2E_ROOT_NPUB its npub
 *   E2E_ROOT_ADMIN_NSEC  the second bunker's first administrator (#151)
 *   E2E_OWNER_NSEC   a registered `signer` whose own key the bunker holds (#138), and E2E_OWN_NSEC
 *                    and E2E_OWN_NPUB that key
 */
export default async function globalSetup() {
  if (process.env.E2E_BASE_URL) {
    // An external stack: its administrator key must be passed in.
    if (!process.env.E2E_ADMIN_NSEC) throw new Error('With E2E_BASE_URL, set E2E_ADMIN_NSEC to an administrator of that stack.')
    await ensureRelayPortsFree()
    await startRelays()
    await waitForStack(process.env.E2E_ADMIN_NSEC)
    process.env.E2E_BUNKER_NPUB ??= process.env.BUNKER_NSEC ? npubFromNsec(process.env.BUNKER_NSEC) : ''
    await startNip46()
    await registerRoleKeys()
    return
  }

  process.env.BUNKER_NSEC = generateNsec()
  process.env.E2E_BUNKER_NPUB = npubFromNsec(process.env.BUNKER_NSEC)
  process.env.E2E_BRAND_NSEC = generateNsec()
  process.env.E2E_BRAND_NPUB = npubFromNsec(process.env.E2E_BRAND_NSEC)
  process.env.E2E_ADMIN_NSEC = generateNsec()
  process.env.E2E_ADMIN_NPUB = npubFromNsec(process.env.E2E_ADMIN_NSEC)
  process.env.E2E_ROOT_NSEC = generateNsec()
  process.env.E2E_ROOT_NPUB = npubFromNsec(process.env.E2E_ROOT_NSEC)
  process.env.E2E_ROOT_ADMIN_NSEC = generateNsec()
  process.env.E2E_ROOT_ADMIN_NPUB = npubFromNsec(process.env.E2E_ROOT_ADMIN_NSEC)
  process.env.E2E_PROXY_SECRET = randomBytes(32).toString('hex')
  process.env.E2E_SESSION_PASSWORD = randomBytes(32).toString('hex')
  runId()
  await ensurePortFree(Number(process.env.E2E_PORT || DEFAULT_PORT), 'E2E_PORT')
  await ensureRelayPortsFree()
  process.env.E2E_STACK_STARTED = '1'

  // Before the stack: the bunker's NIP-46 relay is this one (#31), and the bunker reports healthy
  // only once it is connected, which waitForStack waits for.
  await startRelays()
  up()
  try {
    await waitForStack(process.env.E2E_ADMIN_NSEC)
    await startNip46()
    await registerRoleKeys()
    await registerOwnedKey()
  } catch (error) {
    // Playwright skips global teardown when setup throws, so clean up here.
    await stopNip46()
    down()
    throw error
  }

  process.stdout.write(`e2e stack ready at ${baseUrl()} (run ${process.env.E2E_RUN_ID}, bunker ${process.env.E2E_BUNKER_NPUB})\n`)
}

/** The relay and remote signer, held here for global-teardown.ts, which runs in this process. */
const handles = globalThis as { e2eRelays?: { stopRelay: () => Promise<void>, stopIndexer: () => Promise<void> }, e2eNip46?: { stopSigner: () => void } }

/** The in-process relays' ports, checked before either starts, so a clash leaves nothing running. */
async function ensureRelayPortsFree() {
  await ensurePortFree(Number(process.env.E2E_RELAY_PORT || 7777), 'E2E_RELAY_PORT')
  await ensurePortFree(Number(process.env.E2E_INDEXER_PORT || 7778), 'E2E_INDEXER_PORT', '127.0.0.1')
}

/**
 * The in-process relays: the profile relay, which is also the bunker's NIP-46 relay (#31) and so
 * listens on every interface for the bunker container to reach, and the indexer (#62).
 */
async function startRelays() {
  const stopRelay = await startRelay(Number(process.env.E2E_RELAY_PORT || 7777), '0.0.0.0')
  const stopIndexer = await startRelay(Number(process.env.E2E_INDEXER_PORT || 7778))
  handles.e2eRelays = { stopRelay, stopIndexer }
}

async function startNip46() {
  const relay = `ws://127.0.0.1:${process.env.E2E_RELAY_PORT || 7777}`
  const signerNsec = generateNsec()
  const signer = startRemoteSigner(signerNsec, relay)
  handles.e2eNip46 = { stopSigner: signer.stop }

  // Register the signer's key as a signer, signed in as the administrator.
  const jar = cookieJarPost()
  await signInAs(process.env.E2E_ADMIN_NSEC!, baseUrl(), jar.post)
  const added = await jar.post(`${baseUrl()}/api/bunker/team`, {
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ name: 'NIP-46 test signer', pubkey: signer.pubkey, role: 'signer' })
  })
  if (added.status !== 200) throw new Error(`Could not register the NIP-46 test signer: HTTP ${added.status}`)

  process.env.E2E_NIP46_URI = `bunker://${signer.pubkey}?relay=${encodeURIComponent(relay)}`
}

/** One throwaway key for the role below administrator, registered by the administrator. */
async function registerRoleKeys() {
  const jar = cookieJarPost()
  await signInAs(process.env.E2E_ADMIN_NSEC!, baseUrl(), jar.post)
  const nsec = generateNsec()
  const added = await jar.post(`${baseUrl()}/api/bunker/team`, {
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ name: 'e2e signer', pubkey: npubFromNsec(nsec), role: 'signer' })
  })
  if (added.status !== 200) throw new Error(`Could not register the e2e signer: HTTP ${added.status}`)
  process.env.E2E_SIGNER_NSEC = nsec
}

/**
 * A signer with a key of their own in the bunker (#138), apart from the role keys so the other
 * specs see the bunker as before.
 */
async function registerOwnedKey() {
  const jar = cookieJarPost()
  await signInAs(process.env.E2E_ADMIN_NSEC!, baseUrl(), jar.post)
  const owner = generateNsec()
  const added = await jar.post(`${baseUrl()}/api/bunker/team`, {
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ name: 'e2e owner', pubkey: npubFromNsec(owner), role: 'signer' })
  })
  if (added.status !== 200) throw new Error(`Could not register the e2e owner: HTTP ${added.status}`)
  const own = generateNsec()
  await addOwnedKey(own, npubFromNsec(owner), process.env.E2E_ADMIN_NSEC!)
  process.env.E2E_OWNER_NSEC = owner
  process.env.E2E_OWN_NSEC = own
  process.env.E2E_OWN_NPUB = npubFromNsec(own)
}

export async function stopNip46() {
  handles.e2eNip46?.stopSigner()
  await handles.e2eRelays?.stopRelay()
  await handles.e2eRelays?.stopIndexer()
  handles.e2eNip46 = undefined
  handles.e2eRelays = undefined
}
