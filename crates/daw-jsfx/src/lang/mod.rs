//! A language service for JS effect files, shared by the app's code editor and `daw lsp`:
//! tokens for highlighting, problems with exact byte ranges, completion, hover documentation,
//! definitions and an outline. It reads broken code without giving up, and doesn't touch the
//! disk unless given an [`Env`] to find imports with.

mod docs;
mod lex;
mod parse;
#[cfg(test)]
mod tests;

pub use docs::{Builtin, FUNCTIONS, KEYWORDS, SECTIONS, VARS, Var};

/// A built-in function by name.
pub fn builtin(name: &str) -> Option<&'static Builtin> {
    docs::function(name)
}

use lex::{Lexeme, T};
use parse::Role;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

/// What a highlighted range is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    /// `@init` and the other section lines.
    Section,
    /// `desc:`, `slider1:`, `import` and the other header keys.
    HeaderKey,
    /// What a header line says after its key.
    HeaderText,
    Comment,
    Keyword,
    /// A built-in function.
    Builtin,
    /// A built-in variable such as `srate` or `spl0`.
    BuiltinVar,
    /// A function the effect defines.
    Function,
    Variable,
    /// A function's parameter or local variable.
    Parameter,
    /// A slider's variable, by number or by the name its line gives it.
    Slider,
    Number,
    String,
    Operator,
    /// `this.` and other namespace prefixes.
    Namespace,
    /// `<?` and `?>` around preprocessor code.
    Preprocessor,
}

impl Kind {
    pub const ALL: [Kind; 16] = [
        Kind::Section,
        Kind::HeaderKey,
        Kind::HeaderText,
        Kind::Comment,
        Kind::Keyword,
        Kind::Builtin,
        Kind::BuiltinVar,
        Kind::Function,
        Kind::Variable,
        Kind::Parameter,
        Kind::Slider,
        Kind::Number,
        Kind::String,
        Kind::Operator,
        Kind::Namespace,
        Kind::Preprocessor,
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Token {
    pub start: u32,
    pub end: u32,
    pub kind: Kind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Severity {
    Error,
    Warning,
}

/// A problem in the source, over bytes `start..end`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub start: usize,
    pub end: usize,
    pub severity: Severity,
    pub message: String,
}

/// Which part of the file code is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Hash)]
pub enum Sec {
    /// Before the first section: the header lines.
    #[default]
    Header,
    Init,
    Slider,
    Block,
    Sample,
    Serialize,
    Gfx,
    Unknown,
}

impl Sec {
    fn of(word: &str) -> Sec {
        match word {
            "init" => Sec::Init,
            "slider" => Sec::Slider,
            "block" => Sec::Block,
            "sample" => Sec::Sample,
            "serialize" => Sec::Serialize,
            "gfx" => Sec::Gfx,
            _ => Sec::Unknown,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Sec::Header => "header",
            Sec::Init => "@init",
            Sec::Slider => "@slider",
            Sec::Block => "@block",
            Sec::Sample => "@sample",
            Sec::Serialize => "@serialize",
            Sec::Gfx => "@gfx",
            Sec::Unknown => "unknown section",
        }
    }
}

/// A section line and the code under it.
#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    pub sec: Sec,
    /// The `@word`.
    pub start: usize,
    pub end: usize,
    /// The code, up to the next section line.
    pub body: (usize, usize),
}

/// A function the effect, or a file it imports, defines.
#[derive(Clone, Debug, PartialEq)]
pub struct Function {
    pub name: String,
    /// Parameters, with a `*` after one that takes a namespace.
    pub params: Vec<String>,
    pub locals: Vec<String>,
    pub instance: Vec<String>,
    pub globals: Option<Vec<String>>,
    pub sec: Sec,
    /// Its name where it's defined.
    pub start: usize,
    pub end: usize,
    pub def: (usize, usize),
    /// The comment lines just above it.
    pub doc: String,
    /// The file it's in, when that's an import.
    pub path: Option<PathBuf>,
}

impl Function {
    pub fn signature(&self) -> String {
        let mut s = format!("function {}({})", self.name, self.params.join(", "));
        for (kw, list) in [("local", Some(&self.locals)), ("instance", Some(&self.instance)), ("globals", self.globals.as_ref())] {
            if let Some(l) = list.filter(|l| !l.is_empty()) {
                s.push_str(&format!(" {kw}({})", l.join(" ")));
            }
        }
        s
    }
}

/// A `sliderN:` line.
#[derive(Clone, Debug, PartialEq)]
pub struct SliderInfo {
    pub index: u32,
    pub var: Option<String>,
    pub name: String,
    /// The whole line.
    pub line: (usize, usize),
    /// The `sliderN:` key.
    pub key: (usize, usize),
    /// What follows the key.
    pub text: String,
}

impl SliderInfo {
    pub fn describe(&self) -> String {
        let s = crate::source::slider(self.index, &self.text).unwrap_or_default();
        let mut out = format!("slider{}: {}", self.index, if s.name.is_empty() { &self.name } else { &s.name });
        if let Some(v) = &self.var {
            out.push_str(&format!(" (also {v})"));
        }
        if let Some(folder) = &s.folder {
            out.push_str(&format!("\nPicks a file from {folder}"));
        } else if !s.options.is_empty() {
            out.push_str(&format!("\n{} ({} by default)", s.options.join(", "), s.options.get(((s.default - s.min) / s.step.max(1e-9)).round().max(0.0) as usize).map_or("", String::as_str)));
        } else {
            out.push_str(&format!("\n{} to {}, {} by default", s.min, s.max, s.default));
            if s.step > 0.0 {
                out.push_str(&format!(", in steps of {}", s.step));
            }
        }
        if s.hidden {
            out.push_str("\nHidden");
        }
        out
    }
}

/// An `import` line.
#[derive(Clone, Debug, PartialEq)]
pub struct Import {
    pub name: String,
    pub start: usize,
    pub end: usize,
    /// Where it was found, when an [`Env`] looked.
    pub path: Option<PathBuf>,
}

/// Where each line starts, to turn byte offsets into lines and back.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lines(Vec<usize>);

impl Lines {
    pub fn new(text: &str) -> Lines {
        Lines(std::iter::once(0).chain(text.bytes().enumerate().filter(|(_, b)| *b == b'\n').map(|(i, _)| i + 1)).collect())
    }

    /// The line holding byte `at`, from 0.
    pub fn line(&self, at: usize) -> usize {
        self.0.partition_point(|&s| s <= at).saturating_sub(1)
    }

    pub fn start(&self, line: usize) -> usize {
        self.0.get(line).copied().unwrap_or_else(|| self.0.last().copied().unwrap_or(0))
    }

