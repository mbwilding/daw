use crate::gfx::{self, Image, Input, canvas_for_test};
use crate::{Change, Instance, Program, Snapshot, View};
use std::sync::Arc;

fn lit(img: &Image, x: usize, y: usize) -> bool {
    img.px[y * img.w + x][0] > 127
}

fn shape(what: &str, k: &[f64]) -> Image {
    let mut img = Image::new(16, 16);
    canvas_for_test(&mut img, [1.0, 1.0, 1.0], 1.0)(what, k);
    img
}

#[test]
fn rectangles_fill_or_outline_their_pixels() {
    let r = shape("rect", &[2.0, 3.0, 4.0, 2.0, 1.0]);
    let count = r.px.iter().filter(|p| p[0] == 255).count();
    assert_eq!(count, 8);
    assert!(lit(&r, 2, 3) && lit(&r, 5, 4) && !lit(&r, 6, 4) && !lit(&r, 2, 5));
    let o = shape("rect", &[2.0, 2.0, 5.0, 5.0, 0.0]);
    assert!(lit(&o, 2, 2) && lit(&o, 6, 6) && lit(&o, 4, 2) && !lit(&o, 4, 4), "an outline leaves the inside");
    assert_eq!(o.px.iter().filter(|p| p[0] == 255).count(), 16);
}

#[test]
fn lines_reach_both_ends_and_smooth_ones_share_coverage() {
    let l = shape("line", &[1.0, 1.0, 10.0, 4.0, 0.0]);
    assert!(lit(&l, 1, 1) && lit(&l, 10, 4));
    assert_eq!(l.px.iter().filter(|p| p[0] > 0).count(), 10, "one pixel a column");
    let aa = shape("line", &[1.0, 1.0, 10.0, 4.5, 1.0]);
    assert!(aa.px.iter().any(|p| p[0] > 0 && p[0] < 255), "smoothed lines have partial pixels");
}

#[test]
fn circles_arcs_and_round_rectangles() {
    let c = shape("circle", &[8.0, 8.0, 4.0, 1.0, 0.0]);
    assert!(lit(&c, 8, 8) && lit(&c, 12, 8) && !lit(&c, 13, 8) && !lit(&c, 11, 11));
    let ring = shape("circle", &[8.0, 8.0, 4.0, 0.0, 1.0]);
    assert!(!lit(&ring, 8, 8) && lit(&ring, 12, 8) && lit(&ring, 8, 4));
    let arc = shape("arc", &[8.0, 8.0, 4.0, 0.0, std::f64::consts::FRAC_PI_2]);
    assert!(lit(&arc, 8, 4) && lit(&arc, 12, 8), "from the top round to the right");
    assert!(!lit(&arc, 4, 8) && !lit(&arc, 8, 12), "and nowhere else");
    let rr = shape("roundrect", &[2.0, 2.0, 12.0, 10.0, 4.0]);
    assert!(lit(&rr, 8, 2) && lit(&rr, 2, 7) && !lit(&rr, 2, 2) && !lit(&rr, 8, 6), "rounded corners, open inside");
}

#[test]
fn triangles_fill_between_their_points() {
    let t = shape("triangle", &[2.0, 2.0, 12.0, 2.0, 2.0, 12.0]);
    assert!(lit(&t, 3, 3) && lit(&t, 2, 11) && lit(&t, 11, 2) && !lit(&t, 10, 10));
}

fn view(text: &str) -> View {
    let p = Arc::new(Program::compile(text, None, &[]).unwrap_or_else(|e| panic!("{e}")));
    assert!(p.has_gfx(), "{:?}", p.gfx_error);
    View::new(p, 48000.0, None, crate::GFX_WINDOW)
}

