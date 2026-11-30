//! Background loading, so a large `.nii.gz` doesn't freeze the terminal.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use crossbeam_channel::Sender;

use crate::vol::{Volume, nifti};

/// The result of one load; `id` says which (`App::begin_load` hands out ids, so a late result can be told apart).
pub enum Msg {
    Loaded(u64, Box<Volume>),
    Failed(u64, String),
}

/// Progress of a running load (polled by the UI on each redraw).
pub struct Loading {
    pub read: Arc<AtomicU64>,
    /// On-disk size (compressed size for `.gz`).
    pub total: u64,
    pub started: Instant,
}

impl Loading {
    /// 0.0..=1.0 of on-disk bytes read.
    pub fn fraction(&self) -> f64 {
        if self.total == 0 { 0.0 } else { (self.read.load(Ordering::Relaxed) as f64 / self.total as f64).min(1.0) }
    }
}

/// Read `path` on a background thread; the result arrives on `tx`, tagged with `id`.
pub fn start(path: PathBuf, id: u64, tx: Sender<Msg>) -> Loading {
    let read = Arc::new(AtomicU64::new(0));
    let total = nifti::disk_size(&path);
    let counter = read.clone();
    std::thread::Builder::new()
        .name("load".into())
        .spawn(move || {
            let t0 = Instant::now();
            let msg = match Volume::open(&path, &counter) {
                Ok(v) => {
                    tracing::info!("loaded {} in {:.2?}", path.display(), t0.elapsed());
                    Msg::Loaded(id, Box::new(v))
                }
                Err(e) => {
                    tracing::error!("{e}");
                    Msg::Failed(id, e)
                }
            };
            let _ = tx.send(msg);
        })
        .expect("spawn loader thread");
    Loading { read, total, started: Instant::now() }
}
