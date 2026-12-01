export interface WordCloudConfig {
  limit: 100 | 150 | 200 | 300;
  minCount: number;
  hideStopWords: boolean;
  stopWords: string[];
}

export const DEFAULT_WORD_CLOUD_CONFIG: WordCloudConfig = {
  limit: 150,
  minCount: 2,
  hideStopWords: false,
  stopWords: [],
};

export const RECOMMENDED_STOP_WORDS = [
  "masterpiece",
  "best quality",
  "high quality",
  "1girl",
  "1boy",
  "absurdres",
  "very aesthetic",
  "newest",
  "highres",
];

const STORAGE_KEY = "pixtrace.wordCloudConfig";

export function normalizeStopWords(values: string[]): string[] {
  const seen = new Set<string>();
  const result: string[] = [];
  for (const value of values) {
    const text = value.trim().toLowerCase();
    if (!text || seen.has(text)) continue;
    seen.add(text);
    result.push(text);
  }
  return result;
}

export function loadWordCloudConfig(): WordCloudConfig {
  try {
    const raw = JSON.parse(localStorage.getItem(STORAGE_KEY) ?? "{}");
    const limit = [100, 150, 200, 300].includes(raw.limit)
      ? (raw.limit as WordCloudConfig["limit"])
      : DEFAULT_WORD_CLOUD_CONFIG.limit;
    const minCount =
      Number.isFinite(raw.minCount) && raw.minCount >= 1
        ? Math.min(100, Math.round(raw.minCount))
        : DEFAULT_WORD_CLOUD_CONFIG.minCount;
    return {
      limit,
      minCount,
      hideStopWords: raw.hideStopWords === true,
      stopWords: Array.isArray(raw.stopWords)
        ? normalizeStopWords(raw.stopWords.filter((item: unknown) => typeof item === "string"))
        : [],
    };
  } catch {
    return { ...DEFAULT_WORD_CLOUD_CONFIG, stopWords: [] };
  }
}

export function saveWordCloudConfig(config: WordCloudConfig) {
  try {
    localStorage.setItem(
      STORAGE_KEY,
      JSON.stringify({
        ...config,
        stopWords: normalizeStopWords(config.stopWords),
      }),
    );
  } catch {
    // Word cloud configuration is optional.
  }
}
