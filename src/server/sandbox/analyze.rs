//! 沙盒运行结果分析逻辑。

use std::fs;
use std::path::{Path, PathBuf};

use regex::Regex;

use crate::utils::SystemKind;
use crate::utils::sandbox::collect_output_checks;

use super::{Conclusion, OutputFileStatus};

/// 沙盒阶段执行中的错误详情。
#[derive(Debug)]
pub struct StageError {
    pub summary: String,
    pub code: Option<String>,
}

impl StageError {
    /// 使用摘要构造错误。
    pub fn new(summary: impl Into<String>) -> Self {
        StageError {
            summary: summary.into(),
            code: None,
        }
    }

    /// 构造同时包含错误码的错误。
    pub fn with_code(summary: impl Into<String>, code: impl Into<String>) -> Self {
        StageError {
            summary: summary.into(),
            code: Some(code.into()),
        }
    }
}

/// 运行期的统计指标，供结论计算使用。
#[derive(Default, Debug, Clone)]
pub struct RuntimeMetrics {
    pub input_count: usize,
    pub miss_count: usize,
    pub error_count: usize,
    pub output_count: usize,
    pub passed: bool,
    pub daemon_ready: bool,
    pub wpgen_exit_code: Option<i32>,
    pub wpgen_generated: Option<usize>,
}

/// 运行输出分析结果，包含诊断日志与指标。
#[derive(Debug, Clone)]
pub struct RuntimeAnalysis {
    pub output_checks: Vec<OutputFileStatus>,
    pub metrics: RuntimeMetrics,
    pub log_text: String,
    pub passed: bool,
}

/// 分析生成器输出是否成功，并返回样本数量。
pub fn analyse_generator_result(
    system: SystemKind,
    log_path: &Path,
) -> Result<(usize, String), StageError> {
    if contains_keyword(log_path, &["error", "panic"])? {
        let snippet = read_tail_snippet(log_path, 400)
            .map(|s| format!(": {}", s))
            .unwrap_or_default();
        return Err(StageError::with_code(
            format!("{} 日志包含错误信息{}", generator_name(system), snippet),
            "GENERATOR_STDERR",
        ));
    }

    let content =
        std::fs::read_to_string(log_path).map_err(|err| StageError::new(err.to_string()))?;
    let generated_re = match system {
        SystemKind::Wparse => Regex::new(r"generated\s*=\s*(\d+)").unwrap(),
        // 发送日志同时包含 Generated / Sent 时，只统计实际发送条数。
        SystemKind::WfusionSec | SystemKind::WfusionMetrics => {
            let sent = Regex::new(r"(?i)sent\s+(\d+)\s+events").unwrap();
            if sent.is_match(&content) {
                sent
            } else {
                Regex::new(r"(?i)generated\s+(\d+)\s+events").unwrap()
            }
        }
    };
    if !generated_re.is_match(&content) {
        return Err(StageError::with_code(
            format!("未能解析 {} 输出中的生成条数", generator_name(system)),
            "GENERATOR_PARSE_FAILED",
        ));
    }
    let count: usize = generated_re
        .captures_iter(&content)
        .filter_map(|caps| caps.get(1))
        .filter_map(|m| m.as_str().parse::<usize>().ok())
        .sum();
    if count == 0 {
        return Err(StageError::with_code(
            format!("{} 未生成任何样本", generator_name(system)),
            "GENERATOR_ZERO_SAMPLE",
        ));
    }
    Ok((
        count,
        format!("{} 生成 {} 条样本", generator_name(system), count),
    ))
}

