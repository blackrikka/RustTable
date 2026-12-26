//! 야전 지휘부 화면을 본뜬 색, 글꼴, 각진 타일.
use eframe::egui::{self, *};

pub const INK: Color32 = Color32::from_rgb(0x12, 0x14, 0x17);
pub const PANEL: Color32 = Color32::from_rgb(0x1f, 0x22, 0x27);
pub const RAISED: Color32 = Color32::from_rgb(0x31, 0x35, 0x3c);
pub const EDGE: Color32 = Color32::from_rgb(0x4a, 0x50, 0x59);
pub const FIELD: Color32 = Color32::from_rgb(0x2a, 0x2e, 0x33);
pub const TEXT: Color32 = Color32::from_rgb(0xee, 0xf0, 0xf2);
pub const MUTED: Color32 = Color32::from_rgb(0xa3, 0xaa, 0xb3);
pub const AMBER: Color32 = Color32::from_rgb(0xfb, 0xb4, 0x17);
pub const RED: Color32 = Color32::from_rgb(0xd2, 0x48, 0x2c);
pub const RED_TEXT: Color32 = Color32::from_rgb(0xf5, 0x8a, 0x70);
pub const GREEN_TEXT: Color32 = Color32::from_rgb(0x8f, 0xd0, 0xc4);
pub const VIOLET_TEXT: Color32 = Color32::from_rgb(0xc3, 0xae, 0xe6);

static GLASS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(80);

/// 판 위에 뜨는 것들의 진하기(0.3~1). 낮출수록 맵이 많이 비친다.
pub fn set_glass(ctx: &egui::Context, v: f32) {
    let n = (v.clamp(0.3, 1.0) * 100.0) as u32;
    if GLASS.swap(n, std::sync::atomic::Ordering::Relaxed) == n && ctx.style().visuals.window_fill != PANEL { return; }
    // 글을 읽는 창은 조금 더 진하게 둔다.
    let fill = PANEL.gamma_multiply(0.8 + 0.19 * n as f32 / 100.0);
    ctx.style_mut_of(Theme::Dark, |s| s.visuals.window_fill = fill);
}
pub fn glass(c: Color32) -> Color32 { c.gamma_multiply(GLASS.load(std::sync::atomic::Ordering::Relaxed) as f32 / 100.0) }

pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}

pub fn heading(s: impl Into<String>) -> RichText {
    RichText::new(s).font(bold(15.0)).color(TEXT)
}

pub fn muted(s: impl Into<String>) -> RichText {
    RichText::new(s).size(12.5).color(MUTED)
}

/// 화면에서 가장 중요한 동작 하나에만 쓰는 버튼.
pub fn primary(s: &str) -> Button<'_> {
    Button::new(RichText::new(s).font(bold(15.0)).color(INK)).fill(AMBER).min_size(vec2(0.0, 36.0))
}

/// 라벨이 붙은 한 줄 입력칸.
pub fn field(ui: &mut Ui, label: &str, text: &mut String, hint: &str, password: bool) -> Response {
    let l = ui.label(muted(label));
    let r = ui.add(TextEdit::singleline(text).hint_text(hint).password(password).desired_width(f32::INFINITY).margin(Margin::symmetric(8.0, 7.0)));
    ui.add_space(6.0);
    r.labelled_by(l.id)
}

/// (보통, 굵게) 순서의 한글 글꼴 후보.
fn font_candidates() -> [(String, String); 4] {
    let win = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    let same = |p: &str| (p.to_string(), p.to_string());
    [
        (format!("{win}\\Fonts\\malgun.ttf"), format!("{win}\\Fonts\\malgunbd.ttf")),
        same("/System/Library/Fonts/AppleSDGothicNeo.ttc"),
        ("/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc".into(), "/usr/share/fonts/opentype/noto/NotoSansCJK-Bold.ttc".into()),
        ("/usr/share/fonts/truetype/nanum/NanumGothic.ttf".into(), "/usr/share/fonts/truetype/nanum/NanumGothicBold.ttf".into()),
    ]
}

/// 글 도구에서 고르는 글꼴. 없는 PC에서는 고딕으로 보인다.
const EXTRA: [(&str, &[(&str, u32)]); 2] = [
    ("serif", &[("%WIN%\\Fonts\\batang.ttc", 0), ("%WIN%\\Fonts\\HANBatang.ttf", 0), ("/System/Library/Fonts/Supplemental/AppleMyungjo.ttf", 0), ("/usr/share/fonts/truetype/nanum/NanumMyeongjo.ttf", 0), ("/usr/share/fonts/opentype/noto/NotoSerifCJK-Regular.ttc", 0)]),
    ("mono", &[("%WIN%\\Fonts\\gulim.ttc", 1), ("/usr/share/fonts/truetype/nanum/NanumGothicCoding.ttf", 0)]),
];

