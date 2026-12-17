// Design notes: src/DESIGN-NOTES.md § lib/format.ts
const MINUTE = 60_000;
const HOUR = 3_600_000;
const DAY = 86_400_000;

export function formatHost(url: string): string {
  try {
    const parsed = new URL(url);
    if (parsed.protocol !== 'http:' && parsed.protocol !== 'https:') return '';
    return parsed.hostname.replace(/^www\./, '');
  } catch {
    return '';
  }
}

function isSameDay(a: Date, b: Date): boolean {
  return (
    a.getFullYear() === b.getFullYear() &&
    a.getMonth() === b.getMonth() &&
    a.getDate() === b.getDate()
  );
}

function startOfDay(date: Date): number {
  return new Date(date.getFullYear(), date.getMonth(), date.getDate()).getTime();
}

const clockTime = (d: Date): string =>
  `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`;

export function formatRelativeTime(timestamp: number, now: number = Date.now()): string {
  if (!Number.isFinite(timestamp)) return '';
  const then = new Date(timestamp);
  const today = new Date(now);
  const diff = now - timestamp;

  if (diff >= 0 && diff < MINUTE) return 'just now';
  if (diff > 0 && diff < HOUR) return `${Math.floor(diff / MINUTE)} min ago`;
  if (diff > 0 && isSameDay(then, today)) return `${Math.floor(diff / HOUR)} h ago`;

  const dayDiff = Math.round((startOfDay(today) - startOfDay(then)) / DAY);
  if (dayDiff === 1) return `Yesterday, ${clockTime(then)}`;
  if (dayDiff > 1 && dayDiff < 7) {
    return `${then.toLocaleDateString(undefined, { weekday: 'short' })}, ${clockTime(then)}`;
  }
  const sameYear = then.getFullYear() === today.getFullYear();
  return then.toLocaleDateString(
    undefined,
    sameYear
      ? { day: 'numeric', month: 'short' }
      : { day: 'numeric', month: 'short', year: 'numeric' },
  );
}

export type DayBucket = 'today' | 'yesterday' | 'week' | 'older';

export function dayBucket(timestamp: number, now: number = Date.now()): DayBucket {
  const dayDiff = Math.round((startOfDay(new Date(now)) - startOfDay(new Date(timestamp))) / DAY);
  if (dayDiff <= 0) return 'today';
  if (dayDiff === 1) return 'yesterday';
  if (dayDiff < 7) return 'week';
  return 'older';
}

const DAY_BUCKET_LABELS: Record<DayBucket, string> = {
  today: 'Today',
  yesterday: 'Yesterday',
  week: 'Earlier this week',
  older: 'Earlier',
};

export function dayBucketLabel(bucket: DayBucket): string {
  return DAY_BUCKET_LABELS[bucket];
}

export function groupByDay<T>(
  items: readonly T[],
  stamp: (item: T) => number,
  now: number = Date.now(),
): { bucket: DayBucket; label: string; items: T[] }[] {
  const order: DayBucket[] = ['today', 'yesterday', 'week', 'older'];
  const buckets = new Map<DayBucket, T[]>();
  for (const item of items) {
    const bucket = dayBucket(stamp(item), now);
    const list = buckets.get(bucket);
    if (list) list.push(item);
    else buckets.set(bucket, [item]);
  }
  return order
    .filter((bucket) => buckets.has(bucket))
    .map((bucket) => ({
      bucket,
      label: DAY_BUCKET_LABELS[bucket],
      items: buckets.get(bucket) ?? [],
    }));
}

const UNITS = ['B', 'KB', 'MB', 'GB', 'TB'] as const;

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return '0 B';
  let value = bytes;
  let unit = 0;
  while (value >= 1024 && unit < UNITS.length - 1) {
    value /= 1024;
    unit += 1;
  }
  const decimals = unit === 0 || value >= 10 ? 0 : 1;
  return `${value.toFixed(decimals)} ${UNITS[unit]}`;
}
