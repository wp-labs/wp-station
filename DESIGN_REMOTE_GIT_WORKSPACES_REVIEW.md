# Station 远程 Git 工作区与三项目隔离设计评审

**状态：** 设计评审稿，未改动业务代码
**范围：** 以 CNB Git 仓库替代 Station 对 Gitea 的运行时依赖；支持 `wparse`、`wfusion-sec`、`wfusion-metrics` 三个隔离工作区；Station 修改走草稿分支，发布时合并到 `main`；定时获取 `main` 并刷新草稿与 diff。

## 1. 评审结论

方向可行，但不能只把 Gitea URL 替换成 CNB URL。Station 当前把“配置工作区”和“运行时类型”都用 `SystemKind` 表示，并假设每个系统固定由 `models`、`infra` 两个独立仓库组成。新需求改成三个工作区，其中 WParse 仍是两个仓库，两个 WFusion 工作区各自是一个包含 `conf/connectors/models/topology` 的完整仓库。需要先引入独立的工作区身份与仓库映射，再迁移保存、同步、diff、发布、设备、沙盒和前端上下文。

推荐的核心规则：

1. 四个远程仓库的 `main` 是上游共享基线；Station 启动后 clone/fetch 远端，不读历史 Gitea 仓库，也不在启动时用默认配置覆盖远端内容。
2. Station 的保存、删除、导入等写操作只提交并推送到各工作区的 `station/draft` 分支。定时任务获取 `main`，在无冲突时把上游提交合入草稿；有冲突时保留两边提交并暂停该工作区的写入和发布。
3. 发布时冻结草稿 commit，生成不可变发布候选；把候选合入最新 `main`，以普通 fast-forward/CAS 推送，禁止 force-push；合并与 tag 均成功后才调用设备部署接口。
4. 三个工作区使用不同本地目录、Git remote、数据库归属、草稿、发布记录、设备集合与沙盒目录。`wfusion-sec` 和 `wfusion-metrics` 的运行时家族都是 WFusion，但配置内容和发布状态互不共享。
5. WParse 的“models + infra”是两个 Git 仓库，Git 本身无法对两个远端 ref 做原子提交。Station 必须以发布事务记录逐仓库推进状态；若只推进了一部分，不回滚已推进的 `main`，而是阻止设备部署并提供可重试的恢复流程。

**评审意见：有条件通过。** 在开始实现前，应确认 WFusion 两个仓库的命名/来源、CNB clone 地址和凭据方式，以及旧 WFusion 设备的归属。第三节列出目前可从需求推断的映射和需确认项。

## 2. 当前实现与新目标的差异

### 当前实现

- `src/utils/system/layout.rs` 只定义 `wparse`、`wfusion` 两种 `SystemKind`，并固定映射到四个本地目录：WParse models/infra、WFusion models/infra。
- `src/server/sync/setup.rs` 启动时通过 Gitea API 检查仓库；按 `repo_startup_strategy` 选择 Gitea 或本地内容，并可能初始化默认配置。
- 配置/规则保存先写当前工作区文件，再调用 `src/server/sync/*` 提交并推到 Gitea；草稿发布记录按 `system` 更新。
- `src/server/release/diff.rs` 使用 Gitea 客户端，固定对比远端 `main`/tag；发布为 models、infra 两组分别打 tag。
- 发布后台仍按设备维度排队；WFusion 设备接口通过 `group=models|infra` 应用 tag。全量发布先 models 后 infra。
- `web/src/contexts/SystemContext.jsx` 和 `web/src/services/system.js` 只提供 `wparse`、`wfusion` 两个选择；大量 service/API 将 `system` 作为隔离键。
- 设备和发布等表已记录 `system`，但该字段既用于筛选工作区，也隐式决定使用 WParse 或 WFusion 运行时服务。

### 目标实现

| 项目 | 当前 | 目标 |
| --- | --- | --- |
| 工作区 | `wparse`、`wfusion` | `wparse`、`wfusion-sec`、`wfusion-metrics` |
| Git 来源 | Station 的本地 Gitea 仓库 | 配置的四个远程 Git URL；运行时不依赖 Gitea API |
| Station 写入 | 当前工作分支/main，同步到 Gitea | 仅写入对应远程 `station/draft` 分支 |
| 外部 Git 更新 | 保存时尝试 pull 后重推 | 定时 fetch `main`，可自动合并则刷新草稿；冲突时停写、停发并报告 |
| 发布 | 对 models/infra 仓库打 tag 后发设备 | 冻结草稿快照，合入 main、创建不可变 tag，再按设备/组发布 |
| WFusion 仓库 | 每个系统两个仓库 | sec、metrics 各一个完整四层目录仓库 |
| WFusion 运行时 | 一个系统身份 | 两个独立工作区，共用 WFusion 运行时适配器 |

