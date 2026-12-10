//! The metadata panel: the image's header fields (`i`: NIfTI / MGH, plus a NRRD's fields, an MRtrix image's keys or
//! a DICOM series' attributes) or the JSON sidecar (`j`), scrollable.

use ratatui::Frame;
use ratatui::layout::{Margin, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Scrollbar, ScrollbarOrientation, ScrollbarState};
use serde_json::Value;

use super::panes::num;
use super::{panel_focus, theme};
use crate::app::{App, Meta};
use crate::vol::orient::qform_affine;
use crate::vol::{Volume, sidecar};

pub fn draw(f: &mut Frame, app: &App, vol: &Volume, r: Rect) {
    let Some(m) = app.panels.meta else { return };
    let tab = |key: &str, name: &str, on: bool| {
        let st = if on {
            Style::new().fg(theme::accent()).add_modifier(Modifier::BOLD | Modifier::REVERSED)
        } else {
            theme::dim()
        };
        Span::styled(format!(" {key} {name} "), st)
    };
    let tabs = [
        (Meta::Header, tab("i", "header", m == Meta::Header)),
        (Meta::Sidecar, tab("J", "sidecar", m == Meta::Sidecar)),
        (Meta::Layers, tab("L", "layers", m == Meta::Layers)),
    ];
    // the title sits on the top border just after the corner; remember where each tab lands, for the mouse
    let mut spans = vec![Span::raw(" ")];
    let mut x = r.x + 2;
    let mut tab_hits = Vec::new();
    for (meta, span) in tabs {
        let w = span.width() as u16;
        tab_hits.push((meta, Rect::new(x, r.y, w, 1).intersection(r)));
        x += w + 1;
        spans.extend([span, Span::raw(" ")]);
    }
    let title = Line::from(spans);
    let block = panel_focus("", app.panels.meta_focus && !app.win_focused()).title(title);
    let inner = block.inner(r);
    f.render_widget(block, r);
    let text = inner.inner(Margin { horizontal: 1, vertical: 0 });
    let width = text_width(r.width);
    let mut at = super::layers::Targets::default();
    let lines = match m {
        Meta::Header => header_lines(vol, width),
        Meta::Sidecar => sidecar_lines(vol, width),
        Meta::Layers => super::layers::lines(app, vol, width, text.height as usize, &mut at),
    };
    let max = lines.len().saturating_sub(text.height as usize);
    let scroll = app.panels.meta_scroll[m as usize].min(max);
    {
        let mut hits = app.pointer.hits.borrow_mut();
        hits.panel = Some(r);
        hits.panel_max = max;
        hits.panel_tabs = tab_hits;
        // layer rows, their dots and the key grid's buttons on screen, for clicks
        let on_screen = |line: usize| {
            (line >= scroll && line - scroll < text.height as usize).then(|| text.y + (line - scroll) as u16)
        };
        hits.layer_rows = at.rows.into_iter().filter_map(|(sel, line)| Some((sel, on_screen(line)?))).collect();
        hits.layer_stack = at.stack.into_iter().filter_map(|(r, line)| Some((r, on_screen(line)?))).collect();
        hits.layer_dots = at
            .dots
            .into_iter()
            .filter_map(|(sel, line)| Some((sel, Rect::new(text.x, on_screen(line)?, 2, 1).intersection(text))))
            .collect();
        for (r, k) in at.buttons {
            if let Some(y) = on_screen(r.y as usize) {
                let b = Rect::new(text.x + r.x, y, r.width, 1).intersection(text);
                if !b.is_empty() {
                    hits.keys.push((b, k));
                }
            }
        }
    }
    f.render_widget(Paragraph::new(lines.clone()).scroll((scroll as u16, 0)), text);
    if max > 0 {
        let mut st = ScrollbarState::new(max).position(scroll);
        f.render_stateful_widget(
            Scrollbar::new(ScrollbarOrientation::VerticalRight).begin_symbol(None).end_symbol(None),
            inner,
            &mut st,
        );
    }
}

/// Text columns inside a panel `panel_w` wide: borders, a margin each side, and room for the scrollbar.
pub fn text_width(panel_w: u16) -> usize {
    panel_w.saturating_sub(5) as usize
}

/// Builds key/value lines, wrapping long values under their value column.
struct Lines {
    out: Vec<Line<'static>>,
    width: usize,
    keyw: usize,
}

impl Lines {
    fn new(width: usize, keyw: usize) -> Self {
        Lines { out: Vec::new(), width: width.max(20), keyw }
    }

