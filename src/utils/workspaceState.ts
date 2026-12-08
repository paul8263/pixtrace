import type { SortKey } from "@/api/backend";

export interface WorkspaceUiState {
  query?: string;
  sort?: SortKey;
  model?: string | null;
  sampler?: string | null;
  hasWorkflow?: boolean;
  rating?: number | null;
  ratingMode?: "min" | "exact";
  unrated?: boolean;
  loras?: string[];
  formats?: string[];
  parseStatuses?: string[];
  dateFrom?: string | null;
  dateTo?: string | null;
  widthMin?: number | null;
  widthMax?: number | null;
  heightMin?: number | null;
  heightMax?: number | null;
  stepsMin?: number | null;
  stepsMax?: number | null;
  cfgMin?: number | null;
  cfgMax?: number | null;
  tagIds?: number[];
  tagMode?: "any" | "all";
  favoriteOnly?: boolean;
  albumId?: number | null;
  activeSavedQueryId?: number | null;
  sidebarWidth?: number;
  detailPanelWidth?: number;
  filmstripHeight?: number;
  gridCardSize?: number;
}

const KEY_PREFIX = "pixtrace.workspaceState:";
const stateCache = new Map<string, WorkspaceUiState>();

function key(root: string): string {
  return `${KEY_PREFIX}${root}`;
}

export function loadWorkspaceState(
  root: string | null | undefined,
): WorkspaceUiState {
  if (!root) return {};
  const storageKey = key(root);
  const cached = stateCache.get(storageKey);
  if (cached) return cached;
  try {
    const parsed = JSON.parse(localStorage.getItem(storageKey) ?? "{}");
    const state =
      parsed && typeof parsed === "object"
        ? (parsed as WorkspaceUiState)
        : {};
    stateCache.set(storageKey, state);
    return state;
  } catch {
    return {};
  }
}

export function saveWorkspaceState(
  root: string | null | undefined,
  patch: Partial<WorkspaceUiState>,
) {
  if (!root) return;
  const storageKey = key(root);
  const current = stateCache.get(storageKey) ?? loadWorkspaceState(root);
  const next = { ...current, ...patch };
  stateCache.set(storageKey, next);
  try {
    localStorage.setItem(storageKey, JSON.stringify(next));
  } catch {
    // Per-workspace UI state is optional.
  }
}