pub fn install(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let base = fonts.families[&FontFamily::Proportional].clone();
    fonts.families.insert(FontFamily::Name("bold".into()), base);
    for (regular, heavy) in font_candidates() {
        let Ok(r) = std::fs::read(&regular) else { continue };
        let b = std::fs::read(&heavy).unwrap_or_else(|_| r.clone());
        fonts.font_data.insert("ko".into(), FontData::from_owned(r));
        fonts.font_data.insert("ko-bold".into(), FontData::from_owned(b));
        fonts.families.get_mut(&FontFamily::Proportional).unwrap().insert(0, "ko".into());
        fonts.families.get_mut(&FontFamily::Monospace).unwrap().push("ko".into());
        fonts.families.get_mut(&FontFamily::Name("bold".into())).unwrap().insert(0, "ko-bold".into());
        break;
    }
    for (name, list) in EXTRA {
        let fallback = fonts.families[&FontFamily::Proportional].clone();
        let mut family = vec![];
        let win = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
        if let Some((data, index)) = list.iter().find_map(|(p, i)| Some((std::fs::read(p.replace("%WIN%", &win)).ok()?, *i))) {
            fonts.font_data.insert(name.into(), FontData { index, ..FontData::from_owned(data) });
            family.push(name.to_string());
        }
        fonts.families.insert(FontFamily::Name(name.into()), family.into_iter().chain(fallback).collect());
    }
    ctx.set_fonts(fonts);
    ctx.set_theme(Theme::Dark);

    ctx.style_mut_of(Theme::Dark, |s| {
        for (t, size) in [(TextStyle::Body, 14.0), (TextStyle::Button, 14.0), (TextStyle::Small, 12.0)] {
            s.text_styles.insert(t, FontId::proportional(size));
        }
        s.text_styles.insert(TextStyle::Heading, bold(20.0));
        s.spacing.item_spacing = vec2(8.0, 6.0);
        s.spacing.button_padding = vec2(10.0, 5.0);
        s.spacing.interact_size.y = 28.0;
        s.spacing.scroll = style::ScrollStyle::thin();
        let v = &mut s.visuals;
        v.panel_fill = PANEL;
        v.window_fill = PANEL;
        v.window_stroke = Stroke::new(1.0_f32, EDGE);
        v.extreme_bg_color = INK;
        v.faint_bg_color = RAISED;
        v.override_text_color = None;
        v.hyperlink_color = GREEN_TEXT;
        v.error_fg_color = RED_TEXT;
        v.selection.bg_fill = Color32::from_rgb(0x6b, 0x4e, 0x0e);
        v.selection.stroke = Stroke::new(1.0_f32, Color32::from_rgb(0xff, 0xd9, 0x7a));
        let r = Rounding::same(2.0);
        v.window_rounding = r;
        v.menu_rounding = r;
        let set = |w: &mut style::WidgetVisuals, bg: Color32, edge: Color32| {
            w.bg_fill = bg;
            w.weak_bg_fill = bg;
            w.bg_stroke = Stroke::new(1.0_f32, edge);
            w.fg_stroke = Stroke::new(1.0_f32, TEXT);
            w.rounding = r;
            w.expansion = 0.0;
        };
        set(&mut v.widgets.noninteractive, PANEL, EDGE);
        set(&mut v.widgets.inactive, RAISED, EDGE);
        set(&mut v.widgets.hovered, EDGE, MUTED);
        set(&mut v.widgets.active, EDGE, TEXT);
        set(&mut v.widgets.open, RAISED, MUTED);
    });
}

/// 노란 표시가 앞에 붙은 제목.
pub fn title(ui: &mut Ui, s: impl Into<String>) {
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(4.0, 16.0), Sense::hover());
        ui.painter().rect_filled(r, 0.0, AMBER);
        ui.label(heading(s));
    });
}

pub fn section(ui: &mut Ui, s: &str) {
    ui.add_space(10.0);
    title(ui, s);
}

/// 오른쪽 아래 모서리를 비스듬히 자른 판.
pub fn cut_plate(p: &Painter, r: Rect, cut: f32, fill: Color32, edge: Color32) {
    let pts = vec![r.left_top(), r.right_top(), r.right_bottom() - vec2(0.0, cut), r.right_bottom() - vec2(cut, 0.0), r.left_bottom()];
    p.add(Shape::convex_polygon(pts, fill, Stroke::new(1.0_f32, edge)));
}

/// 경고 띠처럼 비스듬한 줄무늬.
pub fn hatch(p: &Painter, r: Rect, color: Color32) {
    let p = p.with_clip_rect(r.intersect(p.clip_rect()));
    let mut x = r.min.x - r.height();
    while x < r.max.x {
        p.add(Shape::convex_polygon(vec![pos2(x, r.max.y), pos2(x + r.height(), r.min.y), pos2(x + r.height() + 7.0, r.min.y), pos2(x + 7.0, r.max.y)], color, Stroke::NONE));
        x += 15.0;
    }
}

