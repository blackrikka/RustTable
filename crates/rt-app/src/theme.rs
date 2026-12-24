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
        (false, true) => (EDGE, TEXT, AMBER),
        (false, false) => (RAISED, if live { TEXT } else { MUTED.gamma_multiply(0.6) }, MUTED.gamma_multiply(if live { 0.85 } else { 0.5 })),
    };
    cut_plate(p, r, if big { 18.0 } else { 9.0 }, fill, if on { AMBER } else { EDGE });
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
    ui.painter().rect(r, 0.0, PANEL, Stroke::new(1.0_f32, EDGE));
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
