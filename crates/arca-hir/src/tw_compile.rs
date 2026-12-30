//! AOT Tailwind utility class compiler and validator for `.arcax`.
//!
//! Compiles static `className="..."` strings at compile time into typed `TwStyle`
//! `HirExpr::StructInit` literals (zero runtime string parsing), and exposes
//! `validate_tw_classes` for `arca-lint` (`ARCA-TW-001`).

use crate::{HirExpr, LiteralKind};

/// Negative color IDs represent semantic Dark/Light theme tokens resolved via `ThemeContext`.
pub const TOK_BG: i64 = -1;
pub const TOK_SURFACE: i64 = -2;
pub const TOK_ELEVATED: i64 = -3;
pub const TOK_MODAL: i64 = -4;
pub const TOK_SIDEBAR: i64 = -5;
pub const TOK_RAIL: i64 = -6;
pub const TOK_HOVER: i64 = -7;
pub const TOK_ACTIVE: i64 = -8;
pub const TOK_PILL: i64 = -9;
pub const TOK_INPUT: i64 = -10;
pub const TOK_BACKDROP: i64 = -11;
pub const TOK_ACCENT: i64 = -12;
pub const TOK_ACCENT_HOVER: i64 = -13;
pub const TOK_ACCENT_SOFT: i64 = -14;
pub const TOK_PRIMARY: i64 = -15;
pub const TOK_SECONDARY: i64 = -16;
pub const TOK_MUTED: i64 = -17;
pub const TOK_WHITE: i64 = -18;
pub const TOK_SUBTLE: i64 = -19;
pub const TOK_STRONG: i64 = -20;
pub const TOK_SUCCESS: i64 = -21;
pub const TOK_WARNING: i64 = -22;
pub const TOK_DANGER: i64 = -23;
pub const TOK_INFO: i64 = -24;
pub const TOK_TRANSPARENT: i64 = -25;

#[derive(Debug, Clone)]
pub struct CompiledTw {
    pub display: i64,
    pub flex_dir: i64,
    pub flex_grow: f64,
    pub flex_shrink: f64,
    pub flex_wrap: i64,
    pub justify: i64,
    pub align_items: i64,
    pub align_self: i64,
    pub overflow: i64,
    pub position: i64,
    pub z_index: i64,

    pub w: f64,
    pub h: f64,
    pub min_w: f64,
    pub min_h: f64,
    pub max_w: f64,
    pub max_h: f64,

    pub pt: f64,
    pub pr: f64,
    pub pb: f64,
    pub pl: f64,
    pub mt: f64,
    pub mr: f64,
    pub mb: f64,
    pub ml: f64,
    pub gap: f64,

    pub top: f64,
    pub right: f64,
    pub bottom: f64,
    pub left: f64,

    pub bg: i64,
    pub hover_bg: i64,
    pub active_bg: i64,
    pub text_color: i64,
    pub hover_text_color: i64,
    pub border_color: i64,
    pub hover_border_color: i64,
    pub focus_border_color: i64,

    pub border_w: f64,
    pub border_top_w: f64,
    pub border_right_w: f64,
    pub border_bottom_w: f64,
    pub border_left_w: f64,
    pub radius: f64,
    pub shadow: i64,
    pub opacity: f64,

    pub font_size: f64,
    pub font_weight: i64,
    pub font_family: i64,
    pub text_align: i64,
    pub truncate: bool,
    pub underline: bool,
    pub hover_underline: bool,

    pub cursor: i64,
    pub transition_ms: i64,
    pub animate: i64,
    pub unknown: Vec<String>,
}

impl Default for CompiledTw {
    fn default() -> Self {
        Self {
            display: 0,
            flex_dir: 0,
            flex_grow: -1.0,
            flex_shrink: -1.0,
            flex_wrap: 0,
            justify: 0,
            align_items: 0,
            align_self: 0,
            overflow: 0,
            position: 0,
            z_index: 0,

            w: -1.0,
            h: -1.0,
            min_w: -1.0,
            min_h: -1.0,
            max_w: -1.0,
            max_h: -1.0,

            pt: -1.0,
            pr: -1.0,
            pb: -1.0,
            pl: -1.0,
            mt: -1.0,
            mr: -1.0,
            mb: -1.0,
            ml: -1.0,
            gap: -1.0,

            top: -99999.0,
            right: -99999.0,
            bottom: -99999.0,
            left: -99999.0,

            bg: 0,
            hover_bg: 0,
            active_bg: 0,
            text_color: 0,
            hover_text_color: 0,
            border_color: 0,
            hover_border_color: 0,
            focus_border_color: 0,

            border_w: -1.0,
            border_top_w: -1.0,
            border_right_w: -1.0,
            border_bottom_w: -1.0,
            border_left_w: -1.0,
            radius: -1.0,
            shadow: 0,
            opacity: -1.0,

            font_size: -1.0,
            font_weight: 0,
            font_family: 0,
            text_align: 0,
            truncate: false,
            underline: false,
            hover_underline: false,

            cursor: 0,
            transition_ms: 0,
            animate: 0,
            unknown: Vec::new(),
        }
    }
}

