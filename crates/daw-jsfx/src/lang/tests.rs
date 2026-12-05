use super::*;

const EFFECT: &str = "desc:Tone
//tags: filter
slider1:gain_db=0<-24,24,0.1>Gain (dB)
slider2:1<0,2,1{Low,Mid,High}>Band
in_pin:left
in_pin:right
out_pin:left
out_pin:right

@init
// Turns decibels into a factor.
function db(x) local(k) (
  k = 10 ^ (x / 20);
  k;
);
function osc.tick(f) instance(phase) (
  this.phase += f / srate;
  this.phase -= floor(this.phase);
);
gain = 1;

@slider
gain = db(gain_db);
mode = slider2;

@sample
spl0 *= gain;
spl1 = spl1 * gain + sin(osc.phase) * 0;
osc.tick(440);
";

fn kind_of(a: &Analysis, text: &str, needle: &str, nth: usize) -> Option<Kind> {
    let at = text.match_indices(needle).nth(nth).map(|(i, _)| i)?;
    a.tokens.iter().find(|t| t.start as usize == at && t.end as usize == at + needle.len()).map(|t| t.kind)
}

fn messages(a: &Analysis) -> Vec<(Severity, &str)> {
    a.diagnostics.iter().map(|d| (d.severity, d.message.as_str())).collect()
}

/// The diagnostic whose message says `msg`, with the text it covers.
fn find<'a>(a: &'a Analysis, text: &'a str, msg: &str) -> (&'a Diagnostic, &'a str) {
    let d = a.diagnostics.iter().find(|d| d.message.contains(msg)).unwrap_or_else(|| panic!("no '{msg}' in {:?}", messages(a)));
    (d, &text[d.start..d.end])
}

#[test]
fn a_good_effect_reads_cleanly_with_every_kind_coloured() {
    let a = Analysis::new(EFFECT);
    assert!(a.diagnostics.is_empty(), "{:?}", messages(&a));
    let k = |needle, nth| kind_of(&a, EFFECT, needle, nth);
    assert_eq!(k("desc:", 0), Some(Kind::HeaderKey));
    assert_eq!(k("Tone", 0), Some(Kind::HeaderText));
    assert_eq!(k("//tags: filter", 0), Some(Kind::Comment));
    assert_eq!(k("slider1:", 0), Some(Kind::HeaderKey));
    assert_eq!(k("gain_db", 0), Some(Kind::Slider), "the slider's own variable");
    assert_eq!(k("gain_db", 1), Some(Kind::Slider));
    assert_eq!(k("in_pin:", 0), Some(Kind::HeaderKey));
    assert_eq!(k("@init", 0), Some(Kind::Section));
    assert_eq!(k("// Turns decibels into a factor.", 0), Some(Kind::Comment));
    assert_eq!(k("function", 0), Some(Kind::Keyword));
    assert_eq!(k("db", 1), Some(Kind::Function), "its definition");
    assert_eq!(k("x", 0), Some(Kind::Parameter));
    assert_eq!(k("x", 1), Some(Kind::Parameter));
    assert_eq!(k("local", 0), Some(Kind::Keyword));
    let local = EFFECT.find("k = 10").unwrap() as u32;
    assert_eq!(a.tokens.iter().find(|t| t.start == local).map(|t| t.kind), Some(Kind::Parameter), "a local");
    assert_eq!(k("10", 0), Some(Kind::Number));
    assert_eq!(k("^", 0), Some(Kind::Operator));
    assert_eq!(k("srate", 0), Some(Kind::BuiltinVar));
    assert_eq!(k("floor", 0), Some(Kind::Builtin));
    assert_eq!(k("this.", 0), Some(Kind::Namespace));
    assert_eq!(k("gain", 2), Some(Kind::Variable));
    assert_eq!(k("slider2", 1), Some(Kind::Slider));
    assert_eq!(k("spl0", 0), Some(Kind::BuiltinVar));
    assert_eq!(k("osc.", 2), Some(Kind::Namespace));
    assert_eq!(k("tick", 1), Some(Kind::Function), "a namespaced call");
    let mut last = 0;
    for t in &a.tokens {
        assert!(t.start >= last && t.end > t.start, "tokens are sorted and don't overlap: {t:?}");
        last = t.end;
    }
}

