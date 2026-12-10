// The e2e run's id (#176): what keeps two checkouts' runs on one machine apart. It names the
// images (`bancwr-backend:e2e-<id>`, `bancwr-frontend:e2e-<id>`), and with the console port it names
// the compose project and the throwaway key storage (`bancwr-e2e-<id>-<port>`), so one checkout's
// stacks on two ports (a `test:e2e:stack` and a test run, say) stay apart too.
// It imports only Node built-ins, so the unit tests can load it.
import { createHash } from 'node:crypto'
import { realpathSync } from 'node:fs'
import { dirname, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

/** The checkout this harness belongs to: the repository root, two levels above `frontend/e2e`. */
const checkout = resolve(dirname(fileURLToPath(import.meta.url)), '..', '..')

/** Lowercase letters, digits, `_` and `-`, starting with a letter or digit: valid as both a
 * compose project name and an image tag. */
const VALID = /^[a-z0-9][a-z0-9_-]{0,31}$/

/** The console's host port when `E2E_PORT` is unset. */
export const DEFAULT_PORT = '3100'

/** The first 8 hex characters of the SHA-256 of a checkout's real path. */
export function idForPath(path: string): string {
  let real = path
  try {
    real = realpathSync(path)
  } catch {
    // A path that does not exist (the unit tests) is hashed as given.
  }
  return createHash('sha256').update(real).digest('hex').slice(0, 8)
}

/**
 * The run id: `E2E_RUN_ID` when set, otherwise a hash of this checkout's path, so the same checkout
 * always gets the same id (`test:e2e:stack:down` finds what `test:e2e:stack` started) and two
 * checkouts never share one. Sets `E2E_RUN_ID`, which compose.e2e.yaml reads and the Playwright
 * workers inherit.
 */
export function runId(env: NodeJS.ProcessEnv = process.env, path = checkout): string {
  // `||`: an exported but empty E2E_RUN_ID means unset.
  const id = env.E2E_RUN_ID || idForPath(path)
  if (!VALID.test(id)) {
    throw new Error(
      `E2E_RUN_ID must be 1 to 32 lowercase letters, digits, "_" or "-", starting with a letter or digit; got ${JSON.stringify(id)}.`
    )
  }
  env.E2E_RUN_ID = id
  return id
}

/**
 * The compose project this run's stack is, which also names its key storage directory:
 * `bancwr-e2e-<id>-<port>`. The port keeps two stacks of one checkout apart.
 */
export function projectName(env: NodeJS.ProcessEnv = process.env, path = checkout): string {
  return `bancwr-e2e-${runId(env, path)}-${env.E2E_PORT || DEFAULT_PORT}`
}
