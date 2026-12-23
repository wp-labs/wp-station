# Changelog
English | 中文

All notable changes to this project will be documented in this file.

The format is based on Keep a Changelog, and the project follows Semantic Versioning where practical.

Note:
- 以下内容按 `git` 提交记录和改动文件整理。
- 同一 `Cargo.toml` 版本跨多个日期时，使用 `-1`、`-2` 这类后缀区分时间点。
- 已发布版本只记录提交里能直接看到的事实；当前版本可记录工作区已实现的改动。
- `1.0.0` 记录本次工作区与远端 Git 发布流程调整；`0.3.x`、`0.2.x` 保留历史记录。

## [1.0.5] - 2026-12-18

### Added
- Geo 导入支持确认后“重新导入”同一 MMDB：跳过重复版本检查，导入完成时替换现有表。
- WParse 模拟调试改为内置文档样本（JSON、KV、Nginx 访问日志），不再从项目规则仓库读取示例。
- 知识同步新增 MITRE ATT&CK 分类字典：从 Doris `intel.stix_object` 定时读取战术、技术和废止映射，原子写入 Redis `attck:taxonomy:*`，页面提供状态和运行历史。

### Changed
- 适配 `wp-reactor v2.21.0`，同步更新 `wf-engine`、`wf-lang` 及锁定版本。
- WFusion 发布弹窗与 WParse 一致，可选择规则配置、设施配置或全量；目标记录保存本次请求分组，全量发布仍只推送一次单仓库 tag。
- `ip_geo` 的大洲、国家、省和市名称只写入 MMDB 英文名，缺失时留空，不再回退中文或其他语言。

### Fixed
- WFusion 全量发布的 infra 目标仅用于展示，不再单独调用运行时；重试和回滚跳过该伴随目标，并按目标上记录的请求范围部署。
- 发布完成后按实际 models/infra 目标汇总范围，不再把所有 WFusion 发布一律记为全量。
- WFusion 草稿判定只检查共用仓库一次，并用提交树比对已记录 SHA，避免失败发布或同内容不同提交被误判为远端新改动。

## [1.0.4] - 2026-12-16

### Changed
- 整理 README：说明四个 Git 仓库与三个工作区的关系、初始化和远端同步、草稿冲突处理、发布与再次部署，并补充资产、Geo、情报和 Agent 知识库同步的环境变量示例。
- 按 API、数据库、服务端和工具模块重新组织测试，补充 Git 发布恢复、发布目标、沙盒查询及知识库同步等回归用例和本地配置夹具。

### Fixed
- 草稿与远端存在未处理差异时，详情左侧展示本地草稿、右侧展示远端代码，并要求明确选择；候选确定后，所有草稿统一比较上一成功版本与本地候选，发布后比较上一成功版本与本次 tag。
- 发布仅推进草稿详情已确认的候选提交，不在发布阶段自动合入远端更新；选用本地时保留本地文件树并建立可正常推送的提交关系。
- 版本号计算扫描当前目标分支的全部发布记录，避免超过 1000 条后漏读最高版本；补充 main/alpha 分支选择和同名 tag 拒绝覆盖的回归检查。
- WParse 分组发布仅准备本次涉及的仓库，避免先发布规则后发布设施时草稿提交快照被改写，导致后续发布被误判为远端内容变化。
- 已发布记录再次部署时校验远端 tag 对应的提交；远端 tag 缺失或与记录不一致时给出明确错误，保留每次设备部署的结果。

## [1.0.3] - 2026-12-15

### Changed
- `[git]` 仓库地址改用 `wp_*`、`wf_*` 命名并兼容读取旧键；WParse 的规则与设施仓库分别配置 `wp_models_branch`、`wp_infra_branch`，两个 WFusion 工作区各自配置目标分支。未配置时沿用 main；版本号后缀由规则仓库分支决定。
- 更新 OML 编辑器的语法文件和高亮规则，补充数组、排序、限制、时间转换等语法的高亮支持。
- 适配 `wp-motor v1.49.2` 与 `wp-reactor v2.17.1`，同步更新 `wp-lang`、`wp-model-core`、`wp-arrow` 等兼容依赖的锁定版本。

### Fixed
- 修复升级规则引擎后 Cargo 因 `wp-model-core`、`wp-arrow` 旧锁定版本发生依赖冲突，以及旧版 `wp-lang` 编译失败的问题。
- 显式启用 `git2` 0.21 的 HTTPS 和 SSH 传输支持，修复升级后私有远端仓库克隆报 `there is no TLS stream available`。
- 发布详情缺少本地仓库时明确提示 `git_repos` 目录问题，发布页不再把所有仓库未就绪状态误报为远端连接失败。
- Docker 镜像预建可由非 root 进程写入的 `/app/git_repos`；部署文档明确该目录需持久化挂载。

## [1.0.1] - 2026-12-14

### Changed
- 更新构建与发布工作流使用的 Checkout、Node、Docker Buildx 和镜像构建 Action，消除旧版 Node Action 运行时提示。
- 升级 `actix-files`、`zip`、`git2`、`wp-parse-api` 和 Redis 客户端，并适配 Git 引用名称及 Redis 异步管道接口；更新兼容范围内的 Rust 依赖锁定版本。

### Fixed
- 手动同步遇到草稿与远端 main 冲突时返回明确的冲突错误码，页面显示真实原因；草稿详情在变更概览旁突出展示冲突处理，并阻止冲突草稿发布。
- 修复新草稿延续旧版本分支时保存规则报 500：两个分支指向同一提交时安全承接未提交文件，并在 Git 提交完成后才记录保存成功。

## [1.0.0] - 2026-12-14

