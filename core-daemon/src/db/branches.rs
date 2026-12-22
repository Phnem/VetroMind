use super::{ChatMessageRecord, Database, Revision};
use anyhow::{ensure, Context, Result};
use rusqlite::{params, Connection};
use serde::Serialize;

// Each sibling group remembers its own selection, even when an ancestor is hidden.
// The active path is the only history sent to the model or returned by search.
const PATH: &str = "
WITH RECURSIVE path(id, depth) AS (
  SELECT id, 0 FROM chat_messages WHERE chat_id=?1 AND parent_id IS NULL AND chosen=1
  UNION ALL
  SELECT child.id, path.depth+1 FROM path JOIN chat_messages child
    ON child.parent_id=path.id AND child.chat_id=?1 AND child.chosen=1
) ";

#[derive(Serialize)]
pub struct VisibleMessage {
    #[serde(flatten)]
    pub message: ChatMessageRecord,
    pub branch_index: i64,
    pub branch_count: i64,
}

pub(super) fn migrate(conn: &Connection) -> Result<()> {
    let tx = conn.unchecked_transaction()?;
    if !tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('chat_messages') WHERE name='parent_id')",
        [],
        |r| r.get::<_, bool>(0),
    )? {
        tx.execute_batch("
          ALTER TABLE chat_messages ADD COLUMN parent_id TEXT;
          ALTER TABLE chat_messages ADD COLUMN chosen INTEGER NOT NULL DEFAULT 1;
          CREATE TEMP TABLE chat_links AS
            SELECT id, lag(id) OVER (PARTITION BY chat_id ORDER BY created_at_ms,rowid) AS parent
            FROM chat_messages;
          CREATE UNIQUE INDEX chat_link_id ON chat_links(id);
          UPDATE chat_messages SET parent_id=(SELECT parent FROM chat_links WHERE id=chat_messages.id);
          DROP TABLE chat_links;
          CREATE INDEX chat_children ON chat_messages(chat_id,parent_id);
          CREATE UNIQUE INDEX selected_child ON chat_messages(chat_id,parent_id) WHERE chosen=1;
          CREATE UNIQUE INDEX selected_root ON chat_messages(chat_id) WHERE chosen=1 AND parent_id IS NULL;
        ")?;
    }
    // The first child continues its parent's history row. Each later sibling starts
    // a new row identified by its own message id. chosen changes, membership never does.
    if !tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('chat_messages') WHERE name='branch_id')",
        [],
        |r| r.get::<_, bool>(0),
    )? {
        tx.execute_batch(
            "
            ALTER TABLE chat_messages ADD COLUMN branch_id TEXT;
            CREATE INDEX history_paths ON chat_messages(chat_id,branch_id);
            CREATE INDEX history_forks ON chat_messages(chat_id) WHERE branch_id=id;
        ",
        )?;
        // Linear chats already have the right NULL value, including all 0.7 chats.
        if tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM chat_messages WHERE chosen=0)",
            [],
            |r| r.get::<_, bool>(0),
        )? {
            tx.execute_batch("
                CREATE TEMP TABLE branch_map AS
                WITH RECURSIVE paths(id,branch) AS (
                    SELECT m.id, CASE WHEN m.rowid != (SELECT min(s.rowid) FROM chat_messages s
                        WHERE s.chat_id=m.chat_id AND s.parent_id IS NULL) THEN m.id END
                    FROM chat_messages m WHERE m.parent_id IS NULL
                    UNION ALL
                    SELECT m.id, CASE WHEN m.rowid != (SELECT min(s.rowid) FROM chat_messages s
                        WHERE s.chat_id=m.chat_id AND s.parent_id=m.parent_id) THEN m.id ELSE p.branch END
                    FROM paths p JOIN chat_messages m ON m.parent_id=p.id
                ) SELECT id,branch FROM paths WHERE branch IS NOT NULL;
                CREATE UNIQUE INDEX branch_map_id ON branch_map(id);
                UPDATE chat_messages SET branch_id=(SELECT branch FROM branch_map WHERE id=chat_messages.id)
                    WHERE id IN (SELECT id FROM branch_map);
                DROP TABLE branch_map;
            ")?;
        }
    }
    tx.commit()?;
    Ok(())
}

