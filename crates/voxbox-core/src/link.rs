//! Shared links: a URL of the web viewer that opens a file the way it is shown now, to paste in a chat.
//!
//! `https://voxbox.lab.org/?open=/data/bids/sub-01/anat/sub-01_T1w.nii.gz&labels=/data/…/aparc+aseg.mgz:outline
//! &at=vox:90,108,90&vol=3&cmap=gray`
//!
//! Copied links give the cursor as the file's own voxel indices (`vox:I,J,K`, as the status bar shows them); `at`
//! also takes a world position in mm (`X,Y,Z`), as `--at` does.
//!
//! The parameters are the command line's options, with their values written the same way: `open` (the file; may be
//! repeated), `overlay` and `labels` (`FILE[:key=value,…]`, `LayerSpec::parse`), `at`, `vol`, `cmap` and `window`.
//! Files are named by their *source*: a path on the server the viewer is served from (`voxbox-server`), or an
//! `https://` URL. In the viewer a source is a path in `crate::vfs` (`vfs::path_of_source`, `vfs::source_of`).
//!
//! The query, not a `#fragment`, carries them: a sign-in proxy in front of the server sends the browser to its login
//! page and back with the path and query, but loses a fragment.

use std::path::{Path, PathBuf};

use crate::app::{App, At, Startup, absolute};
use crate::render::cmap::Colormap;
use crate::render::layer::{Kind, LayerSpec, LayerT, Style};

/// What a link opens, and how.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Link {
    /// The files to open, as sources (`/data/x.nii.gz`, `https://host/x.nii.gz`).
    pub open: Vec<String>,
    /// Layers over the first file; their paths (and colour tables) are sources too.
    pub layers: Vec<LayerSpec>,
    pub at: Option<At>,
    pub vol: Option<usize>,
    pub cmap: Option<Colormap>,
    pub window: Option<(f32, f32)>,
}

/// Where shared links point, and what they call a file.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Share {
    /// The web viewer's address (`https://voxbox.lab.org/`).
    pub base: String,
    /// Paths on this computer as the viewer's server names them: `(local prefix, name)`, such as
    /// `("/data/bids", "/bids")` for a server started with `--mount bids=/data/bids`; any other path is named as it is
    /// (a server started with `--root /`). None in the browser, where a file's name in links comes from where it
    /// was read (`vfs::source_of`).
    pub mounts: Option<Vec<(PathBuf, String)>>,
}

impl Share {
    /// What a link calls `path` (None: it can't be linked).
    pub fn source(&self, path: &Path) -> Option<String> {
        let Some(mounts) = &self.mounts else { return crate::vfs::source_of(path) };
        let abs = absolute(path);
        let hit = mounts.iter().filter(|(local, _)| abs.starts_with(local)).max_by_key(|(l, _)| l.components().count());
        let s = match hit {
            Some((local, name)) => {
                let rest = abs.strip_prefix(local).ok()?;
                let name = name.trim_end_matches('/');
                if rest.as_os_str().is_empty() { name.to_string() } else { format!("{name}/{}", rest.display()) }
            }
            None => abs.to_str()?.to_string(),
        };
        Some(s)
    }
}

impl Link {
    /// Read a link's query (with or without its `?`). Parameters it doesn't know are skipped (a newer viewer's
    /// links still open); a value it can't read is an error.
    pub fn decode(query: &str) -> Result<Link, String> {
        let mut link = Link::default();
        let query = query.strip_prefix('?').unwrap_or(query);
        for pair in query.split('&').filter(|p| !p.is_empty()) {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            let (k, v) = (unescape(k), unescape(v));
            let bad = |e: String| format!("{k}={v}: {e}");
            match k.as_str() {
                "open" if !v.is_empty() => link.open.push(v),
                "overlay" | "labels" => {
                    let kind = if k == "labels" { Kind::Labels } else { Kind::Scalar };
                    link.layers.push(LayerSpec::parse(&v, kind).map_err(bad)?);
                }
                "at" => link.at = Some(parse_at(&v).map_err(bad)?),
                "vol" => link.vol = Some(v.parse().map_err(|_| bad("not a volume index".into()))?),
                "cmap" => {
                    link.cmap = Some(Colormap::ALL.into_iter().find(|c| c.name() == v).ok_or_else(|| {
                        let names: Vec<_> = Colormap::ALL.iter().map(|c| c.name()).collect();
                        bad(format!("one of {}", names.join(", ")))
                    })?)
                }
                "window" => link.window = Some(parse_window(&v).map_err(bad)?),
                _ => {}
            }
        }
        Ok(link)
    }

