<script setup lang="ts">
import { ref, computed } from "vue";
import type { NodeVersion } from "../types";
import VersionRow from "../components/VersionRow.vue";
import { useTheme } from "../composables/useTheme";
import { useVersionManager } from "../composables/useVersionManager";

const { isDark, toggleTheme } = useTheme();

const searchValue = ref("");
const showLtsOnly = ref(true);

const {
  versions,
  loading,
  refreshing,
  installingVersion,
  deletingVersion,
  installProgress,
  installStage,
  onRefresh,
  onInstall,
  onActivate,
  onDelete,
  setup,
} = useVersionManager();

setup();

const activeVersion = computed(() => versions.value.find((v) => v.active));

const filteredVersions = computed(() => {
  let list = versions.value;
  if (showLtsOnly.value) {
    list = list.filter((v) => v.lts !== false);
  }
  if (searchValue.value) {
    const major = searchValue.value.replace("v", "");
    list = list.filter((v) => v.version.startsWith(`v${major}`));
  }
  // 使用中的版本置顶，其余保持原顺序
  return [...list].sort((a, b) => Number(!!b.active) - Number(!!a.active));
});

// 删除确认对话框状态
const deleteDialogVisible = ref(false);
const deleteTarget = ref<NodeVersion | null>(null);

function openDeleteDialog(v: NodeVersion) {
  deleteTarget.value = v;
  deleteDialogVisible.value = true;
}

function confirmDelete() {
  deleteDialogVisible.value = false;
  if (deleteTarget.value) {
    onDelete(deleteTarget.value);
  }
}

function cancelDelete() {
  deleteDialogVisible.value = false;
}
</script>

<template>
  <div class="app-shell">
    <header class="topbar">
      <div class="brand">
        <div class="brand-mark" aria-hidden="true">
          <svg viewBox="0 0 24 24" fill="none">
            <path
              d="M12 2.6 20.2 7v10L12 21.4 3.8 17V7L12 2.6Z"
              stroke="currentColor"
              stroke-width="1.4"
              stroke-linejoin="round"
            />
            <circle cx="12" cy="12" r="2.4" fill="currentColor" />
            <path
              d="M12 9.6V5.4M13.9 13.4l3.5 2M10.1 13.4l-3.5 2"
              stroke="currentColor"
              stroke-width="1.3"
              stroke-linecap="round"
            />
          </svg>
        </div>
        <div class="brand-text">
          <span class="brand-name">nodepilot</span>
          <span class="brand-sub">NODE WORKSPACE</span>
        </div>
      </div>
      <div class="topbar-actions">
        <t-button
          class="icon-btn"
          shape="circle"
          variant="text"
          title="刷新版本列表"
          :disabled="refreshing"
          @click="onRefresh"
        >
          <LoadingSpinner v-if="refreshing" />
          <RefreshIcon v-else />
        </t-button>
        <t-button
          class="icon-btn"
          shape="circle"
          variant="text"
          :title="isDark ? '切换到浅色' : '切换到深色'"
          @click="toggleTheme"
        >
          <ModeDarkFilledIcon v-if="!isDark" />
          <ModeLightFilledIcon v-else />
        </t-button>
      </div>
    </header>

    <section class="hero">
      <div class="hero-top">
        <div class="hero-heading">
          <p class="eyebrow">RUNTIME</p>
          <h1 class="hero-title">Node.js 版本</h1>
        </div>
        <div v-if="activeVersion" class="active-badge">
          <span class="pulse-dot"></span>
          <span class="active-badge-label">使用中</span>
          <span class="active-badge-version">{{ activeVersion.version }}</span>
        </div>
      </div>

      <div class="toolbar">
        <t-input
          v-model="searchValue"
          class="search-input"
          placeholder="搜索主版本号，如 24"
          clearable
        >
          <template #prefix-icon>
            <SearchIcon />
          </template>
        </t-input>
        <div class="lts-pill" :class="{ 'is-on': showLtsOnly }">
          <span class="lts-pill-label">仅 LTS</span>
          <t-switch v-model="showLtsOnly" size="small" />
        </div>
      </div>
    </section>

    <div v-if="installingVersion" class="progress-card">
      <div class="progress-head">
        <span class="progress-label">
          正在安装 <b>{{ installingVersion }}</b>
        </span>
        <span class="progress-value">{{ installProgress.toFixed(1) }}%</span>
      </div>
      <div class="progress-track">
        <div
          class="progress-fill"
          :style="{ width: `${Math.min(100, Math.max(0, installProgress))}%` }"
        ></div>
      </div>
      <div class="progress-stage">{{ installStage }}</div>
    </div>

    <main class="version-scroll">
      <div v-if="loading" class="loading-state">
        <LoadingSpinner size="32px" />
      </div>
      <div v-else class="version-list">
        <VersionRow
          v-for="v in filteredVersions"
          :key="v.version"
          :version="v"
          :installing="installingVersion === v.version"
          :deleting="deletingVersion === v.version"
          @install="onInstall"
          @activate="onActivate"
          @delete="openDeleteDialog"
        />
        <div v-if="filteredVersions.length === 0" class="empty-state">
          <span class="empty-title">没有匹配的版本</span>
          <span class="empty-hint">试试更换搜索条件或关闭「仅 LTS」</span>
        </div>
      </div>
    </main>

    <t-dialog
      v-model:visible="deleteDialogVisible"
      header="确认删除"
      :width="'calc(100vw - 48px)'"
      :confirm-btn="{ content: '删除', theme: 'danger' }"
      cancel-btn="取消"
      @confirm="confirmDelete"
      @cancel="cancelDelete"
      @close="cancelDelete"
    >
      <template v-if="deleteTarget">
        确定删除 Node.js {{ deleteTarget.version }}？此操作会移除本地版本文件。
      </template>
    </t-dialog>
  </div>
