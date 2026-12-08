export interface StatsBarItem {
  key: string;
  label: string;
  count: number;
  averageRating: number | null;
  bytes: number;
  filter?: string;
}

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  const units = ["B", "KB", "MB", "GB", "TB"];
  let value = bytes;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  const digits = value >= 100 || unit === 0 ? 0 : value >= 10 ? 1 : 2;
  return `${value.toFixed(digits)} ${units[unit]}`;
}

export function formatRating(value: number | null): string {
  return value === null ? "—" : value.toFixed(1);
}

export function formatCount(value: number): string {
  return value.toLocaleString();
}