/// 메뉴 타일. `on`이면 노랗게 켜진다.
pub fn tile(ui: &mut Ui, size: Vec2, name: &str, caption: &str, on: bool) -> Response {
    let big = size.y > 110.0;
    let (r, resp) = ui.allocate_exact_size(size, Sense::click());
    resp.widget_info(|| WidgetInfo::selected(WidgetType::Button, ui.is_enabled(), on, name));
    let p = ui.painter();
    let live = ui.is_enabled();
    let (fill, ink, sub) = match (on, live && (resp.hovered() || resp.has_focus())) {
        (true, false) => (AMBER, INK, INK.gamma_multiply(0.75)),
        (true, true) => (Color32::from_rgb(0xff, 0xca, 0x4d), INK, INK.gamma_multiply(0.75)),
        (false, true) => (EDGE.gamma_multiply(0.95), TEXT, AMBER),
        (false, false) => (glass(RAISED), if live { TEXT } else { MUTED.gamma_multiply(0.6) }, MUTED.gamma_multiply(if live { 0.85 } else { 0.5 })),
    };
    cut_plate(p, r, if big { 18.0 } else { 9.0 }, fill, if on { AMBER } else { glass(EDGE) });
    if !on { p.rect_filled(Rect::from_min_size(r.min, vec2(3.0, r.height())), 0.0, if live { AMBER } else { EDGE }); }
    if big {
        p.text(r.left_top() + vec2(16.0, 13.0), Align2::LEFT_TOP, name, bold(24.0), ink);
        p.text(r.left_bottom() + vec2(16.0, -12.0), Align2::LEFT_BOTTOM, caption, FontId::proportional(12.5), sub);
    } else if caption.is_empty() {
        p.text(r.center(), Align2::CENTER_CENTER, name, bold(13.5), ink);
    } else {
        p.text(r.center() - vec2(0.0, 7.0), Align2::CENTER_CENTER, name, bold(17.0), ink);
        p.text(r.center() + vec2(0.0, 13.0), Align2::CENTER_CENTER, caption, FontId::proportional(10.0), sub);
    }
    resp
}

/// 위쪽 막대에 놓는 정보 칸.
pub fn cell(ui: &mut Ui, name: &str, value: &str) {
    let n = ui.painter().layout_no_wrap(name.into(), FontId::proportional(12.0), MUTED);
    let v = ui.painter().layout_no_wrap(value.into(), bold(14.0), TEXT);
    let (r, _) = ui.allocate_exact_size(vec2(n.size().x + v.size().x + 26.0, 30.0), Sense::hover());
    ui.painter().rect_filled(r, 2.0, glass(INK));
    let at = |g: &Galley, x: f32| pos2(x, r.center().y - g.size().y / 2.0);
    let next = r.min.x + 17.0 + n.size().x;
    ui.painter().galley(at(&n, r.min.x + 9.0), n, MUTED);
    ui.painter().galley(at(&v, next), v, TEXT);
}

pub fn modal(ctx: &egui::Context, id: &str, add: impl FnOnce(&mut Ui)) {
    let screen = ctx.screen_rect();
    Area::new(Id::new((id, "dim"))).order(Order::Foreground).fixed_pos(screen.min).show(ctx, |ui| {
        ui.allocate_response(screen.size(), Sense::click_and_drag());
        ui.painter().rect_filled(screen, 0.0, Color32::from_black_alpha(140));
    });
    // 뒤의 어두운 막보다 항상 위에 오도록 한 단계 높은 층에 둔다.
    Area::new(Id::new(id)).order(Order::Tooltip).anchor(Align2::CENTER_CENTER, Vec2::ZERO).show(ctx, |ui| {
        Frame::window(ui.style()).inner_margin(20.0).show(ui, |ui| {
            ui.set_max_width(420.0);
            add(ui);
        });
    });
}

/// 되돌릴 수 없는 일을 하는 버튼.
pub fn danger(ui: &mut Ui, s: &str) -> Response { ui.button(RichText::new(s).color(RED_TEXT)) }

#[derive(Clone, Copy, PartialEq)]
pub enum Icon {
    Play, Stop, Loop, Dots, Close, Image, ImagePlus, MarkerPlus, DicePlus, Cards, Clock, Undo, Redo, Speaker, Lock, Plus,
    Battle, Map, Sheet, Doc, Gear, Pages, Chat, Library, Tools,
    Cursor, Move, Ruler, Ping, Focus, Brush, Shapes, Text, Eraser, Wall, Door, Window, Bulb, Hammer,
    Token, Mask, Eye, EyeOff, Sun, Rain, Snow, Fog, Square, Hex, Empty,
    Ban, Party, Gather, Pin, Copy, Paste, Turn, Layers, Front, Back, Frame, Trash,
    Invite, Braces, Puzzle, Save, Load, Exit, Check, Down, Left, Right, Share, Mute, AlignLeft, AlignCenter, AlignRight, TurnLeft, TurnRight, Pencil,
}

