// Characters that change how text looks without showing themselves (#156): direction controls such
// as a right-to-left override, zero-width characters and the tag characters that can carry hidden
// ASCII. On the Approvals page each one is shown as a marker, so what an approver reads is what the
// bunker would sign. The text itself is never changed: the bunker signs it as the app sent it.

/** A run of text to show as it is, or a character to show as a marker. */
export type Segment =
  | { text: string }
  | { codePoint: number, label: string, name: string }

const NAMES: Record<number, string> = {
  0x00AD: 'soft hyphen',
  0x061C: 'Arabic letter mark',
  0x200B: 'zero-width space',
  0x200C: 'zero-width non-joiner',
  0x200D: 'zero-width joiner',
  0x200E: 'left-to-right mark',
  0x200F: 'right-to-left mark',
  0x202A: 'left-to-right embedding',
  0x202B: 'right-to-left embedding',
  0x202C: 'pop directional formatting',
  0x202D: 'left-to-right override',
  0x202E: 'right-to-left override',
  0x2060: 'word joiner',
  0x2061: 'invisible function application',
  0x2062: 'invisible times',
  0x2063: 'invisible separator',
  0x2064: 'invisible plus',
  0x2066: 'left-to-right isolate',
  0x2067: 'right-to-left isolate',
  0x2068: 'first strong isolate',
  0x2069: 'pop directional isolate',
  0xFEFF: 'zero-width no-break space'
}

const ZWJ = 0x200D
const EMOJI = /\p{Extended_Pictographic}/u
const VARIATION_SELECTOR = 0xFE0F

/** A variation selector or a skin tone, which may end an emoji before a joiner. */
function endsEmoji(cp: number | undefined): boolean {
  return cp === VARIATION_SELECTOR || (cp !== undefined && cp >= 0x1F3FB && cp <= 0x1F3FF)
}

/** Whether a code point is one the Approvals page shows as a marker, ignoring where it is. */
function isHiddenCodePoint(cp: number): boolean {
  return cp in NAMES || (cp >= 0xE0000 && cp <= 0xE007F)
}

function nameOf(cp: number): string {
  return NAMES[cp] ?? 'tag character'
}

/** `U+202E`, `U+E0041`: how a marker reads. */
export function codePointLabel(cp: number): string {
  return `U+${cp.toString(16).toUpperCase().padStart(4, '0')}`
}

/**
 * A zero-width joiner between two emoji is part of one emoji (a family, a profession), so it is
 * left alone; anywhere else it is marked. An emoji may end with a variation selector or a skin
 * tone before the joiner.
 */
function joinsEmoji(chars: string[], i: number): boolean {
  let before = i - 1
  while (before >= 0 && endsEmoji(chars[before]!.codePointAt(0))) before--
  const after = chars[i + 1]
  return before >= 0 && EMOJI.test(chars[before]!) && after !== undefined && EMOJI.test(after)
}

/** Splits `text` into runs to show as they are and characters to show as markers. */
export function revealHidden(text: string): Segment[] {
  const chars = Array.from(text)
  const segments: Segment[] = []
  let run = ''
  chars.forEach((char, i) => {
    const cp = char.codePointAt(0)!
    if (!isHiddenCodePoint(cp) || (cp === ZWJ && joinsEmoji(chars, i))) {
      run += char
      return
    }
    if (run) segments.push({ text: run })
    run = ''
    segments.push({ codePoint: cp, label: codePointLabel(cp), name: nameOf(cp) })
  })
  if (run || segments.length === 0) segments.push({ text: run })
  return segments
}

/** How many characters in `text` would be shown as markers. */
export function countHidden(text: string | null | undefined): number {
  if (!text) return 0
  return revealHidden(text).filter(segment => 'codePoint' in segment).length
}