    fn section(&mut self, title: &str) {
        if !self.out.is_empty() {
            self.out.push(Line::from(""));
        }
        self.out.push(Line::styled(title.to_string(), theme::heading()));
    }

    fn text(&mut self, s: &str, style: Style) {
        for chunk in wrap(s, self.width) {
            self.out.push(Line::styled(chunk, style));
        }
    }

    /// A preformatted line (aligned columns), starting at the value column; never wrapped.
    fn pre(&mut self, s: &str) {
        self.out.push(Line::from(vec![Span::raw(" ".repeat(self.keyw + 1)), Span::raw(s.to_string())]));
    }

    /// `key  value`, the value wrapped to the panel width; `note` (dim) follows the value.
    fn kv(&mut self, indent: usize, key: &str, val: &str, style: Style, note: &str) {
        let kw = self.keyw.max(indent + key.chars().count());
        let vw = self.width.saturating_sub(kw + 1).max(10);
        let mut chunks = wrap(val, vw);
        if chunks.is_empty() {
            chunks.push(String::new());
        }
        let last = chunks.len() - 1;
        for (i, c) in chunks.into_iter().enumerate() {
            let k = if i == 0 { format!("{}{key}", " ".repeat(indent)) } else { String::new() };
            let mut spans = vec![Span::styled(format!("{k:<kw$} "), theme::dim()), Span::styled(c, style)];
            if i == last && !note.is_empty() {
                spans.push(Span::styled(format!("  {note}"), Style::new().fg(theme::faint())));
            }
            self.out.push(Line::from(spans));
        }
    }
}

/// Greedy word wrap by characters (breaking long words).
fn wrap(s: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut out = Vec::new();
    for para in s.split('\n') {
        // lines that fit keep their spacing (aligned columns such as matrices)
        if para.chars().count() <= width {
            out.push(para.to_string());
            continue;
        }
        let mut line = String::new();
        for word in para.split(' ') {
            let wl = word.chars().count();
            let ll = line.chars().count();
            if ll > 0 && ll + 1 + wl > width {
                out.push(std::mem::take(&mut line));
            }
            if !line.is_empty() {
                line.push(' ');
            }
            line.push_str(word);
            while line.chars().count() > width {
                let head: String = line.chars().take(width).collect();
                let tail: String = line.chars().skip(width).collect();
                out.push(head);
                line = tail;
            }
        }
        out.push(line);
    }
    out
}

fn xform_name(c: i32) -> &'static str {
    match c {
        0 => "unknown",
        1 => "scanner anat",
        2 => "aligned anat",
        3 => "Talairach",
        4 => "MNI 152",
        5 => "template",
        _ => "?",
    }
}

fn slice_code_name(c: i32) -> &'static str {
    match c {
        0 => "unknown",
        1 => "sequential increasing",
        2 => "sequential decreasing",
        3 => "alternating increasing",
        4 => "alternating decreasing",
        5 => "alternating increasing 2",
        6 => "alternating decreasing 2",
        _ => "?",
    }
}

fn intent_name(c: i32) -> &'static str {
    match c {
        0 => "none",
        2 => "correlation",
        3 => "t-test",
        4 => "F-test",
        5 => "z-score",
        6 => "chi-squared",
        22 => "p-value",
        1001 => "estimate",
        1002 => "label",
        1003 => "NeuroNames label",
        1004 => "general matrix",
        1005 => "symmetric matrix",
        1006 => "displacement vector",
        1007 => "vector",
        1008 => "point set",
        1009 => "triangle",
        1010 => "quaternion",
        1011 => "dimensionless",
        2001 => "time series",
        2002 => "node index",
        2003 => "RGB vector",
        2004 => "RGBA vector",
        2005 => "shape",
        3001..=3012 => "FSL",
        _ => "other",
    }
}

fn ext_name(c: i32) -> &'static str {
    match c {
        2 => "DICOM",
        4 => "AFNI",
        6 => "comment",
        8 => "XCEDE",
        10 => "JIM dim info",
        12 => "workflow",
        14 => "FreeSurfer",
        16 => "Python pickle",
        18 => "MIND ident",
        20 => "b-value",
        22 => "spherical direction",
        24 => "DT component",
        26 => "SH degree/order",
        28 => "VoxBo",
        30 => "Caret",
        32 => "CIFTI",
        34 => "variable frame timing",
        38 => "Eval",
        40 => "MATLAB",
        42 => "Quantiphyse",
        44 => "MRS",
        _ => "unknown",
    }
}

