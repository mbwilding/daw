use crate::lex::{Tok, lex};
use crate::parse::{Ast, Bin, parse};
use crate::{Instance, MidiEvent, Program, Transport};
use std::sync::Arc;

fn program(text: &str) -> Arc<Program> {
    Arc::new(Program::compile(text, None, &[]).unwrap_or_else(|e| panic!("{e}\n{text}")))
}

fn started(text: &str) -> Instance {
    let mut i = Instance::new(program(text), 48000.0);
    i.start(None);
    i
}

/// Run `code` in `@init` and give what `result` holds after.
fn eval(code: &str) -> f64 {
    started(&format!("desc:test\n@init\nresult = ({code});\n")).var("result").unwrap()
}

fn tokens(src: &str) -> Vec<Tok> {
    lex(src, 1).unwrap().into_iter().map(|t| t.tok).collect()
}

fn num(src: &str) -> f64 {
    match tokens(src).as_slice() {
        [Tok::Num(n)] => *n,
        t => panic!("{src}: {t:?}"),
    }
}

#[test]
fn numbers_in_every_form() {
    assert_eq!(num("42"), 42.0);
    assert_eq!(num(".5"), 0.5);
    assert_eq!(num("1."), 1.0);
    assert_eq!(num("1e3"), 1000.0);
    assert_eq!(num("2.5e-1"), 0.25);
    assert_eq!(num("$x1F"), 31.0);
    assert_eq!(num("$XfF"), 255.0);
    assert_eq!(num("0x90"), 144.0);
    assert_eq!(num("$~8"), 255.0);
    assert_eq!(num("$~16"), 65535.0);
    assert_eq!(num("$'A'"), 65.0);
    assert_eq!(num("'ab'"), (0x61 * 256 + 0x62) as f64);
    assert_eq!(num("$pi"), std::f64::consts::PI);
    assert_eq!(num("$PI"), std::f64::consts::PI);
    assert_eq!(num("$e"), std::f64::consts::E);
    assert!((num("$phi") - (1.0 + 5f64.sqrt()) / 2.0).abs() < 1e-12);
}

#[test]
fn names_operators_strings_and_comments() {
    assert_eq!(
        tokens("Foo.Bar += #str; // gone\n/* also\ngone */ x!==y ~= \"a\\\"b\""),
        vec![
            Tok::Name("foo.bar".into()),
            Tok::Op("+="),
            Tok::Name("#str".into()),
            Tok::Op(";"),
            Tok::Name("x".into()),
            Tok::Op("!=="),
            Tok::Name("y".into()),
            Tok::Op("~="),
            Tok::Str("a\"b".into()),
        ]
    );
    let lines: Vec<u32> = lex("a\n/*\n*/b\nc", 10).unwrap().iter().map(|t| t.line).collect();
    assert_eq!(lines, [10, 12, 13]);
    assert!(lex("x = \"open", 1).is_err());
}

fn tree(src: &str) -> Ast {
    parse(&lex(src, 1).unwrap()).unwrap()
}

fn name(n: &str) -> Box<Ast> {
    Box::new(Ast::Name(n.into()))
}

#[test]
fn precedence_is_eel2s() {
    assert_eq!(tree("a + b * c"), Ast::Bin(Bin::Add, name("a"), Box::new(Ast::Bin(Bin::Mul, name("b"), name("c")))));
    assert_eq!(tree("a * b % c"), Ast::Bin(Bin::Mul, name("a"), Box::new(Ast::Bin(Bin::Mod, name("b"), name("c")))), "% binds tighter than *");
    assert_eq!(tree("a | b + c"), Ast::Bin(Bin::Or, name("a"), Box::new(Ast::Bin(Bin::Add, name("b"), name("c")))));
    assert_eq!(tree("-a ^ b"), Ast::Bin(Bin::Pow, Box::new(Ast::Neg(name("a"))), name("b")), "unary minus binds tighter than ^");
    assert_eq!(tree("a = b = c"), Ast::Assign(None, name("a"), Box::new(Ast::Assign(None, name("b"), name("c")))));
    assert_eq!(
        tree("c ? x = 1 : y = 2"),
        Ast::Cond(name("c"), Box::new(Ast::Assign(None, name("x"), Box::new(Ast::Num(1.0)))), Some(Box::new(Ast::Assign(None, name("y"), Box::new(Ast::Num(2.0)))))),
        "branches take assignments"
    );
    assert_eq!(tree("a && b || c"), Ast::OrElse(Box::new(Ast::AndAlso(name("a"), name("b"))), name("c")), "&& and || go left to right");
    assert_eq!(tree("x[i][j]"), Ast::Index(Box::new(Ast::Index(name("x"), Some(name("i")))), Some(name("j"))));
    assert_eq!(tree("x[]"), Ast::Index(name("x"), None));
}

#[test]
fn statements_blocks_and_functions() {
    let at = |line: u32, n: &str| Ast::At(line, name(n));
    assert_eq!(tree("a;\nb;"), Ast::Seq(vec![at(1, "a"), at(2, "b")]));
    assert_eq!(tree("loop(2, a; b)"), Ast::Call("loop".into(), vec![Ast::Num(2.0), Ast::Seq(vec![at(1, "a"), at(1, "b")])]));
    assert_eq!(tree("while (a) (b)"), Ast::Call("while".into(), vec![Ast::Name("a".into()), Ast::Name("b".into())]));
    let Ast::Seq(items) = tree("function f(a b, ns*) local(x) instance(y z) (x = a; y = b); f(1, 2, q)") else { panic!() };
    let Ast::Function(f) = &items[0] else { panic!() };
    assert_eq!(f.name, "f");
    assert_eq!(f.params, [("a".into(), false), ("b".into(), false), ("ns".into(), true)]);
    assert_eq!(f.locals, ["x"]);
    assert_eq!(f.instance, ["y", "z"]);
    let e = parse(&lex("a = (b +\n;", 1).unwrap()).unwrap_err();
    assert_eq!(e.line, 2);
}

