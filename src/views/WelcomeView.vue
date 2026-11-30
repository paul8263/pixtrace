<script setup lang="ts">
import { useRouter } from "vue-router";
import ProtocolCheck from "@/components/common/ProtocolCheck.vue";
import type { RecentWorkspace } from "@/api/backend";
import { useWorkspaceStore } from "@/stores/workspace";

const store = useWorkspaceStore();
const router = useRouter();

async function openDirectory() {
  const opened = await store.chooseWorkspace();
  if (opened) {
    await router.push("/library");
  }
}

async function openRecent(item: RecentWorkspace) {
  if (!item.exists) return;
  const opened = await store.openWorkspaceAt(item.path);
  if (opened) {
    await router.push("/library");
  }
}

function openedLabel(seconds: number): string {
  if (!seconds) return "尚未打开";
  return new Date(seconds * 1000).toLocaleString("zh-CN", {
    hour12: false,
  });
}
</script>

<template>
  <section class="welcome-view">
    <div class="welcome-hero">
      <p class="eyebrow">AI 生成图像浏览器</p>
      <h1>PixTrace <span>图迹</span></h1>
      <p class="lead">
        打开一个工作目录，浏览、按提示词检索、评级并对比你的 AI 生成图像。索引保存在目录内的
        <code>.pixtrace/</code> 中，可随目录一起迁移。
      </p>
      <div class="welcome-actions">
        <button
          class="button primary large"
          :disabled="store.busy"
          @click="openDirectory"
        >
          {{ store.busy ? "正在扫描…" : "打开工作目录" }}
        </button>
      </div>

      <div
        v-if="store.recentWorkspaces.length"
        class="recent-workspaces"
      >
        <div class="section-title">最近工作区</div>
        <div class="recent-list">
          <div
            v-for="item in store.recentWorkspaces"
            :key="item.path"
            class="recent-item"
            :class="{ missing: !item.exists, pinned: item.pinned }"
          >
            <button
              class="recent-main"
              type="button"
              :disabled="store.busy || !item.exists"
              :title="item.exists ? item.path : '路径不可用'"
              @click="openRecent(item)"
            >
              <span class="recent-path">{{ item.path }}</span>
              <span class="recent-meta">
                {{
                  item.exists
                    ? openedLabel(item.lastOpened)
                    : "路径不可用，可能已移动或离线"
                }}
              </span>
            </button>
            <button
              class="recent-action"
              type="button"
              :title="item.pinned ? '取消固定' : '固定到最近列表'"
              @click="store.setRecentPinned(item.path, !item.pinned)"
            >
              {{ item.pinned ? "★" : "☆" }}
            </button>
            <button
              class="recent-action"
              type="button"
              title="从最近列表移除"
              @click="store.removeRecent(item.path)"
            >
              ×
            </button>
          </div>
        </div>
      </div>

      <p v-if="store.error" class="welcome-warning">{{ store.error }}</p>
      <p v-if="store.appInfo?.warning" class="welcome-warning">
        {{ store.appInfo.warning }}
      </p>
    </div>

    <div class="welcome-meta">
      <div class="meta-card">
        <span class="meta-label">运行模式</span>
        <strong>{{ store.appInfo?.mode === "portable" ? "便携版" : "安装版" }}</strong>
        <span class="meta-detail">{{ store.appInfo?.dataDir ?? "读取中…" }}</span>
      </div>
      <div class="meta-card protocol-card">
        <span class="meta-label">协议自检</span>
        <ProtocolCheck />
        <span class="meta-detail">pixtrace:// 用于安全读取工作目录内的图像</span>
      </div>
    </div>
  </section>
</template>
