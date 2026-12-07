//! The page's worker: reads an image file the user gave the page and, if it is gzip, decompresses it here, off the
//! page's thread, so the viewer stays responsive and its progress bar moves.
//!
//! Messages in: `{id, file}` (a `File`; structured-cloned, its bytes aren't copied). Out: `{ready: true}` once
//! started; `{id, read}` (compressed bytes done) as it goes; then `{id, data}` (the file's bytes, decompressed,
//! transferred rather than copied) or `{id, error}`.
//!
//! Decompression is the terminal app's own (`voxbox_core::gz`, flate2's multi-member gzip reader): the browser's
//! `DecompressionStream` rejects gzip files of several members, which some tools write.

use std::io::{self, Read};

use js_sys::{Array, ArrayBuffer, Object, Reflect, Uint8Array};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use web_sys::{Blob, DedicatedWorkerGlobalScope, FileReaderSync, MessageEvent};

/// The page's buffer is read into the decompressor this much at a time.
const CHUNK: u32 = 1 << 20;

fn main() {
    console_error_panic_hook::set_once();
    let scope: DedicatedWorkerGlobalScope = js_sys::global().unchecked_into();
    let reply = scope.clone();
    let on_message = Closure::<dyn FnMut(MessageEvent)>::new(move |e: MessageEvent| {
        let msg = e.data();
        let id = Reflect::get(&msg, &"id".into()).unwrap_or(JsValue::NULL);
        let file = Reflect::get(&msg, &"file".into()).ok().and_then(|f| f.dyn_into::<Blob>().ok());
        let r = match file {
            Some(f) => read(&reply, &id, &f),
            None => Err("no file to read".to_string()),
        };
        if let Err(why) = r {
            post(&reply, &[("id", id), ("error", why.into())], None);
        }
    });
    scope.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
    on_message.forget();
    post(&scope, &[("ready", true.into())], None);
}

/// Read `file`, decompress it if it is gzip, and send its bytes back under `id`.
fn read(scope: &DedicatedWorkerGlobalScope, id: &JsValue, file: &Blob) -> Result<(), String> {
    let js = |e: JsValue| e.as_string().unwrap_or_else(|| format!("{e:?}"));
    let buf: ArrayBuffer = FileReaderSync::new().map_err(js)?.read_as_array_buffer(file).map_err(js)?;
    let all = Uint8Array::new(&buf);
    let total = all.length();
    let mut head = [0u8; 2];
    if total >= 2 {
        all.subarray(0, 2).copy_to(&mut head);
    }
    if !voxbox_core::gz::is_gzip(&head) {
        // nothing to do here: the bytes go back as they are, without a copy
        post(scope, &[("id", id.clone()), ("data", buf.clone().into())], Some(&buf));
        return Ok(());
    }
    let mut trailer = [0u8; 4];
    if total >= 4 {
        all.subarray(total - 4, total).copy_to(&mut trailer);
    }
    let progress = |n: u64| post(scope, &[("id", id.clone()), ("read", (n as f64).into())], None);
    let reader = JsBytes { all, pos: 0 };
    let out = voxbox_core::gz::gunzip_from(reader, total.into(), voxbox_core::gz::size_hint(trailer), progress)
        .map_err(|e| format!("decompressing: {e}"))?;
    let data = Uint8Array::new_with_length(u32::try_from(out.len()).map_err(|_| "over 4 GB decompressed")?);
    data.copy_from(&out);
    drop(out);
    let buffer = data.buffer();
    post(scope, &[("id", id.clone()), ("data", buffer.clone().into())], Some(&buffer));
    Ok(())
}

/// The page's buffer as a reader, a piece at a time (never all of it in this worker's memory at once).
struct JsBytes {
    all: Uint8Array,
    pos: u32,
}

impl Read for JsBytes {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let left = self.all.length() - self.pos;
        let n = left.min(CHUNK).min(buf.len() as u32);
        if n > 0 {
            self.all.subarray(self.pos, self.pos + n).copy_to(&mut buf[..n as usize]);
            self.pos += n;
        }
        Ok(n as usize)
    }
}

/// Post `{key: value, …}` to the page, transferring `buffer` (handed over, not copied) if given.
fn post(scope: &DedicatedWorkerGlobalScope, fields: &[(&str, JsValue)], buffer: Option<&ArrayBuffer>) {
    let msg = Object::new();
    for (k, v) in fields {
        let _ = Reflect::set(&msg, &(*k).into(), v);
    }
    let r = match buffer {
        Some(b) => scope.post_message_with_transfer(&msg, &Array::of1(b)),
        None => scope.post_message(&msg),
    };
    if let Err(e) = r {
        web_sys::console::error_1(&e);
    }
}
