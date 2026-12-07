// Hidden and direction-changing characters on the Approvals page (#156).
import { describe, it, expect } from 'vitest'
import { codePointLabel, countHidden, revealHidden } from '~/utils/hidden-characters'

const markers = (text: string) => revealHidden(text).flatMap(segment => 'codePoint' in segment ? [segment.label] : [])

describe('revealHidden', () => {
  it('gives ordinary text back as one run', () => {
    expect(revealHidden('Launch today, 10:00 ✅')).toEqual([{ text: 'Launch today, 10:00 ✅' }])
    expect(revealHidden('')).toEqual([{ text: '' }])
  })

  it('marks each direction control, with its name', () => {
    expect(revealHidden('pay ‮gnp.exe')).toEqual([
      { text: 'pay ' },
      { codePoint: 0x202E, label: 'U+202E', name: 'right-to-left override' },
      { text: 'gnp.exe' }
    ])
    for (const cp of [0x061C, 0x200E, 0x200F, 0x202A, 0x202B, 0x202C, 0x202D, 0x2066, 0x2067, 0x2068, 0x2069]) {
      expect(markers(`a${String.fromCodePoint(cp)}b`)).toEqual([codePointLabel(cp)])
    }
  })

  it('marks zero-width and other invisible characters', () => {
    for (const cp of [0x00AD, 0x200B, 0x200C, 0x2060, 0x2061, 0x2062, 0x2063, 0x2064, 0xFEFF]) {
      expect(markers(`a${String.fromCodePoint(cp)}b`)).toEqual([codePointLabel(cp)])
    }
  })

  it('marks tag characters, which can carry hidden text', () => {
    const hidden = Array.from('hi', c => String.fromCodePoint(0xE0000 + c.codePointAt(0)!)).join('')
    expect(markers(`ok${hidden}`)).toEqual(['U+E0068', 'U+E0069'])
    expect(revealHidden(String.fromCodePoint(0xE0001))[0]).toMatchObject({ name: 'tag character' })
  })

  it('leaves a joiner inside an emoji alone, and marks one anywhere else', () => {
    for (const emoji of ['👨‍👩‍👧', '🧑🏽‍💻', '❤️‍🔥', '🏳️‍🌈']) {
      expect(revealHidden(emoji)).toEqual([{ text: emoji }])
    }
    expect(markers('pay‍pal')).toEqual(['U+200D'])
    expect(markers('👨‍')).toEqual(['U+200D'])
    expect(markers('‍👨')).toEqual(['U+200D'])
  })

  it('does not mark variation selectors, which emoji need', () => {
    expect(revealHidden('☺️ ✔︎')).toEqual([{ text: '☺️ ✔︎' }])
  })

  it('keeps every character, so the text rebuilt from the segments is the text given', () => {
    const text = 'a‮b​👨‍👩‍👧c'
    const rebuilt = revealHidden(text).map(segment => 'codePoint' in segment ? String.fromCodePoint(segment.codePoint) : segment.text).join('')
    expect(rebuilt).toBe(text)
  })
})

describe('countHidden', () => {
  it('counts the markers, and nothing for empty or missing text', () => {
    expect(countHidden('a‮b​c​')).toBe(3)
    expect(countHidden('plain')).toBe(0)
    expect(countHidden(null)).toBe(0)
    expect(countHidden(undefined)).toBe(0)
  })
})
