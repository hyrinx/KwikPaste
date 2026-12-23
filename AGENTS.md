# AGENTS.md

> 本文件是本项目 AI 编码工具的**单一真相源**。其它工具入口若存在，只应引用本文件，不要重复维护规则。

KwikPaste 是跨平台剪贴板管理器，2.0 起用 Rust + GPUI 原生实现，没有 WebView，也没有 Tauri 与 Node。代码在根 workspace 的 `crates/`，打包在 `tools/packager`（cargo-packager 的 Rust 封装）。1.x 的 Tauri 源码已从 `main` 移除，需要查旧实现时读 `upstream` 或历史提交。

## 工作方式

- 默认用中文沟通；代码标识符、命令和模型名保持原文。

## 快速原则

- **Rust-First**：业务、系统能力、数据库与持久化都在 Rust。
- **仅支持 macOS + Windows**：不要新增 Linux 代码、依赖、构建产物或文档承诺。例外：根 `Cargo.lock` 里上游 crate 在 Linux/wasm cfg 下的传递依赖不算新增，是否真正引入以 `cargo tree --target <4 个发布目标>` 为准；`src-gpui/` 里不得新增 Linux 代码。
- **已发布版本按发布数据处理**：数据结构、配置格式、默认值和 migration 变更必须有明确迁移策略，不再直接覆盖已发布数据契约。
- **主动演进当前项目**：实现新能力时以当前代码、产品需求和平台约束为准，把当前仓库作为唯一实现基线。
- **尊重 dirty worktree**：不要回滚或覆盖非本轮改动；需要动到已修改文件时先读清楚。
- **提交与推送分支策略**：见 `docs/git-branch-strategy.md`（双轨：`main` / `dev` / `feat/*` / `fix/*` 自主开发，`sync/upstream` 镜像上游，`pr/*` 给上游提 PR；`main` 不直接 merge `upstream/main`，只按需 cherry-pick）。未经用户明确要求不要 `git push`。

## 技术栈

| 维度 | 选型                                                            |
| ---- | --------------------------------------------------------------- |
| 桌面 | GPUI（`src-gpui/` 里打补丁的版本，版本在根 `Cargo.toml` 钉死） |
| 数据 | Rust + sqlx + SQLite（FTS5）                                     |
| 打包 | `tools/packager`（cargo-packager 0.11.8 + `kwikpaste-signer`，NSIS / dmg / 便携 zip） |
| 质量 | rustfmt、clippy、cargo test、Biome（只覆盖 scripts 等 JS）        |
| 构建 | Cargo workspace（根 `Cargo.toml`，`members = ["crates/*"]`）；Node 只跑 `scripts/ci` 的检查脚本 |

## 架构边界

**必须在 Rust 实现**

- 剪贴板监听、写回剪贴板、模拟粘贴，以及监听回环抑制。
- 所有数据库读写、SQLite FTS5 搜索、历史记录清理。
- 内容类型识别：URL、email、color、path。
- 窗口定位计算、OS 级键盘钩子、全局快捷键、托盘、自启。
- 图片落盘、缩略图、文件元信息读取、设置项持久化。
- 直接展示给用户的短文案（托盘、原生右键菜单、toast）走各 crate 的 i18n / texts 模块；日志与内部错误上下文不走这里。

## 目录约定

```text
crates/kwikpaste-app     # GPUI 应用（二进制 KwikPaste）：窗口、面板、列表、偏好页、平台集成
crates/kwikpaste-ui      # 唯一依赖 gpui-component 的隔离层；主题 token、控件、chrome
crates/kwikpaste-core    # 业务与数据契约，不依赖 gpui
crates/kwikpaste-os      # 只需要原生句柄或 OS API 的集成
crates/kwikpaste-updater # 更新检查、下载、handoff 换包
crates/kwikpaste-emoji   # 表情面板
crates/kwikpaste-ext-*   # 扩展协议与内置扩展（OCR、翻译）
extensions/              # 外部扩展（wetype、ppocr…）
src-gpui/               # 打补丁的 GPUI 与 gpui-component，改动只能走 patches/ 队列
packaging/               # 打包资源：NSIS 模板（fork 自 cargo-packager）、Info.plist、便携标记 portable.txt
scripts/                 # gpui 供应商脚本、ci 守卫、打包与发版脚本
tools/                   # 平台探针与本地工具（tools/packager：cargo-packager 发布的 Rust 封装）
```

## 常用命令

```bash
cargo run -p kwikpaste-app
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
cargo fmt

node scripts/ci/check-ui-boundaries.mjs
node scripts/ci/check-release-config.mjs
node scripts/gpui/vendor.mjs gpui --check
```

根目录的 `cargo fmt` 不要加 `--all`，否则会连带格式化 `src-gpui`。

改完 Rust 代码固定按 `cargo fmt` → `cargo clippy --locked --workspace --all-targets -- -D warnings` → `cargo test --locked --workspace` 顺序验证，提交前保持 fmt 干净（CI 会跑 `cargo fmt --check`）；批量补格式欠账时单独提交 `style:`，不要混进功能改动。

## Rust 约定

