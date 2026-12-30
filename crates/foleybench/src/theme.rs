//! Colours, type and shared drawing sizes.

use egui::{Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Shadow, Stroke, TextStyle, vec2};
use std::sync::Arc;

#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Theme {
    pub dark: bool,
    /// Behind everything, and inside fields.
    pub deep: Color32,
    /// Panels.
    pub base: Color32,
    /// Buttons, cards and headers.
    pub raised: Color32,
    pub hover: Color32,
    pub line: Color32,
    pub text: Color32,
    pub dim: Color32,
    /// The one strong colour: playhead, selection, anything live.
    pub accent: Color32,
    pub on_accent: Color32,
    pub bad: Color32,
    pub good: Color32,
    /// Colour of low, middle and high sound.
    pub tones: [Color32; 3],
    pub tracks: [Color32; 8],
}

const fn rgb(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

pub const DARK: Theme = Theme {
    dark: true,
    deep: rgb(0x141211),
    base: rgb(0x1d1a18),
    raised: rgb(0x2a2623),
    hover: rgb(0x37322d),
    line: rgb(0x36302b),
    text: rgb(0xece6de),
    dim: rgb(0xa59b8f),
    accent: rgb(0xf6a93b),
    on_accent: rgb(0x1a1206),
    bad: rgb(0xef6a55),
    good: rgb(0x8cc27a),
    tones: [rgb(0xf08a5d), rgb(0xe9d8a6), rgb(0x7fd1d8)],
    tracks: [rgb(0x5b7fa6), rgb(0x7a9b62), rgb(0xa8785a), rgb(0x8a6fa8), rgb(0x4f9a94), rgb(0xa8995a), rgb(0xa5647c), rgb(0x7d8590)],
};

pub const LIGHT: Theme = Theme {
    dark: false,
    deep: rgb(0xe6e0d8),
    base: rgb(0xf3efe9),
    raised: rgb(0xfffdfa),
    hover: rgb(0xe9e2d8),
    line: rgb(0xd2c8bb),
    text: rgb(0x26211c),
    dim: rgb(0x6b6157),
    accent: rgb(0xb85c00),
    on_accent: rgb(0xffffff),
    bad: rgb(0xb8321f),
    good: rgb(0x3d7a2c),
    tones: [rgb(0xa63c0e), rgb(0x5d4d1a), rgb(0x0d6470)],
    tracks: [rgb(0x7fa3cb), rgb(0x9cbf83), rgb(0xd0a184), rgb(0xb39bd0), rgb(0x7cc0ba), rgb(0xcfc083), rgb(0xcf92a8), rgb(0xa9b0ba)],
};

/// High contrast, for tired or weak eyes.
pub const CONTRAST: Theme = Theme {
    deep: rgb(0x000000),
    base: rgb(0x0a0a0a),
    raised: rgb(0x1c1c1c),
    hover: rgb(0x3a3a3a),
    line: rgb(0x8a8a8a),
    text: rgb(0xffffff),
    dim: rgb(0xd6d6d6),
    accent: rgb(0xffc53d),
    on_accent: rgb(0x000000),
    bad: rgb(0xff8a78),
    good: rgb(0xa6e694),
    ..DARK
};

pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let f = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t.clamp(0.0, 1.0)).round() as u8;
    Color32::from_rgb(f(a.r(), b.r()), f(a.g(), b.g()), f(a.b(), b.b()))
}

impl Theme {
    pub fn track(&self, i: u8) -> Color32 {
        self.tracks[i as usize % self.tracks.len()]
    }
    /// The colour of a piece of waveform, from its share of lows, mids, highs.
    pub fn tone(&self, t: [f32; 3]) -> Color32 {
        let sum = (t[0] + t[1] + t[2]).max(1e-6);
        let ch = |f: fn(&Color32) -> u8| (0..3).map(|i| f(&self.tones[i]) as f32 * t[i] / sum).sum::<f32>() as u8;
        Color32::from_rgb(ch(|c| c.r()), ch(|c| c.g()), ch(|c| c.b()))
    }
}

pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semibold".into()))
}
pub fn medium(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("medium".into()))
}
pub fn body(size: f32) -> FontId {
    FontId::proportional(size)
}
pub fn mono(size: f32) -> FontId {
    FontId::monospace(size)
}