    /// The link: `base` (the viewer's address, such as `https://voxbox.lab.org/`) with this query.
    pub fn encode(&self, base: &str) -> String {
        let mut q: Vec<(&str, String)> = self.open.iter().map(|s| ("open", s.clone())).collect();
        for l in &self.layers {
            q.push((if l.kind == Kind::Labels { "labels" } else { "overlay" }, layer_text(l)));
        }
        match self.at {
            Some(At::Mm(mm)) => q.push(("at", mm.map(|x| num(x, 2)).join(","))),
            Some(At::Vox(ijk)) => q.push(("at", format!("vox:{}", ijk.map(|i| i.to_string()).join(",")))),
            None => {}
        }
        if let Some(t) = self.vol {
            q.push(("vol", t.to_string()));
        }
        if let Some(c) = self.cmap {
            q.push(("cmap", c.name().to_string()));
        }
        if let Some((lo, hi)) = self.window {
            q.push(("window", format!("{},{}", num(lo.into(), 4), num(hi.into(), 4))));
        }
        let query: Vec<String> = q.iter().map(|(k, v)| format!("{k}={}", escape(v))).collect();
        let base = base.split(['?', '#']).next().unwrap_or(base);
        // `https://host` → `https://host/`
        let slash = base.split_once("://").is_some_and(|(_, rest)| !rest.contains('/'));
        format!("{base}{}?{}", if slash { "/" } else { "" }, query.join("&"))
    }

    /// The same view as a command for the terminal app: `voxbox FILE --at=X,Y,Z --vol=N --cmap=MAP --overlay=…`,
    /// quoted for a POSIX shell. (Its sources are paths on this computer, as `of_app` named them.)
    pub fn command(&self) -> String {
        let mut args: Vec<String> = vec!["voxbox".into()];
        args.extend(self.open.iter().map(|s| quote(s)));
        for l in &self.layers {
            let opt = if l.kind == Kind::Labels { "--labels" } else { "--overlay" };
            args.push(format!("{opt}={}", quote(&layer_text(l))));
        }
        // `--opt=value`: a negative number can't be taken for an option
        match self.at {
            Some(At::Mm(mm)) => args.push(format!("--at={}", mm.map(|x| num(x, 2)).join(","))),
            Some(At::Vox(ijk)) => args.push(format!("--at=vox:{}", ijk.map(|i| i.to_string()).join(","))),
            None => {}
        }
        if let Some(t) = self.vol {
            args.push(format!("--vol={t}"));
        }
        if let Some(c) = self.cmap {
            args.push(format!("--cmap={}", c.name()));
        }
        if let Some((lo, hi)) = self.window {
            args.push(format!("--window={},{}", num(lo.into(), 4), num(hi.into(), 4)));
        }
        args.join(" ")
    }

    /// The link to what `app` shows: its file, its layers, the cursor's voxel (in the file's own indices), the volume, the colour map
    /// and the window (those that differ from what opening the file shows anyway). `source` names each file as a
    /// link does (None: it can't be linked, such as a file dropped on the page).
    pub fn of_app(app: &App, source: impl Fn(&Path) -> Option<String>) -> Result<Link, String> {
        let file = app.files.list.get(app.files.idx).ok_or("no file to link to")?;
        let v = app.vol.as_ref().ok_or("no file to link to")?;
        let name = |p: &Path| p.file_name().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into());
        let src = |p: &Path| source(p).ok_or_else(|| format!("{} is only on this computer: no link to it", name(p)));
        let mut link = Link { open: vec![src(file)?], ..Link::default() };
        for l in app.stack.layers.list() {
            let mut spec = LayerSpec::new(PathBuf::from(src(&l.vol.path)?), Kind::Scalar);
            match &l.style {
                Style::Scalar { window, cmap, opacity } => {
                    spec.cmap = Some(*cmap);
                    spec.window = Some((window.lo, window.hi));
                    spec.opacity = (*opacity < 1.0).then_some(*opacity);
                }
                Style::Labels { lut, opacity, outline } => {
                    spec.kind = Kind::Labels;
                    spec.lut = lut.source.as_deref().map(src).transpose()?.map(PathBuf::from);
                    spec.outline = *outline;
                    spec.opacity = (*opacity != 0.6).then_some(*opacity);
                }
            }
            if let LayerT::Fixed(n) = l.t {
                spec.vol = Some(n);
            }
            link.layers.push(spec);
        }
        // the voxel, as the status bar's `vox` shows it: whole numbers, never negative, easy to go to by hand (`:`)
        link.at = Some(At::Vox(v.canon.voxel(app.nav.cursor)));
        link.vol = (v.nt > 1).then_some(app.nav.t);
        link.cmap = (app.display.cmap != Colormap::Gray).then_some(app.display.cmap);
        let auto = v.range;
        link.window = ((app.display.window.lo, app.display.window.hi) != auto)
            .then_some((app.display.window.lo, app.display.window.hi));
        Ok(link)
    }

    /// Where to start once the first file has loaded.
    pub fn startup(&self) -> Startup {
        Startup { at: self.at, vol: self.vol, window: self.window }
    }

    /// The files to open, as paths (`crate::vfs::path_of_source`).
    pub fn open_paths(&self) -> Vec<PathBuf> {
        self.open.iter().map(|s| crate::vfs::path_of_source(s)).collect()
    }

    /// The layers, with their files (and colour tables) as paths.
    pub fn layer_specs(&self) -> Vec<LayerSpec> {
        self.layers
            .iter()
            .cloned()
            .map(|mut l| {
                l.path = crate::vfs::path_of_source(&l.path.to_string_lossy());
                l.lut = l.lut.map(|t| crate::vfs::path_of_source(&t.to_string_lossy()));
                l
            })
            .collect()
    }

    /// Set `app` up to show this link's view once its file loads: the start, colour map and layers (the host opens
    /// the files: `open_paths`).
    pub fn apply(&self, app: &mut App) {
        app.start = self.startup();
        if let Some(c) = self.cmap {
            app.display.cmap = c;
        }
        for spec in self.layer_specs() {
            app.add_layer(spec, false);
        }
    }
}

