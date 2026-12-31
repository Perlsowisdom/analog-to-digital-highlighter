//! Colours, letters, signs and controls. The sizes and colours are those of core/page.html.

use eframe::egui::text::{LayoutJob, TextFormat, TextWrapping};
use eframe::egui::{
    self, vec2, Align, Align2, Color32, Context, CornerRadius, CursorIcon, FontData, FontDefinitions, FontFamily, FontId,
    Frame, Id, Layout, Margin, Painter, Pos2, Rect, Response, Role, Sense, Shape, Stroke, StrokeKind, Ui, UiBuilder,
    Visuals, WidgetInfo,
};
use kurbo::{BezPath, PathEl};
use std::sync::Arc;

pub struct Colors {
    pub bg: Color32,
    pub panel: Color32,
    pub fg: Color32,
    pub muted: Color32,
    pub line: Color32,
    pub accent: Color32,
    pub on_accent: Color32,
    pub ok: Color32,
    pub ok_bg: Color32,
    pub warn: Color32,
    pub warn_bg: Color32,
    pub bad: Color32,
    pub mark: Color32,
    pub well: Color32,
    pub well_on: Color32,
    pub soft: Color32,
    pub on_soft: Color32,
    pub track: Color32,
    pub knob: Color32,
    pub shade: Color32,
}

const fn c(rgb: u32) -> Color32 {
    Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

const LIGHT: Colors = Colors {
    bg: c(0xffffff),
    panel: c(0xf1f4f5),
    fg: c(0x172023),
    muted: c(0x546065),
    line: c(0xd6dddf),
    accent: c(0x0f6068),
    on_accent: c(0xffffff),
    ok: c(0x1f6b3b),
    ok_bg: c(0xdff1e5),
    warn: c(0x7d4a00),
    warn_bg: c(0xffe9cc),
    bad: c(0xa12a2a),
    mark: c(0xffe45c),
    well: c(0xe3e9eb),
    well_on: c(0xffffff),
    soft: c(0xd5ecee),
    on_soft: c(0x0b4d54),
    track: c(0x7b888d),
    knob: c(0xffffff),
    shade: Color32::from_black_alpha(128),
};

const DARK: Colors = Colors {
    bg: c(0x111415),
    panel: c(0x1c2123),
    fg: c(0xedf1f2),
    muted: c(0xa6b1b5),
    line: c(0x333b3e),
    accent: c(0x7ad3d6),
    on_accent: c(0x08292c),
    ok: c(0x9bd8ab),
    ok_bg: c(0x1e3626),
    warn: c(0xf5bd7a),
    warn_bg: c(0x40290f),
    bad: c(0xf2a3a3),
    mark: c(0x6e5a00),
    well: c(0x2a3134),
    well_on: c(0x3d474b),
    soft: c(0x1d3d40),
    on_soft: c(0xa5e6e8),
    track: c(0x79868b),
    knob: c(0x111415),
    shade: Color32::from_black_alpha(153),
};

pub fn colors(ui: &Ui) -> &'static Colors {
    if ui.visuals().dark_mode {
        &DARK
    } else {
        &LIGHT
    }
}

// ---- letters ----

pub const SMALL: f32 = 13.0;
pub const MEDIUM: f32 = 15.0;
pub const LARGE: f32 = 17.0;
pub const TITLE: f32 = 24.0;
/// The height of controls.
pub const TAP: f32 = 40.0;

pub fn normal(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

pub fn strong(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("strong".into()))
}

pub fn reading(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("reading".into()))
}

