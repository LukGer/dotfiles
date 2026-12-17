//! Black, white and grey. Colour is left for what needs attention.
use rune::{Color, Shadow, Spring, TextStyle, hex};
use rune_kit::Kit;
use rune_kit::diff::DiffLook;

pub const FONTS: &[&[u8]] = &[include_bytes!("../../fonts/geist.ttf"), include_bytes!("../../fonts/geist-mono.ttf")];
pub const FAMILIES: (&str, &str) = ("Geist", "Geist Mono");

pub fn kit(dark: bool) -> Kit {
    let mut k = Kit::neutral(dark);
    let color = |on_light: &str, on_dark: &str| hex(if dark { on_dark } else { on_light }).unwrap_or(Color::BLACK);
    let page = color("#ffffff", "#000000");
    let raised = color("#fafafa", "#0a0a0a");
    let text = color("#171717", "#ededed");
    let muted = color("#4d4d4d", "#a1a1a1");
    let faint = color("#666666", "#878787");
    let line = color("#eaeaea", "#2e2e2e");
    let c = &mut k.c;
    (c.page, c.bg_base, c.bg_deep, c.surface_raised, c.surface_raised_base) = (page, page, raised, raised, raised);
    (c.layer_01, c.layer_02, c.layer_03) = (raised, color("#f2f2f2", "#1a1a1a"), color("#ebebeb", "#1f1f1f"));
    (c.bg_contrast, c.bg_inverse, c.text_contrast, c.text_inverse) = (text, text, page, page);
    (c.text_base, c.text_strong, c.icon_base, c.std_text) = (text, text, text, text);
    (c.text_muted, c.text_weak, c.icon_muted) = (muted, muted, muted);
    (c.text_faint, c.icon_faint) = (faint, faint);
    (c.border_muted, c.border_base, c.border_weak, c.std_border) = (line, line, line, line);
    c.border_strong = color("#c9c9c9", "#454545");
    let edge = vec![Shadow { y: 8.0, blur: 24.0, color: Color::BLACK.alpha(0.2), ..Shadow::default() }, Shadow { spread: 1.0, color: line, ..Shadow::default() }];
    (k.elevation.floating, k.elevation.overlay) = (edge.clone(), edge);
    (c.hover, c.pressed) = (text.alpha(0.05), text.alpha(0.09));

    let size = |style: TextStyle, size: f32, line_height: f32| TextStyle { size, line_height, ..style };
    let ty = &mut k.ty;
    (ty.ui, ty.ui_medium) = (size(ty.ui, 14.0, 20.0), size(ty.ui_medium, 14.0, 20.0));
    (ty.small, ty.small_medium) = (size(ty.small, 12.0, 16.0), size(ty.small_medium, 12.0, 16.0));
    (ty.body, ty.body_medium) = (size(ty.body, 15.0, 24.0), size(ty.body_medium, 15.0, 24.0));
    k.motion.control = Spring::new(0.16, 0.0);
    k.motion.overlay = Spring::new(0.16, 0.0);
    k.motion.disclosure = Spring::new(0.20, 0.0);
    k
}

/// Rune derives these from the page, and on black they would be too dark to see.
pub fn diff(k: &Kit) -> DiffLook {
    let look = DiffLook::from_kit(k);
    if !k.dark {
        return look;
    }
    let color = |code: &str| hex(code).unwrap_or(Color::BLACK);
    look.added(color("#0a1f12"), color("#0f2e1b"), color("#1b5733")).removed(color("#260f11"), color("#3a1619"), color("#73262c")).selected(color("#10213a"), color("#173459"))
}