/// 0~100 좌표로 적은 그림. l 선, f 채운 볼록 다각형, o 원, d 점, a 호(중심, 반지름, 시작각, 끝각).
fn glyph(i: Icon) -> &'static str {
    match i {
        Icon::Battle => "l 10 10 72 72;l 90 10 28 72;l 60 86 86 60;l 40 86 14 60;l 78 78 92 92;l 22 78 8 92",
        Icon::Map => "l 6 20 34 8 66 20 94 8 94 80 66 92 34 80 6 92 6 20;l 34 8 34 80;l 66 20 66 92",
        Icon::Sheet => "l 14 6 86 6 86 94 14 94 14 6;o 50 34 13;a 50 78 22 180 360;l 28 78 72 78",
        Icon::Doc => "l 18 6 62 6 84 28 84 94 18 94 18 6;l 62 6 62 28 84 28;l 32 48 70 48;l 32 68 70 68",
        Icon::Gear => "o 50 50 13;o 50 50 31;l 81 50 97 50;l 3 50 19 50;l 50 3 50 19;l 50 81 50 97;l 72 28 83 17;l 28 28 17 17;l 72 72 83 83;l 28 72 17 83",
        Icon::Pages => "l 50 22 8 10 8 80 50 92 92 80 92 10 50 22 50 92",
        Icon::Chat => "l 6 12 94 12 94 70 46 70 26 92 26 70 6 70 6 12;d 30 41 6;d 50 41 6;d 70 41 6",
        Icon::Library => "l 8 8 42 8 42 42 8 42 8 8;l 58 8 92 8 92 42 58 42 58 8;l 8 58 42 58 42 92 8 92 8 58;l 58 58 92 58 92 92 58 92 58 58",
        Icon::Tools => "l 8 8 92 8 92 92 8 92 8 8;l 38 8 38 92;l 23 26 23 28;l 23 48 23 50;l 23 70 23 72",
        Icon::Cursor => "l 22 6 22 82 40 64 54 94 66 88 53 60 78 58 22 6",
        Icon::Move => "l 50 8 50 92;l 8 50 92 50;l 38 20 50 8 62 20;l 38 80 50 92 62 80;l 20 38 8 50 20 62;l 80 38 92 50 80 62",
        Icon::Ruler => "l 6 70 70 6 94 30 30 94 6 70;l 22 54 33 65;l 37 39 51 53;l 53 23 64 34",
        Icon::Ping => "o 50 50 42;o 50 50 22;d 50 50 8",
        Icon::Focus => "l 8 30 8 8 30 8;l 70 8 92 8 92 30;l 92 70 92 92 70 92;l 30 92 8 92 8 70;o 50 50 20;d 50 50 7",
        Icon::Brush => "l 94 6 48 52;l 38 50 52 64 38 86 8 92 18 66 38 50",
        Icon::Shapes => "l 8 8 56 8 56 56 8 56 8 8;o 66 66 27",
        Icon::Text => "l 12 28 12 10 88 10 88 28;l 50 10 50 90;l 34 90 66 90",
        Icon::Eraser => "l 8 64 56 16 88 48 46 90 32 90 8 64;l 30 42 62 74;l 46 90 94 90",
        Icon::Wall => "l 6 14 94 14 94 86 6 86 6 14;l 6 38 94 38;l 6 62 94 62;l 50 14 50 38;l 28 38 28 62;l 72 38 72 62;l 50 62 50 86",
        Icon::Door => "l 22 94 22 6 78 6 78 94;l 6 94 94 94;d 64 52 7",
        Icon::Window => "l 12 10 88 10 88 90 12 90 12 10;l 50 10 50 90;l 12 50 88 50",
        Icon::Bulb => "a 50 38 30 130 410;l 31 61 38 74 62 74 69 61;l 38 90 62 90",
        Icon::Hammer => "l 14 94 56 40;l 46 6 90 38 78 54 34 22 46 6",
        Icon::Token => "o 50 26 18;l 37 42 28 78 72 78 63 42;l 14 94 86 94",
        Icon::Mask => "l 6 34 94 34;l 24 34 32 8 68 8 76 34;o 30 66 17;o 70 66 17;l 46 62 54 62",
        Icon::Eye => "l 4 50 22 28 50 18 78 28 96 50 78 72 50 82 22 72 4 50;d 50 50 15",
        Icon::EyeOff => "l 4 50 22 28 50 18 78 28 96 50 78 72 50 82 22 72 4 50;l 14 92 86 8",
        Icon::Sun => "o 50 50 20;l 82 50 96 50;l 4 50 18 50;l 50 4 50 18;l 50 82 50 96;l 73 27 83 17;l 27 27 17 17;l 73 73 83 83;l 27 73 17 83",
        Icon::Rain => "l 22 56 9 46 11 32 25 26 36 10 58 8 70 22 88 28 92 46 78 56 22 56;l 30 70 22 92;l 53 70 45 92;l 76 70 68 92",
        Icon::Snow => "l 50 6 50 94;l 12 28 88 72;l 12 72 88 28;l 38 10 50 22 62 10;l 38 90 50 78 62 90;l 10 44 24 35 22 18;l 90 56 76 65 78 82;l 10 56 24 65 22 82;l 90 44 76 35 78 18",
        Icon::Fog => "l 14 22 86 22;l 4 42 78 42;l 22 62 96 62;l 14 82 74 82",
        Icon::Square => "l 8 8 92 8 92 92 8 92 8 8;l 36 8 36 92;l 64 8 64 92;l 8 36 92 36;l 8 64 92 64",
        Icon::Hex => "l 50 4 90 27 90 73 50 96 10 73 10 27 50 4",
        Icon::Empty => "o 50 50 42;l 21 79 79 21",
        Icon::Ban => "l 50 20 50 80;l 20 50 80 50;l 8 50 20 38;l 8 50 20 62;l 92 50 80 38;l 92 50 80 62;l 50 8 38 20;l 50 8 62 20;l 50 92 38 80;l 50 92 62 80;l 12 88 88 12",
        Icon::Party => "o 34 28 16;a 34 92 30 180 360;o 74 38 12;a 74 90 22 240 360",
        Icon::Gather => "o 24 24 12;o 76 24 12;l 50 34 50 92;l 32 74 50 92 68 74",
        Icon::Pin => "a 50 36 28 150 390;l 26 50 50 96 74 50;d 50 36 10",
        Icon::Copy => "l 30 28 30 6 94 6 94 70 72 70;l 6 30 70 30 70 94 6 94 6 30",
        Icon::Paste => "l 30 14 10 14 10 94 90 94 90 14 70 14;l 32 6 68 6 68 24 32 24 32 6;l 28 48 72 48;l 28 70 72 70",
        Icon::Turn => "l 8 16 92 16;l 8 44 92 44;l 8 72 46 72;l 76 58 76 94;l 58 76 94 76",
        Icon::Layers => "l 50 6 94 30 50 54 6 30 50 6;l 6 50 50 74 94 50;l 6 70 50 94 94 70",
        Icon::Front => "l 50 94 50 28;l 26 52 50 28 74 52;l 10 8 90 8",
        Icon::Back => "l 50 6 50 72;l 26 48 50 72 74 48;l 10 92 90 92",
        Icon::Frame => "l 16 16 84 16 84 84 16 84 16 16;d 16 16 10;d 84 16 10;d 84 84 10;d 16 84 10",
        Icon::Trash => "l 8 22 92 22;l 36 22 36 6 64 6 64 22;l 20 22 26 94 74 94 80 22;l 42 40 42 76;l 58 40 58 76",
        Icon::Invite => "o 36 28 18;a 36 92 32 180 360;l 82 28 82 66;l 63 47 100 47",
        Icon::Braces => "l 36 8 24 8 24 44 10 50 24 56 24 92 36 92;l 64 8 76 8 76 44 90 50 76 56 76 92 64 92",
        Icon::Puzzle => "l 8 34 34 34;a 48 24 15 135 405;l 60 34 90 34 90 92 8 92 8 74;a 16 62 12 -110 110;l 8 50 8 34",
        Icon::Save => "l 50 6 50 62;l 28 42 50 64 72 42;l 8 62 8 92 92 92 92 62",
        Icon::Load => "l 50 66 50 8;l 28 28 50 6 72 28;l 8 62 8 92 92 92 92 62",
        Icon::Exit => "l 56 8 12 8 12 92 56 92;l 38 50 92 50;l 72 30 92 50 72 70",
        Icon::Check => "l 12 52 38 78 90 20",
        Icon::Down => "f 14 32 86 32 50 74",
        Icon::Left => "l 64 14 32 50 64 86",
        Icon::Right => "l 36 14 68 50 36 86",
        Icon::Share => "o 22 50 14;o 78 20 14;o 78 80 14;l 35 43 65 27;l 35 57 65 73",
        Icon::Mute => "f 6 36 26 36 50 14 50 86 26 64 6 64;l 64 36 92 64;l 92 36 64 64",
        Icon::AlignLeft => "l 8 18 92 18;l 8 40 60 40;l 8 62 92 62;l 8 84 60 84",
        Icon::AlignCenter => "l 8 18 92 18;l 24 40 76 40;l 8 62 92 62;l 24 84 76 84",
        Icon::AlignRight => "l 8 18 92 18;l 40 40 92 40;l 8 62 92 62;l 40 84 92 84",
        Icon::TurnLeft => "a 52 54 34 -120 150;f 14 28 48 6 46 44",
        Icon::TurnRight => "a 48 54 34 -60 -330;f 86 28 52 6 54 44",
        Icon::Pencil => "l 8 92 16 66 72 10 90 28 34 84 8 92;l 60 22 78 40",
        _ => "",
    }
}