### Added
- 将工作区拆分为 `wparse`、`wfusion-sec`、`wfusion-ops`；旧 WFusion 连接归入 sec，三个工作区的设备和发布目标分别筛选。
- 配置四个独立的 Git 远端；首次初始化从远端 `main` 建立本地仓库及隐藏的 `v1.0.0` 基线。每五分钟或点击页面同步按钮对账远端更新，并为变更创建草稿。
- 持久化发布涉及的仓库提交、main/tag 推进阶段和错误；增加数据库工作区锁，避免多个 Station 进程同时改写同一仓库。
- 支持从忽略的 `config/config.local.toml` 或环境变量提供私有仓库凭据，仓库中提供无凭据的示例文件。

### Changed
- Station 通过 Git clone/fetch/push 管理版本；本地编辑只提交到 Station 版本分支，发布前校验远端并将候选内容推进 `main`、推送版本 tag。远端已有同名 tag 时明确报错。
- 发布差异以本地草稿和远端 `main` 比较；配置与规则保存统一使用 LF，展示 diff 时忽略行尾格式变化并排除无实际内容差异的文件。
- 发布、沙盒、设备连接和前端工作区切换适配三个系统；WParse 发布弹窗默认选择规则配置。
- 删除默认项目配置的自动补全，以及已不使用的用户管理 API 和页面；更新 `clean.py` 以清理四个本地仓库及工作区状态，不调用 Gitea API。
- 本地 WParse/WFusion 联调脚本限制为 loopback 网络，避免测试进程连接远程数据源。

### Fixed
- WParse 全量发布按 models 成功后再执行 infra；WFusion 单仓库发布只向运行时发送一次不带分组的更新，避免重复 reload。
- 发布前从远端确认 tag 是否存在；远端已删除时清除本地残留引用，避免误报同名 tag 冲突。定时 Git 对账在 INFO 级别输出每轮结果。
- 修复远端拒绝推送 tag 后重试误报“草稿缺少远端提交快照”：沿用失败记录中的提交快照，核对远端 main 和版本分支，并补推缺失的 tag；已完成的仓库按远端 tag 状态跳过或恢复。
- Git 推送后核对远端分支和 tag 引用，避免推送被服务端拒绝时误记为成功。
- 项目校验使用临时配置副本处理 `project_remote` 凭据字段，避免校验器因运行时专用字段报错；导入预检不改动原始配置。

## [0.3.17] - 2026-12-02

### Changed
- 将 Station 版本更新至 `0.3.17`，并将 `wp-oml`、`wp-proj`、`wp-data-utils` 的 `wp-motor` Git 依赖从 `v1.43.0` 升级至 `v1.45.1`；同步更新锁文件中的相关依赖版本。

## [0.3.16] - 2026-11-27

### Changed
- 默认项目配置仅在首次部署且 Gitea 对应仓库不存在时用于初始化；后续启动不再向已有项目补齐默认业务 sink。部分项目导入仅同步本次涉及的仓库，避免 models 导入带出未修改的 infra 文件。

## [0.3.15] - 2026-11-26

### Fixed
- 将 `wp-model-core` 锁定版本从 `0.10.1` 更新至 `0.10.2`，修复 `wp-motor v1.41.0` 编译时找不到 `init_instance_id_from_env`、`WP_INS_ID_ENV` 和 `INS_ID_BASE` 的错误。

## [0.3.13] - 2026-11-16

### Added
- 新增 Prometheus Agent/IP 定时同步：按周期查询 `system_host_info`，校验后全量写入 Redis，业务键为 agent、值为 IP；失败时保留上一批映射。
- 知识库同步页面展示 Agent 数量、周期、最近执行错误和历史记录；Station SQLite 保存执行历史，支持清空历史。

### Changed
- 知识库同步页在宽屏使用铺满内容区的双列卡片布局，收紧指标和元数据间距；窄屏按单列展示。

### Fixed
- 调整沙盒消息统计分支写法，通过 Rust 1.95 的严格 Clippy 检查。
- 资产目标库与 `cron.database_name` 不同时，明确报告实际连接库、pg_cron 安装库及目标 URL 的环境变量优先级。

## [0.3.12-1] - 2026-11-12

### Changed
- WFusion 沙盒运行时清理 `topology/sinks/business.d` 中的旧 TOML，仅生成 `all.toml`，通过 `windows = ["*"]` 将全部窗口输出写入本地 `data/out_dat/all.json`，并同步更新运行时覆盖日志。
- WFusion 沙盒的 `sample_count` 表示执行的 WFG 文件数：按相对路径字典序依次执行前 N 个文件，超过现有文件总数时执行全部，每个场景保持完整执行。
- WFusion 场景清单、各场景实际发送消息数和合计数量仅写入阶段日志；阶段卡片保留简短摘要。WParse 的采样与日志行为保持原样。

### Fixed
- WFusion 沙盒结果分析优先统计 `all.json`，兼容旧的 `sdm_alert.json` 和 `alert.json`，修复统一业务输出已有数据却仍被判定为零输出的问题。
- WFusion 生成器日志包含 `Generated` 和 `Sent` 时仅累加实际发送数量，避免重复计数。
- 删除旧业务 sink 改写流程遗留的四个未使用函数，消除编译告警；补充场景数量限制、消息统计、统一输出判定和阶段日志汇总的回归测试。

## [0.3.12] - 2026-10-21

### Changed
- 对齐新版 `wp-lang` 的 `#[late]` 规则解析，并适配 WFusion 引擎的整数/浮点事件值与新版场景语法。
- 设备连接 Token 入库前使用 AES-256-GCM 加密；默认使用程序内置固定密钥，部署密钥可选覆盖。启动时迁移已有明文并验证密钥；设备查询接口只返回配置状态，编辑时留空可保留原 Token。

