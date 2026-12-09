// @vitest-environment node
// The e2e harness's run id (#176), which keeps two checkouts' runs apart.
import { describe, expect, it } from 'vitest'
import { idForPath, projectName, runId } from '../../e2e/run-id'

describe('the e2e run id (#176)', () => {
  it('is the same for one checkout and differs between two', () => {
    expect(runId({}, '/work/bancwr/source')).toBe(runId({}, '/work/bancwr/source'))
    expect(runId({}, '/work/bancwr/source')).not.toBe(runId({}, '/work/bancwr/source-issue-176'))
    expect(idForPath('/work/bancwr/source')).toMatch(/^[0-9a-f]{8}$/)
  })

  it('is E2E_RUN_ID when that is set, and is written back for compose and the workers', () => {
    const env: NodeJS.ProcessEnv = { E2E_RUN_ID: 'ci' }
    expect(runId(env, '/work/bancwr/source')).toBe('ci')
    expect(projectName(env)).toBe('bancwr-e2e-ci')

    const derived: NodeJS.ProcessEnv = {}
    const id = runId(derived, '/work/bancwr/source')
    expect(derived.E2E_RUN_ID).toBe(id)
  })

  it('refuses an E2E_RUN_ID that is not a valid project name and image tag', () => {
    for (const bad of ['', 'CI', 'a/b', '-ci', 'has space', 'x'.repeat(33)]) {
      expect(() => runId({ E2E_RUN_ID: bad }, '/work/bancwr/source')).toThrow(/E2E_RUN_ID must be/)
    }
    expect(runId({ E2E_RUN_ID: 'x'.repeat(32) }, '/work/bancwr/source')).toBe('x'.repeat(32))
  })
})
