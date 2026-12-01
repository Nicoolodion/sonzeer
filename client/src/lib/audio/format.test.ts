import { describe, expect, it } from 'vitest';
import {
  formatBytes,
  formatDuration,
  formatLongDuration,
  qualityLabel,
  relativeTime
} from './format';

describe('formatDuration', () => {
  it('formats under an hour', () => {
    expect(formatDuration(0)).toBe('—');
    expect(formatDuration(59_000)).toBe('0:59');
    expect(formatDuration(190_200)).toBe('3:10');
  });

  it('formats hours', () => {
    expect(formatDuration(3_723_000)).toBe('1:02:03');
  });
});

describe('formatLongDuration', () => {
  it('uses minutes and hours', () => {
    expect(formatLongDuration(0)).toBe('');
    expect(formatLongDuration(42 * 60_000)).toBe('42 min');
    expect(formatLongDuration(90 * 60_000)).toBe('1 hr 30 min');
    expect(formatLongDuration(120 * 60_000)).toBe('2 hr');
  });
});

describe('formatBytes', () => {
  it('scales units', () => {
    expect(formatBytes(0)).toBe('0 B');
    expect(formatBytes(1024)).toBe('1.0 KB');
    expect(formatBytes(1.5 * 1024 * 1024)).toBe('1.5 MB');
  });
});

describe('qualityLabel', () => {
  it('maps tiers', () => {
    expect(qualityLabel('hires_lossless')).toBe('Hi-Res');
    expect(qualityLabel('cd_lossless')).toBe('Lossless');
    expect(qualityLabel(null)).toBe('');
  });
});

describe('relativeTime', () => {
  it('handles recent values and junk', () => {
    expect(relativeTime(null)).toBe('');
    expect(relativeTime('not a date')).toBe('');
    const justNow = new Date(Date.now() - 5_000).toISOString();
    expect(relativeTime(justNow)).toBe('just now');
  });
});
