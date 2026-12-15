//! A JSFX file's header lines and code sections, with `<? ?>` preprocessor blocks run and
//! imports pulled in the way the host finds them.

use crate::Error;
use std::borrow::Cow;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Slider {
    /// Its number, from 1.
    pub index: u32,
    /// The variable it sets besides `sliderN`, when it names one.
    pub var: Option<String>,
    pub default: f64,
    pub min: f64,
    pub max: f64,
    /// The step between values, or zero when it's continuous.
    pub step: f64,
    /// A name for each whole value from `min`, for a slider that picks from a list.
    pub options: Vec<String>,
    pub name: String,
    /// Named with a leading `-`: it works but isn't shown.
    pub hidden: bool,
    /// The folder under the Data folder beside the Effects folder a file slider picks from.
    pub folder: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Options {
    /// The name of the shared memory `gmem[]` reaches, when it isn't the default.
    pub gmem: Option<String>,
    pub maxmem: Option<usize>,
    pub no_meter: bool,
    /// How many times a second `@gfx` wants to run.
    pub gfx_hz: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Header {
    pub desc: String,
    pub author: String,
    pub tags: String,
    pub sliders: Vec<Slider>,
    pub in_pins: Vec<String>,
    pub out_pins: Vec<String>,
    pub imports: Vec<String>,
    pub options: Options,
    /// `filename:N,path` lines, by number.
    pub filenames: Vec<(u32, String)>,
    /// The size `@gfx` asks for, 0 where it names none, when it has a `@gfx` section.
    pub gfx: Option<(u32, u32)>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Code {
    pub text: String,
    /// The file line the code starts on.
    pub line: u32,
}

impl Code {
    fn add(&mut self, line: &str, at: u32) {
        if self.text.is_empty() {
            self.line = at;
        }
        self.text.push_str(line);
        self.text.push('\n');
    }

    fn prepend(&mut self, other: &Code) {
        if other.text.is_empty() {
            return;
        }
        let mut t = other.text.clone();
        t.push_str(&self.text);
        self.text = t;
        self.line = other.line;
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Source {
    pub header: Header,
    pub init: Code,
    pub slider: Code,
    pub block: Code,
    pub sample: Code,
    pub serialize: Code,
    pub gfx: Code,
}

/// Text with any byte order mark and carriage returns taken out.
pub fn clean(text: &str) -> Cow<'_, str> {
    let t = text.strip_prefix('\u{feff}').unwrap_or(text);
    if t.contains('\r') { Cow::Owned(t.replace("\r\n", "\n").replace('\r', "\n")) } else { Cow::Borrowed(t) }
}

fn number(s: &str) -> Option<f64> {
    let s = s.trim();
    if let Some(h) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        return u64::from_str_radix(h, 16).ok().map(|v| v as f64);
    }
    s.parse().ok().or_else(|| {
        let end = s.find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | '+' | 'e' | 'E'))).unwrap_or(s.len());
        s[..end].parse().ok()
    })
}

fn identifier(s: &str) -> bool {
    let mut c = s.chars();
    c.next().is_some_and(|f| f.is_ascii_alphabetic() || f == '_') && c.all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '.')
}