## 3. 四仓库映射与初始化内容

| 工作区 | 仓库角色 | 远端地址 | 初始化内容来源 | 仓库根预期内容 |
| --- | --- | --- | --- | --- |
| `wparse` | infra | `https://cnb.cool/dy-sec/jingang-cust/zone-alpha/center-infra-alpha` | `/Users/wensiwei/Projects/warp-rule-online/center-infra-alpha` | `conf/`、`connectors/`、`topology/` |
| `wparse` | rules/models | `https://cnb.cool/dy-sec/jingang-cust/wist/wp-rules-center` | `/Users/wensiwei/Projects/warp-rule-online/wp-rules-center` | `models/` |
| `wfusion-sec` | 单体项目仓库 | `https://cnb.cool/dy-sec/jingang-cust/wist/wf-rules-sec` | `/Users/wensiwei/Projects/wfusion-rule` 的初始副本 | `conf/`、`connectors/`、`models/`、`topology/` |
| `wfusion-metrics` | 单体项目仓库 | `https://cnb.cool/dy-sec/jingang-cust/wist/wf-rules-metrics` | `/Users/wensiwei/Projects/wfusion-rule` 的另一份初始副本 | `conf/`、`connectors/`、`models/`、`topology/` |

本地路径都已存在。两个 WFusion 仓库可从同一个初始目录复制，但复制后必须成为两个独立 Git 仓库/远端；不能共用 `.git`、本地工作树或后续分支。两个仓库首次提交内容可以相同，之后各自演进。

需求原文把两个 WFusion 仓库都写成了 `wf-rules-metrics`；上表按给出的 CNB URL 推断为 `wf-rules-sec` 与 `wf-rules-metrics`。这项映射应在建仓和首次推送前确认。

本地 Gitea 可以用作一次性的建仓/迁移夹具，或作为本机 Git 传输测试服务器；Station 的新配置不能再要求 Gitea API、Gitea 用户或 Gitea 的仓库命名规则。Station 只通过通用 Git remote 操作仓库。正式 URL 应使用实际可 clone/fetch/push 的 Git 地址（必要时带 `.git`），不能只凭浏览器 URL 推断其 Git 协议可用。

## 4. 身份模型：工作区和运行时类型分离

这是实现前必须完成的基础调整。

- **WorkspaceId（工作区身份）**：`wparse`、`wfusion-sec`、`wfusion-metrics`。用于 URL、配置文件路径、仓库选择、设备归属、发布、草稿、diff、沙盒和数据查询隔离。
- **RuntimeKind（运行时家族）**：`wparse`、`wfusion`。用于选择 WarpParse/WFusion 健康检查、部署请求及沙盒执行器。
- 映射固定为 `wparse → WParse`，`wfusion-sec → WFusion`，`wfusion-metrics → WFusion`。

不要把 `wfusion-sec`、`wfusion-metrics` 当成新的运行时协议，也不要让两者共用 `system=wfusion` 的记录筛选条件。发布 API 收到的工作区必须一直传到设备筛选、发布记录、Git 操作和异步任务中；只在调用运行时服务时转换成 `RuntimeKind::Wfusion`。

建议 API 和前端逐步把 `system` 请求参数替换为 `workspace`，取值使用上表工作区 ID；保留旧参数仅作迁移兼容。旧 URL 中 `system=wfusion` 无法确定是 sec 还是 metrics，不能静默路由到一个工作区并执行写入/发布。应展示一次迁移提示并要求用户选定新工作区；明确选择后更新 URL/localStorage。

## 5. Git 配置、目录和权限

### 配置项

四个仓库 URL 作为启动配置注入，建议使用 `config-rs` 已支持的环境变量覆盖：

