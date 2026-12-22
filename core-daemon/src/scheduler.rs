//! In-memory inference queue. A ticket belongs to the HTTP request (including
//! its response body) or pipeline node. Dropping either releases the ticket.
use serde::Serialize;
use std::sync::{
    atomic::{AtomicI64, Ordering},
    Arc, Mutex,
};
use std::time::Instant;
use tokio::sync::watch;
use uuid::Uuid;

const MAX_JOBS: usize = 64;
const PROMOTE_AFTER_SECS: u64 = 30;

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Chat,
    Pipeline,
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Queued,
    Running,
    Cancelling,
}

#[derive(Clone, Serialize)]
pub struct Job {
    pub id: String,
    pub model_id: String,
    pub source: Source,
    pub status: Status,
    pub submitted_at_ms: i64,
    pub started_at_ms: Option<i64>,
    pub response_bytes: u64,
}

#[derive(Serialize)]
pub struct Snapshot {
    pub jobs: Vec<Job>,
    pub serial: bool,
    pub memory_pressure: bool,
}

struct Entry {
    job: Job,
    submitted: Instant,
    tx: watch::Sender<Status>,
}

#[derive(Default)]
struct Queue {
    entries: Vec<Entry>,
    serial: bool,
    memory_pressure: bool,
    /// Requests the server of a model decodes at once. Absent means one.
    slots: std::collections::HashMap<String, u32>,
}

impl Queue {
    // Stable ordering within each class. Old background requests eventually
    // share the interactive priority, including when chats arrive continuously.
    fn dispatch(&mut self) {
        let now = Instant::now();
        self.entries.sort_by_key(|e| {
            (
                e.job.status == Status::Queued,
                e.job.status == Status::Queued
                    && e.job.source == Source::Pipeline
                    && now.duration_since(e.submitted).as_secs() < PROMOTE_AFTER_SECS,
                e.submitted,
            )
        });
        // A running or cancelling job keeps its slot until its ticket is dropped.
        let mut held: std::collections::HashMap<&String, u32> = std::collections::HashMap::new();
        let mut any = false;
        for entry in &mut self.entries {
            if self.serial && any {
                break;
            }
            let used = held.entry(&entry.job.model_id).or_default();
            if entry.job.status != Status::Queued {
                *used += 1;
                any = true;
                continue;
            }
            let limit = self.slots.get(&entry.job.model_id).copied().unwrap_or(1).max(1);
            if *used < limit {
                *used += 1;
                any = true;
                entry.job.started_at_ms = Some(chrono::Utc::now().timestamp_millis());
                entry.job.status = Status::Running;
                entry.tx.send_replace(Status::Running);
            }
        }
    }
}

#[derive(Clone, Default)]
pub struct Scheduler(Arc<Mutex<Queue>>);

#[derive(Debug, thiserror::Error)]
pub enum JobError {
    #[error("Очередь заполнена. Повторите запрос позже.")]
    Full,
    #[error("Задание отменено")]
    Cancelled,
    #[error(
        "У модели есть активные задания. Дождитесь завершения или отмените их в разделе «Система»."
    )]
    Busy,
}

impl Scheduler {
    pub fn configure(&self, do_not_disturb: bool, memory_pressure: bool) {
        let mut q = self.0.lock().unwrap();
        q.memory_pressure = memory_pressure;
        q.serial = do_not_disturb || memory_pressure;
        q.dispatch();
    }

    /// How many requests the server of this model decodes at once. Called when the model starts, since the
    /// count is fixed by its command line. Queued requests that now fit start at once.
    pub fn set_slots(&self, model_id: &str, slots: u32) {
        let mut q = self.0.lock().unwrap();
        if slots > 1 {
            q.slots.insert(model_id.into(), slots);
        } else {
            q.slots.remove(model_id);
        }
        q.dispatch();
    }

    pub fn slots_of(&self, model_id: &str) -> u32 {
        self.0.lock().unwrap().slots.get(model_id).copied().unwrap_or(1)
    }

    pub fn snapshot(&self) -> Snapshot {
        let q = self.0.lock().unwrap();
        Snapshot {
            serial: q.serial,
            memory_pressure: q.memory_pressure,
            jobs: q.entries.iter().map(|e| e.job.clone()).collect(),
        }
    }