fn mat_rows(l: &mut Lines, a: &[[f64; 4]; 3]) {
    for r in a {
        l.pre(&r.iter().map(|v| format!("{v:>8.3}")).collect::<Vec<_>>().join(" "));
    }
}

pub fn header_lines(vol: &Volume, width: usize) -> Vec<Line<'static>> {
    let h = &vol.hdr;
    let c = &vol.canon;
    let mut l = Lines::new(width, 13);
    let plain = Style::new();
    let bold = theme::bold();

    l.section("Image");
    let fmt = match h.version {
        v if h.is_nifti() => format!("NIfTI-{v} ({})", h.magic),
        _ => h.format_name(),
    };
    l.kv(0, "format", &format!("{fmt}, {} endian", if h.big_endian { "big" } else { "little" }), plain, "");
    let nd = h.ndim();
    let dims = h.dim[1..=nd].iter().map(|d| d.to_string()).collect::<Vec<_>>().join(" × ");
    l.kv(0, "dim", &format!("{nd}D: {dims}"), bold, "");
    let pix = (1..=3).map(|i| num(h.pixdim[i])).collect::<Vec<_>>().join(" × ");
    let mut pixs = format!("{pix} {}", h.space_unit());
    if nd >= 4 {
        pixs.push_str(&format!(", {} {}", num(h.pixdim[4]), h.time_unit()));
    }
    l.kv(0, "pixdim", &pixs, plain, if nd >= 4 { "(TR)" } else { "" });
    l.kv(0, "datatype", &format!("{} (code {}), {} bits", vol.dtype.name(), h.datatype, h.bitpix), plain, "");
    let scl = if h.scl_slope == 0.0 || !h.scl_slope.is_finite() {
        "none (slope 0)".to_string()
    } else {
        format!("value × {} + {}", num(h.scl_slope), num(h.scl_inter))
    };
    l.kv(0, "scaling", &scl, plain, "");
    l.kv(0, "cal range", &format!("{} … {}", num(h.cal_min), num(h.cal_max)), plain, "");
    l.kv(0, "vox_offset", &h.vox_offset.to_string(), plain, "");
    if h.toffset != 0.0 {
        l.kv(0, "toffset", &num(h.toffset), plain, "");
    }
    l.kv(
        0,
        "data range",
        &format!("{} … {} (volume 1)", num(vol.minmax.0 as f64), num(vol.minmax.1 as f64)),
        plain,
        "",
    );

    l.section("Orientation");
    let obl = if c.oblique { format!(", oblique {:.1}°", c.obliquity) } else { String::new() };
    l.kv(0, "shown as", &format!("{} → RAS from the {}{obl}", c.code(), c.source.name()), bold, "");
    l.kv(0, "sform", &format!("{} ({})", h.sform_code, xform_name(h.sform_code)), plain, "");
    if h.sform_code > 0 {
        mat_rows(&mut l, &h.srow);
    }
    l.kv(0, "qform", &format!("{} ({})", h.qform_code, xform_name(h.qform_code)), plain, "");
    if h.qform_code > 0 {
        let [b, cc, d] = h.quatern;
        let q = format!(
            "b {} c {} d {}, offset {} {} {}, qfac {}",
            num(b),
            num(cc),
            num(d),
            num(h.qoffset[0]),
            num(h.qoffset[1]),
            num(h.qoffset[2]),
            if h.pixdim[0] < 0.0 { -1 } else { 1 }
        );
        l.kv(2, "quatern", &q, plain, "");
        mat_rows(&mut l, &qform_affine(h));
    }

    l.section("Slices");
    let di = h.dim_info;
    let axis = |v: u8| match v {
        0 => "-".to_string(),
        a => ["i", "j", "k"][(a - 1) as usize].to_string(),
    };
    l.kv(
        0,
        "dim_info",
        &format!("freq {}, phase {}, slice {}", axis(di & 3), axis((di >> 2) & 3), axis((di >> 4) & 3)),
        plain,
        "",
    );
    l.kv(0, "slice order", &format!("{} ({})", h.slice_code, slice_code_name(h.slice_code)), plain, "");
    l.kv(0, "slices", &format!("{} … {}, duration {}", h.slice_start, h.slice_end, num(h.slice_duration)), plain, "");

    l.section("Intent");
    let mut it = format!("{} ({})", h.intent_code, intent_name(h.intent_code));
    if !h.intent_name.is_empty() {
        it.push_str(&format!(" \"{}\"", h.intent_name));
    }
    l.kv(0, "intent", &it, plain, "");
    if h.intent_p.iter().any(|p| *p != 0.0) {
        l.kv(0, "parameters", &h.intent_p.iter().map(|p| num(*p)).collect::<Vec<_>>().join(", "), plain, "");
    }

    l.section("Text");
    l.kv(0, "descrip", if h.descrip.is_empty() { "—" } else { &h.descrip }, plain, "");
    l.kv(0, "aux_file", if h.aux_file.is_empty() { "—" } else { &h.aux_file }, plain, "");

    if !h.fields.is_empty() {
        l.section(&format!("{} header ({} fields)", h.format_name(), h.fields.len()));
        for (k, val) in &h.fields {
            l.kv(0, k, val, plain, "");
        }
    }

    l.section(&format!("Extensions ({})", h.extensions.len()));
    if h.extensions.is_empty() {
        l.text("none", theme::dim());
    }
    for (i, e) in h.extensions.iter().enumerate() {
        l.kv(
            0,
            &format!("[{i}]"),
            &format!("code {} ({}), {} bytes", e.code, ext_name(e.code), e.data.len()),
            plain,
            "",
        );
        let txt = String::from_utf8_lossy(&e.data);
        let printable = txt.chars().filter(|c| !c.is_control() || c.is_whitespace()).count();
        if !e.data.is_empty() && printable * 10 >= txt.chars().count() * 9 {
            let preview: String = txt.trim_end_matches('\0').chars().take(600).collect();
            l.text(&preview.replace('\r', ""), theme::dim());
        }
    }

    l.section("File");
    l.kv(0, "path", &vol.path.display().to_string(), plain, "");
    let disk = crate::vol::nifti::disk_size(&vol.path);
    l.kv(0, "on disk", &format!("{:.1} MB", disk as f64 / 1e6), plain, "");
    l.kv(
        0,
        "in memory",
        &format!("{:.1} MB ({} volume{})", vol.bytes() as f64 / 1e6, vol.nt, if vol.nt == 1 { "" } else { "s" }),
        plain,
        "",
    );
    l.out
}