/// 선으로 그린 아이콘. `r`에 꽉 차게 그린다.
pub fn icon(p: &Painter, r: Rect, i: Icon, c: Color32) {
    let r = Rect::from_center_size(r.center(), Vec2::splat(r.size().min_elem()));
    let at = |x: f32, y: f32| r.min + vec2(x, y) * r.width();
    let w = (r.width() * 0.09).max(1.4);
    let s = Stroke::new(w, c);
    let line = |v: &[(f32, f32)]| { p.add(Shape::line(v.iter().map(|q| at(q.0, q.1)).collect(), s)); };
    let fill = |v: &[(f32, f32)]| { p.add(Shape::convex_polygon(v.iter().map(|q| at(q.0, q.1)).collect(), c, Stroke::NONE)); };
    let arc = |x: f32, y: f32, k: f32, a: f32, b: f32| (0..=20).map(|n| { let t = (a + (b - a) * n as f32 / 20.0).to_radians(); (x + k * t.cos(), y + k * t.sin()) }).collect::<Vec<_>>();
    let plus = || { line(&[(0.82, 0.62), (0.82, 0.98)]); line(&[(0.64, 0.8), (1.0, 0.8)]); };
    match i {
        Icon::Play => fill(&[(0.24, 0.12), (0.88, 0.5), (0.24, 0.88)]),
        Icon::Stop => fill(&[(0.18, 0.18), (0.82, 0.18), (0.82, 0.82), (0.18, 0.82)]),
        Icon::Loop => {
            line(&arc(0.5, 0.5, 0.36, -160.0, -20.0));
            line(&arc(0.5, 0.5, 0.36, 20.0, 160.0));
            fill(&[(0.98, 0.2), (0.86, 0.52), (0.64, 0.32)]);
            fill(&[(0.02, 0.8), (0.14, 0.48), (0.36, 0.68)]);
        }
        Icon::Dots => for y in [0.16, 0.5, 0.84] { p.circle_filled(at(0.5, y), r.width() * 0.1, c); },
        Icon::Close => { line(&[(0.18, 0.18), (0.82, 0.82)]); line(&[(0.82, 0.18), (0.18, 0.82)]); }
        Icon::Image | Icon::ImagePlus => {
            let k = if i == Icon::Image { 0.0 } else { 0.1 };
            line(&[(0.06, 0.14), (0.94 - k, 0.14), (0.94 - k, 0.84 - k), (0.06, 0.84 - k), (0.06, 0.1)]);
            line(&[(0.1, 0.78 - k), (0.36, 0.48), (0.54, 0.68 - k), (0.68, 0.52), (0.9 - k, 0.74 - k)]);
            p.circle_filled(at(0.68, 0.32), r.width() * 0.07, c);
            if k > 0.0 { plus(); }
        }
        Icon::MarkerPlus => {
            let mut v = arc(0.42, 0.36, 0.28, 150.0, 390.0);
            v.push((0.42, 0.94));
            v.push(v[0]);
            line(&v);
            p.circle_filled(at(0.42, 0.36), r.width() * 0.09, c);
            plus();
        }
        Icon::DicePlus => {
            line(&[(0.1, 0.1), (0.8, 0.1), (0.8, 0.5)]);
            line(&[(0.52, 0.8), (0.1, 0.8), (0.1, 0.06)]);
            for (x, y) in [(0.28, 0.28), (0.62, 0.28), (0.45, 0.45), (0.28, 0.62)] { p.circle_filled(at(x, y), r.width() * 0.065, c); }
            plus();
        }
        Icon::Cards => {
            line(&[(0.32, 0.22), (0.32, 0.06), (0.92, 0.06), (0.92, 0.74), (0.7, 0.74)]);
            line(&[(0.08, 0.24), (0.68, 0.24), (0.68, 0.94), (0.08, 0.94), (0.08, 0.2)]);
        }
        Icon::Clock => { p.circle_stroke(at(0.5, 0.5), r.width() * 0.42, s); line(&[(0.5, 0.24), (0.5, 0.52), (0.68, 0.64)]); }
        Icon::Undo | Icon::Redo => {
            let m = |v: Vec<(f32, f32)>| if i == Icon::Undo { v } else { v.into_iter().map(|q| (1.0 - q.0, q.1)).collect() };
            line(&m([vec![(0.2, 0.36), (0.6, 0.36)], arc(0.62, 0.6, 0.24, -90.0, 90.0), vec![(0.34, 0.84)]].concat()));
            fill(&m(vec![(0.02, 0.36), (0.32, 0.12), (0.32, 0.6)]));
        }
        Icon::Speaker => { fill(&[(0.06, 0.36), (0.26, 0.36), (0.5, 0.14), (0.5, 0.86), (0.26, 0.64), (0.06, 0.64)]); line(&arc(0.5, 0.5, 0.26, -50.0, 50.0)); line(&arc(0.5, 0.5, 0.44, -50.0, 50.0)); }
        Icon::Lock => { fill(&[(0.18, 0.46), (0.82, 0.46), (0.82, 0.92), (0.18, 0.92)]); let mut v = arc(0.5, 0.34, 0.2, 180.0, 360.0); v.insert(0, (0.3, 0.5)); v.push((0.7, 0.5)); line(&v); }
        Icon::Plus => { line(&[(0.5, 0.12), (0.5, 0.88)]); line(&[(0.12, 0.5), (0.88, 0.5)]); }
        i => for part in glyph(i).split(';') {
            let mut it = part.split(' ');
            let op = it.next().unwrap_or("");
            let n: Vec<f32> = it.filter_map(|v| v.parse().ok()).collect();
            let pts: Vec<(f32, f32)> = n.chunks_exact(2).map(|c| (c[0] / 100.0, c[1] / 100.0)).collect();
            match op {
                "l" => line(&pts),
                "f" => fill(&pts),
                "o" => { p.circle_stroke(at(n[0] / 100.0, n[1] / 100.0), r.width() * n[2] / 100.0, s); }
                "d" => { p.circle_filled(at(n[0] / 100.0, n[1] / 100.0), r.width() * n[2] / 100.0, c); }
                "a" => line(&arc(n[0] / 100.0, n[1] / 100.0, n[2] / 100.0, n[3], n[4])),
                _ => {}
            }
        },
    }
}

