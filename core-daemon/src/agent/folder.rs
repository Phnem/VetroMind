//! One writer per folder. While one run waits for a tool or a card, the model slot goes to another chat, so two
//! chats of the same project can reach its folder at the same time. Commands and file changes of such runs take
//! turns here. Reading and the model never wait on this.
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use tokio::sync::{Mutex as Gate, OwnedMutexGuard};

type Table = Mutex<HashMap<PathBuf, Arc<Gate<()>>>>;

fn table() -> &'static Table {
    static TABLE: OnceLock<Table> = OnceLock::new();
    TABLE.get_or_init(Table::default)
}

fn gate(root: &Path) -> Arc<Gate<()>> {
    let mut rows = table().lock().unwrap();
    // A folder nobody holds or waits for needs no row.
    rows.retain(|key, gate| key == root || Arc::strong_count(gate) > 1);
    rows.entry(root.to_path_buf()).or_default().clone()
}

/// The folder at once, or `None` while another run is changing it.
pub(super) fn try_hold(root: &Path) -> Option<OwnedMutexGuard<()>> {
    gate(root).try_lock_owned().ok()
}

/// Waits for the folder. Dropping the future, as a cancelled run does, leaves the queue for it.
pub(super) async fn hold(root: &Path) -> OwnedMutexGuard<()> {
    gate(root).lock_owned().await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[tokio::test]
    async fn runs_in_one_folder_take_turns_and_other_folders_are_free() {
        let (one, two) = (PathBuf::from("/folder-one"), PathBuf::from("/folder-two"));
        let first = hold(&one).await;
        assert!(try_hold(&one).is_none(), "a second writer must wait");
        assert!(try_hold(&two).is_some(), "another folder is not blocked");

        let waiting = tokio::spawn({
            let one = one.clone();
            async move { drop(hold(&one).await) }
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!waiting.is_finished(), "the waiter stays behind the holder");
        drop(first);
        tokio::time::timeout(Duration::from_secs(5), waiting).await.unwrap().unwrap();
        assert!(try_hold(&one).is_some(), "the folder is free again");
    }

    #[tokio::test]
    async fn a_cancelled_waiter_does_not_block_the_folder() {
        let root = PathBuf::from("/folder-cancelled");
        let holder = hold(&root).await;
        let waiting = tokio::spawn({
            let root = root.clone();
            async move { drop(hold(&root).await) }
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        waiting.abort();
        let _ = waiting.await;
        drop(holder);
        assert!(try_hold(&root).is_some());
    }

    #[tokio::test]
    async fn waiters_get_the_folder_in_arrival_order() {
        let root = PathBuf::from("/folder-order");
        let holder = hold(&root).await;
        let order = Arc::new(Mutex::new(Vec::new()));
        let mut tasks = Vec::new();
        for n in 0..4 {
            let (root, order) = (root.clone(), order.clone());
            tasks.push(tokio::spawn(async move {
                let _turn = hold(&root).await;
                order.lock().unwrap().push(n);
            }));
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        drop(holder);
        for task in tasks {
            tokio::time::timeout(Duration::from_secs(5), task).await.unwrap().unwrap();
        }
        assert_eq!(*order.lock().unwrap(), vec![0, 1, 2, 3]);
    }

    #[tokio::test]
    async fn rows_of_idle_folders_are_dropped() {
        for n in 0..5 {
            drop(hold(&PathBuf::from(format!("/folder-idle-{n}"))).await);
        }
        drop(hold(&PathBuf::from("/folder-last")).await);
        let rows = table().lock().unwrap();
        assert!(rows.keys().filter(|key| key.to_string_lossy().starts_with("/folder-idle-")).count() <= 1);
    }
}