/// Compile a space-separated Tailwind utility string into a `CompiledTw`.
pub fn compile_tw_classes(raw: &str) -> CompiledTw {
    let mut tw = CompiledTw::default();
    for token in raw.split_whitespace() {
        if !apply_token(&mut tw, token) {
            tw.unknown.push(token.to_string());
        }
    }
    tw
}

/// Return any unrecognized Tailwind class names in `raw` (used by `arca-lint` `ARCA-TW-001`).
pub fn validate_tw_classes(raw: &str) -> Vec<String> {
    compile_tw_classes(raw).unknown
}

impl CompiledTw {
    /// Emit a typed `HirExpr::StructInit` matching `pkg/ui`'s `TwStyle` struct.
    pub fn to_hir_struct_init(&self, struct_name: &str) -> HirExpr {
        let i = |n: i64| HirExpr::Literal(LiteralKind::Int(n));
        let f = |n: f64| HirExpr::Literal(LiteralKind::Float(n));
        let b = |v: bool| HirExpr::Literal(LiteralKind::Bool(v));
        HirExpr::StructInit {
            struct_name: struct_name.to_string(),
            type_args: Vec::new(),
            fields: vec![
                ("display".into(), i(self.display)),
                ("flex_dir".into(), i(self.flex_dir)),
                ("flex_grow".into(), f(self.flex_grow)),
                ("flex_shrink".into(), f(self.flex_shrink)),
                ("flex_wrap".into(), i(self.flex_wrap)),
                ("justify".into(), i(self.justify)),
                ("align_items".into(), i(self.align_items)),
                ("align_self".into(), i(self.align_self)),
                ("overflow".into(), i(self.overflow)),
                ("position".into(), i(self.position)),
                ("z_index".into(), i(self.z_index)),
                ("w".into(), f(self.w)),
                ("h".into(), f(self.h)),
                ("min_w".into(), f(self.min_w)),
                ("min_h".into(), f(self.min_h)),
                ("max_w".into(), f(self.max_w)),
                ("max_h".into(), f(self.max_h)),
                ("pt".into(), f(self.pt)),
                ("pr".into(), f(self.pr)),
                ("pb".into(), f(self.pb)),
                ("pl".into(), f(self.pl)),
                ("mt".into(), f(self.mt)),
                ("mr".into(), f(self.mr)),
                ("mb".into(), f(self.mb)),
                ("ml".into(), f(self.ml)),
                ("gap".into(), f(self.gap)),
                ("top".into(), f(self.top)),
                ("right".into(), f(self.right)),
                ("bottom".into(), f(self.bottom)),
                ("left".into(), f(self.left)),
                ("bg".into(), i(self.bg)),
                ("hover_bg".into(), i(self.hover_bg)),
                ("active_bg".into(), i(self.active_bg)),
                ("text_color".into(), i(self.text_color)),
                ("hover_text_color".into(), i(self.hover_text_color)),
                ("border_color".into(), i(self.border_color)),
                ("hover_border_color".into(), i(self.hover_border_color)),
                ("focus_border_color".into(), i(self.focus_border_color)),
                ("border_w".into(), f(self.border_w)),
                ("border_top_w".into(), f(self.border_top_w)),
                ("border_right_w".into(), f(self.border_right_w)),
                ("border_bottom_w".into(), f(self.border_bottom_w)),
                ("border_left_w".into(), f(self.border_left_w)),
                ("radius".into(), f(self.radius)),
                ("shadow".into(), i(self.shadow)),
                ("opacity".into(), f(self.opacity)),
                ("font_size".into(), f(self.font_size)),
                ("font_weight".into(), i(self.font_weight)),
                ("font_family".into(), i(self.font_family)),
                ("text_align".into(), i(self.text_align)),
                ("truncate".into(), b(self.truncate)),
                ("underline".into(), b(self.underline)),
                ("hover_underline".into(), b(self.hover_underline)),
                ("cursor".into(), i(self.cursor)),
                ("transition_ms".into(), i(self.transition_ms)),
                ("animate".into(), i(self.animate)),
            ],
        }
    }
}

