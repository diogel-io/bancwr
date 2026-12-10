// Starts and stops the compose stack in compose.e2e.yaml and its in-process relays, and waits for
// the bunker to answer through the frontend proxy. Shared by global-setup.ts, global-teardown.ts
// and the `test:e2e:stack` script, which keeps the stack running for manual or Playwright MCP use.
//
// Each checkout's runs are kept apart from every other checkout's by the run id (#176, run-id.ts):
// the compose project, the image tags and the key storage all carry it, so two worktrees can run
// the suite at once without stopping, rebuilding or reading each other's stack. The project and
// the key storage carry the console port too, so one checkout's stacks on two ports stay apart.
// Ports still have to differ: set E2E_PORT, E2E_RELAY_PORT and E2E_INDEXER_PORT for the second.
import { execFileSync, spawnSync } from 'node:child_process'
import { randomBytes } from 'node:crypto'
import { chmodSync, mkdirSync, rmSync, writeFileSync } from 'node:fs'
import { createServer } from 'node:net'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
// With the extension: stack-cli.ts runs this file directly under Node.
import { startRelay } from './relay.ts'
import { DEFAULT_PORT, projectName } from './run-id.ts'
import { cookieJarPost, signInAs } from './sign-in.ts'

const here = dirname(fileURLToPath(import.meta.url))

export const COMPOSE_FILE = join(here, 'compose.e2e.yaml')
export { DEFAULT_PORT }

export function baseUrl(): string {
  return process.env.E2E_BASE_URL || `http://localhost:${process.env.E2E_PORT || DEFAULT_PORT}`
}

/**
 * The compose command, as argv. E2E_COMPOSE wins ("podman compose", "docker-compose"); otherwise
 * the first of docker compose, podman compose and docker-compose that answers `version`.
 */
export function composeCommand(): string[] {
  if (process.env.E2E_COMPOSE) {
    return process.env.E2E_COMPOSE.split(/\s+/).filter(Boolean)
  }

  const candidates = [['docker', 'compose'], ['podman', 'compose'], ['docker-compose']]
  for (const candidate of candidates) {
    const [bin, ...args] = candidate as [string, ...string[]]
    if (spawnSync(bin, [...args, 'version'], { stdio: 'ignore' }).status === 0) {
      return candidate
    }
  }

  throw new Error(
    'No compose command found. Install docker compose or podman compose, or set E2E_COMPOSE.'
  )
}

/**
 * Runs `<compose> -p bancwr-e2e-<run id>-<port> -f compose.e2e.yaml <args>`, inheriting this
 * process's environment. The project is this checkout's own, on this port (#176), so `down` never
 * stops another's.
 */
export function compose(args: string[], options: { capture?: boolean } = {}): string {
  const [bin, ...prefix] = composeCommand() as [string, ...string[]]
  const output = execFileSync(bin, [...prefix, '-p', projectName(), '-f', COMPOSE_FILE, ...args], {
    env: process.env,
    stdio: options.capture ? ['ignore', 'pipe', 'pipe'] : 'inherit',
    encoding: 'utf8'
  })
  return output ?? ''
}

/**
 * The run's throwaway key storage (#94): a data directory and a root credential, at
 * `$TMPDIR/<project name>`, fixed by the run id (#176) and the port, so `test:e2e:stack:down` finds
 * them from another process and another checkout's run never does. Sets E2E_DATA_DIR, E2E_ROOT_KEY_FILE and E2E_SESSIONS_DIR
 * (#100), which compose.e2e.yaml needs even to stop the stack.
 */
export function keyStorage() {
  const dir = join(tmpdir(), projectName())
  const paths = {
    dir,
    data: join(dir, 'data'),
    rootKey: join(dir, 'root_key'),
    sessions: join(dir, 'sessions'),
    // The console's copy of the main bunker's proxy secret, and the second bunker's own (#151).
    mainProxySecret: join(dir, 'main_proxy_secret'),
    rootData: join(dir, 'root-data'),
    rootRootKey: join(dir, 'root-root_key'),
    rootProxySecret: join(dir, 'root-proxy_secret')
  }
  process.env.E2E_DATA_DIR = paths.data
  process.env.E2E_ROOT_KEY_FILE = paths.rootKey
  process.env.E2E_SESSIONS_DIR = paths.sessions
  process.env.E2E_MAIN_PROXY_SECRET_FILE = paths.mainProxySecret
  process.env.E2E_ROOT_DATA_DIR = paths.rootData
  process.env.E2E_ROOT_ROOT_KEY_FILE = paths.rootRootKey
  process.env.E2E_ROOT_PROXY_SECRET_FILE = paths.rootProxySecret
  return paths
}