/// 汇总 daemon 输出结果，包括输出文件与日志指标。
pub fn analyse_runtime_output(
    system: SystemKind,
    project_dir: &Path,
    daemon_stdout: &Path,
    expected_success: usize,
) -> Result<RuntimeAnalysis, StageError> {
    let output_checks = match system {
        SystemKind::Wparse => {
            collect_output_checks(project_dir).map_err(|err| StageError::new(err.to_string()))?
        }
        SystemKind::WfusionSec | SystemKind::WfusionMetrics => {
            collect_wfusion_output_checks(project_dir)?
        }
    };
    let success_output_path = match system {
        SystemKind::Wparse => project_dir.join("data/out_dat/all.json"),
        SystemKind::WfusionSec | SystemKind::WfusionMetrics => {
            resolve_wfusion_success_output_path(project_dir)
        }
    };
    let monitor_output_path = project_dir.join("data/out_dat/metrics.ndjson");
    let output_count = count_file_lines(&success_output_path).map_err(|err| {
        StageError::new(format!(
            "统计 {} 输出条数失败: {}",
            success_output_path.display(),
            err
        ))
    })?;
    let monitor_count =
        count_file_lines(&monitor_output_path).map_err(|err| StageError::new(err.to_string()))?;

    let stdout = std::fs::read_to_string(daemon_stdout).unwrap_or_default();
    let lower_stdout = stdout.to_lowercase();

    let mut metrics = RuntimeMetrics {
        miss_count: lower_stdout.matches("rule miss").count(),
        error_count: lower_stdout.matches(" error ").count(),
        output_count,
        ..Default::default()
    };

    let mut log_lines = Vec::new();
    log_lines.push("运行输出文件检查：".to_string());
    for check in &output_checks {
        let observation_suffix = if check.affects_pass {
            ""
        } else if project_dir.join(&check.relative_path) == success_output_path {
            "，计入成功输出统计"
        } else {
            "，仅观察，不参与通过判定"
        };
        log_lines.push(format!("$ cat {} | wc -l", check.relative_path));
        if check.line_count == 0 {
            log_lines.push(format!(
                "结果: 0 行（{}{}）",
                check.meaning, observation_suffix
            ));
        } else {
            log_lines.push(format!(
                "结果: {} 行（{}{}）",
                check.line_count, check.meaning, observation_suffix
            ));
            if check.affects_pass {
                log_lines.push(format!(
                    "[DIAG] {} 非空: {}",
                    check.relative_path, check.meaning
                ));
            }
        }
        log_lines.push(String::new());
    }
    // WFusion 的业务 sink 已在 output_checks 中逐个展示，避免再次重复打印主告警文件。
    // WParse 没有按业务 sink 拆分的输出检查，仍保留 all.json 的成功输出摘要。
    if matches!(system, SystemKind::Wparse) {
        log_lines.push(format!(
            "$ cat {} | wc -l",
            success_output_path
                .strip_prefix(project_dir)
                .unwrap_or(&success_output_path)
                .display()
        ));
        log_lines.push(format!("结果: {} 行（成功输出数据）", metrics.output_count));
        log_lines.push(String::new());
    }
    if system.is_wfusion() {
        log_lines.push("$ cat data/out_dat/metrics.ndjson | wc -l".to_string());
        log_lines.push(format!("结果: {} 行（监控输出数据）", monitor_count));
        log_lines.push(String::new());
    }

    log_lines.push(format!("{} 日志指标：", daemon_name(system)));
    log_lines.push(format!("模拟发送数量 {} 条", expected_success));
    log_lines.push(format!("成功输出数量 {} 条", metrics.output_count));
    log_lines.push(format!("rule miss 次数: {}", metrics.miss_count));
    if metrics.miss_count > 0 {
        log_lines.push(format!("[DIAG] rule miss 计数 {} 次", metrics.miss_count));
    }
    let passed = match system {
        SystemKind::Wparse => {
            output_checks
                .iter()
                .filter(|item| item.affects_pass)
                .all(|item| item.is_empty)
                && metrics.output_count >= expected_success
        }
        SystemKind::WfusionSec | SystemKind::WfusionMetrics => {
            output_checks
                .iter()
                .filter(|item| item.affects_pass)
                .all(|item| item.is_empty)
                && metrics.output_count > 0
        }
    };
    metrics.passed = passed;

    Ok(RuntimeAnalysis {
        output_checks,
        metrics,
        log_text: log_lines.join("\n"),
        passed,
    })
}

/// 检查日志文件中是否包含任一关键字。
fn contains_keyword(path: &Path, needles: &[&str]) -> Result<bool, StageError> {
    if !path.exists() {
        return Ok(false);
    }
    let content = std::fs::read_to_string(path).map_err(|err| StageError::new(err.to_string()))?;
    let lower = content.to_lowercase();
    Ok(needles
        .iter()
        .any(|keyword| lower.contains(&keyword.to_lowercase())))
}