pub fn fonts() -> FontDefinitions {
    // Other scripts, such as Bengali or Chinese, come from the system's fonts.
    let mut f = FontDefinitions::empty();
    let mut add = |name: &str, data: &'static [u8]| {
        f.font_data.insert(name.into(), Arc::new(FontData::from_static(data)));
    };
    add("inter", include_bytes!("../../../assets/fonts/Inter-Regular.ttf"));
    add("inter-medium", include_bytes!("../../../assets/fonts/Inter-Medium.ttf"));
    add("inter-semibold", include_bytes!("../../../assets/fonts/Inter-SemiBold.ttf"));
    add("jetbrains", include_bytes!("../../../assets/fonts/JetBrainsMono-Medium.ttf"));
    f.families.insert(FontFamily::Proportional, vec!["inter".into()]);
    f.families.insert(FontFamily::Monospace, vec!["jetbrains".into(), "inter".into()]);
    egui_phosphor::add_to_fonts(&mut f, egui_phosphor::Variant::Regular);
    f.families.insert(FontFamily::Name("medium".into()), vec!["inter-medium".into(), "phosphor".into()]);
    f.families.insert(FontFamily::Name("semibold".into()), vec!["inter-semibold".into(), "phosphor".into()]);
    if let Some(m) = f.families.get_mut(&FontFamily::Monospace) {
        m.push("phosphor".into());
    }
    f
}

pub fn apply(ctx: &egui::Context, t: &Theme, calm: bool) {
    let t = *t;
    ctx.set_theme(if t.dark { egui::Theme::Dark } else { egui::Theme::Light });
    ctx.all_styles_mut(move |s| {
        s.text_styles = [
            (TextStyle::Small, body(11.0)),
            (TextStyle::Body, body(12.5)),
            (TextStyle::Button, medium(12.5)),
            (TextStyle::Heading, semibold(16.0)),
            (TextStyle::Monospace, mono(12.0)),
        ]
        .into();
        s.animation_time = if calm { 0.0 } else { 0.09 };
        let sp = &mut s.spacing;
        sp.item_spacing = vec2(6.0, 5.0);
        sp.button_padding = vec2(8.0, 3.0);
        sp.interact_size = vec2(26.0, 24.0);
        sp.window_margin = Margin::same(14);
        sp.menu_margin = Margin::same(6);
        sp.slider_width = 130.0;
        sp.combo_width = 90.0;
        let v = &mut s.visuals;
        v.dark_mode = t.dark;
        v.override_text_color = None;
        v.weak_text_color = Some(t.dim);
        v.panel_fill = t.base;
        v.window_fill = t.base;
        v.window_stroke = Stroke::new(1.0, t.line);
        v.window_corner_radius = CornerRadius::same(8);
        v.menu_corner_radius = CornerRadius::same(7);
        let shade = Color32::from_black_alpha(if t.dark { 120 } else { 45 });
        v.window_shadow = Shadow { offset: [0, 8], blur: 28, spread: 0, color: shade };
        v.popup_shadow = Shadow { offset: [0, 4], blur: 14, spread: 0, color: shade };
        v.extreme_bg_color = t.deep;
        v.text_edit_bg_color = Some(t.deep);
        v.faint_bg_color = mix(t.base, t.raised, 0.5);
        v.hyperlink_color = t.accent;
        v.warn_fg_color = t.accent;
        v.error_fg_color = t.bad;
        v.selection.bg_fill = mix(t.base, t.accent, 0.35);
        v.selection.stroke = Stroke::new(1.0, t.text);
        v.slider_trailing_fill = true;
        let w = &mut v.widgets;
        for (x, fill, edge, text) in [
            (&mut w.noninteractive, t.base, t.line, t.text),
            (&mut w.inactive, t.raised, Color32::TRANSPARENT, t.text),
            (&mut w.hovered, t.hover, t.line, t.text),
            (&mut w.active, t.hover, t.accent, t.text),
            (&mut w.open, t.hover, t.line, t.text),
        ] {
            x.bg_fill = fill;
            x.weak_bg_fill = fill;
            x.bg_stroke = Stroke::new(1.0, edge);
            x.fg_stroke = Stroke::new(1.0, text);
            x.corner_radius = CornerRadius::same(5);
            x.expansion = 0.0;
        }
    });
}