</template>

<style scoped>
.app-shell {
  display: flex;
  flex-direction: column;
  height: 100%;
  padding: 18px 16px 0;
  box-sizing: border-box;
  overflow: hidden;
}

/* ---- 顶栏 ---- */
.topbar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  margin-bottom: 18px;
  flex-shrink: 0;
}

.brand {
  display: flex;
  align-items: center;
  gap: 10px;
  min-width: 0;
}

.brand-mark {
  width: 32px;
  height: 32px;
  border-radius: 10px;
  display: flex;
  align-items: center;
  justify-content: center;
  color: var(--accent);
  background: var(--surface-raised);
  border: 1px solid var(--border);
  box-shadow: var(--shadow-card);
  flex-shrink: 0;
}

.brand-mark svg {
  width: 21px;
  height: 21px;
}

.brand-text {
  display: flex;
  flex-direction: column;
  line-height: 1.1;
}

.brand-name {
  font-size: 15px;
  font-weight: 700;
  letter-spacing: -0.02em;
  color: var(--text-h);
}

.brand-sub {
  font-size: 8.5px;
  font-weight: 600;
  letter-spacing: 0.16em;
  color: var(--text-light);
  margin-top: 3px;
}

.topbar-actions {
  display: flex;
  align-items: center;
  gap: 2px;
  padding: 3px;
  border-radius: 999px;
  background: var(--surface);
  border: 1px solid var(--border);
  box-shadow: var(--shadow-card);
}

.icon-btn {
  color: var(--text) !important;
}

.icon-btn:hover {
  color: var(--text-h) !important;
  background: var(--accent-soft) !important;
}

/* ---- 头部区域 ---- */
.hero {
  flex-shrink: 0;
  margin-bottom: 12px;
}

.hero-top {
  display: flex;
  align-items: flex-end;
  justify-content: space-between;
  gap: 12px;
  margin-bottom: 12px;
}

.hero-heading {
  min-width: 0;
}

.eyebrow {
  margin: 0 0 4px;
  font-size: 9px;
  font-weight: 700;
  letter-spacing: 0.2em;
  color: var(--accent);
}