/// The computer's own letters. What they lack, egui finds in its other fonts.
fn fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    let folder = std::env::var_os("SystemRoot").map_or("C:/Windows".into(), std::path::PathBuf::from).join("Fonts");
    for (name, file) in [("normal", "segoeui.ttf"), ("strong", "seguisb.ttf"), ("reading", "georgia.ttf")] {
        if let Ok(data) = std::fs::read(folder.join(file)) {
            fonts.font_data.insert(name.into(), Arc::new(FontData::from_owned(data)));
        }
    }
    let there = |names: &[&str]| -> Vec<String> {
        names.iter().filter(|n| fonts.font_data.contains_key(**n)).map(|n| n.to_string()).collect()
    };
    let (normal, strong, reading) = (there(&["normal"]), there(&["strong", "normal"]), there(&["reading", "normal"]));
    let others = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    for (family, own) in [
        (FontFamily::Proportional, normal),
        (FontFamily::Name("strong".into()), strong),
        (FontFamily::Name("reading".into()), reading),
    ] {
        fonts.families.insert(family, own.into_iter().chain(others.clone()).collect());
    }
    fonts
}

pub fn set_up(ctx: &Context) {
    ctx.set_fonts(fonts());
    for (theme, colors, mut visuals) in
        [(egui::Theme::Light, &LIGHT, Visuals::light()), (egui::Theme::Dark, &DARK, Visuals::dark())]
    {
        visuals.override_text_color = Some(colors.fg);
        visuals.panel_fill = colors.bg;
        visuals.window_fill = colors.bg;
        visuals.extreme_bg_color = colors.panel;
        visuals.selection.bg_fill = if visuals.dark_mode { c(0x2f6166) } else { c(0xb5dde0) };
        visuals.selection.stroke = Stroke::new(1.0, colors.fg);
        visuals.text_cursor.stroke = Stroke::new(1.5, colors.fg);
        ctx.set_visuals_of(theme, visuals);
    }
    ctx.all_styles_mut(|style| {
        style.override_font_id = Some(normal(MEDIUM));
        style.spacing.item_spacing = vec2(8.0, 8.0);
        style.spacing.scroll = egui::style::ScrollStyle::floating();
        style.interaction.selectable_labels = false;
    });
}

// ---- signs ----

#[derive(Clone, Copy, PartialEq)]
pub enum Sign {
    Back,
    Go,
    Gear,
    Search,
    Check,
    Pen,
    Note,
    X,
    Warn,
    Keys,
    File,
    Again,
    Help,
    Clock,
    Book,
}

