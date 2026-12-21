//! A project is a directory registered by the host. Chat ids never double as paths.
use crate::{api::AppState, db::Database};
use anyhow::{ensure, Context, Result};
use axum::{
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Serialize)]
struct Project {
    id: String,
    name: String,
    path: String,
    branch: Option<String>,
    available: bool,
}

fn info(id: String, name: String, dir: &Path) -> Project {
    let available = dir.is_dir() && dir.canonicalize().is_ok_and(|p| p == dir);
    // Reading HEAD is enough for a label. Never run a git command in an attached directory.
    let branch = available
        .then(|| {
            let head = dir.join(".git/HEAD");
            let resolved = head.canonicalize().ok()?;
            if !resolved.starts_with(dir)
                || !resolved.is_file()
                || resolved.metadata().ok()?.len() > 4096
            {
                return None;
            }
            std::fs::read_to_string(resolved)
                .ok()?
                .trim()
                .strip_prefix("ref: refs/heads/")
                .map(str::to_owned)
        })
        .flatten();
    Project {
        id,
        name,
        path: crate::backends::diffusion::plain(dir).display().to_string(),
        branch,
        available,
    }
}

pub(crate) fn root(db: &Database, id: &str) -> Result<PathBuf> {
    let path: String = db.with_conn(|conn| {
        Ok(conn
            .query_row("SELECT root FROM projects WHERE id=?1", [id], |r| r.get(0))
            .optional()?
            .context("Проект не найден")?)
    })?;
    let dir = PathBuf::from(path);
    ensure!(
        dir.is_dir() && dir.canonicalize().is_ok_and(|p| p == dir),
        "Папка проекта недоступна. Проверьте её на хосте"
    );
    Ok(dir)
}

fn register(db: &Database, path: &Path) -> Result<Project> {
    ensure!(
        path.is_absolute() && path.is_dir(),
        "Выберите папку на хосте"
    );
    let dir = path.canonicalize()?;
    let name = dir
        .file_name()
        .and_then(|n| n.to_str())
        .context("Выберите папку внутри диска")?;
    let key = dir.to_str().context("Неподдерживаемое имя папки")?;
    let id: String = db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO projects(id,name,root) VALUES (?1,?2,?3) ON CONFLICT(root) DO NOTHING",
            params![uuid::Uuid::new_v4().to_string(), name, key],
        )?;
        Ok(conn.query_row("SELECT id FROM projects WHERE root=?1", [key], |r| r.get(0))?)
    })?;
    Ok(info(id, name.into(), &dir))
}

fn new_folder(st: &AppState, name: &str) -> Result<Project> {
    let name = name.trim();
    ensure!(
        !name.is_empty()
            && name.chars().count() <= 80
            && !name.starts_with('.')
            && !name.ends_with('.')
            && !name
                .chars()
                .any(|c| c.is_control() || "\\/:*?\"<>|".contains(c)),
        "Укажите название папки без пути и специальных символов"
    );
    let base = st.paths.data_dir.canonicalize()?.join("projects");
    std::fs::create_dir_all(&base)?;
    ensure!(base.canonicalize()? == base, "Недопустимая папка проектов");
    let path = base.join(name);
    std::fs::create_dir(&path)
        .context("Не удалось создать папку. Проверьте имя и наличие одноимённой папки")?;
    let result = register(&st.db, &path);
    if result.is_err() {
        let _ = std::fs::remove_dir(path);
    }
    result
}

async fn respond<T: Serialize + Send + 'static>(
    f: impl FnOnce() -> Result<T> + Send + 'static,
) -> Response {
    match tokio::task::spawn_blocking(f).await {
        Ok(Ok(data)) => Json(data).into_response(),
        Ok(Err(e)) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"error":e.to_string()})),
        )
            .into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}
pub async fn list(State(st): State<Arc<AppState>>) -> Response {
    respond(move || {
        let records = st.db.with_conn(|conn| {
            let mut stmt = conn.prepare("SELECT id,name,root FROM projects ORDER BY rowid DESC")?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        })?;
        Ok(records
            .into_iter()
            .map(|(id, n, p)| info(id, n, Path::new(&p)))
            .collect::<Vec<_>>())
    })
    .await
}
#[derive(Deserialize)]
pub struct NewFolder {
    name: String,
}
#[derive(Deserialize)]
pub struct ExistingFolder {
    path: PathBuf,
}
pub async fn create(State(st): State<Arc<AppState>>, Json(body): Json<NewFolder>) -> Response {
    respond(move || new_folder(&st, &body.name)).await
}
pub async fn attach(State(st): State<Arc<AppState>>, Json(body): Json<ExistingFolder>) -> Response {
    respond(move || {
        ensure!(body.path.is_absolute(), "Выберите папку на хосте");
        let path = body.path.canonicalize()?;
        let data = st.paths.data_dir.canonicalize()?;
        ensure!(
            !data.starts_with(&path)
                && (!path.starts_with(&data)
                    || (path != data.join("projects") && path.starts_with(data.join("projects")))),
            "Выберите папку проекта вне служебных данных хоста"
        );
        register(&st.db, &path)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{agent::tools::Workspace, db::ChatSession};

    #[test]
    fn projects_share_only_the_selected_root() -> Result<()> {
        let (_tmp, st) = crate::remote::tests::test_state();
        let a = new_folder(&st, "Проект A")?;
        let b = new_folder(&st, "Project B")?;
        for invalid in [
            "",
            "..",
            "../outside",
            "foo/bar",
            "x\\y",
            "C:drive",
            "Проект A",
        ] {
            assert!(new_folder(&st, invalid).is_err());
        }
        let folder = root(&st.db, &a.id)?;
        std::fs::create_dir(folder.join(".git"))?;
        std::fs::write(folder.join(".git/HEAD"), "ref: refs/heads/dev/features\n")?;
        let same = register(&st.db, &folder)?;
        assert_eq!(same.id, a.id);
        assert_eq!(same.branch.as_deref(), Some("dev/features"));
        for (chat, project) in [
            ("one", Some(&a.id)),
            ("two", Some(&a.id)),
            ("three", Some(&b.id)),
            ("legacy", None),
        ] {
            st.db.upsert_chat(&ChatSession {
                id: chat.into(),
                title: chat.into(),
                project_id: project.cloned(),
                model_id: None,
                created_at_ms: 1,
                updated_at_ms: 1,
                pinned: false,
            })?;
        }
        let first = Workspace::for_chat(&st, "one")?;
        assert!(first.resolve("../not-allowed").is_err());
        std::fs::write(first.root.join("shared.md"), "contents")?;
        assert_eq!(Workspace::for_chat(&st, "two")?.root, folder);
        assert!(!Workspace::for_chat(&st, "three")?
            .root
            .join("shared.md")
            .exists());
        assert!(Workspace::for_chat(&st, "legacy")?
            .root
            .ends_with("workspaces/legacy"));
        st.db.delete_chat("one")?;
        assert!(folder.join("shared.md").is_file());
        let other = Workspace::for_chat(&st, "three")?;
        other.drop_if_empty();
        assert!(other.root.exists());
        std::fs::remove_dir(&other.root)?;
        assert!(Workspace::for_chat(&st, "three").is_err());
        Ok(())
    }
}