/// 툴팁에 보일 이름과 단축키.
pub fn hint(name: &str, key: &str) -> String { if key.is_empty() { name.into() } else { format!("{name} ({key})") } }

/// 헤더 버튼의 크기.
pub const HEAD: Vec2 = vec2(40.0, 30.0);
/// 아이콘과 작은 단축키만 있는 네모 버튼. 헤더와 왼쪽 도구창이 함께 쓴다.
pub fn key_button(ui: &mut Ui, size: Vec2, i: Icon, name: &str, key: &str, about: &str, on: bool) -> Response {
    let (r, resp) = ui.allocate_exact_size(size, Sense::click());
    let live = ui.is_enabled();
    resp.widget_info(|| WidgetInfo::selected(WidgetType::Button, live, on, name));
    named(ui, name, r);
    let hot = live && (resp.hovered() || resp.has_focus());
    let (fill, ink) = match (on, hot) { (true, false) => (AMBER, INK), (true, true) => (Color32::from_rgb(0xff, 0xca, 0x4d), INK), (_, true) => (EDGE, TEXT), _ => (glass(RAISED), if live { TEXT } else { MUTED.gamma_multiply(0.45) }) };
    ui.painter().rect(r, 2.0, fill, Stroke::new(1.0_f32, if on { AMBER } else { glass(EDGE) }));
    let side = (size.y * 0.52).min(19.0);
    let shift = if key.is_empty() { Vec2::ZERO } else { vec2(-size.x * 0.09, -1.0) };
    icon(ui.painter(), Rect::from_center_size(r.center() + shift, Vec2::splat(side)), i, ink);
    if !key.is_empty() { ui.painter().text(r.right_bottom() - vec2(3.0, 1.0), Align2::RIGHT_BOTTOM, key, FontId::proportional(9.5), if on { INK } else { MUTED }); }
    let tip = if about.is_empty() { hint(name, key) } else { format!("{}\n{about}", hint(name, key)) };
    resp.on_hover_text(&tip).on_disabled_hover_text(tip)
}