impl Sign {
    /// Drawn on 24 by 24, as in the page.
    fn path(self) -> &'static str {
        match self {
            Sign::Back => "M15 5l-7 7 7 7",
            Sign::Go => "M9 5l7 7-7 7",
            Sign::Gear => "M4 7h9M17 7h3M4 17h3M11 17h9M17 7a2 2 0 1 1-4 0a2 2 0 1 1 4 0M11 17a2 2 0 1 1-4 0a2 2 0 1 1 4 0",
            Sign::Search => "M17.5 11a6.5 6.5 0 1 1-13 0a6.5 6.5 0 1 1 13 0M16 16l4.5 4.5",
            Sign::Check => "M5 12.5l4.5 4.5L19 7.5",
            Sign::Pen => "M4 20l1.2-4.8L16.4 4a2 2 0 0 1 2.8 0l.8.8a2 2 0 0 1 0 2.8L8.8 18.8zM14 6.5l3.5 3.5",
            Sign::Note => "M5 4h14v11l-5 5H5zM14 20v-5h5",
            Sign::X => "M6 6l12 12M18 6L6 18",
            Sign::Warn => "M12 4l9 16H3zM12 10v4.5M12 17.2v.3",
            Sign::Keys => {
                "M5 6h14a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2zM7 10h.01M11 10h.01M15 10h.01M7 14h10"
            }
            Sign::File => "M6 3h8l4 4v14H6zM14 3v4h4",
            Sign::Again => "M19 12a7 7 0 1 1-2-5l2 2M19 4v5h-5",
            Sign::Help => {
                "M20.5 12a8.5 8.5 0 1 1-17 0a8.5 8.5 0 1 1 17 0M9.7 9.6a2.4 2.4 0 1 1 3.4 2.2c-.7.4-1.1.8-1.1 1.7M12 16.4v.1"
            }
            Sign::Clock => "M20.5 12a8.5 8.5 0 1 1-17 0a8.5 8.5 0 1 1 17 0M12 7.5V12l3 2",
            Sign::Book => "M5 5a2 2 0 0 1 2-2h12v18H7a2 2 0 0 1-2-2zM5 18a2 2 0 0 1 2-2h12",
        }
    }

    pub fn paint(self, painter: &Painter, center: Pos2, size: f32, color: Color32) {
        let scale = size / 24.0;
        let place = |p: kurbo::Point| center + vec2(p.x as f32 - 12.0, p.y as f32 - 12.0) * scale;
        let width = 2.0 * scale;
        let mut lines: Vec<(Vec<Pos2>, bool)> = Vec::new();
        let path = BezPath::from_svg(self.path()).unwrap_or_default();
        kurbo::flatten(path, 0.05, |part| match part {
            PathEl::MoveTo(p) => lines.push((vec![place(p)], false)),
            PathEl::LineTo(p) => lines.last_mut().into_iter().for_each(|l| l.0.push(place(p))),
            PathEl::ClosePath => lines.last_mut().into_iter().for_each(|l| l.1 = true),
            _ => {}
        });
        for (points, closed) in lines {
            for end in [points.first(), points.last()].into_iter().flatten().filter(|_| !closed) {
                painter.circle_filled(*end, width / 2.0, color); // round ends
            }
            let stroke = Stroke::new(width, color);
            painter.add(if closed { Shape::closed_line(points, stroke) } else { Shape::line(points, stroke) });
        }
    }

    /// The sign by itself, which says nothing to a screen reader.
    pub fn show(self, ui: &mut Ui, size: f32, color: Color32) {
        let (rect, _) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
        self.paint(ui.painter(), rect.center(), size, color);
    }
}

// ---- text ----

/// What stands beside each other, as high as a control.
pub fn bar<R>(ui: &mut Ui, show: impl FnOnce(&mut Ui) -> R) -> R {
    ui.allocate_ui_with_layout(vec2(ui.available_width(), TAP), Layout::left_to_right(Align::Center), show).inner
}

pub fn say(ui: &mut Ui, text: &str, font: FontId, color: Color32) -> Response {
    ui.add(egui::Label::new(egui::RichText::new(text).font(font).color(color)).wrap())
}

pub fn small(ui: &mut Ui, text: &str) -> Response {
    say(ui, text, normal(SMALL), colors(ui).muted)
}

pub fn soft(ui: &mut Ui, text: &str) -> Response {
    say(ui, text, normal(MEDIUM), colors(ui).muted)
}

pub fn heading(ui: &mut Ui, text: &str, size: f32) -> Response {
    let label = say(ui, text, strong(size), colors(ui).fg);
    ui.ctx().accesskit_node_builder(label.id, |node| node.set_role(egui::accesskit::Role::Heading));
    label
}

/// Something at the right end, and the rest of the space for what stands before it.
pub fn ends<R>(ui: &mut Ui, right: impl FnOnce(&mut Ui), left: impl FnOnce(&mut Ui) -> R) -> R {
    let layout = Layout::right_to_left(Align::Center);
    let shown = ui.allocate_ui_with_layout(vec2(ui.available_width(), TAP), layout, |ui| {
        right(ui);
        ui.with_layout(Layout::left_to_right(Align::Center), left).inner
    });
    shown.inner
}

/// A line of text with a sign before it.
pub fn signed(ui: &mut Ui, sign: Sign, text: &str, font: FontId, color: Color32) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        sign.show(ui, 16.0, color);
        say(ui, text, font, color);
    });
}

fn last(text: &str, n: usize) -> &str {
    text.char_indices().rev().nth(n.saturating_sub(1)).map_or(text, |(at, _)| &text[at..])
}