- 仓储与业务函数用 `async`，返回 `Result<T, …>`；可失败的路径不要 panic。
- 错误类型用 `thiserror` 定义，内部传播用 `anyhow`；日志走 `crates/kwikpaste-app/src/health/` 里的 logger。
- Cargo 依赖版本不要写 patch 级完整版本；所有依赖优先写主版本号，如 `"2"`，确需收窄时最多写到 minor，如 `"0.9"`，除非有明确锁定原因。例外：`gpui`、`gpui-platform*`、`gpui-base`、`gpui-component` 必须在根 `Cargo.toml` 用 `=` 精确钉版，并与 `src-gpui` 副本的版本一致（版本对不上时 `[patch]` 会悄悄失效）；只在 GPUI 升级时改。
- `crates/kwikpaste-core` 已与其他 crate 统一使用 workspace 的 edition 2024，但数据契约相关依赖的版本必须保守：`sqlx` 及其 `libsqlite3-sys`（SQLite 版本、迁移校验和）、serde 系、`chrono`、`blake3`（去重指纹）都不要随手升级，改动前先确认已发布数据兼容。
- SQL 用 `sqlx::query` / `query_as`，不用 `query!` 宏，避免维护离线缓存。
- 已发布版本的 schema 变更必须新增 migration；已发布 migration 不回改。
- `*.sql` 不加任何 `eol` / `-text` / `binary` 规则，也不引入带 `ignored-chars` 的 `sqlx.toml`：已发布版本在 Windows 存 CRLF 校验和、在 macOS 存 LF，任何一种都会让存量用户启动失败。
- 改 schema 时同步检查所有 `SELECT`、`INSERT`、`UPDATE`、`bind`、测试结构体字面量；`query_as` 字段不匹配可能表现为 UI 空结果。
- 表必须有 `created_at` / `updated_at`，类型 `TEXT NOT NULL`；剪贴板 `updated_at` 表示内容重新使用时间，收藏、置顶、备注等元数据更新不要刷新它。
- 平台代码用 `#[cfg(target_os = "macos")]` / `#[cfg(target_os = "windows")]` 隔离；新增能力两端同步实现，或显式标注 TODO。
- 文案必须同步补齐 `zh-CN`（默认）和 `en-US`。

## 通用代码规范

- 非显然函数 / 方法上方写文档注释：TS/JS 用多行 JSDoc，Rust 用连续 `///`；getter/setter、显然一行包装、纯字面量常量可省。
- 优先早返回，避免把主流程包进嵌套 `if`。
- 变量声明、副作用、不同语义阶段和 `return` 前用空行分组。
- 函数体内少写注释；只解释隐藏约束、反直觉行为或规避原因。
- 不写历史残留注释，不引用 TODO 阶段号或外部行号。
- 不做超出当前需求的抽象、兼容垫片或提前优化。
- 提交信息用单行 Conventional Commits，如 `feat:`、`fix:`、`refactor:`、`docs:`。
- `src-gpui/` 是上游原样源码加补丁，不受 rustfmt、clippy 和注释语言约束；改动只能走 `src-gpui/patches/` 补丁队列，改动处加 `[kwikpaste patch NNNN]` 注释。
- 改 UI 后必须实际操作验证主路径与边界，不只靠类型检查。

## GPUI 布局与约束

**布局**

- 根 `Cargo.toml` 是 workspace（`members = ["crates/*"]`，排除 `src-gpui`），锁文件是根 `Cargo.lock`。
- `crates/kwikpaste-app`：GPUI 应用，二进制名 `KwikPaste`；需要 `gpui::*` 类型的代码都在这里。
- `crates/kwikpaste-ui`：唯一依赖 gpui-component 的隔离层，应用只经它使用 gpui-component，窗口经它的 `open_window` 打开。
- `crates/kwikpaste-core` 不依赖 gpui，也不依赖 OS API；只需原生句柄或 OS API 的集成放 `crates/kwikpaste-os`。
- `src-gpui/`：打了补丁的 GPUI crate 与 gpui-component（浮层的描边环和阴影由应用主题提供）。`upstream.json` 记版本、sha256 和补丁顺序；用 `node scripts/gpui/vendor.mjs <crate>` 重建，加 `--check` 校验与“原版 + 补丁”逐字节一致。

**约束**

- 永不调用 `activate_window()`、`Window::resize()`、`toggle_fullscreen`，不用 `focus: true` 创建窗口：Windows 面板靠“不激活”工作。
- Windows 平台由应用自己调用 `gpui_windows::WindowsPlatform::new` 创建（拿到 `Result`），不调用 `gpui_platform::application()`。
- `line_clamp(n)` 必须配 `.text_ellipsis()` 或 `.truncate()`。
- 渲染与事件回调里不得 panic（进程会直接以 0xC0000409 退出）；可失败的路径返回 `Result` 并写日志。
- release 是 `panic = "abort"`：任何线程上的 panic 都会终止进程。后台线程与任务同样不得 panic，可失败的路径一律返回 `Result`。
- 不引入 gpui-wry 或任何 WebView。
- 仓库根目录不放 `.cargo/config.toml`：改 `RUSTFLAGS` 会让整个依赖树的指纹失效，全量重编。
- release profile 不开 `debug-assertions`。
- 原生界面的颜色只能从 `theme::semantic(cx)` / `theme::components(cx)` 读取；新增颜色或状态必须先进入 palette 或组件 token，不能在视图里写内联色调。
- 自测入口必须同时满足 `--selftest-*` 参数和 `KWIKPASTE_SELFTEST=1`。
- `CoreHost` 作为 GPUI `Global` 只在 `platform::host` 的启动路径赋值一次；主面板、偏好页、录入窗口等所有视图经 `core_host::core(cx)` 只读消费同一实例，不在窗口或视图里另建 core。约束说明见 `crates/kwikpaste-app/src/core_host.rs` 模块文档。

## 外部文档