fn apply_token(tw: &mut CompiledTw, raw: &str) -> bool {
    let (prefix, cls) = if let Some(rest) = raw.strip_prefix("hover:") {
        ("hover", rest)
    } else if let Some(rest) = raw.strip_prefix("active:") {
        ("active", rest)
    } else if let Some(rest) = raw.strip_prefix("focus:") {
        ("focus", rest)
    } else if let Some(rest) = raw.strip_prefix("dark:") {
        ("dark", rest)
    } else if let Some(rest) = raw.strip_prefix("light:") {
        ("light", rest)
    } else {
        ("", raw)
    };

    if prefix == "hover" {
        if let Some(c) = cls.strip_prefix("bg-").and_then(parse_color) {
            tw.hover_bg = c;
            return true;
        }
        if let Some(c) = cls.strip_prefix("text-").and_then(parse_color) {
            tw.hover_text_color = c;
            return true;
        }
        if let Some(c) = cls.strip_prefix("border-").and_then(parse_color) {
            tw.hover_border_color = c;
            return true;
        }
        if cls == "underline" {
            tw.hover_underline = true;
            return true;
        }
        if cls.starts_with("opacity-") {
            return true;
        }
        return false;
    }

    if prefix == "active" {
        if let Some(c) = cls.strip_prefix("bg-").and_then(parse_color) {
            tw.active_bg = c;
            return true;
        }
        return false;
    }

    if prefix == "focus" {
        if let Some(c) = cls.strip_prefix("border-").and_then(parse_color) {
            tw.focus_border_color = c;
            return true;
        }
        if cls.starts_with("ring") || cls.starts_with("outline") {
            return true;
        }
        return false;
    }

    // Layout & Flexbox
    match cls {
        "flex" | "inline-flex" => { tw.display = 1; return true; }
        "hidden" => { tw.display = 2; return true; }
        "block" | "inline-block" | "inline" => { tw.display = 3; return true; }
        "flex-row" => { tw.display = 1; tw.flex_dir = 1; return true; }
        "flex-col" => { tw.display = 1; tw.flex_dir = 2; return true; }
        "flex-1" | "flex-auto" | "grow" => { tw.flex_grow = 1.0; return true; }
        "flex-none" | "grow-0" => { tw.flex_grow = 0.0; return true; }
        "shrink-0" => { tw.flex_shrink = 0.0; return true; }
        "shrink" => { tw.flex_shrink = 1.0; return true; }
        "flex-wrap" => { tw.flex_wrap = 1; return true; }
        "flex-nowrap" => { tw.flex_wrap = 2; return true; }
        "justify-start" => { tw.justify = 1; return true; }
        "justify-center" => { tw.justify = 2; return true; }
        "justify-end" => { tw.justify = 3; return true; }
        "justify-between" => { tw.justify = 4; return true; }
        "justify-around" => { tw.justify = 5; return true; }
        "justify-evenly" => { tw.justify = 6; return true; }
        "items-start" => { tw.align_items = 1; return true; }
        "items-center" => { tw.align_items = 2; return true; }
        "items-end" => { tw.align_items = 3; return true; }
        "items-stretch" => { tw.align_items = 4; return true; }
        "self-start" => { tw.align_self = 1; return true; }
        "self-center" => { tw.align_self = 2; return true; }
        "self-end" => { tw.align_self = 3; return true; }
        "self-stretch" => { tw.align_self = 4; return true; }
        "overflow-hidden" | "overflow-x-hidden" | "overflow-y-hidden" => { tw.overflow = 1; return true; }
        "overflow-auto" | "overflow-y-auto" | "overflow-x-auto" => { tw.overflow = 2; return true; }
        "overflow-scroll" | "overflow-y-scroll" | "overflow-x-scroll" => { tw.overflow = 3; return true; }
        "overflow-visible" => { tw.overflow = 4; return true; }
        "relative" => { tw.position = 1; return true; }
        "absolute" | "fixed" => { tw.position = 2; return true; }
        "inset-0" => { tw.top = 0.0; tw.right = 0.0; tw.bottom = 0.0; tw.left = 0.0; return true; }
        "truncate" => { tw.truncate = true; return true; }
        "underline" => { tw.underline = true; return true; }
        "no-underline" => { tw.underline = false; return true; }
        "font-normal" => { tw.font_weight = 400; return true; }
        "font-medium" => { tw.font_weight = 500; return true; }
        "font-semibold" => { tw.font_weight = 600; return true; }
        "font-bold" | "font-extrabold" => { tw.font_weight = 700; return true; }
        "font-sans" => { tw.font_family = 1; return true; }
        "font-mono" => { tw.font_family = 2; return true; }
        "text-left" => { tw.text_align = 1; return true; }
        "text-center" => { tw.text_align = 2; return true; }
        "text-right" => { tw.text_align = 3; return true; }
        "text-2xs" => { tw.font_size = 10.0; return true; }
        "text-xs" => { tw.font_size = 11.5; return true; }
        "text-sm" => { tw.font_size = 13.0; return true; }
        "text-base" => { tw.font_size = 14.0; return true; }
        "text-lg" => { tw.font_size = 16.0; return true; }
        "text-xl" => { tw.font_size = 18.0; return true; }
        "text-2xl" => { tw.font_size = 22.0; return true; }
        "text-3xl" => { tw.font_size = 28.0; return true; }
        "text-4xl" => { tw.font_size = 34.0; return true; }
        "border" => { tw.border_w = 1.0; return true; }
        "border-0" | "border-none" => { tw.border_w = 0.0; return true; }
        "border-2" => { tw.border_w = 2.0; return true; }
        "border-4" => { tw.border_w = 4.0; return true; }
        "border-t" => { tw.border_top_w = 1.0; return true; }
        "border-r" => { tw.border_right_w = 1.0; return true; }
        "border-b" => { tw.border_bottom_w = 1.0; return true; }
        "border-l" => { tw.border_left_w = 1.0; return true; }
        "rounded-none" => { tw.radius = 0.0; return true; }
        "rounded-sm" => { tw.radius = 4.0; return true; }
        "rounded" => { tw.radius = 6.0; return true; }
        "rounded-md" => { tw.radius = 6.0; return true; }
        "rounded-lg" => { tw.radius = 8.0; return true; }
        "rounded-xl" => { tw.radius = 12.0; return true; }
        "rounded-2xl" => { tw.radius = 16.0; return true; }
        "rounded-3xl" => { tw.radius = 24.0; return true; }
        "rounded-full" => { tw.radius = 9999.0; return true; }
        "shadow-none" => { tw.shadow = 0; return true; }
        "shadow-sm" => { tw.shadow = 1; return true; }
        "shadow" | "shadow-md" => { tw.shadow = 2; return true; }
        "shadow-lg" => { tw.shadow = 3; return true; }
        "shadow-xl" => { tw.shadow = 4; return true; }
        "shadow-2xl" => { tw.shadow = 5; return true; }
        "cursor-pointer" => { tw.cursor = 1; return true; }
        "cursor-text" => { tw.cursor = 2; return true; }
        "cursor-default" => { tw.cursor = 3; return true; }
        "cursor-not-allowed" => { tw.cursor = 4; return true; }
        "cursor-ew-resize" | "cursor-col-resize" => { tw.cursor = 5; return true; }
        "cursor-ns-resize" | "cursor-row-resize" => { tw.cursor = 6; return true; }
        "cursor-grab" | "cursor-grabbing" => { tw.cursor = 7; return true; }
        "cursor-crosshair" => { tw.cursor = 8; return true; }
        "transition" | "transition-colors" | "transition-all" | "transition-opacity" => {
            if tw.transition_ms == 0 { tw.transition_ms = 140; }
            return true;
        }
        "transition-none" => { tw.transition_ms = -1; return true; }
        "animate-none" => { tw.animate = 0; return true; }
        "animate-pulse" => { tw.animate = 1; return true; }
        "animate-fade-in" => { tw.animate = 2; return true; }
        "animate-slide-up" => { tw.animate = 3; return true; }
        "animate-slide-left" => { tw.animate = 4; return true; }
        "animate-slide-right" => { tw.animate = 5; return true; }
        "animate-scale-in" => { tw.animate = 6; return true; }
        // Harmless CSS ergonomic hints (accepted silently)
        "select-none" | "select-text" | "whitespace-nowrap" | "whitespace-pre-wrap"
        | "break-words" | "outline-none" | "antialiased" | "uppercase"
        | "lowercase" | "capitalize" | "italic" | "not-italic" | "pointer-events-none"
        | "pointer-events-auto" | "box-border" => return true,
        _ => {}
    }

    // Duration (`duration-75` .. `duration-500`)
    if let Some(rest) = cls.strip_prefix("duration-") {
        if let Ok(ms) = rest.parse::<i64>() {
            tw.transition_ms = ms;
            return true;
        }
        return true;
    }

    // CSS easing/leading/tracking hints
    if cls.starts_with("ease-") || cls.starts_with("leading-") || cls.starts_with("tracking-") {
        return true;
    }

    // Z-index
    if let Some(rest) = cls.strip_prefix("z-") {
        if let Ok(z) = rest.parse::<i64>() {
            tw.z_index = z;
            return true;
        }
    }

    // Opacity
    if let Some(rest) = cls.strip_prefix("opacity-") {
        if let Ok(v) = rest.parse::<f64>() {
            tw.opacity = (v / 100.0).clamp(0.0, 1.0);
            return true;
        }
    }

    // Arbitrary radius: `rounded-[14px]`
    if let Some(v) = cls.strip_prefix("rounded-").and_then(parse_arbitrary_px) {
        tw.radius = v;
        return true;
    }

    // Arbitrary font size: `text-[11.5px]`
    if let Some(v) = cls.strip_prefix("text-").and_then(parse_arbitrary_px) {
        tw.font_size = v;
        return true;
    }

    // Spacing: padding / margin / gap
    if let Some(v) = cls.strip_prefix("p-").and_then(parse_spacing) {
        tw.pt = v; tw.pr = v; tw.pb = v; tw.pl = v; return true;
    }
    if let Some(v) = cls.strip_prefix("px-").and_then(parse_spacing) {
        tw.pl = v; tw.pr = v; return true;
    }
    if let Some(v) = cls.strip_prefix("py-").and_then(parse_spacing) {
        tw.pt = v; tw.pb = v; return true;
    }
    if let Some(v) = cls.strip_prefix("pt-").and_then(parse_spacing) { tw.pt = v; return true; }
    if let Some(v) = cls.strip_prefix("pr-").and_then(parse_spacing) { tw.pr = v; return true; }
    if let Some(v) = cls.strip_prefix("pb-").and_then(parse_spacing) { tw.pb = v; return true; }
    if let Some(v) = cls.strip_prefix("pl-").and_then(parse_spacing) { tw.pl = v; return true; }

    if let Some(v) = cls.strip_prefix("m-").and_then(parse_spacing) {
        tw.mt = v; tw.mr = v; tw.mb = v; tw.ml = v; return true;
    }
    if let Some(v) = cls.strip_prefix("mx-").and_then(parse_spacing_or_auto) {
        tw.ml = v; tw.mr = v; return true;
    }
    if let Some(v) = cls.strip_prefix("my-").and_then(parse_spacing_or_auto) {
        tw.mt = v; tw.mb = v; return true;
    }
    if let Some(v) = cls.strip_prefix("mt-").and_then(parse_spacing_or_auto) { tw.mt = v; return true; }
    if let Some(v) = cls.strip_prefix("mr-").and_then(parse_spacing_or_auto) { tw.mr = v; return true; }
    if let Some(v) = cls.strip_prefix("mb-").and_then(parse_spacing_or_auto) { tw.mb = v; return true; }
    if let Some(v) = cls.strip_prefix("ml-").and_then(parse_spacing_or_auto) { tw.ml = v; return true; }

    if let Some(v) = cls.strip_prefix("gap-").and_then(parse_spacing) { tw.gap = v; return true; }
    if let Some(v) = cls.strip_prefix("space-x-").and_then(parse_spacing) { tw.gap = v; return true; }
    if let Some(v) = cls.strip_prefix("space-y-").and_then(parse_spacing) { tw.gap = v; return true; }

    // Position offsets
    if let Some(v) = cls.strip_prefix("top-").and_then(parse_spacing) { tw.top = v; return true; }
    if let Some(v) = cls.strip_prefix("right-").and_then(parse_spacing) { tw.right = v; return true; }
    if let Some(v) = cls.strip_prefix("bottom-").and_then(parse_spacing) { tw.bottom = v; return true; }
    if let Some(v) = cls.strip_prefix("left-").and_then(parse_spacing) { tw.left = v; return true; }

    // Sizing
    if let Some(v) = cls.strip_prefix("size-").and_then(parse_size) {
        tw.w = v; tw.h = v; return true;
    }
    if let Some(v) = cls.strip_prefix("w-").and_then(parse_size) { tw.w = v; return true; }
    if let Some(v) = cls.strip_prefix("h-").and_then(parse_size) { tw.h = v; return true; }
    if let Some(v) = cls.strip_prefix("min-w-").and_then(parse_size) { tw.min_w = v; return true; }
    if let Some(v) = cls.strip_prefix("min-h-").and_then(parse_size) { tw.min_h = v; return true; }
    if let Some(v) = cls.strip_prefix("max-w-").and_then(parse_max_size) { tw.max_w = v; return true; }
    if let Some(v) = cls.strip_prefix("max-h-").and_then(parse_size) { tw.max_h = v; return true; }

    // Colors
    if let Some(c) = cls.strip_prefix("bg-").and_then(parse_color) {
        tw.bg = c;
        return true;
    }
    if let Some(c) = cls.strip_prefix("text-").and_then(parse_color) {
        tw.text_color = c;
        return true;
    }
    if let Some(c) = cls.strip_prefix("border-").and_then(parse_color) {
        tw.border_color = c;
        return true;
    }

    false
}