fn insert(conn: &Connection, m: &ChatMessageRecord, parent: Option<&str>) -> Result<()> {
    conn.execute(
        "INSERT INTO chat_messages(id,chat_id,role,content,model_id,created_at_ms,parent_id,branch_id)
                  VALUES (?1,?2,?3,?4,?5,?6,?7,
                    CASE WHEN EXISTS(SELECT 1 FROM chat_messages WHERE chat_id=?2 AND parent_id IS ?7)
                         THEN ?1 ELSE (SELECT branch_id FROM chat_messages WHERE id=?7) END)",
        params![
            m.id,
            m.chat_id,
            m.role,
            m.content,
            m.model_id,
            m.created_at_ms,
            parent
        ],
    )?;
    Ok(())
}

fn touch(conn: &Connection, chat: &str, timestamp: i64, reset_summary: bool) -> Result<()> {
    if reset_summary {
        conn.execute("DELETE FROM chat_summaries WHERE chat_id=?1", [chat])?;
    }
    conn.execute(
        "UPDATE chats SET updated_at_ms=max(updated_at_ms+1,?2) WHERE id=?1",
        params![chat, timestamp],
    )?;
    Ok(())
}

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<ChatMessageRecord> {
    Ok(ChatMessageRecord {
        id: r.get(0)?,
        chat_id: r.get(1)?,
        role: r.get(2)?,
        content: r.get(3)?,
        model_id: r.get(4)?,
        created_at_ms: r.get(5)?,
    })
}

const FIELDS: &str = "SELECT m.id,m.chat_id,m.role,m.content,m.model_id,m.created_at_ms";
const ORDER: &str = " FROM path JOIN chat_messages m ON m.id=path.id ORDER BY path.depth";