#[test]
fn syntax_errors_mark_the_bad_token_and_reading_carries_on() {
    let text = "desc:x\n@init\na = (1 + 2];\nb = 3 c = 4;\nd = 1 + ;\nzz = 1 $q;\n";
    let a = Analysis::new(text);
    let (_, at) = find(&a, text, "expected ')'");
    assert_eq!(at, "]", "the token found in place of the bracket");
    let (_, at) = find(&a, text, "expected ';' before 'c'");
    assert_eq!(at, "c");
    let (_, at) = find(&a, text, "expected a value");
    assert_eq!(at, ";");
    let (_, at) = find(&a, text, "unknown constant");
    assert_eq!(at, "$q");
    assert_eq!(a.errors().count(), 5, "one error each, the stray ']' too: {:?}", messages(&a));
    assert_eq!(kind_of(&a, text, "c = 4", 0).or_else(|| a.tokens.iter().find(|t| t.start as usize == text.find("c = 4").unwrap()).map(|t| t.kind)), Some(Kind::Variable), "statements after a mistake are still read");
    assert_eq!(kind_of(&a, text, "zz", 0), Some(Kind::Variable));

    let text = "desc:x\n@sample\nx = (1 + 2\n";
    let a = Analysis::new(text);
    let (_, at) = find(&a, text, "never closed");
    assert_eq!(at, "(", "an unclosed bracket at the end of a section marks the bracket");

    let text = "desc:x\n@init\ns = \"open\nt = 1;\n";
    let a = Analysis::new(text);
    let (d, at) = find(&a, text, "no closing quote");
    assert_eq!((d.severity, at), (Severity::Error, "\"open"));
}

#[test]
fn calls_are_checked_against_builtins_and_the_effects_own_functions() {
    let text = "desc:x\nslider1:0<0,1>A\n@init\nfunction f(a, b) (a + b);\nx = f(1);\ny = sinn(slider1);\nz = sin(1, 2);\nw = memcpy(0, 1);\nfunction g(n) (g(n));\nq = rand(2) + f(1, x);\n@sample\nr = f(1, 2);\nfunction h() (1);\n@block\nh();\n";
    let a = Analysis::new(text);
    let (d, at) = find(&a, text, "f() takes 2 argument(s), not 1");
    assert_eq!((d.severity, at), (Severity::Error, "f"));
    assert_eq!(find(&a, text, "unknown function sinn()").1, "sinn");
    assert_eq!(find(&a, text, "sin() takes 1 argument(s), not 2").1, "sin");
    assert_eq!(find(&a, text, "memcpy() takes 3 argument(s), not 2").1, "memcpy");
    assert!(find(&a, text, "calls itself").0.start > text.find("function g").unwrap());
    let unknown = a.diagnostics.iter().filter(|d| d.message == "unknown function h()").count();
    assert_eq!(unknown, 1, "a function defined in @sample isn't seen from @block, as the runtime sees it");
    assert_eq!(a.errors().count(), 6, "{:?}", messages(&a));
}

#[test]
fn header_problems_point_at_the_line() {
    let text = "desc:x\nslider1:0<0,1,0.1\nslider2:abc<0,1>Name\nslider3:0<a,b>Name\nslider300:0<0,1>Big\nslider4:5<0,10>Four\nslider4:6<0,10>Again\nnot a header\n@nope\nx = 1;\n@init\ny = slider4;\n";
    let a = Analysis::new(text);
    assert_eq!(find(&a, text, "no closing '>'").1, "<0,1,0.1");
    assert_eq!(find(&a, text, "default value isn't a number").1, "abc");
    assert_eq!(find(&a, text, "a slider's range is").1, "<a,b>");
    assert_eq!(find(&a, text, "slider numbers go from 1 to 256").1, "slider300:");
    let (d, at) = find(&a, text, "declared again");
    assert_eq!((d.severity, at), (Severity::Warning, "slider4:"));
    let (d, at) = find(&a, text, "isn't a header line");
    assert_eq!((d.severity, at), (Severity::Warning, "not a header"));
    let (d, at) = find(&a, text, "unknown section @nope");
    assert_eq!((d.severity, at), (Severity::Error, "@nope"));
    assert_eq!(a.sliders.iter().find(|s| s.index == 4).map(|s| s.name.as_str()), Some("Again"), "the later line wins");
    let no_desc = Analysis::new("@init\nx = 1;\n");
    assert!(no_desc.diagnostics.iter().any(|d| d.message.contains("no desc:")));
}