/// A highlight with a few whole words on either side.
pub fn words(ui: &mut Ui, before: &str, quote: &str, after: &str, n: usize) {
    let colors = colors(ui);
    let lead = if before.chars().count() > n {
        let end = last(before, n);
        format!("…{}", end.split_once(char::is_whitespace).map_or(end, |s| s.1))
    } else if before.is_empty() {
        String::new()
    } else {
        format!("…{}", before.trim_start())
    };
    let trail = if after.chars().count() > n {
        let begin: String = after.chars().take(n).collect();
        format!("{}…", begin.rsplit_once(char::is_whitespace).map_or(begin.as_str(), |s| s.0))
    } else if after.is_empty() {
        String::new()
    } else {
        format!("{}…", after.trim_end())
    };
    let plain = TextFormat { font_id: reading(LARGE), color: colors.muted, line_height: Some(26.0), ..Default::default() };
    let mark = TextFormat { color: colors.fg, background: colors.mark, ..plain.clone() };
    let mut job = LayoutJob { wrap: TextWrapping::wrap_at_width(ui.available_width()), ..Default::default() };
    job.append(&lead, 0.0, plain.clone());
    job.append(quote, 0.0, mark);
    job.append(&trail, 0.0, plain);
    ui.label(job);
}

/// Words as they were scanned.
pub fn scan(ui: &mut Ui, text: &str) {
    say(ui, text, reading(LARGE), colors(ui).muted);
}

// ---- controls ----

/// The look of what the mouse or the keyboard is on, and what a screen reader is told.
fn control(ui: &Ui, response: Response, round: f32, role: Role, name: &str, on: Option<bool>) -> Response {
    let enabled = ui.is_enabled();
    response.widget_info(|| match on {
        Some(on) => WidgetInfo::selected(role, enabled, on, name),
        None => WidgetInfo::labeled(role, enabled, name),
    });
    if response.has_focus() {
        let stroke = Stroke::new(2.0, colors(ui).accent);
        ui.painter().rect_stroke(response.rect.shrink(1.0), round, stroke, StrokeKind::Inside);
    }
    if enabled {
        response.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        response
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Normal,
    Main,
    Large,
    Plain,
    Link,
}

pub struct Button<'a> {
    text: &'a str,
    kind: Kind,
    sign: Option<Sign>,
    wide: f32,
    /// For a screen reader, if the text isn't enough.
    name: &'a str,
}

impl<'a> Button<'a> {
    pub fn new(text: &'a str, kind: Kind) -> Self {
        Button { text, kind, sign: None, wide: 0.0, name: text }
    }

    pub fn sign(self, sign: Sign) -> Self {
        Button { sign: Some(sign), ..self }
    }

    /// At least that wide.
    pub fn wide(self, wide: f32) -> Self {
        Button { wide, ..self }
    }

    pub fn name(self, name: &'a str) -> Self {
        Button { name, ..self }
    }

    pub fn show(self, ui: &mut Ui) -> Response {
        let colors = colors(ui);
        let (fill, ink, bold, pad) = match self.kind {
            Kind::Normal => (Some(colors.well), colors.fg, false, 16.0),
            Kind::Main => (Some(colors.accent), colors.on_accent, true, 20.0),
            Kind::Large => (Some(colors.well), colors.fg, true, 16.0),
            Kind::Plain => (None, colors.muted, false, 8.0),
            Kind::Link => (None, colors.accent, false, 8.0),
        };
        let font = if bold { strong(MEDIUM) } else { normal(MEDIUM) };
        let galley = ui.painter().layout_no_wrap(self.text.to_owned(), font, ink);
        let sign = if self.sign.is_some() { 28.0 } else { 0.0 };
        let content = galley.size().x + sign;
        let size = vec2((content + 2.0 * pad).max(self.wide), TAP);
        let (rect, response) = ui.allocate_exact_size(size, Sense::click());
        if ui.is_rect_visible(rect) {
            let hover = response.hovered() && fill.is_none();
            let faint = if response.is_pointer_button_down_on() { 0.65 } else { 1.0 };
            if let Some(fill) = fill.or(hover.then_some(colors.well)) {
                ui.painter().rect_filled(rect, TAP / 2.0, fill.gamma_multiply(faint));
            }
            let left = rect.center().x - content / 2.0;
            if let Some(sign) = self.sign {
                sign.paint(ui.painter(), Pos2::new(left + 10.0, rect.center().y), 20.0, ink);
            }
            let at = Pos2::new(left + sign, rect.center().y - galley.size().y / 2.0);
            ui.painter().galley(at, galley, ink);
        }
        control(ui, response, TAP / 2.0, Role::Button, self.name, None)
    }
}

