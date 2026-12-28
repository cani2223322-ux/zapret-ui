use egui::{
    Align2, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Frame, Margin,
    Painter, Pos2, Rect, Response, Sense, Shape, Stroke, StrokeKind, Ui, Vec2,
};
use std::f32::consts::{PI, TAU};
use std::sync::Arc;

pub const BG_DEEP: Color32 = Color32::from_rgb(11, 14, 20);
pub const BG_TITLEBAR: Color32 = Color32::from_rgb(11, 14, 21);
pub const BG_TABS: Color32 = Color32::from_rgb(13, 17, 25);
pub const CARD_BG: Color32 = Color32::from_rgb(20, 26, 38);
pub const CARD_BORDER: Color32 = Color32::from_rgba_premultiplied(44, 53, 70, 255);
pub const INPUT_BG: Color32 = Color32::from_rgb(12, 16, 24);
pub const MODAL_BG: Color32 = Color32::from_rgb(16, 23, 36);

pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(243, 246, 251);
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(154, 164, 182);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(105, 116, 137);

pub const ACCENT_ACTIVE: Color32 = Color32::from_rgb(16, 185, 129);
pub const ACCENT_ACTIVE_BRIGHT: Color32 = Color32::from_rgb(34, 197, 94);
pub const ACCENT_MINT: Color32 = Color32::from_rgb(110, 231, 183);

pub const ACCENT_TESTING: Color32 = Color32::from_rgb(56, 189, 248);
pub const ACCENT_SKY: Color32 = Color32::from_rgb(125, 211, 252);

pub const ACCENT_WARN: Color32 = Color32::from_rgb(245, 158, 11);
pub const ACCENT_AMBER: Color32 = Color32::from_rgb(252, 211, 77);

pub const ACCENT_ERROR: Color32 = Color32::from_rgb(239, 68, 68);
pub const ACCENT_ROSE: Color32 = Color32::from_rgb(252, 165, 165);

pub const ACCENT_IDLE: Color32 = Color32::from_rgb(100, 116, 139);
pub const DISCORD_BLUE: Color32 = Color32::from_rgb(129, 140, 248);
pub const YOUTUBE_RED: Color32 = Color32::from_rgb(248, 113, 113);

pub fn install_fonts_and_style(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();

    // Подгружаем нативные шрифты Windows для чёткой кириллицы (Segoe UI + Consolas).
    if let Ok(bytes) = std::fs::read(r"C:\Windows\Fonts\segoeui.ttf") {
        fonts.font_data.insert(
            "segoe_ui".to_owned(),
            Arc::new(FontData::from_owned(bytes)),
        );
        fonts
            .families
            .entry(FontFamily::Proportional)
            .or_default()
            .insert(0, "segoe_ui".to_owned());
    }
    if let Ok(bytes) = std::fs::read(r"C:\Windows\Fonts\consola.ttf") {
        fonts.font_data.insert(
            "consolas".to_owned(),
            Arc::new(FontData::from_owned(bytes)),
        );
        fonts
            .families
            .entry(FontFamily::Monospace)
            .or_default()
            .insert(0, "consolas".to_owned());
    }
    ctx.set_fonts(fonts);

    ctx.set_theme(egui::Theme::Dark);
    let mut style = (*ctx.style_of(egui::Theme::Dark)).clone();
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = BG_DEEP;
    visuals.window_fill = MODAL_BG;
    visuals.faint_bg_color = Color32::from_rgb(16, 21, 31);
    visuals.extreme_bg_color = INPUT_BG;
    visuals.override_text_color = Some(TEXT_PRIMARY);
    visuals.window_stroke = Stroke::new(1.0, CARD_BORDER);
    visuals.window_corner_radius = CornerRadius::same(14);
    visuals.selection.bg_fill = Color32::from_rgba_unmultiplied(16, 185, 129, 64);
    visuals.selection.stroke = Stroke::new(1.0, ACCENT_ACTIVE);

    visuals.widgets.noninteractive.bg_fill = CARD_BG;
    visuals.widgets.noninteractive.weak_bg_fill = CARD_BG;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, CARD_BORDER);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(9);

    visuals.widgets.inactive.bg_fill = Color32::from_rgb(24, 31, 45);
    visuals.widgets.inactive.weak_bg_fill = Color32::from_rgb(24, 31, 45);
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, Color32::from_rgb(48, 58, 76));
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(9);

    visuals.widgets.hovered.bg_fill = Color32::from_rgb(32, 42, 60);
    visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(32, 42, 60);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, Color32::from_rgb(72, 86, 110));
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(9);

    // В egui 0.38 strong_text_color берётся из widgets.active.fg_stroke — оставляем белым TEXT_PRIMARY!
    visuals.widgets.active.bg_fill = Color32::from_rgb(24, 48, 45);
    visuals.widgets.active.weak_bg_fill = Color32::from_rgb(24, 48, 45);
    visuals.widgets.active.bg_stroke = Stroke::new(1.0, ACCENT_ACTIVE);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    visuals.widgets.active.corner_radius = CornerRadius::same(9);

    visuals.popup_shadow = egui::Shadow {
        offset: [0, 8],
        blur: 20,
        spread: 0,
        color: Color32::from_black_alpha(150),
    };

    style.visuals = visuals;
    style.spacing.item_spacing = Vec2::new(8.0, 8.0);
    style.spacing.button_padding = Vec2::new(10.0, 5.0);
    style.spacing.scroll.bar_width = 6.0;
    style.spacing.scroll.floating = true;
    ctx.set_style_of(egui::Theme::Dark, style);
}