.hero-title {
  margin: 0;
  font-size: 23px;
  font-weight: 700;
  line-height: 1.15;
  letter-spacing: -0.03em;
  color: var(--text-h);
}

.active-badge {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  padding: 5px 10px 5px 8px;
  border-radius: 999px;
  background: var(--accent-soft);
  border: 1px solid var(--accent-ring);
  white-space: nowrap;
  flex-shrink: 0;
}

.pulse-dot {
  width: 6px;
  height: 6px;
  border-radius: 50%;
  background: var(--accent);
  box-shadow: 0 0 0 3px var(--accent-ring);
  animation: pulse 2.4s ease-in-out infinite;
}

@keyframes pulse {
  0%,
  100% {
    box-shadow: 0 0 0 2px var(--accent-ring);
  }
  50% {
    box-shadow: 0 0 0 5px transparent;
  }
}

.active-badge-label {
  font-size: 10.5px;
  font-weight: 600;
  color: var(--accent);
}

.active-badge-version {
  font-family: var(--font-mono);
  font-size: 11px;
  font-weight: 600;
  color: var(--text-h);
}

.toolbar {
  display: flex;
  align-items: center;
  gap: 8px;
}

.search-input {
  flex: 1;
  min-width: 0;
}

.search-input :deep(.t-input) {
  height: 36px;
  border-radius: 12px;
  background: var(--surface-raised);
  border-color: var(--border);
  box-shadow: var(--shadow-card);
}

.search-input :deep(.t-input__inner) {
  color: var(--text-h);
  font-size: 12.5px;
}

.search-input :deep(.t-input__prefix-icon) {
  color: var(--text-light);
}

.lts-pill {
  display: inline-flex;
  align-items: center;
  gap: 7px;
  height: 36px;
  padding: 0 10px 0 12px;
  border-radius: 12px;
  background: var(--surface-raised);
  border: 1px solid var(--border);
  box-shadow: var(--shadow-card);
  flex-shrink: 0;
  transition: border-color 0.2s ease, background 0.2s ease;
}

.lts-pill.is-on {
  border-color: var(--accent-ring);
  background: var(--accent-soft);
}

.lts-pill-label {
  font-size: 11.5px;
  font-weight: 500;
  color: var(--text);
  white-space: nowrap;
}

.lts-pill.is-on .lts-pill-label {
  color: var(--text-h);
}

/* ---- 安装进度 ---- */
.progress-card {
  flex-shrink: 0;
  padding: 11px 13px;
  margin-bottom: 10px;
  border-radius: 14px;
  background: var(--surface-raised);
  border: 1px solid var(--border);
  box-shadow: var(--shadow-card);
}

.progress-head {
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  margin-bottom: 8px;
}

.progress-label {
  font-size: 12px;
  color: var(--text);
}

.progress-label b {
  font-family: var(--font-mono);
  font-weight: 600;
  color: var(--text-h);
}

.progress-value {
  font-family: var(--font-mono);
  font-size: 11px;
  font-weight: 600;
  color: var(--accent);
  font-variant-numeric: tabular-nums;
}

.progress-track {
  height: 5px;
  border-radius: 999px;
  background: var(--code-bg);
  overflow: hidden;
}

.progress-fill {
  height: 100%;
  border-radius: 999px;
  background: linear-gradient(90deg, var(--accent), var(--accent-hover));
  transition: width 0.3s ease;
}

.progress-stage {
  margin-top: 6px;
  font-size: 10.5px;
  color: var(--text-light);
  text-align: right;
}

/* ---- 列表 ---- */
.version-scroll {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  margin: 0 -6px;
  padding: 4px 6px 18px;
}

.version-list {
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.loading-state {
  display: flex;
  justify-content: center;
  padding: 48px 0;
}

.empty-state {
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 4px;
  padding: 44px 16px;
  border-radius: 16px;
  border: 1px dashed var(--border-strong);
}

.empty-title {
  font-size: 13px;
  font-weight: 600;
  color: var(--text-h);
}

.empty-hint {
  font-size: 11.5px;
  color: var(--text-light);
}
</style>
