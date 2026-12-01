// Token names shared with app.css. Keeping them here lets components and the
// palette code refer to the same vocabulary.

export const surfaces = ['--bg', '--surface-1', '--surface-2', '--surface-3'] as const;
export const textTokens = ['--text', '--text-muted', '--text-faint'] as const;
export const lineTokens = ['--border', '--border-strong'] as const;
export const accentTokens = [
  '--accent',
  '--accent-strong',
  '--accent-contrast',
  '--accent-soft'
] as const;
export const semanticTokens = ['--success', '--warning', '--danger', '--info'] as const;

export const radii = { sm: 8, md: 12, lg: 16, xl: 24 } as const;
export const spacing = [0, 4, 8, 12, 16, 20, 24, 32, 40, 56, 72] as const;

export const FALLBACK_ACCENT = '#c8a96a';