    pub fn count(&self) -> usize {
        self.0.len()
    }
}

/// What a completion offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ItemKind {
    Function,
    Builtin,
    Variable,
    BuiltinVar,
    Parameter,
    Slider,
    Keyword,
    Section,
    Header,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub label: String,
    pub kind: ItemKind,
    /// A signature or a short description.
    pub detail: String,
    pub doc: String,
    /// What accepting it types in place of the word so far.
    pub insert: String,
}

/// What can be typed at a place, replacing bytes `start..` up to the place.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Completions {
    pub start: usize,
    pub items: Vec<Item>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Hover {
    pub start: usize,
    pub end: usize,
    pub text: String,
}

/// Where something is defined: in this file, or in an imported one.
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub path: Option<PathBuf>,
    pub start: usize,
    pub end: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SymbolKind {
    Section,
    Function,
    Slider,
}

/// An outline entry.
#[derive(Clone, Debug, PartialEq)]
pub struct Symbol {
    pub name: String,
    pub detail: String,
    pub kind: SymbolKind,
    pub range: (usize, usize),
    /// Its name within the range.
    pub pick: (usize, usize),
}

/// What an imported file brings: its functions and the variables it sets and reads.
#[derive(Debug, Default)]
pub struct Imported {
    pub functions: Vec<Function>,
    writes: HashSet<String>,
    names: HashSet<String>,
}

/// How to find imported files, with what was found kept between runs. Hold one per open
/// file on the thread that analyses it.
pub struct Env {
    /// The file being analysed, which imports are looked for beside.
    pub path: Option<PathBuf>,
    pub roots: Vec<PathBuf>,
    /// Also compile with the effect runtime, to catch anything it rejects that the checks
    /// here don't.
    pub compile: bool,
    found: HashMap<String, (Instant, Option<PathBuf>)>,
    files: HashMap<PathBuf, (Option<SystemTime>, Arc<Imported>)>,
}

/// How long a failed import search is believed before looking again.
const RETRY: Duration = Duration::from_secs(3);

impl Env {
    pub fn new(path: Option<PathBuf>, roots: Vec<PathBuf>) -> Env {
        Env { path, roots, compile: true, found: HashMap::new(), files: HashMap::new() }
    }

    fn find(&mut self, name: &str, beside: Option<&Path>) -> Option<PathBuf> {
        let key = format!("{}|{name}", beside.map(|b| b.display().to_string()).unwrap_or_default());
        if let Some((at, found)) = self.found.get(&key)
            && (found.is_some() || at.elapsed() < RETRY)
        {
            return found.clone();
        }
        let found = crate::source::find_import(name, beside, &self.roots);
        self.found.insert(key, (Instant::now(), found.clone()));
        found
    }

    /// An imported file's functions and variables, and those of the files it imports.
    fn load(&mut self, path: &Path, seen: &mut Vec<PathBuf>) -> Option<Arc<Imported>> {
        if seen.iter().any(|p| p == path) {
            return None;
        }
        seen.push(path.to_path_buf());
        let modified = std::fs::metadata(path).and_then(|m| m.modified()).ok();
        if let Some((m, got)) = self.files.get(path)
            && *m == modified
        {
            return Some(got.clone());
        }
        let text = String::from_utf8_lossy(&std::fs::read(path).ok()?).into_owned();
        let a = Analysis::build(&text, None);
        let mut got = Imported::default();
        for e in &a.evs {
            if a.scope(e) == Scope::Global {
                got.names.insert(e.name.clone());
                if e.write {
                    got.writes.insert(e.name.clone());
                }
            }
        }
        got.functions = a.functions;
        for f in &mut got.functions {
            f.path = Some(path.to_path_buf());
        }
        for i in &a.imports {
            if let Some(p) = self.find(&i.name, path.parent())
                && let Some(inner) = self.load(&p, seen)
            {
                got.functions.extend(inner.functions.iter().cloned());
                got.writes.extend(inner.writes.iter().cloned());
                got.names.extend(inner.names.iter().cloned());
            }
        }
        let got = Arc::new(got);
        self.files.insert(path.to_path_buf(), (modified, got.clone()));
        Some(got)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scope {
    Global,
    Local,
    /// A function's own variable it reaches through a namespace, or one `globals()` hides.
    Skip,
}

/// A name token and what it turned out to be.
#[derive(Clone, Copy, Debug)]
struct Word {
    start: u32,
    end: u32,
    role: Role,
}

/// A JS effect file, read.
#[derive(Debug, Default)]
pub struct Analysis {
    pub tokens: Vec<Token>,
    pub diagnostics: Vec<Diagnostic>,
    pub sections: Vec<Section>,
    pub functions: Vec<Function>,
    /// Functions from imported files, when an [`Env`] found them.
    pub imported: Vec<Function>,
    pub sliders: Vec<SliderInfo>,
    pub imports: Vec<Import>,
    pub lines: Lines,
    evs: Vec<parse::Ev>,
    calls: Vec<parse::Call>,
    funcs: Vec<parse::Func>,
    /// What each call reached: a function of this file, an imported one, or a built-in.
    reached: Vec<Reach>,
    words: Vec<Word>,
    header_keys: Vec<(usize, usize, String)>,
    preprocessed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reach {
    Unknown,
    Builtin,
    Own(usize),
    Imported(usize),
}

/// Byte ranges of `<? ?>` blocks.
fn preprocessor_blocks(text: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(open) = text[from..].find("<?") {
        let open = from + open;
        let close = text[open + 2..].find("?>").map_or(text.len(), |c| open + 2 + c + 2);
        out.push((open, close));
        from = close;
    }
    out
}

fn is_ident(s: &str) -> bool {
    let mut c = s.chars();
    c.next().is_some_and(|f| f.is_ascii_alphabetic() || f == '_') && c.all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '.')
}

/// Whether text reads as a number the way a slider line's numbers are read.
/// Like C's `atof`, as REAPER reads them: a number at the start is enough.
fn numeric(s: &str) -> bool {
    let s = s.trim();
    if s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")).is_some_and(|h| u64::from_str_radix(h, 16).is_ok()) {
        return true;
    }
    let end = s.find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | '+' | 'e' | 'E'))).unwrap_or(s.len());
    (1..=end).rev().any(|k| s[..k].parse::<f64>().is_ok())
}

pub fn is_builtin_var(name: &str) -> bool {
    docs::var(name).is_some()
}

/// Highlighting tokens alone, without reading imports.
pub fn tokens(text: &str) -> Vec<Token> {
    Analysis::new(text).tokens
}

struct Build<'a> {
    text: &'a str,
    a: Analysis,
    lexemes: Vec<Lexeme>,
    roles: Vec<Role>,
    comments: Vec<(u32, u32)>,
    has_desc: bool,
    /// Where preprocessor code was, out to the end of the line after it: what it writes
    /// there isn't known, so syntax errors there aren't reported.
    unknown: Vec<(usize, usize)>,
}

