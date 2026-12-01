//! Background loading, so a large `.nii.gz` doesn't freeze the terminal.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use crossbeam_channel::Sender;

use crate::files::Entry;
use crate::vol::{Volume, nifti};

/// The result of one load; `id` says which (`App::begin_load` hands out ids, so a late result can be told apart).
pub enum Msg {
    Loaded(u64, Box<Volume>),
    Failed(u64, String),
    /// A layer finished loading (ids from `App::begin_layer_loads`, separate from the base file's).
    LayerLoaded(u64, Box<Volume>),
    LayerFailed(u64, String),
    /// A directory listing for the file browser (ids from `App::navigate`): the directory and its entries.
    Listed(u64, PathBuf, Result<Vec<Entry>, String>),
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
    spawn(path, tx, move |r| match r {
        Ok(v) => Msg::Loaded(id, v),
        Err(e) => Msg::Failed(id, e),
    })
}

/// Read a layer's file on a background thread; the result arrives on `tx` as `LayerLoaded` / `LayerFailed`.
pub fn start_layer(path: PathBuf, id: u64, tx: Sender<Msg>) -> Loading {
    spawn(path, tx, move |r| match r {
        Ok(v) => Msg::LayerLoaded(id, v),
        Err(e) => Msg::LayerFailed(id, e),
    })
}

/// List `dir` on a background thread (a network mount can take a while); the result arrives on `tx` as `Listed`.
pub fn start_listing(dir: PathBuf, id: u64, tx: Sender<Msg>) {
    std::thread::Builder::new()
        .name("list".into())
        .spawn(move || {
            let r = crate::files::list_dir(&dir);
            let _ = tx.send(Msg::Listed(id, dir, r));
        })
        .expect("spawn listing thread");
}

fn spawn(
    path: PathBuf,
    tx: Sender<Msg>,
    wrap: impl FnOnce(Result<Box<Volume>, String>) -> Msg + Send + 'static,
) -> Loading {
    let read = Arc::new(AtomicU64::new(0));
    let total = nifti::disk_size(&path);
    let counter = read.clone();
    std::thread::Builder::new()
        .name("load".into())
        .spawn(move || {
            let t0 = Instant::now();
            let r = match Volume::open(&path, &counter) {
                Ok(v) => {
                    tracing::info!("loaded {} in {:.2?}", path.display(), t0.elapsed());
                    Ok(Box::new(v))
                }
                Err(e) => {
                    tracing::error!("{e}");
                    Err(e)
                }
            };
            let _ = tx.send(wrap(r));
        })
        .expect("spawn loader thread");
    Loading { read, total, started: Instant::now() }
}
