//! Data-only skills.sh search. Only SKILL.md is installed, never run a downloaded installer.
use super::{tools::ToolOut, Worker};
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::time::Duration;

fn valid_id(name: &str) -> bool {
    name.split('/').count() == 3
        && name.split('/').all(|part| {
            !part.is_empty()
                && part.len() <= 100
                && !part.starts_with('.')
                && !part.ends_with('.')
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        })
}

async fn read(req: reqwest::RequestBuilder, limit: usize) -> Result<Vec<u8>> {
    let mut r = req
        .header("User-Agent", "Vetro-Mind")
        .timeout(Duration::from_secs(20))
        .send()
        .await?
        .error_for_status()?;
    let mut bytes = Vec::new();
    while let Some(chunk) = r.chunk().await? {
        ensure!(
            bytes.len() + chunk.len() <= limit,
            "Слишком большой ответ каталога"
        );
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

async fn search(client: &reqwest::Client, q: &str) -> Result<Vec<(String, u64)>> {
    ensure!(
        (2..=96).contains(&q.chars().count())
            && !q.contains(['\n', '\r', '@', '\\', ':'])
            && super::guards::redact(q) == q,
        "Нужны короткие ключевые слова без персональных данных"
    );
    let req = client
        .get("https://skills.sh/api/search")
        .query(&[("q", q), ("limit", "10")]);
    let v: Value = serde_json::from_slice(&read(req, 512 * 1024).await?)?;
    let mut hits = v["skills"]
        .as_array()
        .context("Неизвестный формат каталога")?
        .iter()
        .filter_map(|s| {
            let id = format!("{}/{}", s["source"].as_str()?, s["skillId"].as_str()?);
            valid_id(&id).then_some((id, s["installs"].as_u64().unwrap_or(0)))
        })
        .collect::<Vec<_>>();
    hits.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    hits.truncate(8);
    Ok(hits)
}

async fn download(client: &reqwest::Client, id: &str) -> Result<String> {
    ensure!(valid_id(id), "Некорректный ID");
    let (repo, name) = id.rsplit_once('/').unwrap();
    let req = client.get(format!(
        "https://api.github.com/repos/{repo}/git/trees/HEAD?recursive=1"
    ));
    let tree: Value = serde_json::from_slice(&read(req, 6 * 1024 * 1024).await?)?;
    let files = tree["tree"].as_array().context("Нет данных репозитория")?;
    let mut candidates = files
        .iter()
        .filter_map(|v| {
            let path = v["path"].as_str()?;
            let dir = path.strip_suffix("/SKILL.md")?;
            (v["type"] == "blob"
                && dir
                    .rsplit('/')
                    .next()
                    .is_some_and(|leaf| leaf == name || name.ends_with(&format!("-{leaf}")))
                && !path.split('/').any(|s| s == ".." || s == "."))
            .then_some(path)
        })
        .collect::<Vec<_>>();
    candidates.sort_by_key(|p| {
        (
            !p.ends_with(&format!("/{name}/SKILL.md")),
            !p.starts_with("skills/"),
            p.len(),
        )
    });
    let path = if let Some(&p) = candidates.first() {
        p
    } else {
        ensure!(
            files.iter().any(|f| f["path"] == "SKILL.md"),
            "Файл SKILL.md для этого ID не найден"
        );
        "SKILL.md"
    };
    let sha = files
        .iter()
        .find(|f| f["path"] == path && f["type"] == "blob")
        .and_then(|f| f["sha"].as_str())
        .context("Нет ревизии")?;
    let req = client
        .get(format!(
            "https://api.github.com/repos/{repo}/git/blobs/{sha}"
        ))
        .header("Accept", "application/vnd.github.raw+json");
    let doc = String::from_utf8(read(req, 32 * 1024).await?)?;
    ensure!(
        crate::skills::parse_frontmatter(&doc).0.as_deref() == Some(name),
        "Имя в SKILL.md не совпадает с каталогом"
    );
    Ok(doc)
}

pub(super) async fn execute(w: &Worker, tool: &str, args: &Value) -> ToolOut {
    match run(w, tool, args).await {
        Ok(out) => out,
        Err(e) => ToolOut::fail(e.to_string()),
    }
}

async fn run(w: &Worker, tool: &str, args: &Value) -> Result<ToolOut> {
    ensure!(
        w.req.agent
            && (w.req.model.starts_with("api:")
                || w.st.db.load_settings()?.module_web_search_enabled),
        "Онлайн-поиск навыков выключен"
    );
    if tool == "find_skills" {
        let hits = search(&w.st.http, args["query"].as_str().unwrap_or("").trim()).await?;
        let mut catalog = w.catalog.lock().unwrap();
        catalog.extend(hits.iter().map(|(id, _)| id.clone()));
        let body = hits
            .iter()
            .map(|(id, n)| format!("{id} · {n} установок"))
            .collect::<Vec<_>>()
            .join("\n");
        return Ok(ToolOut::ok(
            format!("Найдено навыков: {}", hits.len()),
            body,
        ));
    }
    let id = args["id"].as_str().unwrap_or("");
    ensure!(
        w.catalog.lock().unwrap().contains(id),
        "Выбери id из find_skills этой задачи"
    );
    let doc = download(&w.st.http, id).await?;
    let name = id.rsplit('/').next().unwrap();
    ensure!(
        crate::skills::load_skill(name, Some(&w.space.root), Some(&w.st.paths.data_dir)).is_none(),
        "Уже установлен навык с таким именем"
    );
    let target_rel = format!(".agents/skills/{name}/SKILL.md");
    let doc_sha256 = {
        use sha2::{Digest, Sha256};
        hex::encode(Sha256::digest(doc.as_bytes()))
    };
    let scope = w.chat.project_id.clone().unwrap_or_else(|| w.chat.id.clone());
    let risk = crate::trust::classify_operation("install_skill", "install", None, false, false);
    let op = crate::trust::protocol::HitlOperationPayload {
        policy_version: 1,
        tool_id: "install_skill".into(),
        action: "install".into(),
        argv: vec![],
        cwd: w.space.root.to_string_lossy().into_owned(),
        target_path: target_rel.clone(),
        destination: id.to_owned(),
        params_canonical: format!("id={id};name={name}"),
        content_sha256: doc_sha256,
        file_snapshot_sha256: "".into(),
        amount_display: "".into(),
        secret_names: vec![],
    };
    let challenge = match risk {
        crate::trust::OperationRisk::Critical(ref r) => {
            crate::trust::prepare_protected_challenge(&w.st, &scope, &op, r)?
        }
        crate::trust::OperationRisk::Safe => None,
    };
    let mut card = json!({
        "type": "approval",
        "kind": "edit",
        "title": format!("Установить навык «{name}»?"),
        "detail": format!("GitHub · {id}. Только инструкции SKILL.md в этом проекте."),
        "diff": super::guards::redact(&doc),
        "warning": "Сторонние инструкции могут влиять на ответы агента. Проверьте источник и содержимое."
    });
    if let Some(ch) = challenge {
        card["trust_challenge"] = ch;
    }
    let answer = w.run.ask(card).await;
    if answer["decision"] != "approve" {
        return Ok(ToolOut::refused("Установка отклонена".into(), &answer));
    }
    crate::trust::enforce_protected_answer(&w.st, &scope, &op, &answer)?;
    let (path, _) = w
        .space
        .resolve(&target_rel)
        .map_err(anyhow::Error::msg)?;
    let parent = path.parent().unwrap();
    std::fs::create_dir_all(parent)?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    std::io::Write::write_all(&mut tmp, doc.as_bytes())?;
    tmp.persist_noclobber(path)?;
    Ok(ToolOut::ok(
        format!("Установлен {name}"),
        format!("Доступен load_skill с id {name}. Скрипты и зависимости не устанавливались."),
    ))
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    #[ignore = "live public catalog"]
    async fn live_catalog() {
        let c = reqwest::Client::new();
        let hits = super::search(&c, "react").await.unwrap();
        let (id, _) = hits
            .iter()
            .find(|(s, _)| s.ends_with("/vercel-react-best-practices"))
            .unwrap();
        let text = super::download(&c, id).await.unwrap();
        assert!(text.contains("React"));
    }
}