pub fn button(ui: &mut Ui, text: &str, kind: Kind) -> bool {
    Button::new(text, kind).show(ui).clicked()
}

/// A round button with a sign. The name is for its hint and for a screen reader.
pub fn icon(ui: &mut Ui, sign: Sign, name: &str, well: bool) -> Response {
    let colors = colors(ui);
    let (rect, response) = ui.allocate_exact_size(vec2(TAP, TAP), Sense::click());
    if well || response.hovered() {
        ui.painter().circle_filled(rect.center(), TAP / 2.0, colors.well);
    }
    sign.paint(ui.painter(), rect.center(), 22.0, colors.fg);
    control(ui, response, TAP / 2.0, Role::Button, name, None).on_hover_text(name)
}

/// One of several to choose from, side by side.
pub fn chip(ui: &mut Ui, text: &str, on: bool) -> bool {
    let colors = colors(ui);
    let (fill, ink, font) =
        if on { (colors.soft, colors.on_soft, strong(MEDIUM)) } else { (colors.well, colors.fg, normal(MEDIUM)) };
    let galley = ui.painter().layout_no_wrap(text.to_owned(), font, ink);
    let sign = if on { 22.0 } else { 0.0 };
    let (rect, response) = ui.allocate_exact_size(vec2(galley.size().x + sign + 24.0, TAP), Sense::click());
    ui.painter().rect_filled(rect, TAP / 2.0, fill);
    if on {
        Sign::Check.paint(ui.painter(), Pos2::new(rect.left() + 21.0, rect.center().y), 18.0, ink);
    }
    let at = Pos2::new(rect.left() + 12.0 + sign, rect.center().y - galley.size().y / 2.0);
    ui.painter().galley(at, galley, ink);
    control(ui, response, TAP / 2.0, Role::RadioButton, text, Some(on)).clicked()
}

/// The same, over the whole width. Says which was chosen.
pub fn segments(ui: &mut Ui, names: &[&str], on: usize) -> Option<usize> {
    let colors = colors(ui);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), TAP + 8.0), Sense::hover());
    ui.painter().rect_filled(rect, rect.height() / 2.0, colors.well);
    let inside = rect.shrink(4.0);
    let wide = inside.width() / names.len() as f32;
    let mut chosen = None;
    for (n, name) in names.iter().enumerate() {
        let part = Rect::from_min_size(inside.min + vec2(wide * n as f32, 0.0), vec2(wide, TAP));
        let response = ui.interact(part, ui.scope_id().with(("segment", *name)), Sense::click());
        if n == on {
            ui.painter().rect_filled(part, TAP / 2.0, colors.well_on);
        }
        let font = if n == on { strong(MEDIUM) } else { normal(MEDIUM) };
        let text = ui.painter().text(part.center(), Align2::CENTER_CENTER, name, font, colors.fg);
        if n == on {
            Sign::Check.paint(ui.painter(), text.left_center() - vec2(14.0, 0.0), 18.0, colors.fg);
        }
        if control(ui, response, TAP / 2.0, Role::RadioButton, name, Some(n == on)).clicked() {
            chosen = Some(n);
        }
    }
    chosen
}