    pub fn busy(&self, model_id: &str) -> bool {
        self.0
            .lock()
            .unwrap()
            .entries
            .iter()
            .any(|e| e.job.model_id == model_id)
    }

    pub fn submit(
        &self,
        model_id: &str,
        source: Source,
        last_used: Arc<AtomicI64>,
    ) -> Result<Ticket, JobError> {
        let mut q = self.0.lock().unwrap();
        if q.entries.len() >= MAX_JOBS {
            return Err(JobError::Full);
        }
        let (tx, rx) = watch::channel(Status::Queued);
        let id = Uuid::new_v4().to_string();
        q.entries.push(Entry {
            job: Job {
                id: id.clone(),
                model_id: model_id.into(),
                source,
                status: Status::Queued,
                submitted_at_ms: chrono::Utc::now().timestamp_millis(),
                started_at_ms: None,
                response_bytes: 0,
            },
            submitted: Instant::now(),
            tx,
        });
        q.dispatch();
        Ok(Ticket {
            scheduler: self.clone(),
            id,
            rx,
            last_used,
        })
    }

    pub fn cancel(&self, id: &str) -> bool {
        let mut q = self.0.lock().unwrap();
        let Some(index) = q.entries.iter().position(|e| e.job.id == id) else {
            return false;
        };
        let e = &mut q.entries[index];
        e.tx.send_replace(Status::Cancelling);
        // A running job retains its slot until its upstream request is dropped.
        if e.job.status == Status::Queued {
            q.entries.remove(index);
        } else {
            e.job.status = Status::Cancelling;
        }
        true
    }
}

pub struct Ticket {
    scheduler: Scheduler,
    id: String,
    rx: watch::Receiver<Status>,
    last_used: Arc<AtomicI64>,
}

impl Ticket {
    pub async fn wait(&mut self) -> Result<(), JobError> {
        let status = self.rx.wait_for(|s| *s != Status::Queued).await;
        match status {
            Ok(s) if *s == Status::Running => Ok(()),
            _ => Err(JobError::Cancelled),
        }
    }

    pub async fn cancelled(&mut self) -> JobError {
        let _ = self.rx.wait_for(|s| *s == Status::Cancelling).await;
        JobError::Cancelled
    }

    pub fn progress(&self, bytes: usize) {
        let mut q = self.scheduler.0.lock().unwrap();
        if let Some(e) = q.entries.iter_mut().find(|e| e.job.id == self.id) {
            e.job.response_bytes += bytes as u64;
        }
    }
}