impl Analysis {
    /// Read `text` without looking for its imports: calls to functions it doesn't define
    /// aren't reported when it has any.
    pub fn new(text: &str) -> Analysis {
        Analysis::build(text, None)
    }

    /// Read `text`, finding its imports through `env`.
    pub fn with_env(text: &str, env: &mut Env) -> Analysis {
        Analysis::build(text, Some(env))
    }

    fn build(text: &str, env: Option<&mut Env>) -> Analysis {
        let blocks = preprocessor_blocks(text);
        let masked: std::borrow::Cow<str> = if blocks.is_empty() {
            text.into()
        } else {
            let mut b = text.as_bytes().to_vec();
            for &(s, e) in &blocks {
                let line_start = text[..s].rfind('\n').map_or(0, |p| p + 1);
                let line_end = text[e..].find('\n').map_or(text.len(), |p| e + p);
                let inline = !text[line_start..s].trim().is_empty() || !text[e..line_end].trim().is_empty();
                for c in &mut b[s..e] {
                    if *c != b'\n' {
                        *c = b' ';
                    }
                }
                if inline {
                    b[s] = b'0';
                }
            }
            String::from_utf8(b).unwrap_or_default().into()
        };
        let mut b = Build { text: &masked, a: Analysis { lines: Lines::new(text), preprocessed: !blocks.is_empty(), ..Analysis::default() }, lexemes: Vec::new(), roles: Vec::new(), comments: Vec::new(), has_desc: false, unknown: Vec::new() };
        b.unknown = blocks
            .iter()
            .map(|&(s, e)| {
                let next = text[e..].find('\n').map_or(text.len(), |p| e + p + 1);
                (s, text[next.min(text.len())..].find('\n').map_or(text.len(), |p| next + p))
            })
            .collect();
        for &(s, e) in &blocks {
            b.a.tokens.push(Token { start: s as u32, end: (s + 2).min(e) as u32, kind: Kind::Preprocessor });
            let inner_end = if text[s..e].ends_with("?>") { e - 2 } else { e };
            if inner_end >= s + 2 {
                b.a.tokens.push(Token { start: inner_end as u32, end: e as u32, kind: Kind::Preprocessor });
                let mut lx = Vec::new();
                let mut com = Vec::new();
                lex::lex(text, s + 2, inner_end, &mut lx, &mut com, &mut Vec::new());
                b.a.tokens.extend(lx.iter().filter_map(|l| plain_kind(text, l)));
                b.a.tokens.extend(com.iter().map(|&(s, e)| Token { start: s, end: e, kind: Kind::Comment }));
            }
        }
        b.structure();
        let mut a = b.finish(env);
        a.tokens.sort_by_key(|t| t.start);
        a.diagnostics.sort_by_key(|d| (d.start, d.severity));
        a
    }

    pub fn errors(&self) -> impl Iterator<Item = &Diagnostic> {
        self.diagnostics.iter().filter(|d| d.severity == Severity::Error)
    }

    fn func_of(&self, f: u32) -> &parse::Func {
        &self.funcs[f as usize]
    }

    fn scope(&self, e: &parse::Ev) -> Scope {
        let Some(f) = e.func else { return Scope::Global };
        let f = self.func_of(f);
        let name = e.name.as_str();
        let first = name.split('.').next().unwrap_or(name);
        if name == "this" || name.starts_with("this.") || name.starts_with('.') {
            return Scope::Skip;
        }
        if f.params.iter().any(|(p, ns)| p == name || (*ns && p == first)) || f.locals.iter().any(|l| l == name) {
            return Scope::Local;
        }
        if f.instance.iter().any(|i| i == first) {
            return Scope::Skip;
        }
        if f.globals.as_ref().is_some_and(|g| !g.iter().any(|n| n == name)) && !is_builtin_var(name) && !name.contains('.') {
            return Scope::Skip;
        }
        Scope::Global
    }

    fn slider_of(&self, name: &str) -> Option<&SliderInfo> {
        if let Some(n) = name.strip_prefix("slider").and_then(|d| d.parse::<u32>().ok()) {
            return self.sliders.iter().find(|s| s.index == n);
        }
        self.sliders.iter().find(|s| s.var.as_deref() == Some(name))
    }

    fn word_at(&self, at: usize) -> Option<Word> {
        let i = self.words.partition_point(|w| (w.end as usize) < at);
        self.words.get(i).copied().filter(|w| w.start as usize <= at && at <= w.end as usize)
    }

    fn token_at(&self, at: usize) -> Option<Token> {
        let i = self.tokens.partition_point(|t| (t.end as usize) <= at);
        self.tokens.get(i).copied().filter(|t| t.start as usize <= at)
    }

    fn section_at(&self, at: usize) -> Sec {
        self.sections.iter().rev().find(|s| s.start <= at).map_or(Sec::Header, |s| s.sec)
    }

    fn reached_function(&self, c: usize) -> Option<&Function> {
        match self.reached.get(c)? {
            Reach::Own(f) => self.functions.get(*f),
            Reach::Imported(f) => self.imported.get(*f),
            _ => None,
        }
    }

    /// The function whose body holds byte `at`.
    fn enclosing(&self, at: usize) -> Option<usize> {
        self.funcs.iter().enumerate().filter(|(_, f)| f.def.0 as usize <= at && at <= f.def.1 as usize).max_by_key(|(_, f)| f.def.0).map(|(i, _)| i)
    }

