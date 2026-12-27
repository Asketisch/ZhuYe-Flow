//! PM 视图扩展 CRUD（移出周期/模块、删除关系/周期/模块/视图及可清空排期更新）。

use chrono::NaiveDate;
use uuid::Uuid;

use super::pm_views::PmViewsRepo;
use crate::StorageError;

/// 可清空字段更新补丁（区分“未传入”与“显式置为 NULL”）。
#[derive(Debug, Default, Clone)]
pub struct IssueSchedulePatch {
    pub parent_issue_id: Option<Option<Uuid>>,
    pub sort_order: Option<f64>,
    pub start_date: Option<Option<NaiveDate>>,
    pub due_date: Option<Option<NaiveDate>>,
    pub estimate_points: Option<Option<i32>>,
}

impl PmViewsRepo {
    pub async fn remove_issue_from_cycle(
        &self,
        project_id: Uuid,
        cycle_id: Uuid,
        issue_id: Uuid,
    ) -> Result<bool, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let n = client
            .execute(
                r#"
                DELETE FROM cycle_issues ci
                USING issue_cycles c
                WHERE ci.cycle_id = c.id AND ci.cycle_id = $1 AND ci.issue_id = $2 AND c.project_id = $3
                "#,
                &[&cycle_id, &issue_id, &project_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(n > 0)
    }

    pub async fn delete_cycle(
        &self,
        project_id: Uuid,
        cycle_id: Uuid,
    ) -> Result<bool, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let n = client
            .execute(
                "DELETE FROM issue_cycles WHERE id = $1 AND project_id = $2",
                &[&cycle_id, &project_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(n > 0)
    }

    pub async fn remove_issue_from_module(
        &self,
        project_id: Uuid,
        module_id: Uuid,
        issue_id: Uuid,
    ) -> Result<bool, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let n = client
            .execute(
                r#"
                DELETE FROM module_issues mi
                USING issue_modules m
                WHERE mi.module_id = m.id AND mi.module_id = $1 AND mi.issue_id = $2 AND m.project_id = $3
                "#,
                &[&module_id, &issue_id, &project_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(n > 0)
    }

    pub async fn delete_module(
        &self,
        project_id: Uuid,
        module_id: Uuid,
    ) -> Result<bool, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let n = client
            .execute(
                "DELETE FROM issue_modules WHERE id = $1 AND project_id = $2",
                &[&module_id, &project_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(n > 0)
    }

    pub async fn delete_relation(
        &self,
        project_id: Uuid,
        relation_id: Uuid,
    ) -> Result<bool, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let n = client
            .execute(
                "UPDATE issue_relations SET deleted_at = NOW() WHERE id = $1 AND project_id = $2 AND deleted_at IS NULL",
                &[&relation_id, &project_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(n > 0)
    }

    pub async fn delete_view(&self, project_id: Uuid, view_id: Uuid) -> Result<bool, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let n = client
            .execute(
                "DELETE FROM issue_views WHERE id = $1 AND project_id = $2",
                &[&view_id, &project_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(n > 0)
    }

    /// 按显式补丁更新需求层级/排期字段（支持将可空列清回 `NULL`，禁止自环与跨项目父需求）。
    pub async fn patch_issue_schedule(
        &self,
        project_id: Uuid,
        issue_id: Uuid,
        patch: &IssueSchedulePatch,
    ) -> Result<(), StorageError> {
        if let Some(Some(parent)) = patch.parent_issue_id
            && parent == issue_id
        {
            return Err(StorageError::InvalidInput("父需求不能指向自身".to_string()));
        }
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        if let Some(Some(parent)) = patch.parent_issue_id {
            let exists = client
                .query_opt(
                    "SELECT id FROM issues WHERE id = $1 AND project_id = $2",
                    &[&parent, &project_id],
                )
                .await
                .map_err(|e| StorageError::Backend(e.to_string()))?;
            if exists.is_none() {
                return Err(StorageError::InvalidInput(
                    "指定的父需求不存在或不属于同一项目".to_string(),
                ));
            }
        }
        let set_parent = patch.parent_issue_id.is_some();
        let parent_val = patch.parent_issue_id.flatten();
        let set_start = patch.start_date.is_some();
        let start_val = patch.start_date.flatten();
        let set_due = patch.due_date.is_some();
        let due_val = patch.due_date.flatten();
        let set_est = patch.estimate_points.is_some();
        let est_val = patch.estimate_points.flatten();

        let n = client
            .execute(
                r#"
                UPDATE issues
                SET parent_issue_id = CASE WHEN $3 THEN $4 ELSE parent_issue_id END,
                    sort_order = COALESCE($5, sort_order),
                    start_date = CASE WHEN $6 THEN $7 ELSE start_date END,
                    due_date = CASE WHEN $8 THEN $9 ELSE due_date END,
                    estimate_points = CASE WHEN $10 THEN $11 ELSE estimate_points END,
                    updated_at = NOW()
                WHERE id = $1 AND project_id = $2
                "#,
                &[
                    &issue_id,
                    &project_id,
                    &set_parent,
                    &parent_val,
                    &patch.sort_order,
                    &set_start,
                    &start_val,
                    &set_due,
                    &due_val,
                    &set_est,
                    &est_val,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        if n == 0 {
            return Err(StorageError::NotFound(
                "需求不存在或不属于该项目".to_string(),
            ));
        }
        Ok(())
    }
}