impl Drop for Ticket {
    fn drop(&mut self) {
        let mut q = self.scheduler.0.lock().unwrap();
        if let Some(index) = q.entries.iter().position(|e| e.job.id == self.id) {
            let entry = q.entries.remove(index);
            if entry.job.started_at_ms.is_some() {
                self.last_used
                    .store(chrono::Utc::now().timestamp_millis(), Ordering::Release);
            }
            q.dispatch();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn submit(q: &Scheduler, model: &str, source: Source) -> Ticket {
        q.submit(model, source, Arc::default()).unwrap()
    }

    #[tokio::test]
    async fn interactive_priority_and_aging() {
        let q = Scheduler::default();
        let first = submit(&q, "a", Source::Chat);
        let mut background = submit(&q, "a", Source::Pipeline);
        let mut chat = submit(&q, "a", Source::Chat);
        drop(first);
        chat.wait().await.unwrap();
        assert_eq!(*background.rx.borrow(), Status::Queued);
        let newer = submit(&q, "a", Source::Chat);
        q.0.lock()
            .unwrap()
            .entries
            .iter_mut()
            .find(|e| e.job.id == background.id)
            .unwrap()
            .submitted -= std::time::Duration::from_secs(31);
        drop(chat);
        background.wait().await.unwrap();
        assert_eq!(*newer.rx.borrow(), Status::Queued);
    }

    #[tokio::test]
    async fn cancellation_and_disconnect_release_slots() {
        let q = Scheduler::default();
        let mut active = submit(&q, "a", Source::Chat);
        let mut waiting = submit(&q, "a", Source::Chat);
        assert!(q.cancel(&waiting.id));
        assert!(waiting.wait().await.is_err());
        let next = submit(&q, "a", Source::Pipeline);
        active.progress(17);
        assert_eq!(q.snapshot().jobs[0].response_bytes, 17);
        assert!(q.cancel(&active.id));
        active.cancelled().await;
        assert_eq!(*next.rx.borrow(), Status::Queued);
        drop(active);
        assert_eq!(*next.rx.borrow(), Status::Running);
        drop(next);
        assert!(!q.busy("a"));
    }

    #[tokio::test]
    async fn a_tool_wait_hands_the_slot_to_another_chat() {
        let q = Scheduler::default();
        // Chat one is on a model call and chat two waits behind it.
        let call = submit(&q, "a", Source::Chat);
        let mut other = submit(&q, "a", Source::Chat);
        assert_eq!(*other.rx.borrow(), Status::Queued);
        // The reply is over and chat one runs a tool or waits for a card. It holds no ticket.
        drop(call);
        other.wait().await.unwrap();
        assert_eq!(q.snapshot().jobs.len(), 1);
        // The tool ends: the next call of chat one stands in line, ahead of a chat that comes after it.
        let next = submit(&q, "a", Source::Chat);
        let later = submit(&q, "a", Source::Chat);
        assert_eq!(*next.rx.borrow(), Status::Queued);
        drop(other);
        assert_eq!(*next.rx.borrow(), Status::Running);
        assert_eq!(*later.rx.borrow(), Status::Queued);
    }

    #[test]
    fn a_model_with_two_slots_runs_two_requests_and_keeps_arrival_order() {
        let q = Scheduler::default();
        q.set_slots("a", 2);
        assert_eq!(q.slots_of("a"), 2);
        assert_eq!(q.slots_of("b"), 1);
        let first = submit(&q, "a", Source::Chat);
        let second = submit(&q, "a", Source::Chat);
        let third = submit(&q, "a", Source::Chat);
        let fourth = submit(&q, "a", Source::Chat);
        let other = submit(&q, "b", Source::Chat);
        assert_eq!(*first.rx.borrow(), Status::Running);
        assert_eq!(*second.rx.borrow(), Status::Running);
        assert_eq!(*third.rx.borrow(), Status::Queued);
        assert_eq!(*other.rx.borrow(), Status::Running, "another model has its own slot");
        drop(second);
        assert_eq!(*third.rx.borrow(), Status::Running, "the oldest waiter takes the free slot");
        assert_eq!(*fourth.rx.borrow(), Status::Queued);
        // A restart with one slot never cuts requests in flight; new ones wait for all of them.
        q.set_slots("a", 1);
        drop(first);
        assert_eq!(*fourth.rx.borrow(), Status::Queued);
        drop(third);
        assert_eq!(*fourth.rx.borrow(), Status::Running);
    }

    #[test]
    fn serial_mode_overrides_extra_slots() {
        let q = Scheduler::default();
        q.set_slots("a", 2);
        q.configure(true, false);
        let first = submit(&q, "a", Source::Chat);
        let second = submit(&q, "a", Source::Chat);
        assert_eq!(*first.rx.borrow(), Status::Running);
        assert_eq!(*second.rx.borrow(), Status::Queued);
        q.configure(false, false);
        assert_eq!(*second.rx.borrow(), Status::Running);
        // Pressure after both run interrupts nobody, and a third waits until both are done.
        q.configure(false, true);
        let third = submit(&q, "a", Source::Chat);
        drop(first);
        assert_eq!(*third.rx.borrow(), Status::Queued);
        drop(second);
        assert_eq!(*third.rx.borrow(), Status::Running);
    }

    #[test]
    fn pressure_does_not_interrupt_running_jobs() {
        let q = Scheduler::default();
        let a = submit(&q, "a", Source::Chat);
        let b = submit(&q, "b", Source::Chat);
        q.configure(false, true);
        let c = submit(&q, "c", Source::Chat);
        assert_eq!(*b.rx.borrow(), Status::Running);
        drop(a);
        assert_eq!(*c.rx.borrow(), Status::Queued);
        q.configure(true, false);
        assert_eq!(*c.rx.borrow(), Status::Queued);
        q.configure(false, false);
        assert_eq!(*c.rx.borrow(), Status::Running);
    }

    #[test]
    fn queue_has_a_hard_limit() {
        let q = Scheduler::default();
        let _tickets: Vec<_> = (0..MAX_JOBS)
            .map(|_| submit(&q, "a", Source::Chat))
            .collect();
        assert!(matches!(
            q.submit("a", Source::Chat, Arc::default()),
            Err(JobError::Full)
        ));
    }
}