fn parse_arbitrary_px(s: &str) -> Option<f64> {
    let inner = s.strip_prefix('[')?.strip_suffix(']')?;
    let num = inner.strip_suffix("px").unwrap_or(inner);
    num.parse::<f64>().ok()
}

fn parse_spacing(s: &str) -> Option<f64> {
    if s == "px" {
        return Some(1.0);
    }
    if let Some(v) = parse_arbitrary_px(s) {
        return Some(v);
    }
    let n = s.parse::<f64>().ok()?;
    Some(n * 4.0)
}

fn parse_spacing_or_auto(s: &str) -> Option<f64> {
    if s == "auto" {
        return Some(-4.0);
    }
    parse_spacing(s)
}

fn parse_size(s: &str) -> Option<f64> {
    match s {
        "full" => Some(-2.0),
        "screen" => Some(-3.0),
        "auto" | "fit" | "min" | "max" => Some(-4.0),
        "1/2" => Some(-50.0),
        "1/3" => Some(-33.333),
        "2/3" => Some(-66.666),
        "1/4" => Some(-25.0),
        "3/4" => Some(-75.0),
        _ => parse_spacing(s),
    }
}

fn parse_max_size(s: &str) -> Option<f64> {
    match s {
        "xs" => Some(320.0),
        "sm" => Some(384.0),
        "md" => Some(448.0),
        "lg" => Some(512.0),
        "xl" => Some(576.0),
        "2xl" => Some(672.0),
        "3xl" => Some(768.0),
        "4xl" => Some(896.0),
        "5xl" => Some(1024.0),
        "6xl" => Some(1152.0),
        "none" => Some(-1.0),
        _ => parse_size(s),
    }
}

