<script setup lang="ts">
import { ref, watch, onMounted, onUnmounted } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { UnlistenFn } from "@tauri-apps/api/event";
import { open, confirm } from "@tauri-apps/plugin-dialog";
import { WebviewWindow } from "@tauri-apps/api/webviewWindow";
import { MessagePlugin } from "tdesign-vue-next";
import type { NodeVersion, ProjectInfo } from "../types";
import ProjectRow from "./ProjectRow.vue";

interface Props {
  version: NodeVersion;
  installing: boolean;
  deleting: boolean;
}

const props = defineProps<Props>();
const emit = defineEmits<{
  install: [version: NodeVersion];
  activate: [version: NodeVersion];
  delete: [version: NodeVersion];
}>();

const projects = ref<ProjectInfo[]>([]);
const expanded = ref(false);
let autoExpanded = false;
const runningServers = ref<Set<string>>(new Set());
const startingServers = ref<Set<string>>(new Set());

function toggleExpand() {
  if (projects.value.length === 0) return;
  expanded.value = !expanded.value;
}

watch(
  () => props.version.version,
  () => {
    autoExpanded = false;
    expanded.value = false;
  },
);

async function loadProjects() {
  try {
    const all = await invoke<ProjectInfo[]>("get_project_bindings");
    projects.value = all.filter((p) => p.version === props.version.version);
    if (!autoExpanded && projects.value.length > 0) {
      expanded.value = true;
      autoExpanded = true;
    }
  } catch (e) {
    console.error("load projects failed:", e);
  }
}

async function handleStart(p: ProjectInfo) {
  try {
    startingServers.value = new Set(startingServers.value).add(p.path);

    // 自定义启动命令优先：原样执行（如 `dsh web` / `pnpm dsh web`）
    if (p.start_command && p.start_command.trim()) {
      await invoke("start_dev_server", {
        path: p.path,
        command: p.start_command.trim(),
      });
      runningServers.value = new Set(runningServers.value).add(p.path);
      return;
    }

    let script = p.default_script || undefined;
    // 未配置时 fallback 到 package.json 的 dev 脚本
    if (!script) {
      const pkg = await invoke<{ scripts?: Record<string, string> }>(
        "read_package_json",
        {
          path: p.path,
        },
      );
      if (!pkg?.scripts?.dev) {
        console.error("no dev script in package.json");
        return;
      }
      script = pkg.scripts.dev;
    }

    const pm = await invoke<string>("detect_pm", { path: p.path });
    const prefix = p.command_prefix ? `${p.command_prefix} ` : "";
    const cmd =
      pm === "npm" ? `npm run ${prefix}${script}` : `${pm} ${prefix}${script}`;

    await invoke("start_dev_server", { path: p.path, command: cmd });
    runningServers.value = new Set(runningServers.value).add(p.path);
  } catch (e) {
    console.error("start dev server failed:", e);
    // AppError 序列化为 { kind, message }，直接 String(e) 会得到 [object Object]
    const msg = (e as { message?: string })?.message ?? String(e);
    // 后端已有该服务在运行（前端状态丢失或重复点击）→ 同步 UI 状态并提示
    if (msg.includes("server already running")) {
      runningServers.value = new Set(runningServers.value).add(p.path);
      MessagePlugin.info("服务已在运行");
    } else {
      MessagePlugin.error(`启动失败：${msg}`);
    }
  } finally {
    const next = new Set(startingServers.value);
    next.delete(p.path);
    startingServers.value = next;
  }
}

async function handleRestart(p: ProjectInfo) {
  try {
    await invoke("stop_dev_server", { path: p.path });
  } catch (e) {
    console.error("stop dev server before restart failed:", e);
  }
  const next = new Set(runningServers.value);
  next.delete(p.path);
  runningServers.value = next;
  await handleStart(p);
}

async function handleStop(p: ProjectInfo) {
  try {
    await invoke("stop_dev_server", { path: p.path });
    const next = new Set(runningServers.value);
    next.delete(p.path);
    runningServers.value = next;
  } catch (e) {
    console.error("stop dev server failed:", e);
  }
}

async function handleUnbind(p: ProjectInfo) {
  const ok = await confirm(
    `确定要移除项目「${p.name}」的绑定吗？\n\n路径：${p.path}\n\n此操作不可撤销。`,
    {
      title: "移除项目",
      kind: "warning",
      okLabel: "确认移除",
      cancelLabel: "取消",
    },
  );
  if (!ok) return;
  try {
    await invoke("unbind_project", {
      version: props.version.version,
      path: p.path,
    });
    await loadProjects();
  } catch (e) {
    console.error("unbind project failed:", e);
  }
}

async function handleUpdateName(p: ProjectInfo, newName: string) {
  try {
    await invoke("update_project_name", {
      version: props.version.version,
      path: p.path,
      newName,
    });
    await loadProjects();
  } catch (e) {
    console.error("update project name failed:", e);
  }
}