### Fixed
- 修复 Rust 1.95 严格 Clippy 检查报出的 Gitea 索引更新与标签遍历告警。
- 将 Geo MMDB 导出时的进度计数器归并为参数结构，消除参数过多告警；导入和进度统计行为不变。

## [0.3.11] - 2026-10-19

### Changed
- 资产同步将 `HOST` / `TERMINAL` 的 `ip` 和 `public_ip` 分别转换为查询行；两者同时存在时保留相同资产属性，并用不同的内部来源标识区分。
- 资产源库连接定义与用户映射以部署环境变量为准；启动时原位更新并验证新连接，验证失败则回滚，不覆盖原有可用配置。
- 资产 `pg_cron` 执行地址默认采用 PostgreSQL 服务端的 Unix socket 目录，并支持通过 `WP_KSYNC_ASSET_CRON_HOST` 指定；沿用原任务 ID 校正已有任务的地址和周期。
- 知识库同步启动 INFO 日志汇总资产、Geo、情报的初始化及任务状态，明确区分启动检查与历史同步结果；默认日志级别调整为 `info`。
- 资产和情报同步的执行历史增加确认后清空操作，不影响同步任务和正式数据。
- 资产历史弹窗完整显示 `pg_cron` 返回信息；资产初始化失败时仍可查看已有历史，同时展示初始化错误。
- WFusion 接入概览按转发与预处理、告警、统计分类，默认展示告警；以 `@group` 为行、完整列出该组所有 `@name`，不再使用展开行或规则与窗口切换。
- WFusion 规则配置新增固定的 `models/schemas/knowdb.toml` 编辑入口；文件可缺失，缺失时仅展示缓存关闭的默认模板，保存后才创建，并将菜单顺序调整为 `windows.toml`、`knowdb.toml`、`rules`、`schemas`、`scenarios`。
- 项目未配置 `models/knowledge` 时按正常跳过处理，不再输出告警日志；WFusion 模型仓库无需创建空知识库目录。
- Station 版本号更新至 `0.3.11`。

## [0.3.10] - 2026-10-15

对比基线：`0.3.9` 对应提交 `19787c1`（仓库目前没有 `0.3.9` Git tag）。

### Added
- 新增知识库同步独立 crate、Station API 和前端“知识库同步”页面，集中展示资产、Geo 与情报的运行状态、数量和历史。
- 资产同步启动时幂等初始化目标表、索引、视图、存储过程和 `pg_cron` 任务；按周期从资产源库筛选 `HOST`、`NET_WORK`，记录写入及 IPv4 / IPv6 数量，启动本身不触发同步。
- Geo 支持从服务端目录选择 MMDB 手动导入，记录版本、SHA-256、IPv4 / IPv6 扫描数、阶段、进度和时长；仅写入 IPv4，通过临时表准备并在完成后切换正式表。
- 情报任务按整周期从 Doris `intel.stix_object` 全量读取有效 IP / 域名，写入 Redis SET 后切换正式键；失败时保留原有正式键，历史写入 Station SQLite。
- 新增本地知识库同步产物清理脚本、资产 / Geo / 情报测试，以及 README 中的本地连接示例和查询性能检查方法。

### Changed
- 资产任务启动初始化时按部署环境变量更新已有 `pg_cron` 周期，保留原任务 ID 与启停状态。
- Station 版本号更新至 `0.3.10`；TOML 格式化改用 Taplo。
- 接入概览的后端摘要、前端展示与布局调整，知识库同步入口加入顶部导航。
- Geo 和情报运行记录使用 Station SQLite；旧 PostgreSQL `knowledge_sync` 运行记录支持迁移并清理旧结构。
- 资产同步改为读取 `HOST`、`TERMINAL` 的 `ip` 和 `NET_WORK` 的 `data.cidr`，分别统计三类数量；视图提供类别优先级以支持精确 IP 优先于网段的查询排序。

## [0.3.9] - 2026-10-09
Commit range: `1b32374..19787c1`

### Changed
- `wp-motor` 相关组件升级至 `v1.27.0`，并将 WPL、知识库、模型、解析与数据格式依赖对齐到兼容版本
- 发布差异改为按系统和发布组与最近成功版本比较；草稿比较已提交的 `main` 内容，未发布的配置组不再展示差异
- TOML 配置校验先检查语法，再执行原有配置校验，并向页面展示解析错误详情

### Fixed
- 修复 WarpParse 状态接口返回 `models=..., infra=...` 合并版本字符串时，发布轮询无法提取目标分组版本的问题
- 发布状态汇总改为复用统一的最新 target 选择规则，避免尝试记录时间相同时查询到旧状态
- 修复并发归档预检生成相同暂存 ID、导致确认导入找不到暂存记录的问题
- 修复同一发布记录重复发布时目标记录尝试序号未递增、触发唯一约束错误的问题
- 发布前始终将版本标签推送至 Gitea，避免标签只存在于 Station 本地仓库时设备端找不到请求版本
- 修复成功还原后的目标记录未被后续发布差异查询选作基线的问题
- 修复设备健康检查重复清除错误状态的问题；数据库写回失败时输出告警
- 修复发布记录状态筛选与实际状态不一致的问题；补齐发布中、部分失败筛选，并移除普通列表中不可见的还原初始化状态
- 修复知识库配置搜索未按搜索词过滤文件列表的问题
- 知识库查询遇到缺失数据表时提示“表不存在”，并保留其他 SQL 错误的具体信息
- 移除知识库配置页的独立校验按钮

## [0.3.8] - 2026-09-29
Commit: `1b32374`