pub fn state_accent(state: &str) -> Color32 {
    match state {
        "running" => ACCENT_ACTIVE,
        "starting" => ACCENT_WARN,
        "testing" => ACCENT_TESTING,
        "error" => ACCENT_ERROR,
        _ => ACCENT_IDLE,
    }
}

pub fn glass_card_frame(border_tint: Option<Color32>) -> Frame {
    Frame::new()
        .fill(CARD_BG)
        .stroke(Stroke::new(1.0, border_tint.unwrap_or(CARD_BORDER)))
        .corner_radius(CornerRadius::same(13))
        .inner_margin(Margin::symmetric(12, 10))
}

/// Рисует стеклянную карточку строго на всю доступную ширину.
pub fn glass_card_full<R>(
    ui: &mut Ui,
    border_tint: Option<Color32>,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<R> {
    let full_w = ui.available_width();
    glass_card_frame(border_tint).show(ui, |ui| {
        ui.set_width((full_w - 24.0).max(80.0));
        add_contents(ui)
    })
}

/// Мягкое фоновое свечение верхней части окна под текущее состояние обхода.
pub fn paint_ambient_backdrop(painter: &Painter, rect: Rect, state: &str) {
    painter.rect_filled(rect, 0.0, BG_DEEP);
    let accent = state_accent(state);
    let top_center = Pos2::new(rect.center().x, rect.top() + 55.0);
    let layers = [(220.0, 10u8), (165.0, 14u8), (115.0, 18u8), (70.0, 20u8)];
    for (r, alpha) in layers {
        let c = Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), alpha);
        painter.circle_filled(top_center, r, c);
    }

    // Нежное голубое свечение снизу справа
    let bottom_right = Pos2::new(rect.right() - 25.0, rect.bottom() + 20.0);
    for (r, alpha) in [(170.0, 8u8), (110.0, 10u8)] {
        let c = Color32::from_rgba_unmultiplied(56, 189, 248, alpha);
        painter.circle_filled(bottom_right, r, c);
    }

    // Тонкая внутренняя рамка безрамочного окна
    painter.rect_stroke(
        rect.shrink(0.5),
        CornerRadius::ZERO,
        Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 22)),
        StrokeKind::Inside,
    );
}

/// Векторная иконка кнопки питания (power symbol).
pub fn paint_power_icon(painter: &Painter, center: Pos2, radius: f32, stroke_w: f32, color: Color32) {
    // Вертикальная черта сверху
    painter.line_segment(
        [
            Pos2::new(center.x, center.y - radius * 1.05),
            Pos2::new(center.x, center.y - radius * 0.12),
        ],
        Stroke::new(stroke_w, color),
    );
    // Разомкнутая дуга (от -55° до +235° относительно верха)
    let start_angle = -PI * 0.5 + 0.62;
    let end_angle = start_angle + TAU - 1.24;
    paint_arc(painter, center, radius, start_angle, end_angle, stroke_w, color, 40);
}

