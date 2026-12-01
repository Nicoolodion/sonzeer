// Runtime accent application. The Rust cover cache extracts the palette; this
// only writes it to CSS variables so a cover change crossfades.

export interface Accent {
  accent: string;
  accent_muted?: string;
  surface_tint?: string;
}

let current: Accent | null = null;

export function applyAccent(accent: Accent | null): void {
  if (typeof document === 'undefined') return;
  const root = document.documentElement;
  if (!accent) {
    resetAccent();
    return;
  }
  current = accent;
  root.style.setProperty('--accent', accent.accent);
  if (accent.accent_muted) root.style.setProperty('--accent-muted', accent.accent_muted);
  if (accent.accent_muted)
    root.style.setProperty('--accent-strong', mix(accent.accent, '#ffffff', 0.18));
  root.style.setProperty('--accent-soft', toSoft(accent.accent));
  if (accent.surface_tint) root.style.setProperty('--ambient-tint', accent.surface_tint);
}

export function resetAccent(): void {
  if (typeof document === 'undefined') return;
  const root = document.documentElement;
  current = null;
  for (const token of [
    '--accent',
    '--accent-strong',
    '--accent-soft',
    '--accent-muted',
    '--ambient-tint'
  ]) {
    root.style.removeProperty(token);
  }
}

export function currentAccent(): Accent | null {
  return current;
}

export function toSoft(hex: string, alpha = 0.16): string {
  const rgb = parseHex(hex);
  if (!rgb) return 'rgb(200 169 106 / 0.16)';
  return `rgb(${rgb.r} ${rgb.g} ${rgb.b} / ${alpha})`;
}

export function mix(a: string, b: string, amount: number): string {
  const first = parseHex(a);
  const second = parseHex(b);
  if (!first || !second) return a;
  const lerp = (x: number, y: number) => Math.round(x * (1 - amount) + y * amount);
  return hex(lerp(first.r, second.r), lerp(first.g, second.g), lerp(first.b, second.b));
}

function parseHex(value: string): { r: number; g: number; b: number } | null {
  const match = /^#?([0-9a-f]{6})$/i.exec(value.trim());
  if (!match) return null;
  const n = Number.parseInt(match[1], 16);
  return { r: (n >> 16) & 255, g: (n >> 8) & 255, b: n & 255 };
}

function hex(r: number, g: number, b: number): string {
  return `#${[r, g, b].map((v) => v.toString(16).padStart(2, '0')).join('')}`;
}