```text
WP_STATION__REPOSITORIES__WPARSE_INFRA_URL=https://cnb.cool/dy-sec/jingang-cust/zone-alpha/center-infra-alpha.git
WP_STATION__REPOSITORIES__WPARSE_MODELS_URL=https://cnb.cool/dy-sec/jingang-cust/wist/wp-rules-center.git
WP_STATION__REPOSITORIES__WFUSION_SEC_URL=https://cnb.cool/dy-sec/jingang-cust/wist/wf-rules-sec.git
WP_STATION__REPOSITORIES__WFUSION_METRICS_URL=https://cnb.cool/dy-sec/jingang-cust/wist/wf-rules-metrics.git
WP_STATION__GIT__USERNAME=<机器人账号>
WP_STATION__GIT__TOKEN=<由部署 Secret 注入的访问令牌>
WP_STATION__GIT__MAIN_BRANCH=main
WP_STATION__GIT__SYNC_INTERVAL_SECONDS=300
```

四个 URL 是四项必要配置；用户名/token 是私有仓库认证配置，不能写入 `config.toml`、日志或浏览器。Station 只需仓库读写权限；token 不能有组织管理、仓库删除等无关权限。配置缺失或 URL 无法访问时，启动健康状态应明确标为 Git 未就绪，不能偷偷回退到旧 Gitea 或默认文件。

需确认 CNB 支持的认证方案。优先由 Git credential callback 在请求时注入 token，保持 `.git/config` 中的 `origin` 不含用户名密码；禁止把认证 URL 写入 remote、错误消息或日志。若运行环境只能用 deploy key，也需要四仓库对应的最小权限密钥配置。

### 本地工作树布局

建议取消 `gitea/` 命名，改用例如：

```text
project_repos/
  wparse/
    infra/       # center-infra-alpha 的 clone
    models/      # wp-rules-center 的 clone
  wfusion-sec/   # 一个完整项目仓库
  wfusion-metrics/ # 一个完整项目仓库
```

新 `WorkspaceLayout` 应显式描述物理仓库，而非假设每个系统有两棵 Git 根目录。WParse 的规则文件映射到 models 仓库，配置映射到 infra 仓库；WFusion 两个工作区的 `models/`、`conf/`、`connectors/`、`topology/` 均映射到同一个仓库根下的对应目录。需要审查 `src/utils/project_fs/*` 和所有拼接仓库根路径的代码，避免把 WFusion 的路径变成 `models/models` 或 `infra/conf`。

启动过程不应删除已有工作目录再 clone。先检查工作树/refs，远端变更通过 fetch+安全合并更新；本地存在无法识别的改动时进入 `LOCAL_DIRTY` 状态并拒绝覆盖，留给管理员检查。运行时读配置只读当前已同步到指定 ref 的文件。

## 6. 分支、同步和发布流程

### 分支约定

每个仓库均使用：

- `main`：CNB 上游主线。外部开发者可按仓库权限更新；Station 定时获取它。
- `station/draft`：Station 当前工作分支，远端长期保存。Station 的配置保存/删除/导入都提交并推送到该分支，不推 `main`。
- `station/release/<release-id>`：一次发布冻结的候选分支，发布期间不可改写。它记录此次校验和设备部署所使用的精确 commit。
- `vX.Y.Z`：发布 tag，创建后不可移动。WParse 同一次全量发布在两个仓库各创建同名 tag；WFusion 的单体仓库只有一个 tag，设备 API 仍按 `models` / `infra` group 应用该快照中的对应区域。

草稿分支名称可按工作区带前缀（如 `station/draft/wfusion-sec`），以便同一仓库服务器和本地镜像中容易识别；无论命名方案如何，不能让 sec/metrics 共享一个远端分支。

### 启动

1. 解析并校验四个 URL、认证、目标分支和仓库目录结构。
2. 对每个远端 fetch `main` 与 Station 草稿分支；没有草稿分支时，仅从当前 `main` 创建草稿分支，不创建/覆盖 `main`，也不自动写默认配置。
3. 记录 `main` SHA、草稿 SHA、最后同步时间和 Git 状态。初次接入建立“迁移基线 SHA”，后续 diff 可从这份基线开始；它不伪装成一次成功部署。
4. 若远端暂时不可达，可提供缓存只读页面和明确的 `REMOTE_UNAVAILABLE` 状态；保存与发布禁用，直到 fetch/push 恢复。不得把旧 Gitea 或本地旧目录作为隐式主数据源。

### 保存配置

