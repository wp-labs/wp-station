# wp-station

Station 是 WParse 和 WFusion 的配置、调试与发布控制台。它由 Rust 后端和 React 前端组成：前端通过 `/api` 调用后端，设备、发布、沙盒和同步任务记录保存在 Station 数据库中；项目配置文件由本地 Git 工作区管理，并与配置的远端仓库同步。

## 功能

- 管理设备连接、在线状态、规则和运行配置。
- 编辑、格式化与校验配置，在沙盒中预发布，并查看规则和接入概览。
- 从 Git 远端同步配置、查看草稿差异，按设备发布和重试。已发布记录可使用原有 tag 再次部署，设备尝试记录保留在详情页。
- 导入和导出项目配置，同步资产、Geo、情报和 Agent 知识数据。

## 工作区与 Git 仓库

| 工作区 | 本地目录 | 仓库内容 |
| --- | --- | --- |
| `wparse` | `git_repos/wparse-models` | `models/` |
| `wparse` | `git_repos/wparse-infra` | `conf/`、`connectors/`、`topology/` |
| `wfusion-sec` | `git_repos/wfusion-sec` | `conf/`、`connectors/`、`models/`、`topology/` |
| `wfusion-ops` | `git_repos/wfusion-ops` | `conf/`、`connectors/`、`models/`、`topology/` |

三个工作区分别选择和管理；WParse 使用两个仓库，两个 WFusion 工作区各使用一个仓库。目录名由 Station 固定，远端仓库可以采用不同的名称，以 `[git]` 中的 URL 为准。

### 初始化与日常同步

首次启动时，如果 `git_repos/` 不存在，Station 会检查并克隆配置的远端仓库，建立内部基线版本。初始化成功后才进入日常草稿与发布流程；如果远端不可达或目标分支不存在，应先修复仓库连接或分支配置，再重试初始化。不要把空的 `git_repos/` 当成初始化完成的证据。

日常流程如下：

1. 在 Station 保存配置时，变更进入当前工作区的本地草稿分支。尚未发布的文件仍保存在本地工作区。
2. 后台每五分钟检查远端目标分支；发布页面的“同步远端”按钮可立即执行同一检查。打开发布记录页面本身不会触发远端拉取。
3. 如果远端有新提交，Station 更新远端跟踪信息，并创建或更新草稿。草稿详情展示本地候选与远端最新代码的差异。
4. 如果本地草稿与远端更新冲突，需要在草稿详情选择整组差异采用远端或本地，解决后再校验和发布。

同步和发布都按当前选择的工作区进行。遇到差异时，应先确认页面顶部的工作区，再查看草稿详情中的文件内容和来源。

### 发布与再次部署

草稿版本由 Station 顺序生成。发布时可以选择 WParse 的规则配置、设施配置或全量配置，也可以选择对应 WFusion 工作区的配置，并指定目标设备。Station 将候选内容提交到对应远端目标分支、推送版本 tag，然后调用设备管理接口部署；发布详情记录各设备和各阶段的结果。

已经成功发布的记录可以使用其原有 tag 再次部署。再次部署不会为旧版本生成新的 tag。若远端已有同名但不符合本次发布内容的 tag，或分支与本地草稿已发生冲突，发布会停止并提示处理；不要直接修改数据库中的版本号来绕过检查。

## 本地运行

需要 Rust、Node.js、npm，以及 SQLite 或 PostgreSQL。Git 同步与发布还需要可访问的 Git 仓库；设备部署需要对应的 WParse 或 WFusion 服务。只查看和编辑页面时，可以先不连接设备。

在项目根目录配置 `config/config.toml`。下面展示主要配置项，数据库和其余设置以仓库中的配置文件为准。

```toml
[web]
host = "0.0.0.0"
port = 8081

[git]
wp_models_url = "http://127.0.0.1:3000/gitea/wp-rules-center.git"
wp_infra_url = "http://127.0.0.1:3000/gitea/center-infra-alpha.git"
wf_sec_url = "http://127.0.0.1:3000/gitea/wf-rules-sec.git"
wf_ops_url = "http://127.0.0.1:3000/gitea/wf-rules-ops.git"
# wp_models_branch = "alpha"
# wp_infra_branch = "alpha"
# wf_sec_branch = "alpha"
# wf_ops_branch = "alpha"
```

