<script setup lang="ts">
import { ref, reactive, nextTick, onMounted, onUnmounted } from "vue"
import { invoke } from "@tauri-apps/api/core"
import { listen } from "@tauri-apps/api/event"
import type { UnlistenFn } from "@tauri-apps/api/event"
import { MessagePlugin } from "tdesign-vue-next"
import type { ProjectInfo, GitBranches, GitBranchInfo } from "../types"

interface Props {
  project: ProjectInfo
  running: boolean
  starting: boolean
}

const props = defineProps<Props>()

// ---- 分支切换 ----
const branches = ref<GitBranchInfo[]>([])
const branchLoading = ref(false)
const switchingTo = ref<string | null>(null)
const branchPopupVisible = ref(false)

function currentBranch(): GitBranchInfo | undefined {
  return branches.value.find((b) => b.is_current)
}

async function loadBranches() {
  branchLoading.value = true
  try {
    const result = await invoke<GitBranches>("list_git_branches", {
      path: props.project.path,
    })
    branches.value = result.branches
  } catch {
    branches.value = []
  } finally {
    branchLoading.value = false
  }
}

async function handleCheckout(branch: GitBranchInfo) {
  if (branch.is_current) {
    branchPopupVisible.value = false
    return
  }
  switchingTo.value = branch.name
  try {
    await invoke("checkout_branch", {
      path: props.project.path,
      branch: branch.name,
    })
    await loadBranches()
    branchPopupVisible.value = false
  } catch (e: unknown) {
    const msg = typeof e === "string" ? e : (e as Error).message || String(e)
    MessagePlugin.error(msg)
  } finally {
    switchingTo.value = null
  }
}

// ---- 项目打包 ----
const packageDialogVisible = ref(false)
const packaging = ref(false)
const packageStage = ref("")
let unlistenPackage: UnlistenFn | null = null

const packageStageMap: Record<string, string> = {
  installing: "正在安装依赖...",
  building: "正在执行构建...",
  packaging: "正在生成压缩包...",
  installing_deps: "正在安装生产依赖...",
  done: "打包完成",
}

async function startPackage(mode: "static" | "bundle") {
  packageDialogVisible.value = false
  packaging.value = true
  packageStage.value = ""
  try {
    const result = await invoke<{ zip_path: string; native_modules: string[] }>(
      "package_project",
      { path: props.project.path, mode },
    )
    const nativeCount = result.native_modules?.length ?? 0
    const nativeNote =
      nativeCount > 0
        ? `（含 ${nativeCount} 个当前平台原生模块，无法在其他系统运行）`
        : ""
    MessagePlugin.success({
      content: `打包完成${nativeNote}：${result.zip_path}`,
      duration: 8000,
    })
  } catch (e: unknown) {
    const msg =
      typeof e === "string"
        ? e
        : (e as { message?: string })?.message ?? String(e)
    MessagePlugin.error(`打包失败：${msg}`)
  } finally {
    packaging.value = false
    packageStage.value = ""
  }
}

onMounted(async () => {
  loadBranches()
  unlistenPackage = await listen<{
    path: string
    stage: string
    percent: number
  }>("package_progress", (event) => {
    if (event.payload.path !== props.project.path || !packaging.value) return
    packageStage.value =
      packageStageMap[event.payload.stage] || event.payload.stage
  })
})

onUnmounted(() => {
  if (unlistenPackage) unlistenPackage()
})

const emit = defineEmits<{
  start: [project: ProjectInfo]
  stop: [project: ProjectInfo]
  restart: [project: ProjectInfo]
  openLog: [project: ProjectInfo]
  unbind: [project: ProjectInfo]
  updateName: [project: ProjectInfo, newName: string]
  updateConfig: []
}>()

// ---- 别名编辑 ----
const editing = ref(false)
const nameEl = ref<HTMLElement | null>(null)
let originalName = ""

function startEdit(project: ProjectInfo) {
  originalName = project.name
  editing.value = true
  nextTick(() => {
    nameEl.value?.focus()
    const sel = window.getSelection()
    sel?.selectAllChildren(nameEl.value!)
  })
}

function confirmEdit(project: ProjectInfo) {
  if (!editing.value) return
  editing.value = false
  const text = nameEl.value?.textContent?.trim() ?? ""
  if (text && text !== originalName) {
    emit("updateName", project, text)
  }
}

function cancelEdit() {
  editing.value = false
  nextTick(() => {
    if (nameEl.value) nameEl.value.textContent = originalName
  })
}

function onKeydown(e: KeyboardEvent) {
  if (e.key === "Enter") {
    e.preventDefault()
    nameEl.value?.blur()
  } else if (e.key === "Escape") {
    e.preventDefault()
    cancelEdit()
  }
}

