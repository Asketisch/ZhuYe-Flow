#![deny(warnings)]
//! ToolHub 确定性沙箱验证执行器（`executor = "toolhub_verify"`）。
//!
//! 供独立造工具工作流 `builtin-tool-forge` 的测试阶段使用：
//! 1. 读取工作区工具清单（默认 `.toolhub-build/<tool_key>/tool.toml` 或 `config.manifest_path`）；
//! 2. 执行 L1 `validate_toolhub_spec` 静态契约与安全扫描；
//! 3. 在当前沙箱内逐条执行全部 `test_cases` 并核对期望断言；
//! 4. 产出结构化验证报告 `artifacts/tool_test_report.json`；失败时返回 `GateDecision::Rework` 自动打回实现节点。

use std::collections::BTreeMap;

use async_trait::async_trait;
use flow_domain::validate_toolhub_spec;
use flow_harness::toolhub_runtime::{
    ToolHubExecContext, execute_toolhub_spec, verify_test_case_expectation,
};
use flow_protocol::{
    GateDecision, GateFinding, GateResult, NodeSpec, TokenUsage, ToolRuntimeSpec,
    ToolTestCaseResult, ToolVerificationReport,
};
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::toolhub::load_toolhub_manifest_from_workspace;
use crate::{NodeError, NodeExecutor, NodeOutput, NodeRunContext, resolve_workspace_rel_path};

/// `executor = "toolhub_verify"` 确定性工具验证执行器。
pub struct ToolHubVerifyExecutor;

fn resolve_manifest_path(ctx: &NodeRunContext) -> Result<String, NodeError> {
    if let Some(p) = ctx
        .rendered_config
        .get("manifest_path")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Ok(p.to_string());
    }
    if let Some(key) = ctx
        .rendered_config
        .get("tool_key")
        .and_then(|v| v.as_str())
        .or_else(|| {
            ctx.workflow_vars
                .get("desired_tool_key")
                .and_then(|v| v.as_str())
        })
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Ok(format!(".toolhub-build/{key}/tool.toml"));
    }
    // 兜底扫描 `.toolhub-build/*/tool.toml`
    let build_root = ctx.workspace_dir.join(".toolhub-build");
    if let Ok(entries) = std::fs::read_dir(&build_root) {
        let mut candidates: Vec<String> = entries
            .filter_map(Result::ok)
            .filter_map(|e| {
                let p = e.path().join("tool.toml");
                if p.is_file() {
                    Some(format!(
                        ".toolhub-build/{}/tool.toml",
                        e.file_name().to_string_lossy()
                    ))
                } else {
                    None
                }
            })
            .collect();
        candidates.sort();
        if let Some(first) = candidates.into_iter().next() {
            return Ok(first);
        }
    }
    Err(NodeError::InvalidConfig(
        "未找到待验证工具清单，请指定 config.manifest_path 或在 .toolhub-build/<tool_key>/tool.toml 下产出清单"
            .to_string(),
    ))
}

/// 比较两段 `major.minor.patch` 语义化版本号（忽略预发布后缀），判断 `candidate > baseline`。
fn is_semver_greater(candidate: &str, baseline: &str) -> bool {
    let parse = |raw: &str| -> Option<(u64, u64, u64)> {
        let core = raw.trim().trim_start_matches('v').split('-').next()?;
        let mut parts = core.split('.');
        let major = parts.next()?.parse().ok()?;
        let minor = parts.next().unwrap_or("0").parse().ok()?;
        let patch = parts.next().unwrap_or("0").parse().ok()?;
        Some((major, minor, patch))
    };
    match (parse(candidate), parse(baseline)) {
        (Some(c), Some(b)) => c > b,
        _ => candidate.trim() != baseline.trim(),
    }
}