    /// What can be typed at byte `at` of `text`, the text this was made from.
    pub fn complete(&self, text: &str, at: usize) -> Completions {
        let at = at.min(text.len());
        if let Some(t) = self.token_at(at.saturating_sub(1))
            && matches!(t.kind, Kind::Comment | Kind::String | Kind::HeaderText)
            && (t.start as usize) < at
            && at <= t.end as usize
            && !(t.kind == Kind::Comment && text[t.start as usize..at].contains('\n') && false)
        {
            return Completions { start: at, items: Vec::new() };
        }
        let line_start = self.lines.start(self.lines.line(at));
        let before = &text[line_start..at];
        let lead = before.len() - before.trim_start().len();
        let typed = before.trim_start();
        let at_line_start = typed.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'@');
        if let Some(word) = typed.strip_prefix('@').filter(|w| at_line_start && !w.contains('@')) {
            let items = SECTIONS.iter().filter(|(n, _)| n.starts_with(&word.to_ascii_lowercase())).map(|(n, d)| Item { label: format!("@{n}"), kind: ItemKind::Section, detail: "section".into(), doc: d.to_string(), insert: format!("@{n}") }).collect();
            return Completions { start: line_start + lead, items };
        }
        let sec = self.section_at(at);
        if sec == Sec::Header {
            if !at_line_start {
                return Completions { start: at, items: Vec::new() };
            }
            let next = (1..=256).find(|n| !self.sliders.iter().any(|s| s.index == *n)).unwrap_or(1);
            let low = typed.to_ascii_lowercase();
            let mut items: Vec<Item> = docs::HEADERS
                .iter()
                .map(|(k, d)| {
                    let key = if *k == "slider1:" { format!("slider{next}:") } else { k.to_string() };
                    let insert = if key == "import" { "import ".to_string() } else { key.clone() };
                    Item { label: key, kind: ItemKind::Header, detail: "header".into(), doc: d.to_string(), insert }
                })
                .filter(|i| i.label.starts_with(&low))
                .collect();
            items.extend(SECTIONS.iter().filter(|(n, _)| format!("@{n}").starts_with(&low) || low.is_empty()).map(|(n, d)| Item { label: format!("@{n}"), kind: ItemKind::Section, detail: "section".into(), doc: d.to_string(), insert: format!("@{n}") }));
            return Completions { start: line_start + lead, items };
        }
        let bytes = text.as_bytes();
        let mut start = at;
        while start > line_start && (bytes[start - 1].is_ascii_alphanumeric() || matches!(bytes[start - 1], b'_' | b'.' | b'#')) {
            start -= 1;
        }
        let prefix = &text[start..at];
        if prefix.starts_with(|c: char| c.is_ascii_digit()) || (start > 0 && bytes[start - 1] == b'$') {
            return Completions { start: at, items: Vec::new() };
        }
        let low = prefix.to_ascii_lowercase();
        let mut items: Vec<Item> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        let mut add = |items: &mut Vec<Item>, i: Item| {
            if seen.insert(i.label.to_ascii_lowercase()) {
                items.push(i);
            }
        };
        if let Some(f) = self.enclosing(at).map(|f| &self.funcs[f]) {
            for (p, ns) in &f.params {
                add(&mut items, Item { label: p.clone(), kind: ItemKind::Parameter, detail: if *ns { format!("namespace parameter of {}()", f.name) } else { format!("parameter of {}()", f.name) }, doc: String::new(), insert: p.clone() });
            }
            for l in &f.locals {
                add(&mut items, Item { label: l.clone(), kind: ItemKind::Parameter, detail: format!("local of {}()", f.name), doc: String::new(), insert: l.clone() });
            }
            for i in &f.instance {
                let n = format!("this.{i}");
                add(&mut items, Item { label: n.clone(), kind: ItemKind::Variable, detail: format!("instance variable of {}()", f.name), doc: String::new(), insert: n });
            }
        }
        for s in &self.sliders {
            let d = s.describe();
            if let Some(v) = &s.var {
                add(&mut items, Item { label: v.clone(), kind: ItemKind::Slider, detail: format!("slider{}: {}", s.index, s.name), doc: d.clone(), insert: v.clone() });
            }
            let n = format!("slider{}", s.index);
            add(&mut items, Item { label: n.clone(), kind: ItemKind::Slider, detail: s.name.clone(), doc: d, insert: n });
        }
        for f in self.functions.iter().chain(&self.imported) {
            let insert = if f.params.is_empty() { format!("{}()", f.name) } else { format!("{}(", f.name) };
            let doc = match &f.path {
                Some(p) => format!("{}\nFrom {}", f.doc, p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()).trim().to_string(),
                None => f.doc.clone(),
            };
            add(&mut items, Item { label: f.name.clone(), kind: ItemKind::Function, detail: f.signature(), doc, insert });
        }
        let mut counts: HashMap<&str, usize> = HashMap::new();
        for e in &self.evs {
            *counts.entry(e.name.as_str()).or_default() += 1;
        }
        let mut vars: Vec<&parse::Ev> = self.evs.iter().filter(|e| self.scope(e) == Scope::Global && !is_builtin_var(&e.name) && !(counts[e.name.as_str()] == 1 && e.start as usize == start)).collect();
        vars.sort_by(|a, b| a.name.cmp(&b.name));
        for e in vars {
            add(&mut items, Item { label: e.name.clone(), kind: ItemKind::Variable, detail: "variable".into(), doc: String::new(), insert: e.name.clone() });
        }
        for b in FUNCTIONS {
            let insert = if b.most == Some(0) { format!("{}()", b.name) } else { format!("{}(", b.name) };
            add(&mut items, Item { label: b.name.into(), kind: ItemKind::Builtin, detail: b.signature(), doc: b.doc.into(), insert });
        }
        for v in VARS {
            add(&mut items, Item { label: v.name.into(), kind: ItemKind::BuiltinVar, detail: "built-in variable".into(), doc: v.doc.into(), insert: v.name.into() });
        }
        let channels = if low.starts_with("spl") { 64 } else { 2 };
        for k in 0..channels {
            let n = format!("spl{k}");
            add(&mut items, Item { label: n.clone(), kind: ItemKind::BuiltinVar, detail: "built-in variable".into(), doc: docs::var(&n).unwrap_or_default(), insert: n });
        }
        for (k, d) in KEYWORDS {
            add(&mut items, Item { label: k.to_string(), kind: ItemKind::Keyword, detail: "keyword".into(), doc: d.to_string(), insert: k.to_string() });
        }
        let starts: Vec<Item> = items.iter().filter(|i| i.label.to_ascii_lowercase().starts_with(&low)).cloned().collect();
        let mut out = starts;
        if low.len() >= 2 {
            out.extend(items.into_iter().filter(|i| {
                let l = i.label.to_ascii_lowercase();
                !l.starts_with(&low) && l.contains(&low)
            }));
        }
        Completions { start, items: out }
    }

    /// Documentation for what's at byte `at`.
    pub fn hover(&self, text: &str, at: usize) -> Option<Hover> {
        if let Some(w) = self.word_at(at) {
            let (start, end) = (w.start as usize, w.end as usize);
            let word = text.get(start..end)?.to_ascii_lowercase();
            let text = match w.role {
                Role::Call(c) => {
                    let c = c as usize;
                    match (self.reached.get(c), self.reached_function(c)) {
                        (_, Some(f)) => function_doc(f),
                        (Some(Reach::Builtin), _) => docs::function(&self.calls[c].name).map(|b| format!("{}\n{}", b.signature(), b.doc))?,
                        _ => format!("{}() isn't a function this effect or EEL2 knows", self.calls[c].name),
                    }
                }
                Role::Def(f) => self.functions.iter().find(|x| x.start == self.funcs[f as usize].start as usize).map(function_doc)?,
                Role::Param(f) => format!("Parameter of {}()", self.funcs[f as usize].name),
                Role::Keyword => KEYWORDS.iter().find(|(k, _)| *k == word).map(|(_, d)| d.to_string())?,
                Role::Ev(e) => {
                    let e = &self.evs[e as usize];
                    if let Some(s) = self.slider_of(&e.name) {
                        s.describe()
                    } else if let Some(d) = docs::var(&e.name) {
                        format!("{}\n{d}", e.name)
                    } else if self.scope(e) == Scope::Local {
                        let f = &self.funcs[e.func? as usize];
                        format!("{} of {}()", if f.locals.contains(&e.name) { "Local" } else { "Parameter" }, f.name)
                    } else {
                        let first = self.evs.iter().find(|x| x.name == e.name && x.write);
                        match first {
                            Some(x) => format!("{}\nSet first on line {} in {}", e.name, self.lines.line(x.start as usize) + 1, x.sec.name()),
                            None => format!("{}\nNever set in this file", e.name),
                        }
                    }
                }
                Role::None => return None,
            };
            return Some(Hover { start, end, text });
        }
        let t = self.token_at(at)?;
        let (start, end) = (t.start as usize, t.end as usize);
        let word = text.get(start..end)?;
        let doc = match t.kind {
            Kind::Section => {
                let w = word.trim_start_matches('@').to_ascii_lowercase();
                SECTIONS.iter().find(|(n, _)| *n == w).map(|(n, d)| format!("@{n}\n{d}"))?
            }
            Kind::HeaderKey => match self.sliders.iter().find(|s| s.key == (start, end)) {
                Some(s) => s.describe(),
                None => docs::header(word).map(str::to_string)?,
            },
            _ => return None,
        };
        Some(Hover { start, end, text: doc })
    }

    /// Where what's at byte `at` is defined.
    pub fn definition(&self, at: usize) -> Option<Target> {
        let w = self.word_at(at)?;
        match w.role {
            Role::Call(c) => self.reached_function(c as usize).map(|f| Target { path: f.path.clone(), start: f.start, end: f.end }),
            Role::Def(f) => {
                let f = &self.funcs[f as usize];
                Some(Target { path: None, start: f.start as usize, end: f.end as usize })
            }
            Role::Ev(e) => {
                let e = &self.evs[e as usize];
                if let Some(s) = self.slider_of(&e.name) {
                    return Some(Target { path: None, start: s.key.0, end: s.key.1 });
                }
                if self.scope(e) != Scope::Global {
                    return None;
                }
                let first = self.evs.iter().find(|x| x.name == e.name && x.write && self.scope(x) == Scope::Global)?;
                Some(Target { path: None, start: first.start as usize, end: first.end as usize })
            }
            _ => None,
        }
    }

    /// The sections, functions and sliders, for an outline.
    pub fn symbols(&self) -> Vec<Symbol> {
        let mut out: Vec<Symbol> = self.sliders.iter().map(|s| Symbol { name: format!("slider{}", s.index), detail: s.name.clone(), kind: SymbolKind::Slider, range: s.line, pick: s.key }).collect();
        for s in &self.sections {
            out.push(Symbol { name: s.sec.name().to_string(), detail: String::new(), kind: SymbolKind::Section, range: (s.start, s.body.1.max(s.end)), pick: (s.start, s.end) });
        }
        for f in &self.functions {
            out.push(Symbol { name: f.name.clone(), detail: f.signature(), kind: SymbolKind::Function, range: f.def, pick: (f.start, f.end) });
        }
        out.sort_by_key(|s| s.range.0);
        out
    }

    /// The function called or defined at byte `at`, and which argument `at` is in, for a
    /// signature hint while typing a call.
    pub fn signature_at(&self, text: &str, at: usize) -> Option<(String, usize)> {
        let b = text.as_bytes();
        let mut depth = 0i32;
        let mut arg = 0;
        let mut i = at.min(b.len());
        let floor = self.lines.start(self.lines.line(at).saturating_sub(20));
        while i > floor {
            i -= 1;
            match b[i] {
                b')' | b']' => depth += 1,
                b'(' | b'[' if depth > 0 => depth -= 1,
                b'(' => {
                    let mut s = i;
                    while s > 0 && (b[s - 1].is_ascii_alphanumeric() || matches!(b[s - 1], b'_' | b'.')) {
                        s -= 1;
                    }
                    let name = text[s..i].to_ascii_lowercase();
                    if name.is_empty() {
                        return None;
                    }
                    if let Some(f) = self.functions.iter().chain(&self.imported).find(|f| f.name == name) {
                        return Some((f.signature(), arg));
                    }
                    return docs::function(&name).map(|f| (f.signature(), arg));
                }
                b',' if depth == 0 => arg += 1,
                b';' if depth == 0 => return None,
                _ => {}
            }
        }
        None
    }
}