每个仓库的目标分支独立配置，留空使用 `main`。WParse 的版本号后缀由 `wp_models_branch` 决定，规则和设施仓库共用同一个发布版本。配置其他目标分支前，需要先在对应远端创建该分支。

例如，不配置工作分支时版本为 `v1.0.1`；WParse 的 `wp_models_branch = "alpha"` 时版本为 `v1.0.1-alpha`。WParse 的规则和设施目标分支可分别配置，但一次全量发布仍使用同一个 Station 版本号。远端仓库已有的人工 tag 不决定 Station 的版本序列。

私有仓库凭据可写入被 Git 忽略的 `config/config.local.toml`，或通过 `WP_STATION__GIT__USERNAME` 和 `WP_STATION__GIT__PASSWORD` 注入。该账号需要对所配置仓库具有读取和推送分支、tag 的权限。

`config/config.local.toml` 可只包含本机需要覆盖的字段，例如：

```toml
[git]
username = "your-username"
password = "your-token"
```

不要将真实令牌提交到仓库。使用 HTTPS 私有仓库时，先确认令牌可读取所有目标仓库，并允许推送目标分支与 tag；只读令牌可以完成克隆，却无法完成发布。

```bash
cargo run
```

后端默认监听 `0.0.0.0:8081`。单独运行前端开发服务时，另开终端执行：

```bash
cd web
npm install
npm run dev
```

开发服务通过 `web/vite.config.js` 把 `/api` 转发到后端，代理端口需要与 `[web].port` 一致。后端提供的页面可通过 `http://localhost:8081` 访问。

容器部署应持久化 Station 数据库及 `/app/git_repos`，并确保运行用户可以写入仓库目录。

### 启动和发布排查

| 现象 | 优先检查 |
| --- | --- |
| 启动后没有仓库或初始化停止 | `[git]` 中的 URL、目标分支是否存在、私有仓库凭据和运行环境网络；查看 Station 服务端日志 |
| 页面同步失败 | 当前工作区的仓库状态、远端是否可读、草稿详情是否提示冲突 |
| 校验失败 | 草稿中的配置路径、格式、环境变量，以及后端日志给出的具体文件和错误 |
| Git 推送或 tag 失败 | 令牌写权限、远端分支保护规则、同名 tag 是否已存在 |
| Git 已推送但设备部署失败 | 发布详情中的设备与阶段结果，以及目标设备的管理接口、运行状态和仓库配置 |

Station 的 Git 同步和设备部署是两个阶段。远端已有 tag 只能说明对应 Git 推送曾成功，设备是否切换版本仍以发布详情和设备运行状态为准。

## 知识库同步

知识库同步页面展示资产、Geo、情报、ATT&CK 和 Agent 数据的状态与运行历史。各数据源按需配置。资产使用 PostgreSQL 定时任务，Geo 从 MMDB 手动导入，情报和 ATT&CK 分类字典从 Doris 同步到 Redis，Agent 数据从 Prometheus 同步到 Redis。未配置的数据源不会启动相应任务。

下面是在本机运行时可参考的环境变量示例。根据实际服务地址、数据库名和账号替换占位值；只配置需要启用的数据源。环境变量要在启动 `cargo run` 的同一个终端中设置。

**资产同步**：目标是 Station 使用的 PostgreSQL，资产源库通过主机、端口、库名和账号单独指定。`WP_KSYNC_ASSET_CRON` 是 PostgreSQL `pg_cron` 表达式，示例为每小时执行一次。启用前需要目标 PostgreSQL 支持 `pg_cron`。

```bash
export WP_KSYNC_TARGET_URL='postgres://station_user:YOUR_PASSWORD@127.0.0.1:5432/station'
export WP_KSYNC_ASSET_SOURCE_HOST='127.0.0.1'
export WP_KSYNC_ASSET_SOURCE_PORT='5432'
export WP_KSYNC_ASSET_SOURCE_DATABASE='asset_source'
export WP_KSYNC_ASSET_SOURCE_USERNAME='asset_reader'
export WP_KSYNC_ASSET_SOURCE_PASSWORD='YOUR_SOURCE_PASSWORD'
export WP_KSYNC_ASSET_CRON='0 * * * *'
```