fn parse_color(spec: &str) -> Option<i64> {
    let (base, alpha_pct) = match spec.split_once('/') {
        Some((b, a)) => (b, a.parse::<u32>().ok()),
        None => (spec, None),
    };

    // Arbitrary hex: `[#18181b]` or `[#18181bcc]`
    if let Some(hex_raw) = base.strip_prefix("[#").and_then(|x| x.strip_suffix(']')) {
        let mut rgba = match hex_raw.len() {
            6 => {
                let rgb = u32::from_str_radix(hex_raw, 16).ok()?;
                (rgb << 8) | 0xFF
            }
            8 => u32::from_str_radix(hex_raw, 16).ok()?,
            _ => return None,
        };
        if let Some(pct) = alpha_pct {
            let a = ((pct.min(100) * 255) / 100) & 0xFF;
            rgba = (rgba & 0xFFFFFF00) | a;
        }
        return Some(rgba as i64);
    }

    // Semantic theme tokens (negative IDs resolved via ThemeContext)
    if alpha_pct.is_none() {
        let sem = match base {
            "bg" => Some(TOK_BG),
            "surface" => Some(TOK_SURFACE),
            "elevated" => Some(TOK_ELEVATED),
            "modal" => Some(TOK_MODAL),
            "sidebar" => Some(TOK_SIDEBAR),
            "rail" => Some(TOK_RAIL),
            "hover" => Some(TOK_HOVER),
            "active" => Some(TOK_ACTIVE),
            "pill" => Some(TOK_PILL),
            "input" => Some(TOK_INPUT),
            "backdrop" => Some(TOK_BACKDROP),
            "accent" => Some(TOK_ACCENT),
            "accent-hover" => Some(TOK_ACCENT_HOVER),
            "accent-soft" => Some(TOK_ACCENT_SOFT),
            "primary" => Some(TOK_PRIMARY),
            "secondary" => Some(TOK_SECONDARY),
            "muted" => Some(TOK_MUTED),
            "subtle" => Some(TOK_SUBTLE),
            "strong" => Some(TOK_STRONG),
            "success" => Some(TOK_SUCCESS),
            "warning" => Some(TOK_WARNING),
            "danger" => Some(TOK_DANGER),
            "info" => Some(TOK_INFO),
            "transparent" => Some(TOK_TRANSPARENT),
            _ => None,
        };
        if sem.is_some() {
            return sem;
        }
    }

    let rgb: u32 = match base {
        "white" => 0xFFFFFF,
        "black" => 0x000000,
        "transparent" => return Some(TOK_TRANSPARENT),
        // Zinc / Slate / Gray / Neutral
        "zinc-50" | "gray-50" | "slate-50" => 0xFAFAFA,
        "zinc-100" | "gray-100" | "slate-100" => 0xF4F4F5,
        "zinc-200" | "gray-200" | "slate-200" => 0xE4E4E7,
        "zinc-300" | "gray-300" | "slate-300" => 0xD4D4D8,
        "zinc-400" | "gray-400" | "slate-400" => 0xA1A1AA,
        "zinc-500" | "gray-500" | "slate-500" => 0x71717A,
        "zinc-600" | "gray-600" | "slate-600" => 0x52525B,
        "zinc-700" | "gray-700" | "slate-700" => 0x3F3F46,
        "zinc-800" | "gray-800" | "slate-800" => 0x27272A,
        "zinc-900" | "gray-900" | "slate-900" => 0x18181B,
        "zinc-950" | "gray-950" | "slate-950" => 0x09090B,
        // Blue / Sky / Indigo
        "blue-300" | "sky-300" => 0x93C5FD,
        "blue-400" | "sky-400" => 0x60A5FA,
        "blue-500" | "sky-500" => 0x3B82F6,
        "blue-600" | "sky-600" => 0x2563EB,
        "blue-700" => 0x1D4ED8,
        "blue-900" => 0x1E3A8A,
        "indigo-400" => 0x818CF8,
        "indigo-500" => 0x6366F1,
        "indigo-600" => 0x4F46E5,
        // Emerald / Green
        "emerald-400" | "green-400" => 0x4ADE80,
        "emerald-500" | "green-500" => 0x22C55E,
        "emerald-600" | "green-600" => 0x16A34A,
        "emerald-900" | "green-900" => 0x14532D,
        // Amber / Yellow / Orange
        "amber-400" | "yellow-400" => 0xFBBF24,
        "amber-500" | "yellow-500" => 0xF59E0B,
        "orange-400" => 0xFB923C,
        "orange-500" => 0xF97316,
        // Red / Rose
        "red-400" | "rose-400" => 0xF87171,
        "red-500" | "rose-500" => 0xEF4444,
        "red-600" | "rose-600" => 0xDC2626,
        "red-900" | "rose-900" => 0x7F1D1D,
        // Violet / Purple / Cyan / Teal / Pink
        "violet-400" | "purple-400" => 0xA78BFA,
        "violet-500" | "purple-500" => 0x8B5CF6,
        "violet-600" | "purple-600" => 0x7C3AED,
        "cyan-400" | "teal-400" => 0x22D3EE,
        "cyan-500" | "teal-500" => 0x06B6D4,
        "pink-400" | "fuchsia-400" => 0xF472B6,
        "pink-500" | "fuchsia-500" => 0xEC4899,
        _ => return None,
    };

    let alpha = match alpha_pct {
        Some(pct) => ((pct.min(100) * 255) / 100) & 0xFF,
        None => 0xFF,
    };
    Some((((rgb << 8) | alpha) as u64) as i64)
}
