import { prefersReducedMotion } from '$lib/design/motion';
import type { Preferences } from '$lib/api/types';

export type ThemeMode = 'system' | 'light' | 'dark';
export type MotionMode = 'full' | 'reduced' | 'system';

/** Local UI state and appearance preferences (persisted by the Rust core). */
class UIStore {
  theme = $state<ThemeMode>('system');
  motion = $state<MotionMode>('system');
  density = $state<'comfortable' | 'compact'>('comfortable');
  scrobble = $state(true);
  systemReduced = $state(false);
  systemDark = $state(true);
  sidebarOpen = $state(true);
  mobileNav = $state(false);
  mobile = $state(false);
  nowPlayingOpen = $state(false);
  queueOpen = $state(false);
  lyricsOpen = $state(false);
  activityOpen = $state(false);
  commandOpen = $state(false);
  ready = $state(false);

  get reducedMotion(): boolean {
    return this.motion === 'reduced' || (this.motion === 'system' && this.systemReduced);
  }

  get resolvedTheme(): 'light' | 'dark' {
    if (this.theme === 'system') return this.systemDark ? 'dark' : 'light';
    return this.theme;
  }

  applyPrefs(prefs: Preferences): void {
    this.theme = prefs.theme;
    this.motion = prefs.motion;
    this.density = prefs.density;
    this.scrobble = prefs.scrobble;
    this.applyDocument();
  }

  applyDocument(): void {
    if (typeof document === 'undefined') return;
    const root = document.documentElement;
    root.classList.toggle('dark', this.resolvedTheme === 'dark');
    root.classList.toggle('light', this.resolvedTheme === 'light');
    root.dataset.motion = this.reducedMotion ? 'reduced' : 'full';
    root.dataset.density = this.density;
    this.ready = true;
  }

  setTheme(theme: ThemeMode): void {
    this.theme = theme;
    this.applyDocument();
  }

  setMotion(motion: MotionMode): void {
    this.motion = motion;
    this.applyDocument();
  }

  setDensity(density: 'comfortable' | 'compact'): void {
    this.density = density;
    this.applyDocument();
  }

  detectSystem(): void {
    if (typeof window === 'undefined' || !window.matchMedia) return;
    const dark = window.matchMedia('(prefers-color-scheme: dark)').matches;
    this.systemDark = dark;
    this.systemReduced = prefersReducedMotion();
    if (this.theme === 'system' || this.motion === 'system') this.applyDocument();
  }

  watchSystem(): () => void {
    if (typeof window === 'undefined' || !window.matchMedia) return () => {};
    const themeQuery = window.matchMedia('(prefers-color-scheme: dark)');
    const motionQuery = window.matchMedia('(prefers-reduced-motion: reduce)');
    const onTheme = (event: MediaQueryListEvent) => {
      this.systemDark = event.matches;
      if (this.theme === 'system') this.applyDocument();
    };
    const onMotion = (event: MediaQueryListEvent) => {
      this.systemReduced = event.matches;
      if (this.motion === 'system') this.applyDocument();
    };
    themeQuery.addEventListener('change', onTheme);
    motionQuery.addEventListener('change', onMotion);
    this.systemDark = themeQuery.matches;
    this.systemReduced = motionQuery.matches;
    this.applyDocument();
    return () => {
      themeQuery.removeEventListener('change', onTheme);
      motionQuery.removeEventListener('change', onMotion);
    };
  }
}

export const ui = new UIStore();