1. 以 `workspace_id + repo_id` 获取写锁；检查没有未解决冲突、草稿分支存在且远端状态已知。
2. 写入该工作区映射的文件，运行现有格式/组件校验；以原子文件替换避免半写文件。
3. 只提交变化文件到 `station/draft`，提交消息包含操作类型/文件路径，不含敏感配置值；推送草稿分支。
4. Git push 成功后刷新 Station 草稿记录和知识库缓存（若适用），并写操作日志。若 Git 成功但数据库写入失败，按 commit SHA 重试重建状态；不能把 Git 成功回滚成数据丢失。
5. 若远端草稿比本地新，先 fetch/合并；无法快进或存在冲突时拒绝写入并提供冲突状态，不用 `pull` 自动覆盖。

### 定时获取 main

定时器按可配置间隔（建议默认 300 秒）对四个仓库分别执行 fetch，并在工作区状态记录上游 `main` SHA。

- `station/draft` 没有 Station 独有提交：安全 fast-forward 到新 `main`。
- 草稿有独有提交且能无冲突合并：把新 `main` 合入草稿，生成 merge commit，推送草稿分支；`main` 不变。
- 有冲突：不选择 ours/theirs、不丢弃任一分支；保留 `main` 与草稿提交，记录冲突路径、两边 SHA、错误和时间，状态置为 `CONFLICT`。该工作区禁止保存和发布，其他两个工作区继续运行。
- 远端草稿被其他 Station 实例或开发者推进：重新 fetch 后用远端草稿作为协作输入，能安全合并则继续，否则进入冲突状态；不能强推覆盖远端草稿。
- 定时任务不创建版本 tag、不发布设备、不写操作日志中的用户操作记录。

冲突可由专业人员在 CNB 或本地 Git clone 的 `station/draft` 分支解决并推送；Station 下一轮 fetch 验证该分支已包含最新 `main` 后恢复。至少要在 UI 显示冲突文件、两侧 commit、处理状态和操作说明。V1 不要求实现通用三方合并编辑器，但不能只报“同步失败”而隐藏冲突详情。

### 发布与合并

1. 同一工作区只允许一个发布事务处于合并/部署进行中；冻结当前草稿 SHA，并对该工作区加发布锁。
2. 发布前立即 fetch `main`，不依赖上一次定时任务。若 `main` 已变化，先同步到草稿；需要冲突处理则取消本次发布准备，不使用陈旧快照。
3. 对被发布的每个仓库创建不可变 release 分支/候选 SHA，校验实际候选内容并把 `expected_main_sha` 与候选 SHA 写入发布事务。
4. 在 release 分支上把候选合入当时最新 `main`，确保为可快进推进；使用普通 push/CAS 更新 `main`。若远端 `main` 在期间被推进而 push 被拒绝，重新 fetch、合并、重新校验候选；禁止 force-push、禁止自动重写他人的 main commit。
5. 为合并后的精确 SHA 创建并推送 tag。远端 tag 已存在时，只允许它指向同一 SHA；若指向不同 SHA，停止并报告版本冲突，不能覆盖 tag。
6. 所有本次所需 repo 的 main/tag 都完成后，才创建/推进设备 `release_targets` 并调用 WarpParse/WFusion 部署 API。设备发布和版本状态仍按每台设备保存。
7. 设备全成功后，更新对应工作区/发布组的 `last_successful_commit`；只有 Git main 合并成功但设备发布失败时，不更新成功基线，发布记录标记为部署失败/部分失败，可对同一不可变版本重试。

**多仓库一致性：** WParse 全量发布涉及 models 与 infra 两个独立远端，无法做到跨仓库原子 push。新增发布仓库明细，逐个保存 `PREPARED → MAIN_PUSHED → TAG_PUSHED` 状态。任一仓库只要已推进 main，就不自动回滚；未完成仓库和 tag 允许幂等重试；在全部仓库的 main/tag 推进完成前，不通知设备。若第二个仓库失败，详情显示“Git 提升部分完成，设备尚未发布”，保留候选和锁定/重试入口，避免形成看似全成功的版本。

WFusion 的 models/infra 操作指向同一个仓库和 commit。全量设备发布仍按 models → infra 顺序执行，但只生成一个仓库 tag；不能对同一仓库创建互相冲突的“models tag”和“infra tag”。若只发布一个组，设备 group 参数限制运行时应用范围，Git tag 表示完整 repo snapshot。

## 7. Diff、版本和历史

### Diff 的基线