### Changed
- `Cargo.toml` 与 `Cargo.lock` 中的版本从 `0.3.7` 升级至 `0.3.8`
- 更新 WFL Tree-sitter 语法依赖及 WFL/WFG 编辑器高亮资源，适配新的规则、场景结构和语法 token
- WFusion 沙盒生成阶段摘要改为展示实际处理的场景数量，不再把命令条数当作场景数，也不再在摘要中附加执行命令

## [0.3.7] - 2026-09-18
Commit: `952daeb`

### Added
- 新增 `release_restore_jobs` 还原任务表及迁移，独立保存来源发布、目标记录、Git 候选提交、执行阶段、设备快照、锁租约和错误信息，发布主表只保留版本结果
- 新增还原任务创建和查询接口：支持规则配置（`models`）、设施配置（`infra`）和全量（`all`）范围，并支持指定目标设备
- 新增还原任务后台调度器，按“拉取历史副本 → 准备候选 Git → 发布规则配置 → 发布设施配置 → 提升 Git 正式版本”的阶段执行
- 新增还原失败补偿机制；设备发布失败时恢复发布前版本，补偿失败单独记录，避免留下半还原状态
- 新增 Gitea 候选提交和安全提升能力：候选版本先以临时标签推送，设备全部发布成功且 `main` 未发生变化后才提升正式版本
- 新增全量发布编排，固定按 `models → infra` 顺序执行，只有规则配置全部成功后才启动设施配置发布
- 新增 `clean.py` 开发环境清理脚本，支持清理临时目录、本地 Gitea 仓库、远程 Gitea 仓库和 SQLite/PostgreSQL 数据

### Changed
- 发布目标新增操作类型、尝试次数、发布前版本、请求摘要、响应状态和响应摘要，发布详情按机器拆分展示规则配置与设施配置
- 还原不再创建新的业务版本号，技术目标记录与还原任务关联；普通发布记录可查看关联的还原历史，技术还原记录不直接出现在普通发布列表中
- 还原资格改为按成功版本和发布范围计算：只有存在更旧的成功版本时才显示还原入口，最新成功版本、存在草稿或存在执行中任务时禁止还原
- 发布详情和还原详情统一显示本地化状态、阶段、设备版本、请求、响应和错误信息；移除详情页设备级“回滚”按钮
- 还原弹窗复用发布弹窗布局，展示还原版本、范围、目标设备和设备当前版本；执行中显示进度，成功提示改为“版本已发布成功”
- 普通发布取消“必须先完成沙盒”的前置限制；提交后每 3 秒查询一次当前发布记录，最多等待 1 分钟，超时只提示任务仍在执行
- 发布发布时间仅在发布成功时写入，失败和部分失败不再伪造发布时间
- `connectors` 归属各系统的 `infra` 仓库，删除 `gitea/shared__connectors` 及跨系统镜像、同步和还原逻辑，导入和配置保存统一写入当前系统 infra
- 双系统默认 connector 配置分别补齐到 `default_configs/wparse/connectors` 和 `default_configs/wfusion/connectors`，仅补齐缺失文件、不覆盖用户修改
- WParse 默认 `wparse.toml` 统一使用运行时相对路径和本地 Gitea 地址，保持 `admin_api`、`project_remote.models` 与 `project_remote.infra` 配置结构
- 导入旧目录和部分目录时，`connectors` 按 infra 子目录覆盖，不再清空或写入独立共享仓库
- 发布校验改用自动清理的临时目录，不再创建或遗留 `tmp/release-validate`
- `WFusion` 回放适配新版 `wf-engine` 的 `JoinRow`、`EngineHashMap` 和 `SmolStr` 类型
- `wp-motor` 相关组件升级至 `v1.26.0`，`wf-engine` / `wf-lang` 升级至 `v2.0.24`
- README 将部署配置、脚本和编排文件指向独立的 `cust-wp-deploy` 项目；CI 移除 Docker 镜像导出和远程部署任务

### Removed
- 移除仓库内 `dev-ops` 部署目录及其 Docker、Kubernetes、启动脚本和示例配置，部署资产不再随 Station 仓库维护

## [0.3.6] - 2026-09-17
Commit range: `20e7f0b..36f5b0c`

### Added
- 项目导入统一为“导入配置”，同时支持选择配置文件夹或配置压缩包；只读取所选层级下的 `conf`、`connectors`、`models`、`topology`，避免递归扫描下层目录造成规则重复导入
- 发布成功记录新增“还原”能力：可将上一次成功发布的配置复制回对应 Gitea 目录，已有草稿时覆盖草稿，没有草稿时自动创建草稿
- `WFusion` 沙盒支持按 `models/scenarios` 顺序执行多个 `.wfg` 场景，并汇总生成与发送结果
- 知识库支持多配置管理与按配置查询、重载
- 接入概览支持展示 `WFusion` 的 WFS/WFL 文件名及文件内声明的规则，并提供“规则 / 窗口”切换；默认展示规则，每页 20 条