pub fn switch(ui: &mut Ui, name: &str, on: bool) -> bool {
    let colors = colors(ui);
    let (rect, response) = ui.allocate_exact_size(vec2(52.0, TAP), Sense::click());
    let track = Rect::from_center_size(rect.center(), vec2(48.0, 28.0));
    ui.painter().rect_filled(track, 14.0, if on { colors.accent } else { colors.track });
    let x = if on { track.right() - 14.0 } else { track.left() + 14.0 };
    ui.painter().circle_filled(Pos2::new(x, track.center().y), 10.0, colors.knob);
    control(ui, response, 14.0, Role::CheckBox, name, Some(on)).clicked()
}

/// A small coloured label.
pub fn badge(ui: &mut Ui, sign: Option<Sign>, text: &str, ink: Color32, fill: Color32) {
    let galley = ui.painter().layout_no_wrap(text.to_owned(), strong(SMALL), ink);
    let left = if sign.is_some() { 18.0 } else { 0.0 };
    let (rect, response) = ui.allocate_exact_size(galley.size() + vec2(left + 16.0, 8.0), Sense::hover());
    ui.painter().rect_filled(rect, 8.0, fill);
    if let Some(sign) = sign {
        sign.paint(ui.painter(), rect.left_center() + vec2(15.0, 0.0), 14.0, ink);
    }
    ui.painter().galley(rect.min + vec2(left + 8.0, 4.0), galley, ink);
    response.widget_info(|| WidgetInfo::labeled(Role::Label, true, text));
}

/// A box to write in. rows: 1 for a single line.
pub fn field<'t>(text: &'t mut String, name: &str, colors: &Colors, rows: usize) -> egui::TextEdit<'t> {
    let edit = if rows == 1 { egui::TextEdit::singleline(text) } else { egui::TextEdit::multiline(text) };
    let frame = Frame::NONE.fill(colors.panel).stroke(Stroke::new(1.0, colors.track)).corner_radius(12).inner_margin(Margin::symmetric(16, 8));
    edit.id(Id::unique(name)).font(normal(LARGE)).desired_rows(rows).desired_width(f32::INFINITY).frame(frame)
}

pub fn search(ui: &mut Ui, text: &mut String, id: &str, fill: Color32) -> Response {
    let colors = colors(ui);
    let edit = egui::TextEdit::singleline(text)
        .id(Id::unique(id))
        .font(normal(LARGE))
        .hint_text(egui::RichText::new("Search books").color(colors.muted))
        .desired_width(f32::INFINITY)
        .frame(Frame::NONE.fill(fill).corner_radius(20).inner_margin(Margin { left: 44, right: 16, top: 8, bottom: 8 }));
    let edit = ui.add(edit);
    Sign::Search.paint(ui.painter(), edit.rect.left_center() + vec2(26.0, 0.0), 20.0, colors.muted);
    if edit.has_focus() {
        ui.painter().rect_stroke(edit.rect, 20.0, Stroke::new(2.0, colors.accent), StrokeKind::Inside);
    }
    edit
}

// ---- lists ----

/// Rows on one background with lines between them.
pub fn group<R>(ui: &mut Ui, fill: Option<Color32>, rows: impl FnOnce(&mut Ui, &mut Rows) -> R) -> R {
    let frame = Frame::NONE.fill(fill.unwrap_or(Color32::TRANSPARENT)).corner_radius(16);
    let show = |ui: &mut Ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.set_width(ui.available_width());
        rows(ui, &mut Rows { count: 0 })
    };
    frame.show(ui, show).inner
}

pub struct Rows {
    count: usize,
}

pub struct Item<'a> {
    pub title: &'a str,
    pub bold: bool,
    pub caption: &'a str,
    pub caption_color: Option<Color32>,
    /// It can be clicked, and maybe it is the chosen one.
    pub click: Option<bool>,
}

