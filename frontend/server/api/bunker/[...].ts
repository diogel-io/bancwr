// /api/bunker/*: the proxy to the default bunker, the first in NUXT_BUNKERS or the one at
// NUXT_API_BASE (#11, #25, #151). The shared proxy (server/utils/bunker-proxy.ts) checks the body,
// the session and the target, and signs the request with that bunker's own secret. Imported rather
// than left to Nitro's auto-import, so our own symbols stay checkable.
import { proxyToBunker } from '../../utils/bunker-proxy'
import { defaultBunker } from '../../utils/bunkers'

export default defineEventHandler(async (event) => {
  // The request's own path and query, forwarded as they arrived: the signature covers this exact
  // string, and the bunker checks it against what it receives.
  const { pathname, search } = getRequestURL(event)
  return await proxyToBunker(event, defaultBunker(useRuntimeConfig(event)), `${pathname}${search}`)
})