### Changed
- 导入结果改为覆盖式处理并提供导入统计；导出配置包按系统和 Unix 秒命名为 `wparse-<秒>.tar.gz` 或 `wfusion-<秒>.tar.gz`
- 补充并统一双系统默认配置：`WFusion` 的 sink 模板、`WParse` 的 `ignore` 和 `raw_log` 输出模板均会在初始化或沙盒准备时补齐，且不覆盖用户已有配置
- `WParse` 沙盒启动后等待 5000 毫秒收集输出；检查 `default.dat`、`miss.dat`、`residue.dat`、`error.dat` 和 `all.json`，同时展示 `ignore.json`、`raw_log.json`，后两者仅供查看、不参与结果判定
- 规则编辑器输入多条日志时只取第一条非空日志解析，并在检测到多条日志时给出提示；`WFusion` 编辑器同步优化缩放、滚动和实例选择交互
- 系统管理入口收敛为连接管理，移除用户、帮助中心和操作日志页面；删除操作日志的 API、服务端写入/查询链路、数据实体及相关测试，旧登录地址保留为兼容跳转
- `WFusion` 沙盒阶段名称明确区分 `wfusion` 与 `wfgen`，生成阶段使用 `--no-oracle`；调整沙盒任务清理、阶段日志保留及发布/同步流程
- 更新 WPL、OML、WFS、WFL、WFG 的 Tree-sitter 资源及构建同步逻辑，刷新前端依赖和 CI 发布动作版本
- 运行时依赖升级：`wp-motor` 相关组件至 `v1.25.8`，`wf-engine` / `wf-lang` 至 `v0.4.0`，并同步升级 WPL、知识库、模型、解析和数据格式组件
- `Cargo.toml` 与 `version.txt` 版本从 `0.3.5` 升级至 `0.3.6`

### Fixed
- 修复 `copy_event_parse` 导致 wfgen 生成数量小于解析数据数量的问题
- 修复项目导入时误扫描 `.wfusion-validation` 等下层目录，导致 WFusion 规则数量翻倍的问题
- 修复多场景 WFusion 沙盒阶段标签及运行结果统计不一致的问题
- 修复规则编辑器多日志解析时的输入选择和提醒缺失问题

## [0.3.5] - 2026-07-31
Commit: `20e7f0b`

### Added
- 登录页新增本地验证码校验：验证码在前端随机生成并展示，用户输入匹配后才发起登录请求，验证码支持点击刷新；补充对应的中英文 i18n 文案与验证码按钮的焦点、禁用态样式

### Changed
- `Cargo.toml`: version `0.3.4` -> `0.3.5`
- 沙盒任务 ID 格式从 `sandbox-<timestamp>-<suffix>` 调整为 `sandbox-<system>-<timestamp>-<suffix>`，在任务标识中显式区分 `wparse` 与 `wfusion`
- `SandboxRun::new` 新增 `system: SystemKind` 参数，用于构造带系统前缀的任务 ID
- `WFusion` 沙盒生成阶段新增 `--no-oracle` 参数，跳过场景期望输出（oracle）校验，避免 oracle 编译失败阻断事件进入已启动的 wfusion 运行时
- 沙盒历史清理策略调整：旧任务的 project 目录整体删除（不再保留合并后的配置目录），所有任务的阶段日志长期保留
- 前端路由鉴权层级调整：`RequireAuth` 提升至 `SystemProvider` 外层，避免系统 URL 同步覆盖登录跳转
- `SystemContext` 默认系统行为收敛：直接访问不带 `system` 参数的地址时始终从 WParse 开始，移除自动向 URL 追加系统参数的副作用导航
- 登录页表单字段从“可选”改为必填（用户名、密码）或本地校验（验证码），placeholder 与标签文案同步更新

## [0.3.4] - 2026-07-27
Commit: `pending`

### Added
- 新增按系统读取默认配置的规则示例库接口，`WParse` 与 `WFusion` 调试页可分别加载对应示例；`WFusion` 示例会从场景文件关联加载 WFS / WFL，并生成可直接回放的 NDJSON
- `WFusion` Rules 新增固定置顶的 `_global.wfl` 全局规则文件，用于复用提取字段；已有项目启动时仅补齐缺失文件且不覆盖现有内容，前后端同时禁止删除
- 版本接口与顶部版本信息新增 `WFusion` 运行时版本，并将系统切换入口整合到页头

### Changed
- `wp-station` 版本升级至 `0.3.4`，`wf-engine` / `wf-lang` 升级至 `v0.1.36`，同步更新 WFS / WFL / WFG 的 Tree-sitter wasm、高亮与补全资源
- `WFusion` 规则编辑器接入工作区与示例库双模式，NDJSON、WFS、WFL 分别支持多实例保存、切换和恢复，解析结果布局及不同屏幕尺寸下的编辑区域同步优化
- 默认 SSH 暴力破解示例精简为最小学习案例：3 条同源账号失败登录事件命中 1 次规则并输出 1 条告警，WFS、WFL 与场景配置保持自包含且易于理解
- `WFusion` schema、rule、scenario 新建与保存统一使用平铺文件布局，同时兼容读取和删除历史嵌套路径
- 接入概览改为展示已启用输入源、已启用输出源的实际数量；`WFusion` 规则摘要收敛为窗口结构和关联分析规则两类数量

### Fixed
- 修复覆盖式项目导入完成后才读取旧项目快照，导致删除数量统计不准确的问题
- 修复 `WFusion` 沙盒禁用管理接口时删除 `[admin_api.auth]` 配置段，造成校验错误行号与原始文件错位的问题

## [0.3.3] - 2026-07-21
Commit: `8af671a`, `5536ccf`

### Changed
- 项目导入改为覆盖式行为，导入后会清理旧文件和旧目录，不再只做增量新增
- `WFusion` 导入结果与规则展示继续收敛，导入摘要不再展开具体文件名，`scenarios` 也支持平铺与目录层级混合展示
- 接入概览的运行时输入源改为扫描 `topology/sources` 下的启用文件，按文件与类型统计 `WFusion` 输入源
- `WFusion` 沙盒配置改为保留仓库原始内容，仅补丁运行时必需项，避免覆盖手工修改的 `wfusion.toml`
- `WFusion` 场景文件读取兼容平铺与虚拟目录两种路径形式，避免旧展示值导致 404

## [0.3.2] - 2026-07-13
Commit: `pending`