#[test]
fn a_view_draws_and_sends_back_what_it_changed() {
    let mut v = view(
        "desc:Draw\nslider1:0<0,1,0.01>Level\n@init\nbuf = 10;\ngfx_clear = 0xFF0000;\n@gfx 64 32\n\
         gfx_clear = 0x0000FF;\n\
         gfx_set(1, 0, 0);\n\
         gfx_rect(0, 0, slider1 * gfx_w, 4);\n\
         mouse_cap & 1 ? (slider1 = mouse_x / gfx_w; buf[0] = 7; sliderchange(slider1));\n\
         drawn += 1;\n",
    );
    assert_eq!(v.program().gfx_size(), (64, 32));
    let mut snap = Snapshot::new(v.program(), v.window());
    let mut audio = Instance::new(v.program().clone(), 48000.0);
    audio.start(None);
    audio.set_slider(1, 0.5);
    while !audio.copy_into(&mut snap, 1000) {}
    v.load(&snap);
    v.frame(64, 32, &Input::default());
    let img = v.image();
    assert_eq!((img.w, img.h), (64, 32));
    assert_eq!(img.px[0], [255, 0, 0, 255], "half the width in red");
    assert_eq!(img.px[40], [0, 0, 255, 255], "gfx_clear's packed color behind it");
    assert_eq!(img.px[64 * 10], [0, 0, 255, 255]);
    let changes: Vec<_> = v.take_changes().collect();
    let drawn = v.program().slot("drawn").unwrap();
    assert_eq!(changes, [(1, Change::Var(drawn, 1.0))], "only what the drawing wrote goes back");
    v.frame(64, 32, &Input { x: 16.0, y: 3.0, cap: gfx::cap::LEFT, ..Input::default() });
    let changes: Vec<_> = v.take_changes().map(|(_, c)| c).collect();
    assert!(changes.contains(&Change::Var(crate::compile::SLIDER1, 0.25)) && changes.contains(&Change::Ram(10, 7.0)), "{changes:?}");
    for c in changes {
        audio.apply(c);
    }
    assert_eq!(audio.slider(1), 0.25);
    snap.seq = 0;
    while !audio.copy_into(&mut snap, 1000) {}
    v.load(&snap);
    assert_eq!(v.var("drawn"), Some(2.0), "changes the effect hasn't acknowledged stay");
}

#[test]
fn a_menu_runs_its_frame_again_with_the_answer() {
    let mut v = view("desc:Menu\n@gfx\nmouse_cap & 2 && !(last & 2) ? (picked = gfx_showmenu(\"One|>More|#Two|<!Three|Four\"));\nlast = mouse_cap;\n");
    v.frame(10, 10, &Input { cap: gfx::cap::RIGHT, ..Input::default() });
    let items = v.menu().expect("a menu is waiting");
    let shown: Vec<_> = items.iter().map(|i| (i.label.as_str(), i.id, i.depth, i.grayed, i.checked)).collect();
    assert_eq!(shown, [("One", 1, 0, false, false), ("More", 0, 0, false, false), ("Two", 2, 1, true, false), ("Three", 3, 1, false, true), ("Four", 4, 0, false, false)]);
    assert_eq!(v.var("last"), Some(0.0), "the asking frame is undone");
    assert_eq!(v.take_changes().count(), 0);
    v.choose(3);
    assert!(v.menu().is_none());
    assert_eq!((v.var("picked"), v.var("last")), (Some(3.0), Some(2.0)));
    v.frame(10, 10, &Input { cap: gfx::cap::RIGHT, ..Input::default() });
    assert!(v.menu().is_none(), "held, it doesn't ask again");
}