pub fn paint_arc(
    painter: &Painter,
    center: Pos2,
    radius: f32,
    start_angle: f32,
    end_angle: f32,
    stroke_w: f32,
    color: Color32,
    segments: usize,
) {
    let mut pts = Vec::with_capacity(segments + 1);
    for i in 0..=segments {
        let t = i as f32 / segments as f32;
        let a = start_angle + (end_angle - start_angle) * t;
        pts.push(Pos2::new(center.x + radius * a.cos(), center.y + radius * a.sin()));
    }
    painter.add(Shape::line(pts, Stroke::new(stroke_w, color)));
}

/// Большая анимированная круглая кнопка питания в стиле оригинального Zapret UI.
pub fn paint_power_stage(
    ui: &mut Ui,
    proc_state: &str,
    disabled: bool,
    time: f64,
) -> Response {
    let size = Vec2::splat(134.0);
    let (rect, response) = ui.allocate_exact_size(
        size,
        if disabled { Sense::hover() } else { Sense::click() },
    );

    if !disabled && response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }

    let painter = ui.painter();
    let center = rect.center();
    let accent = state_accent(proc_state);

    // 1. Внешний мягкий ореол (halo) с плавной пульсацией при активных состояниях
    let pulse = match proc_state {
        "running" => ((time * 2.2).sin() as f32) * 0.5 + 0.5,
        "starting" | "testing" => ((time * 5.2).sin() as f32) * 0.5 + 0.5,
        _ => 0.25,
    };
    let halo_r = 66.0 + pulse * 7.0;
    for (mult, alpha) in [(1.08, 12u8), (0.94, 20u8), (0.82, 28u8)] {
        let a = ((alpha as f32) * (0.7 + 0.45 * pulse)) as u8;
        painter.circle_filled(
            center,
            halo_r * mult,
            Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), a),
        );
    }

    // 2. Внешнее кольцо и вращающийся спиннер при starting / testing
    let ring_r = 64.0;
    let ring_color = match proc_state {
        "running" => Color32::from_rgba_unmultiplied(34, 197, 94, 125),
        "starting" => Color32::from_rgba_unmultiplied(245, 158, 11, 70),
        "testing" => Color32::from_rgba_unmultiplied(56, 189, 248, 65),
        "error" => Color32::from_rgba_unmultiplied(239, 68, 68, 140),
        _ => Color32::from_rgba_unmultiplied(255, 255, 255, 24),
    };
    painter.circle_stroke(center, ring_r, Stroke::new(1.6, ring_color));

    if proc_state == "starting" || proc_state == "testing" {
        let speed = if proc_state == "testing" { 5.4 } else { 4.8 };
        let base_a = (time as f32) * speed;
        paint_arc(painter, center, ring_r, base_a, base_a + PI * 0.65, 2.5, accent, 28);
        if proc_state == "testing" {
            paint_arc(
                painter,
                center,
                ring_r,
                base_a + PI,
                base_a + PI * 1.45,
                2.2,
                ACCENT_ACTIVE,
                20,
            );
        }
    }

    // 3. Основной круг кнопки (с лёгким scale при наведении/нажатии)
    let scale = if !disabled && response.is_pointer_button_down_on() {
        0.965
    } else if !disabled && response.hovered() {
        1.03
    } else {
        1.0
    };
    let btn_r = 56.0 * scale;

    let (btn_fill, btn_border, icon_color) = match proc_state {
        "running" => (
            Color32::from_rgb(15, 42, 36),
            Color32::from_rgba_unmultiplied(34, 197, 94, 165),
            Color32::from_rgb(52, 211, 153),
        ),
        "starting" => (
            Color32::from_rgb(33, 28, 18),
            Color32::from_rgba_unmultiplied(245, 158, 11, 145),
            Color32::from_rgb(251, 191, 36),
        ),
        "testing" => (
            Color32::from_rgb(16, 33, 48),
            Color32::from_rgba_unmultiplied(56, 189, 248, 150),
            ACCENT_SKY,
        ),
        "error" => (
            Color32::from_rgb(41, 19, 24),
            Color32::from_rgba_unmultiplied(239, 68, 68, 155),
            Color32::from_rgb(248, 113, 113),
        ),
        _ => (
            Color32::from_rgb(20, 27, 40),
            if !disabled && response.hovered() {
                Color32::from_rgba_unmultiplied(255, 255, 255, 70)
            } else {
                Color32::from_rgba_unmultiplied(255, 255, 255, 38)
            },
            Color32::from_rgb(203, 213, 225),
        ),
    };

    // Тень под кнопкой
    painter.circle_filled(
        center + Vec2::new(0.0, 4.0),
        btn_r + 1.0,
        Color32::from_black_alpha(95),
    );
    painter.circle_filled(center, btn_r, btn_fill);
    painter.circle_stroke(center, btn_r, Stroke::new(1.3, btn_border));

    // Внутренний круг-блик
    let inner_r = 44.0 * scale;
    painter.circle_filled(
        center,
        inner_r,
        Color32::from_rgba_unmultiplied(255, 255, 255, 8),
    );
    painter.circle_stroke(
        center,
        inner_r,
        Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 16)),
    );

    // Иконка питания с мягким свечением
    paint_power_icon(
        painter,
        center,
        14.0 * scale,
        5.0,
        Color32::from_rgba_unmultiplied(icon_color.r(), icon_color.g(), icon_color.b(), 42),
    );
    paint_power_icon(painter, center, 14.0 * scale, 3.0, icon_color);

    response
}