#[async_trait]
impl NodeExecutor for ToolHubVerifyExecutor {
    fn kind(&self) -> &'static str {
        "toolhub_verify"
    }

    async fn execute(&self, node: &NodeSpec, ctx: NodeRunContext) -> Result<NodeOutput, NodeError> {
        let manifest_rel = resolve_manifest_path(&ctx)?;
        let (mut spec, manifest_full) =
            load_toolhub_manifest_from_workspace(&ctx.workspace_dir, &manifest_rel).await?;
        let manifest_dir = manifest_full
            .parent()
            .unwrap_or(&ctx.workspace_dir)
            .to_path_buf();

        // 若工具源码位于清单同级相对文件（如 Script 附带或 WASM 产物相对路径），保持工作区根相对路径一致。
        let mut artifact_sha256: Option<String> = None;
        if let ToolRuntimeSpec::Wasm {
            artifact_uri,
            sha256,
            ..
        } = &mut spec.runtime
            && !artifact_uri.starts_with("local://")
            && flow_domain::validate_wasm_artifact_uri(artifact_uri).is_ok()
        {
            let resolved =
                flow_harness::host_exec::resolve_contained_file(&ctx.workspace_dir, artifact_uri)
                    .or_else(|_| {
                        let rel_dir = manifest_dir
                            .strip_prefix(&ctx.workspace_dir)
                            .unwrap_or_else(|_| std::path::Path::new(""));
                        let combined = rel_dir
                            .join(artifact_uri.as_str())
                            .to_string_lossy()
                            .replace('\\', "/");
                        flow_harness::host_exec::resolve_contained_file(
                            &ctx.workspace_dir,
                            &combined,
                        )
                    });
            if let Ok(candidate) = resolved
                && let Ok(bytes) = tokio::fs::read(&candidate).await
            {
                let mut h = Sha256::new();
                h.update(&bytes);
                let digest: String = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
                if sha256.trim().is_empty() {
                    *sha256 = digest.clone();
                }
                artifact_sha256 = Some(digest);
                if let Ok(root_canon) = ctx.workspace_dir.canonicalize()
                    && let Ok(rel) = candidate.strip_prefix(&root_canon)
                {
                    *artifact_uri = rel.to_string_lossy().replace('\\', "/");
                }
            }
        }

        let mut findings = Vec::new();
        let security_checks = match validate_toolhub_spec(&spec, None) {
            Ok(checks) => checks,
            Err(errs) => {
                for e in errs {
                    findings.push(GateFinding {
                        severity: Some("error".to_string()),
                        title: "ToolHub 静态安全与契约校验未通过".to_string(),
                        evidence: Some(e),
                    });
                }
                Vec::new()
            }
        };

        if spec.test_cases.is_empty() {
            findings.push(GateFinding {
                severity: Some("error".to_string()),
                title: "缺少确定性回归测试用例".to_string(),
                evidence: Some("tool.toml 中必须至少包含 1 条 [[test_cases]] 用例".to_string()),
            });
        }

        // 自迭代模式：强制 SemVer 严格递增，并回归既有已发布版本的全部测试用例。
        let prev_ver = ctx
            .rendered_config
            .get("previous_version")
            .and_then(|v| v.as_str())
            .or_else(|| {
                ctx.workflow_vars
                    .get("target_tool_version")
                    .and_then(|v| v.as_str())
            })
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let is_iterate = ctx
            .workflow_vars
            .get("action")
            .and_then(|v| v.as_str())
            .is_some_and(|a| a.eq_ignore_ascii_case("iterate"))
            || prev_ver.is_some();
        if is_iterate
            && let Some(old_v) = prev_ver
            && !is_semver_greater(&spec.version, old_v)
        {
            findings.push(GateFinding {
                severity: Some("error".to_string()),
                title: "自迭代版本号未递增".to_string(),
                evidence: Some(format!(
                    "新版本 `{}` 必须严格高于基线版本 `{old_v}`（SemVer）",
                    spec.version
                )),
            });
        }

        let mut all_test_cases = spec.test_cases.clone();
        if is_iterate && let Some(prev_spec) = ctx.snapshot.toolhub_tools.get(&spec.key) {
            for tc in &prev_spec.test_cases {
                if !all_test_cases.iter().any(|x| x.name == tc.name) {
                    let mut reg = tc.clone();
                    reg.name = format!("[regression] {}", tc.name);
                    all_test_cases.push(reg);
                }
            }
        }
        if let Some(extra_prev) = ctx.workflow_vars.get("_previous_test_cases").and_then(|v| {
            serde_json::from_value::<Vec<flow_protocol::ToolTestCase>>(v.clone()).ok()
        }) {
            for tc in extra_prev {
                if !all_test_cases
                    .iter()
                    .any(|x| x.name == tc.name || x.name == format!("[regression] {}", tc.name))
                {
                    let mut reg = tc;
                    reg.name = format!("[regression] {}", reg.name);
                    all_test_cases.push(reg);
                }
            }
        }

        let mut available_tools = ctx.snapshot.toolhub_tools.clone();
        available_tools.insert(spec.key.clone(), spec.clone());
        let th_ctx = ToolHubExecContext {
            workspace_dir: ctx.workspace_dir.clone(),
            scratch_dir: ctx.scratch_dir.clone(),
            env: ctx.env.clone(),
            docker_container: ctx.sandbox.container_name.clone(),
            available_tools,
            available_mcps: ctx.snapshot.mcp_servers.clone(),
            artifact_root_dir: ctx.artifact_root_dir.clone(),
            cancel: ctx.cancel.clone(),
            depth: 0,
        };

        let mut case_results = Vec::with_capacity(all_test_cases.len());
        let mut passed_count = 0usize;
        let mut failed_count = 0usize;
        if findings.is_empty() {
            for tc in &all_test_cases {
                let res = execute_toolhub_spec(&spec, tc.input.clone(), &th_ctx).await;
                match verify_test_case_expectation(tc, &res) {
                    Ok(()) => {
                        passed_count += 1;
                        case_results.push(ToolTestCaseResult {
                            name: tc.name.clone(),
                            passed: true,
                            duration_ms: res.duration_ms,
                            output_preview: Some(
                                flow_domain::truncate_preview_utf8(&res.output_text, 1024).0,
                            ),
                            error: None,
                        });
                    }
                    Err(err_msg) => {
                        failed_count += 1;
                        findings.push(GateFinding {
                            severity: Some("error".to_string()),
                            title: format!("测试用例 `{}` 未通过", tc.name),
                            evidence: Some(err_msg.clone()),
                        });
                        case_results.push(ToolTestCaseResult {
                            name: tc.name.clone(),
                            passed: false,
                            duration_ms: res.duration_ms,
                            output_preview: Some(
                                flow_domain::truncate_preview_utf8(&res.output_text, 1024).0,
                            ),
                            error: Some(err_msg),
                        });
                    }
                }
            }
        }

        let all_passed = findings.is_empty() && failed_count == 0 && passed_count > 0;
        let report = ToolVerificationReport {
            tool_key: spec.key.clone(),
            version: spec.version.clone(),
            runtime_kind: spec.runtime.kind(),
            passed: all_passed,
            passed_count,
            failed_count,
            security_checks,
            cases: case_results,
            artifact_sha256,
        };

        let report_rel = ctx
            .rendered_config
            .get("report_path")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("artifacts/tool_test_report.json");
        let report_path = resolve_workspace_rel_path(&ctx.workspace_dir, report_rel)?;
        if let Some(parent) = report_path.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        let report_json = serde_json::to_value(&report).unwrap_or_else(|_| json!({}));
        tokio::fs::write(
            &report_path,
            serde_json::to_vec_pretty(&report_json).unwrap_or_default(),
        )
        .await?;

        let mut outputs = BTreeMap::new();
        outputs.insert("manifest_path".to_string(), json!(manifest_rel));
        outputs.insert("tool_key".to_string(), json!(spec.key));
        outputs.insert("version".to_string(), json!(spec.version));
        outputs.insert("passed".to_string(), json!(all_passed));
        outputs.insert("passed_count".to_string(), json!(passed_count));
        outputs.insert("failed_count".to_string(), json!(failed_count));
        outputs.insert("report".to_string(), report_json);

        let decision = if all_passed {
            GateDecision::Pass
        } else if node.policy.reject_to.is_some() {
            GateDecision::Rework
        } else {
            GateDecision::Fail
        };

        let gate = GateResult {
            decision,
            reason: if all_passed {
                format!(
                    "ToolHub 工具 `{}@{}` 通过静态安全扫描与全部 {passed_count} 条确定性测试用例",
                    spec.key, spec.version
                )
            } else {
                format!(
                    "ToolHub 工具 `{}@{}` 验证未通过（通过 {passed_count} / 失败 {failed_count} / 阻断项 {}）",
                    spec.key,
                    spec.version,
                    findings.len()
                )
            },
            findings,
            ..Default::default()
        };

        Ok(NodeOutput {
            outputs,
            gate_result: Some(gate),
            usage: TokenUsage::default(),
            capability_request: None,
            subflow_request: None,
        })
    }
}