/// A layer as `--overlay` / `--labels` take it: `FILE[:key=value,…]`.
fn layer_text(l: &LayerSpec) -> String {
    let mut opts = Vec::new();
    if let Some(c) = l.cmap {
        opts.push(format!("cmap={}", c.name()));
    }
    if let Some((lo, hi)) = l.window {
        if !lo.is_nan() {
            opts.push(format!("lo={}", num(lo.into(), 4)));
        }
        if !hi.is_nan() {
            opts.push(format!("hi={}", num(hi.into(), 4)));
        }
    }
    if let Some(o) = l.opacity {
        opts.push(format!("opacity={}", num(o.into(), 3)));
    }
    if let Some(n) = l.vol {
        opts.push(format!("vol={n}"));
    }
    if let Some(t) = &l.lut {
        opts.push(format!("lut={}", t.display()));
    }
    if l.outline {
        opts.push("outline".into());
    }
    let path = l.path.display().to_string();
    if opts.is_empty() { path } else { format!("{path}:{}", opts.join(",")) }
}

/// `s` as one word for a POSIX shell: as it is when that is safe, else in single quotes.
fn quote(s: &str) -> String {
    let safe = |c: char| c.is_ascii_alphanumeric() || "-_./,:=+@%".contains(c);
    if !s.is_empty() && s.chars().all(safe) { s.to_string() } else { format!("'{}'", s.replace('\'', r"'\''")) }
}

/// `x` with at most `places` decimals, without trailing zeros (`-42`, `1.25`).
fn num(x: f64, places: usize) -> String {
    let s = format!("{x:.places$}");
    let s = if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.') } else { &s };
    if s == "-0" { "0".into() } else { s.into() }
}

/// Percent-encode a query value, leaving the characters a path, a URL or a layer's options read well with
/// (`/ : , = @`) as they are (a value's `=` is fine: a parameter ends at its first `=`).
pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/:,=@!*()".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Undo percent-encoding (and `+` for a space, as forms write it).
pub fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' if i + 2 < b.len() => {
                match std::str::from_utf8(&b[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok()) {
                    Some(x) => {
                        out.push(x);
                        i += 3;
                        continue;
                    }
                    None => out.push(b'%'),
                }
            }
            b'+' => out.push(b' '),
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Comma-separated finite numbers, exactly `n` of them.
fn numbers(s: &str, n: usize) -> Result<Vec<f64>, String> {
    let v: Vec<f64> = s
        .split(',')
        .map(|x| x.trim().parse::<f64>().map_err(|_| format!("`{}` is not a number", x.trim())))
        .collect::<Result<_, _>>()?;
    if v.len() != n {
        return Err(format!("expected {n} comma-separated numbers, got {}", v.len()));
    }
    if let Some(x) = v.iter().find(|x| !x.is_finite()) {
        return Err(format!("`{x}` is not a finite number"));
    }
    Ok(v)
}

/// `X,Y,Z` in mm, or `vox:I,J,K` voxel indices (`--at`).
pub fn parse_at(s: &str) -> Result<At, String> {
    if let Some(ijk) = s.strip_prefix("vox:") {
        let v: Vec<usize> = ijk
            .split(',')
            .map(|x| {
                let x = x.trim();
                x.parse::<usize>().map_err(|_| format!("`{x}` is not a voxel index (a whole number, 0 or more)"))
            })
            .collect::<Result<_, _>>()?;
        if v.len() != 3 {
            return Err(format!("expected 3 comma-separated voxel indices after `vox:`, got {}", v.len()));
        }
        return Ok(At::Vox([v[0], v[1], v[2]]));
    }
    let v = numbers(s, 3)?;
    Ok(At::Mm([v[0], v[1], v[2]]))
}