// ---- 项目设置 Drawer ----
const showSettings = ref(false)
const scripts = ref<Record<string, string>>({})
const formData = reactive({
  selectedScript: "",
  customScriptName: "",
  prefixInput: "",
  customCommand: "",
  buildScript: "",
  outputDir: "",
})
const loadingScripts = ref(false)

async function openSettings() {
  loadingScripts.value = true
  scripts.value = {}
  formData.selectedScript = ""
  formData.customScriptName = ""
  formData.prefixInput = ""
  formData.customCommand = ""
  formData.buildScript = ""
  formData.outputDir = ""

  try {
    const pkg = await invoke<{ scripts?: Record<string, string> }>("read_package_json", {
      path: props.project.path,
    })
    if (pkg?.scripts) {
      scripts.value = pkg.scripts
    } else {
      scripts.value = {}
    }
  } catch {
    // package.json 读取失败，script 列表为空，用户可手动输入
    scripts.value = {}
  }

  // 预填已保存的配置：保存在 scripts 里的进 selectedScript，否则作为自定义命令名
  if (props.project.default_script) {
    if (Object.keys(scripts.value).includes(props.project.default_script)) {
      formData.selectedScript = props.project.default_script
    } else {
      formData.customScriptName = props.project.default_script
    }
  }
  // 如果没有保存的配置但项目有 scripts，默认选中第一个
  if (!formData.selectedScript && !formData.customScriptName) {
    const keys = Object.keys(scripts.value)
    if (keys.length > 0) {
      formData.selectedScript = keys[0]
    }
  }

  if (props.project.command_prefix) {
    formData.prefixInput = props.project.command_prefix
  }
  if (props.project.start_command) {
    formData.customCommand = props.project.start_command
  }
  if (props.project.build_script) {
    formData.buildScript = props.project.build_script
  }
  if (props.project.output_dir) {
    formData.outputDir = props.project.output_dir
  }

  loadingScripts.value = false
  showSettings.value = true
}

async function saveSettings() {
  // t-select 清空会把 v-model 设为 undefined（不是 ""），所以 trim 前要兜底
  const script = (formData.selectedScript ?? "").trim() || (formData.customScriptName ?? "").trim() || null
  const prefix = (formData.prefixInput ?? "").trim() || null
  const startCommand = (formData.customCommand ?? "").trim() || null
  const buildScript = (formData.buildScript ?? "").trim() || null
  const outputDir = (formData.outputDir ?? "").trim() || null
  try {
    await invoke("update_project_config", {
      version: props.project.version,
      path: props.project.path,
      defaultScript: script,
      commandPrefix: prefix,
      startCommand,
      buildScript,
      outputDir,
    })
    emit("updateConfig")
  } catch (e: unknown) {
    const msg = typeof e === "string" ? e : (e as Error)?.message || String(e)
    console.error("update project config failed:", e)
    MessagePlugin.error(`保存失败：${msg}`)
    return
  }
  showSettings.value = false
}

function cancelSettings() {
  showSettings.value = false
}
</script>

