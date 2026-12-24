use eframe::egui::{self, Color32, FontId, Frame, Margin, RichText, Rounding, Stroke, TextStyle};

pub const SURFACE: Color32 = Color32::from_gray(255);
pub const SIDEBAR: Color32 = Color32::from_gray(249);
pub const BORDER: Color32 = Color32::from_gray(231);
pub const INK: Color32 = Color32::from_gray(21);
pub const MUTED: Color32 = Color32::from_gray(95);
pub const ACCENT: Color32 = Color32::from_gray(31);
pub const TINT: Color32 = Color32::from_gray(238);
pub const SUCCESS: Color32 = Color32::from_rgb(24, 105, 72);
pub const SUCCESS_TINT: Color32 = Color32::from_rgb(235, 247, 240);
pub const ERROR: Color32 = Color32::from_rgb(157, 42, 50);

const CONTROL: Color32 = Color32::from_gray(247);
const PRESSED: Color32 = Color32::from_gray(226);

pub fn install(context: &egui::Context) {
    context.set_theme(egui::ThemePreference::Light);
    context.style_mut_of(egui::Theme::Light, |style| {
        let mut visuals = egui::Visuals::light();
        visuals.panel_fill = SURFACE;
        visuals.window_fill = SURFACE;
        visuals.extreme_bg_color = SURFACE;
        visuals.faint_bg_color = SIDEBAR;
        visuals.warn_fg_color = Color32::from_rgb(137, 79, 26);
        visuals.error_fg_color = ERROR;
        visuals.window_stroke = Stroke::new(1.0_f32, BORDER);
        visuals.window_rounding = Rounding::same(12.0);
        visuals.menu_rounding = Rounding::same(10.0);
        visuals.selection.bg_fill = TINT;
        visuals.selection.stroke = Stroke::new(1.0_f32, INK);
        visuals.hyperlink_color = INK;
        visuals.interact_cursor = Some(egui::CursorIcon::PointingHand);

        let widgets = &mut visuals.widgets;
        widgets.noninteractive.fg_stroke.color = INK;
        widgets.noninteractive.bg_stroke.color = BORDER;
        for (widget, color) in [
            (&mut widgets.inactive, CONTROL),
            (&mut widgets.hovered, TINT),
            (&mut widgets.active, PRESSED),
            (&mut widgets.open, TINT),
        ] {
            widget.bg_fill = color;
            widget.weak_bg_fill = color;
            widget.bg_stroke = Stroke::new(1.0_f32, BORDER);
            widget.fg_stroke.color = INK;
            widget.rounding = Rounding::same(8.0);
            widget.expansion = 0.0;
        }
        style.visuals = visuals;
        style.spacing.item_spacing = egui::vec2(10.0, 9.0);
        style.spacing.button_padding = egui::vec2(12.0, 6.0);
        style.spacing.interact_size.y = 31.0;
        style.spacing.icon_spacing = 8.0;
        style.spacing.menu_margin = Margin::same(7.0);
        style.spacing.combo_width = 146.0;
        style.spacing.scroll.bar_width = 7.0;
        style
            .text_styles
            .insert(TextStyle::Heading, heading_font(24.0));
        style
            .text_styles
            .insert(TextStyle::Body, FontId::proportional(15.0));
        style
            .text_styles
            .insert(TextStyle::Button, FontId::proportional(15.0));
    });
}

pub fn canvas(margin: Margin) -> Frame {
    Frame::none().fill(SURFACE).inner_margin(margin)
}

pub fn tile(fill: Color32, padding: f32) -> Frame {
    Frame::none()
        .fill(fill)
        .stroke(Stroke::new(1.0_f32, BORDER))
        .rounding(14.0)
        .inner_margin(Margin::same(padding))
}

pub fn card<R>(ui: &mut egui::Ui, add_contents: impl FnOnce(&mut egui::Ui) -> R) -> R {
    tile(SURFACE, 15.0)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            add_contents(ui)
        })
        .inner
}

pub fn section(ui: &mut egui::Ui, title: &str, open: bool, contents: impl FnOnce(&mut egui::Ui)) {
    card(ui, |ui| {
        egui::CollapsingHeader::new(heading(title, 16.0))
            .default_open(open)
            .show(ui, contents);
    });
}

pub fn primary(label: &str, fill: Color32) -> egui::Button<'_> {
    egui::Button::new(RichText::new(label).color(Color32::WHITE).strong())
        .fill(fill)
        .stroke(Stroke::NONE)
        .rounding(9.0)
        .min_size(egui::vec2(64.0, 34.0))
}

pub fn tab(ui: &mut egui::Ui, text: &str, active: bool, width: f32) -> egui::Response {
    let (color, fill) = if active {
        (ACCENT, TINT)
    } else {
        (MUTED, Color32::TRANSPARENT)
    };
    let button = egui::Button::new(RichText::new(text).color(color).strong())
        .fill(fill)
        .stroke(Stroke::NONE)
        .rounding(9.0)
        .min_size(egui::vec2(width, 32.0));
    ui.add(button)
}

fn heading_font(size: f32) -> FontId {
    FontId::new(size, egui::FontFamily::Name("lls-heading".into()))
}

pub fn heading(text: &str, size: f32) -> RichText {
    RichText::new(text).font(heading_font(size)).color(INK)
}

pub fn field(ui: &mut egui::Ui, label: &str, contents: impl FnOnce(&mut egui::Ui)) {
    let width = (ui.available_width() * 0.43).clamp(112.0, 156.0);
    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(
            egui::vec2(width, ui.spacing().interact_size.y),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.set_width(width);
                ui.label(label);
            },
        );
        contents(ui);
    });
}

pub fn combo(ui: &egui::Ui, id: &str, width: f32) -> egui::ComboBox {
    egui::ComboBox::from_id_salt(id)
        .width(ui.available_width().clamp(72.0, width))
        .truncate()
        .icon(|ui, rect, visual, _, side| {
            let center = rect.center();
            let down = if side == egui::AboveOrBelow::Below {
                1.0
            } else {
                -1.0
            };
            ui.painter().add(egui::Shape::line(
                vec![
                    center + egui::vec2(-4.0, -down * 2.0),
                    center + egui::vec2(0.0, down * 2.0),
                    center + egui::vec2(4.0, -down * 2.0),
                ],
                Stroke::new(1.5_f32, visual.fg_stroke.color),
            ));
        })
}

pub fn option(ui: &mut egui::Ui, selected: bool, label: &str) -> egui::Response {
    ui.add(
        egui::Button::new(RichText::new(label).color(if selected { ACCENT } else { INK }))
            .selected(selected)
            .stroke(Stroke::NONE)
            .rounding(7.0)
            .min_size(egui::vec2(ui.available_width(), 30.0)),
    )
}

pub fn select<T: PartialEq>(ui: &mut egui::Ui, value: &mut T, choice: T, label: &str) {
    if option(ui, *value == choice, label).clicked() {
        *value = choice;
    }
}

pub fn check(ui: &mut egui::Ui, value: &mut bool, label: &str) -> egui::Response {
    ui.scope(|ui| {
        let widgets = &mut ui.visuals_mut().widgets;
        widgets.inactive.rounding = Rounding::same(4.0);
        widgets.hovered.rounding = Rounding::same(4.0);
        widgets.active.rounding = Rounding::same(4.0);
        if *value {
            widgets.inactive.bg_fill = TINT;
            widgets.inactive.bg_stroke = Stroke::new(1.0_f32, ACCENT);
            widgets.inactive.fg_stroke.color = ACCENT;
        }
        ui.checkbox(value, label)
    })
    .inner
}
