#![deny(warnings)]
//! DAG 暂停模式（after_current / immediate）、运行时动态断点与 Git 回滚跳转集成测试。

mod interactive_common;

use std::collections::BTreeMap;
use std::time::Duration;

use flow_domain::compute_jump_impact;
use flow_protocol::{
    NodeRunStatus, PauseMode, RepositorySpec, RunStatus, RuntimeBreakpoints, SandboxSpec,
    WorkflowIr, WorkflowMetadata, WorkflowSnapshot, WorkspaceJumpPolicy,
};
use flow_storage::ApplyJumpParams;
use serde_json::json;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use interactive_common::{edge, init_bare_repo, setup_pg_and_engine, shell_task};

#[tokio::test]
async fn pause_modes_and_runtime_breakpoints_pg() {
    let ws = tempfile::tempdir().unwrap();
    let blob_dir = tempfile::tempdir().unwrap();
    let worker_id = format!("pm-w-{}", Uuid::new_v4().simple());
    let (storage, engine, owner_id, proj_id) =
        setup_pg_and_engine(ws.path(), blob_dir.path(), &worker_id, "pm").await;

    let s1 = shell_task("step1", "sleep 0.5 && echo s1 > s1.txt");
    let s2 = shell_task(
        "step2",
        "echo s2-{{ patch_tag | default('none') }} > s2.txt",
    );
    let s3 = shell_task("step3", "cat s2.txt");
    let wf_ir = WorkflowIr {
        schema_version: "v1".to_string(),
        key: format!("wf_pm_{}", Uuid::new_v4().simple()),
        name: "Pause Modes".to_string(),
        description: String::new(),
        extends: None,
        metadata: WorkflowMetadata::default(),
        requirements: vec![],
        defaults: BTreeMap::new(),
        sandbox: SandboxSpec::default(),
        nodes: vec![s1, s2, s3],
        edges: vec![edge("step1", "step2"), edge("step2", "step3")],
        finally_nodes: vec![],
        manager: None,
        capability_policy: None,
        subflow_policy: None,
    };
    let wf_row = storage
        .workflows()
        .upsert_workflow(
            Some(proj_id),
            false,
            None,
            "key = 'x'",
            &wf_ir,
            Some(owner_id),
            false,
        )
        .await
        .unwrap();
    let snap = WorkflowSnapshot {
        workflow: wf_ir,
        roles: BTreeMap::new(),
        skills: BTreeMap::new(),
        mcp_servers: BTreeMap::new(),
        rules: BTreeMap::new(),
        toolhub_tools: BTreeMap::new(),
        runtime_profiles: Default::default(),
        sandbox_profiles: Default::default(),
        frozen_at: chrono::Utc::now(),
    };
    let run = storage
        .runs()
        .create_run(
            Some(proj_id),
            wf_row.id,
            1,
            None,
            Some(owner_id),
            serde_json::to_value(&snap).unwrap(),
            json!({}),
            json!({}),
        )
        .await
        .unwrap();

    // 1) 为 step2 挂载运行时前断点，同时在 step1 执行期发起优雅暂停 (AfterCurrent)
    storage
        .runs()
        .update_runtime_breakpoints(
            run.id,
            &RuntimeBreakpoints {
                before: vec!["step2".to_string()],
                after: vec![],
            },
        )
        .await
        .unwrap();

    let claimed1 = storage
        .runs()
        .claim_specific_run(run.id, &worker_id, 30)
        .await
        .unwrap()
        .unwrap();
    let st_clone = storage.clone();
    tokio::spawn(async move {
        for _ in 0..50 {
            let nrs = st_clone
                .runs()
                .list_node_runs(run.id)
                .await
                .unwrap_or_default();
            if nrs
                .iter()
                .any(|n| n.node_id == "step1" && n.status == "running")
            {
                let _ = st_clone
                    .runs()
                    .request_pause_with_mode(run.id, true, PauseMode::AfterCurrent)
                    .await;
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    });
    let out1 = engine
        .execute_run(&claimed1, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(out1.status, RunStatus::Paused);
    let nrs1 = storage.runs().list_node_runs(run.id).await.unwrap();
    assert!(
        nrs1.iter()
            .any(|n| n.node_id == "step1" && n.status == "succeeded")
    );

    // 2) 恢复执行，应在 step2 执行前触发运行时动态前断点挂起为 Paused
    storage
        .runs()
        .resume_with_patch(run.id, None, None, None, Some(owner_id))
        .await
        .unwrap();
    let claimed2 = storage
        .runs()
        .claim_specific_run(run.id, &worker_id, 30)
        .await
        .unwrap()
        .unwrap();
    let out2 = engine
        .execute_run(&claimed2, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(out2.status, RunStatus::Paused);
    let nrs2 = storage.runs().list_node_runs(run.id).await.unwrap();
    assert!(
        nrs2.iter()
            .any(|n| n.node_id == "step2" && n.status == NodeRunStatus::Paused.as_str())
    );

    // 清掉断点并带变量补丁恢复 -> step2 与 step3 完整成功
    storage
        .runs()
        .update_runtime_breakpoints(run.id, &RuntimeBreakpoints::default())
        .await
        .unwrap();
    let patch = BTreeMap::from([("patch_tag".to_string(), json!("resumed-v2"))]);
    storage
        .runs()
        .resume_with_patch(run.id, Some(&patch), None, Some("step2"), Some(owner_id))
        .await
        .unwrap();
    let claimed3 = storage
        .runs()
        .claim_specific_run(run.id, &worker_id, 30)
        .await
        .unwrap()
        .unwrap();
    let out3 = engine
        .execute_run(&claimed3, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(out3.status, RunStatus::Succeeded);
    let final_run = storage.runs().get_by_id(run.id).await.unwrap().unwrap();
    assert!(
        final_run.variables["nodes"]["step3"]["stdout"]
            .as_str()
            .unwrap()
            .contains("s2-resumed-v2")
    );
}

#[tokio::test]
async fn immediate_pause_and_git_rollback_on_jump_pg() {
    let ws = tempfile::tempdir().unwrap();
    let blob_dir = tempfile::tempdir().unwrap();
    let repo_tmp = tempfile::tempdir().unwrap();
    let bare = init_bare_repo(repo_tmp.path());

    let worker_id = format!("gitj-w-{}", Uuid::new_v4().simple());
    let (storage, engine, owner_id, proj_id) =
        setup_pg_and_engine(ws.path(), blob_dir.path(), &worker_id, "gitj").await;
    let suffix = Uuid::new_v4().simple().to_string();
    let repo_row = storage
        .repositories()
        .upsert(&RepositorySpec {
            id: None,
            project_id: proj_id,
            name: format!("repo_{suffix}"),
            repo_url: format!("file://{}", bare.display()),
            default_branch: "main".to_string(),
            work_branch_prefix: "feat/".to_string(),
            credential_id: None,
            local_path: Some(bare.display().to_string()),
        })
        .await
        .unwrap();

    // step1 写 s1.txt 并 commit；step2 写 dirty_untracked.txt；随后跳回 step1 并选择 RollbackGit
    let step1 = shell_task(
        "step1",
        "git config user.name Tester && git config user.email t@z.dev && echo v1 > s1.txt && git add s1.txt && git commit -m step1-commit",
    );
    let step2 = shell_task("step2", "echo dirty > dirty_untracked.txt");
    let step3 = shell_task("step3", "sleep 4 && echo done");

    let wf_ir = WorkflowIr {
        schema_version: "v1".to_string(),
        key: format!("wf_gitj_{suffix}"),
        name: "Git Rollback Jump".to_string(),
        description: String::new(),
        extends: None,
        metadata: WorkflowMetadata {
            repository_ref: Some(repo_row.name.clone()),
            ..Default::default()
        },
        requirements: vec![],
        defaults: BTreeMap::new(),
        sandbox: SandboxSpec {
            driver: "passthrough".to_string(),
            ..Default::default()
        },
        nodes: vec![step1, step2, step3],
        edges: vec![edge("step1", "step2"), edge("step2", "step3")],
        finally_nodes: vec![],
        manager: None,
        capability_policy: None,
        subflow_policy: None,
    };
    let wf_row = storage
        .workflows()
        .upsert_workflow(
            Some(proj_id),
            false,
            None,
            "key = 'x'",
            &wf_ir,
            Some(owner_id),
            false,
        )
        .await
        .unwrap();
    let snap = WorkflowSnapshot {
        workflow: wf_ir.clone(),
        roles: BTreeMap::new(),
        skills: BTreeMap::new(),
        mcp_servers: BTreeMap::new(),
        rules: BTreeMap::new(),
        toolhub_tools: BTreeMap::new(),
        runtime_profiles: Default::default(),
        sandbox_profiles: Default::default(),
        frozen_at: chrono::Utc::now(),
    };
    let mut run = storage
        .runs()
        .create_run(
            Some(proj_id),
            wf_row.id,
            1,
            None,
            Some(owner_id),
            serde_json::to_value(&snap).unwrap(),
            json!({}),
            json!({}),
        )
        .await
        .unwrap();
    storage
        .runs()
        .set_git_context(run.id, Some(repo_row.id), Some("main"), None, None)
        .await
        .unwrap();
    run = storage.runs().get_by_id(run.id).await.unwrap().unwrap();

    // 运行直到 step3 进入 sleep 4，然后下发 Immediate Pause + 取消执行令牌
    let claimed = storage
        .runs()
        .claim_specific_run(run.id, &worker_id, 30)
        .await
        .unwrap()
        .unwrap();
    let cancel = CancellationToken::new();
    let cancel_clone = cancel.clone();
    let st_clone = storage.clone();
    tokio::spawn(async move {
        for _ in 0..50 {
            let nrs = st_clone
                .runs()
                .list_node_runs(run.id)
                .await
                .unwrap_or_default();
            if nrs
                .iter()
                .any(|n| n.node_id == "step3" && n.status == "running")
            {
                let _ = st_clone
                    .runs()
                    .request_pause_with_mode(run.id, true, PauseMode::Immediate)
                    .await;
                cancel_clone.cancel();
                break;
            }
            tokio::time::sleep(Duration::from_millis(80)).await;
        }
    });
    let out_imm = engine.execute_run(&claimed, cancel).await.unwrap();
    assert_eq!(
        out_imm.status,
        RunStatus::Paused,
        "unexpected outcome: error={:?}",
        out_imm.error
    );
    let nrs = storage.runs().list_node_runs(run.id).await.unwrap();
    assert!(
        nrs.iter()
            .any(|n| n.node_id == "step3" && n.status == "paused"),
        "立即暂停应将运行中的 step3 标记为 paused"
    );
    let s1_nr = nrs.iter().find(|n| n.node_id == "step1").unwrap();
    assert!(
        s1_nr.git_head_sha.is_some(),
        "应记录 step1 执行前 Git HEAD SHA"
    );

    // 选择 RollbackGit 策略回跳到 step1：自动 stash step2 的脏文件并 reset --hard 到 step1 前的 commit
    let reset_ids: Vec<String> = compute_jump_impact(&wf_ir, "step1").into_iter().collect();
    let jumped = storage
        .runs()
        .apply_jump_on_idle_run(ApplyJumpParams {
            run_id: run.id,
            from_node_id: Some("step3"),
            target_node_id: "step1",
            reset_ids: &reset_ids,
            reason: "测试 Git 状态回滚",
            feedback: None,
            inputs: &BTreeMap::new(),
            variables_patch: &BTreeMap::new(),
            workspace_policy: WorkspaceJumpPolicy::RollbackGit,
            actor_user_id: Some(owner_id),
        })
        .await
        .unwrap();
    assert!(jumped.variables.get("_pending_git_rollback").is_some());

    // 在工作区验证脏文件存在，为 step1 挂载运行时后断点以便在 step2 重写之前检验回滚效果
    let run_ws = ws
        .path()
        .join("sandboxes")
        .join("ephemeral")
        .join(format!("run_{}", run.id));
    assert!(run_ws.join("dirty_untracked.txt").exists());
    storage
        .runs()
        .update_runtime_breakpoints(
            run.id,
            &RuntimeBreakpoints {
                before: vec![],
                after: vec!["step1".to_string()],
            },
        )
        .await
        .unwrap();
    let claimed2 = storage
        .runs()
        .claim_specific_run(run.id, &worker_id, 30)
        .await
        .unwrap()
        .unwrap();
    let out_after_rb = engine
        .execute_run(&claimed2, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(out_after_rb.status, RunStatus::Paused);
    assert!(
        !run_ws.join("dirty_untracked.txt").exists(),
        "RollbackGit 应通过 stash 清理跳回节点后的未提交脏文件"
    );
    let stash_list = std::process::Command::new("git")
        .args(["stash", "list"])
        .current_dir(&run_ws)
        .output()
        .unwrap();
    assert!(
        String::from_utf8_lossy(&stash_list.stdout).contains("zhuye-flow-pre-jump-"),
        "应创建跳转前 stash 备份"
    );
}