#[derive(Clone, Copy)]
pub enum BtnKind {
    Normal,
    Accent,
    Danger,
}

pub fn action_button(ui: &mut Ui, label: &str, kind: BtnKind, enabled: bool) -> Response {
    let (fill, stroke, text) = match kind {
        BtnKind::Normal => (
            Color32::from_rgb(26, 33, 47),
            Color32::from_rgb(54, 65, 85),
            TEXT_PRIMARY,
        ),
        BtnKind::Accent => (
            Color32::from_rgba_unmultiplied(16, 185, 129, 44),
            Color32::from_rgba_unmultiplied(16, 185, 129, 118),
            ACCENT_MINT,
        ),
        BtnKind::Danger => (
            Color32::from_rgba_unmultiplied(239, 68, 68, 38),
            Color32::from_rgba_unmultiplied(239, 68, 68, 110),
            ACCENT_ROSE,
        ),
    };

    let btn = egui::Button::new(egui::RichText::new(label).size(12.0).color(if enabled {
        text
    } else {
        TEXT_MUTED
    }))
    .fill(if enabled {
        fill
    } else {
        Color32::from_rgb(20, 25, 36)
    })
    .stroke(Stroke::new(
        1.0,
        if enabled { stroke } else { CARD_BORDER },
    ))
    .corner_radius(CornerRadius::same(8))
    .min_size(Vec2::new(0.0, 29.0));

    ui.add_enabled(enabled, btn)
}

/// Сегментированный переключатель в одну строку на всю доступную ширину.
pub fn segmented_control<'a>(
    ui: &mut Ui,
    id_salt: &str,
    options: &[(&'a str, &'a str)], // (value, label)
    current: &str,
    enabled: bool,
) -> Option<&'a str> {
    let mut clicked: Option<&'a str> = None;
    let avail_w = ui.available_width().max(120.0);
    let count = options.len().max(1) as f32;

    Frame::new()
        .fill(INPUT_BG)
        .stroke(Stroke::new(1.0, CARD_BORDER))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(3))
        .show(ui, |ui| {
            ui.push_id(id_salt, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    let inner_w = (avail_w - 8.0 - (count - 1.0) * 4.0).max(60.0);
                    let item_w = inner_w / count;

                    for &(val, label) in options {
                        let active = val == current;
                        let (fill, stroke, text_c) = if active {
                            (
                                Color32::from_rgba_unmultiplied(16, 185, 129, 48),
                                Stroke::new(
                                    1.0,
                                    Color32::from_rgba_unmultiplied(16, 185, 129, 120),
                                ),
                                ACCENT_MINT,
                            )
                        } else {
                            (Color32::TRANSPARENT, Stroke::NONE, TEXT_SECONDARY)
                        };

                        let btn = egui::Button::new(
                            egui::RichText::new(label)
                                .size(12.0)
                                .color(if enabled { text_c } else { TEXT_MUTED }),
                        )
                        .fill(fill)
                        .stroke(stroke)
                        .corner_radius(CornerRadius::same(7))
                        .min_size(Vec2::new(item_w, 28.0));

                        let resp = ui.add_enabled(enabled, btn);
                        if resp.clicked() && !active {
                            clicked = Some(val);
                        }
                    }
                });
            });
        });

    clicked
}