**IP Geo 导入**：将 `.mmdb` 文件放在指定目录，再从知识库同步页面手动选择文件并导入。Geo 与资产可共用 `WP_KSYNC_TARGET_URL`；只启用 Geo 时，也可改用 `WP_KSYNC_GEO_TARGET_URL`。

`ip_geo` 的大洲、国家、省和市名称统一使用 MMDB 中的英文名称；没有英文名称时留空，不回退为其他语言。规则判断国家优先使用稳定的 `country_iso_code`（例如 `CN`），不要依赖国家名称。升级前已导入的数据不会自动改写；选中原 MMDB 文件后点击“重新导入”并确认，可跳过重复版本检查，在导入完成时替换旧表。当前 Geo 仅导入 IPv4 网段。

```bash
export WP_KSYNC_TARGET_URL='postgres://station_user:YOUR_PASSWORD@127.0.0.1:5432/station'
export WP_KSYNC_MMDB_DIR='/absolute/path/to/mmdb'
```

**情报同步**：从 Doris 的 `intel` 数据库读取，写入 Redis。`WP_KSYNC_INTEL_INTERVAL` 的单位是秒，示例为每 300 秒运行一次，最小 60 秒。Doris 端口是 MySQL 协议端口。

```bash
export WP_KSYNC_DORIS_HOST='127.0.0.1'
export WP_KSYNC_DORIS_PORT='9030'
export WP_KSYNC_DORIS_USER='root'
export WP_KSYNC_DORIS_PASSWORD='YOUR_DORIS_PASSWORD'
export WP_KSYNC_REDIS_URL='redis://:YOUR_REDIS_PASSWORD@127.0.0.1:6379/'
export WP_KSYNC_INTEL_INTERVAL='300'
```

**ATT&CK 分类字典**：与情报同步共用 `WP_KSYNC_DORIS_*` 和 `WP_KSYNC_REDIS_URL`，从 `intel.stix_object` 读取 MITRE ATT&CK Enterprise 战术、技术和废止映射，写入 Redis `attck:taxonomy:*`。`WP_KSYNC_ATTCK_INTERVAL` 单位是秒，默认 3600，最小 60。

```bash
export WP_KSYNC_DORIS_HOST='127.0.0.1'
export WP_KSYNC_DORIS_PORT='9030'
export WP_KSYNC_DORIS_USER='root'
export WP_KSYNC_DORIS_PASSWORD='YOUR_DORIS_PASSWORD'
export WP_KSYNC_REDIS_URL='redis://:YOUR_REDIS_PASSWORD@127.0.0.1:6379/'
export WP_KSYNC_ATTCK_INTERVAL='3600'
```

**Agent 同步**：从 Prometheus 读取并写入 Redis，可与情报同步共用 `WP_KSYNC_REDIS_URL`。`WP_KSYNC_AGENT_INTERVAL` 同样以秒为单位，最小 60 秒。

```bash
export WP_KSYNC_AGENT_PROMETHEUS_URL='http://127.0.0.1:9090'
export WP_KSYNC_REDIS_URL='redis://:YOUR_REDIS_PASSWORD@127.0.0.1:6379/'
export WP_KSYNC_AGENT_INTERVAL='300'
```

配置完成后重启 Station，查看启动日志中的 `asset_configured`、`geo_configured`、`intel_configured`、`attck_configured` 和 `agent_configured`，再到知识库同步页面检查任务状态。没有设置对应地址的任务会跳过初始化。示例中的密码仅为占位符，不应原样使用或提交到 Git。

## 开发

```bash
cargo check --workspace --locked
cargo test --workspace --locked
npm --prefix web run build
npm --prefix web test
```

开发时按改动范围运行相应命令；依赖和外部服务不可用时，应先排除环境因素，再判断测试失败原因。前端功能在 `web/src/` 修改，`web/dist/` 由构建生成。版本变更见 [CHANGELOG.md](./CHANGELOG.md)。
