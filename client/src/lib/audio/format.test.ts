import { describe, expect, it } from 'vitest';
import {
  formatBitDepth,
  formatBitrate,
  formatBytes,
  formatCodec,
  formatDuration,
  formatLongDuration,
  formatSampleRate,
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

describe('audio technical formats', () => {
  it('formats bitrate, sample rate and bit depth', () => {
    expect(formatBitrate(320_000)).toBe('320 kbps');
    expect(formatBitrate(1_411_200)).toBe('1411 kbps');
    expect(formatBitrate(null)).toBe('—');
    expect(formatSampleRate(44_100)).toBe('44.1 kHz');
    expect(formatSampleRate(48_000)).toBe('48 kHz');
    expect(formatSampleRate(null)).toBe('—');
    expect(formatBitDepth(24)).toBe('24-bit');
    expect(formatBitDepth(null)).toBe('—');
    expect(formatCodec('flac')).toBe('FLAC');
    expect(formatCodec(null)).toBe('—');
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