#[test]
fn warnings_for_unset_variables_and_unused_sliders() {
    let text = "desc:x\nslider1:0<0,1>Used\nslider2:0<0,1>Unused\nslider3:v=0<0,1>By name\nslider4:0<0,1>By number\n@init\nfunction f(a) local(t) (t = a; t + unset_in_f);\nx = slider1 + v + slider(4);\ny = never_set * 2;\nnever_set2[0] = 1;\nmidirecv(ofs, m1, m2, m3);\nz = ofs + m1 + m2 + m3 + f(x) + this_too;\nthis_too = 1;\n";
    let a = Analysis::new(text);
    let warnings: Vec<&str> = a.diagnostics.iter().filter(|d| d.severity == Severity::Warning).map(|d| &text[d.start..d.end]).collect();
    assert_eq!(warnings, ["slider2:", "unset_in_f", "never_set", "never_set2"], "{:?}", messages(&a));
    assert!(find(&a, text, "never_set is read but never set").0.severity == Severity::Warning);
    assert!(find(&a, text, "slider2 (Unused) is declared but never used").0.severity == Severity::Warning);
}

#[test]
fn completion_fits_where_the_caret_is() {
    let labels = |text: &str, at: usize| Analysis::new(text).complete(text, at).items.into_iter().map(|i| i.label).collect::<Vec<_>>();
    let text = "desc:x\nsl";
    let got = labels(text, text.len());
    assert_eq!(got, ["slider1:"], "header keys at the start of a header line");
    let text = "desc:x\nslider1:0<0,1>A\n";
    assert!(labels(text, text.len()).contains(&"slider2:".to_string()), "the next free slider");
    assert!(labels(text, text.len()).contains(&"@init".to_string()));
    let text = "desc:x\n@in";
    assert_eq!(labels(text, text.len()), ["@init"]);
    assert!(labels("desc:x\n@init\nx = 1; // sl", 26).is_empty(), "nothing in a comment");

    let text = "desc:x\nslider1:cutoff=1000<20,20000>Cutoff\n@init\nfunction lowpass(input, freq) local(state) (\n  st\n);\ncurrent = 1;\n@sample\ncu";
    let a = Analysis::new(text);
    let inside = text.find("  st").unwrap() + 4;
    let c = a.complete(text, inside);
    assert_eq!(c.start, inside - 2);
    assert!(c.items.iter().any(|i| i.label == "state" && i.kind == ItemKind::Parameter), "the function's own locals");
    assert!(c.items.iter().any(|i| i.label == "stack_push" && i.kind == ItemKind::Builtin));
    let c = a.complete(text, text.len());
    let got: Vec<&str> = c.items.iter().map(|i| i.label.as_str()).collect();
    assert_eq!(got[..2], ["cutoff", "current"], "sliders then variables first: {got:?}");
    let lp = a.complete(text, text.len() - 2).items.into_iter().find(|i| i.label == "lowpass").expect("the effect's functions");
    assert_eq!((lp.detail.as_str(), lp.insert.as_str()), ("function lowpass(input, freq) local(state)", "lowpass("));
    let s = a.complete(text, text.len() - 2).items.into_iter().find(|i| i.label == "sin").unwrap();
    assert_eq!(s.detail, "sin(angle)");
    assert!(!s.doc.is_empty());
    let spl = Analysis::new("desc:x\n@sample\nspl").complete("desc:x\n@sample\nspl", 18).items;
    assert!(spl.iter().any(|i| i.label == "spl63"), "every channel once typing spl");
}