/** A fresh, empty key storage: a world-writable data directory and a random root credential. */
function prepareKeyStorage(): void {
  const { dir, data, rootKey, sessions, mainProxySecret, rootData, rootRootKey, rootProxySecret } = keyStorage()
  rmSync(dir, { recursive: true, force: true })
  // The frontend's session store (#100), beside the bunker's data, removed with it.
  for (const path of [data, sessions, rootData]) {
    mkdirSync(path, { recursive: true })
    // Both containers run as UID 65532 (#16), which differs from this user under Docker and Podman.
    chmodSync(path, 0o777)
  }
  // Throwaway, and readable by the container's user. A deployment's is 0400, owned by UID 65532.
  writeFileSync(rootKey, `${randomBytes(32).toString('hex')}\n`, { mode: 0o644 })
  writeFileSync(rootRootKey, `${randomBytes(32).toString('hex')}\n`, { mode: 0o644 })
  writeFileSync(mainProxySecret, `${process.env.E2E_PROXY_SECRET ?? ''}\n`, { mode: 0o644 })
  writeFileSync(rootProxySecret, `${randomBytes(32).toString('hex')}\n`, { mode: 0o644 })
}

/**
 * Fails at once when a port this run needs is taken (#176): by another checkout's run, which would
 * otherwise be joined or broken, or by a stack left from an earlier run. `variable` is the one to set.
 *
 * Without `host` it probes `::`, which on a dual-stack host is taken by a listener on any IPv4 or
 * IPv6 address, `[::1]` included; where IPv6 is off it probes `0.0.0.0`. The probe is released before
 * the stack starts, so two runs started in the same moment can both pass it; the second then fails
 * when compose publishes the port, or when its relay binds.
 */
export async function ensurePortFree(port: number, variable: string, host?: string): Promise<void> {
  if (host) {
    return probe(port, variable, host)
  }

  try {
    await probe(port, variable, '::')
  } catch (error) {
    const code = (error as NodeJS.ErrnoException).code
    if (code !== 'EAFNOSUPPORT' && code !== 'EADDRNOTAVAIL') {
      throw error
    }
    await probe(port, variable, '0.0.0.0')
  }
}

function probe(port: number, variable: string, host: string): Promise<void> {
  return new Promise<void>((resolve, reject) => {
    const server = createServer()
    server.once('error', (error: NodeJS.ErrnoException) => {
      reject(error.code === 'EADDRINUSE' ? portTaken(port, variable) : error)
    })
    server.listen(port, host, () => server.close(() => resolve()))
  })
}

/** The in-process relays' ports: the bunker's NIP-46 and profile relay (#31), and the indexer (#62). */
export function relayPorts(): { relay: number, indexer: number } {
  return { relay: Number(process.env.E2E_RELAY_PORT || 7777), indexer: Number(process.env.E2E_INDEXER_PORT || 7778) }
}

/** The in-process relays' ports, checked before either starts, so a clash leaves nothing running. */
export async function ensureRelayPortsFree(): Promise<void> {
  const { relay, indexer } = relayPorts()
  await ensurePortFree(relay, 'E2E_RELAY_PORT')
  await ensurePortFree(indexer, 'E2E_INDEXER_PORT', '127.0.0.1')
}

/**
 * Starts the in-process relays and returns what stops them: the profile relay, which is also the
 * bunker's NIP-46 relay (#31) and so listens on every interface for the bunker container to reach,
 * and the indexer (#62). The bunker reports healthy only once it is connected to the first, so they
 * start before the stack and stop after it (#180).
 */
export async function startRelays(): Promise<() => Promise<void>> {
  const { relay, indexer } = relayPorts()
  const stopRelay = await startRelay(relay, '0.0.0.0')
  let stopIndexer: () => Promise<void>
  try {
    stopIndexer = await startRelay(indexer)
  } catch (error) {
    await stopRelay()
    throw error
  }
  return async () => {
    await stopRelay()
    await stopIndexer()
  }
}

/**
 * The error for a port in use: which variable moves this run off it, and what may hold it. The
 * console's port is held by a compose stack; the relay ports by another run's Playwright process
 * or a `test:e2e:stack` (#180).
 */
export function portTaken(port: number, variable: string): Error {
  const holder = variable === 'E2E_PORT'
    ? 'Another e2e stack (from another checkout) or one left from an earlier run may hold it. '
      + `Set ${variable} to a free port to run beside it, or stop the other stack: `
      + '`pnpm test:e2e:stack:down` in its checkout, or '
      + '`docker compose -p bancwr-e2e down --volumes --remove-orphans` for one started before #176.'
    : 'Another e2e run\'s Playwright process, or a running `pnpm test:e2e:stack`, may hold it. '
      + `Set ${variable} to a free port to run beside it, or wait for that run to finish or stop the stack.`
  return new Error(`Port ${port} is in use. ${holder}`)
}

/**
 * Brings the stack up. E2E_BUILD=0 reuses images already tagged bancwr-*:e2e-<run id>, as CI does
 * with E2E_RUN_ID=ci.
 * BUNKER_NSEC reaches only `bunker import-key`, through the environment; the running bunker never
 * sees it, and would stay locked if it did (#94).
 */