- 草稿 diff 左侧是最近一次成功部署的精确 Git commit；右侧是当前工作区 `station/draft` commit。不能用可变 `main HEAD` 代替草稿，也不能只比较最新 tag 名称。
- 定时同步成功后，草稿 diff 会自然包含尚未部署的外部 `main` 改动，以及 Station 自己的改动；页面另外展示 `main` SHA、草稿 SHA、同步时间和是否存在上游待合并/冲突。
- 发布详情 diff 使用冻结的 release candidate SHA 与该工作区/发布组的最近成功 commit，不随之后的 Station 保存或新的 `main` commit 改变。
- WParse 的 models、infra 各自对比对应仓库；WFusion 的组内 diff 在单体仓库中按 `models/` 或 `conf/`、`connectors/`、`topology/` 等实际目录过滤。排除 `.run`、生成产物等规则应集中配置。
- 首次接入没有新仓库发布记录时，以初次连接时记录的迁移基线 SHA 作为展示比较起点，并标记“迁移基线”；不宣称它是已经部署成功的版本。

### 旧数据

“不关心历史 Gitea”表示新版本不再查询/写入旧 Gitea，但 Station 数据库中的设备、发布、还原、沙盒历史不能因此被覆盖或误归属。

- 保留历史记录，增加来源/兼容标记；若旧 tag 不在新 CNB 仓库中，旧发布详情仍可查看 Station target 结果，但 diff 显示“旧 Gitea 标签不可用于新仓库比较”。不能按同名版本误命中新仓库的 tag。
- 旧 `wfusion` 历史行保留为 legacy workspace，不放进三个新工作区的草稿/发布筛选。不得自动认定它属于 sec 或 metrics。
- 旧 `wfusion` 设备需要管理员逐台归入 `wfusion-sec` 或 `wfusion-metrics`；迁移期间禁止这些设备参与新工作区发布，直到明确归属。
- `wparse` 历史可按 workspace id 原样保留；如果旧发布 SHA/tag 缺失，按 legacy diff 规则展示。

### 建议持久化的数据

至少需要以下信息，避免把 Git ref 状态塞进自由文本 `pipeline`：

1. 工作区同步状态：workspace、repo、main SHA、draft SHA、迁移基线 SHA、最后成功发布 SHA（必要时按 release group）、最后同步时间、状态、错误/冲突摘要、租约/锁信息。
2. 发布仓库明细：release id、repo id、候选 SHA、合并前 main SHA、最终 main SHA、tag、推送阶段状态、错误与重试次数。
3. 发布主记录和设备 target 关联 workspace；target 继续按 workspace 内设备的 models/infra 操作状态执行。

可先做固定三工作区/四 repo 的静态配置，不建议做成通用动态项目插件系统；但 Git repo 映射和 workspace layout 应抽象成明确的结构，避免继续把 repo 选择硬编码进大量业务分支。

## 8. 三工作区页面/API 隔离

顶部切换器提供 `wparse`、`wfusion-sec`、`wfusion-metrics`。选择值作为 URL query 和 localStorage 状态保存；切换后路由组件的数据缓存需按 workspace key 重建/失效，避免短暂显示上个工作区内容。

以下功能均需以 workspace 为过滤/授权边界，而不只是更换页面标题：

- 规则、配置、知识库、接入概览及所有格式化/校验/模板接口。
- 设备列表、连接新增编辑、在线健康检查、发布选择设备。
- 发布列表、详情、草稿、diff、重试、还原和版本号生成。
- 沙盒任务、运行目录、进程端口、样例/输出文件。
- 导入/导出、项目摘要以及异步 AI/辅助任务中的 workspace 上下文。

后端每个请求先验证 workspace，再按 WorkspaceLayout 定位 Git 工作区；列表/修改/删除不能通过只传一个 release id 或 device id 跨工作区访问。发布请求必须校验 `release.workspace_id == selected_workspace` 且所有 device 的 workspace 一致。后台健康检查按设备实际 `RuntimeKind` 调用服务，但结果写回仍保留 WorkspaceId。

国际化文案需要同步中英文。版本信息、运行时 API 适配继续展示两个运行时家族即可；三个工作区标签独立显示。

## 9. 数据库迁移和故障安全

数据库的 `system` 目前承载两种语义。建议新增 `workspace_id` 并逐步从 API/查询转用；`runtime_kind` 可按 workspace 派生，不必在每张表冗余保存。至少审查设备、发布、还原任务、沙盒和异步辅助任务的外键与查询索引。

