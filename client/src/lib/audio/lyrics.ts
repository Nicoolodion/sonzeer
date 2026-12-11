// LRC parsing kept in a pure module so the player panel never parses lyrics
// inside a render or position-update loop.

export interface LyricLine {
  timeMs: number;
  text: string;
}

const TIMESTAMP = /\[(\d{1,3}):(\d{1,2})(?:[.:](\d{1,3}))?\]/g;
const OFFSET = /\[offset:\s*([+-]?\d+)\s*\]/i;
const TAG = /\[[^\]]*\]/g;

/** Convert an LRC fraction (`.x`, `.xx`, `.xxx`) to milliseconds. */
function fractionMs(fraction: string | undefined): number {
  if (!fraction) return 0;
  if (fraction.length === 1) return Number(fraction) * 100;
  if (fraction.length === 2) return Number(fraction) * 10;
  return Number(fraction.slice(0, 3));
}

/**
 * Parse LRC into sorted, non-empty lines. Supports `[mm:ss]`, `[mm:ss.xx]`,
 * `[mm:ss.xxx]`, several timestamps on one line, and a global `[offset:ms]`.
 * Metadata tags and blank lyric lines (instrumental gaps) are dropped.
 */
export function parseLrc(lrc: string | null | undefined): LyricLine[] {
  if (!lrc) return [];

  const offsetMatch = OFFSET.exec(lrc);
  const offsetValue = offsetMatch ? Number(offsetMatch[1]) : 0;
  const offset = Number.isFinite(offsetValue) ? offsetValue : 0;

  const lines: LyricLine[] = [];
  for (const raw of lrc.split(/\r?\n/)) {
    const line = raw.trim();
    if (!line) continue;

    const times: number[] = [];
    TIMESTAMP.lastIndex = 0;
    let match: RegExpExecArray | null;
    while ((match = TIMESTAMP.exec(line)) !== null) {
      const timeMs =
        Number(match[1]) * 60_000 + Number(match[2]) * 1_000 + fractionMs(match[3]) + offset;
      times.push(Math.max(0, timeMs));
    }
    if (times.length === 0) continue;

    const text = line.replace(TAG, '').trim();
    if (!text) continue;

    for (const timeMs of times) lines.push({ timeMs, text });
  }

  lines.sort((a, b) => a.timeMs - b.timeMs);
  return lines;
}

/**
 * Normalize plain lyrics into display lines while preserving interior blank
 * lines as stanza breaks. Leading/trailing blank lines are removed.
 */
export function parsePlain(plain: string | null | undefined): string[] {
  if (!plain) return [];
  const lines = plain
    .replace(/\r\n?/g, '\n')
    .split('\n')
    .map((line) => line.trimEnd());
  while (lines.length > 0 && lines[0].trim() === '') lines.shift();
  while (lines.length > 0 && lines[lines.length - 1].trim() === '') lines.pop();
  return lines;
}

/** Index of the last line whose timestamp is at or before `positionMs`. */
export function activeLineIndex(lines: LyricLine[], positionMs: number): number {
  if (lines.length === 0) return -1;
  let low = 0;
  let high = lines.length - 1;
  let active = -1;
  while (low <= high) {
    const mid = (low + high) >> 1;
    if (lines[mid].timeMs <= positionMs) {
      active = mid;
      low = mid + 1;
    } else {
      high = mid - 1;
    }
  }
  return active;
}