export function up(): void {
  if (!process.env.BUNKER_NSEC) {
    throw new Error('BUNKER_NSEC must be set; global-setup.ts generates one')
  }
  prepareKeyStorage()
  if (process.env.E2E_BUILD !== '0') {
    compose(['build'])
  }
  compose(['run', '--rm', '--no-deps', '-e', 'BUNKER_NSEC', 'bunker', 'import-key'])
  // A second identity beside the primary (#103), as an operator adds one: through the same
  // variable, so the key never appears in a command line.
  if (process.env.E2E_BRAND_NSEC) {
    const primary = process.env.BUNKER_NSEC
    process.env.BUNKER_NSEC = process.env.E2E_BRAND_NSEC
    try {
      compose(['run', '--rm', '--no-deps', '-e', 'BUNKER_NSEC', 'bunker', 'import-key', '--add', '--label', 'e2e brand'])
    } finally {
      process.env.BUNKER_NSEC = primary
    }
  }
  // The second bunker's primary (#151), through the same variable.
  if (process.env.E2E_ROOT_NSEC) {
    const primary = process.env.BUNKER_NSEC
    process.env.BUNKER_NSEC = process.env.E2E_ROOT_NSEC
    try {
      compose(['run', '--rm', '--no-deps', '-e', 'BUNKER_NSEC', 'bunker-root', 'import-key'])
    } finally {
      process.env.BUNKER_NSEC = primary
    }
  }
  compose(['up', '--detach', '--no-build'])
}

/**
 * A member's own key (#138), added once the owner is on the team, as an operator would: through
 * BUNKER_NSEC with `import-key --add --owner`, then a restart so the bunker loads it.
 */
export async function addOwnedKey(nsec: string, ownerNpub: string, adminNsec: string): Promise<void> {
  const primary = process.env.BUNKER_NSEC
  process.env.BUNKER_NSEC = nsec
  try {
    compose(['run', '--rm', '--no-deps', '-e', 'BUNKER_NSEC', 'bunker', 'import-key', '--add', '--label', 'e2e own key', '--owner', ownerNpub])
  } finally {
    process.env.BUNKER_NSEC = primary
  }
  compose(['restart', 'bunker'])
  await waitForStack(adminNsec)
}

/** Saves the containers' logs beside the test results, then removes the stack and its volumes. */
export function down(): void {
  // Before `logs`: compose.e2e.yaml needs the key storage's paths even to read the logs.
  keyStorage()
  try {
    const logs = compose(['logs', '--no-color'], { capture: true })
    const dir = join(here, '..', 'test-results')
    mkdirSync(dir, { recursive: true })
    writeFileSync(join(dir, 'compose.log'), logs)
  } catch (error) {
    console.error('Could not save the e2e stack logs:', error)
  }

  compose(['down', '--volumes', '--remove-orphans'])
  rmSync(keyStorage().dir, { recursive: true, force: true })
}

/**
 * Restarts the frontend container, as an upgrade or a host reboot would (#100), and waits until it
 * answers again. Only for a stack this run started: an external one (E2E_BASE_URL) is not ours.
 */
export async function restartFrontend(timeoutMs = 60_000): Promise<void> {
  compose(['restart', 'frontend'])
  const deadline = Date.now() + timeoutMs
  let last = 'no response'
  while (Date.now() < deadline) {
    try {
      const response = await fetch(`${baseUrl()}/api/auth/session`)
      if (response.status === 401) return
      last = `HTTP ${response.status}`
    } catch (error) {
      last = error instanceof Error ? error.message : String(error)
    }
    await new Promise(resolve => setTimeout(resolve, 500))
  }
  throw new Error(`The frontend did not answer after a restart within ${timeoutMs} ms (last: ${last}).`)
}

/**
 * Waits until an administrator can sign in and see the bunker healthy. That proves the whole path:
 * the Nuxt server, sign-in (which reaches the bunker as the service identity for its pubkey and the
 * vault lookup), the session, the signing proxy, and the bunker's guard.
 */
export async function waitForStack(adminNsec: string, timeoutMs = Number(process.env.E2E_READY_TIMEOUT || 120_000)) {
  const deadline = Date.now() + timeoutMs
  let last = 'no response'

  while (Date.now() < deadline) {
    try {
      const jar = cookieJarPost()
      const login = await signInAs(adminNsec, baseUrl(), jar.post)
      if (login.status === 200) {
        const response = await fetch(`${baseUrl()}/api/bunker/status`, { headers: { cookie: jar.cookie() } })
        const body = (await response.json()) as { status?: string }
        if (response.ok && body.status === 'healthy') {
          return
        }
        last = `status HTTP ${response.status} ${JSON.stringify(body.status)}`
      } else {
        last = `sign-in HTTP ${login.status} ${JSON.stringify(login.body)}`
      }
    } catch (error) {
      last = error instanceof Error ? error.message : String(error)
    }
    await new Promise(resolve => setTimeout(resolve, 1000))
  }

  throw new Error(`The stack was not ready at ${baseUrl()} after ${timeoutMs} ms (last: ${last}).`)
}
