# 前端变更说明：0.3.17 → 1.0.3

## 1. 比较范围与结论

本文以 Git 提交 `aeb0578`（`Cargo.toml` 为 `0.3.17`）为起点，以提交 `f2b62c1`（`Cargo.toml` 为 `1.0.3`）为终点，比较 `web/src` 的前端源码。范围内涉及前端源码的提交为 `cffb4f4`、`f2e5210`、`f2b62c1`。本文描述的是这两个代码快照之间**实际新增、删除或改变的行为**，不是 1.0.3 前端的全部功能清单。

按 `git diff aeb0578..f2b62c1 -- web/src` 统计，前端源码共变更 30 个文件，新增约 275 行、删除约 1740 行。大部分删除来自停用的登录页、旧连接页、用户相关服务和样式。`web/dist` 属于构建产物，不作为功能依据。

| 主题 | 0.3.17 | 1.0.3 |
| --- | --- | --- |
| 工作区 | `wparse`、`wfusion` | `wparse`、`wfusion-sec`、`wfusion-ops`；界面把后者显示为 **wfusion ops** |
| 连接管理 | 在系统管理中管理连接，未在表单中选择三个工作区 | 按当前工作区查询；新增、编辑时选择所属工作区；保存到其他工作区后切换过去 |
| 发布记录 | 可查看、校验、发布，曾有还原按钮 | 增加手动“同步远端”；冲突阻止发布；成功版本仍显示发布入口；列表移除还原按钮 |
| 发布详情 | 展示版本差异 | 草稿冲突时在差异概览处显示仓库及“选用远程 / 选用本地” |
| 模拟调试 | WFusion 使用单个规则编辑器状态 | sec 与 ops 使用各自的浏览器本地编辑状态和示例数据 |
| 登录和用户 | 留有旧登录、用户服务与样式 | 删除对应前端模块与旧入口；不再给请求附加浏览器用户名 |

## 2. 工作区切换与导航

### 2.1 三个工作区的标识

`web/src/services/system.js` 的 `AVAILABLE_SYSTEMS` 从 `['wparse', 'wfusion']` 改为 `['wparse', 'wfusion-sec', 'wfusion-ops']`。默认工作区仍是 `wparse`。传入旧标识 `wfusion` 或 `wfusion_sec` 时，前端归一化为 `wfusion-sec`，以兼容旧链接和旧浏览器状态；其他无效标识回落到 `wparse`。新增 `isWfusionSystem()`，用 `wfusion-` 前缀识别两类 WFusion 工作区。

工作区标识、展示名称并不完全相同：`wfusion-ops` 是 API、URL 和前端状态中的标识，中文导航显示为 `wfusion ops`。文档和排障时应保留这个区别，URL 参数使用 `wfusion-ops`。

`web/src/i18n/locales/zh-CN.json`、`en-US.json` 增加三个工作区的展示文案，保留旧 `wfusion` 文案映射到 sec。

### 2.2 切换时的路由行为

`web/src/contexts/SystemContext.jsx` 仍通过 URL 的 `system` 查询参数、内存状态和 `localStorage` 维持当前选择。进入未带 `system` 参数的地址时以 WParse 为起点。切换工作区会写入 URL，并调用各页面注册的“切换前”处理器；例如规则页有未保存内容时仍可阻止切换。

模拟调试的路由映射扩展到两个 WFusion 工作区：切到 `wfusion-sec` 或 `wfusion-ops` 时进入 `/wfusion-rule-editor`；切到 `wparse` 时进入 `/simulate-debug`。导航菜单同步使用这个判断。

从 `/system-release/:id` 详情页切换工作区时，现改为回到 `/system-release` 列表，再带上新 `system` 参数。这样不会把旧工作区的数字 ID 带入新工作区，避免出现详情 URL 能打开、内容却不对应真实记录的情况。

相关文件：`web/src/services/system.js`、`web/src/contexts/SystemContext.jsx`、`web/src/views/components/Navigation.jsx`。

## 3. 设备连接管理

连接管理仍在系统管理页面，改动集中在 `web/src/views/pages/system-manage/ConnectionManage.jsx` 与 `web/src/services/connection.js`。

- 列表、搜索和“刷新所有设备状态”均按当前工作区查询。刷新全部设备时，每一页请求也带同一工作区，避免只筛选第一页。
- 新增连接时，所属工作区默认选当前工作区；编辑连接时，默认显示连接原来的所属工作区。
- 表单新增必选的“所属工作区”下拉，选项为 WParse、WFusion sec、WFusion ops。保存请求携带 `system`。
- 保存到另一个工作区后，前端切换到该工作区；保存在当前工作区时刷新当前列表。
- `fetchConnections()` 将响应中的 `system` 映射到连接对象；旧响应若缺少该字段，则回退到当前工作区。