#[test]
fn arithmetic_and_bit_operators() {
    assert_eq!(eval("2 + 3 * 4"), 14.0);
    assert_eq!(eval("2 ^ 10"), 1024.0);
    assert_eq!(eval("-2 ^ 2"), 4.0);
    assert_eq!(eval("7 % 3 * 2"), 2.0);
    assert_eq!(eval("-7 % 3"), 1.0, "% works on absolute values");
    assert_eq!(eval("5 % 0"), 0.0);
    assert_eq!(eval("1 << 2 * 2"), 8.0, "<< binds tighter than *");
    assert_eq!(eval("-16 >> 2"), -4.0, ">> keeps the sign");
    assert_eq!(eval("1 + 2 | 4"), 7.0);
    assert_eq!(eval("12 & 10"), 8.0);
    assert_eq!(eval("12 ~ 10"), 6.0, "~ is xor");
    assert_eq!(eval("x = 5; x ~= 1; x"), 4.0);
    assert_eq!(eval("x = 3; x ^= 2; x"), 9.0);
    assert_eq!(eval("x = 7; x %= 4; x"), 3.0);
    assert_eq!(eval("x = 1; x |= 6; x &= 3; x"), 3.0);
    assert_eq!(eval("x = 10; x -= 2; x *= 3; x /= 4; x"), 6.0);
    assert_eq!(eval("1 / 0"), f64::INFINITY);
}

#[test]
fn comparisons_have_reapers_tolerance() {
    assert_eq!(eval("1 == 1.000001"), 1.0);
    assert_eq!(eval("1 == 1.0001"), 0.0);
    assert_eq!(eval("1 != 1.000001"), 0.0);
    assert_eq!(eval("1 != 1.0001"), 1.0);
    assert_eq!(eval("1 === 1.000001"), 0.0);
    assert_eq!(eval("1 !== 1.000001"), 1.0);
    assert_eq!(eval("2 < 3") + eval("3 <= 3") + eval("4 > 3") + eval("3 >= 4"), 3.0);
    assert_eq!(eval("!0.000001"), 1.0, "values within the tolerance of zero are false");
    assert_eq!(eval("!0.5"), 0.0);
}

#[test]
fn logic_and_conditionals() {
    assert_eq!(eval("x = 0; 0 && (x = 1); x"), 0.0, "&& stops early");
    assert_eq!(eval("x = 0; 1 || (x = 1); x"), 0.0, "|| stops early");
    assert_eq!(eval("2 && 3"), 1.0);
    assert_eq!(eval("1 ? 2 : 3"), 2.0);
    assert_eq!(eval("0 ? 2 : 3"), 3.0);
    assert_eq!(eval("0 ? 2"), 0.0);
    assert_eq!(eval("0.000001 ? 2"), 0.000001, "with no else a false condition gives itself");
    assert_eq!(eval("1 ? 2"), 2.0);
    assert_eq!(eval("a = 3; a < 5 ? b = 1 : c = 2; b + c"), 1.0);
    assert_eq!(eval("a = 9; (a < 5 ? b : c) = 8; c"), 8.0, "a conditional can be assigned to");
    assert_eq!(eval("x = 2; x == 1 ? 10 : x == 2 ? 20 : 30"), 20.0);
}

#[test]
fn memory_rounds_its_index_and_stays_in_bounds() {
    assert_eq!(eval("buf[0.999999] = 3; buf[1]"), 3.0, "the index gets 0.00001 added before truncating");
    assert_eq!(eval("buf[1.5] = 4; buf[1]"), 4.0);
    assert_eq!(eval("b = 100; b[5] = 7; 105[0]"), 7.0, "x[i] is the slot at x + i");
    assert_eq!(eval("b = 100; b[] = 2; mem = 100; mem[]"), 2.0);
    assert_eq!(eval("x[-1] = 5; x[-1]"), 0.0);
    assert_eq!(eval("x[100000000] = 5; x[100000000]"), 0.0);
    assert_eq!(eval("x = 10; x[0] = 1; x[1] = 2; x[2] = 3; memcpy(20, 10, 3); 20[2]"), 3.0);
    assert_eq!(eval("memset(30, 9, 4); 30[3] + 30[4]"), 9.0);
    assert_eq!(eval("mem_set_values(40, 1, 2, 3); mem_get_values(40, a, b, c); a + b * 10 + c * 100"), 321.0);
    assert_eq!(eval("mem_set_values(50, 1, 2, 3); mem_multiply_sum(50, 50, 3)"), 14.0);
    assert_eq!(eval("mem_set_values(60, 1, 2, 3); mem_insert_shuffle(60, 3, 9) * 10 + 60[0]"), 39.0);
    assert_eq!(eval("__memtop()"), crate::MEMORY as f64);
    assert_eq!(eval("freembuf(5)"), 5.0);
}

#[test]
fn loops_and_whiles() {
    assert_eq!(eval("i = 0; loop(10, i += 1); i"), 10.0);
    assert_eq!(eval("i = 0; loop(0, i += 1); loop(-3, i += 1); i"), 0.0);
    assert_eq!(eval("i = 0; loop(0.3 * 10, i += 1); i"), 3.0);
    assert_eq!(eval("i = 0; while (i < 5) (i += 1); i"), 5.0);
    assert_eq!(eval("i = 0; while (i += 1; i < 7); i"), 7.0);
    assert_eq!(eval("i = 0; while (1) (i += 1); i"), (1 << 20) as f64, "loops stop after about a million rounds");
    assert_eq!(eval("i = 0; s = 0; loop(4, j = 0; loop(3, s += 1; j += 1); i += 1); s"), 12.0);
}