/// Fields worth seeing first, with units for display.
const KEY_FIELDS: &[(&str, &str)] = &[
    ("TaskName", ""),
    ("SeriesDescription", ""),
    ("ProtocolName", ""),
    ("RepetitionTime", "s"),
    ("EchoTime", "s"),
    ("InversionTime", "s"),
    ("FlipAngle", "°"),
    ("SliceThickness", "mm"),
    ("MagneticFieldStrength", "T"),
    ("Manufacturer", ""),
    ("ManufacturersModelName", ""),
    ("PhaseEncodingDirection", ""),
    ("EffectiveEchoSpacing", "s"),
    ("TotalReadoutTime", "s"),
    ("MultibandAccelerationFactor", ""),
    ("ParallelReductionFactorInPlane", ""),
    ("SliceTiming", "s"),
    ("ImageType", ""),
    ("ConversionSoftware", ""),
    ("ConversionSoftwareVersion", ""),
];

fn scalar(v: &Value) -> Option<String> {
    match v {
        Value::Null => Some("null".into()),
        Value::Bool(b) => Some(b.to_string()),
        Value::Number(n) => Some(n.to_string()),
        Value::String(s) => Some(s.clone()),
        _ => None,
    }
}

/// One-line rendering of a value (arrays summarised); None for objects (rendered as nested keys).
fn one_line(v: &Value, unit: &str) -> Option<String> {
    let u = if unit.is_empty() || unit == "°" { unit.to_string() } else { format!(" {unit}") };
    if let Some(s) = scalar(v) {
        return Some(if matches!(v, Value::Number(_)) { format!("{s}{u}") } else { s });
    }
    let Value::Array(a) = v else { return None };
    if a.is_empty() {
        return Some("[]".into());
    }
    let nums: Vec<f64> = a.iter().filter_map(Value::as_f64).collect();
    if nums.len() == a.len() && a.len() > 6 {
        let lo = nums.iter().copied().fold(f64::INFINITY, f64::min);
        let hi = nums.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let mut distinct = nums.clone();
        distinct.sort_by(f64::total_cmp);
        distinct.dedup();
        let head = a.iter().take(4).filter_map(scalar).collect::<Vec<_>>().join(", ");
        return Some(format!(
            "{} values, {} … {}{u}, {} distinct  [{head}, …]",
            a.len(),
            num(lo),
            num(hi),
            distinct.len()
        ));
    }
    if a.iter().all(|x| scalar(x).is_some()) {
        let items = a.iter().filter_map(scalar).collect::<Vec<_>>().join(", ");
        return Some(format!("[{items}]{}", if nums.len() == a.len() { u } else { String::new() }));
    }
    None
}