迁移策略：

1. `wparse → wparse` 可自动回填。
2. 旧 `wfusion` 的发布/还原/沙盒历史回填为 `wfusion-legacy`，仅历史查询，不出现在活动切换器。
3. 旧 `wfusion` 设备先标为待人工归属；完成设备归属前不允许新发布。
4. 旧 `/api?...system=wfusion` 兼容只用于读取 legacy 或返回明确迁移提示；不得静默转换为 sec/metrics。
5. 迁移本身不清空 Station 数据库、不改设备 Token、不自动删除本地 `gitea/` 目录。确认新远端稳定后，旧目录由单独归档步骤清理。

故障保护规则：

- Git 网络/认证失败：允许已有缓存只读；禁止修改、发布与成功基线推进。
- main 更新与草稿冲突：仅阻断发生冲突的工作区，不影响另外两个。
- 草稿 push 成功、数据库刷新失败：通过 SHA 对账恢复数据库投影；不要重复生成不相关 commit。
- main push 成功、tag push 失败：保留发布事务为 `TAG_PENDING`，重试相同 SHA 的 tag；不调用设备。
- tag 已存在但指向错误 commit：停止发布并要求人工处理，不 force update。
- main 推进成功、跨 repo 后续步骤失败：记录 saga 进度，幂等续跑；禁止假装回滚或更新 last-success。
- 多实例 Station：按 workspace/repo 获取数据库租约或分布式锁，所有远端 ref 更新再使用 expected SHA 做 compare-and-swap；本机 Mutex 不能作为唯一并发保护。
- 日志只记 workspace、repo alias、branch、短 SHA、状态；不得记录令牌、带认证信息的 URL 或完整敏感配置。

## 10. 本地初始化与三实例联调验收

### 四仓库 Git 夹具

1. 在本地 Gitea 建立四个同名仓库：`center-infra-alpha`、`wp-rules-center`、`wf-rules-sec`、`wf-rules-metrics`。本地 Gitea 仅用于一次性迁移/联调夹具，不是 Station 的生产依赖。
2. 将两个 WParse 本地目录分别作为 infra、models 仓库初始内容；从 `/Users/wensiwei/Projects/wfusion-rule` 复制两份内容，分别初始化为 sec、metrics 仓库。
3. 检查四个仓库的 `main` 初始提交和目录结构，特别确认两个 WFusion 仓库都在各自根下包含 `conf/connectors/models/topology`。排除不应发布的 `.run`、本地数据、日志、密钥和构建产物。
4. 测试运行时配置把四个 URL 指向本地 Gitea 的四个仓库；验证 clone、fetch、draft branch push、main promotion 和 tag push。CNB URL 单独在部署配置中使用。

### 三个运行实例

以 `/Users/wensiwei/Projects/wp-wf-work` 作为隔离测试目录，将 `/Users/wensiwei/Projects/wp-wf-work/wfusion-rule` 复制成 `wfusion-sec` 和 `wfusion-metrics` 两个独立运行目录。源目录保留不动；两个副本必须使用不同 `.run`、数据目录、管理 API/输入/输出端口，不可共享进程状态或写文件路径。在各自 `conf/` 中设置不同的监听端口并单独启动、检查运行状态 API。

Station 连接管理中分别添加一个 WParse 设备、一个 WFusion-sec 设备、一个 WFusion-metrics 设备，三者分配各自的 workspace、host/port 和 token。发布三份内容后，逐实例核对：

- Station 规则/配置读取的是正确远端和对应草稿 commit。
- WParse 的 infra、models 分别同步到正确 repo；WFusion-sec/metrics 的四类目录只同步到各自单体 repo。
- 三个设备配置版本/tag 与设备工作区一致；切换页面不会读到另一工作区文件或设备。
- 三个运行进程端口不冲突，独立健康检查成功，实际运行配置来自对应目录。

### 必测场景

