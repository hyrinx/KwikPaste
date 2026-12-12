# 参与贡献

[English](./CONTRIBUTING.md) | 简体中文

感谢你帮助改进 KwikPaste。本指南说明本项目的范围、开发环境、架构边界、质量检查，以及代码和文档贡献的基本要求。

## 项目状态

KwikPaste 已进入正式发布通道。后续变更应直接演进当前应用；涉及已发布用户数据的存储、设置或数据库契约变化时，需要提供
migration 或升级处理。

## 平台范围

KwikPaste 仅支持 macOS 与 Windows。

Linux 不在支持范围内，新增代码、依赖、构建产物和文档都应聚焦 macOS 与 Windows。

## 修改代码前

请先阅读[AGENTS.md](../AGENTS.md)。它是本仓库架构边界、平台范围、编码规范和质量要求的单一真相源。

请尊重当前工作区状态，不要覆盖或回滚并非由你产生的改动。

提交信息使用单行 Conventional Commits，例如 `feat:`、`fix:`、`refactor:` 或 `docs:`。

## 架构

KwikPaste 2.0 用 Rust + GPUI 原生实现，没有 WebView，也没有 Tauri 与 Node：

- `crates/kwikpaste-app` 是 GPUI 应用：窗口与面板、列表与预览、偏好页，以及托盘、快捷键、键盘/鼠标钩子、
  拖出、更新这些平台集成。
- `crates/kwikpaste-core` 是业务与数据契约：剪贴板采集与识别、SQLite 仓储与 FTS、设置、备份、局域网同步。
  它不依赖 gpui，也不该依赖 OS API。
- `crates/kwikpaste-os` 只放需要原生句柄或 OS API 的集成。
- `crates/kwikpaste-ui` 是唯一依赖 gpui-component 的隔离层：主题 token、通用控件、chrome。
- `crates/kwikpaste-updater` 负责检查更新、下载和换包；`crates/kwikpaste-emoji` 是表情面板；
  `crates/kwikpaste-ext-*` 是扩展协议与内置扩展。

打包用 `tools/packager`（cargo-packager 的 Rust 封装）出安装包（NSIS / dmg / 便携 zip），配置在
`tools/packager/src/main.rs`。打包与运行时都是纯 Rust。

## 技术栈

| 维度 | 选型                                                    |
| ---- | ------------------------------------------------------- |
| 桌面 | GPUI（`third_party/gpui/` 里打补丁的版本）              |
| 数据 | Rust、sqlx、SQLite                                      |
| 打包 | `tools/packager`（cargo-packager 0.11.8 + kwikpaste-signer）|
| 构建 | Cargo workspace；Node 只跑 `scripts/ci` 的检查脚本        |
| 质量 | rustfmt、clippy、cargo test、Biome                      |

## 开始开发

### 环境要求

- macOS 或 Windows。
- `rust-toolchain.toml` 指定的 Rust 工具链（`1.96.0`，包含 `rustfmt` 和 `clippy`）。
- Node.js 20 或更高版本：只有 `scripts/ci` 的检查脚本需要。

### 安装依赖

只有打包、发布和脚本守卫需要 Node 依赖：

```bash
```

### 开发运行

```bash
cargo run -p kwikpaste-app
```

### 构建

```bash
cargo build --release -p kwikpaste-app
```

安装包：

```bash
cargo run --release --manifest-path tools/packager/Cargo.toml -- package --target x86_64-pc-windows-msvc --out dist
```

## 质量检查

Rust：

```bash
cargo fmt
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
```

脚本与配置守卫：

```bash
node scripts/ci/check-ui-boundaries.mjs
node scripts/ci/check-release-config.mjs
node scripts/ci/check-release-guards.mjs
node scripts/gpui/vendor.mjs gpui-pre --check
```

JS 文件用编辑器自带的格式化即可（仓库没有配置 JS 包管理器）。

## 仓库结构

```text
crates/kwikpaste-app     # GPUI 应用：窗口、面板、列表、偏好页、平台集成
crates/kwikpaste-ui      # gpui-component 隔离层、主题 token、控件
crates/kwikpaste-core    # 业务与数据契约（不依赖 gpui）
crates/kwikpaste-os      # 原生句柄与 OS API 集成
crates/kwikpaste-updater # 更新检查、下载、handoff 换包
crates/kwikpaste-emoji   # 表情面板
crates/kwikpaste-ext-*   # 扩展协议与内置扩展
extensions/              # 外部扩展源码
third_party/gpui/        # 打补丁的 GPUI 与 gpui-component
packaging/               # NSIS hooks、Info.plist、便携标记
scripts/                 # gpui 供应商脚本、ci 守卫、打包与发版脚本
tools/                   # 平台探针与本地工具
```

## 贡献检查清单

- 除非现有分层明确要求放在别处，业务逻辑、原生能力、数据库访问、存储、设置持久化和平台集成都放在 Rust。
- 界面统一在 GPUI 里画：渲染、交互、动画、选中态。
- 已发布 schema 变更必须新增 migration，不要直接修改已发布 migration。
- 用户可见文案需要同步更新 `zh-CN` 和 `en-US`。
- 托盘、原生菜单、toast 等短文案走各 crate 的 i18n / texts 模块。
- 颜色只能来自 `theme::semantic(cx)` / `theme::components(cx)`，不能在视图里写内联色调。
- 针对改动范围运行检查；触及共享行为或打包配置时，需要扩大验证范围。
