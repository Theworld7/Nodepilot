# ADR 0009: 应用内项目打包

## Status
Accepted

## Context

nodepilot 已支持为项目绑定 Node.js 版本并启动 dev server。用户需要在应用内直接打包项目，减少在终端手动操作；同时要消除 macOS 与 Windows 的打包差异 —— 实际遇到过 pnpm 在 Windows 打包后缺少依赖、而 macOS 正常的情况。

差异根因不是构建脚本本身，而是 pnpm 的依赖布局与平台差异：

- pnpm 默认 `isolated` 布局用符号链接/junction 将 `node_modules` 条目指向 `.pnpm` 存储。Windows 下创建或复制符号链接可能降级或失败，打包工具（zip、目录复制、依赖追踪器）不跟随链接时会漏掉传递依赖。
- 平台相关的 optionalDependencies（如 `@esbuild/win32-x64`、`@rollup/rollup-*`、`fsevents`）在不同系统安装/打包时取舍不同，复用本机 `node_modules` 会带上另一平台的产物或残留。
- pnpm 版本不一致、未按锁文件安装，也会让依赖树随机器漂移。

打包需要支持两种产物：

1. 静态产物：项目构建输出（如 `dist/`）压缩为 zip。
2. 可部署包：构建输出 + `package.json` + 生产 `node_modules`，可在目标机器直接运行。

按架构约定（ADR 0001），打包逻辑归 Rust 后端；执行环境为本机 Rust 后端直接调用，复用现有的绑定 Node 版本 PATH 注入方式。

## Decision

### 统一由 Rust 后端打包

新增 `packager` 模块，前端通过 Tauri command 触发，不拼接 shell 命令。

- **Node 版本**：与 `start_dev_server` 一致，将项目绑定的 Node 版本注入子进程 `PATH`（macOS 为 `<版本目录>/bin`，Windows 为版本目录根部，分隔符 `:` / `;`）。将该 PATH 构造逻辑从 `start_dev_server` 抽成共享 helper，供 dev server 与打包复用。
- **包管理器版本固定**：读取 `package.json` 的 `packageManager` 字段，经 Corepack 调用对应版本（如 `corepack pnpm@x`）；字段缺失时回退到现有 `detect_pm` 检测结果。
- **构建配置**：`ProjectBinding` 新增打包相关配置（如构建脚本 `build_script`，默认 `build`），与现有 `default_script` / `command_prefix` 同源。
- **子进程约定**：沿用 `start_dev_server` 的做法；Windows 上加 `CREATE_NO_WINDOW (0x0800_0000)`。
- **进度与日志**：通过 Tauri event 推送打包阶段与进度，日志写入现有按路径缓冲的机制。

### 两段式流程

**1. 构建阶段（项目目录）**

执行依赖安装（`--frozen-lockfile`）与构建脚本，确保锁文件与依赖树严格对应。

**2. 打包阶段（独立输出暂存目录）**

| 模式 | 产物内容 | 依赖处理 |
|------|----------|----------|
| 静态产物 | 构建输出目录（默认 `dist`，可配置） | 无需生产依赖 |
| 可部署包 | 构建输出 + `package.json` + 生产 `node_modules` | 在暂存目录仅放 `package.json` + 锁文件，执行 `pnpm install --prod --frozen-lockfile --node-linker=hoisted` |

关键点：

- **不复用项目目录已有的 `node_modules`**：产物阶段按当前平台和锁文件重新解析安装生产依赖，避免混入 dev 依赖和另一平台的残留。
- **`--node-linker=hoisted`**：暂存目录的 `node_modules` 是真实文件目录，不包含符号链接，zip 打包不会丢依赖。
- **Rust `zip` crate 压缩**：不依赖系统 `zip`/`tar` 命令（Windows 无内置 zip CLI），暂存目录与压缩包内路径统一使用 `/`。

### 产物形态

- 输出位置与文件命名采用统一规则（如项目目录下的产物目录 + 版本/时间戳），由 Rust 侧生成并返回给前端。
- 打包前做预检：锁文件缺失时提示（阻止非 frozen 安装）；可部署包模式可扫描 `node_modules` 中的 `.node` 原生模块并在 UI 提示平台限制。

### 边界

- **不支持跨平台交叉打含原生模块的产物**：Windows 的 `@esbuild/win32-x64` 等只能在 Windows 构建。本方案保证同一平台的打包结果确定、Windows 不缺依赖，不保证在 macOS 上产出 Windows 可运行包。
- 可部署包假设项目仅靠构建产物 + 生产依赖即可运行；`devDependencies` 中的运行时代码不会被带入（与 `pnpm build` 语义一致）。
- monorepo / workspace 的 `workspace:*` 依赖不在首版范围；后续可评估 `pnpm deploy`。

## Consequences

Positive:
- 打包过程完全由 Rust 控制，与现有版本管理、PATH 注入、子进程约定一致
- 产物中的 `node_modules` 为真实文件布局，消除 pnpm 符号链接在 Windows 打包时丢依赖的问题
- 按当前平台重新安装生产依赖，消除跨平台 optional 依赖残留
- 固定 Node 与 pnpm 版本、强制 frozen-lockfile，减少机器间差异
- 不修改项目目录的 `node_modules`，不污染开发环境

Negative:
- 可部署包需要在暂存目录重新安装一次生产依赖，耗时与磁盘占用增加
- 含原生模块的项目无法跨平台产出产物，需要明确告知用户
- 打包产物不包含 `devDependencies`，部分将构建工具或运行时代码误放在 devDependencies 的项目会失败
- 首版不覆盖 monorepo/workspace 场景

## Alternatives Considered

- **直接复制项目 `node_modules` 并跟随符号链接**：实现简单，但会混入 dev 依赖和另一平台的残留，产物不可控。
- **`pnpm deploy --prod`**：适合 monorepo/workspace，但产物布局与 Windows 行为随 pnpm 版本波动；首版采用显式 hoisted 安装更简单可预测。
- **esbuild/ncc 内联依赖**：可绕开 `node_modules` 链接结构，但对原生模块、资源文件、workspace 支持差，不适合作通用默认方案。
- **CI / Docker 构建**：环境最一致，但需要外部服务与网络，不符合「本机 Rust 后端直接执行」的产品选择；只有需要跨平台交叉打原生模块产物时才值得引入。
- **在项目目录直接切换 `node-linker=hoisted` 重装**：会修改用户项目的 `node_modules` 安装形态，影响日常开发，拒绝。
- **前端拼接命令执行**：违背 Rust 后端独占管理逻辑的架构约定（ADR 0001），且难以做跨平台路径、zip 与错误处理。