/// 여럿 가운데 하나를 고르는 아이콘 줄. 바뀌었으면 참.
pub fn icon_pick<T: PartialEq + Copy>(ui: &mut Ui, v: &mut T, list: &[(T, Icon, &str)]) -> bool {
    let old = *v;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for (x, i, name) in list { if key_button(ui, vec2(40.0, 32.0), *i, name, "", "", *v == *x).clicked() { *v = *x; } }
    });
    old != *v
}

/// 이름 앞에 스위치가 붙은 한 줄. 바뀌었으면 참.
pub fn switch(ui: &mut Ui, on: &mut bool, name: &str, tip: &str) -> bool {
    ui.horizontal(|ui| { let r = toggle(ui, on, name); let l = ui.label(name); if !tip.is_empty() { l.on_hover_text(tip); } r.changed() }).inner
}

/// 펼침 메뉴의 한 줄. 오른쪽 클릭 메뉴는 아이콘이 왼쪽에, 세션 메뉴는 오른쪽에 온다.
pub struct Item<'a> { pub icon: Icon, pub name: &'a str, pub key: &'a str, pub on: bool, pub red: bool, pub right: bool }
pub fn item(icon: Icon, name: &str) -> Item<'_> { Item { icon, name, key: "", on: false, red: false, right: false } }
impl<'a> Item<'a> {
    pub fn key(self, key: &'a str) -> Self { Item { key, ..self } }
    pub fn on(self, on: bool) -> Self { Item { on, ..self } }
    pub fn red(self) -> Self { Item { red: true, ..self } }
    pub fn right(self) -> Self { Item { right: true, ..self } }
}
const ROW: f32 = 25.0;
impl Widget for Item<'_> {
    fn ui(self, ui: &mut Ui) -> Response {
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
        let live = ui.is_enabled();
        resp.widget_info(|| WidgetInfo::selected(WidgetType::Button, live, self.on, self.name));
        if live && resp.hovered() { ui.painter().rect_filled(r, 2.0, EDGE); }
        let ink = if !live { MUTED.gamma_multiply(0.5) } else if self.red { RED_TEXT } else { TEXT };
        let p = ui.painter();
        let at = if self.right { r.right_center() - vec2(16.0, 0.0) } else { r.left_center() + vec2(15.0, 0.0) };
        icon(p, Rect::from_center_size(at, Vec2::splat(14.0)), self.icon, if self.on { AMBER } else if self.red { ink } else { ink.gamma_multiply(0.8) });
        p.text(r.left_center() + vec2(if self.right { 10.0 } else { 32.0 }, 0.0), Align2::LEFT_CENTER, self.name, FontId::proportional(13.5), ink);
        let edge = r.right_center() - vec2(if self.right { 34.0 } else { 8.0 }, 0.0);
        if self.on { icon(p, Rect::from_center_size(edge - vec2(6.0, 0.0), Vec2::splat(12.0)), Icon::Check, AMBER); }
        else if !self.key.is_empty() { p.text(edge, Align2::RIGHT_CENTER, self.key, FontId::proportional(11.0), MUTED.gamma_multiply(if live { 1.0 } else { 0.5 })); }
        resp
    }
}
/// 누르면 아래로 펼쳐지는 버튼.
pub fn drop_menu(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui)) -> Response {
    // egui는 닫히는 프레임에만 안의 결과를 돌려주므로, 펼쳐져 있다는 표시는 안에서 남긴다.
    ui.menu_button(label, |ui| { ui.data_mut(|d| d.insert_temp(menu_open(), true)); add(ui) }).response
}
/// 지난 프레임에 `drop_menu`가 펼쳐져 있었으면 여기 표시가 남는다.
pub fn menu_open() -> Id { Id::new("menu open") }

