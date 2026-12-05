//! Transfer engine (plan §5): runs persisted jobs with a hard cap of `MAX_ACTIVE` in flight.
//!
//! ponytail: threads + `Condvar` instead of `tokio::sync::Semaphore` — the CLI is blocking and
//! `reqwest::blocking` owns its own runtime, so a 3-permit async semaphore would buy nothing.
//! Upgrade path: swap `Semaphore` for `tokio::sync::Semaphore` when transfers move onto a runtime.

pub mod retry;

use crate::provider::{ItemId, Provider};
use crate::store::{Kind, State, Store};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};

/// Plan §5: never more than three sockets' worth of transfers at once.
pub const MAX_ACTIVE: usize = 3;

pub struct Semaphore {
    free: Mutex<usize>,
    cv: Condvar,
}

impl Semaphore {
    pub fn new(cap: usize) -> Self {
        Self { free: Mutex::new(cap), cv: Condvar::new() }
    }

    pub fn acquire(&self) -> Permit<'_> {
        let mut free = self.free.lock().unwrap_or_else(|e| e.into_inner());
        while *free == 0 {
            free = self.cv.wait(free).unwrap_or_else(|e| e.into_inner());
        }
        *free -= 1;
        Permit { sem: self }
    }
}

pub struct Permit<'a> {
    sem: &'a Semaphore,
}

impl Drop for Permit<'_> {
    fn drop(&mut self) {
        let mut free = self.sem.free.lock().unwrap_or_else(|e| e.into_inner());
        *free += 1;
        self.sem.cv.notify_one();
    }
}

/// Runs one persisted job to completion (or re-checkpoints it if the process dies).
pub fn run_job(store: &Store, provider: &dyn Provider, id: &str) -> Result<(), String> {
    let job = store.get(id)?.ok_or_else(|| format!("no transfer with id {id}"))?;
    match job.state {
        State::Completed => {
            println!("transfer {id} already completed");
            return Ok(());
        }
        State::Cancelled => return Err(format!("transfer {id} was cancelled")),
        _ => {}
    }
    store.set_state(&job.id, State::Running, None)?;
    let result = match job.kind {
        Kind::Upload => run_upload(store, provider, &job),
        Kind::Download => run_download(store, provider, &job),
    };
    match result {
        Ok(()) => store.set_state(&job.id, State::Completed, None),
        // Checkpointed state stays put, so `transfers resume` picks up where this failed.
        Err(e) => store.set_state(&job.id, State::Failed, Some(&e)),
    }
}

fn run_upload(store: &Store, provider: &dyn Provider, job: &crate::store::Transfer) -> Result<(), String> {
    let path = PathBuf::from(&job.source);
    let size = std::fs::metadata(&path)
        .map_err(|e| format!("stat {}: {e}", path.display()))?
        .len();
    store.set_size(&job.id, size)?;
    let parent = (!job.dest.is_empty()).then(|| ItemId(job.dest.clone()));
    let mut progress = |bytes: u64, session: &str| {
        // Durable per chunk: kill -9 costs at most one chunk of re-upload.
        if let Err(e) = store.checkpoint(&job.id, bytes, Some(session)) {
            eprintln!("warning: checkpoint failed ({}): {e}", job.id);
        }
    };
    println!("upload {} ({size} bytes) -> {}", path.display(), if job.dest.is_empty() { "root" } else { &job.dest });
    let remote = provider
        .upload_resumable(&path, parent.as_ref(), job.resume_token.as_deref(), &mut progress)
        .map_err(|e| e.to_string())?;
    store.checkpoint(&job.id, size, None)?;
    println!("uploaded {} -> {}", path.display(), remote.0);
    Ok(())
}

fn run_download(store: &Store, provider: &dyn Provider, job: &crate::store::Transfer) -> Result<(), String> {
    let id = ItemId(job.source.clone());
    println!("download {} -> {}", job.source, job.dest);
    let n = provider.download(&id, Path::new(&job.dest)).map_err(|e| e.to_string())?;
    store.checkpoint(&job.id, n, None)?;
    println!("downloaded {} -> {} ({n} bytes)", job.source, job.dest);
    Ok(())
}

/// Runs every queued/running job, `MAX_ACTIVE` at a time; returns how many failed.
pub fn run_pending(store: &Arc<Store>, provider: &Arc<dyn Provider>) -> Result<usize, String> {
    let sem = Arc::new(Semaphore::new(MAX_ACTIVE));
    let mut spawned: Vec<String> = Vec::new();
    let mut handles = Vec::new();
    // `next_unfinished` keeps returning the oldest row, so the first already-spawned id means
    // every remaining job is in flight.
    while let Some(job) = store.next_unfinished()? {
        if spawned.contains(&job.id) {
            break;
        }
        spawned.push(job.id.clone());
        let (store, provider, sem) = (Arc::clone(store), Arc::clone(provider), Arc::clone(&sem));
        handles.push(std::thread::spawn(move || {
            let _permit = sem.acquire();
            run_job(&store, provider.as_ref(), &job.id).map_err(|e| format!("{}: {e}", job.id))
        }));
    }
    if spawned.is_empty() {
        println!("no pending transfers");
    }
    let mut failed = 0;
    for h in handles {
        match h.join() {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                eprintln!("transfer failed: {e}");
                failed += 1;
            }
            Err(_) => {
                eprintln!("transfer thread panicked");
                failed += 1;
            }
        }
    }
    Ok(failed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    #[test]
    fn semaphore_never_exceeds_its_cap() {
        let sem = Arc::new(Semaphore::new(MAX_ACTIVE));
        let live = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        let mut handles = Vec::new();
        for _ in 0..12 {
            let (sem, live, peak) = (Arc::clone(&sem), Arc::clone(&live), Arc::clone(&peak));
            handles.push(std::thread::spawn(move || {
                let _permit = sem.acquire();
                let now = live.fetch_add(1, Ordering::SeqCst) + 1;
                peak.fetch_max(now, Ordering::SeqCst);
                std::thread::sleep(Duration::from_millis(20));
                live.fetch_sub(1, Ordering::SeqCst);
            }));
        }
        for h in handles {
            h.join().expect("join");
        }
        assert!(peak.load(Ordering::SeqCst) <= MAX_ACTIVE, "peak {} > cap {MAX_ACTIVE}", peak.load(Ordering::SeqCst));
        assert_eq!(live.load(Ordering::SeqCst), 0, "every permit released");
    }
}