fn function_doc(f: &Function) -> String {
    let mut s = f.signature();
    if !f.doc.is_empty() {
        s.push('\n');
        s.push_str(&f.doc);
    }
    if let Some(p) = &f.path {
        s.push_str(&format!("\nFrom {}", p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()));
    } else {
        s.push_str(&format!("\nDefined in {}", f.sec.name()));
    }
    s
}

/// A token's kind from its lexeme alone, for preprocessor code.
fn plain_kind(text: &str, l: &Lexeme) -> Option<Token> {
    let kind = match l.t {
        T::Num => Kind::Number,
        T::Str => Kind::String,
        T::Op(_) => Kind::Operator,
        T::Bad => return None,
        T::Name => {
            let w = text[l.start as usize..l.end as usize].to_ascii_lowercase();
            if docs::function(&w).is_some() {
                Kind::Builtin
            } else if is_builtin_var(&w) {
                Kind::BuiltinVar
            } else {
                Kind::Variable
            }
        }
    };
    Some(Token { start: l.start, end: l.end, kind })
}

fn error(start: usize, end: usize, message: impl Into<String>) -> Diagnostic {
    Diagnostic { start, end: end.max(start + 1), severity: Severity::Error, message: message.into() }
}

fn warning(start: usize, end: usize, message: impl Into<String>) -> Diagnostic {
    Diagnostic { start, end: end.max(start + 1), severity: Severity::Warning, message: message.into() }
}