| 场景 | 验收结果 |
| --- | --- |
| 首次启动、草稿分支不存在 | 从指定 main 建立草稿；没有默认配置覆盖，没有旧 Gitea 回退 |
| Station 修改配置 | 新 commit/push 只出现在对应 workspace 的 `station/draft`；`main` 未改变 |
| 外部提交 main | 在一个同步周期后能看到新 SHA；无冲突时草稿合入并 diff 更新 |
| 同文件冲突 | 保留两边 SHA，显示冲突文件；只阻断该 workspace 的保存/发布，不覆盖内容 |
| WParse 全量发布第二个 repo 暂时失败 | 展示 Git 部分提升、设备未调用；恢复连接后能从对应阶段幂等重试 |
| 远端 main 在发布准备后再次前进 | CAS/push 失败后重取并重新合并校验；无 force-push |
| tag push/设备发布失败 | tag 不移动；失败设备可重试；未成功部署的 commit 不成为成功 diff 基线 |
| sec/metrics 同时编辑/发布 | repo、branch、版本、设备和 diff 相互独立，不能跨工作区访问 |
| Station 重启/网络暂断 | 从远程 refs 恢复状态；缓存只读，远端恢复后继续同步 |
| 旧数据库升级 | 数据/Token/历史不丢失；旧 WFusion 设备没有未经确认地归到 sec 或 metrics |

## 11. 实施顺序建议

1. **配置与 Git 适配层**：四 URL + Secret、通用 Git ref 操作、工作区布局、启动健康状态；移除 Gitea API 初始化/默认覆盖。
2. **工作区身份迁移**：WorkspaceId/RuntimeKind 拆分、数据库兼容迁移、设备归属、API workspace 参数与前端三选项。
3. **草稿与定时同步**：station/draft 的 commit/push、周期 fetch/merge、冲突状态与可观测性、基于 commit SHA 的 diff。
4. **发布事务**：冻结候选、main CAS promotion、tag 幂等、WParse 多仓库 saga、按设备 target 发布、成功基线更新。
5. **本地四仓库/三实例验收**：先用本地 Gitea 夹具验证通用 Git，再按指定 `wp-wf-work` 路径启动两个独立 WFusion 副本，并执行第十节矩阵。
6. **退役旧 Gitea 数据**：新路径稳定后移除旧配置文档和代码依赖；归档/清理旧本地仓库另行执行，不纳入启动副作用。

## 12. 评审待确认项

开始写实现前需要明确：

1. WFusion 两个仓库按 CNB URL 命名为 `wf-rules-sec`、`wf-rules-metrics` 是否正确；当前按此假设编写。
2. 给出的 CNB URL 能否直接 Git clone/push，仓库默认分支是否为 `main`，Station 部署环境用哪种最小权限认证 Secret。
3. CNB 的 `main` 是否允许 Station 机器人直接 fast-forward 推送。如果要求 Pull Request/审核合并，需要额外确认 CNB Merge Request API；普通 Git transport 本身不创建 MR。
4. 旧 Station 数据库中的 WFusion 设备分别属于 sec 还是 metrics。建议人工明确映射，不能按名称猜测。
5. “两个 WFusion 仓库从同一 `wfusion-rule` 初始化”是否确认；完成初始复制后，两份应独立演进。
6. 同步间隔是否采用建议默认 300 秒，是否需要在 UI 手动“立即同步”入口。

在这些选择完成前，可以实现无破坏性的通用 Git 适配和工作区模型设计，但不应自动迁移旧 WFusion 设备、不应自动写远端 main，也不应删除旧 Gitea 工作目录。

## 参考实现入口

本次设计根据当前代码导航和实现梳理，主要联动点如下：

- 后端设置/启动：`src/server/setting/*`、`src/server/app/boot.rs`
- 固定系统与仓库布局：`src/utils/system/layout.rs`、`src/utils/project_fs/*`
- Gitea 同步及初始化：`src/server/sync/*`、`crates/gitea/*`
- 保存后的同步/草稿刷新：`src/server/config/write.rs`、`src/server/project/mod.rs`、规则保存相关 `src/server/rules/*`
- 发布、diff、回滚：`src/server/release/*`、`src/db/release/*`、`src/db/release_restore.rs`
- 设备归属/运行时类型：`src/db/device.rs`、`src/server/device/*`、`src/utils/system/client_wfusion.rs`
- 沙盒工作区：`src/server/sandbox/*`、`src/utils/sandbox/*`
- API/前端隔离：`src/api/*` 的 system 入参、`web/src/contexts/SystemContext.jsx`、`web/src/services/system.js`、`web/src/services/*`、`web/src/views/components/Navigation.jsx`
- 表迁移：`crates/migrations/*`

这次只输出设计评审文档，未改动业务实现，也未执行联调测试。