### Changed
- `Cargo.toml`: version `0.3.1` -> `0.3.2`
- `Cargo.toml`: `wf-engine` / `wf-lang` tag `v0.1.25` -> `v0.1.31`
- `Cargo.toml`: `tree-sitter-wpl`、`tree-sitter-oml`、`tree-sitter-wfl` 切换为远端 `main` 分支依赖，并新增 `wasmparser`
- Tree-sitter 资源构建链路升级：开发态 `cargo run` 会自动同步并校验 `WPL / OML / WFS / WFL / WFG` 的 wasm、高亮与补全资产，前端编辑器统一按语言清单动态加载资源
- 调试能力继续补齐：`wfusion` 调试接口对齐新版运行时与语法树能力，支持 `WFS / WFL / WFG` 的格式化、试跑结果展示和错误定位增强
- `WFusion` 默认项目与沙盒工作区按最新目录布局重整，补齐 schema / rule / scenario / source / sink 样例联动，修复引用路径、输出文件覆写和 `admin_api.token` 权限问题
- 双系统默认 connectors 初始化收敛到共享镜像链路，减少 `wparse` 本地重复模板目录
- `infra` 发布链路修复共享 `connectors` 漏提交流程：发布前镜像进仓库的未跟踪文件会参与状态判断和 tag 生成，避免设备端拿到缺失 connectors 的 `infra` 版本后 reload 失败并回滚
- `WFusion` 发布结果判定改为以发布接口返回值为准：对齐新版 `accepted / result / update / current_version / resolved_tag / error` 契约，将 `restart_required` 识别为已完成但需重启生效的终态结果，同时避免仅因状态接口缺少 `config_version` 就把本次发布误判为失败

## [0.3.1] - 2026-07-09
Commit: `pending`

### Changed
- `Cargo.toml` 当前版本保持 `0.3.1`，本次仅补充变更记录，不额外修改版本号
- `WFusion` 规则编辑器完成页面级收敛：导航入口与 `规则编辑器` 菜单统一，按系统在 `wparse` 调试页与 `wfusion` 编辑页之间切换，不再出现页面来回跳转
- `WFusion` 编辑器交互改为单页双栏：顶部固定 `NDJSON` 输入，下方左侧通过按钮切换 `WFS / WFL`，右侧直接展示解析结果，支持 `表格模式 / JSON 模式`、固定高度滚动和空值开关
- `WFusion` 解析结果输出从内部告警头改为导出后的完整记录，前端可直接看到 `yield` 产出的字段，而不是仅有基础元字段
- `WFusion` 解析错误和校验失败统一内嵌到“解析结果”面板中，不再单独显示诊断区域
- `wfadm check` 编辑态校验切换为按 `--what` 指定当前文件类型，`WFusion` 规则/配置页不再默认整项目校验；发布页、导入预检和沙盒仍保留整项目校验
- `WFusion` 接入概览改为按文件数量统计：`已接入窗口结构` 统计 `.wfs`，`已接入关联分析规则` 统计 `.wfl`，并在表格中分列展示两类文件
- 接入概览页面与接口补充系统分支字段，前后端可在同一接口下分别返回 `wparse` 的设备/日志聚合摘要与 `wfusion` 的窗口/规则平铺摘要

## [0.3.0] - 2026-07-07
Commit: `daa52a7`

### Added
- 新增双系统基础模型：`SystemKind`、固定系统目录布局、共享 connectors 仓库布局，以及围绕 `wparse / wfusion` 的系统级路由分发能力
- 新增 `WFusion` 默认配置与样例项目，覆盖 `conf`、`models/windows.toml`、`models/schemas`、`models/rules`、`models/scenarios`、`topology/sources`、`topology/sinks` 与 `runtime/admin_api.token`
- 新增 `WFusion` 客户端能力与服务端配套逻辑，包括设备访问封装、发布/校验/沙盒所需的命令调用与项目目录准备
- 新增 `WFusion` 规则类型支持：`windows`、`schema`、`rule`、`scenarios`，并补充对应的读写、创建、删除、格式化与校验入口
- 新增独立的 `WFusion` 规则编辑页及后端试跑接口，支持 `WFS`、`WFL` 解析与事件回放
- 新增 Tree-sitter 语言资源与前端编辑器接入，覆盖 `WPL / OML / WFS / WFL / WFG` 的高亮、补全与资源清单
- 新增接入概览后端模块与前端页面，统一展示规则侧摘要以及输入源 / 输出源运行时摘要
- 新增项目导入导出、归档预检、规则摘要、运行时摘要等一批新测试和配套 API

### Changed
- `Cargo.toml` 当前为 `0.3.2`；`0.3.0` 作为本轮大版本基线在变更记录中单独标记，未对应一次独立的 `Cargo.toml` 提交落版
- 默认配置目录从单套结构重组为 `default_configs/wparse`、`default_configs/wfusion`、`default_configs/shared` 三部分，部署与初始化逻辑同步改造
- 服务端模块按领域拆分为 `app / config / debug / device / operation_log / overview / project / release / rules / sandbox / sync / user` 等目录化实现，替换原先的大文件布局
- 双仓库项目读写与快照能力整体下沉到 `src/utils/project_fs/*`，规则、配置、知识库、导入导出、预检和发布都改为复用同一套目录抽象
- 发布链路改为系统感知：设备、发布、回滚、草稿刷新、Gitea 推送与 tag 发布都显式带 `system` 和 `release_group`
- 沙盒链路改为系统感知：工作区准备、命令探测、进程启动、结果归集、阶段输出和结论生成均同时支持 `wparse` 与 `wfusion`
- 前端导航、路由、全局系统上下文、规则管理、配置管理、发布页、调试页、接入概览与运行监控全部接入系统切换能力
- 连接器模板与运行时扫描逻辑升级，输入源 / 输出源展示不再依赖纯前端推断，而是以后端扫描结果为准