function safeLabel(s: string): string {
  let hash = 0;
  for (let i = 0; i < s.length; i++) {
    hash = ((hash << 5) - hash + s.charCodeAt(i)) | 0;
  }
  return `log-${Math.abs(hash).toString(36)}`;
}

async function handleOpenLog(p: ProjectInfo) {
  const label = safeLabel(p.path);
  const win = new WebviewWindow(label, {
    url: `/?view=log&path=${encodeURIComponent(p.path)}&name=${encodeURIComponent(p.name)}`,
    width: 680,
    height: 480,
    title: `日志 - ${p.name}`,
  });
  win.once("tauri://error", (e) => console.error("log window error:", e));
  win.once("tauri://created", () => {});
}

async function handleProjectBind() {
  try {
    const selected = await open({
      directory: true,
      multiple: false,
      title: "选择项目目录",
    });
    if (!selected) return;
    const dirName =
      selected.split("/").pop() || selected.split("\\").pop() || "项目";
    await invoke("bind_project", {
      version: props.version.version,
      name: dirName,
      path: selected,
    });
    await loadProjects();
    expanded.value = true;
    autoExpanded = true;
  } catch (e) {
    console.error("bind project failed:", e);
  }
}

let unlistenStatus: UnlistenFn | null = null;

onMounted(async () => {
  await loadProjects();

  // 同步后端已运行的服务：窗口重开 / 组件重挂载 / 事件丢失后保持 UI 状态一致
  try {
    const running = await invoke<string[]>("get_running_servers");
    runningServers.value = new Set(running);
  } catch (e) {
    console.error("load running servers failed:", e);
  }

  // 监听进程退出事件：如果进程自行退出，同步更新 runningServers
  unlistenStatus = await listen<{ path: string; running: boolean }>(
    "dev_server_status",
    (event) => {
      const next = new Set(runningServers.value);
      if (event.payload.running) {
        next.add(event.payload.path);
      } else {
        next.delete(event.payload.path);
      }
      runningServers.value = next;
    },
  );
});

onUnmounted(() => {
  if (unlistenStatus) unlistenStatus();
});
</script>

<template>
  <article
    class="version-card"
    :class="{
      'is-active': version.active,
      'is-installed': version.installed,
      'is-expanded': expanded && projects.length > 0,
    }"
  >
    <div class="version-head">
      <div class="version-main" @click="toggleExpand">
        <div class="version-line">
          <span class="version-name">{{ version.version }}</span>
          <span v-if="version.active" class="status-pill status-pill--active">
            <span class="status-dot"></span>
            使用中
          </span>
          <span v-else-if="version.installed" class="status-pill">已安装</span>
          <span v-else class="status-pill status-pill--muted">可安装</span>
          <span v-if="version.lts" class="badge-lts">LTS</span>
        </div>
        <span class="version-date">{{ version.date }}</span>
      </div>

      <div class="version-actions">
        <template v-if="version.installed">
          <t-button
            class="ghost-btn"
            shape="circle"
            variant="text"
            title="绑定项目"
            @click.stop="handleProjectBind"
          >
            <Folder1Icon />
          </t-button>
          <template v-if="!version.active">
            <t-button
              class="ghost-btn ghost-btn--accent"
              shape="circle"
              variant="text"
              title="设为使用中"
              @click.stop="emit('activate', version)"
            >
              <CheckCircleIcon />
            </t-button>
            <t-button
              class="ghost-btn ghost-btn--danger"
              shape="circle"
              variant="text"
              title="删除版本"
              :disabled="deleting"
              @click.stop="emit('delete', version)"
            >
              <LoadingSpinner v-if="deleting" />
              <DeleteIcon v-else />
            </t-button>
          </template>
        </template>
        <t-button
          v-else
          class="ghost-btn ghost-btn--accent"
          shape="circle"
          variant="text"
          title="安装版本"
          :disabled="installing"
          @click.stop="emit('install', version)"
        >
          <LoadingSpinner v-if="installing" />
          <DownloadIcon v-else />
        </t-button>

        <button
          v-if="projects.length"
          class="expand-btn"
          :class="{ 'is-open': expanded }"
          :aria-expanded="expanded"
          title="展开项目"
          @click.stop="toggleExpand"
        >
          <span class="project-count">{{ projects.length }}</span>
          <ChevronDownIcon class="expand-icon" />
        </button>
      </div>
    </div>

    <div
      v-if="projects.length"
      class="project-list"
      :class="{ 'is-open': expanded }"
    >
      <div class="project-list-inner">
        <ProjectRow
          v-for="p in projects"
          :key="p.path"
          :project="p"
          :running="runningServers.has(p.path)"
          :starting="startingServers.has(p.path)"
          @start="handleStart"
          @stop="handleStop"
          @restart="handleRestart"
          @open-log="handleOpenLog"
          @unbind="handleUnbind"
          @update-name="handleUpdateName"
          @update-config="loadProjects"
        />
      </div>
    </div>
  </article>
</template>