#[test]
fn hover_and_definition() {
    let a = Analysis::new(EFFECT);
    let at = |needle: &str, nth: usize| EFFECT.match_indices(needle).nth(nth).unwrap().0 + 1;
    let h = a.hover(EFFECT, at("db(gain_db)", 0)).unwrap();
    assert!(h.text.starts_with("function db(x) local(k)") && h.text.contains("Turns decibels into a factor."), "{}", h.text);
    assert_eq!(&EFFECT[h.start..h.end], "db");
    let h = a.hover(EFFECT, at("floor", 0)).unwrap();
    assert!(h.text.starts_with("floor(x)\n"), "{}", h.text);
    let h = a.hover(EFFECT, at("gain_db)", 0)).unwrap();
    assert!(h.text.contains("Gain (dB)") && h.text.contains("-24 to 24"), "{}", h.text);
    let h = a.hover(EFFECT, at("slider2;", 0)).unwrap();
    assert!(h.text.contains("Low, Mid, High (Mid by default)"), "{}", h.text);
    let h = a.hover(EFFECT, at("srate", 0)).unwrap();
    assert!(h.text.contains("sample rate"));
    let h = a.hover(EFFECT, at("@sample", 0)).unwrap();
    assert!(h.text.contains("every sample frame"));
    let h = a.hover(EFFECT, at("desc:", 0)).unwrap();
    assert!(h.text.contains("name"));

    let d = a.definition(at("db(gain_db)", 0)).unwrap();
    assert_eq!((d.path, &EFFECT[d.start..d.end]), (None, "db"));
    assert_eq!(d.start, EFFECT.find("function db").unwrap() + 9);
    let d = a.definition(at("tick(440)", 0)).unwrap();
    assert_eq!(&EFFECT[d.start..d.end], "osc.tick");
    let d = a.definition(at("gain_db)", 0)).unwrap();
    assert_eq!(&EFFECT[d.start..d.end], "slider1:");
    let d = a.definition(at("gain + sin", 0)).unwrap();
    assert_eq!(d.start, EFFECT.find("gain = 1").unwrap(), "a variable goes to where it's first set");

    let names: Vec<(SymbolKind, String)> = a.symbols().into_iter().map(|s| (s.kind, s.name)).collect();
    assert_eq!(names[..4], [(SymbolKind::Slider, "slider1".into()), (SymbolKind::Slider, "slider2".into()), (SymbolKind::Section, "@init".into()), (SymbolKind::Function, "db".into())]);
    assert_eq!(a.signature_at(EFFECT, EFFECT.find("db(gain_db)").unwrap() + 3), Some(("function db(x) local(k)".into(), 0)));
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("daw-jsfx-lang-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn imports_bring_their_functions_and_a_missing_one_is_an_error() {
    let dir = temp_dir("imports");
    std::fs::write(dir.join("lib.jsfx-inc"), "@init\n// Halves a value.\nfunction half(x) (x / 2);\nshared = 1;\n").unwrap();
    let text = "desc:x\nimport lib.jsfx-inc\nimport gone.jsfx-inc\n@init\ny = half(shared) + other();\n";
    let path = dir.join("fx.jsfx");
    std::fs::write(&path, text).unwrap();
    let mut env = Env::new(Some(path.clone()), vec![dir.clone()]);
    let a = Analysis::with_env(text, &mut env);
    assert_eq!(find(&a, text, "can't find the imported file gone.jsfx-inc").1, "gone.jsfx-inc");
    assert!(!a.diagnostics.iter().any(|d| d.message.contains("unknown function")), "a missing import could hold any function: {:?}", messages(&a));
    let at = text.find("half(").unwrap() + 1;
    let d = a.definition(at).unwrap();
    assert_eq!(d.path.as_deref(), Some(dir.join("lib.jsfx-inc").as_path()));
    assert!(a.hover(text, at).unwrap().text.contains("Halves a value.\nFrom lib.jsfx-inc"));
    assert!(a.complete(text, at + 2).items.iter().any(|i| i.label == "half"));
    assert_eq!(kind_of(&a, text, "half", 0), Some(Kind::Function));

    let text = "desc:x\nimport lib.jsfx-inc\n@init\ny = half(shared) + other();\n";
    let a = Analysis::with_env(text, &mut env);
    assert_eq!(messages(&a), [(Severity::Error, "unknown function other()")], "variables set by an import count as set");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_runtime_catches_what_the_checks_miss() {
    let text = "desc:x\n@init\nfunction a() (b());\nfunction b() (a());\nx = a();\n";
    let mut env = Env::new(None, Vec::new());
    let a = Analysis::with_env(text, &mut env);
    let e: Vec<&Diagnostic> = a.errors().collect();
    assert_eq!(e.len(), 1, "{:?}", messages(&a));
    assert!(e[0].message.contains("calls itself"), "{}", e[0].message);
}

#[test]
fn preprocessor_blocks_are_coloured_and_left_out_of_checks() {
    let text = "desc:x\n<? n = 4; ?>\n@init\n<? loop(n, printf(\"v%d = 0;\", i)) ?>\nx = v0;\n";
    let a = Analysis::new(text);
    assert!(a.errors().next().is_none(), "{:?}", messages(&a));
    assert!(!a.diagnostics.iter().any(|d| d.message.contains("never set")));
    assert_eq!(kind_of(&a, text, "<?", 0), Some(Kind::Preprocessor));
    assert_eq!(kind_of(&a, text, "printf", 0), Some(Kind::Builtin));
}

#[test]
fn every_builtin_the_runtime_knows_is_documented_and_no_more() {
    let src = include_str!("../compile.rs");
    let mut names: Vec<&str> = Vec::new();
    let mut from = 0;
    while let Some(q) = src[from..].find('"') {
        let open = from + q + 1;
        let Some(len) = src[open..].find('"') else { break };
        let name = &src[open..open + len];
        from = open + len + 1;
        let after = src[from..].trim_start();
        let before = src[..open - 1].trim_end();
        let arm = (after.starts_with('|') || after.starts_with("=>")) && (before.ends_with('|') || before.ends_with('{') || before.ends_with(','));
        if arm && !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            names.push(name);
        }
    }
    assert!(names.len() > 80, "found the runtime's tables: {}", names.len());
    for n in &names {
        if crate::compile::SPECIAL.contains(n) {
            continue;
        }
        assert!(builtin(n).is_some(), "{n} has no documentation");
    }
    for b in FUNCTIONS {
        let known = names.contains(&b.name) || b.name.starts_with("gfx_") || matches!(b.name, "loop" | "while" | "spl" | "slider");
        assert!(known, "{} is documented but the runtime doesn't know it", b.name);
        assert!(!b.doc.is_empty() && b.most.is_none_or(|m| m >= b.least));
    }
    for s in crate::compile::SPECIAL {
        assert!(is_builtin_var(s), "{s} has no documentation");
    }
}

#[test]
fn a_long_file_reads_quickly() {
    let mut text = String::from("desc:big\nslider1:0<0,1>A\n@init\n");
    for i in 0..400 {
        text.push_str(&format!("function f{i}(a, b) local(t) (\n  t = a * b + slider1;\n  t > 1 ? t = 1 : t < -1 ? t = -1;\n  t;\n);\n"));
    }
    text.push_str("@sample\n");
    for i in 0..400 {
        text.push_str(&format!("spl0 = f{i}(spl0, {i}) + sin(spl1 * $pi);\n"));
    }
    assert!(text.lines().count() > 2000);
    let started = std::time::Instant::now();
    let a = Analysis::new(&text);
    let took = started.elapsed();
    assert!(a.errors().next().is_none(), "{:?}", messages(&a));
    let limit = if cfg!(debug_assertions) { 600 } else { 30 };
    assert!(took.as_millis() < limit, "{} lines took {took:?}", text.lines().count());
    let c = a.complete(&text, text.len());
    assert!(c.items.len() > 400);
}

#[test]
fn lines_turn_offsets_into_lines() {
    let l = Lines::new("ab\ncd\n\nef");
    assert_eq!((l.line(0), l.line(2), l.line(3), l.line(6), l.line(7), l.line(9)), (0, 0, 1, 2, 3, 3));
    assert_eq!((l.start(1), l.start(3), l.count()), (3, 7, 4));
}


