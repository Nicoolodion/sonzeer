/** Online/offline plus SSE and maintenance status. */
class ConnectivityStore {
  online = $state(typeof navigator === 'undefined' ? true : navigator.onLine);
  sse = $state(false);
  maintenance = $state(false);

  get degraded(): boolean {
    return !this.online || !this.sse;
  }

  watch(): () => void {
    if (typeof window === 'undefined') return () => {};
    const up = () => (this.online = true);
    const down = () => (this.online = false);
    window.addEventListener('online', up);
    window.addEventListener('offline', down);
    return () => {
      window.removeEventListener('online', up);
      window.removeEventListener('offline', down);
    };
  }
}

export const connectivity = new ConnectivityStore();
