export function formatDuration(ms: number | null | undefined): string {
  if (!ms || ms <= 0) return '—';
  const total = Math.round(ms / 1000);
  const hours = Math.floor(total / 3600);
  const minutes = Math.floor((total % 3600) / 60);
  const seconds = total % 60;
  if (hours > 0)
    return `${hours}:${String(minutes).padStart(2, '0')}:${String(seconds).padStart(2, '0')}`;
  return `${minutes}:${String(seconds).padStart(2, '0')}`;
}

export function formatLongDuration(ms: number | null | undefined): string {
  if (!ms || ms <= 0) return '';
  const minutes = Math.round(ms / 60_000);
  if (minutes < 60) return `${minutes} min`;
  const hours = Math.floor(minutes / 60);
  const rest = minutes % 60;
  return rest ? `${hours} hr ${rest} min` : `${hours} hr`;
}

export function formatBytes(bytes: number): string {
  if (!bytes) return '0 B';
  const units = ['B', 'KB', 'MB', 'GB', 'TB'];
  const index = Math.min(units.length - 1, Math.floor(Math.log(bytes) / Math.log(1024)));
  return `${(bytes / 1024 ** index).toFixed(index === 0 ? 0 : 1)} ${units[index]}`;
}

export function formatBitrate(bps: number | null | undefined): string {
  if (!bps || bps <= 0) return '—';
  return `${Math.round(bps / 1000)} kbps`;
}

export function formatSampleRate(hz: number | null | undefined): string {
  if (!hz || hz <= 0) return '—';
  const khz = hz / 1000;
  return `${Number.isInteger(khz) ? khz : khz.toFixed(1)} kHz`;
}

export function formatBitDepth(bits: number | null | undefined): string {
  return bits && bits > 0 ? `${bits}-bit` : '—';
}

export function formatCodec(codec: string | null | undefined): string {
  return codec ? codec.toUpperCase() : '—';
}

export function relativeTimeMs(ms: number | null | undefined): string {
  if (!ms) return '';
  return relativeTime(new Date(ms).toISOString());
}

export function relativeTime(iso: string | null | undefined): string {
  if (!iso) return '';
  const then = new Date(iso).getTime();
  if (Number.isNaN(then)) return '';
  const diff = Date.now() - then;
  const minutes = Math.round(diff / 60_000);
  if (minutes < 1) return 'just now';
  if (minutes < 60) return `${minutes}m ago`;
  const hours = Math.round(minutes / 60);
  if (hours < 24) return `${hours}h ago`;
  const days = Math.round(hours / 24);
  if (days < 30) return `${days}d ago`;
  return new Date(iso).toLocaleDateString();
}

export function qualityLabel(quality: string | null | undefined): string {
  switch (quality) {
    case 'hires_lossless':
      return 'Hi-Res';
    case 'cd_lossless':
      return 'Lossless';
    case 'transcoded':
      return 'Transcoded';
    case 'lossy':
      return 'Lossy';
    default:
      return quality ?? '';
  }
}
