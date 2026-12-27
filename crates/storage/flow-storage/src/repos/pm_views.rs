//! PM 层级模型仓储：Cycles 迭代周期、Modules 需求模块、关联关系、标签与命名视图契约。

use chrono::{DateTime, NaiveDate, Utc};
use deadpool_postgres::Pool;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::StorageError;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IssueCycleRow {
    pub id: Uuid,
    pub project_id: Uuid,
    pub name: String,
    pub description: String,
    pub start_date: NaiveDate,
    pub end_date: NaiveDate,
    pub issue_count: i64,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IssueModuleRow {
    pub id: Uuid,
    pub project_id: Uuid,
    pub name: String,
    pub description: String,
    pub status: String,
    pub start_date: Option<NaiveDate>,
    pub target_date: Option<NaiveDate>,
    pub issue_count: i64,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IssueRelationRow {
    pub id: Uuid,
    pub project_id: Uuid,
    pub src_issue_id: Uuid,
    pub dst_issue_id: Uuid,
    pub relation_type: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IssueViewRow {
    pub id: Uuid,
    pub project_id: Uuid,
    pub name: String,
    pub description: String,
    pub filters_json: Value,
    pub rich_filters_json: Value,
    pub display_filters_json: Value,
    pub display_properties_json: Value,
    pub created_at: DateTime<Utc>,
}

/// PM 迭代/模块/关系/视图仓储。
#[derive(Clone)]
pub struct PmViewsRepo {
    pub(crate) pool: Pool,
}

impl PmViewsRepo {
    pub fn new(pool: Pool) -> Self {
        Self { pool }
    }

    pub async fn list_cycles(&self, project_id: Uuid) -> Result<Vec<IssueCycleRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                r#"
                SELECT c.id, c.project_id, c.name, c.description, c.start_date, c.end_date,
                       COUNT(ci.issue_id)::BIGINT, c.created_at
                FROM issue_cycles c
                LEFT JOIN cycle_issues ci ON ci.cycle_id = c.id
                WHERE c.project_id = $1
                GROUP BY c.id
                ORDER BY c.start_date DESC
                "#,
                &[&project_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows
            .into_iter()
            .map(|r| IssueCycleRow {
                id: r.get(0),
                project_id: r.get(1),
                name: r.get(2),
                description: r.get(3),
                start_date: r.get(4),
                end_date: r.get(5),
                issue_count: r.get(6),
                created_at: r.get(7),
            })
            .collect())
    }

    pub async fn create_cycle(
        &self,
        project_id: Uuid,
        name: &str,
        description: &str,
        start_date: NaiveDate,
        end_date: NaiveDate,
        created_by: Option<Uuid>,
    ) -> Result<IssueCycleRow, StorageError> {
        if end_date < start_date {
            return Err(StorageError::InvalidInput(
                "迭代结束日期不能早于开始日期".to_string(),
            ));
        }
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let id = Uuid::new_v4();
        let r = client
            .query_one(
                r#"
                INSERT INTO issue_cycles (id, project_id, name, description, start_date, end_date, created_by)
                VALUES ($1,$2,$3,$4,$5,$6,$7)
                RETURNING id, project_id, name, description, start_date, end_date, created_at
                "#,
                &[&id, &project_id, &name, &description, &start_date, &end_date, &created_by],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(IssueCycleRow {
            id: r.get(0),
            project_id: r.get(1),
            name: r.get(2),
            description: r.get(3),
            start_date: r.get(4),
            end_date: r.get(5),
            issue_count: 0,
            created_at: r.get(6),
        })
    }

    pub async fn add_issue_to_cycle(
        &self,
        project_id: Uuid,
        cycle_id: Uuid,
        issue_id: Uuid,
    ) -> Result<(), StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let n = client
            .execute(
                r#"
                INSERT INTO cycle_issues (cycle_id, issue_id)
                SELECT c.id, i.id
                FROM issue_cycles c
                JOIN issues i ON i.project_id = c.project_id
                WHERE c.id = $1 AND i.id = $2 AND c.project_id = $3
                ON CONFLICT DO NOTHING
                "#,
                &[&cycle_id, &issue_id, &project_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        if n == 0 {
            let valid: i64 = client
                .query_one(
                    "SELECT COUNT(*)::BIGINT FROM issue_cycles c JOIN issues i ON i.project_id = c.project_id WHERE c.id = $1 AND i.id = $2 AND c.project_id = $3",
                    &[&cycle_id, &issue_id, &project_id],
                )
                .await
                .map_err(|e| StorageError::Backend(e.to_string()))?
                .get(0);
            if valid == 0 {
                return Err(StorageError::NotFound(
                    "迭代周期或需求不存在，或不属于该项目".to_string(),
                ));
            }
        }
        Ok(())
    }

    pub async fn list_modules(
        &self,
        project_id: Uuid,
    ) -> Result<Vec<IssueModuleRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                r#"
                SELECT m.id, m.project_id, m.name, m.description, m.status, m.start_date, m.target_date,
                       COUNT(mi.issue_id)::BIGINT, m.created_at
                FROM issue_modules m
                LEFT JOIN module_issues mi ON mi.module_id = m.id
                WHERE m.project_id = $1
                GROUP BY m.id
                ORDER BY m.created_at DESC
                "#,
                &[&project_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows
            .into_iter()
            .map(|r| IssueModuleRow {
                id: r.get(0),
                project_id: r.get(1),
                name: r.get(2),
                description: r.get(3),
                status: r.get(4),
                start_date: r.get(5),
                target_date: r.get(6),
                issue_count: r.get(7),
                created_at: r.get(8),
            })
            .collect())
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn create_module(
        &self,
        project_id: Uuid,
        name: &str,
        description: &str,
        status: &str,
        start_date: Option<NaiveDate>,
        target_date: Option<NaiveDate>,
        lead_user_id: Option<Uuid>,
    ) -> Result<IssueModuleRow, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let id = Uuid::new_v4();
        let r = client
            .query_one(
                r#"
                INSERT INTO issue_modules (
                    id, project_id, name, description, status, start_date, target_date, lead_user_id
                ) VALUES ($1,$2,$3,$4,$5,$6,$7,$8)
                RETURNING id, project_id, name, description, status, start_date, target_date, created_at
                "#,
                &[&id, &project_id, &name, &description, &status, &start_date, &target_date, &lead_user_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(IssueModuleRow {
            id: r.get(0),
            project_id: r.get(1),
            name: r.get(2),
            description: r.get(3),
            status: r.get(4),
            start_date: r.get(5),
            target_date: r.get(6),
            issue_count: 0,
            created_at: r.get(7),
        })
    }

    pub async fn add_issue_to_module(
        &self,
        project_id: Uuid,
        module_id: Uuid,
        issue_id: Uuid,
    ) -> Result<(), StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let n = client
            .execute(
                r#"
                INSERT INTO module_issues (module_id, issue_id)
                SELECT m.id, i.id
                FROM issue_modules m
                JOIN issues i ON i.project_id = m.project_id
                WHERE m.id = $1 AND i.id = $2 AND m.project_id = $3
                ON CONFLICT DO NOTHING
                "#,
                &[&module_id, &issue_id, &project_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        if n == 0 {
            let valid: i64 = client
                .query_one(
                    "SELECT COUNT(*)::BIGINT FROM issue_modules m JOIN issues i ON i.project_id = m.project_id WHERE m.id = $1 AND i.id = $2 AND m.project_id = $3",
                    &[&module_id, &issue_id, &project_id],
                )
                .await
                .map_err(|e| StorageError::Backend(e.to_string()))?
                .get(0);
            if valid == 0 {
                return Err(StorageError::NotFound(
                    "模块或需求不存在，或不属于该项目".to_string(),
                ));
            }
        }
        Ok(())
    }

    pub async fn create_relation(
        &self,
        project_id: Uuid,
        src_issue_id: Uuid,
        dst_issue_id: Uuid,
        relation_type: &str,
    ) -> Result<IssueRelationRow, StorageError> {
        if src_issue_id == dst_issue_id {
            return Err(StorageError::InvalidInput(
                "需求不能与自身建立关联关系".to_string(),
            ));
        }
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let count: i64 = client
            .query_one(
                "SELECT COUNT(*)::BIGINT FROM issues WHERE project_id = $1 AND id = ANY($2)",
                &[&project_id, &[src_issue_id, dst_issue_id].as_slice()],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?
            .get(0);
        if count != 2 {
            return Err(StorageError::NotFound(
                "源需求或目标需求不存在，或不属于同一项目".to_string(),
            ));
        }
        let id = Uuid::new_v4();
        let r = client
            .query_one(
                r#"
                INSERT INTO issue_relations (id, project_id, src_issue_id, dst_issue_id, relation_type)
                VALUES ($1,$2,$3,$4,$5)
                ON CONFLICT (src_issue_id, dst_issue_id, relation_type) WHERE deleted_at IS NULL
                DO UPDATE SET relation_type = EXCLUDED.relation_type
                RETURNING id, project_id, src_issue_id, dst_issue_id, relation_type, created_at
                "#,
                &[&id, &project_id, &src_issue_id, &dst_issue_id, &relation_type],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(IssueRelationRow {
            id: r.get(0),
            project_id: r.get(1),
            src_issue_id: r.get(2),
            dst_issue_id: r.get(3),
            relation_type: r.get(4),
            created_at: r.get(5),
        })
    }

    pub async fn list_relations(
        &self,
        project_id: Uuid,
    ) -> Result<Vec<IssueRelationRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                r#"
                SELECT id, project_id, src_issue_id, dst_issue_id, relation_type, created_at
                FROM issue_relations
                WHERE project_id = $1 AND deleted_at IS NULL
                ORDER BY created_at DESC
                "#,
                &[&project_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows
            .into_iter()
            .map(|r| IssueRelationRow {
                id: r.get(0),
                project_id: r.get(1),
                src_issue_id: r.get(2),
                dst_issue_id: r.get(3),
                relation_type: r.get(4),
                created_at: r.get(5),
            })
            .collect())
    }

    pub async fn list_views(&self, project_id: Uuid) -> Result<Vec<IssueViewRow>, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let rows = client
            .query(
                r#"
                SELECT id, project_id, name, description, filters_json,
                       rich_filters_json, display_filters_json, display_properties_json, created_at
                FROM issue_views
                WHERE project_id = $1
                ORDER BY created_at DESC
                "#,
                &[&project_id],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(rows
            .into_iter()
            .map(|r| IssueViewRow {
                id: r.get(0),
                project_id: r.get(1),
                name: r.get(2),
                description: r.get(3),
                filters_json: r.get(4),
                rich_filters_json: r.get(5),
                display_filters_json: r.get(6),
                display_properties_json: r.get(7),
                created_at: r.get(8),
            })
            .collect())
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn create_view(
        &self,
        project_id: Uuid,
        name: &str,
        description: &str,
        filters_json: &Value,
        rich_filters_json: &Value,
        display_filters_json: &Value,
        display_properties_json: &Value,
        created_by: Option<Uuid>,
    ) -> Result<IssueViewRow, StorageError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        let id = Uuid::new_v4();
        let r = client
            .query_one(
                r#"
                INSERT INTO issue_views (
                    id, project_id, name, description, filters_json,
                    rich_filters_json, display_filters_json, display_properties_json, created_by
                ) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9)
                RETURNING id, project_id, name, description, filters_json,
                          rich_filters_json, display_filters_json, display_properties_json, created_at
                "#,
                &[
                    &id,
                    &project_id,
                    &name,
                    &description,
                    filters_json,
                    rich_filters_json,
                    display_filters_json,
                    display_properties_json,
                    &created_by,
                ],
            )
            .await
            .map_err(|e| StorageError::Backend(e.to_string()))?;
        Ok(IssueViewRow {
            id: r.get(0),
            project_id: r.get(1),
            name: r.get(2),
            description: r.get(3),
            filters_json: r.get(4),
            rich_filters_json: r.get(5),
            display_filters_json: r.get(6),
            display_properties_json: r.get(7),
            created_at: r.get(8),
        })
    }
}
