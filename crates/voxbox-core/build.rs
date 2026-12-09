//! The version a local build reports, from git, so test binaries copied to servers can be told apart:
//!
//! - `0.6.0+79.g835e7c7`: built from commit `835e7c7`, the 79th on its branch (`git rev-list --count HEAD`);
//! - `0.6.0+79.g835e7c7.dirty.50b8ecc`: with uncommitted changes to the sources, `50b8ecc` being a hash of them, so
//!   builds of the same edits (e.g. for x86_64 and aarch64) match and builds of different edits don't.
//!
//! The sources are the terminal app's: this crate's and `crates/voxbox`'s `src` and manifests, and the workspace
//! manifest. Nothing is written to the source tree: the version is passed to the compiler only.
//!
//! Only voxbox's own git checkouts get this. Anything else gets the plain crate version (`0.6.0`): a crates.io download
//! or a `cargo install --git` checkout (cargo marks both with `.cargo-ok`), a vendored copy, a source tarball, a
//! checkout where git can't be run (with a warning), and builds with `VOXBOX_RELEASE=1` (CI's releases).

use std::path::{Path, PathBuf};
use std::process::Command;

/// The sources the version describes, relative to the repository root.
const SOURCES: [&str; 5] = [
    "crates/voxbox-core/src",
    "crates/voxbox/src",
    "Cargo.toml",
    "crates/voxbox-core/Cargo.toml",
    "crates/voxbox/Cargo.toml",
];

/// FNV-1a: stable across Rust versions (DefaultHasher isn't).
fn fnv(h: &mut u64, bytes: &[u8]) {
    for b in bytes {
        *h ^= *b as u64;
        *h = h.wrapping_mul(0x100000001b3);
    }
}

/// Run git in `root`: its output, trimmed.
fn git(root: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new("git").arg("-C").arg(root).args(args).output().map_err(|e| format!("git: {e}"))?;
    if !out.status.success() {
        return Err(format!("git {}: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// The build metadata after the `+`. Also tells cargo to run this again when a commit or checkout moves HEAD.
fn from_git(root: &Path) -> Result<String, String> {
    // HEAD (each worktree has its own), the branch it points to and the packed refs (shared by worktrees). Not the
    // index: staging changes no sources. Only paths that exist: cargo reruns every time for a missing one.
    let absolute = |p: String| {
        let p = PathBuf::from(p);
        if p.is_absolute() { p } else { root.join(p) }
    };
    let git_dir = absolute(git(root, &["rev-parse", "--git-dir"])?);
    let common = absolute(git(root, &["rev-parse", "--git-common-dir"])?);
    let mut watch = vec![git_dir.join("HEAD"), common.join("packed-refs")];
    // (detached, HEAD itself holds the commit)
    if let Ok(branch) = git(root, &["symbolic-ref", "-q", "HEAD"]) {
        watch.push(common.join(branch));
    }
    for p in watch.iter().filter(|p| p.exists()) {
        println!("cargo:rerun-if-changed={}", p.display());
    }

    let sha = git(root, &["rev-parse", "--short=7", "HEAD"])?;
    let count = git(root, &["rev-list", "--count", "HEAD"])?;
    let mut meta = format!("{count}.g{sha}");

    // uncommitted changes to the sources, new files included (ignored ones aren't)
    let status: Vec<&str> = ["status", "--porcelain", "--"].into_iter().chain(SOURCES).collect();
    if !git(root, &status)?.is_empty() {
        // the files git sees (tracked, and untracked but not ignored), by path relative to the root, so the hash
        // doesn't depend on where the checkout is, and a stray editor or Finder file doesn't change it
        let ls: Vec<&str> =
            ["ls-files", "--cached", "--others", "--exclude-standard", "--"].into_iter().chain(SOURCES).collect();
        let mut files: Vec<String> = git(root, &ls)?.lines().map(str::to_string).collect();
        files.sort();
        files.dedup();
        let mut h = 0xcbf29ce484222325u64;
        for f in &files {
            // (a tracked file deleted in the working tree: its path alone)
            fnv(&mut h, f.as_bytes());
            fnv(&mut h, &std::fs::read(root.join(f)).unwrap_or_default());
        }
        meta += &format!(".dirty.{}", &format!("{h:016x}")[..7]);
    }
    Ok(meta)
}

/// `root` is voxbox's own git checkout, with this crate at `crates/voxbox-core` in it (not a crates.io download, a
/// `cargo install --git` checkout or a copy vendored into another project's repository).
fn own_checkout(manifest: &Path, root: &Path) -> bool {
    let same = |a: &Path, b: &Path| matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b);
    root.join(".git").exists() && !root.join(".cargo-ok").exists() && same(&root.join("crates/voxbox-core"), manifest)
}

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| ".".into()));
    // the repository root: this crate is crates/voxbox-core
    let root = manifest.join("../..");
    let root = root.canonicalize().unwrap_or(root);
    let pkg = std::env::var("CARGO_PKG_VERSION").unwrap_or_default();

    for p in SOURCES {
        println!("cargo:rerun-if-changed={}", root.join(p).display());
    }
    println!("cargo:rerun-if-env-changed=VOXBOX_RELEASE");

    let release = std::env::var("VOXBOX_RELEASE").is_ok_and(|v| v == "1");
    let version = if release || !own_checkout(&manifest, &root) {
        pkg
    } else {
        match from_git(&root) {
            Ok(meta) => format!("{pkg}+{meta}"),
            Err(e) => {
                println!("cargo:warning=voxbox: no commit in the version ({e})");
                pkg
            }
        }
    };
    println!("cargo:rustc-env=VOXBOX_VERSION={version}");
}