<style scoped>
.version-card {
  border-radius: 16px;
  background: var(--surface);
  border: 1px solid var(--border);
  box-shadow: var(--shadow-card);
  transition: border-color 0.2s ease, background 0.2s ease, box-shadow 0.2s ease;
  animation: card-in 0.32s ease both;
}

.version-card:nth-child(2) {
  animation-delay: 0.03s;
}
.version-card:nth-child(3) {
  animation-delay: 0.06s;
}
.version-card:nth-child(4) {
  animation-delay: 0.09s;
}
.version-card:nth-child(5) {
  animation-delay: 0.12s;
}

@keyframes card-in {
  from {
    opacity: 0;
    transform: translateY(6px);
  }
  to {
    opacity: 1;
    transform: translateY(0);
  }
}

.version-card:hover {
  border-color: var(--border-strong);
}

.version-card.is-active {
  background: linear-gradient(
    135deg,
    var(--accent-soft) 0%,
    var(--surface-raised) 58%
  );
  border-color: var(--accent-ring);
  box-shadow: inset 3px 0 0 var(--accent), var(--shadow-card);
}

.version-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  padding: 12px 12px 12px 14px;
}

.version-main {
  display: flex;
  flex-direction: column;
  gap: 3px;
  min-width: 0;
  flex: 1;
  cursor: default;
}

.version-main:has(+ .version-actions .expand-btn),
.version-card.is-expanded .version-main {
  cursor: pointer;
}

.version-line {
  display: flex;
  align-items: center;
  gap: 6px;
  flex-wrap: nowrap;
  min-width: 0;
}

.version-name {
  font-family: var(--font-mono);
  font-size: 14.5px;
  font-weight: 600;
  letter-spacing: -0.02em;
  color: var(--text-h);
  white-space: nowrap;
}

.version-date {
  font-size: 10.5px;
  letter-spacing: 0.02em;
  color: var(--text-light);
  font-variant-numeric: tabular-nums;
}

/* 状态标签 */
.status-pill {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  padding: 1px 6px;
  border-radius: 999px;
  font-size: 9.5px;
  font-weight: 600;
  letter-spacing: 0.03em;
  color: var(--text);
  background: var(--code-bg);
  white-space: nowrap;
}

.status-pill--active {
  color: var(--accent);
  background: var(--accent-soft);
}

.status-pill--muted {
  color: var(--text-light);
  background: transparent;
  border: 1px solid var(--border);
}

.status-dot {
  width: 5px;
  height: 5px;
  border-radius: 50%;
  background: var(--accent);
}

.badge-lts {
  padding: 1px 5px;
  border-radius: 5px;
  font-size: 8.5px;
  font-weight: 700;
  letter-spacing: 0.08em;
  color: var(--warn);
  background: var(--warn-soft);
  white-space: nowrap;
}

/* 操作区 */
.version-actions {
  display: flex;
  align-items: center;
  gap: 1px;
  flex-shrink: 0;
}

.ghost-btn {
  width: 28px !important;
  height: 28px !important;
  min-width: 28px !important;
  color: var(--text) !important;
  opacity: 0.72;
  transition: opacity 0.15s ease, background 0.15s ease, color 0.15s ease !important;
}

.version-card:hover .ghost-btn,
.version-card.is-active .ghost-btn {
  opacity: 1;
}

.ghost-btn:hover {
  opacity: 1;
  background: var(--code-bg) !important;
  color: var(--text-h) !important;
}

.ghost-btn--accent:hover {
  background: var(--accent-soft) !important;
  color: var(--accent) !important;
}

.ghost-btn--danger:hover {
  background: var(--danger-soft) !important;
  color: var(--danger) !important;
}

.expand-btn {
  display: inline-flex;
  align-items: center;
  gap: 1px;
  height: 24px;
  padding: 0 5px 0 7px;
  margin-left: 2px;
  border: 1px solid var(--border);
  border-radius: 999px;
  background: transparent;
  color: var(--text);
  cursor: pointer;
  transition: background 0.15s ease, border-color 0.15s ease, color 0.15s ease;
}

.expand-btn:hover {
  background: var(--code-bg);
  color: var(--text-h);
}

.expand-btn.is-open {
  border-color: var(--accent-ring);
  background: var(--accent-soft);
  color: var(--accent);
}

.project-count {
  font-family: var(--font-mono);
  font-size: 9.5px;
  font-weight: 600;
  line-height: 1;
}

.expand-icon {
  font-size: 11px;
  transition: transform 0.2s ease;
}

.expand-btn.is-open .expand-icon {
  transform: rotate(180deg);
}

/* 项目折叠区 */
.project-list {
  display: grid;
  grid-template-rows: 0fr;
  transition: grid-template-rows 0.24s ease;
}

.project-list.is-open {
  grid-template-rows: 1fr;
}

.project-list-inner {
  overflow: hidden;
  display: flex;
  flex-direction: column;
  gap: 8px;
  padding: 0 12px;
  transition: padding 0.24s ease;
}

.project-list.is-open .project-list-inner {
  padding: 10px 12px 12px;
  border-top: 1px solid var(--border);
}
</style>
