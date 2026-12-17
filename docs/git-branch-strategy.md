# KwikPaste 分支策略

本仓库同时维护自己的开发主线与给上游提 PR 的轨道：两者不在同一分支上混用，避免本地改动污染上游 PR。

## 远程配置

| 远程       | 地址                                       | 角色                               |
| ---------- | ------------------------------------------ | ---------------------------------- |
| `origin`   | `https://github.com/hyrinx/KwikPaste`      | 自己的仓库，日常推送目标           |
| `upstream` | `https://github.com/ManSanDADADA/KwikPaste.git` | 原作者仓库，只读，不要向它推送     |

## 分支双轨

| 分支                        | 含义                                     | 起点            | 生命周期     |
| --------------------------- | ---------------------------------------- | --------------- | ------------ |
| `main`                      | 自己的主干，始终可构建                   | —               | 永久         |
| `dev`                       | 集成分支（可选，多需求并行时使用）       | `main`          | 永久         |
| `feat/<name>` / `fix/<name>` | 自己的功能 / 修复                        | `main`          | 合并后删除   |
| `sync/upstream`             | 上游镜像，只快进、不提交开发             | `upstream/main` | 永久         |
| `pr/<name>-for-upstream`    | 给上游的 PR 分支                         | `sync/upstream` | PR 合并后删除 |

- `main` 永不直接 merge `upstream/main`：上游改动按需 cherry-pick，保持主线历史独立。
- `sync/upstream` 不写代码、不合并回 `main`，只作为查看上游和拉 PR 分支的基线；只有上游强推导致无法快进时才允许 `git reset --hard upstream/main`。
- 功能/修复分支从 `main` 拉出，完成后先 rebase 到最新 `main` 再合并回 `main`，保持主线线性。
- 日常小改动可以直接在 `main` 上提交；需要并行开发、试错或多步改动时使用 `feat/*`、`fix/*`。

## 提交格式

| 场景       | 格式                                                                     |
| ---------- | ------------------------------------------------------------------------ |
| 自己的提交 | Conventional Commits 单行中文，如 `feat(drag): 面板头部整行支持阈值拖动并铺满搜索框` |
| 给上游 PR  | 单个逻辑提交、英文标题、只包含该功能相关的纯净改动                       |

## 核心流程

### 日常开发分支

```bash
git switch main
git switch -c fix/<name>
# 开发并提交
git fetch origin
git rebase origin/main
git switch main && git merge --ff-only origin/main
git merge --ff-only fix/<name>   # 分支已 rebase 到最新 main，可以快进
git branch -d fix/<name>
```

### 同步上游镜像

```bash
git fetch upstream --prune
git switch sync/upstream         # 首次：git switch -c sync/upstream --track upstream/main
git merge --ff-only upstream/main
# 若报 not fast-forward（上游强推）：git reset --hard upstream/main
git switch main
```

### 吸收上游功能/修复

```bash
git fetch upstream
git switch main
git cherry-pick <上游提交hash>   # 按需择优，不整支合并
# 冲突：解决后 git add <files> && git cherry-pick --continue
# 放弃：git cherry-pick --abort
```

### 把功能 PR 给原作者

```bash
git fetch upstream --prune
git switch sync/upstream
git merge --ff-only upstream/main
git switch -c pr/<功能>-for-upstream   # 必须从上游基线拉，不能从 main
git cherry-pick <自己的功能提交>        # 只挑要提交给上游的提交
git rebase -i sync/upstream            # 整理成单个提交并改成英文标题
git push -u origin pr/<功能>-for-upstream
# GitHub: base = ManSanDADADA/KwikPaste:main，head = hyrinx/KwikPaste:pr/<功能>-for-upstream
# 跨 fork 的 PR 需要在 compare 页面选择 compare across forks
```

PR 合并后该分支不会进入 `main` 的历史，确认不再需要后删除本地与远程分支：

```bash
git branch -D pr/<功能>-for-upstream
git push origin --delete pr/<功能>-for-upstream
```
