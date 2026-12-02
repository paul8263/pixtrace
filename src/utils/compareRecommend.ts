import type { ImageSummary } from "@/api/backend";

const ASPECT_TOLERANCE = 0.005;

function stars(item: ImageSummary): number {
  return item.stars ?? -1;
}

function pixelCount(item: ImageSummary): number {
  return (item.width ?? 0) * (item.height ?? 0);
}

function aspect(item: ImageSummary): number | null {
  if (!item.width || !item.height) return null;
  return item.width / item.height;
}

function aspectMatches(anchor: ImageSummary, item: ImageSummary): boolean {
  const left = aspect(anchor);
  const right = aspect(item);
  if (left === null || right === null) return true;
  return Math.abs(left - right) / Math.max(left, right) <= ASPECT_TOLERANCE;
}

function seedKey(item: ImageSummary): string {
  return item.seed === null || item.seed === undefined
    ? `id:${item.id}`
    : `seed:${item.seed}`;
}

function compareQuality(left: ImageSummary, right: ImageSummary): number {
  return (
    stars(right) - stars(left) ||
    pixelCount(right) - pixelCount(left) ||
    right.mtimeNs - left.mtimeNs ||
    left.relPath.localeCompare(right.relPath)
  );
}

type Preference = [
  newSeed: number,
  aspectMatch: number,
  stars: number,
  pixels: number,
  mtime: number,
];

function preference(
  item: ImageSummary,
  anchor: ImageSummary,
  usedSeeds: Set<string>,
): Preference {
  return [
    usedSeeds.has(seedKey(item)) ? 0 : 1,
    aspectMatches(anchor, item) ? 1 : 0,
    stars(item),
    pixelCount(item),
    item.mtimeNs,
  ];
}

function comparePreference(left: Preference, right: Preference): number {
  for (let index = 0; index < left.length; index += 1) {
    if (left[index] !== right[index]) {
      return right[index] - left[index];
    }
  }
  return 0;
}

/**
 * 从同一提示词组的候选中挑选最多 4 张用于对比：
 * 优先高评分、高分辨率，并尽量覆盖不同 seed、相同宽高比。
 */
export function pickRecommendedCompare(
  items: ImageSummary[],
  max = 4,
): ImageSummary[] {
  if (items.length <= 1) return [...items];
  const limit = Math.min(Math.max(1, max), 4);
  const sorted = [...items].sort(compareQuality);
  const anchor = sorted[0];
  const result: ImageSummary[] = [anchor];
  const remaining = sorted.slice(1);
  const usedSeeds = new Set([seedKey(anchor)]);

  while (result.length < limit && remaining.length > 0) {
    let bestIndex = 0;
    let best = preference(remaining[0], anchor, usedSeeds);
    for (let index = 1; index < remaining.length; index += 1) {
      const candidate = preference(remaining[index], anchor, usedSeeds);
      if (comparePreference(candidate, best) < 0) {
        best = candidate;
        bestIndex = index;
      }
    }
    const [picked] = remaining.splice(bestIndex, 1);
    result.push(picked);
    usedSeeds.add(seedKey(picked));
  }

  return result;
}