fn visible(conn: &Connection, chat: &str) -> Result<Vec<VisibleMessage>> {
    let mut stmt = conn.prepare(&format!("{PATH}{FIELDS},
        (SELECT count(*) FROM chat_messages s WHERE s.chat_id=m.chat_id AND s.parent_id IS m.parent_id AND s.rowid<=m.rowid),
        (SELECT count(*) FROM chat_messages s WHERE s.chat_id=m.chat_id AND s.parent_id IS m.parent_id)
        {ORDER}"))?;
    let rows = stmt.query_map([chat], |r| {
        Ok(VisibleMessage {
            message: row(r)?,
            branch_index: r.get(6)?,
            branch_count: r.get(7)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

impl Database {
    pub fn add_message(&self, msg: &ChatMessageRecord) -> Result<()> {
        self.with_conn_mut(|conn| {
            let tx = conn.transaction()?;
            Self::append_turn(&tx, msg)?;
            tx.commit()?;
            Ok(())
        })
    }

    pub(crate) fn append_turn(tx: &Connection, msg: &ChatMessageRecord) -> Result<()> {
        let parent: Option<String> = tx.query_row(
            &format!("{PATH} SELECT (SELECT id FROM path ORDER BY depth DESC LIMIT 1)"),
            [&msg.chat_id],
            |r| r.get(0),
        )?;
        insert(tx, msg, parent.as_deref())?;
        touch(tx, &msg.chat_id, msg.created_at_ms, false)
    }

    pub fn list_messages(&self, chat: &str) -> Result<Vec<ChatMessageRecord>> {
        let conn = self.conn.lock().unwrap();
        Self::read_messages(&conn, chat)
    }

    fn read_messages(conn: &Connection, chat: &str) -> Result<Vec<ChatMessageRecord>> {
        let mut stmt = conn.prepare(&format!("{PATH}{FIELDS}{ORDER}"))?;
        let rows = stmt.query_map([chat], row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn visible_messages(&self, chat: &str) -> Result<Vec<VisibleMessage>> {
        visible(&self.conn.lock().unwrap(), chat)
    }

    // Never mutate the original prompt: a quote may still point at it on its own branch.
    pub fn commit_revision(&self, draft: &Revision, answer: &ChatMessageRecord) -> Result<()> {
        let user = draft.rows.last().context("Нет запроса")?;
        let chat = &user.chat_id;
        ensure!(
            &answer.chat_id == chat
                && answer.role == "assistant"
                && !answer.content.trim().is_empty(),
            "Нет нового ответа"
        );
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        ensure!(
            Self::read_messages(&tx, chat)? == draft.original,
            "История уже изменилась. Обновите чат"
        );
        let mut parent = draft.original[..draft.fork].last().map(|m| m.id.as_str());
        if let Some(previous) = draft.original.get(draft.fork) {
            tx.execute(
                "UPDATE chat_messages SET chosen=0 WHERE chat_id=?1 AND id=?2",
                params![chat, previous.id],
            )?;
        }
        if draft.fork < draft.rows.len() {
            insert(&tx, user, parent)?;
            parent = Some(&user.id);
        }
        let mut next = answer.clone();
        next.created_at_ms = answer
            .created_at_ms
            .max(user.created_at_ms.saturating_add(1));
        insert(&tx, &next, parent)?;
        touch(&tx, chat, next.created_at_ms, true)?;
        tx.commit()?;
        Ok(())
    }

    pub fn switch_branch(
        &self,
        chat: &str,
        at: &str,
        direction: i32,
        last: &str,
    ) -> Result<Vec<VisibleMessage>> {
        ensure!(matches!(direction, -1 | 1), "Неверное направление");
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        let path = Self::read_messages(&tx, chat)?;
        ensure!(
            path.last().is_some_and(|m| m.id == last) && path.iter().any(|m| m.id == at),
            "История уже изменилась. Обновите чат"
        );
        let mut stmt=tx.prepare("SELECT id FROM chat_messages WHERE chat_id=?1
            AND parent_id IS (SELECT parent_id FROM chat_messages WHERE id=?2 AND chat_id=?1) ORDER BY rowid")?;
        let ids = stmt
            .query_map(params![chat, at], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        drop(stmt);
        let index = ids
            .iter()
            .position(|id| id == at)
            .context("Сообщение не найдено")?;
        let next = index
            .checked_add_signed(direction as isize)
            .and_then(|n| ids.get(n))
            .context("Ветка не найдена")?;
        tx.execute("UPDATE chat_messages SET chosen=0 WHERE id=?1", [at])?;
        tx.execute("UPDATE chat_messages SET chosen=1 WHERE id=?1", [next])?;
        touch(&tx, chat, chrono::Utc::now().timestamp_millis(), true)?;
        let result = visible(&tx, chat)?;
        tx.commit()?;
        Ok(result)
    }
}

#[derive(Serialize)]
pub struct HistoryChat {
    #[serde(flatten)]
    chat: super::ChatSession,
    branches: Vec<HistoryBranch>,
}

#[derive(Serialize)]
struct HistoryBranch {
    id: String,
    parent: Option<String>,
    title: String,
}

impl Database {
    // One indexed scan of the fork points. Regular turns and alternative transcripts
    // are not loaded into the chat list.
    pub fn chat_history(&self) -> Result<Vec<HistoryChat>> {
        let conn = self.conn.lock().unwrap();
        let mut by_chat = std::collections::HashMap::<String, Vec<HistoryBranch>>::new();
        let mut stmt = conn.prepare(
            "SELECT m.chat_id, m.id, p.branch_id, substr(m.content,1,4096)
             FROM chat_messages m LEFT JOIN chat_messages p ON p.id=m.parent_id
             WHERE m.branch_id=m.id ORDER BY m.chat_id,m.rowid",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            let text: String = r.get(3)?;
            let clean = crate::agent::context::strip_meta(&text);
            let title = crate::agent::context::chat_title(&clean);
            by_chat.entry(r.get(0)?).or_default().push(HistoryBranch {
                id: r.get(1)?,
                parent: r.get(2)?,
                title,
            });
        }
        Ok(Self::read_chats(&conn)?
            .into_iter()
            .map(|chat| HistoryChat {
                branches: by_chat.remove(&chat.id).unwrap_or_default(),
                chat,
            })
            .collect())
    }

    // An explicit history selection opens that row's own continuation. Restore all
    // ancestors atomically while retaining choices in unrelated subtrees.
    pub fn open_history_branch(
        &self,
        chat: &str,
        branch: Option<&str>,
        expected: i64,
    ) -> Result<Vec<VisibleMessage>> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        ensure!(
            tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM chats WHERE id=?1 AND updated_at_ms=?2)",
                params![chat, expected],
                |r| r.get::<_, bool>(0)
            )?,
            "История уже изменилась. Обновите чат"
        );
        let changes = {
            let mut stmt=tx.prepare("
                WITH RECURSIVE lineage(id,parent_id,chosen) AS (
                    SELECT id,parent_id,chosen FROM chat_messages WHERE rowid=(
                        SELECT max(rowid) FROM chat_messages WHERE chat_id=?1 AND branch_id IS ?2)
                    UNION ALL
                    SELECT m.id,m.parent_id,m.chosen FROM chat_messages m JOIN lineage l ON l.parent_id=m.id
                    WHERE m.chat_id=?1
                ) SELECT id,parent_id FROM lineage WHERE chosen=0")?;
            let rows = stmt.query_map(params![chat, branch], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
            })?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        if changes.is_empty() {
            ensure!(tx.query_row("SELECT EXISTS(SELECT 1 FROM chat_messages WHERE chat_id=?1 AND branch_id IS ?2)",
                params![chat,branch],|r|r.get::<_,bool>(0))?, "Ветка не найдена");
        } else {
            for (id, parent) in changes {
                tx.execute("UPDATE chat_messages SET chosen=0 WHERE chat_id=?1 AND parent_id IS ?2 AND chosen=1",
                    params![chat,parent])?;
                tx.execute("UPDATE chat_messages SET chosen=1 WHERE id=?1", [id])?;
            }
            touch(&tx, chat, chrono::Utc::now().timestamp_millis(), true)?;
        }
        let result = visible(&tx, chat)?;
        tx.commit()?;
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::ChatSession;

    #[test]
    fn original_siblings_and_nested_history_are_independently_addressable() -> Result<()> {
        let db = Database::in_memory()?;
        db.upsert_chat(&ChatSession {
            project_id: None,
            pinned: false,
            id: "c".into(),
            title: "Root".into(),
            model_id: None,
            created_at_ms: 1,
            updated_at_ms: 1,
        })?;
        let message = |id: &str, role: &str| ChatMessageRecord {
            id: id.into(),
            role: role.into(),
            content: id.into(),
            chat_id: "c".into(),
            model_id: None,
            created_at_ms: 10,
        };
        db.add_message(&message("u", "user"))?;
        db.add_message(&message("a", "assistant"))?;
        let retry = |at: &str, id: &str| -> Result<()> {
            let draft = Revision::prepare(db.list_messages("c")?, Some(at), None, None)?;
            db.commit_revision(&draft, &message(id, "assistant"))
        };
        retry("a", "B")?;
        db.add_message(&message("later", "user"))?;
        db.add_message(&message("response", "assistant"))?;
        retry("response", "nested")?;
        retry("B", "C")?;
        let version = || db.list_chats().unwrap()[0].updated_at_ms;
        let stale = version();
        let select = |id: Option<&str>| db.open_history_branch("c", id, version());
        let last = |id: Option<&str>| select(id).unwrap().last().unwrap().message.id.clone();
        for pass in 0..2 {
            if pass == 1 {
                // Recreate the schema from before history rows were introduced.
                let conn = db.conn.lock().unwrap();
                conn.execute_batch(
                    "DROP INDEX history_paths; DROP INDEX history_forks;
                    ALTER TABLE chat_messages DROP COLUMN branch_id;",
                )?;
                migrate(&conn)?;
            }
            let list = db.chat_history()?;
            assert_eq!(list.len(), 1);
            let nodes = list[0]
                .branches
                .iter()
                .map(|b| (b.id.as_str(), b.parent.as_deref()))
                .collect::<Vec<_>>();
            assert_eq!(nodes, [("B", None), ("nested", Some("B")), ("C", None)]);
            assert_eq!(last(None), "a");
            assert!(db.open_history_branch("c", Some("B"), stale).is_err());
            assert_eq!(last(Some("nested")), "nested");
            assert_eq!(last(Some("B")), "response");
            assert_eq!(last(Some("C")), "C");
            assert!(select(Some("unknown")).is_err());
        }
        Ok(())
    }
}