#[test]
fn images_blit_scaled_and_text_measures_in_the_default_font() {
    let mut v = view(
        "desc:Blit\n@gfx\ngfx_clear = 0;\n\
         gfx_setimgdim(3, 2, 2);\ngfx_dest = 3;\ngfx_set(0, 1, 0);\ngfx_rect(0, 0, 2, 2);\n\
         gfx_dest = -1;\ngfx_x = 4; gfx_y = 4;\ngfx_mode = 4;\ngfx_blit(3, 2, 0);\n\
         gfx_getimgdim(3, iw, ih);\ngfx_measurestr(\"abc\", tw, th);\ngfx_x = 0; gfx_y = 0;\ngfx_getpixel(pr, pg, pb);\n\
         gfx_x = 5; gfx_y = 5;\ngfx_getpixel(qr, qg, qb);\n",
    );
    v.frame(16, 16, &Input::default());
    let img = v.image();
    assert_eq!(img.px[5 * 16 + 5], [0, 255, 0, 255]);
    assert_eq!(img.px[7 * 16 + 7], [0, 255, 0, 255], "scaled to four pixels across");
    assert_eq!(img.px[8 * 16 + 8], [0, 0, 0, 255]);
    assert_eq!((v.var("iw"), v.var("ih")), (Some(2.0), Some(2.0)));
    assert_eq!((v.var("tw"), v.var("th")), (Some(24.0), Some(8.0)));
    assert_eq!((v.var("pg"), v.var("qg")), (Some(0.0), Some(1.0)));
}

#[test]
fn keys_wait_in_order_for_gfx_getchar() {
    let mut v = view("desc:Keys\n@gfx\na = gfx_getchar(); b = gfx_getchar(); c = gfx_getchar(); held = gfx_getchar('up'); flags = gfx_getchar(65536);\n");
    v.frame(4, 4, &Input { typed: vec![b'x' as u32, gfx::key("left")], held: vec![gfx::key("up")], focused: true, ..Input::default() });
    assert_eq!((v.var("a"), v.var("b"), v.var("c"), v.var("held")), (Some(120.0), Some(1818584692.0), Some(0.0), Some(1.0)));
    assert_eq!(v.var("flags"), Some(7.0));
}

/// Every stock effect with drawing draws a few frames without trouble.
#[test]
#[ignore = "needs an installed JSFX library"]
fn rpp_drawing_effects_draw() {
    let Some(root) = crate::installed_jsfx() else { return };
    let mut files = Vec::new();
    let mut stack = vec![root.clone()];
    while let Some(dir) = stack.pop() {
        for e in std::fs::read_dir(&dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if let Ok(text) = std::fs::read(&p)
                && String::from_utf8_lossy(&text).contains("\n@gfx")
                && crate::header(&String::from_utf8_lossy(&text)).is_some()
            {
                files.push(p);
            }
        }
    }
    files.sort();
    let (mut drew, mut broken) = (0, Vec::new());
    for f in &files {
        let Ok(p) = Program::load(f, std::slice::from_ref(&root)) else { continue };
        if let Some(e) = &p.gfx_error {
            broken.push(format!("{}: {e}", f.display()));
            continue;
        }
        let p = Arc::new(p);
        let mut audio = Instance::new(p.clone(), 48000.0);
        audio.start(None);
        let input: Vec<f32> = (0..512).map(|n| (n as f32 * 0.05).sin() * 0.5).collect();
        let (mut l, mut r) = (vec![0.0f32; 512], vec![0.0f32; 512]);
        let mut v = View::new(p.clone(), 48000.0, None, crate::GFX_WINDOW);
        let mut snap = Snapshot::new(&p, v.window());
        let (w, h) = p.gfx_size();
        let (w, h) = (if w == 0 { 400 } else { w as usize }, if h == 0 { 300 } else { h as usize });
        for k in 0..4 {
            audio.process([&input, &input], [&mut l, &mut r], &[], &crate::Transport::default());
            while !audio.copy_into(&mut snap, 1 << 16) {}
            v.load(&snap);
            v.frame(w, h, &Input { x: 20.0 + k as f64 * 10.0, y: 30.0, cap: if k == 2 { gfx::cap::LEFT } else { 0 }, ..Input::default() });
            v.choose(0);
            for (_, c) in v.take_changes() {
                audio.apply(c);
            }
        }
        if v.image().px.iter().any(|p| p[..3] != v.image().px[0][..3]) {
            drew += 1;
        }
        if let Some(dir) = std::env::var_os("JSFX_GFX_DUMP") {
            let name = f.strip_prefix(&root).unwrap_or(f).to_string_lossy().replace(['\\', '/'], "~");
            let img = v.image();
            let mut rgba = Vec::new();
            img.opaque(&mut rgba);
            let file = std::fs::File::create(std::path::Path::new(&dir).join(format!("{name}.png"))).unwrap();
            let mut enc = png::Encoder::new(file, img.w as u32, img.h as u32);
            enc.set_color(png::ColorType::Rgba);
            enc.write_header().unwrap().write_image_data(&rgba).unwrap();
        }
    }
    assert!(broken.is_empty(), "{broken:#?}");
    assert!(drew * 10 >= files.len() * 9, "{drew} of {} drew something", files.len());
}

