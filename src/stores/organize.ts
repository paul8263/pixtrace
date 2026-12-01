import { listen } from "@tauri-apps/api/event";
import { defineStore } from "pinia";
import { computed, ref } from "vue";
import {
  addImagesToAlbum,
  createAlbum as invokeCreateAlbum,
  createSavedQuery as invokeCreateSavedQuery,
  createTag as invokeCreateTag,
  deleteAlbum as invokeDeleteAlbum,
  deleteSavedQuery as invokeDeleteSavedQuery,
  deleteTag as invokeDeleteTag,
  getImageOrganize,
  getOrganizeOverview,
  removeImagesFromAlbum,
  setFavorite as invokeSetFavorite,
  setImageTags as invokeSetImageTags,
  updateAlbum as invokeUpdateAlbum,
  updateSavedQuery as invokeUpdateSavedQuery,
  updateTag as invokeUpdateTag,
  type BatchTarget,
  type OrganizeOverview,
  type SavedQueryKind,
  type SearchParams,
  type TagInfo,
} from "@/api/backend";

const emptyOverview = (): OrganizeOverview => ({
  tags: [],
  albums: [],
  savedQueries: [],
  favoriteCount: 0,
});

export const useOrganizeStore = defineStore("organize", () => {
  const overview = ref<OrganizeOverview>(emptyOverview());
  const loading = ref(false);
  const error = ref<string | null>(null);
  const revision = ref(0);
  const initialized = ref(false);

  const tagManagerOpen = ref(false);
  const tagPickerTarget = ref<BatchTarget | null>(null);
  const tagPickerCount = ref(0);
  const albumPickerTarget = ref<BatchTarget | null>(null);
  const albumPickerCount = ref(0);
  const albumEditor = ref<{ id: number | null; name: string } | null>(null);
  const savedQueryOpen = ref(false);
  const savedQueryEditId = ref<number | null>(null);

  const tags = computed(() => overview.value.tags);
  const albums = computed(() => overview.value.albums);
  const savedQueries = computed(() => overview.value.savedQueries);
  const favoriteCount = computed(() => overview.value.favoriteCount);
  const smartAlbums = computed(() =>
    overview.value.savedQueries.filter((query) => query.kind === "smart_album"),
  );
  const savedSearches = computed(() =>
    overview.value.savedQueries.filter((query) => query.kind === "search"),
  );

  let refreshTimer: ReturnType<typeof setTimeout> | null = null;

  function scheduleRefresh() {
    window.clearTimeout(refreshTimer ?? undefined);
    refreshTimer = window.setTimeout(() => {
      refreshTimer = null;
      void refresh();
    }, 300);
  }

  async function init() {
    if (initialized.value) return;
    initialized.value = true;
    await listen("index:changed", scheduleRefresh);
    await refresh();
  }

  async function refresh() {
    loading.value = true;
    try {
      overview.value = await getOrganizeOverview();
      error.value = null;
    } catch (cause) {
      const message = String(cause);
      if (!message.includes("尚未打开工作目录")) {
        error.value = message;
      }
    } finally {
      loading.value = false;
    }
  }

  function reset() {
    overview.value = emptyOverview();
    error.value = null;
    tagManagerOpen.value = false;
    tagPickerTarget.value = null;
    tagPickerCount.value = 0;
    albumPickerTarget.value = null;
    albumPickerCount.value = 0;
    albumEditor.value = null;
    savedQueryOpen.value = false;
    savedQueryEditId.value = null;
  }

  function clearError() {
    error.value = null;
  }

  function applyOverview(next: OrganizeOverview) {
    overview.value = next;
    revision.value += 1;
    error.value = null;
  }

  function markChanged() {
    revision.value += 1;
  }

  async function run(task: () => Promise<OrganizeOverview>): Promise<boolean> {
    try {
      applyOverview(await task());
      return true;
    } catch (cause) {
      error.value = String(cause);
      return false;
    }
  }

  async function createTag(name: string, color: string) {
    return run(() => invokeCreateTag(name, color));
  }

  async function updateTag(id: number, name: string, color: string) {
    return run(() => invokeUpdateTag(id, name, color));
  }

  async function deleteTag(id: number) {
    return run(() => invokeDeleteTag(id));
  }

  async function setImageTags(
    ids: number[],
    addTagIds: number[],
    removeTagIds: number[],
  ) {
    return run(() => invokeSetImageTags(ids, addTagIds, removeTagIds));
  }

  async function setFavorite(ids: number[], favorite: boolean) {
    return run(() => invokeSetFavorite(ids, favorite));
  }

  async function toggleFavorite(ids: number[]) {
    if (ids.length === 0) return false;
    if (ids.length === 1) {
      try {
        const current = await getImageOrganize(ids[0]);
        return await setFavorite(ids, !current.favorite);
      } catch (cause) {
        error.value = String(cause);
        return false;
      }
    }
    return setFavorite(ids, true);
  }

  async function createAlbum(name: string) {
    return run(() => invokeCreateAlbum(name));
  }

  async function updateAlbum(id: number, name: string) {
    return run(() => invokeUpdateAlbum(id, name));
  }

  async function deleteAlbum(id: number) {
    return run(() => invokeDeleteAlbum(id));
  }

  async function addToAlbum(ids: number[], albumId: number) {
    return run(() => addImagesToAlbum(ids, albumId));
  }

  async function removeFromAlbum(ids: number[], albumId: number) {
    return run(() => removeImagesFromAlbum(ids, albumId));
  }

  async function createSavedQuery(
    name: string,
    kind: SavedQueryKind,
    params: SearchParams,
    pinned: boolean,
  ) {
    return run(() => invokeCreateSavedQuery(name, kind, params, null, pinned));
  }

  async function updateSavedQuery(
    id: number,
    name: string,
    params: SearchParams,
    pinned: boolean,
  ) {
    return run(() => invokeUpdateSavedQuery(id, name, params, null, pinned));
  }

  async function deleteSavedQuery(id: number) {
    return run(() => invokeDeleteSavedQuery(id));
  }

  function openTagManager() {
    tagManagerOpen.value = true;
  }

  function closeTagManager() {
    tagManagerOpen.value = false;
  }

  function openTagPicker(ids: number[]) {
    const unique = [...new Set(ids)];
    openTagPickerTarget({ mode: "ids", ids: unique }, unique.length);
  }

  function openTagPickerTarget(target: BatchTarget, count: number) {
    tagPickerTarget.value = target;
    tagPickerCount.value = count;
  }

  function closeTagPicker() {
    tagPickerTarget.value = null;
    tagPickerCount.value = 0;
  }

  function openAlbumPicker(ids: number[]) {
    const unique = [...new Set(ids)];
    openAlbumPickerTarget({ mode: "ids", ids: unique }, unique.length);
  }

  function openAlbumPickerTarget(target: BatchTarget, count: number) {
    albumPickerTarget.value = target;
    albumPickerCount.value = count;
  }

  function closeAlbumPicker() {
    albumPickerTarget.value = null;
    albumPickerCount.value = 0;
  }

  function openAlbumCreate() {
    albumEditor.value = { id: null, name: "" };
  }

  function openAlbumEdit(id: number, name: string) {
    albumEditor.value = { id, name };
  }

  function closeAlbumEditor() {
    albumEditor.value = null;
  }

  function openSavedQuery() {
    savedQueryEditId.value = null;
    savedQueryOpen.value = true;
  }

  function editSavedQuery(id: number) {
    savedQueryEditId.value = id;
    savedQueryOpen.value = true;
  }

  function closeSavedQuery() {
    savedQueryOpen.value = false;
  }

  function tagById(id: number): TagInfo | undefined {
    return overview.value.tags.find((tag) => tag.id === id);
  }

  return {
    overview,
    loading,
    error,
    revision,
    tags,
    albums,
    savedQueries,
    favoriteCount,
    smartAlbums,
    savedSearches,
    tagManagerOpen,
    tagPickerTarget,
    tagPickerCount,
    albumPickerTarget,
    albumPickerCount,
    albumEditor,
    savedQueryOpen,
    savedQueryEditId,
    init,
    refresh,
    reset,
    markChanged,
    clearError,
    createTag,
    updateTag,
    deleteTag,
    setImageTags,
    setFavorite,
    toggleFavorite,
    createAlbum,
    updateAlbum,
    deleteAlbum,
    addToAlbum,
    removeFromAlbum,
    createSavedQuery,
    updateSavedQuery,
    deleteSavedQuery,
    openTagManager,
    closeTagManager,
    openTagPicker,
    openTagPickerTarget,
    closeTagPicker,
    openAlbumPicker,
    openAlbumPickerTarget,
    closeAlbumPicker,
    openAlbumCreate,
    openAlbumEdit,
    closeAlbumEditor,
    openSavedQuery,
    editSavedQuery,
    closeSavedQuery,
    tagById,
  };
});