/// Тумблер в стиле iOS/Windows 11.
pub fn toggle_switch(ui: &mut Ui, on: &mut bool, enabled: bool) -> Response {
    let desired = Vec2::new(40.0, 22.0);
    let (rect, mut response) = ui.allocate_exact_size(
        desired,
        if enabled { Sense::click() } else { Sense::hover() },
    );
    if enabled && response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    if enabled && response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }

    let how_on = ui.ctx().animate_bool_responsive(response.id, *on);
    let painter = ui.painter();
    let radius = rect.height() * 0.5;

    let bg = if *on {
        Color32::from_rgba_unmultiplied(16, 185, 129, 95)
    } else {
        Color32::from_rgba_unmultiplied(255, 255, 255, 36)
    };
    let border = if *on {
        Color32::from_rgba_unmultiplied(16, 185, 129, 165)
    } else {
        Color32::from_rgba_unmultiplied(255, 255, 255, 32)
    };
    painter.rect_filled(rect, CornerRadius::same(radius as u8), bg);
    painter.rect_stroke(
        rect,
        CornerRadius::same(radius as u8),
        Stroke::new(1.0, border),
        StrokeKind::Inside,
    );

    let knob_x = egui::lerp((rect.left() + radius)..=(rect.right() - radius), how_on);
    let knob_color = if *on { ACCENT_MINT } else { Color32::from_rgb(226, 232, 240) };
    painter.circle_filled(Pos2::new(knob_x, rect.center().y), radius - 3.0, knob_color);

    response
}

/// Компактная круглая/скруглённая кнопка в шапке окна.
pub fn titlebar_icon_button(
    ui: &mut Ui,
    kind: TitleBtnIcon,
    tooltip: &str,
    is_close: bool,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(30.0, 26.0), Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let painter = ui.painter();
    if resp.hovered() {
        let bg = if is_close {
            Color32::from_rgba_unmultiplied(239, 68, 68, 220)
        } else {
            Color32::from_rgba_unmultiplied(255, 255, 255, 24)
        };
        painter.rect_filled(rect, CornerRadius::same(6), bg);
    }

    let color = if resp.hovered() && is_close {
        Color32::WHITE
    } else if resp.hovered() {
        TEXT_PRIMARY
    } else {
        TEXT_SECONDARY
    };
    let c = rect.center();
    let stroke = Stroke::new(1.4, color);

    match kind {
        TitleBtnIcon::Info => {
            painter.circle_stroke(c, 5.8, Stroke::new(1.3, color));
            painter.circle_filled(Pos2::new(c.x, c.y - 2.4), 0.9, color);
            painter.line_segment([Pos2::new(c.x, c.y - 0.5), Pos2::new(c.x, c.y + 3.0)], stroke);
        }
        TitleBtnIcon::Minimize => {
            painter.line_segment([Pos2::new(c.x - 4.5, c.y), Pos2::new(c.x + 4.5, c.y)], stroke);
        }
        TitleBtnIcon::Close => {
            painter.line_segment(
                [Pos2::new(c.x - 3.8, c.y - 3.8), Pos2::new(c.x + 3.8, c.y + 3.8)],
                stroke,
            );
            painter.line_segment(
                [Pos2::new(c.x + 3.8, c.y - 3.8), Pos2::new(c.x - 3.8, c.y + 3.8)],
                stroke,
            );
        }
    }

    resp.on_hover_text(tooltip)
}

pub enum TitleBtnIcon {
    Info,
    Minimize,
    Close,
}

/// Бейдж-иконка сервиса (Discord / YouTube) в карточке статуса.
pub fn paint_service_badge(ui: &mut Ui, is_discord: bool) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::hover());
    let painter = ui.painter();
    let (bg, border, fg, glyph) = if is_discord {
        (
            Color32::from_rgba_unmultiplied(88, 101, 242, 42),
            Color32::from_rgba_unmultiplied(129, 140, 248, 72),
            DISCORD_BLUE,
            "D",
        )
    } else {
        (
            Color32::from_rgba_unmultiplied(239, 68, 68, 38),
            Color32::from_rgba_unmultiplied(248, 113, 113, 72),
            YOUTUBE_RED,
            "▶",
        )
    };
    painter.rect_filled(rect, CornerRadius::same(8), bg);
    painter.rect_stroke(rect, CornerRadius::same(8), Stroke::new(1.0, border), StrokeKind::Inside);
    if is_discord {
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            glyph,
            FontId::proportional(14.0),
            fg,
        );
    } else {
        // Аккуратный треугольник Play по центру
        let c = rect.center();
        let pts = vec![
            Pos2::new(c.x - 3.2, c.y - 4.8),
            Pos2::new(c.x - 3.2, c.y + 4.8),
            Pos2::new(c.x + 5.2, c.y),
        ];
        painter.add(Shape::convex_polygon(pts, fg, Stroke::NONE));
    }
}