/// 옆으로 더 펼쳐지는 줄.
pub fn sub_menu(ui: &mut Ui, i: Icon, name: &str, add: impl FnOnce(&mut Ui)) {
    ui.spacing_mut().button_padding.x = 32.0;
    ui.spacing_mut().interact_size.y = ROW;
    let r = ui.scope(|ui| {
        let v = &mut ui.visuals_mut().widgets;
        for w in [&mut v.inactive, &mut v.hovered, &mut v.active, &mut v.open] { w.bg_stroke = Stroke::NONE; }
        (v.inactive.weak_bg_fill, v.open.weak_bg_fill) = (Color32::TRANSPARENT, EDGE);
        ui.menu_button(RichText::new(name).size(13.5), |ui| { ui.spacing_mut().button_padding.x = 10.0; menu_style(ui, 170.0); add(ui) }).response
    }).inner;
    icon(ui.painter(), Rect::from_center_size(r.rect.left_center() + vec2(15.0, 0.0), Vec2::splat(14.0)), i, TEXT.gamma_multiply(0.8));
}
pub fn menu_style(ui: &mut Ui, w: f32) { ui.set_width(w); ui.spacing_mut().item_spacing.y = 1.0; }
/// 메뉴의 구분선.
pub fn rule(ui: &mut Ui) { let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 7.0), Sense::hover()); ui.painter().hline(r.x_range(), r.center().y, Stroke::new(1.0_f32, EDGE)); }

/// 아이콘만 있는 작은 버튼. `on`이면 노랗게 켜진다.
pub fn icon_button(ui: &mut Ui, i: Icon, tip: &str, on: bool) -> Response { icon_button_sized(ui, i, tip, on, 26.0) }
pub fn icon_button_sized(ui: &mut Ui, i: Icon, tip: &str, on: bool, side: f32) -> Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::splat(side), Sense::click());
    resp.widget_info(|| WidgetInfo::selected(WidgetType::Button, ui.is_enabled(), on, tip));
    named(ui, tip, r);
    let hot = ui.is_enabled() && (resp.hovered() || resp.has_focus());
    if hot || side > 30.0 { ui.painter().rect_filled(r, 2.0, if hot { EDGE } else { glass(RAISED) }); }
    let c = if !ui.is_enabled() { MUTED.gamma_multiply(0.5) } else if on { AMBER } else if hot { TEXT } else { MUTED };
    icon(ui.painter(), r.shrink(side * 0.24), i, c);
    resp.on_hover_text(tip)
}

/// 글자가 없는 것도 자동 검증에서 이름으로 찾을 수 있게 자리를 적어 둔다.
#[allow(unused_variables)]
pub fn named(ui: &Ui, name: &str, r: Rect) {
    #[cfg(feature = "harness")]
    if ui.is_rect_visible(r) { crate::harness::NAMED.lock().unwrap().push((name.to_string(), r.center())); }
}

/// 켜고 끄는 스위치.
pub fn toggle(ui: &mut Ui, on: &mut bool, name: &str) -> Response {
    let (r, mut resp) = ui.allocate_exact_size(vec2(42.0, 22.0), Sense::click());
    if resp.clicked() { *on = !*on; resp.mark_changed(); }
    resp.widget_info(|| WidgetInfo::selected(WidgetType::Checkbox, ui.is_enabled(), *on, name));
    named(ui, name, r);
    let t = ui.ctx().animate_bool_responsive(resp.id, *on);
    ui.painter().rect(r, 11.0, RAISED.lerp_to_gamma(AMBER, t), Stroke::new(1.0_f32, if resp.hovered() { TEXT } else { EDGE }));
    ui.painter().circle_filled(pos2(egui::lerp(r.min.x + 11.0..=r.max.x - 11.0, t), r.center().y), 8.0, if *on { INK } else { TEXT });
    resp
}

/// 배경을 깔고 그 아래의 판으로 클릭이 새지 않게 막는다.
pub fn block(ui: &mut Ui, r: Rect, id: &str) { ui.interact(r, ui.id().with(id), Sense::click_and_drag()); }

/// 오른쪽 아래(또는 왼쪽 아래)에 맞춰 한 줄로 놓는다. 폭은 지난 프레임의 것을 쓴다.
pub fn corner(ui: &mut Ui, id: &str, at: Pos2, right: bool, h: f32, plate: bool, add: impl FnOnce(&mut Ui)) -> f32 {
    let key = Id::new(("corner", id));
    let w: f32 = ui.data(|d| d.get_temp(key)).unwrap_or(1.0);
    let min = pos2(if right { at.x - w } else { at.x }, at.y - h);
    let r = Rect::from_min_size(min, vec2(w, h));
    if plate && w > 2.0 {
        ui.painter().rect_filled(r.expand2(vec2(8.0, 4.0)), 3.0, glass(INK));
        block(ui, r.expand2(vec2(8.0, 4.0)), id);
    }
    let mut child = ui.new_child(UiBuilder::new().id_salt(id).max_rect(Rect::from_min_size(min, vec2(2000.0, h))).layout(Layout::left_to_right(Align::Center)));
    child.spacing_mut().item_spacing.x = 4.0;
    // 첫 프레임에는 폭을 모르므로 자리만 재고 보이지 않게 한다.
    if w <= 1.0 { child.set_invisible(); }
    add(&mut child);
    let now = child.min_rect().width();
    if (now - w).abs() > 0.5 { ui.data_mut(|d| d.insert_temp(key, now.max(1.1))); ui.ctx().request_repaint(); }
    now
}