/// A 16 by 8 JPEG, red on the left half and blue on the right, made with ImageMagick.
const JPEG: [u8; 292] = [
    255, 216, 255, 224, 0, 16, 74, 70, 73, 70, 0, 1, 1, 0, 0, 1, 0, 1, 0, 0, 255, 219, 0, 67,
    0, 2, 1, 1, 1, 1, 1, 2, 1, 1, 1, 2, 2, 2, 2, 2, 4, 3, 2, 2, 2, 2, 5, 4,
    4, 3, 4, 6, 5, 6, 6, 6, 5, 6, 6, 6, 7, 9, 8, 6, 7, 9, 7, 6, 6, 8, 11, 8,
    9, 10, 10, 10, 10, 10, 6, 8, 11, 12, 11, 10, 12, 9, 10, 10, 10, 255, 219, 0, 67, 1, 2, 2,
    2, 2, 2, 2, 5, 3, 3, 5, 10, 7, 6, 7, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10,
    10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10,
    10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 255, 192, 0, 17, 8, 0, 8, 0, 16, 3,
    1, 17, 0, 2, 17, 1, 3, 17, 1, 255, 196, 0, 20, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 8, 255, 196, 0, 20, 16, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 255, 196, 0, 22, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 10, 8, 9, 255, 196, 0, 20, 17, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 255, 218, 0, 12, 3, 1, 0, 2, 17, 3, 17, 0, 63, 0, 23, 165, 54, 254, 8, 101, 80,
    53, 239, 255, 217,
];

#[test]
fn jpeg_images_load_and_retina_reads_the_screens_scale() {
    let dir = daw_core::scratch::path("daw-jsfx-jpeg");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("pic.jpg"), JPEG).unwrap();
    let path = dir.join("effect.jsfx");
    let make = |retina: &str| {
        let text = format!("desc:Pic\nfilename:0,pic.jpg\n@init\n{retina}\nloaded = gfx_loadimg(1, \"pic.jpg\");\n@gfx 16 8\ngfx_getimgdim(0, w, h);\ngfx_x = gfx_y = 0;\ngfx_blit(1, 1, 0);\nscale = gfx_ext_retina;\n");
        View::new(Arc::new(Program::compile(&text, Some(&path), &[]).unwrap()), 48000.0, None, crate::GFX_WINDOW)
    };
    let mut v = make("gfx_ext_retina = 1;");
    v.frame(32, 16, &Input { scale: 2.0, ..Input::default() });
    assert!(v.retina());
    assert_eq!((v.var("w"), v.var("h"), v.var("loaded"), v.var("scale")), (Some(16.0), Some(8.0), Some(1.0), Some(2.0)), "filename: and gfx_loadimg both read it");
    let img = v.image();
    let (left, right) = (img.px[4 * img.w + 2], img.px[4 * img.w + 13]);
    assert!(left[0] > 200 && left[2] < 60 && right[2] > 200 && right[0] < 60, "{left:?} {right:?}");
    let mut plain = make("");
    plain.frame(16, 8, &Input { scale: 2.0, ..Input::default() });
    assert!(!plain.retina());
    assert_eq!(plain.var("scale"), Some(0.0), "without asking, it draws at points");
}