impl Build<'_> {
    fn token(&mut self, start: usize, end: usize, kind: Kind) {
        if end > start {
            self.a.tokens.push(Token { start: start as u32, end: end as u32, kind });
        }
    }

    /// Split the text into header lines and sections, reading each.
    fn structure(&mut self) {
        let text = self.text;
        let mut start = if text.starts_with('\u{feff}') { 3 } else { 0 };
        let mut current: Option<(Sec, usize)> = None;
        let mut in_comment = false;
        while start <= text.len() {
            let end = text[start..].find('\n').map_or(text.len(), |e| start + e);
            let content = text[start..end].trim_end_matches('\r');
            let trimmed = content.trim();
            let ts = start + (content.len() - content.trim_start().len());
            if let Some(word) = trimmed.strip_prefix('@') {
                if let Some((sec, body)) = current.take() {
                    self.code(sec, body, start);
                }
                let w = word.split_whitespace().next().unwrap_or("");
                let we = ts + 1 + w.len();
                let sec = Sec::of(w);
                self.token(ts, we, Kind::Section);
                if sec == Sec::Unknown {
                    self.a.diagnostics.push(error(ts, we, format!("unknown section @{w}: its code is ignored")));
                } else if sec == Sec::Gfx {
                    for (i, part) in text[we..start + content.len()].split_whitespace().enumerate() {
                        let at = text[we..].find(part).map_or(we, |p| we + p);
                        if numeric(part) && i < 2 {
                            self.token(at, at + part.len(), Kind::Number);
                        }
                    }
                }
                self.a.sections.push(Section { sec, start: ts, end: we, body: ((end + 1).min(text.len()), text.len()) });
                if let Some(prev) = self.a.sections.len().checked_sub(2) {
                    self.a.sections[prev].body.1 = start;
                }
                current = Some((sec, (end + 1).min(text.len())));
            } else if current.is_none() {
                self.header_line(ts, trimmed, &mut in_comment);
            }
            if end >= text.len() {
                break;
            }
            start = end + 1;
        }
        if let Some((sec, body)) = current {
            self.code(sec, body, text.len());
        }
    }

    fn code(&mut self, sec: Sec, from: usize, to: usize) {
        if sec == Sec::Unknown || from >= to {
            return;
        }
        let mut lx = Vec::new();
        lex::lex(self.text, from, to, &mut lx, &mut self.comments, &mut self.a.diagnostics);
        let mut roles = vec![Role::None; lx.len()];
        let mut out = parse::Out { evs: std::mem::take(&mut self.a.evs), calls: std::mem::take(&mut self.a.calls), funcs: std::mem::take(&mut self.a.funcs), diags: Vec::new() };
        parse::parse(&lx, &mut roles, self.text, sec, &mut out);
        out.diags.retain(|d| !self.unknown.iter().any(|&(s, e)| s <= d.start && d.start <= e));
        self.a.evs = out.evs;
        self.a.calls = out.calls;
        self.a.funcs = out.funcs;
        self.a.diagnostics.extend(out.diags);
        self.lexemes.extend(lx);
        self.roles.extend(roles);
    }

    fn header_line(&mut self, ts: usize, line: &str, in_comment: &mut bool) {
        let end = ts + line.len();
        if *in_comment {
            self.token(ts, end, Kind::Comment);
            if line.contains("*/") {
                *in_comment = false;
            }
            return;
        }
        if line.is_empty() {
            return;
        }
        if line.starts_with("//") {
            self.token(ts, end, Kind::Comment);
            return;
        }
        if let Some(body) = line.strip_prefix("/*") {
            self.token(ts, end, Kind::Comment);
            *in_comment = !body.contains("*/");
            return;
        }
        let key = |k: &str| line.strip_prefix(k).map(|_| k.len());
        let simple = ["desc:", "tags:", "author:", "in_pin:", "out_pin:", "options:", "filename:", "config:"];
        if let Some((k, len)) = simple.iter().find_map(|k| key(k).map(|l| (*k, l))) {
            self.token(ts, ts + len, Kind::HeaderKey);
            let rest = &line[len..];
            let rs = ts + len + (rest.len() - rest.trim_start().len());
            self.token(rs, end, Kind::HeaderText);
            self.a.header_keys.push((ts, ts + len, k.to_string()));
            if k == "desc:" && !rest.trim().is_empty() {
                self.has_desc = true;
            }
            if k == "filename:" && !rest.contains(',') {
                self.a.diagnostics.push(error(ts, end, "filename lines are filename:N,path"));
            }
            return;
        }
        if let Some(rest) = line.strip_prefix("import").filter(|r| r.starts_with([' ', '\t'])) {
            self.token(ts, ts + 6, Kind::HeaderKey);
            let name = rest.trim();
            let ns = ts + 6 + (rest.len() - rest.trim_start().len());
            self.token(ns, ns + name.len(), Kind::HeaderText);
            self.a.header_keys.push((ts, ts + 6, "import".into()));
            if name.is_empty() {
                self.a.diagnostics.push(error(ts, end, "import needs a file name"));
            } else {
                self.a.imports.push(Import { name: name.trim_matches('"').to_string(), start: ns, end: ns + name.len(), path: None });
            }
            return;
        }
        if let Some(rest) = line.strip_prefix("slider")
            && let Some(colon) = rest.find(':')
            && rest[..colon].bytes().all(|c| c.is_ascii_digit())
        {
            let key_end = ts + 6 + colon + 1;
            self.token(ts, key_end, Kind::HeaderKey);
            match rest[..colon].parse::<u32>().ok().filter(|n| (1..=256).contains(n)) {
                Some(index) => self.slider_line(ts, key_end, end, index),
                None => self.a.diagnostics.push(error(ts, key_end, "slider numbers go from 1 to 256, as slider1:")),
            }
            return;
        }
        self.a.diagnostics.push(warning(ts, end, "this line is before any section and isn't a header line, so it's ignored"));
    }

    fn slider_line(&mut self, ts: usize, key_end: usize, end: usize, index: u32) {
        let text = self.text;
        let rest = &text[key_end..end];
        let mut problems: Vec<Diagnostic> = Vec::new();
        let at = |s: &str| key_end + (s.as_ptr() as usize - rest.as_ptr() as usize);
        let body = rest.trim();
        let mut var = None;
        let mut name = String::new();
        if body.is_empty() {
            problems.push(error(ts, end, format!("slider{index} has no default value or range")));
        } else if let Some(file) = body.strip_prefix('/') {
            let parts: Vec<&str> = file.splitn(3, ':').collect();
            if parts.len() < 3 {
                problems.push(error(at(body), end, "a file slider is sliderN:/folder:default:Name"));
            } else {
                name = parts[2].trim().trim_start_matches('-').trim().to_string();
            }
        } else {
            let mut b = body;
            if let Some(eq) = b.find('=') {
                let lt = b.find('<').unwrap_or(b.len());
                let v = b[..eq].trim();
                if eq < lt && is_ident(v) {
                    let vs = at(v);
                    self.token(vs, vs + v.len(), Kind::Slider);
                    var = Some(v.to_ascii_lowercase());
                    b = &b[eq + 1..];
                }
            }
            let bs = at(b);
            self.token(bs, end, Kind::HeaderText);
            match b.find('<') {
                Some(lt) => {
                    if !numeric(&b[..lt]) {
                        let d = b[..lt].trim();
                        let ds = if d.is_empty() { bs } else { at(d) };
                        problems.push(error(ds, ds + d.len().max(1), format!("slider{index}'s default value isn't a number")));
                    }
                    let inner = &b[lt + 1..];
                    match inner.find('>') {
                        None => problems.push(error(at(&b[lt..]), end, "this slider's range has no closing '>'")),
                        Some(gt) => {
                            let range = &inner[..gt];
                            let nums = range.find('{').map_or(range, |open| &range[..open]);
                            let nums = nums.split(':').next().unwrap_or("");
                            let parts: Vec<&str> = nums.split(',').collect();
                            if parts.len() < 2 || !numeric(parts[0]) || !numeric(parts[1]) || parts.get(2).is_some_and(|s| !s.trim().is_empty() && !numeric(s)) {
                                problems.push(error(at(&b[lt..]), at(&inner[gt..]) + 1, "a slider's range is <min,max> or <min,max,step>, with numbers"));
                            }
                            name = inner[gt + 1..].trim().trim_start_matches('-').trim().to_string();
                        }
                    }
                }
                None => {
                    let digits = b.find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | '+' | 'e' | 'E'))).unwrap_or(b.len());
                    if !numeric(&b[..digits]) {
                        problems.push(error(bs, end, format!("slider{index} needs a default value: sliderN:default<min,max,step>Name")));
                    }
                    name = b[digits..].trim_start_matches(['>', ',']).trim().trim_start_matches('-').trim().to_string();
                }
            }
        }
        if let Some(old) = self.a.sliders.iter().find(|s| s.index == index) {
            let line = self.a.lines.line(old.line.0) + 1;
            problems.push(warning(ts, key_end, format!("slider{index} is declared again (first on line {line}); this line wins")));
        }
        self.a.diagnostics.extend(problems);
        self.a.sliders.retain(|s| s.index != index);
        self.a.sliders.push(SliderInfo { index, var, name: if name.is_empty() { format!("Slider {index}") } else { name }, line: (ts, end), key: (ts, key_end), text: rest.to_string() });
    }

    /// Resolve calls and variables, check them, and colour every name.
    fn finish(mut self, env: Option<&mut Env>) -> Analysis {
        let text = self.text;
        let mut complete = self.a.imports.is_empty();
        let mut imported_writes: HashSet<String> = HashSet::new();
        let mut imported_names: HashSet<String> = HashSet::new();
        let mut env = env;
        if let Some(env) = env.as_deref_mut() {
            complete = true;
            let beside = env.path.as_deref().and_then(Path::parent).map(Path::to_path_buf);
            let mut seen: Vec<PathBuf> = env.path.iter().cloned().collect();
            for i in 0..self.a.imports.len() {
                let name = self.a.imports[i].name.clone();
                match env.find(&name, beside.as_deref()) {
                    Some(p) => {
                        if let Some(got) = env.load(&p, &mut seen) {
                            self.a.imported.extend(got.functions.iter().cloned());
                            imported_writes.extend(got.writes.iter().cloned());
                            imported_names.extend(got.names.iter().cloned());
                        }
                        self.a.imports[i].path = Some(p);
                    }
                    None => {
                        complete = false;
                        let im = &self.a.imports[i];
                        self.a.diagnostics.push(error(im.start, im.end, format!("can't find the imported file {name}")));
                    }
                }
            }
        }
        self.a.functions = self
            .a
            .funcs
            .iter()
            .map(|f| Function {
                name: f.name.clone(),
                params: f.params.iter().map(|(n, ns)| if *ns { format!("{n}*") } else { n.clone() }).collect(),
                locals: f.locals.clone(),
                instance: f.instance.clone(),
                globals: f.globals.clone(),
                sec: f.sec,
                start: f.start as usize,
                end: f.end as usize,
                def: (f.def.0 as usize, f.def.1 as usize),
                doc: doc_above(text, f.def.0 as usize),
                path: None,
            })
            .collect();
        self.check_calls(complete);
        if !self.has_desc {
            let first = text.find('\n').unwrap_or(text.len()).max(1).min(text.len().max(1));
            self.a.diagnostics.push(warning(0, first, "no desc: line, so the effect has no name and isn't listed"));
        }
        if complete && !self.a.preprocessed {
            self.check_vars(&imported_writes);
        }
        self.check_sliders(&imported_names);
        self.colour();
        let comments = std::mem::take(&mut self.comments);
        self.a.tokens.extend(comments.into_iter().map(|(s, e)| Token { start: s, end: e, kind: Kind::Comment }));
        if let Some(env) = env
            && env.compile
            && self.a.errors().next().is_none()
            && let Err(e) = crate::Program::compile(text, env.path.as_deref(), &env.roots)
        {
            self.a.diagnostics.push(self.runtime_error(&e));
        }
        self.a
    }

    /// An error the runtime found that the checks here didn't, on the line it names.
    fn runtime_error(&self, e: &crate::Error) -> Diagnostic {
        let lines = &self.a.lines;
        if let Some(rest) = e.msg.strip_prefix("in ")
            && let Some(im) = self.a.imports.iter().find(|i| rest.starts_with(&i.name))
        {
            return error(im.start, im.end, e.to_string());
        }
        if e.line == 0 {
            return error(0, self.text.find('\n').unwrap_or(self.text.len()), e.msg.clone());
        }
        let line = (e.line as usize - 1).min(lines.count() - 1);
        let s = lines.start(line);
        let end = self.text[s..].find('\n').map_or(self.text.len(), |p| s + p);
        let lead = self.text[s..end].len() - self.text[s..end].trim_start().len();
        error(s + lead, end, e.msg.clone())
    }

    fn check_calls(&mut self, complete: bool) {
        let a = &mut self.a;
        let visible = |f: &Function, sec: Sec| f.sec == Sec::Init || f.sec == sec;
        let mut reached = Vec::with_capacity(a.calls.len());
        let mut problems = Vec::new();
        let mut namespaces = Vec::new();
        for c in &a.calls {
            let mut rest = c.name.as_str();
            let found = loop {
                let own = a.functions.iter().position(|f| f.name == rest && visible(f, c.sec));
                if let Some(i) = own {
                    break Reach::Own(i);
                }
                if let Some(i) = a.imported.iter().position(|f| f.name == rest && visible(f, c.sec)) {
                    break Reach::Imported(i);
                }
                match rest.split_once('.') {
                    Some((_, r)) => rest = r,
                    None => break if docs::function(&c.name).is_some() { Reach::Builtin } else { Reach::Unknown },
                }
            };
            let (s, e) = (c.start as usize, c.end as usize);
            match found {
                Reach::Own(i) if c.func.is_some_and(|inside| a.funcs[inside as usize].start == a.funcs[i].start) && docs::function(&c.name).is_some() => {
                    reached.push(Reach::Builtin);
                    continue;
                }
                Reach::Own(i) | Reach::Imported(i) => {
                    let f = if let Reach::Own(_) = found { &a.functions[i] } else { &a.imported[i] };
                    if f.params.len() != c.args as usize {
                        problems.push(error(s, e, format!("{}() takes {} argument(s), not {}", f.name, f.params.len(), c.args)));
                    }
                    if let (Reach::Own(i), Some(inside)) = (found, c.func)
                        && a.funcs[inside as usize].start == a.funcs[i].start
                    {
                        problems.push(error(s, e, format!("{}() calls itself, which EEL2 doesn't allow", f.name)));
                    }
                    for (p, b) in f.params.iter().zip(&c.bare) {
                        if p.ends_with('*') {
                            match b {
                                Some(ev) => namespaces.push(*ev),
                                None => problems.push(error(s, e, format!("{}() wants a namespace name for {p}", f.name))),
                            }
                        }
                    }
                }
                Reach::Builtin => {
                    if let Some(b) = docs::function(&c.name) {
                        let n = c.args as usize;
                        if n < b.least || b.most.is_some_and(|m| n > m) {
                            let takes = match b.most {
                                Some(m) if m == b.least => format!("{m}"),
                                Some(m) => format!("{} to {m}", b.least),
                                None => format!("at least {}", b.least),
                            };
                            problems.push(error(s, e, format!("{}() takes {takes} argument(s), not {n}", c.name)));
                        }
                    }
                }
                Reach::Unknown if complete => problems.push(error(s, e, format!("unknown function {}()", c.name))),
                Reach::Unknown => {}
            }
            reached.push(found);
        }
        for ev in namespaces {
            a.evs[ev as usize].ns = true;
        }
        a.reached = reached;
        a.diagnostics.extend(problems);
    }

    fn check_vars(&mut self, imported: &HashSet<String>) {
        let a = &self.a;
        let mut written: HashSet<&str> = imported.iter().map(String::as_str).collect();
        for e in &a.evs {
            if e.write && a.scope(e) == Scope::Global {
                written.insert(&e.name);
            }
        }
        let mut warned: HashSet<&str> = HashSet::new();
        let mut problems = Vec::new();
        for e in &a.evs {
            let n = e.name.as_str();
            if !e.read || e.ns || written.contains(n) || warned.contains(n) || n.starts_with('#') || n.contains('.') || is_builtin_var(n) || a.slider_of(n).is_some() || a.scope(e) != Scope::Global {
                continue;
            }
            warned.insert(n);
            problems.push(warning(e.start as usize, e.end as usize, format!("{n} is read but never set")));
        }
        self.a.diagnostics.extend(problems);
    }

    fn check_sliders(&mut self, imported: &HashSet<String>) {
        let a = &self.a;
        if a.preprocessed || a.calls.iter().any(|c| c.name == "slider" && c.first.is_none()) {
            return;
        }
        let used: HashSet<&str> = a.evs.iter().map(|e| e.name.as_str()).chain(imported.iter().map(String::as_str)).collect();
        let by_number: HashSet<u32> = a.calls.iter().filter(|c| c.name == "slider").filter_map(|c| c.first).map(|v| v as u32).collect();
        let mut problems = Vec::new();
        for s in &a.sliders {
            let n = format!("slider{}", s.index);
            if used.contains(n.as_str()) || s.var.as_deref().is_some_and(|v| used.contains(v)) || by_number.contains(&s.index) {
                continue;
            }
            problems.push(warning(s.key.0, s.key.1, format!("{n} ({}) is declared but never used", s.name)));
        }
        self.a.diagnostics.extend(problems);
    }

    fn colour(&mut self) {
        let text = self.text;
        let mut toks = Vec::with_capacity(self.lexemes.len());
        let mut words = Vec::new();
        for (l, role) in self.lexemes.iter().zip(&self.roles) {
            let (s, e) = (l.start as usize, l.end as usize);
            let kind = match l.t {
                T::Num => Kind::Number,
                T::Str => Kind::String,
                T::Op(_) => Kind::Operator,
                T::Bad => continue,
                T::Name => {
                    words.push(Word { start: l.start, end: l.end, role: *role });
                    match role {
                        Role::Keyword => Kind::Keyword,
                        Role::Def(_) => Kind::Function,
                        Role::Param(_) => Kind::Parameter,
                        Role::Call(c) => match self.a.reached.get(*c as usize) {
                            Some(Reach::Builtin) if matches!(self.a.calls[*c as usize].name.as_str(), "loop" | "while") => Kind::Keyword,
                            Some(Reach::Builtin) => Kind::Builtin,
                            _ => {
                                let w = &text[s..e];
                                if let Some(dot) = w.rfind('.') {
                                    toks.push(Token { start: l.start, end: (s + dot + 1) as u32, kind: Kind::Namespace });
                                    toks.push(Token { start: (s + dot + 1) as u32, end: l.end, kind: Kind::Function });
                                    continue;
                                }
                                Kind::Function
                            }
                        },
                        Role::Ev(i) => {
                            let ev = &self.a.evs[*i as usize];
                            let n = ev.name.as_str();
                            if self.a.slider_of(n).is_some() {
                                Kind::Slider
                            } else if n == "this" {
                                Kind::Namespace
                            } else if is_builtin_var(n) {
                                Kind::BuiltinVar
                            } else if ev.ns {
                                Kind::Namespace
                            } else {
                                let base = if self.a.scope(ev) == Scope::Local { Kind::Parameter } else { Kind::Variable };
                                if let Some(dot) = text[s..e].rfind('.') {
                                    toks.push(Token { start: l.start, end: (s + dot + 1) as u32, kind: Kind::Namespace });
                                    if s + dot + 1 < e {
                                        toks.push(Token { start: (s + dot + 1) as u32, end: l.end, kind: base });
                                    }
                                    continue;
                                }
                                base
                            }
                        }
                        Role::None => Kind::Variable,
                    }
                }
            };
            toks.push(Token { start: l.start, end: l.end, kind });
        }
        words.sort_by_key(|w| w.start);
        self.a.words = words;
        self.a.tokens.extend(toks);
    }
}

/// The `//` comment lines just above byte `at`'s line, without their slashes.
fn doc_above(text: &str, at: usize) -> String {
    let mut lines = Vec::new();
    let mut end = text[..at].rfind('\n').unwrap_or(0);
    while end > 0 {
        let start = text[..end].rfind('\n').map_or(0, |s| s + 1);
        let line = text[start..end].trim();
        match line.strip_prefix("//") {
            Some(c) => lines.push(c.trim().to_string()),
            None => break,
        }
        if start == 0 {
            break;
        }
        end = start - 1;
    }
    lines.reverse();
    lines.join("\n")
}