#[test]
fn builtins() {
    let close = |a: f64, b: f64| assert!((a - b).abs() < 1e-9, "{a} vs {b}");
    close(eval("sin($pi / 2)"), 1.0);
    close(eval("cos(0) + tan(0)"), 1.0);
    close(eval("atan2(1, 1)"), std::f64::consts::FRAC_PI_4);
    close(eval("sqr(3) + sqrt(16) + pow(2, 3)"), 21.0);
    close(eval("sqrt(-4)"), 2.0);
    close(eval("exp(0) + log(exp(2)) + log10(1000)"), 6.0);
    close(eval("abs(-3) + min(4, 2) + max(4, 2) + sign(-9)"), 8.0);
    close(eval("floor(2.7) + ceil(2.1)"), 5.0);
    close(eval("invsqrt(4)"), 0.5);
    close(eval("asin(1) + acos(1) + atan(0)"), std::f64::consts::FRAC_PI_2);
    let r = eval("rand(10)");
    assert!((0.0..10.0).contains(&r));
    assert_eq!(eval("stack_push(4); stack_push(5); stack_pop(a); stack_pop(b); a * 10 + b"), 54.0);
    assert_eq!(eval("stack_push(1); stack_push(2); stack_peek(1)"), 1.0);
    assert_eq!(eval("x = 7; atomic_add(x, 2)"), 9.0);
    assert_eq!(eval("spl(1) = 0.25; spl1"), 0.25);
    assert_eq!(eval("slider(3) = 4; slider3"), 4.0);
    assert_eq!(eval("slider3 = 6; slider(3)"), 6.0);
    assert_eq!(eval("srate"), 48000.0);
    assert_eq!(eval("num_ch"), 2.0);
}