这让设备选择与工作区对应：在 WParse 发布时使用 WParse 的连接，在两个 WFusion 工作区中分别使用各自连接。连接与发布记录的真正隔离还依赖后端 API 的 `system` 筛选，前端表单本身不能替代后端校验。

## 4. 发布记录列表

### 4.1 远端同步入口与状态

`web/src/services/release.js` 新增：

- `reconcileReleaseWorkspace(system)`：调用 `POST /releases/reconcile`，手动同步当前工作区远端 main。
- `fetchGitSyncStatus(system)`：调用 `GET /releases/git-sync`，读取仓库对账状态。
- `resolveReleaseConflict(releaseId, system, choice)`：调用 `POST /releases/:id/resolve-conflict`。

发布记录页 `web/src/views/pages/system-release/index.jsx` 在列表标题旁增加“同步远端”按钮。点击时按钮显示“同步中…”并禁用重复触发；成功后重载记录列表并显示成功提示。页面挂载或切换工作区时读取三个工作区的 Git 同步状态，用于显示仓库未就绪的错误提示。**打开页面只读取状态和发布记录，不主动执行远端对账**；远端同步由后台任务或这个按钮触发。

错误提示经过两次细化：草稿冲突单独提示用户到草稿详情处理；本地仓库缺失提示检查 `git_repos` 持久化目录；其他仓库未就绪情况统一提示查看服务端日志并重试。页面不展示服务端原始 Git 错误，也不再列出每个仓库的推送阶段、SHA 和重试次数。页面虽然会读取 `git-sync` 状态，但仅用于错误提示。

### 4.2 发布按钮与发布组

WParse 的可选发布组是规则配置（`models`）、设施配置（`infra`）、全量配置（`all`）。当前代码对草稿默认提供这三种选项，并把规则配置放在首位；已成功记录仍可再次发布，不再因为 `PASS` 隐藏发布入口。运行中的记录不可再次发布。

两个 WFusion 工作区使用同一套单仓库发布流程；列表的可选发布组为 `all`，运行中禁用。WParse 与 WFusion 的差异在前端选择逻辑中体现，实际发布阶段仍以后端为准。

在草稿点击发布时，前端先请求一页差异，检查 `conflicts`。有冲突则弹窗说明冲突仓库，要求先到详情页选择处理方式；差异读取失败时也不继续发布。这个前端门禁使错误更早、更明显，服务端仍应自行拒绝冲突发布。

列表中的“还原”按钮已移除；对已成功版本需要再次部署时使用“发布”。注意：**还原相关的前端服务函数、进度状态、弹窗分支及部分文案在当前源码中仍存在**，只是发布列表不再提供触发入口；不能据此声称前端还原逻辑已彻底删除。

### 4.3 列表字段

发布记录请求不再带 `created_by` 查询条件，返回映射不再生成 `owner` 字段，表格移除了“操作人”列。这与登录和用户模块的退出一致。

## 5. 发布详情与差异

`web/src/views/pages/system-release/detail.jsx` 接收差异 API 返回的 `conflicts` 数组，并在分页加载差异时维持这份状态。若当前记录为草稿（`WAIT`）且存在冲突，在“草稿变更概览”右侧、文件数和增删行数左侧显示醒目的冲突提示、冲突仓库名称及两个按钮：

- **选用远程**：提交 `choice=remote`，请求后端按整个差异选择远端内容。
- **选用本地**：提交 `choice=local`，请求后端按整个差异选择本地内容。

按钮操作期间禁用重复提交；成功后重新加载详情和差异。此处不是逐文件选择，也不是仅改动差异的显示方向；实际内容取舍由服务端接口完成。相关布局和红色警示样式在 `web/src/styles/theme.css` 的 `.release-diff-header-actions`、`.release-conflict-warning` 中。

如果差异接口返回 `LOCAL_GIT_REPOSITORY_MISSING`，详情页显示后端明确指出的本地仓库错误；其他差异加载异常使用通用失败提示。`web/src/components/diff/diffUtils.js` 在解析 diff 文本前先把 CRLF 转成 LF，减少 Windows 行尾导致的解析异常。**这只改了展示层解析输入**，不负责 Git 仓库文件的换行规范化，也不改变左右两侧的业务含义。

## 6. 规则、概览、导入与模拟调试

### 6.1 规则管理