## [0.2.8] - 2026-06-26
Commit: `pending`

### Added
- 新增接入概览规则摘要接口，后端可直接返回设备类型与日志类型聚合结果

### Changed
- `Cargo.toml`: version `0.2.7` -> `0.2.8`
- `Cargo.toml`: `zip` 依赖从 `version = "2"` 调整为 `8.6.0`
- `Dockerfile`: 二进制复制改为 `COPY --chown=appuser:appgroup`，去掉额外的 `/app` 递归 `chown -R`
- 接入概览页面改为直接读取后端规则摘要，避免前端逐页枚举 WPL 并逐个加载 `parse.wpl`，显著减少页面打开耗时
- WPL 摘要提取逻辑增强：支持 `#[copy_raw(...), tag(...)]` 等混合注解顺序，并优先使用 `dev_name` 作为设备展示名
- 调试页布局收敛：JSON 模式切换时不再改变整体布局，日志输入框改为固定高度并使用内部滚动
- 补充接入概览规则摘要接口与 WPL 提取逻辑测试

## [0.2.7] - 2026-06-22
Commit: `1d71d47`

### Changed
- `Cargo.toml`: version `0.2.6` -> `0.2.7`
- `Cargo.toml`: `wp_oml` / `wp-proj` / `wp_data_utils` tag `v1.22.4` -> `v1.23.2`
- `Cargo.toml`: `wp-knowledge "0.13"` -> `~0.14`，`wp-model-core "0.8.7"` -> `~0.8`，`wp-parse-api "0.10"` -> `~0.10`
- `Cargo.toml`: `wpl` / `wp_primitives` 依赖写法调整为带 `package` 和 `~` 约束的形式
- 代码改动集中在 `src/server/debug.rs`、`src/server/release.rs`、`src/utils/knowledge.rs`、`src/utils/sandbox.rs`
- 前端改动集中在 `web/src/services/config.js`、`web/src/services/release.js`、`web/src/views/pages/system-release/detail.jsx`

## [0.2.6-2] - 2026-06-17
Commit: `e72a713`

### Changed
- `Cargo.toml`: `sea-orm` 增加 `sqlx-sqlite` feature
- 新增接入概览能力的首版后端实现，并接通前端入口与页面展示
- 调整系统设置与数据库初始化相关实现，适配新的运行方式并同步补充测试

## [0.2.6-1] - 2026-06-16
Commit: `72bc910`

### Changed
- `Cargo.toml`: version `0.2.5` -> `0.2.6`

## [0.2.5] - 2026-05-31
Commit: `809dd7f`

### Changed
- `Cargo.toml`: version `0.2.4` -> `0.2.5`

## [0.2.4-2] - 2026-05-31
Commit: `8f303fb`

### Added
- `Cargo.toml`: 新增 `futures-util`、`tempfile`、`tar`、`flate2`、`zip`
- 新增一组默认配置模板文件，覆盖 `default_configs/data/out_dat/*` 与 `default_configs/runtime/*`

### Changed
- 项目导入导出与 Git 冲突处理链路同步更新

## [0.2.4-1] - 2026-05-28
Commit: `eff9c65`

### Changed
- `Cargo.toml`: version `0.2.3` -> `0.2.4`
- `Cargo.toml`: `config "0.15.22"` -> `0.15.23`
- `Cargo.toml`: 新增 `orion-error = "0.8.1"`
- `Cargo.toml`: `wp_oml` / `wp-proj` / `wp_data_utils` tag `v1.22.2` -> `v1.22.4`

## [0.2.3] - 2026-05-19
Commit: `ef70716`

### Added
- 新增配置模板接口与模板扫描能力
- 新增一组默认 connector 模板，覆盖 source / sink 的 DMDB 与计数类配置场景

### Changed
- `Cargo.toml`: version `0.2.2` -> `0.2.3`
- `Cargo.toml`: `wp_oml` / `wp-proj` / `wp_data_utils` tag `v1.22.1` -> `v1.22.2`
- 配置管理页接入模板能力

## [0.2.2] - 2026-05-14
Commit: `149e3e2`

### Changed
- `Cargo.toml`: version `0.2.1` -> `0.2.2`
- `Cargo.toml`: `cargo_metadata "0.20"` -> `0.23.1`
- `Cargo.toml`: `tokio "1.50"` -> `1.52.3`
- `Cargo.toml`: `wp_oml` / `wp-proj` / `wp_data_utils` tag `v1.22.0` -> `v1.22.1`
- `Cargo.toml`: `wp-model-core "0.8"` -> `0.8.7`
- `Cargo.toml`: `nix "0.28"` -> `0.30.1`

## [0.2.1] - 2026-05-12
Commit: `8606a10`

### Changed
- `Cargo.toml`: version `0.2.0` -> `0.2.1`
- `Cargo.toml`: `wp_oml` / `wp-proj` / `wp_data_utils` tag `v1.21.11` -> `v1.22.0`
- `src/server/sandbox_runner.rs`、`src/utils/sandbox.rs` 重点改动
- 多个测试文件同步修改，包括 `tests/api/assist_test.rs`、`tests/api/config_test.rs`、`tests/api/debug_test.rs`、`tests/api/release_test.rs`

## [0.2.0] - 2026-05-08
Commit: `02f1cab`

### Changed
- `Cargo.toml`: version `0.1.8` -> `0.2.0`
- `config/config.toml`、`src/server/app.rs`、`src/server/setting.rs`、`src/utils/warparse_service.rs` 同步改动
- `src/server/setting.rs`: `WarparseConf` 新增 `enabled: bool`
- `src/utils/warparse_service.rs`: `WarpParseService` 新增 `scheme` 字段，设备访问地址改为按 `http/https` 组装