#[test]
fn functions_locals_and_namespaces() {
    let with = |defs: &str, code: &str| started(&format!("desc:test
@init
{defs}
result = ({code});
")).var("result").unwrap();
    assert_eq!(with("function twice(x) (x * 2);", "twice(4) + twice(1)"), 10.0);
    assert_eq!(with("function add(a, b) (a + b);", "add(add(1, 2), add(3, 4))"), 10.0);
    assert_eq!(with("function f(a b) (a - b); function g(x) (x + 1);", "f(1, g(5))"), -5.0);
    assert_eq!(with("function f(a b) (a - b);", "f(1, f(9, 3))"), -5.0, "arguments are all worked out before any is set");
    assert_eq!(with("x = 5; function f() local(x) (x = 3);", "f(); x"), 5.0, "locals don't touch globals");
    assert_eq!(with("function count() local(n) (n += 1);", "count(); count(); count()"), 3.0, "locals keep their values between calls");
    let i = started(
        "desc:t\n@init\n\
         function inc() instance(n) (n += 1);\n\
         a.inc(); a.inc(); b.inc(); inc();\n\
         function set_par(v) (this..x = v);\n\
         p.q.set_par(7); p.set_par(8);\n\
         function both(s*, t*) (s.v + t.v);\n\
         one.v = 2; two.v = 3; sum = both(one, two);\n\
         function bump() instance(n) (this.inc(); n);\n\
         c.n = 10; got = c.bump();\n\
         function outer() instance(inner) (inner.inc());\n\
         d.outer();\n",
    );
    assert_eq!(i.var("a.n"), Some(2.0));
    assert_eq!(i.var("b.n"), Some(1.0));
    assert_eq!(i.var("inc.n"), Some(1.0), "a call with no namespace uses the function's own");
    assert_eq!(i.var("p.x"), Some(7.0), "this.. goes up one namespace");
    assert_eq!(i.var("x"), Some(8.0));
    assert_eq!(i.var("sum"), Some(5.0), "a starred parameter takes a namespace");
    assert_eq!(i.var("got"), Some(11.0), "this.f() passes the namespace on");
    assert_eq!(i.var("d.inner.n"), Some(1.0), "an instance variable can be a namespace");
    let e = Program::compile("desc:t\n@init\nfunction f(x) (f(x));\nf(1);\n", None, &[]).err().unwrap();
    assert!(e.msg.contains("itself"), "{e}");
    let e = Program::compile("desc:t\n\n@init\nx = 1;\nnope(2);\n", None, &[]).err().unwrap();
    assert!(e.msg.contains("nope"), "{e}");
    assert_eq!(e.line, 5);
}

#[test]
fn functions_from_init_reach_other_sections_but_not_back() {
    let mut i = started("desc:t\n@init\nfunction half(x) (x / 2);\n@block\nb = half(8);\n@sample\nfunction local_only(x) (x);\ns = half(local_only(4));\n");
    let (a, mut l, mut r) = ([0.0f32; 4], [0.0f32; 4], [0.0f32; 4]);
    i.process([&a, &a], [&mut l, &mut r], &[], &Transport::default());
    assert_eq!(i.var("b"), Some(4.0));
    assert_eq!(i.var("s"), Some(2.0));
    assert!(Program::compile("desc:t\n@sample\nfunction g() (1);\n@block\nx = g();\n", None, &[]).is_err());
}

#[test]
fn strings() {
    let i = started(
        "desc:t\n@init\n#s = \"abc\"; n = strlen(#s);\n\
         sprintf(#t, \"%d-%.2f-%s-%x-%5.1f|%-3d|%03d\", 5, 1.5, #s, 255, 2.25, 7, 7);\n\
         same = strcmp(#t, \"5-1.50-abc-ff-  2.3|7  |007\");\n\
         strcpy(#u, \"Hi\"); strcat(#u, \" there\"); c = str_getchar(#u, 1);\n\
         sprintf(#g, \"%g %g %g\", 0.5, 100000, 1e-7);\n\
         sprintf(0, \"%c%c\", 'a', 'b');\n",
    );
    assert_eq!(i.var("n"), Some(3.0));
    assert_eq!(i.var("same"), Some(0.0));
    assert_eq!(i.var("c"), Some(b'i' as f64));
    let g = i.program().slot("#g").map(|_| ());
    assert!(g.is_none(), "named strings aren't variables");
    let lit = |code: &str| {
        let mut j = started(&format!("desc:t\n@init\n{code}\nh = #out;\n"));
        let h = j.var("h").unwrap();
        j.set_var("unused", 0.0);
        j.string(h)
    };
    assert_eq!(lit("sprintf(#out, \"%g %g %g\", 0.5, 100000, 1e-7);"), "0.5 100000 1e-07");
    assert_eq!(lit("strcpy(#out, \"Hi\"); strcat(#out, \" there\");"), "Hi there");
    assert_eq!(lit("strcpy_substr(#out, \"abcdef\", 2, 3);"), "cde");
    assert_eq!(lit("sprintf(#out, \"%e\", 12345.678);"), "1.234568e+04");
}

#[test]
fn globals_and_gmem_are_shared_between_instances() {
    let text = "desc:t\noptions:gmem=jsfx_test_share\n@init\n_global.jsfx_test_x += 1; gmem[5] += 2; v = gmem[5]; g = _global.jsfx_test_x;\n";
    let p = program(text);
    let mut a = Instance::new(p.clone(), 48000.0);
    let mut b = Instance::new(p, 48000.0);
    a.start(None);
    b.start(None);
    assert_eq!(b.var("v"), Some(4.0));
    assert_eq!(b.var("g"), Some(2.0));
}

#[test]
fn sliders_in_every_form() {
    let p = program(
        "desc:Sliders\n\
         slider1:0<-60,12,0.1>Gain (dB)\n\
         slider2:mode=1<0,2,1{Low,Mid,High}>Mode\n\
         slider3:0.5<0,1>-Hidden\n\
         slider5:/amp_models:none:Model\n\
         slider6:cfg=0<0,3,1{off,yellow,red,yellow + red>-Alerts\n\
         slider7:2<0,10,1:log=5>Shaped\n\
         slider8:4>Bare\n\
         in_pin:left input\nin_pin:right input\nout_pin:left output\n\
         options:no_meter gmem=shared maxmem=65536\n\
         filename:0,a.wav\n\
         @slider\nlevel = mode;\n",
    );
    let s = &p.header.sliders;
    assert_eq!((s[0].index, s[0].default, s[0].min, s[0].max, s[0].step, s[0].name.as_str(), s[0].hidden), (1, 0.0, -60.0, 12.0, 0.1, "Gain (dB)", false));
    assert_eq!((s[1].var.as_deref(), s[1].default, s[1].options.as_slice()), (Some("mode"), 1.0, &["Low".to_string(), "Mid".into(), "High".into()][..]));
    assert_eq!((s[2].min, s[2].max, s[2].step, s[2].hidden, s[2].name.as_str()), (0.0, 1.0, 0.0, true, "Hidden"));
    assert_eq!((s[3].index, s[3].folder.as_deref(), s[3].options.as_slice(), s[3].name.as_str()), (5, Some("amp_models"), &["none".to_string()][..], "Model"));
    assert_eq!((s[4].options.len(), s[4].options[3].as_str(), s[4].name.as_str(), s[4].hidden), (4, "yellow + red", "Alerts", true), "a list missing its closing brace still reads");
    assert_eq!((s[5].min, s[5].max, s[5].step), (0.0, 10.0, 1.0), "a shape after the step is passed over");
    assert_eq!((s[6].default, s[6].name.as_str()), (4.0, "Bare"));
    assert_eq!(p.header.in_pins.len(), 2);
    assert_eq!(p.header.out_pins.len(), 1);
    assert_eq!(p.header.options.gmem.as_deref(), Some("shared"));
    assert_eq!(p.header.options.maxmem, Some(65536));
    assert!(p.header.options.no_meter);
    assert_eq!(p.header.filenames, [(0, "a.wav".to_string())]);
    let mut i = Instance::new(p, 44100.0);
    i.start(None);
    assert_eq!(i.var("level"), Some(1.0), "a slider's own name is its variable");
    i.set_slider(2, 2.0);
    assert_eq!(i.var("mode"), Some(2.0));
}

#[test]
fn the_preprocessor_writes_code() {
    let p = program("desc:pre\n<? n = 3; loop(i = 1; n, printf(\"slider%d:0<0,1>Volume %d\\n\", i, i); i += 1); ?>\n@init\nx = <? printf(\"%d\", n * 2); ?>;\n");
    assert_eq!(p.header.sliders.len(), 3);
    assert_eq!(p.header.sliders[2].name, "Volume 3");
    let mut i = Instance::new(p, 48000.0);
    i.start(None);
    assert_eq!(i.var("x"), Some(6.0));
}

#[test]
fn imports_come_from_beside_the_file_or_the_root() {
    let dir = daw_core::scratch::path("daw-jsfx-import");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("lib")).unwrap();
    std::fs::create_dir_all(dir.join("fx")).unwrap();
    std::fs::write(dir.join("lib/tools.jsfx-inc"), "@init\nfunction triple(x) (x * 3);\nfrom_lib = 1;\n").unwrap();
    std::fs::write(dir.join("fx/near.jsfx-inc"), "import tools.jsfx-inc\n@init\nfunction add1(x) (x + 1);\n").unwrap();
    std::fs::write(dir.join("fx/effect"), "desc:Imports\nimport near.jsfx-inc\nimport lib/tools.jsfx-inc\n@init\ny = add1(triple(2));\n").unwrap();
    let p = Program::load(&dir.join("fx/effect"), std::slice::from_ref(&dir)).unwrap();
    let mut i = Instance::new(Arc::new(p), 48000.0);
    i.start(None);
    assert_eq!(i.var("y"), Some(7.0));
    assert_eq!(i.var("from_lib"), Some(1.0));
    assert!(Program::compile("desc:x\nimport missing.jsfx-inc\n", None, &[]).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

fn block(i: &mut Instance, l: &[f32], r: &[f32], midi: &[MidiEvent]) -> (Vec<f32>, Vec<f32>) {
    let (mut ol, mut or) = (vec![0.0; l.len()], vec![0.0; r.len()]);
    i.process([l, r], [&mut ol, &mut or], midi, &Transport::default());
    (ol, or)
}

#[test]
fn a_gain_with_a_slider() {
    let mut i = started("desc:Gain\nslider1:0<-60,12,0.1>Gain (dB)\n@slider\ng = 10 ^ (slider1 / 20);\n@sample\nspl0 *= g;\nspl1 *= g;\n");
    let (l, r) = block(&mut i, &[1.0, -0.5], &[0.25, 0.0], &[]);
    assert_eq!(l, [1.0, -0.5]);
    assert_eq!(r[0], 0.25);
    assert!(r[1] > 0.0 && r[1] < 1e-20, "silence is lifted a hair off zero, as REAPER does");
    i.set_slider(1, -20.0);
    let (l, _) = block(&mut i, &[1.0, 0.5], &[0.0, 0.0], &[]);
    assert!((l[0] - 0.1).abs() < 1e-6 && (l[1] - 0.05).abs() < 1e-6, "{l:?}");
}

#[test]
fn a_one_pole_filter_matches_its_formula() {
    let mut i = started("desc:LP\nslider1:1000<20,20000,1>Cutoff\n@slider\na = exp(-2 * $pi * slider1 / srate);\n@sample\ny0 = spl0 * (1 - a) + y0 * a;\nspl0 = y0;\nspl1 = y0;\n");
    let input: Vec<f32> = (0..64).map(|n| if n % 16 < 8 { 1.0 } else { -1.0 }).collect();
    let (l, r) = block(&mut i, &input, &input, &[]);
    let a = (-2.0 * std::f64::consts::PI * 1000.0 / 48000.0f64).exp();
    let mut y = 0.0f64;
    for (n, x) in input.iter().enumerate() {
        y = *x as f64 * (1.0 - a) + y * a;
        assert!((l[n] as f64 - y).abs() < 1e-6);
        assert_eq!(l[n], r[n]);
    }
}

#[test]
fn a_midi_transposer_moves_notes_and_passes_the_rest() {
    let mut i = started(
        "desc:Transpose\nslider1:12<-24,24,1>Semitones\n@block\n\
         while (midirecv(ofs, m1, m2, m3)) (\n\
           s = m1 & $xF0;\n\
           (s == $x90 || s == $x80) ? m2 = max(0, min(127, m2 + slider1));\n\
           midisend(ofs, m1, m2, m3);\n\
         );\n",
    );
    let midi = [MidiEvent { frame: 3, data: [0x90, 60, 100] }, MidiEvent { frame: 5, data: [0xB0, 7, 64] }, MidiEvent { frame: 9, data: [0x80, 60, 0] }];
    block(&mut i, &[0.0; 16], &[0.0; 16], &midi);
    assert_eq!(i.midi_out(), [MidiEvent { frame: 3, data: [0x90, 72, 100] }, MidiEvent { frame: 5, data: [0xB0, 7, 64] }, MidiEvent { frame: 9, data: [0x80, 72, 0] }]);
    let mut quiet = started("desc:Untouched\n@sample\nspl0 = spl0;\n");
    block(&mut quiet, &[0.0; 16], &[0.0; 16], &midi);
    assert_eq!(quiet.midi_out(), midi, "MIDI the code never reads passes through");
    let mut old = started("desc:Old\n@block\nwhile (midirecv(o, a, bc)) (midisend(o + 1, a, bc + 1));\n");
    block(&mut old, &[0.0; 16], &[0.0; 16], &midi[..1]);
    assert_eq!(old.midi_out(), [MidiEvent { frame: 4, data: [0x90, 61, 100] }], "the three argument forms pack the data bytes");
}

#[test]
fn slider_changes_inside_a_block_land_on_their_frame() {
    let mut i = started(
        "desc:Steps\nslider1:1<0,2,0.01>Level\n@slider\ng = slider1;\n@block\nblocks += 1; sizes += samplesblock;\n\
         while (midirecv(o, a, b, c)) (midisend(o, a, b, c); seen = o;);\n@sample\nspl0 = g;\nspl1 = play_position;\n",
    );
    let (mut l, mut r) = (vec![0.0f32; 32], vec![0.0f32; 32]);
    let midi = [MidiEvent { frame: 4, data: [0x90, 60, 100] }, MidiEvent { frame: 20, data: [0x80, 60, 0] }];
    let t = Transport { playing: true, seconds: 1.0, ..Transport::default() };
    i.process_timed(&[&[0.0; 32], &[0.0; 32]], &mut [&mut l, &mut r], &midi, &t, [(10, 1, 0.5), (24, 1, 2.0)].into_iter());
    assert!(l[..10].iter().all(|&x| x == 1.0) && l[10..24].iter().all(|&x| x == 0.5) && l[24..].iter().all(|&x| x == 2.0), "{l:?}");
    assert_eq!((i.var("blocks"), i.var("sizes")), (Some(3.0), Some(32.0)), "@block runs once a piece");
    assert_eq!(i.var("seen"), Some(10.0), "a piece's MIDI is read from where it starts");
    assert_eq!(i.midi_out(), midi, "and sent back at the block's frames");
    assert!((r[24] as f64 - (1.0 + 24.0 / 48000.0)).abs() < 1e-6, "each piece's play position is where it starts");
    assert_eq!(i.slider(1), 2.0);
}

#[test]
fn sysex_goes_in_and_out_whole() {
    let mut i = started(
        "desc:SysEx\n@block\n\
         while ((n = midirecv_buf(o, 100, 256)) > 0) (\n\
           100[0] == 0xF0 ? (len = n; last = 100[n - 1]; maker = 100[1]) : midisend_buf(o, 100, n);\n\
         );\n\
         200[0] = 0x41; 200[1] = 0x10; 200[2] = 0x42;\n\
         midisend_buf(3, 200, 3);\n\
         midisyx(4, 200, 2);\n\
         300[0] = 0xF0; 300[1] = 0x7E; 300[2] = 0xF7;\n\
         midisend_buf(5, 300, 3);\n",
    );
    i.give_sysex(&[0xF0, 0x43, 0x10, 0x4C, 0xF7]);
    block(&mut i, &[0.0; 16], &[0.0; 16], &[MidiEvent::sysex(1, 0), MidiEvent { frame: 2, data: [0x90, 60, 100] }]);
    assert_eq!((i.var("len"), i.var("last"), i.var("maker")), (Some(5.0), Some(247.0), Some(67.0)), "midirecv_buf takes a SysEx message whole, F0 to F7");
    let out = i.midi_out().to_vec();
    assert_eq!(out[0], MidiEvent { frame: 2, data: [0x90, 60, 100] });
    let bytes: Vec<&[u8]> = out[1..].iter().map(|e| crate::sysex_at(i.sysex_out(), e.sysex_start().unwrap())).collect();
    assert_eq!(bytes, [&[0xF0, 0x41, 0x10, 0x42, 0xF7][..], &[0xF0, 0x41, 0x10, 0xF7], &[0xF0, 0x7E, 0xF7]], "F0 and F7 are added where the payload lacks them");
    assert_eq!(out[1..].iter().map(|e| e.frame).collect::<Vec<_>>(), [3, 4, 5]);

    let mut pass = started("desc:Notes\n@block\nwhile (midirecv(o, a, b, c)) (midisend(o, a, b + 1, c));\n");
    pass.give_sysex(&[0xF0, 0x01, 0xF7]);
    block(&mut pass, &[0.0; 16], &[0.0; 16], &[MidiEvent::sysex(1, 0), MidiEvent { frame: 2, data: [0x90, 60, 100] }]);
    let out = pass.midi_out();
    assert_eq!(out[1], MidiEvent { frame: 2, data: [0x90, 61, 100] }, "midirecv skips SysEx");
    assert_eq!(crate::sysex_at(pass.sysex_out(), out[0].sysex_start().unwrap()), [0xF0, 0x01, 0xF7], "and passes it on");
}

#[test]
fn instance_variables_keep_each_filter_apart() {
    let mut i = started(
        "desc:Two smoothers\n@init\n\
         function smooth(x c) instance(y) (y += (x - y) * c);\n\
         @sample\n\
         spl0 = left.smooth(spl0, 0.5);\n\
         spl1 = right.smooth(spl1, 0.25);\n",
    );
    let (l, r) = block(&mut i, &[1.0, 1.0, 1.0], &[1.0, 1.0, 1.0], &[]);
    assert_eq!(l, [0.5, 0.75, 0.875]);
    assert_eq!(r, [0.25, 0.4375, 0.578125]);
    assert_eq!(i.var("left.y"), Some(0.875));
}

#[test]
fn ffts_find_a_sine_and_come_back() {
    let i = started(
        "desc:FFT\n@init\n\
         n = 64; buf = 0; i = 0;\n\
         loop(n, buf[2 * i] = cos(2 * $pi * 5 * i / n); buf[2 * i + 1] = 0; i += 1);\n\
         fft(buf, n); memcpy(5000, buf, 2 * n); fft_permute(buf, n);\n\
         peak = buf[10]; other = buf[14];\n\
         fft_ipermute(buf, n); ifft(buf, n);\n\
         back = buf[2] / n; want = cos(2 * $pi * 5 / n);\n\
         r = 1000; i = 0;\n\
         loop(n, r[i] = sin(i * 0.3) + 0.5; i += 1);\n\
         memcpy(2000, r, n);\n\
         fft_real(r, n);\n\
         dc = r[0];\n\
         ifft_real(r, n);\n\
         err = 0; i = 0; loop(n, err = max(err, abs(r[i] / (2 * n) - 2000[i])); i += 1);\n\
         a = 3000; b = 4000; memset(a, 0, 128); memset(b, 0, 128);\n\
         a[0] = 1; a[2] = 2; b[0] = 1; b[2] = 1;\n\
         fft(a, 32); fft(b, 32); convolve_c(a, b, 32); ifft(a, 32);\n\
         c0 = a[0] / 32; c1 = a[2] / 32; c2 = a[4] / 32;\n",
    );
    let v = |n: &str| i.var(n).unwrap();
    assert!((v("peak") - 32.0).abs() < 1e-9, "bin 5's real part holds half the sine: {}", v("peak"));
    assert!(v("other").abs() < 1e-9);
    let at = 5000 + 2 * crate::fft::tables().permute(64, 5);
    assert!((i.memory()[at] - 32.0).abs() < 1e-9 && at != 5010, "before fft_permute, bin 5 is where WDL puts it");
    assert!((v("back") - v("want")).abs() < 1e-12);
    let dc: f64 = 2.0 * (0..64).map(|n| (n as f64 * 0.3).sin() + 0.5).sum::<f64>();
    assert!((v("dc") - dc).abs() < 1e-9, "{} vs {dc}", v("dc"));
    assert!(v("err") < 1e-12, "{}", v("err"));
    assert!((v("c0") - 1.0).abs() < 1e-12 && (v("c1") - 3.0).abs() < 1e-12 && (v("c2") - 2.0).abs() < 1e-12, "{} {} {}", v("c0"), v("c1"), v("c2"));
}

#[test]
fn real_ffts_match_a_plain_dft() {
    let i = started("desc:t\n@init\nn = 16; i = 0; loop(n, i[0] = ((i * 7) % 5) - 2; i += 1); fft_real(0, n); fft_permute(0, n / 2);\n");
    let x: Vec<f64> = (0..16).map(|n| ((n * 7 % 5) as f64) - 2.0).collect();
    let m = i.memory();
    for k in 1..8 {
        let (re, im) = x.iter().enumerate().fold((0.0, 0.0), |(r, im), (n, v)| {
            let a = -2.0 * std::f64::consts::PI * (k * n) as f64 / 16.0;
            (r + v * a.cos(), im + v * a.sin())
        });
        assert!((m[2 * k] - 2.0 * re).abs() < 1e-9 && (m[2 * k + 1] - 2.0 * im).abs() < 1e-9, "bin {k}: {} {} vs twice {re} {im}", m[2 * k], m[2 * k + 1]);
    }
    let nyquist: f64 = x.iter().enumerate().map(|(n, v)| if n % 2 == 0 { *v } else { -v }).sum();
    assert!((m[1] - 2.0 * nyquist).abs() < 1e-9);
}

#[test]
fn the_mdct_inverts_with_windowed_overlap() {
    let i = started(
        "desc:t\n@init\nn = 32; h = n / 2;\n\
         i = 0; loop(n, 100[i] = sin(i); 200[i] = 100[i]; i += 1);\n\
         mdct(200, n); imdct(200, n);\n\
         ok = abs(200[0]) + abs(200[n - 1]) > 0;\n",
    );
    assert_eq!(i.var("ok"), Some(1.0));
}

#[test]
fn serialize_saves_and_brings_back_state() {
    let p = program("desc:State
@init
buf = 100; buf[0] = 1.5; buf[1] = 2.5; buf[2] = 3.5; count = 2;
@serialize
file_var(0, count);
file_mem(0, buf, 3);
file_avail(0) < 0 ? wrote = 1 : (read = 1; left = file_avail(0));
strcpy(#name, \"Lead\");
file_string(0, #name);
h = #name;
file_var(0, after);
");
    let floats = |v: &[f32]| v.iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<u8>>();
    let mut a = Instance::new(p.clone(), 48000.0);
    a.start(None);
    a.set_var("after", 9.0);
    let mut data = Vec::with_capacity(crate::SERIAL_ROOM);
    a.save_state(&mut data);
    let mut want = floats(&[2.0, 1.5, 2.5, 3.5]);
    want.extend_from_slice(b"\x04\0\0\0Lead");
    want.extend(floats(&[9.0]));
    assert_eq!(data, want, "REAPER's bytes: 32-bit floats, and a string after its length");
    assert_eq!((a.var("wrote"), a.var("read")), (Some(1.0), Some(0.0)));
    let mut b = Instance::new(p, 48000.0);
    let mut saved = floats(&[7.0, 1.0, 2.0, 3.0]);
    saved.extend_from_slice(b"\x03\0\0\0Pad\0");
    saved.extend(floats(&[4.0]));
    b.start(Some(&saved));
    assert_eq!(b.var("count"), Some(7.0));
    assert_eq!(&b.memory()[100..103], &[1.0, 2.0, 3.0]);
    assert_eq!((b.var("read"), b.var("left")), (Some(1.0), Some(3.0)), "file_avail counts the 4 byte words left");
    assert_eq!((b.string(b.var("h").unwrap()).as_str(), b.var("after")), ("Pad", Some(4.0)));
    let mut small = Vec::with_capacity(8);
    a.save_state(&mut small);
    assert_eq!(small, floats(&[2.0, 1.5]), "what doesn't fit is dropped rather than grown");
}

/// What REAPER 7.86 saved in `<JS_SER` (`AACgPwUAAABIZWxsbwAAAAAAYEAAAAAABwAAAGEgYixjImQAAADgQA==`
/// and `BAAAAGFiY2QAAIA/AQAAAHgAAAAAAABACAAAAGFiY2RlZmdoAABAQA==`) for effects writing numbers
/// and strings: each string is its length as 32 bits, its bytes, then zeros to the next 4 bytes.
#[test]
fn serialized_strings_match_reapers_bytes() {
    let reaper: &[u8] = b"\x00\x00\xa0?\x05\x00\x00\x00Hello\x00\x00\x00\x00\x00`@\x00\x00\x00\x00\x07\x00\x00\x00a b,c\x22d\x00\x00\x00\xe0@";
    let src = r#"desc:t
@init
x = 1.25; strcpy(#s, "Hello"); y = 3.5; strcpy(#e, ""); strcpy(#l, "a b,c\"d");
@serialize
file_var(0, x); file_string(0, #s); file_var(0, y); file_string(0, #e); file_string(0, #l); file_var(0, 7);
"#;
    let mut a = Instance::new(program(src), 48000.0);
    a.start(None);
    let mut data = Vec::with_capacity(crate::SERIAL_ROOM);
    a.save_state(&mut data);
    assert_eq!(data, reaper);
    let back = program("desc:t
@serialize
file_var(0, x); file_string(0, #s); file_var(0, y); file_string(0, #e); file_string(0, #l); file_var(0, z);
hs = #s; hl = #l;
");
    let mut b = Instance::new(back, 48000.0);
    b.start(Some(reaper));
    assert_eq!((b.var("x"), b.var("y"), b.var("z")), (Some(1.25), Some(3.5), Some(7.0)));
    assert_eq!((b.string(b.var("hs").unwrap()).as_str(), b.string(b.var("hl").unwrap()).as_str()), ("Hello", "a b,c\"d"));
    let reaper: &[u8] = b"\x04\0\0\0abcd\0\0\x80?\x01\0\0\0x\0\0\0\0\0\0@\x08\0\0\0abcdefgh\0\0@@";
    let src = r#"desc:t
@init
strcpy(#a, "abcd"); strcpy(#b, "x"); strcpy(#c, "abcdefgh");
@serialize
file_string(0, #a); file_var(0, 1); file_string(0, #b); file_var(0, 2); file_string(0, #c); file_var(0, 3);
"#;
    let mut a = Instance::new(program(src), 48000.0);
    a.start(None);
    let mut data = Vec::with_capacity(crate::SERIAL_ROOM);
    a.save_state(&mut data);
    assert_eq!(data, reaper, "no padding after 4 or 8 bytes");
    let back = program("desc:t\n@serialize\nfile_string(0, #a); file_var(0, x); file_string(0, #b); file_var(0, y); file_string(0, #c); file_var(0, z);\nhb = #b; hc = #c;\n");
    let mut b = Instance::new(back, 48000.0);
    b.start(Some(reaper));
    assert_eq!((b.var("x"), b.var("y"), b.var("z")), (Some(1.0), Some(2.0), Some(3.0)));
    assert_eq!((b.string(b.var("hb").unwrap()).as_str(), b.string(b.var("hc").unwrap()).as_str()), ("x", "abcdefgh"));
}

#[test]
fn code_changing_a_slider_is_reported_once() {
    let mut i = started("desc:t\nslider1:0<0,10,1>A\nslider2:0<0,10,1>B\n@block\nslider2 += 1; sliderchange(slider2);\n");
    block(&mut i, &[0.0], &[0.0], &[]);
    assert_eq!(i.take_changes().collect::<Vec<_>>(), [(2, 1.0)]);
    assert_eq!(i.take_changes().count(), 0);
    i.set_slider(1, 3.0);
    block(&mut i, &[0.0], &[0.0], &[]);
    assert_eq!(i.take_changes().collect::<Vec<_>>(), [(2, 2.0)], "the host's own change isn't sent back");
}

#[test]
fn transport_reaches_the_variables_and_playing_runs_init_again() {
    let mut i = started("desc:t\n@init\ninits += 1;\n@block\nt = tempo; p = play_state; pos = play_position; b = beat_position;\n");
    let t = Transport { tempo: 90.0, playing: true, seconds: 2.0, beats: 3.0, ..Transport::default() };
    let (mut l, mut r) = ([0.0f32; 4], [0.0f32; 4]);
    i.process([&[0.0; 4], &[0.0; 4]], [&mut l, &mut r], &[], &t);
    assert_eq!((i.var("t"), i.var("p"), i.var("pos"), i.var("b"), i.var("inits")), (Some(90.0), Some(1.0), Some(2.0), Some(3.0), Some(2.0)));
    i.process([&[0.0; 4], &[0.0; 4]], [&mut l, &mut r], &[], &t);
    assert_eq!(i.var("inits"), Some(2.0));
    let mut kept = started("desc:t\n@init\next_noinit = 1; inits += 1;\n");
    kept.process([&[0.0; 4], &[0.0; 4]], [&mut l, &mut r], &[], &t);
    assert_eq!(kept.var("inits"), Some(1.0));
}

#[test]
fn headers_list_without_compiling() {
    let h = crate::header("// c\ndesc: Nice Effect\n//author: Someone\ntags: delay\nslider1:0<0,1>A\n@init\nthis is not code(\n").unwrap();
    assert_eq!((h.desc.as_str(), h.author.as_str(), h.tags.as_str(), h.sliders.len()), ("Nice Effect", "Someone", "delay", 1));
    assert!(crate::header("just some text\n").is_none());
}

#[test]
fn gfx_compiles_and_the_audio_side_never_draws() {
    let p = program("desc:t\noptions:gfx_hz=60\n@init\ngfx_rect(0, 0, 10, 10); ok = 1;\n@gfx 400 300\ngfx_r = 1; gfx_rect(0, 0, gfx_w, gfx_h);\n");
    assert!(p.gfx_error.is_none() && p.has_gfx());
    assert_eq!((p.gfx_size(), p.gfx_hz()), ((400, 300), 60));
    let mut i = Instance::new(p, 48000.0);
    i.start(None);
    assert_eq!(i.var("ok"), Some(1.0));
    let p = program("desc:t\n@gfx\ngfx_rect(0, 0\n");
    assert!(p.gfx_error.is_some());
}

/// Compile every effect REAPER installed, to find what the language still lacks.
#[test]
#[ignore]
fn reapers_own_effects_compile() {
    let Some(root) = crate::reaper_effects() else { return };
    let mut files = Vec::new();
    let mut stack = vec![root.clone()];
    while let Some(dir) = stack.pop() {
        for e in std::fs::read_dir(&dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if let Ok(text) = std::fs::read(&p)
                && crate::header(&String::from_utf8_lossy(&text)).is_some()
            {
                files.push(p);
            }
        }
    }
    files.sort();
    let mut failed = Vec::new();
    let mut gfx = Vec::new();
    let mut silent = Vec::new();
    for f in &files {
        let name = f.strip_prefix(&root).unwrap_or(f).display().to_string();
        match Program::load(f, std::slice::from_ref(&root)) {
            Ok(p) => {
                if let Some(e) = &p.gfx_error {
                    gfx.push(format!("{name}: {e}"));
                }
                let mut i = Instance::new(Arc::new(p), 48000.0);
                i.start(None);
                let input: Vec<f32> = (0..256).map(|n| (n as f32 * 0.05).sin() * 0.5).collect();
                let (mut l, mut r) = (vec![0.0f32; 256], vec![0.0f32; 256]);
                let midi = [MidiEvent { frame: 0, data: [0x90, 60, 100] }];
                for b in 0..20 {
                    i.process([&input, &input], [&mut l, &mut r], &midi[..usize::from(b == 0)], &Transport { playing: true, seconds: b as f64 * 256.0 / 48000.0, ..Transport::default() });
                }
                if !i.var("spl0").unwrap_or(0.0).is_finite() || !i.var("spl1").unwrap_or(0.0).is_finite() {
                    silent.push(name);
                }
            }
            Err(e) => failed.push(format!("{name}: {e}")),
        }
    }
    println!("{} of {} compiled", files.len() - failed.len(), files.len());
    for f in &failed {
        println!("  {f}");
    }
    println!("{} @gfx sections didn't parse", gfx.len());
    for f in &gfx {
        println!("  {f}");
    }
    println!("{} worked out samples that aren't numbers (silenced on the way out)", silent.len());
    for f in &silent {
        println!("  {f}");
    }
    assert!(failed.is_empty(), "{} failed", failed.len());
}
