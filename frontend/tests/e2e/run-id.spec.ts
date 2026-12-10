// @vitest-environment node
// The e2e harness's run id (#176), which keeps two checkouts' runs apart.
import { mkdirSync, mkdtempSync, rmSync, symlinkSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { describe, expect, it } from 'vitest'
import { idForPath, projectName, runId } from '../../e2e/run-id'

describe('the e2e run id (#176)', () => {
  it('is the same for one checkout and differs between two', () => {
    expect(runId({}, '/work/bancwr/source')).toBe(runId({}, '/work/bancwr/source'))
    expect(runId({}, '/work/bancwr/source')).not.toBe(runId({}, '/work/bancwr/source-issue-176'))
    expect(idForPath('/work/bancwr/source')).toMatch(/^[0-9a-f]{8}$/)
  })

  it('is the same for a checkout reached through a symlink, since it hashes the real path', () => {
    const root = mkdtempSync(join(tmpdir(), 'run-id-'))
    try {
      const checkout = join(root, 'source')
      const link = join(root, 'link')
      mkdirSync(checkout)
      symlinkSync(checkout, link)
      expect(idForPath(link)).toBe(idForPath(checkout))
    } finally {
      rmSync(root, { recursive: true, force: true })
    }
  })

  it('is E2E_RUN_ID when that is set, and is written back for compose and the workers', () => {
    const env: NodeJS.ProcessEnv = { E2E_RUN_ID: 'ci' }
    expect(runId(env, '/work/bancwr/source')).toBe('ci')

    const derived: NodeJS.ProcessEnv = {}
    const id = runId(derived, '/work/bancwr/source')
    expect(derived.E2E_RUN_ID).toBe(id)
  })

  it('treats an empty E2E_RUN_ID as unset', () => {
    expect(runId({ E2E_RUN_ID: '' }, '/work/bancwr/source')).toBe(idForPath('/work/bancwr/source'))
  })

  it('refuses an E2E_RUN_ID that is not a valid project name and image tag', () => {
    for (const bad of ['CI', 'a/b', '-ci', 'has space', 'x'.repeat(33)]) {
      expect(() => runId({ E2E_RUN_ID: bad }, '/work/bancwr/source')).toThrow(/E2E_RUN_ID must be/)
    }
    expect(runId({ E2E_RUN_ID: 'x'.repeat(32) }, '/work/bancwr/source')).toBe('x'.repeat(32))
  })

  it('names the project after the run id and the console port, so one checkout\'s two stacks stay apart', () => {
    expect(projectName({ E2E_RUN_ID: 'ci' })).toBe('bancwr-e2e-ci-3100')
    expect(projectName({ E2E_RUN_ID: 'ci', E2E_PORT: '3200' })).toBe('bancwr-e2e-ci-3200')

    const id = idForPath('/work/bancwr/source')
    expect(projectName({}, '/work/bancwr/source')).toBe(`bancwr-e2e-${id}-3100`)
  })
})