/// `LO,HI` with LO < HI (`--window`).
pub fn parse_window(s: &str) -> Result<(f32, f32), String> {
    let v = numbers(s, 2)?;
    if v[0] >= v[1] {
        return Err(format!("LO ({}) must be less than HI ({})", v[0], v[1]));
    }
    Ok((v[0] as f32, v[1] as f32))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_round_trips() {
        let mut ov = LayerSpec::new(PathBuf::from("https://h.org/a b/zstat1.nii.gz"), Kind::Scalar);
        ov.cmap = Some(Colormap::Hot);
        ov.window = Some((3.1, f32::NAN));
        ov.opacity = Some(0.7);
        let mut lab = LayerSpec::new(PathBuf::from("/data/fs/aparc+aseg.mgz"), Kind::Labels);
        lab.outline = true;
        lab.lut = Some(PathBuf::from("/data/fs/LUT.txt"));
        lab.vol = Some(2);
        let link = Link {
            open: vec!["/data/bids/sub-01/anat/sub-01_T1w.nii.gz".into()],
            layers: vec![ov, lab],
            at: Some(At::Mm([-42.0, -20.126, 10.0])),
            vol: Some(3),
            cmap: Some(Colormap::Hot),
            window: Some((0.0, 1200.5)),
        };
        let url = link.encode("https://voxbox.lab.org/?old=1#x");
        assert!(url.starts_with("https://voxbox.lab.org/?open=/data/bids/sub-01/anat/sub-01_T1w.nii.gz&"), "{url}");
        assert!(url.contains("&labels=/data/fs/aparc%2Baseg.mgz:vol=2,lut=/data/fs/LUT.txt,outline&"), "{url}");
        assert!(url.contains("&at=-42,-20.13,10&vol=3&cmap=hot&window=0,1200.5"), "{url}");
        let back = Link::decode(url.split_once('?').unwrap().1).unwrap();
        assert_eq!(back.open, link.open);
        assert_eq!(back.at, Some(At::Mm([-42.0, -20.13, 10.0])));
        assert_eq!((back.vol, back.cmap, back.window), (link.vol, link.cmap, link.window));
        assert_eq!(back.layers[0].path, PathBuf::from("https://h.org/a b/zstat1.nii.gz"));
        assert_eq!(back.layers[0].cmap, Some(Colormap::Hot));
        assert_eq!(back.layers[0].window.map(|w| w.0), Some(3.1));
        assert!(back.layers[0].window.is_some_and(|w| w.1.is_nan()));
        assert_eq!(back.layers[1], link.layers[1]);
        // as paths in the viewer
        assert_eq!(back.layer_specs()[0].path, PathBuf::from("/@https/h.org/a b/zstat1.nii.gz"));
        assert_eq!(back.open_paths(), vec![PathBuf::from("/data/bids/sub-01/anat/sub-01_T1w.nii.gz")]);
    }

    #[test]
    fn links_typed_by_hand() {
        assert_eq!(
            Link { open: vec!["/x.nii".into()], ..Link::default() }.encode("https://h.org"),
            "https://h.org/?open=/x.nii"
        );
        let l = Link::decode("open=bids/sub-01/x.nii&at=vox:1,2,3&what=ever&overlay=z.nii:lo=2").unwrap();
        assert_eq!(l.open_paths(), vec![PathBuf::from("/bids/sub-01/x.nii")]);
        assert_eq!(l.at, Some(At::Vox([1, 2, 3])));
        assert_eq!(l.layers[0].window.map(|w| w.0), Some(2.0));
        assert!(Link::decode("open=x.nii&cmap=nope").unwrap_err().contains("cmap=nope: one of"));
        assert!(Link::decode("at=1,2").is_err());
        assert_eq!(unescape("a%2Bb+c%zz%4"), "a+b c%zz%4");
    }

    #[test]
    fn the_same_view_as_a_command() {
        let mut lab = LayerSpec::new(PathBuf::from("/data/fs/aparc+aseg.mgz"), Kind::Labels);
        lab.outline = true;
        let link = Link {
            open: vec!["/data/Bob's scans/T1w.nii.gz".into()],
            layers: vec![lab],
            at: Some(At::Mm([-42.0, -20.126, 10.0])),
            vol: Some(3),
            cmap: Some(Colormap::Hot),
            window: Some((0.0, 1200.5)),
        };
        assert_eq!(
            link.command(),
            r"voxbox '/data/Bob'\''s scans/T1w.nii.gz' --labels=/data/fs/aparc+aseg.mgz:outline --at=-42,-20.13,10 --vol=3 --cmap=hot --window=0,1200.5"
        );
        assert_eq!(quote(""), "''");
    }
}