impl<'a> Item<'a> {
    pub fn new(title: &'a str) -> Self {
        Item { title, bold: false, caption: "", caption_color: None, click: None }
    }

    pub fn caption(self, caption: &'a str) -> Self {
        Item { caption, ..self }
    }

    pub fn color(self, color: Color32) -> Self {
        Item { caption_color: Some(color), ..self }
    }

    pub fn click(self, on: bool) -> Self {
        Item { click: Some(on), ..self }
    }
}

impl Rows {
    fn line(&mut self, ui: &Ui, rect: Rect) {
        if self.count > 0 {
            ui.painter().hline(rect.x_range(), rect.top(), Stroke::new(1.0, colors(ui).line));
        }
        self.count += 1;
    }

    /// right: what stands at the right end, from right to left.
    pub fn item(&mut self, ui: &mut Ui, item: Item, right: impl FnOnce(&mut Ui)) -> Response {
        let colors = colors(ui);
        // What stands at the right is as wide as it was the last time.
        let key = ui.next_auto_id().with("right");
        let known: Option<f32> = ui.data(|d| d.get_temp(key));
        let wide = ui.available_width();
        let room = (wide - 32.0 - known.unwrap_or(0.0) - 12.0).max(80.0);
        let title_font = if item.bold { strong(LARGE) } else { normal(LARGE) };
        let title = ui.painter().layout(item.title.to_owned(), title_font, colors.fg, room);
        let chosen = item.click == Some(true);
        let ink = item.caption_color.unwrap_or(if chosen { colors.fg } else { colors.muted });
        let caption = (!item.caption.is_empty()).then(|| ui.painter().layout(item.caption.to_owned(), normal(SMALL), ink, room));
        let tall = title.size().y + caption.as_ref().map_or(0.0, |c| c.size().y);
        let size = vec2(wide, (tall + 16.0).max(56.0));
        let sense = if item.click.is_some() { Sense::click() } else { Sense::hover() };
        let (rect, mut response) = ui.allocate_exact_size(size, sense);
        if chosen || item.click.is_some() && response.hovered() {
            let fill = if chosen { colors.soft } else { colors.well.gamma_multiply(0.6) };
            ui.painter().rect_filled(rect, CornerRadius::same(12), fill);
        }
        self.line(ui, rect);
        let inside = rect.shrink2(vec2(16.0, 0.0));
        let mut at = Pos2::new(inside.left(), rect.center().y - tall / 2.0);
        let below = title.size().y;
        ui.painter().galley(at, title, colors.fg);
        if let Some(caption) = caption {
            at.y += below;
            ui.painter().galley(at, caption, ink);
        }
        let name = if item.caption.is_empty() { item.title.to_owned() } else { format!("{}, {}", item.title, item.caption) };
        if item.click.is_some() {
            response = control(ui, response, 8.0, Role::Button, &name, item.click.filter(|on| *on));
        } else {
            let enabled = ui.is_enabled();
            response.widget_info(|| WidgetInfo::labeled(Role::Label, enabled, &name));
        }
        let layout = Layout::right_to_left(Align::Center);
        let mut end = ui.new_child(UiBuilder::new().max_rect(inside).layout(layout).id_salt(key));
        right(&mut end);
        let used = end.min_rect().width();
        if known != Some(used) {
            ui.data_mut(|d| d.insert_temp(key, used));
            ui.ctx().request_discard("the width of a row's end");
        }
        response
    }

    /// A row of another form.
    pub fn block<R>(&mut self, ui: &mut Ui, show: impl FnOnce(&mut Ui) -> R) -> R {
        let margin = Margin { left: 16, right: 16, top: 12, bottom: 16 };
        let shown = Frame::NONE.inner_margin(margin).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            ui.set_width(ui.available_width());
            show(ui)
        });
        self.line(ui, shown.response.rect);
        shown.inner
    }
}