## [0.1.8-3] - 2026-05-08
Commit: `f17361b`

### Changed
- `Cargo.toml`: `rust-embed "6.8"` -> `8.11.0`
- `Cargo.toml`: `config "0.14"` -> `0.15.22`
- `Cargo.toml`: `toml "0.8"` -> `1.1.2`
- `Cargo.toml`: `thiserror "1.0"` -> `2.0.18`
- `Cargo.toml`: `strum "0.26"` -> `0.28.0`
- `Cargo.toml`: `bcrypt "0.15"` -> `0.19.0`
- `Cargo.toml`: `rand "0.8"` -> `0.10.1`
- `Cargo.toml`: `which "6.0"` -> `8.0.2`
- `src/server/assist_task.rs`、`src/server/sandbox.rs`、`src/server/user.rs` 同步适配新的 `rand` API

## [0.1.8-2] - 2026-05-05
Commit: `3eb5c7d`

### Changed
- `Cargo.toml`: 增加 `#@gxl:set(version)` 标记
- `Cargo.toml`: `wp_oml` / `wp-proj` / `wp_data_utils` tag `v1.21.7` -> `v1.21.11`
- `Cargo.toml`: `wp-knowledge "0.11"` -> `0.13`
- `Cargo.toml`: `wp-parse-api "0.8"` -> `0.10`
- `Cargo.toml`: `wpl "0.1"` -> `0.3`
- `src/utils/knowledge.rs` 改用 `anyhow::Result` 与 `wp_knowledge::mem::RowData`
- 新增 `version.txt`

## [0.1.8-1] - 2026-04-30
Commit: `c5cdb04`

### Added
- 新增 `crates/migrations/src/m20260428_000002_add_release_group.rs`
- 新增 `src/db/release_group.rs`
- 新增多组 `docker/station/default_configs/connectors/sink.d/*`
- 新增 `docker/station/default_configs/connectors/source.d/40-mysql.toml`

### Changed
- `Cargo.toml`: version `0.1.7` -> `0.1.8`
- `src/server/release.rs`、`src/server/release_task_runner.rs`、`src/server/sync.rs`、`src/utils/project.rs` 大幅改动
- `web/src/services/release.js`、`web/src/views/pages/system-release/detail.jsx`、`web/src/views/pages/system-release/index.jsx` 大幅改动

## [0.1.7] - 2026-04-28
Commit: `6b094e1`

### Changed
- `Cargo.toml`: version `1.1.0` -> `0.1.7`
- `src/utils/constants.rs` -> `src/utils/common.rs`
- `src/utils/check.rs` -> `src/utils/project_check.rs`
- `src/utils/sandbox_workspace.rs` -> `src/utils/sandbox.rs`
- `src/utils/process_guard.rs` 被删除

## [1.1.0-6] - 2026-04-23
Commit: `6ef65ce`

### Added
- 新增 `tasks/2026-04-15_1_performance-test-page-design.md`

### Changed
- `Cargo.toml`: `wp_oml` / `wp-proj` / `wp_data_utils` tag `v1.20.3` -> `v1.20.6`
- `src/server/debug.rs`、`src/utils/knowledge.rs`、`src/utils/sandbox_workspace.rs`、`web/src/views/pages/simulate-debug/index.jsx` 同步改动

## [1.1.0-5] - 2026-04-22
Commit: `de3d57d`

### Changed
- `Cargo.toml`: `wp_oml` / `wp-proj` / `wp_data_utils` tag `v1.20.0` -> `v1.20.3`
- `src/db/default_rules_loader.rs` 大幅改动，默认配置初始化从“仅嵌入资源”改为“优先运行时目录，缺失时回退嵌入资源”

## [1.1.0-4] - 2026-04-17
Commit: `62ba8a2`

### Changed
- `src/server/device.rs`、`src/utils/warparse_service.rs` 同步改动
- `web/src/services/config.js`、`web/src/views/pages/config-manage/index.jsx`、`web/src/views/pages/system-manage/ConnectionManage.jsx` 同步改动

## [1.1.0-3] - 2026-04-16
Commit: `40d6152`

### Changed
- `AGENTS.md`、`README.md`、`crates/migrations/README.md` 同步改动
- 删除 `crates/migrations/src/entity/knowledge_config.rs`
- 删除 `crates/migrations/src/entity/rule_config.rs`
- 删除 `src/db/knowledge_config.rs`
- 删除 `src/db/rule_config.rs`
- 新增 `src/db/rule_type.rs`
- `src/server/config.rs`、`src/server/rules.rs`、`src/utils/project.rs` 大幅改动

## [1.1.0-2] - 2026-04-13
Commit: `c2340db`

### Added
- 新增 `src/api/project.rs`
- 新增 `src/server/project.rs`
- 新增 `web/src/services/features.js`
- 新增 `web/src/services/project.js`

### Changed
- `src/server/assist_task.rs`、`src/utils/project.rs`、`web/src/views/pages/rule-manage/index.jsx`、`web/src/views/pages/system-manage/index.jsx` 同步改动

## [1.1.0-1] - 2026-04-07
Commit: `de713f8`

### Added
- 首次提交 `Cargo.toml`、`Cargo.lock`、`Dockerfile`、`build.rs`、`config/config.toml`
- 首次提交 `crates/gitea/*`、`crates/migrations/*`
- 首次提交 `default_configs/*`
- 首次提交 `src/api/*`、`src/db/*`、`src/server/*`、`src/utils/*`
- 首次提交 `tests/*`
- 首次提交 `web/src/*`、`web/public/*`、`web/package.json`、`web/package-lock.json`
- 首次提交 `.github/workflows/*`