pub fn status_dot(ui: &mut Ui, color: Color32, size: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size + 4.0), Sense::hover());
    let painter = ui.painter();
    painter.circle_filled(
        rect.center(),
        size * 0.72,
        Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 65),
    );
    painter.circle_filled(rect.center(), size * 0.48, color);
}

/// Компактный бейдж-пилюля фиксированной высоты (не растягивается в horizontal_centered).
pub fn pill_badge(ui: &mut Ui, text: &str, bg: Color32, border: Color32, fg: Color32) {
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), FontId::proportional(10.5), fg);
    let size = Vec2::new(galley.size().x + 14.0, 20.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(10), bg);
    if border != Color32::TRANSPARENT {
        painter.rect_stroke(
            rect,
            CornerRadius::same(10),
            Stroke::new(1.0, border),
            StrokeKind::Inside,
        );
    }
    painter.galley(
        Pos2::new(
            rect.center().x - galley.size().x * 0.5,
            rect.center().y - galley.size().y * 0.5,
        ),
        galley,
        fg,
    );
}

/// Маленькая векторная иконка предупреждения (треугольник с `!`) вместо Unicode-квадрата.
pub fn paint_warn_icon(ui: &mut Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(15.0), Sense::hover());
    let p = ui.painter();
    let c = rect.center();
    let top = Pos2::new(c.x, rect.top() + 1.5);
    let bl = Pos2::new(rect.left() + 1.2, rect.bottom() - 1.5);
    let br = Pos2::new(rect.right() - 1.2, rect.bottom() - 1.5);
    p.add(Shape::closed_line(vec![top, br, bl], Stroke::new(1.4, color)));
    p.line_segment(
        [Pos2::new(c.x, c.y - 2.0), Pos2::new(c.x, c.y + 1.8)],
        Stroke::new(1.5, color),
    );
    p.circle_filled(Pos2::new(c.x, c.y + 4.1), 0.9, color);
}

/// Маленькая векторная 5-конечная звёздочка (замена символа `U+2605`, отсутствующего в Segoe UI).
pub fn paint_star_icon(ui: &mut Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
    let c = rect.center();
    let r_out = 5.2_f32;
    let r_in = 2.2_f32;
    let mut pts = Vec::with_capacity(10);
    for i in 0..10 {
        let a = (i as f32) * (PI / 5.0) - PI * 0.5;
        let r = if i % 2 == 0 { r_out } else { r_in };
        pts.push(Pos2::new(c.x + r * a.cos(), c.y + r * a.sin()));
    }
    ui.painter().add(Shape::convex_polygon(pts, color, Stroke::NONE));
}

