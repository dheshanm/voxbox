//! The page's worker: reads an image file the user gave the page and, if it is gzip, decompresses it here, off the
//! page's thread, so the viewer stays responsive and its progress bar moves.
//!
//! It also downloads files that live elsewhere (on voxbox-server, or at an `https://` URL), decompressing them as
//! they arrive.
//!
//! Messages in: `{id, file}` (a `File`; structured-cloned, its bytes aren't copied), or `{id, url}`. Out:
//! `{ready: true}` once started; `{id, read}` (compressed bytes read or downloaded) as it goes; then `{id, data}`
//! (the file's bytes, decompressed, transferred rather than copied) or `{id, error}`.
//!
//! Decompression is the terminal app's own (`voxbox_core::gz`, flate2's multi-member gzip reader): the browser's
//! `DecompressionStream` rejects gzip files of several members, which some tools write.

use std::io::{self, Read, Write};

use js_sys::{Array, ArrayBuffer, Object, Reflect, Uint8Array};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    Blob, DedicatedWorkerGlobalScope, FileReaderSync, MessageEvent, ReadableStreamDefaultReader, RequestCredentials,
    RequestInit, Response,
};

/// The page's buffer is read into the decompressor this much at a time.
const CHUNK: u32 = 1 << 20;

fn main() {
    console_error_panic_hook::set_once();
    let scope: DedicatedWorkerGlobalScope = js_sys::global().unchecked_into();
    let reply = scope.clone();
    let on_message = Closure::<dyn FnMut(MessageEvent)>::new(move |e: MessageEvent| {
        let msg = e.data();
        let id = Reflect::get(&msg, &"id".into()).unwrap_or(JsValue::NULL);
        if let Some(url) = Reflect::get(&msg, &"url".into()).ok().and_then(|u| u.as_string()) {
            let scope = reply.clone();
            wasm_bindgen_futures::spawn_local(async move {
                if let Err(why) = download(&scope, &id, &url).await {
                    post(&scope, &[("id", id), ("error", why.into())], None);
                }
            });
            return;
        }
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

/// Download `url` and send its bytes back under `id`, decompressing a gzip file as it arrives (only the
/// decompressed bytes are held). The page's sign-in cookie goes along (same origin).
async fn download(scope: &DedicatedWorkerGlobalScope, id: &JsValue, url: &str) -> Result<(), String> {
    let js = |e: JsValue| e.as_string().unwrap_or_else(|| format!("{e:?}"));
    let init = RequestInit::new();
    init.set_credentials(RequestCredentials::SameOrigin);
    let res: Response = JsFuture::from(scope.fetch_with_str_and_init(url, &init))
        .await
        .map_err(|e| format!("can't reach it ({}): a URL elsewhere must allow CORS", js(e)))?
        .dyn_into()
        .map_err(js)?;
    if !res.ok() {
        return Err(match res.status() {
            401 | 403 => format!("not allowed (HTTP {})", res.status()),
            404 => "not found (HTTP 404)".to_string(),
            s => format!("HTTP {s} {}", res.status_text()),
        });
    }
    // a sign-in proxy whose session ran out answers with its login page
    let kind = res.headers().get("content-type").ok().flatten().unwrap_or_default();
    if kind.starts_with("text/html") {
        return Err("got a web page instead of the file: signed out? reload the page".into());
    }
    let total: Option<usize> = res.headers().get("content-length").ok().flatten().and_then(|n| n.parse().ok());
    let body = res.body().ok_or("no body")?;
    let reader: ReadableStreamDefaultReader = body.get_reader().unchecked_into();
    let mut sink = Sink::Unknown(Vec::with_capacity(total.unwrap_or(0)));
    let (mut read, mut reported) = (0u64, 0u64);
    loop {
        let chunk = JsFuture::from(reader.read()).await.map_err(|e| format!("reading: {}", js(e)))?;
        if Reflect::get(&chunk, &"done".into()).ok().and_then(|d| d.as_bool()).unwrap_or(true) {
            break;
        }
        let bytes: Uint8Array = Reflect::get(&chunk, &"value".into()).map_err(js)?.dyn_into().map_err(js)?;
        let bytes = bytes.to_vec();
        read += bytes.len() as u64;
        sink.write(&bytes).map_err(|e| format!("decompressing: {e}"))?;
        if read - reported >= voxbox_core::gz::PROGRESS_EVERY {
            reported = read;
            post(scope, &[("id", id.clone()), ("read", (read as f64).into())], None);
        }
    }
    let out = sink.finish().map_err(|e| format!("decompressing: {e}"))?;
    post(scope, &[("id", id.clone()), ("read", (read as f64).into())], None);
    let data = Uint8Array::new_with_length(u32::try_from(out.len()).map_err(|_| "over 4 GB")?);
    data.copy_from(&out);
    drop(out);
    let buffer = data.buffer();
    post(scope, &[("id", id.clone()), ("data", buffer.clone().into())], Some(&buffer));
    Ok(())
}

/// Where downloaded bytes go: kept as they are, or through the gzip decoder once the first bytes say gzip.
enum Sink {
    /// Fewer than two bytes so far (can't tell yet), or not gzip.
    Unknown(Vec<u8>),
    Plain(Vec<u8>),
    Gzip(Box<flate2::write::MultiGzDecoder<Vec<u8>>>),
}

impl Sink {
    fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        match self {
            Sink::Unknown(v) => {
                v.extend_from_slice(bytes);
                if v.len() >= 2 {
                    let held = std::mem::take(v);
                    *self = if voxbox_core::gz::is_gzip(&held) {
                        let mut d = Box::new(flate2::write::MultiGzDecoder::new(Vec::new()));
                        d.write_all(&held)?;
                        Sink::Gzip(d)
                    } else {
                        Sink::Plain(held)
                    };
                }
                Ok(())
            }
            Sink::Plain(v) => {
                v.extend_from_slice(bytes);
                Ok(())
            }
            Sink::Gzip(d) => d.write_all(bytes),
        }
    }

    fn finish(self) -> io::Result<Vec<u8>> {
        match self {
            Sink::Unknown(v) | Sink::Plain(v) => Ok(v),
            Sink::Gzip(d) => d.finish(),
        }
    }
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