/// 读取日志尾部片段，用于错误摘要展示。
fn read_tail_snippet(path: &Path, max_chars: usize) -> Option<String> {
    if !path.exists() {
        return None;
    }
    let content = std::fs::read_to_string(path).ok()?;
    let lines: Vec<&str> = content.lines().collect();
    let start = lines.len().saturating_sub(10);
    let mut snippet = lines[start..].join("\n");
    if snippet.len() > max_chars {
        snippet.truncate(max_chars);
        snippet.push_str("...");
    }
    Some(snippet)
}

/// 统计单个文件的行数。
fn count_file_lines(path: &Path) -> Result<usize, std::io::Error> {
    if !path.exists() {
        return Ok(0);
    }
    let content = std::fs::read_to_string(path)?;
    Ok(content.lines().count())
}

/// 依据运行指标得出最终结论。
pub fn finalize_conclusion(
    output_checks: &[OutputFileStatus],
    metrics: &RuntimeMetrics,
) -> Conclusion {
    let mut conclusion = Conclusion {
        output_file_checks: output_checks.to_vec(),
        suspected_files: output_checks
            .iter()
            .filter(|item| item.affects_pass && !item.is_empty)
            .map(|item| item.relative_path.clone())
            .collect(),
        input_count: metrics.input_count,
        runtime_miss_count: metrics.miss_count,
        runtime_error_count: metrics.error_count,
        runtime_output_count: metrics.output_count,
        daemon_ready: Some(metrics.daemon_ready),
        wpgen_exit_code: metrics.wpgen_exit_code,
        wpgen_generated_count: metrics.wpgen_generated,
        ..Default::default()
    };
    conclusion.passed = metrics.passed;

    conclusion
}

fn collect_wfusion_output_checks(project_dir: &Path) -> Result<Vec<OutputFileStatus>, StageError> {
    let specs = [
        ("data/out_dat/default.ndjson", "事件落入默认输出"),
        ("data/out_dat/error.ndjson", "运行处理出现错误"),
    ];
    let mut results = Vec::new();
    for (relative, meaning) in specs {
        let path = project_dir.join(relative);
        let line_count = count_file_lines(&path).map_err(|err| StageError::new(err.to_string()))?;
        results.push(OutputFileStatus {
            relative_path: relative.to_string(),
            is_empty: line_count == 0,
            line_count,
            meaning: meaning.to_string(),
            affects_pass: true,
        });
    }

    let business_outputs = collect_wfusion_business_outputs(project_dir)?;
    if business_outputs.is_empty() {
        // 兼容没有 business.d 配置的旧沙盒：至少保留主业务输出检查。
        let relative = resolve_wfusion_success_output_path(project_dir)
            .strip_prefix(project_dir)
            .unwrap_or_else(|_| Path::new("data/out_dat/sdm_alert.json"))
            .to_string_lossy()
            .to_string();
        let line_count = count_file_lines(&project_dir.join(&relative))
            .map_err(|err| StageError::new(err.to_string()))?;
        results.push(OutputFileStatus {
            relative_path: relative,
            is_empty: line_count == 0,
            line_count,
            meaning: "成功输出数据".to_string(),
            affects_pass: false,
        });
        return Ok(results);
    }

    for relative in business_outputs {
        let path = project_dir.join(&relative);
        let line_count = count_file_lines(&path).map_err(|err| StageError::new(err.to_string()))?;
        results.push(OutputFileStatus {
            relative_path: relative,
            is_empty: line_count == 0,
            line_count,
            meaning: "业务输出数据".to_string(),
            // 业务输出本身是预期结果，是否有业务产出由 metrics.output_count 判断，
            // 不能因为业务文件非空就被误判为“异常输出”。
            affects_pass: false,
        });
    }
    Ok(results)
}

