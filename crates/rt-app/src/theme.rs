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
    let fill = PANEL.gamma_multiply(0.5 + 0.49 * n as f32 / 100.0);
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
pub fn tile(ui: &mut Ui, size: Vec2, name: &str, caption: &str, on: bool) -> Response { draw_tile(ui, size, name, caption, on, size.y > 110.0) }
/// 글자를 가운데 둔 메뉴 타일.
pub fn menu_tile(ui: &mut Ui, size: Vec2, name: &str, caption: &str, on: bool) -> Response { draw_tile(ui, size, name, caption, on, false) }

fn draw_tile(ui: &mut Ui, size: Vec2, name: &str, caption: &str, on: bool, big: bool) -> Response {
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
pub enum Icon { Play, Stop, Loop, Dots, Close, Image, ImagePlus, MarkerPlus, DicePlus, Cards, Clock, Undo, Redo, Speaker, Lock, Plus }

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
    }
}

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