/// One `sliderN:` line's text after the colon.
pub fn slider(index: u32, rest: &str) -> Option<Slider> {
    let rest = rest.trim();
    let mut s = Slider { index, ..Slider::default() };
    if let Some(file) = rest.strip_prefix('/') {
        let mut parts = file.splitn(3, ':');
        s.folder = Some(parts.next()?.trim().to_string());
        let default = parts.next().unwrap_or("").trim().to_string();
        s.name = parts.next().unwrap_or("").trim().to_string();
        s.options = vec![default];
        if let Some(n) = s.name.strip_prefix('-') {
            s.hidden = true;
            s.name = n.trim().to_string();
        }
        return Some(s);
    }
    let mut body = rest;
    if let Some(eq) = body.find('=') {
        let lt = body.find('<').unwrap_or(body.len());
        if eq < lt && identifier(body[..eq].trim()) {
            s.var = Some(body[..eq].trim().to_ascii_lowercase());
            body = &body[eq + 1..];
        }
    }
    let name = match body.find('<') {
        Some(lt) => {
            s.default = number(&body[..lt]).unwrap_or(0.0);
            let inner = &body[lt + 1..];
            let (range, list, after) = match (inner.find('{'), inner.find('>')) {
                (Some(open), Some(gt)) if open < gt => {
                    let list_start = open + 1;
                    match inner[list_start..].find('}') {
                        Some(close) => {
                            let close = list_start + close;
                            let gt = inner[close..].find('>').map_or(inner.len(), |g| close + g);
                            (&inner[..open], Some(&inner[list_start..close]), inner.get(gt + 1..).unwrap_or(""))
                        }
                        None => (&inner[..open], Some(&inner[list_start..gt]), &inner[gt + 1..]),
                    }
                }
                (_, Some(gt)) => (&inner[..gt], None, &inner[gt + 1..]),
                (_, None) => (inner, None, ""),
            };
            let range = range.split(':').next().unwrap_or("");
            let mut nums = range.split(',').map(number);
            s.min = nums.next().flatten().unwrap_or(0.0);
            s.max = nums.next().flatten().unwrap_or(s.min.max(1.0));
            s.step = nums.next().flatten().unwrap_or(0.0).max(0.0);
            if let Some(list) = list {
                s.options = list.split(',').map(|o| o.trim().to_string()).collect();
                if s.step == 0.0 {
                    s.step = 1.0;
                }
            }
            after
        }
        None => {
            let end = body.find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | '+' | 'e' | 'E'))).unwrap_or(body.len());
            s.default = number(&body[..end]).unwrap_or(0.0);
            s.max = s.default.max(1.0);
            body[end..].trim_start_matches(['>', ','])
        }
    };
    let name = name.trim();
    match name.strip_prefix('-') {
        Some(n) => {
            s.hidden = true;
            s.name = n.trim().to_string();
        }
        None => s.name = name.to_string(),
    }
    if s.name.is_empty() {
        s.name = format!("Slider {index}");
    }
    Some(s)
}

/// Split cleaned, preprocessed text into its header and code sections.
pub fn split(text: &str) -> Source {
    let mut src = Source::default();
    let mut section: Option<&str> = None;
    for (n, raw) in text.lines().enumerate() {
        let at = n as u32 + 1;
        let line = raw.trim();
        if let Some(name) = line.strip_prefix('@') {
            let mut words = name.split_whitespace();
            let word = words.next().unwrap_or("");
            if word == "gfx" {
                let mut n = words.filter_map(|w| w.parse::<f64>().ok());
                src.header.gfx = Some((n.next().unwrap_or(0.0).max(0.0) as u32, n.next().unwrap_or(0.0).max(0.0) as u32));
            }
            section = Some(match word {
                "init" | "slider" | "block" | "sample" | "serialize" | "gfx" => word,
                _ => "",
            });
            continue;
        }
        let code = match section {
            Some("init") => &mut src.init,
            Some("slider") => &mut src.slider,
            Some("block") => &mut src.block,
            Some("sample") => &mut src.sample,
            Some("serialize") => &mut src.serialize,
            Some("gfx") => &mut src.gfx,
            Some(_) => continue,
            None => {
                header_line(&mut src.header, line);
                continue;
            }
        };
        code.add(raw, at);
    }
    src
}

fn header_line(h: &mut Header, line: &str) {
    let tag = |key: &str| line.strip_prefix(key).or_else(|| line.strip_prefix("//").map(str::trim_start).and_then(|l| l.strip_prefix(key))).map(str::trim);
    if let Some(d) = line.strip_prefix("desc:") {
        if h.desc.is_empty() {
            h.desc = d.trim().to_string();
        }
    } else if let Some(t) = tag("tags:") {
        h.tags = t.to_string();
    } else if let Some(a) = tag("author:") {
        h.author = a.to_string();
    } else if let Some(p) = line.strip_prefix("in_pin:") {
        h.in_pins.push(p.trim().to_string());
    } else if let Some(p) = line.strip_prefix("out_pin:") {
        h.out_pins.push(p.trim().to_string());
    } else if let Some(i) = line.strip_prefix("import ").or_else(|| line.strip_prefix("import\t")) {
        h.imports.push(i.trim().to_string());
    } else if let Some(o) = line.strip_prefix("options:") {
        for word in o.split_whitespace() {
            match word.split_once('=') {
                Some(("gmem", name)) => h.options.gmem = Some(name.to_string()),
                Some(("maxmem", n)) => h.options.maxmem = n.parse().ok(),
                Some(("gfx_hz", n)) => h.options.gfx_hz = n.parse().ok().filter(|&n| n > 0),
                _ if word == "no_meter" => h.options.no_meter = true,
                _ => {}
            }
        }
    } else if let Some(f) = line.strip_prefix("filename:") {
        if let Some((n, path)) = f.split_once(',') {
            h.filenames.push((n.trim().parse().unwrap_or(0), path.trim().to_string()));
        }
    } else if let Some(rest) = line.strip_prefix("slider") {
        let digits = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
        if digits > 0
            && rest[digits..].starts_with(':')
            && let Ok(index) = rest[..digits].parse::<u32>()
            && (1..=crate::compile::SLIDERS).contains(&index)
            && let Some(s) = slider(index, &rest[digits + 1..])
        {
            h.sliders.retain(|o| o.index != index);
            h.sliders.push(s);
        }
    }
}