<template>
  <div class="project-row">
    <div class="row-content">
      <!-- 左侧：项目名（可编辑别名）+ 项目路径 -->
      <div class="row-left">
        <div class="name-line">
          <span
            ref="nameEl"
            class="project-name"
            :contenteditable="editing"
            :spellcheck="false"
            @keydown="onKeydown($event)"
            @blur="confirmEdit(project)"
          >{{ project.name }}</span>
          <t-button
            v-if="!editing"
            class="edit-trigger"
            shape="circle"
            variant="text"
            @click.stop="startEdit(project)"
          >
            <EditIcon />
          </t-button>
          <!-- 项目设置图标按钮，在编辑按钮旁 -->
          <t-button
            v-if="!editing"
            class="edit-trigger"
            shape="circle"
            variant="text"
            @click.stop="openSettings"
          >
            <SettingIcon />
          </t-button>
        </div>
        <span class="project-path">{{ project.path }}</span>
        <!-- 分支切换 -->
        <div v-if="branches.length > 0" class="branch-line">
          <t-popup
            v-model:visible="branchPopupVisible"
            placement="bottom-left"
            trigger="click"
            :disabled="props.running"
          >
            <span class="branch-trigger">
              <span class="branch-icon">&#x1f33f;</span>
              <span class="branch-name">{{ currentBranch()?.name }}</span>
              <ChevronDownIcon class="branch-chevron" />
            </span>
            <template #content>
              <div v-if="props.running" class="branch-popup-warn">
                请先停止 Dev Server
              </div>
              <div v-else class="branch-popup">
                <div
                  v-for="b in branches"
                  :key="b.name"
                  class="branch-item"
                  :class="{
                    'branch-item--current': b.is_current,
                    'branch-item--switching': switchingTo === b.name,
                  }"
                  @click="handleCheckout(b)"
                >
                  <span class="branch-item-name">{{ b.name }}</span>
                  <CheckIcon v-if="b.is_current" class="branch-item-check" />
                </div>
              </div>
            </template>
          </t-popup>
        </div>
      </div>

      <!-- 右侧：打包 / 启动 / 停止 / 删除按钮 -->
      <div class="row-actions">
        <t-button
          v-if="!starting"
          shape="circle"
          variant="text"
          :disabled="packaging"
          :title="packaging ? packageStage || '打包中...' : '打包'"
          @click.stop="packageDialogVisible = true"
        >
          <LoadingSpinner v-if="packaging" />
          <DownloadIcon v-else />
        </t-button>
        <t-button
          v-if="!running && !starting"
          shape="circle"
          theme="primary"
          variant="text"
          @click.stop="emit('start', project)"
        >
          <PlayCircleFilledIcon />
        </t-button>
        <t-button
          v-else-if="starting"
          shape="circle"
          variant="text"
          disabled
        >
          <LoadingSpinner />
        </t-button>
        <template v-else>
          <t-button
            shape="circle"
            variant="text"
            @click.stop="emit('openLog', project)"
          >
            <CodeIcon />
          </t-button>
          <t-button
            shape="circle"
            variant="text"
            @click.stop="emit('restart', project)"
          >
            <RefreshIcon />
          </t-button>
          <t-button
            shape="circle"
            theme="danger"
            variant="text"
            @click.stop="emit('stop', project)"
          >
            <StopCircleFilledIcon />
          </t-button>
        </template>
        <t-button
          v-if="!running && !starting"
          shape="circle"
          theme="danger"
          variant="text"
          @click.stop="emit('unbind', project)"
        >
          <DeleteIcon />
        </t-button>
      </div>
    </div>

    <!-- 打包模式选择 -->
    <t-dialog
      v-model:visible="packageDialogVisible"
      header="项目打包"
      width="360px"
      :footer="false"
    >
      <div class="package-dialog">
        <div class="package-hint">
          选择打包产物类型，将使用该项目绑定的 Node.js
          版本执行依赖安装与构建。
        </div>
        <div class="package-options">
          <t-button variant="outline" @click="startPackage('static')">
            静态产物 zip
          </t-button>
          <t-button variant="outline" @click="startPackage('bundle')">
            含依赖可部署包
          </t-button>
        </div>
        <div class="package-hint package-hint--sub">
          静态产物仅包含构建输出目录（默认 dist）；可部署包额外包含
          package.json、锁文件与生产依赖。
        </div>
      </div>
    </t-dialog>

    <!-- 项目设置 Drawer -->
    <t-drawer
      v-model:visible="showSettings"
      placement="bottom"
      header="项目配置"
      size="440px"
    >
      <!-- 加载中 -->
      <div v-if="loadingScripts" class="settings-loading">
        <LoadingSpinner />
      </div>

      <t-form v-else :data="formData" label-align="top" class="settings-form">
        <t-form-item label="默认执行命令" name="selectedScript">
          <t-select
            v-model="formData.selectedScript"
            placeholder="选择 npm script"
            clearable
            filterable
            class="settings-script-select"
            :popup-props="{
              overlayInnerStyle: { maxWidth: 'calc(100vw - 32px)' },
            }"
          >
            <t-option
              v-for="(cmd, key) in scripts"
              :key="key"
              :value="key"
              :label="key"
            >
              <div class="script-option">
                <span class="script-key">{{ key }}</span>
                <span class="script-cmd">{{ cmd }}</span>
              </div>
            </t-option>
          </t-select>
          <!-- 无脚本时，提示用户去下方输入自定义命令名。用 #help 槽渲染在选择框下方 -->
          <template v-if="Object.keys(scripts).length === 0" #help>
            <div class="settings-empty">
              该项目无可用脚本，请在下方输入自定义命令名
            </div>
          </template>
        </t-form-item>

        <t-form-item
          v-if="!formData.selectedScript"
          label="自定义命令名"
          name="customScriptName"
        >
          <t-input
            v-model="formData.customScriptName"
            placeholder="输入自定义脚本名，如 dev"
            class="settings-custom-input"
          />
        </t-form-item>

        <t-form-item
          v-if="formData.selectedScript"
          label="命令前缀"
          name="prefixInput"
        >
          <t-input
            v-model="formData.prefixInput"
            placeholder="可选，如 tauri"
            clearable
          />
        </t-form-item>

        <t-form-item
          v-if="!formData.selectedScript"
          label="自定义启动命令"
          name="customCommand"
        >
          <t-input
            v-model="formData.customCommand"
            placeholder="可选，如 dsh web / pnpm dsh web"
            clearable
          />
          <!-- 用 #help 槽：渲染在 .t-form__controls-content 外面，自动换行到输入框下方 -->
          <template #help>
            <div class="settings-hint">
              设置后 ▶ 将原样执行该命令（在项目目录下），并优先于「默认执行命令 + 命令前缀」
            </div>
          </template>
        </t-form-item>

        <t-form-item label="构建脚本" name="buildScript">
          <t-input
            v-model="formData.buildScript"
            placeholder="可选，默认 build"
            clearable
          />
        </t-form-item>

        <t-form-item label="构建输出目录" name="outputDir">
          <t-input
            v-model="formData.outputDir"
            placeholder="可选，默认 dist"
            clearable
          />
        </t-form-item>
      </t-form>

      <!-- 底部按钮 -->
      <template #footer>
          <t-button variant="outline" @click="cancelSettings">取消</t-button>
          <t-button theme="primary" @click="saveSettings">保存</t-button>
      </template>
    </t-drawer>
  </div>