fn value_lines(l: &mut Lines, indent: usize, key: &str, v: &Value, unit: &str, note: &str, depth: usize) {
    match one_line(v, unit) {
        Some(s) => l.kv(indent, key, &s, Style::new(), note),
        None if depth > 6 => l.kv(indent, key, "…", theme::dim(), note),
        None => {
            l.kv(indent, key, "", Style::new(), note);
            match v {
                Value::Object(m) => {
                    for (k, vv) in m {
                        value_lines(l, indent + 2, k, vv, "", "", depth + 1);
                    }
                }
                Value::Array(a) => {
                    for (i, vv) in a.iter().enumerate() {
                        value_lines(l, indent + 2, &format!("[{i}]"), vv, "", "", depth + 1);
                    }
                }
                _ => {}
            }
        }
    }
}

pub fn sidecar_lines(vol: &Volume, width: usize) -> Vec<Line<'static>> {
    let Some(sc) = &vol.sidecar else {
        let mut l = Lines::new(width, 13);
        l.section("No JSON sidecar");
        let stem = sidecar::stem(&vol.path).unwrap_or_default();
        l.text(&format!("Looked for {stem}.json next to the image, and for BIDS-inherited sidecars up to the dataset root (the directory with dataset_description.json)."), theme::dim());
        return l.out;
    };
    let keyw = sc.fields.keys().map(|k| k.chars().count()).max().unwrap_or(10).clamp(10, 30);
    let mut l = Lines::new(width, keyw);
    let dir = vol.path.parent();
    l.section(if sc.sources.len() == 1 { "Source" } else { "Sources (general → specific)" });
    for (i, s) in sc.sources.iter().enumerate() {
        let p = s.parent().and_then(|p| dir.and_then(|d| (p != d).then(|| pathdiff(p, d)))).unwrap_or_default();
        let name = s.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let label = if sc.sources.len() == 1 { String::new() } else { format!("[{i}] ") };
        l.text(&format!("{label}{p}{name}"), theme::dim());
    }
    for e in &sc.errors {
        l.text(&format!("unreadable: {e}"), Style::new().fg(theme::warn()));
    }
    let present: Vec<&(&str, &str)> = KEY_FIELDS.iter().filter(|(k, _)| sc.fields.contains_key(*k)).collect();
    if !present.is_empty() {
        l.section("Key fields");
        for (k, unit) in present {
            let v = &sc.fields[*k];
            let mut s = one_line(v, unit).unwrap_or_else(|| "…".into());
            if *unit == "s"
                && let Some(x) = v.as_f64()
                && x < 1.0
            {
                s.push_str(&format!(" ({} ms)", num(x * 1000.0)));
            }
            l.kv(0, k, &s, theme::bold(), "");
        }
    }
    l.section(&format!("All fields ({})", sc.fields.len()));
    let multi = sc.sources.len() > 1;
    let most_specific = sc.sources.len().saturating_sub(1);
    for (i, (k, v)) in sc.fields.iter().enumerate() {
        let src = sc.origin.get(i).copied().unwrap_or(0);
        let note = if multi && src != most_specific { format!("[{src}]") } else { String::new() };
        let unit = KEY_FIELDS.iter().find(|(kk, _)| kk == k).map_or("", |(_, u)| u);
        value_lines(&mut l, 0, k, v, unit, &note, 0);
    }
    l.out
}

/// `p` relative to `base` as "../../" + rest when `p` is an ancestor directory (inherited sidecars live above).
fn pathdiff(p: &std::path::Path, base: &std::path::Path) -> String {
    if let Ok(rest) = p.strip_prefix(base) {
        return format!("{}/", rest.display());
    }
    let up = base.ancestors().position(|a| p.starts_with(a)).unwrap_or(0);
    let anc = base.ancestors().nth(up).unwrap_or(base);
    let rest = p.strip_prefix(anc).map(|r| r.display().to_string()).unwrap_or_default();
    let rest = if rest.is_empty() { String::new() } else { format!("{rest}/") };
    format!("{}{rest}", "../".repeat(up))
}
