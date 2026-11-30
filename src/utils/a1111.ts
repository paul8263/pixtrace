import type { ImageDetail } from "@/api/backend";

export function formatA1111(detail: ImageDetail): string {
  const lines: string[] = [];
  if (detail.positivePrompt) lines.push(detail.positivePrompt);
  if (detail.negativePrompt) {
    lines.push(`Negative prompt: ${detail.negativePrompt}`);
  }

  const params: string[] = [];
  if (detail.steps !== null) params.push(`Steps: ${detail.steps}`);
  if (detail.sampler) params.push(`Sampler: ${detail.sampler}`);
  if (detail.cfg !== null) params.push(`CFG scale: ${detail.cfg}`);
  if (detail.seed !== null) params.push(`Seed: ${detail.seed}`);
  if (detail.width && detail.height) {
    params.push(`Size: ${detail.width}x${detail.height}`);
  }
  if (detail.modelName) params.push(`Model: ${detail.modelName}`);
  if (params.length > 0) lines.push(params.join(", "));

  return lines.join("\n");
}