</template>

<style scoped>
.project-row {
  padding: 0 16px;
}

.project-row :deep(.t-collapse-panel) {
  background: transparent;
}

.row-content {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  padding: 10px 0;
}

.row-left {
  display: flex;
  flex-direction: column;
  gap: 2px;
  min-width: 0;
}

.project-name {
  font-size: 13px;
  font-weight: 500;
  line-height: 28px;
  color: var(--text-h);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
  margin-right: 12px;
}

.name-line {
  display: flex;
  align-items: center;
  gap: 2px;
  min-width: 0;
  min-height: 28px;
}

.edit-trigger {
  flex-shrink: 0;
  opacity: 0;
  transition: opacity 0.15s;
}

.name-line:hover .edit-trigger {
  opacity: 1;
}

.project-name[contenteditable="true"] {
  background: var(--bg);
  outline: 1px solid var(--brand);
  border-radius: 2px;
  padding: 0 4px;
  margin: 0 -4px;
}

.project-path {
  font-size: 11px;
  color: var(--text);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.row-actions {
  display: flex;
  align-items: center;
  gap: 4px;
  flex-shrink: 0;
}

/* 设置表单样式 */
.settings-loading {
  display: flex;
  justify-content: center;
  padding: 40px 0;
}

.settings-form :deep(.t-form__item) {
  margin-bottom: 20px;
}

/* ---- 分支切换 ---- */
.branch-line {
  margin-top: 2px;
}

.branch-trigger {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  font-size: 11px;
  color: var(--text);
  cursor: pointer;
  padding: 1px 6px 1px 4px;
  border-radius: 4px;
  background: var(--bg);
  transition: background 0.15s;
  user-select: none;
}

.branch-trigger:hover {
  background: var(--border);
}

.branch-icon {
  font-size: 11px;
  line-height: 1;
}

.branch-name {
  max-width: 120px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.branch-chevron {
  font-size: 10px;
  opacity: 0.5;
  flex-shrink: 0;
}

.branch-popup {
  display: flex;
  flex-direction: column;
  min-width: 140px;
  max-height: 240px;
  overflow-y: auto;
}

.branch-item {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 6px 12px;
  font-size: 13px;
  cursor: pointer;
  transition: background 0.1s;
  gap: 12px;
}

.branch-item:hover {
  background: var(--bg);
}

.branch-item--current {
  color: var(--brand);
  font-weight: 500;
}

.branch-item--switching {
  opacity: 0.5;
  pointer-events: none;
}

.branch-item-name {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.branch-item-check {
  font-size: 14px;
  flex-shrink: 0;
}

.branch-popup-warn {
  padding: 12px 16px;
  font-size: 13px;
  color: var(--text);
  white-space: nowrap;
}

.settings-script-select {
  width: 100%;
}

.script-option {
  display: flex;
  align-items: center;
  gap: 8px;
  overflow: hidden;
}

.script-key {
  font-weight: 500;
  flex-shrink: 0;
}

.script-cmd {
  font-size: 12px;
  color: var(--text);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.settings-empty {
  font-size: 12px;
  color: var(--text-light);
  margin: 8px 0;
}

/* 自定义启动命令的提示：通过 #help 槽渲染在输入框下方
   外层 .t-input__help 是 TDesign 自带样式（margin: 0、color: placeholder），
   这里用 :deep() 覆盖成项目自定义外观 */
.settings-form :deep(.t-input__help) {
  margin-top: 8px;
  color: var(--text-light);
  font-size: 12px;
  line-height: 1.5;
}

.settings-hint {
  display: block;
  width: 100%;
}

.settings-custom-input {
  margin-top: 8px;
}

.settings-footer {
  display: flex;
  justify-content: flex-end;
  gap: 8px;
}

/* 打包对话框 */
.package-dialog {
  display: flex;
  flex-direction: column;
  gap: 12px;
}

.package-options {
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.package-hint {
  font-size: 12px;
  color: var(--text-light);
  line-height: 1.5;
}

.package-hint--sub {
  font-size: 11px;
}
</style>