/// 根据沙盒实际生效的 business sink 配置收集所有 JSON 输出文件。
///
/// 不写死 `sdm_alert.json`，这样 `sdm_alert_entity.json`、`sdm_evidence.json` 等
/// 多个 yield 输出也会在分析日志中逐个执行 `cat ... | wc -l`。
fn collect_wfusion_business_outputs(project_dir: &Path) -> Result<Vec<String>, StageError> {
    let sink_dir = project_dir.join("topology/sinks/business.d");
    let mut files = Vec::new();
    collect_toml_files(&sink_dir, &mut files)
        .map_err(|err| StageError::new(format!("扫描 wfusion business sink 失败: {err}")))?;
    files.sort();

    let mut outputs = Vec::new();
    for file in files {
        let content = fs::read_to_string(&file).map_err(|err| {
            StageError::new(format!(
                "读取 wfusion business sink {} 失败: {err}",
                file.display()
            ))
        })?;
        let Some(output_file) = find_sink_output_file(&content) else {
            continue;
        };
        let Some(file_name) = Path::new(&output_file).file_name() else {
            continue;
        };
        let relative = Path::new("data/out_dat")
            .join(file_name)
            .to_string_lossy()
            .replace(std::path::MAIN_SEPARATOR, "/");
        if !outputs.iter().any(|item| item == &relative) {
            outputs.push(relative);
        }
    }
    outputs.sort();
    Ok(outputs)
}

fn collect_toml_files(dir: &Path, files: &mut Vec<PathBuf>) -> Result<(), std::io::Error> {
    if !dir.is_dir() {
        return Ok(());
    }
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            collect_toml_files(&path, files)?;
        } else if path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("toml"))
        {
            files.push(path);
        }
    }
    Ok(())
}

/// 读取业务 sink 参数区中的 `file = "..."` 配置。
fn find_sink_output_file(content: &str) -> Option<String> {
    let mut in_sink_params = false;
    for line in content.lines() {
        let trimmed = line.trim();
        let is_array_section = trimmed.starts_with("[[") && trimmed.ends_with("]]");
        let is_section = !is_array_section && trimmed.starts_with('[') && trimmed.ends_with(']');

        if is_array_section {
            in_sink_params = false;
            continue;
        }
        if is_section {
            in_sink_params = trimmed == "[sink_group.sinks.params]";
            continue;
        }
        if in_sink_params {
            let Some(value) = trimmed.strip_prefix("file") else {
                continue;
            };
            let Some(value) = value.trim_start().strip_prefix('=') else {
                continue;
            };
            let value = value.trim_start().strip_prefix('"')?;
            let end = value.find('"')?;
            return Some(value[..end].to_string());
        }
    }
    None
}

/// 解析 WFusion 沙盒的主业务告警文件。
///
/// 沙盒统一写入 `all.json`；保留旧告警文件名作为兼容回退。
fn resolve_wfusion_success_output_path(project_dir: &Path) -> std::path::PathBuf {
    let output_dir = project_dir.join("data/out_dat");
    for file_name in ["all.json", "sdm_alert.json", "alert.json"] {
        let path = output_dir.join(file_name);
        if path.is_file() {
            return path;
        }
    }
    output_dir.join("all.json")
}

fn daemon_name(system: SystemKind) -> &'static str {
    match system {
        SystemKind::Wparse => "wparse",
        SystemKind::WfusionSec | SystemKind::WfusionMetrics => "wfusion",
    }
}

fn generator_name(system: SystemKind) -> &'static str {
    match system {
        SystemKind::Wparse => "wpgen",
        SystemKind::WfusionSec | SystemKind::WfusionMetrics => "wfgen",
    }
}

/// 从实际发送日志汇总场景，避免将消息条数误作场景数量。
pub fn wfusion_scenario_summary(log_path: &Path) -> String {
    let content = fs::read_to_string(log_path).unwrap_or_default();
    let sent = Regex::new(r"(?i)sent\s+(\d+)\s+events").unwrap();
    let mut scenarios: Vec<(String, usize)> = Vec::new();
    for line in content.lines() {
        if let Some(path) = line.strip_prefix("--- 场景: ") {
            let name = path.split("/models/scenarios/").last().unwrap_or(path);
            scenarios.push((name.to_string(), 0));
        } else if let Some(caps) = sent.captures(line)
            && let Some((_, count)) = scenarios.last_mut()
        {
            *count += caps[1].parse::<usize>().unwrap_or(0);
        }
    }
    let mut lines = vec![format!("实际执行 {} 个 WFG 场景：", scenarios.len())];
    for (i, (name, count)) in scenarios.iter().enumerate() {
        lines.push(format!("{}. {}：发送 {} 条消息", i + 1, name, count));
    }
    lines.push(format!(
        "合计：{} 个场景，发送 {} 条消息",
        scenarios.len(),
        scenarios.iter().map(|(_, n)| n).sum::<usize>()
    ));
    lines.join("\n")
}
