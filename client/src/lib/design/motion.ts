// Shared durations/easings plus reduced-motion plumbing. JS springs must check
// the same preference CSS does.

export const durations = {
  fast: 120,
  base: 180,
  slow: 240,
  slower: 320,
  ambient: 500
} as const;

export const easing = 'cubic-bezier(0.22, 1, 0.36, 1)';

export function prefersReducedMotion(): boolean {
  if (typeof window === 'undefined' || !window.matchMedia) return false;
  return window.matchMedia('(prefers-reduced-motion: reduce)').matches;
}

export function observeReducedMotion(callback: (reduced: boolean) => void): () => void {
  if (typeof window === 'undefined' || !window.matchMedia) return () => {};
  const query = window.matchMedia('(prefers-reduced-motion: reduce)');
  const handler = (event: MediaQueryListEvent) => callback(event.matches);
  query.addEventListener('change', handler);
  callback(query.matches);
  return () => query.removeEventListener('change', handler);
}
