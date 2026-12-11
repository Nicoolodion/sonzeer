import { describe, expect, it } from 'vitest';
import { activeLineIndex, parseLrc, parsePlain } from './lyrics';

describe('parseLrc', () => {
  it('parses timestamps, multiple timestamps per line, offset and metadata', () => {
    const lrc = [
      '[ti:Song]',
      '[ar:Artist]',
      '[offset:500]',
      '[00:12.50][00:20]Chorus',
      '[00:05.00]First line',
      '[00:10.00]   ',
      ''
    ].join('\n');

    expect(parseLrc(lrc)).toEqual([
      { timeMs: 5_500, text: 'First line' },
      { timeMs: 13_000, text: 'Chorus' },
      { timeMs: 20_500, text: 'Chorus' }
    ]);
  });

  it('sorts out-of-order lines and handles negative offsets', () => {
    const lrc = ['[offset:-200]', '[00:02.00]Second', '[00:01.00]First'].join('\r\n');
    expect(parseLrc(lrc)).toEqual([
      { timeMs: 800, text: 'First' },
      { timeMs: 1_800, text: 'Second' }
    ]);
  });

  it('keeps lines without timestamps (metadata) out', () => {
    expect(parseLrc('just a plain sentence\n[00:00.00]Hello')).toEqual([
      { timeMs: 0, text: 'Hello' }
    ]);
  });

  it('returns an empty list for empty input', () => {
    expect(parseLrc(null)).toEqual([]);
    expect(parseLrc('')).toEqual([]);
  });
});

describe('parsePlain', () => {
  it('preserves interior blank lines and trims the edges', () => {
    expect(parsePlain('\nfirst\n\nsecond  \n\n')).toEqual(['first', '', 'second']);
  });

  it('returns an empty list for empty input', () => {
    expect(parsePlain(null)).toEqual([]);
  });
});

describe('activeLineIndex', () => {
  const lines = [
    { timeMs: 0, text: 'a' },
    { timeMs: 10_000, text: 'b' },
    { timeMs: 20_000, text: 'c' }
  ];

  it('finds the last line at or before the position', () => {
    expect(activeLineIndex(lines, 0)).toBe(0);
    expect(activeLineIndex(lines, 9_999)).toBe(0);
    expect(activeLineIndex(lines, 10_000)).toBe(1);
    expect(activeLineIndex(lines, 15_000)).toBe(1);
    expect(activeLineIndex(lines, 99_000)).toBe(2);
  });

  it('returns -1 before the first line or with no lines', () => {
    expect(activeLineIndex(lines, -1)).toBe(-1);
    expect(activeLineIndex([], 10_000)).toBe(-1);
  });
});
