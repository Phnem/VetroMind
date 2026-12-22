//! A coalescing chat journal. Keep a single sequence number per live chat and
//! a bounded tail of tombstones. Cursors are scoped to a database, not wall time.
use super::*;
use serde_json::{json, Value};

pub(super) fn migrate(conn: &Connection) -> Result<()> {
    let tx = conn.unchecked_transaction()?;
    tx.execute_batch("
        CREATE TABLE IF NOT EXISTS history_clock(singleton INTEGER PRIMARY KEY, epoch TEXT NOT NULL, floor INTEGER NOT NULL);
        INSERT OR IGNORE INTO history_clock VALUES(1,lower(hex(randomblob(16))),0);
        CREATE TABLE IF NOT EXISTS history_changes(seq INTEGER PRIMARY KEY AUTOINCREMENT, chat TEXT NOT NULL UNIQUE, gone INTEGER NOT NULL);
        CREATE INDEX IF NOT EXISTS history_gone ON history_changes(gone,seq);
        INSERT INTO history_changes(chat,gone) SELECT id,0 FROM chats WHERE NOT EXISTS(SELECT 1 FROM history_changes WHERE chat=chats.id)
            ORDER BY pinned DESC, updated_at_ms DESC;")?;
    for (table, event, key, gone) in [
        ("chats", "INSERT", "NEW.id", 0),
        ("chats", "UPDATE", "NEW.id", 0),
        ("chats", "DELETE", "OLD.id", 1),
        ("chat_messages", "INSERT", "NEW.chat_id", 0),
        ("chat_messages", "UPDATE", "NEW.chat_id", 0),
        ("chat_messages", "DELETE", "OLD.chat_id", 0),
    ] {
        // A cascading delete is finalized by the parent trigger.
        let prune = if gone == 1 {
            "
            UPDATE history_clock SET floor=max(floor, coalesce((SELECT seq FROM history_changes WHERE gone=1 ORDER BY seq DESC LIMIT 1 OFFSET 4096),0));
            DELETE FROM history_changes WHERE gone=1 AND seq<=(SELECT floor FROM history_clock);
        "
        } else {
            ""
        };
        tx.execute_batch(&format!(
            "CREATE TRIGGER IF NOT EXISTS journal_{table}_{event} AFTER {event} ON {table} BEGIN
            DELETE FROM history_changes WHERE chat={key};
            INSERT INTO history_changes(chat,gone) VALUES({key},{gone});
            {prune}
            END;"
        ))?;
    }
    tx.commit()?;
    Ok(())
}

impl Database {
    pub fn history_delta(&self, epoch: &str, after: i64) -> Result<Value> {
        self.with_conn(|conn| {
            let tx = conn.unchecked_transaction()?;
            let (identity, floor, head): (String, i64, i64) = tx.query_row(
                "SELECT epoch, floor, coalesce((SELECT max(seq) FROM history_changes),0)
                 FROM history_clock WHERE singleton=1",
                [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
            // On a full sync the first few pages of still-live chats can predate the
            // oldest retained deletion. Bind those pages to the current cutoff.
            let snapshot = format!("{identity}.{floor}");
            let valid = epoch == identity && after >= floor || epoch == snapshot;
            let reset = !valid || after > head || after < 0;
            let mut cursor = if reset { 0 } else { after };
            let mut chats = Vec::new();
            let mut removed = Vec::new();
            let mut size = 0;
            let mut changes = tx.prepare(
                "SELECT j.seq,j.chat,c.title,c.updated_at_ms,c.pinned,p.name
                 FROM history_changes j LEFT JOIN chats c ON c.id=j.chat
                 LEFT JOIN projects p ON p.id=c.project_id WHERE j.seq>?1 ORDER BY j.seq LIMIT 24",
            )?;
            let mut messages = tx.prepare(
                "SELECT id,parent_id,role,content,chosen FROM chat_messages WHERE chat_id=?1 ORDER BY rowid",
            )?;
            let mut rows = changes.query([cursor])?;
            while let Some(row) = rows.next()? {
                cursor = row.get(0)?;
                let id: String = row.get(1)?;
                if let Some(title) = row.get::<_, Option<String>>(2)? {
                    let turns = messages.query_map([&id], |r| {
                        let text: String = r.get(3)?;
                        let role: String = r.get(2)?;
                        let text = if role == "assistant" {
                            crate::agent::context::strip_meta(&text)
                        } else {
                            text
                        };
                        size += text.len();
                        Ok(json!({
                            "id": r.get::<_, String>(0)?, "parent": r.get::<_, Option<String>>(1)?,
                            "role": role, "text": text, "chosen": r.get::<_, bool>(4)?
                        }))
                    })?.collect::<rusqlite::Result<Vec<_>>>()?;
                    chats.push(json!({
                        "id": id, "title": title, "updated": row.get::<_, i64>(3)?,
                        "pinned": row.get::<_, bool>(4)?, "project": row.get::<_, Option<String>>(5)?,
                        "turns": turns
                    }));
                } else {
                    removed.push(id);
                }
                if size >= 512 * 1024 { break; }
            }
            let epoch = if cursor < floor { snapshot } else { identity };
            Ok(json!({
                "epoch": epoch, "cursor": cursor, "reset": reset, "more": cursor < head,
                "chats": chats, "removed": removed
            }))
        })
    }
}

#[test]
fn history_cursor_pages_edits_restarts_and_deletions() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("history.db");
    let db = Database::open(&path)?;
    for n in 0..28 {
        db.upsert_chat(&ChatSession {
            id: n.to_string(),
            project_id: None,
            title: "test".into(),
            model_id: None,
            pinned: false,
            created_at_ms: 1,
            updated_at_ms: 1,
        })?;
    }
    let page = db.history_delta("", 0)?;
    assert_eq!(page["more"], true);
    assert_eq!(page["reset"], true);
    let epoch = page["epoch"].as_str().unwrap();
    let second = db.history_delta(epoch, page["cursor"].as_i64().unwrap())?;
    assert_eq!(second["chats"].as_array().unwrap().len(), 4);
    let cursor = second["cursor"].as_i64().unwrap();
    drop(db);
    let db = Database::open(&path)?;
    assert_eq!(db.history_delta(epoch, cursor)?["chats"], json!([]));
    db.edit_chat("0", Some("renamed"), Some(true))?;
    db.add_message(&ChatMessageRecord {
        id: "a".into(),
        chat_id: "0".into(),
        role: "user".into(),
        content: "hello".into(),
        model_id: None,
        created_at_ms: 1,
    })?;
    let delta = db.history_delta(epoch, cursor)?;
    assert_eq!(delta["chats"].as_array().unwrap().len(), 1);
    assert_eq!(delta["chats"][0]["title"], "renamed");
    assert_eq!(delta["chats"][0]["turns"][0]["text"], "hello");
    db.delete_chat("0")?;
    assert_eq!(db.history_delta(epoch, cursor)?["removed"], json!(["0"]));
    assert_eq!(db.history_delta("other", cursor)?["reset"], true);
    db.with_conn(|c| {
        c.execute("UPDATE history_clock SET floor=?1", [cursor + 1])?;
        Ok(())
    })?;
    let restart = db.history_delta(epoch, cursor)?;
    assert_eq!(restart["reset"], true);
    let rest = db.history_delta(
        restart["epoch"].as_str().unwrap(),
        restart["cursor"].as_i64().unwrap(),
    )?;
    assert_eq!(rest["reset"], false);
    assert_eq!(rest["more"], false);
    assert_eq!(rest["epoch"], epoch);
    Ok(())
}
