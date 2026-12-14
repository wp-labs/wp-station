//! 三工作区固定目录布局工具。
//!
//! 只服务当前两个固定系统：
//! - `wparse` 使用 models 和 infra 两个仓库
//! - 两个 WFusion 工作区各使用一个包含完整项目树的仓库
//!
//! 不尝试做动态系统注册，而是直接返回约定好的仓库路径。

use crate::constants::project::DIR_GIT_ROOT;
use crate::server::{RepoLayout, Setting};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use strum::{AsRefStr, Display, EnumString};

/// 测试进程可通过该变量将项目仓库重定向到隔离目录，避免集成测试改写真实仓库。
const TEST_WORKSPACE_ROOT_ENV: &str = "WP_STATION_TEST_WORKSPACE_ROOT";

fn project_workspace_root() -> PathBuf {
    std::env::var_os(TEST_WORKSPACE_ROOT_ENV)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| Setting::workspace_root().clone())
}

/// 当前 Station 支持的工作区标识。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, EnumString)]
#[serde(rename_all = "kebab-case")]
#[strum(serialize_all = "kebab-case")]
pub enum SystemKind {
    /// WParse 配置工作区。
    Wparse,
    /// WFusion 安全规则工作区；同时兼容旧数据库/API 的 `wfusion` 值。
    #[serde(alias = "wfusion", alias = "wfusion_sec")]
    #[strum(
        serialize = "wfusion-sec",
        serialize = "wfusion",
        serialize = "wfusion_sec"
    )]
    WfusionSec,
    /// WFusion 运营指标规则工作区。
    WfusionMetrics,
}

/// 双仓库中的顶层区域。
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Display, EnumString, AsRefStr,
)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum ProjectArea {
    /// 规则模型类仓库。
    Models,
    /// 基础设施配置类仓库。
    Infra,
}

/// 单个系统在本地工作区中的双仓库布局。
#[derive(Debug, Clone)]
pub struct SystemProjectLayout {
    /// 所属系统标识。
    pub system: SystemKind,
    /// 规则模型仓库根目录。
    pub models_root: PathBuf,
    /// 基础设施配置仓库根目录。
    pub infra_root: PathBuf,
}

impl SystemProjectLayout {
    /// 返回指定区域对应的根目录。
    pub fn area_root(&self, area: ProjectArea) -> PathBuf {
        match area {
            ProjectArea::Models => self.models_root.clone(),
            ProjectArea::Infra => self.infra_root.clone(),
        }
    }

    /// 转换为通用的 `RepoLayout` 结构。
    pub fn as_repo_layout(&self) -> RepoLayout {
        RepoLayout {
            models_root: self.models_root.clone(),
            infra_root: self.infra_root.clone(),
            connectors_root: self.infra_root.clone(),
            single_repo: self.system.is_wfusion(),
        }
    }

    /// 返回工作区是否运行在 WFusion 引擎上。
    pub fn is_wfusion(&self) -> bool {
        self.system.is_wfusion()
    }
}

impl SystemKind {
    /// 判断工作区是否使用 WFusion 运行时和规则语法。
    pub const fn is_wfusion(self) -> bool {
        matches!(self, Self::WfusionSec | Self::WfusionMetrics)
    }

    /// 返回系统运行时的稳定标识。
    pub const fn runtime_kind(self) -> &'static str {
        if self.is_wfusion() {
            "wfusion"
        } else {
            "wparse"
        }
    }

    /// 将历史 `wfusion` 值归一到默认的 sec 工作区。
    pub const fn canonical(self) -> Self {
        match self {
            Self::WfusionSec => Self::WfusionSec,
            Self::WfusionMetrics => Self::WfusionMetrics,
            Self::Wparse => Self::Wparse,
        }
    }
}

impl AsRef<str> for SystemKind {
    fn as_ref(&self) -> &str {
        match self {
            Self::Wparse => "wparse",
            Self::WfusionSec => "wfusion-sec",
            Self::WfusionMetrics => "wfusion-metrics",
        }
    }
}

impl std::fmt::Display for SystemKind {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(AsRef::<str>::as_ref(self))
    }
}

/// 返回工作区对应的本地 Git 仓库目录别名。
pub fn repo_name(system: SystemKind, area: ProjectArea) -> &'static str {
    match (system, area) {
        (SystemKind::Wparse, ProjectArea::Models) => "wparse-models",
        (SystemKind::Wparse, ProjectArea::Infra) => "wparse-infra",
        (SystemKind::WfusionSec, _) => "wfusion-sec",
        (SystemKind::WfusionMetrics, _) => "wfusion-metrics",
    }
}

/// 根据 system 解析固定目录布局。
pub fn layout_for_system(system: SystemKind) -> SystemProjectLayout {
    let root = project_workspace_root().join(DIR_GIT_ROOT);
    let models_root = root.join(repo_name(system, ProjectArea::Models));
    let infra_root = if system.is_wfusion() {
        models_root.clone()
    } else {
        root.join(repo_name(system, ProjectArea::Infra))
    };
    SystemProjectLayout {
        system,
        models_root,
        infra_root,
    }
}

/// 枚举当前支持的全部系统布局。
pub fn all_system_layouts() -> Vec<SystemProjectLayout> {
    [
        SystemKind::Wparse,
        SystemKind::WfusionSec,
        SystemKind::WfusionMetrics,
    ]
    .into_iter()
    .map(layout_for_system)
    .collect()
}
