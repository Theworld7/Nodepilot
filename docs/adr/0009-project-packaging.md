# ADR 0009：应用内项目打包

## 状态

已采纳

## 背景

本应用在 macOS 与 Windows 上运行，用户反馈同一项目在 Windows 上通过 pnpm 打包后产物缺少依赖，而 macOS 正常。差异来源包括：

- pnpm 默认 `isolated` 布局依赖符号链接 / junction，Windows 下部分打包工具不跟随链接，导致传递依赖丢失；
- 复用本机已有的 `node_modules` 会带上另一平台安装的 optional 依赖或残留；
- 不同机器的 pnpm 版本不一致，且可能未按锁文件安装；
- 路径分隔符、大小写与子进程环境差异。

## 决策

由 Rust 后端统一执行「干净构建 + 真实文件打包」，前端仅负责触发与展示进度。

1. 复用项目绑定的 Node 版本：把 `~/.nodepilot/versions/<project.version>/bin`（Windows 为版本根目录）注入子进程 `PATH`，与 `start_dev_server` 共用 helper。
2. 固定包管理器版本：读取 `package.json` 的 `packageManager`，在 Corepack 可用时通过 `corepack <tool>@<version>` 执行；否则回退到 `detect_pm` 检测结果。
3. 按锁文件安装：项目目录执行 frozen 安装（pnpm/yarn `--frozen-lockfile`，npm `ci`），构建脚本默认 `build`，可通过项目配置 `build_script` 修改，输出目录默认 `dist`，可通过 `output_dir` 修改。
4. 两段式产物：
   - 静态产物：构建输出目录内容压缩为 zip；
   - 可部署包：在临时暂存目录内重新执行生产依赖安装（pnpm `--prod --frozen-lockfile --node-linker=hoisted`，npm `ci --omit=dev`，yarn `--production --frozen-lockfile`），与构建输出、`package.json`、锁文件合并后由 Rust `zip` crate 压缩。
5. `--node-linker=hoisted` 生成的 `node_modules` 为真实文件目录，不依赖符号链接；压缩时路径统一使用 `/`。
6. 产物输出到 `~/.nodepilot/packages/<name>-<mode>-<timestamp>.zip`，并扫描 `.node` 原生模块随结果返回，前端提示当前平台限制。
7. 打包日志写入现有按项目路径的日志缓冲，同时推送 `package_progress` 事件。

## 边界

- 不能跨平台搬运含原生模块（`.node`）的产物：Windows 的 `@esbuild/win32-x64` 等只能在 Windows 构建。本方案保证同一平台结果确定、Windows 不缺依赖，不是跨平台交叉打原生模块产物。
- 可部署包要求项目能仅靠构建产物 + 生产依赖运行，纯 `devDependencies` 中的运行时代码不会被带入。
- 未做 monorepo/workspace 特殊处理，仅按单包项目复制根 `package.json` 与锁文件。

## 备选方案

| 方案 | 未采用原因 |
| --- | --- |
| 直接复制项目 `node_modules` | 混入 dev 依赖、平台残留，且 Windows 符号链接问题依旧 |
| `pnpm deploy --prod` | 布局随 pnpm 版本波动，workspace 支持需额外处理，可后续增强 |
| esbuild/ncc 内联依赖 | 对原生模块、资源文件、workspace 支持差 |
| CI / Docker 构建 | 需要外部服务，不符合本机 Rust 后端直接执行的产品形态 |
