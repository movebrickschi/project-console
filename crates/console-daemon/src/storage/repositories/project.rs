use console_proto::{Project, ProjectId, UtcTimestamp};
use rusqlite::{OptionalExtension, Row, params};

use super::{Storage, StorageResult, decode_json, encode_json};

#[derive(Clone)]
pub struct ProjectRepository {
    storage: Storage,
}

impl ProjectRepository {
    pub(crate) fn new(storage: Storage) -> Self {
        Self { storage }
    }

    pub async fn insert(&self, mut project: Project) -> StorageResult<Project> {
        project.git = None;
        let tags_json = encode_json("projects", "tags_json", &project.tags)?;
        let stored = project.clone();
        self.storage
            .execute(move |connection| {
                connection.execute(
                    r#"
                    INSERT INTO projects(
                        id, name, root_path, description, tags_json, archived, pinned,
                        created_at, updated_at
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                    "#,
                    params![
                        stored.id.0,
                        stored.name,
                        stored.root_path,
                        stored.description,
                        tags_json,
                        stored.archived,
                        stored.pinned,
                        stored.created_at.0,
                        stored.updated_at.0,
                    ],
                )?;
                Ok(())
            })
            .await?;
        Ok(project)
    }

    pub async fn get(&self, project_id: &ProjectId) -> StorageResult<Option<Project>> {
        let project_id = project_id.0.clone();
        self.storage
            .execute(move |connection| {
                let row = connection
                    .query_row(
                        r#"
                        SELECT id, name, root_path, description, tags_json, archived, pinned,
                               created_at, updated_at
                        FROM projects
                        WHERE id = ?1
                        "#,
                        params![project_id],
                        ProjectRow::read,
                    )
                    .optional()?;
                row.map(ProjectRow::into_project).transpose()
            })
            .await
    }

    pub async fn list_all(&self) -> StorageResult<Vec<Project>> {
        self.storage
            .execute(|connection| {
                let mut statement = connection.prepare(
                    r#"
                    SELECT id, name, root_path, description, tags_json, archived, pinned,
                           created_at, updated_at
                    FROM projects
                    ORDER BY name COLLATE NOCASE, id
                    "#,
                )?;
                let rows = statement
                    .query_map([], ProjectRow::read)?
                    .collect::<Result<Vec<_>, _>>()?;
                rows.into_iter().map(ProjectRow::into_project).collect()
            })
            .await
    }

    pub async fn update(&self, mut project: Project) -> StorageResult<bool> {
        project.git = None;
        let tags_json = encode_json("projects", "tags_json", &project.tags)?;
        self.storage
            .execute(move |connection| {
                let changed = connection.execute(
                    r#"
                    UPDATE projects
                    SET name = ?2,
                        root_path = ?3,
                        description = ?4,
                        tags_json = ?5,
                        updated_at = ?6
                    WHERE id = ?1
                    "#,
                    params![
                        project.id.0,
                        project.name,
                        project.root_path,
                        project.description,
                        tags_json,
                        project.updated_at.0,
                    ],
                )?;
                Ok(changed == 1)
            })
            .await
    }

    /// Both flags move in one statement so an archive transition can retire the
    /// pin without leaving a torn state behind.
    pub async fn set_archived(
        &self,
        project_id: &ProjectId,
        archived: bool,
        pinned: bool,
        updated_at: UtcTimestamp,
    ) -> StorageResult<bool> {
        let project_id = project_id.0.clone();
        self.storage
            .execute(move |connection| {
                let changed = connection.execute(
                    "UPDATE projects SET archived = ?2, pinned = ?3, updated_at = ?4 WHERE id = ?1",
                    params![project_id, archived, pinned, updated_at.0],
                )?;
                Ok(changed == 1)
            })
            .await
    }

    pub async fn set_pinned(
        &self,
        project_id: &ProjectId,
        pinned: bool,
        updated_at: UtcTimestamp,
    ) -> StorageResult<bool> {
        let project_id = project_id.0.clone();
        self.storage
            .execute(move |connection| {
                let changed = connection.execute(
                    "UPDATE projects SET pinned = ?2, updated_at = ?3 WHERE id = ?1",
                    params![project_id, pinned, updated_at.0],
                )?;
                Ok(changed == 1)
            })
            .await
    }

    pub async fn delete(&self, project_id: &ProjectId) -> StorageResult<bool> {
        let project_id = project_id.0.clone();
        self.storage
            .execute(move |connection| {
                Ok(
                    connection
                        .execute("DELETE FROM projects WHERE id = ?1", params![project_id])?
                        == 1,
                )
            })
            .await
    }
}

struct ProjectRow {
    id: String,
    name: String,
    root_path: String,
    description: String,
    tags_json: String,
    archived: bool,
    pinned: bool,
    created_at: String,
    updated_at: String,
}

impl ProjectRow {
    fn read(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            name: row.get(1)?,
            root_path: row.get(2)?,
            description: row.get(3)?,
            tags_json: row.get(4)?,
            archived: row.get(5)?,
            pinned: row.get(6)?,
            created_at: row.get(7)?,
            updated_at: row.get(8)?,
        })
    }

    fn into_project(self) -> StorageResult<Project> {
        Ok(Project {
            id: self.id.into(),
            name: self.name,
            root_path: self.root_path,
            description: self.description,
            tags: decode_json("projects", "tags_json", &self.tags_json)?,
            archived: self.archived,
            pinned: self.pinned,
            git: None,
            created_at: self.created_at.into(),
            updated_at: self.updated_at.into(),
        })
    }
}