/// Маленькая векторная иконка папки вместо Unicode-эмодзи.
pub fn paint_folder_icon(ui: &mut Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
    let p = ui.painter();
    let body = Rect::from_min_max(
        Pos2::new(rect.left() + 1.0, rect.top() + 4.2),
        Pos2::new(rect.right() - 1.0, rect.bottom() - 1.5),
    );
    let tab = Rect::from_min_max(
        Pos2::new(rect.left() + 1.0, rect.top() + 2.2),
        Pos2::new(rect.left() + 6.5, rect.top() + 4.8),
    );
    p.rect_stroke(tab, CornerRadius::same(1), Stroke::new(1.2, color), StrokeKind::Inside);
    p.rect_stroke(body, CornerRadius::same(2), Stroke::new(1.2, color), StrokeKind::Inside);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TabIcon {
    Home,
    Telegram,
    Filters,
    Lists,
    Tools,
}

fn paint_tab_icon(painter: &Painter, center: Pos2, icon: TabIcon, color: Color32) {
    let stroke = Stroke::new(1.3, color);
    match icon {
        TabIcon::Home => {
            // Аккуратный символ питания 11×11
            painter.line_segment(
                [Pos2::new(center.x, center.y - 5.2), Pos2::new(center.x, center.y - 0.8)],
                stroke,
            );
            let start = -PI * 0.5 + 0.68;
            let end = start + TAU - 1.36;
            paint_arc(painter, center, 4.6, start, end, 1.3, color, 20);
        }
        TabIcon::Telegram => {
            // Векторный бумажный самолётик
            let tip = Pos2::new(center.x + 5.2, center.y - 4.0);
            let left = Pos2::new(center.x - 5.2, center.y + 0.2);
            let tail = Pos2::new(center.x + 1.8, center.y + 4.4);
            let fold = Pos2::new(center.x - 0.8, center.y + 1.3);
            painter.add(Shape::closed_line(vec![tip, tail, fold, left], Stroke::new(1.2, color)));
            painter.line_segment([tip, fold], Stroke::new(1.1, color));
        }
        TabIcon::Filters => {
            // Три горизонтальных ползунка
            for (dy, knob_dx) in [(-3.6_f32, -2.0_f32), (0.0, 2.2), (3.6, -1.0)] {
                painter.line_segment(
                    [
                        Pos2::new(center.x - 5.0, center.y + dy),
                        Pos2::new(center.x + 5.0, center.y + dy),
                    ],
                    stroke,
                );
                painter.circle_filled(Pos2::new(center.x + knob_dx, center.y + dy), 1.5, color);
            }
        }
        TabIcon::Lists => {
            // Три строки списка
            painter.line_segment(
                [Pos2::new(center.x - 4.8, center.y - 3.5), Pos2::new(center.x + 4.8, center.y - 3.5)],
                stroke,
            );
            painter.line_segment(
                [Pos2::new(center.x - 4.8, center.y), Pos2::new(center.x + 4.8, center.y)],
                stroke,
            );
            painter.line_segment(
                [Pos2::new(center.x - 4.8, center.y + 3.5), Pos2::new(center.x + 1.8, center.y + 3.5)],
                stroke,
            );
        }
        TabIcon::Tools => {
            // Компактная шестерёнка (кольцо + 6 зубцов)
            let r_in = 3.1;
            let r_out = 5.1;
            for i in 0..6 {
                let a = (i as f32) * TAU / 6.0 - PI * 0.5;
                let p1 = Pos2::new(center.x + r_in * a.cos(), center.y + r_in * a.sin());
                let p2 = Pos2::new(center.x + r_out * a.cos(), center.y + r_out * a.sin());
                painter.line_segment([p1, p2], Stroke::new(1.5, color));
            }
            painter.circle_stroke(center, 3.0, Stroke::new(1.3, color));
            painter.circle_filled(center, 1.0, color);
        }
    }
}

/// Кнопка верхней вкладки с векторной мини-иконкой и опциональной точкой-индикатором.
pub fn nav_tab_button(
    ui: &mut Ui,
    icon: TabIcon,
    label: &str,
    active: bool,
    width: f32,
    badge_color: Option<Color32>,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 30.0), Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }

    let painter = ui.painter();
    let (fill, stroke, text_c) = if active {
        (
            Color32::from_rgba_unmultiplied(255, 255, 255, 22),
            Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 34)),
            TEXT_PRIMARY,
        )
    } else if resp.hovered() {
        (
            Color32::from_rgba_unmultiplied(255, 255, 255, 11),
            Stroke::NONE,
            TEXT_PRIMARY,
        )
    } else {
        (Color32::TRANSPARENT, Stroke::NONE, TEXT_SECONDARY)
    };

    painter.rect_filled(rect, CornerRadius::same(8), fill);
    if stroke != Stroke::NONE {
        painter.rect_stroke(rect, CornerRadius::same(8), stroke, StrokeKind::Inside);
    }

    let galley = painter.layout_no_wrap(label.to_string(), FontId::proportional(10.8), text_c);
    let icon_w = 10.5;
    let gap = 3.5;
    let total_w = icon_w + gap + galley.size().x;
    let start_x = rect.center().x - total_w * 0.5;
    let icon_center = Pos2::new(start_x + icon_w * 0.5, rect.center().y);
    paint_tab_icon(painter, icon_center, icon, text_c);
    painter.galley(
        Pos2::new(start_x + icon_w + gap, rect.center().y - galley.size().y * 0.5),
        galley,
        text_c,
    );

    if let Some(bc) = badge_color {
        let dot_pos = Pos2::new(rect.right() - 6.0, rect.top() + 6.5);
        painter.circle_filled(
            dot_pos,
            3.8,
            Color32::from_rgba_unmultiplied(bc.r(), bc.g(), bc.b(), 68),
        );
        painter.circle_filled(dot_pos, 2.4, bc);
    }

    resp
}