/// Run each `<? code ?>` block and put what its `printf` calls wrote in its place. Variables
/// carry from one block to the next.
pub fn preprocess(text: &str) -> Result<Cow<'_, str>, Error> {
    if !text.contains("<?") {
        return Ok(Cow::Borrowed(text));
    }
    use crate::compile::Compiler;
    use crate::run::Machine;
    let mut c = Compiler::new();
    let mut m = Machine::new(c.count as usize, 1 << 16);
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    let mut line = 1;
    while let Some(open) = rest.find("<?") {
        out.push_str(&rest[..open]);
        line += rest[..open].matches('\n').count() as u32;
        let body = &rest[open + 2..];
        let close = body.find("?>").ok_or(Error { line, msg: "a <? block has no ?>".into() })?;
        let code = &body[..close];
        let ast = crate::parse::parse(&crate::lex::lex(code, line)?)?;
        let node = c.section(&ast, 9, true).map_err(|e| Error { line, ..e })?;
        m.fit(c.count as usize);
        m.text = crate::text::Text::new(&c.strings, true);
        m.globals = c.globals.iter().map(|_| Default::default()).collect();
        m.print = Some(String::new());
        node.eval(&mut m);
        out.push_str(m.print.as_deref().unwrap_or(""));
        line += code.matches('\n').count() as u32;
        rest = &body[close + 2..];
    }
    out.push_str(rest);
    Ok(Cow::Owned(out))
}

/// Where the host finds an imported file: beside the file importing it, then under each root,
/// then anywhere below a root by its file name.
pub fn find_import(name: &str, beside: Option<&Path>, roots: &[PathBuf]) -> Option<PathBuf> {
    let name = name.trim().trim_matches('"');
    let direct = beside.into_iter().chain(roots.iter().map(PathBuf::as_path)).map(|d| d.join(name)).find(|p| p.is_file());
    if direct.is_some() {
        return direct;
    }
    let file = Path::new(name).file_name()?.to_string_lossy().to_lowercase();
    for root in roots {
        let mut stack = vec![(root.clone(), 0)];
        while let Some((dir, depth)) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else { continue };
            for e in entries.flatten() {
                let p = e.path();
                if p.is_dir() {
                    if depth < 8 {
                        stack.push((p, depth + 1));
                    }
                } else if p.file_name().is_some_and(|f| f.to_string_lossy().to_lowercase() == file) {
                    return Some(p);
                }
            }
        }
    }
    None
}

/// Read a file's source with its imports' code put before its own, section by section.
pub fn load(text: &str, path: Option<&Path>, roots: &[PathBuf]) -> Result<Source, Error> {
    let mut seen = Vec::new();
    load_inner(text, path, roots, &mut seen)
}

fn load_inner(text: &str, path: Option<&Path>, roots: &[PathBuf], seen: &mut Vec<PathBuf>) -> Result<Source, Error> {
    let text = clean(text);
    let text = preprocess(&text)?;
    let mut src = split(&text);
    let beside = path.and_then(Path::parent);
    for name in src.header.imports.clone().iter().rev() {
        let Some(file) = find_import(name, beside, roots) else { return Err(Error { line: 0, msg: format!("can't find the imported file {name}") }) };
        if seen.contains(&file) {
            continue;
        }
        seen.push(file.clone());
        let body = std::fs::read(&file).map_err(|e| Error { line: 0, msg: format!("{}: {e}", file.display()) })?;
        let inner = load_inner(&String::from_utf8_lossy(&body), Some(&file), roots, seen).map_err(|e| Error { line: e.line, msg: format!("in {name}: {}", e.msg) })?;
        src.init.prepend(&inner.init);
        src.slider.prepend(&inner.slider);
        src.block.prepend(&inner.block);
        src.sample.prepend(&inner.sample);
        src.serialize.prepend(&inner.serialize);
        src.gfx.prepend(&inner.gfx);
    }
    Ok(src)
}
