// What the Approvals page reads out of a held event, beyond its text (#156): where a kind 27235
// (NIP-98 HTTP auth) event would log in, the npub of a `p` tag, and a date far from when the bunker
// received the request. All of it is for the approver to read: none of it changes what is signed.
import { npubEncode } from 'nostr-tools/nip19'

/** What a kind 27235 event authorises, or why that can't be read from its tags. */
export type HttpAuthTarget =
  | { method: string | null, origin: string, path: string, payload: string | null }
  | { problem: string }

/** A clock skew worth flagging: more than this from when the bunker received the request. */
export const SKEW_LIMIT_MS = 24 * 60 * 60 * 1000

function single(tags: string[][], name: string): string[] | undefined | 'several' {
  const found = tags.filter(tag => tag[0] === name)
  if (found.length > 1) return 'several'
  return found[0]
}

/**
 * The method, origin and path a kind 27235 event would authenticate (NIP-98), from its one `u` tag.
 * The origin comes from `URL`, so an internationalised host shows in punycode and a lookalike
 * domain can't pass for the one it imitates.
 */
export function httpAuthTarget(tags: string[][] | null | undefined): HttpAuthTarget {
  const u = single(tags ?? [], 'u')
  if (u === 'several') return { problem: 'It has more than one u tag, so it\'s not clear which site it logs in to.' }
  const value = u?.[1]
  if (!value) return { problem: 'It has no u tag, so it doesn\'t say which site it logs in to.' }
  let url: URL
  try {
    url = new URL(value)
  } catch {
    return { problem: 'Its u tag isn\'t a URL.' }
  }
  if (url.protocol !== 'https:' && url.protocol !== 'http:') {
    return { problem: 'Its u tag isn\'t an http or https URL.' }
  }
  const method = single(tags ?? [], 'method')
  const payload = single(tags ?? [], 'payload')
  return {
    method: method === 'several' ? null : method?.[1] ?? null,
    origin: url.origin,
    path: `${url.pathname}${url.search}`,
    payload: payload === 'several' ? null : payload?.[1] ?? null
  }
}

const HEX_PUBKEY = /^[0-9a-f]{64}$/

/** The npub of a `p` tag's pubkey, or null when the tag isn't a `p` tag with a hex pubkey. */
export function pTagNpub(tag: string[]): string | null {
  const value = tag[1]
  if (tag[0] !== 'p' || !value || !HEX_PUBKEY.test(value)) return null
  try {
    return npubEncode(value)
  } catch {
    return null
  }
}

/**
 * How far `created_at` (Unix seconds) is from `requestedAt` (ISO), in milliseconds, when that is more
 * than 24 hours: negative for a date in the past, positive for one in the future. Null otherwise.
 */
export function clockSkew(createdAt: number | null, requestedAt: string): number | null {
  if (createdAt === null) return null
  const received = Date.parse(requestedAt)
  if (Number.isNaN(received)) return null
  const skew = createdAt * 1000 - received
  return Math.abs(skew) > SKEW_LIMIT_MS ? skew : null
}

/** "3 days before", "5 hours after": a skew as the flag says it. */
export function describeSkew(skew: number): string {
  const hours = Math.round(Math.abs(skew) / (60 * 60 * 1000))
  const amount = hours >= 48 ? `${Math.round(hours / 24)} days` : `${hours} hours`
  return `${amount} ${skew < 0 ? 'before' : 'after'}`
}

/** Content longer than this is cut on the Approvals page until the approver asks to see it all. */
export const PREVIEW_CHARACTERS = 2000
export const PREVIEW_LINES = 30

/**
 * The start of `text` to show before **Show all**: at most `PREVIEW_CHARACTERS` characters and
 * `PREVIEW_LINES` lines, never splitting a character. `cut` is how many characters are left out.
 */
export function preview(text: string): { shown: string, cut: number } {
  const chars = Array.from(text)
  let end = Math.min(chars.length, PREVIEW_CHARACTERS)
  let lines = 1
  for (let i = 0; i < end; i++) {
    if (chars[i] === '\n' && ++lines > PREVIEW_LINES) {
      end = i
      break
    }
  }
  return { shown: chars.slice(0, end).join(''), cut: chars.length - end }
}