`web/src/views/pages/rule-manage/index.jsx` 将 `currentSystem === 'wfusion'` 改为识别所有 `wfusion-` 工作区。两个 WFusion 工作区都会显示 WFusion 规则类型，并默认进入 WFusion 规则选项；WParse 仍默认 WPL。切换工作区时各自通过已有规则加载逻辑取对应数据。

原来 `knowdb.toml` 不存在时显示“默认模板、只有保存才创建文件”的提示与对应状态已删除。空配置按实际返回内容呈现，不再额外展示默认模板说明。这个调整只针对提示和前端状态，不代表前端创建了任何新文件。

### 6.2 接入概览和沙盒

`web/src/views/pages/integration-overview/index.jsx` 将两个 `wfusion-` 工作区都按 WFusion 概览处理。沙盒结果、日志和阶段时间线三个组件也使用相同前缀判断，沿用 WFusion 专用阶段文案，而不会把 sec 或 ops 当作 WParse。

本比较区间内没有重写接入概览卡片布局、搜索或明细滚动方式；这些功能在 `0.3.17` 起点快照中已存在，不应算作本次升级新增。

### 6.3 项目导入与导出

`web/src/views/components/ProjectImportResult.jsx` 将 sec、ops 都归为 WFusion 结果展示类别，使用 WFusion 的统计项和规则类型名称。`web/src/services/project.js` 导出时按工作区生成默认文件名前缀；WParse 仍用 `wparse`，WFusion 分别用完整工作区标识。导入相关中文提示从“同步到 Gitea”改成“同步到远端 Git”。

项目导入、确认和导出请求不再从 `sessionStorage.username` 生成 `X-Operator` 请求头。`web/src/views/pages/simulate-debug/index.jsx` 仅更新一处注释，指明 WParse 示例来自当前 models 仓库；未改变该页面的调试执行逻辑。

### 6.4 WFusion 规则编辑器

`web/src/views/pages/wfusion-rule-editor/index.jsx` 接收当前工作区标识。sec 沿用原有的浏览器本地多实例存储键；metrics 使用附加工作区后缀的存储键，所以两者的事件、WFS、WFL 编辑草稿互不覆盖。切换工作区时以 `key={currentSystem}` 重新挂载编辑器，并按工作区请求示例数据。

这里的隔离是浏览器本地编辑状态与示例请求的隔离；格式化和解析仍使用原有 WFusion 编辑器能力。

## 7. 登录、用户与旧页面清理

本区间删除 `web/src/views/pages/login/index.jsx`、`web/src/views/components/RequireAuth.jsx`、`web/src/services/auth.js`、`web/src/services/user.js`、`web/src/utils/auth.js`，以及独立的旧 `web/src/views/pages/connections/index.jsx`。`web/src/App.jsx` 移除 `/login` 到规则页的兼容重定向。`web/src/styles/theme.css` 删除登录、验证码、用户菜单和旧连接页的大块样式，中文、英文翻译中删除对应文案。

通用请求拦截器 `web/src/configs/request-default/index.js` 不再读取浏览器 `username` 或附加 `X-Operator`。导入、导出和旧还原服务调用也去掉该请求头。辅助任务中心的注释改为由主布局挂载，不再描述“登录后渲染”。

这些是**前端可见入口与客户端代码的清理**。是否仍需要外层认证、反向代理鉴权，以及服务端是否保留旧端点，应以部署配置和后端实现另行确认；本文件不据此宣称整个系统没有认证。

## 8. 迁移后可观察到的行为

1. 旧链接 `?system=wfusion` 会归一化到 `wfusion-sec`；`?system=wfusion-ops` 对应界面上的 wfusion ops。
2. 在发布详情页切换工作区，会回到新工作区的发布列表，避免沿用旧详情 ID。
3. 打开发布记录页不会立即拉取远端；点击“同步远端”才主动触发，后台定时同步独立运行。
4. 新建连接需指定工作区；发布时设备候选集随工作区变化。
5. 草稿有远端冲突时，详情页展示整仓库取舍按钮，列表点击发布会先拦截。
6. 成功记录仍可再次发布；列表不显示“还原”按钮。
7. sec 与 ops 的 WFusion 规则编辑器浏览器草稿互相隔离。

## 9. 核对方式与局限

本文依据 `git show aeb0578:Cargo.toml`、`git show f2b62c1:Cargo.toml`、`git diff aeb0578..f2b62c1 -- web/src`，以及上述页面和服务源码逐项核对。比较的是源码快照，没有把 `web/dist` 构建哈希变化、后端行为、未提交工作区修改算成前端功能变化。本文是变更说明，不代替浏览器端到端测试。
