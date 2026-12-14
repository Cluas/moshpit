//! Crisp monochrome vector brand glyphs for mainstream coding agents.
//!
//! Drawn directly with NSH's `<canvas>` (`svg_path` + `Painter`), scaled from
//! a unified `24x24` coordinate grid (`2.0..=22.0` safe inset) so every icon
//! stays razor-sharp at any display density and recolors automatically with the
//! current semantic light/dark tokens.

use std::{f32::consts::TAU, sync::LazyLock};

use nsh_core::{
    canvas::{FillRule, LineCap, LineJoin, Num, Path, PathOp, svg_path},
    color::Hsla,
    prelude::*,
};

use crate::ui::tokens::token;

/// Logical size (pt) of an agent glyph centered inside the `28x28` identity
/// badge (`mark::agent_identity_mark`), leaving a comfortable 6 pt margin.
pub const GLYPH_SIZE: f32 = 16.0;

const VIEWBOX: f32 = 24.0;
const CENTER: f32 = 12.0;

/// Mainstream coding agents that render a dedicated vector brand mark.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AgentBrand {
    Claude,
    Agy,
    Codex,
    Gemini,
    Cursor,
    OpenCode,
    Copilot,
    Cline,
    Kimi,
    CodeBuddy,
    Qwen,
    Kiro,
    Aider,
    Qoder,
    Goose,
    Amp,
    Factory,
}

impl AgentBrand {
    /// Every supported coding agent brand in gallery order.
    pub const ALL: [AgentBrand; 17] = [
        AgentBrand::Claude,
        AgentBrand::Agy,
        AgentBrand::Codex,
        AgentBrand::Gemini,
        AgentBrand::Cursor,
        AgentBrand::OpenCode,
        AgentBrand::Copilot,
        AgentBrand::Cline,
        AgentBrand::Kimi,
        AgentBrand::CodeBuddy,
        AgentBrand::Qwen,
        AgentBrand::Kiro,
        AgentBrand::Aider,
        AgentBrand::Qoder,
        AgentBrand::Goose,
        AgentBrand::Amp,
        AgentBrand::Factory,
    ];

    /// Resolves a normalized or raw agent command/id into its [`AgentBrand`], or
    /// `None` if unknown.
    pub fn parse(agent: &str) -> Option<Self> {
        let lower = agent.trim().to_ascii_lowercase();
        if lower.is_empty() {
            return None;
        }
        Some(match lower.as_str() {
            "claude" | "claude-code" => Self::Claude,
            s if s.starts_with("claude") => Self::Claude,
            "agy" | "antigravity" | "antigravity-cli" => Self::Agy,
            "codex" | "codex-cli" => Self::Codex,
            "gemini" | "gemini-cli" => Self::Gemini,
            "cursor" | "cursor-agent" => Self::Cursor,
            "opencode" => Self::OpenCode,
            "copilot" | "gh-copilot" | "github-copilot" => Self::Copilot,
            "cline" => Self::Cline,
            "kimi" | "kimi-cli" => Self::Kimi,
            "codebuddy" | "cbc" => Self::CodeBuddy,
            "qwen" | "qwen-code" => Self::Qwen,
            "kiro" | "kiro-cli" => Self::Kiro,
            "aider" => Self::Aider,
            "qoder" | "qodercli" => Self::Qoder,
            "goose" => Self::Goose,
            "amp" => Self::Amp,
            "factory" | "droid" => Self::Factory,
            _ => return None,
        })
    }

    /// Stable short identifier used for test ids (`agent-glyph-<id>`).
    pub const fn id(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Agy => "agy",
            Self::Codex => "codex",
            Self::Gemini => "gemini",
            Self::Cursor => "cursor",
            Self::OpenCode => "opencode",
            Self::Copilot => "copilot",
            Self::Cline => "cline",
            Self::Kimi => "kimi",
            Self::CodeBuddy => "codebuddy",
            Self::Qwen => "qwen",
            Self::Kiro => "kiro",
            Self::Aider => "aider",
            Self::Qoder => "qoder",
            Self::Goose => "goose",
            Self::Amp => "amp",
            Self::Factory => "factory",
        }
    }

    /// Semantic `(foreground, soft-background)` color tokens for this brand.
    pub const fn tokens(self) -> (&'static str, &'static str) {
        match self {
            Self::Claude => ("agent-claude", "agent-claude-soft"),
            Self::Agy => ("agent-agy", "agent-agy-soft"),
            Self::Codex => ("agent-codex", "agent-codex-soft"),
            Self::Gemini => ("agent-gemini", "agent-gemini-soft"),
            Self::Cursor | Self::OpenCode => ("agent-neutral", "agent-neutral-soft"),
            Self::Copilot | Self::Cline | Self::Kimi | Self::CodeBuddy => {
                ("agent-blue", "agent-blue-soft")
            }
            Self::Qwen | Self::Kiro => ("agent-violet", "agent-violet-soft"),
            Self::Aider | Self::Qoder => ("agent-teal", "agent-teal-soft"),
            Self::Goose | Self::Amp | Self::Factory => ("agent-amber", "agent-amber-soft"),
        }
    }
}

/// Renders the vector brand glyph for `brand` at `size` × `size` pt.
///
/// The canvas ignores pointer events and hides from accessibility so the row
/// or card around it handles taps and voice labels uniformly.
pub fn brand_glyph(brand: AgentBrand, size: f32) -> AnyElement {
    let (fg, _bg) = brand.tokens();
    canvas(move || paint_brand(brand, color(token(fg)), size))
        .w(px(size))
        .h(px(size))
        .pointer_events(PointerEvents::None)
        .accessibility_elements_hidden(true)
        .test_id(&format!("agent-glyph-{}", brand.id()))
        .into_element()
}

/// Records the drawing operations for `brand` tinted to `fg` in `size` × `size`
/// points. Pure so tests can inspect every path and coordinate directly.
pub fn paint_brand(brand: AgentBrand, fg: Hsla, size: f32) -> Painter {
    let s = (size / VIEWBOX).max(0.01);
    let p = Painter::new().save().scale(s, s);
    let p = match brand {
        AgentBrand::Claude => paint_claude(p, fg),
        AgentBrand::Agy => p.fill_color(fg).fill_path(&AGY_PATH, FillRule::NonZero),
        AgentBrand::Codex => paint_codex(p, fg),
        AgentBrand::Gemini => p.fill_color(fg).fill_path(&GEMINI_PATH, FillRule::NonZero),
        AgentBrand::Cursor => paint_cursor(p, fg),
        AgentBrand::OpenCode => paint_opencode(p, fg),
        AgentBrand::Copilot => paint_copilot(p, fg),
        AgentBrand::Cline => paint_cline(p, fg),
        AgentBrand::Kimi => paint_kimi(p, fg),
        AgentBrand::CodeBuddy => paint_codebuddy(p, fg),
        AgentBrand::Qwen => p.fill_color(fg).fill_path(&QWEN_PATH, FillRule::EvenOdd),
        AgentBrand::Kiro => p.fill_color(fg).fill_path(&KIRO_PATH, FillRule::EvenOdd),
        AgentBrand::Aider => paint_aider(p, fg),
        AgentBrand::Qoder => paint_qoder(p, fg),
        AgentBrand::Goose => p.fill_color(fg).fill_path(&GOOSE_PATH, FillRule::NonZero),
        AgentBrand::Amp => p.fill_color(fg).fill_path(&AMP_PATH, FillRule::NonZero),
        AgentBrand::Factory => paint_factory(p, fg),
    };
    p.restore()
}

// Antigravity: sleek floating arched A-wing without crossbar.
static AGY_PATH: LazyLock<Path> = LazyLock::new(|| {
    svg_path(
        "M 12.0 3.2 \
         C 10.2 3.2 9.1 5.6 7.5 9.8 \
         L 4.0 18.7 \
         C 3.5 19.9 4.5 21.0 5.8 20.4 \
         C 8.2 19.3 9.7 13.8 12.0 13.8 \
         C 14.3 13.8 15.8 19.3 18.2 20.4 \
         C 19.5 21.0 20.5 19.9 20.0 18.7 \
         L 16.5 9.8 \
         C 14.9 5.6 13.8 3.2 12.0 3.2 Z",
    )
});

// Gemini: 4-point concave sparkle star.
static GEMINI_PATH: LazyLock<Path> = LazyLock::new(|| {
    svg_path(
        "M 12.0 2.2 \
         C 12.6 8.3 15.7 11.4 21.8 12.0 \
         C 15.7 12.6 12.6 15.7 12.0 21.8 \
         C 11.4 15.7 8.3 12.6 2.2 12.0 \
         C 8.3 11.4 11.4 8.3 12.0 2.2 Z",
    )
});

// Qwen: 6-point faceted star with hollow hexagonal center.
static QWEN_PATH: LazyLock<Path> = LazyLock::new(|| {
    let mut ops = Vec::with_capacity(22);
    for i in 0..12 {
        let angle = -TAU / 4.0 + (i as f32) * (TAU / 12.0);
        let r = if i % 2 == 0 { 9.5 } else { 5.0 };
        let (sin, cos) = angle.sin_cos();
        let x = Num::Const(CENTER + r * cos);
        let y = Num::Const(CENTER + r * sin);
        ops.push(if i == 0 {
            PathOp::MoveTo(x, y)
        } else {
            PathOp::LineTo(x, y)
        });
    }
    ops.push(PathOp::Close);
    for i in 0..6 {
        let angle = -TAU / 4.0 + (i as f32) * (TAU / 6.0);
        let r = 2.6;
        let (sin, cos) = angle.sin_cos();
        let x = Num::Const(CENTER + r * cos);
        let y = Num::Const(CENTER + r * sin);
        ops.push(if i == 0 {
            PathOp::MoveTo(x, y)
        } else {
            PathOp::LineTo(x, y)
        });
    }
    ops.push(PathOp::Close);
    Path::from(ops)
});

// Kiro: rounded-dome ghost silhouette with even-odd oval eye cutouts.
static KIRO_PATH: LazyLock<Path> = LazyLock::new(|| {
    svg_path(
        "M 12.0 3.4 \
         C 7.9 3.4 5.0 6.5 5.0 10.6 \
         V 19.3 \
         C 5.0 20.1 5.9 20.5 6.5 19.9 \
         L 8.8 17.8 \
         L 12.0 20.2 \
         L 15.2 17.8 \
         L 17.5 19.9 \
         C 18.1 20.5 19.0 20.1 19.0 19.3 \
         V 10.6 \
         C 19.0 6.5 16.1 3.4 12.0 3.4 Z \
         M 9.3 8.8 \
         C 10.1 8.8 10.6 9.5 10.6 10.7 \
         C 10.6 11.9 10.1 12.6 9.3 12.6 \
         C 8.5 12.6 8.0 11.9 8.0 10.7 \
         C 8.0 9.5 8.5 8.8 9.3 8.8 Z \
         M 14.7 8.8 \
         C 15.5 8.8 16.0 9.5 16.0 10.7 \
         C 16.0 11.9 15.5 12.6 14.7 12.6 \
         C 13.9 12.6 13.4 11.9 13.4 10.7 \
         C 13.4 9.5 13.9 8.8 14.7 8.8 Z",
    )
});

// Goose: minimalist geometric origami goose facing right.
static GOOSE_PATH: LazyLock<Path> = LazyLock::new(|| {
    svg_path(
        "M 15.0 4.4 \
         C 13.5 4.4 12.5 5.5 12.4 7.1 \
         L 11.6 12.0 \
         C 9.4 12.0 6.2 13.3 4.2 15.4 \
         C 5.4 17.8 8.3 19.6 12.0 19.6 \
         C 15.3 19.6 17.3 17.4 17.1 14.2 \
         L 16.3 9.2 \
         L 20.2 7.5 \
         L 16.6 5.9 \
         C 16.2 5.0 15.7 4.4 15.0 4.4 Z",
    )
});

// Amp: crisp high-contrast lightning bolt.
static AMP_PATH: LazyLock<Path> =
    LazyLock::new(|| svg_path("M 13.8 2.6 L 5.4 13.3 H 11.2 L 10.2 21.4 L 18.6 10.7 H 12.8 Z"));

// Claude: 12 organic sunburst spokes around a solid hub.
fn paint_claude(p: Painter, fg: Hsla) -> Painter {
    // Radii and degree nudges give Claude's signature lively, slightly
    // asymmetric starburst instead of a mechanical asterisk.
    const SPOKES: [(f32, f32); 12] = [
        (9.6, -2.0),
        (8.1, 3.0),
        (9.3, -2.0),
        (7.7, 2.0),
        (9.7, -3.0),
        (8.3, 2.0),
        (9.5, -2.0),
        (7.9, 3.0),
        (9.6, -1.0),
        (8.2, 2.0),
        (9.1, -2.0),
        (8.5, 2.0),
    ];
    let mut p = p
        .stroke_color(fg)
        .line_width(1.85)
        .line_cap(LineCap::Round)
        .begin_path();
    for (i, (len, deg_offset)) in SPOKES.iter().enumerate() {
        let angle = -TAU / 4.0 + ((i as f32) * 30.0 + deg_offset).to_radians();
        let (sin, cos) = angle.sin_cos();
        p = p
            .move_to(CENTER, CENTER)
            .line_to(CENTER + len * cos, CENTER + len * sin);
    }
    p.stroke()
        .fill_color(fg)
        .begin_path()
        .arc(CENTER, CENTER, 2.65, 0.0, TAU)
        .fill()
}

// Codex: OpenAI 6-fold interlocking knot.
fn paint_codex(p: Painter, fg: Hsla) -> Painter {
    // Inner hexagon apothem `h`, lobe center radius `d`, lobe radius `r = 0.5*d + h`
    // guarantees each straight chord is tangent to its outer lobe and the loop
    // joins cleanly at the outer perimeter notch between adjacent lobes.
    const D: f32 = 4.6;
    const H: f32 = 1.95;
    let r = 0.5 * D + H;
    let cx0 = D * (-30.0_f32).to_radians().cos();
    let cy0 = D * (-30.0_f32).to_radians().sin();
    let x_start = -H / 3.0_f32.sqrt();
    let b = D * 3.0_f32.sqrt();
    let r_notch = (b + (b * b - 4.0 * (D * D - r * r)).sqrt()) * 0.5;
    let notch_x = r_notch * (-60.0_f32).to_radians().cos();
    let notch_y = r_notch * (-60.0_f32).to_radians().sin();
    let start_ang = TAU / 4.0;
    let end_ang = (notch_y - cy0).atan2(notch_x - cx0);

    let mut p = p
        .stroke_color(fg)
        .line_width(1.65)
        .line_cap(LineCap::Round)
        .line_join(LineJoin::Round);

    for k in 0..6 {
        let rot = -(k as f32) * (TAU / 6.0);
        p = p
            .save()
            .translate(CENTER, CENTER)
            .rotate(rot)
            .begin_path()
            .move_to(x_start, H)
            .line_to(cx0, H)
            .arc_counterclockwise(cx0, cy0, r, start_ang, end_ang)
            .stroke()
            .restore();
    }
    p
}

// Cursor: isometric 3D cube with tonal facets and crisp bevel edges.
fn paint_cursor(p: Painter, fg: Hsla) -> Painter {
    let r = 9.4_f32;
    let dx = r * (30.0_f32).to_radians().cos();
    let dy = r * (30.0_f32).to_radians().sin();
    let top = (CENTER, CENTER - r);
    let tr = (CENTER + dx, CENTER - dy);
    let br = (CENTER + dx, CENTER + dy);
    let bot = (CENTER, CENTER + r);
    let bl = (CENTER - dx, CENTER + dy);
    let tl = (CENTER - dx, CENTER - dy);

    p.fill_color(fg.opacity(0.28))
        .begin_path()
        .move_to(top.0, top.1)
        .line_to(tr.0, tr.1)
        .line_to(CENTER, CENTER)
        .line_to(tl.0, tl.1)
        .close_path()
        .fill()
        .fill_color(fg.opacity(0.56))
        .begin_path()
        .move_to(tl.0, tl.1)
        .line_to(CENTER, CENTER)
        .line_to(bot.0, bot.1)
        .line_to(bl.0, bl.1)
        .close_path()
        .fill()
        .fill_color(fg)
        .begin_path()
        .move_to(CENTER, CENTER)
        .line_to(tr.0, tr.1)
        .line_to(br.0, br.1)
        .line_to(bot.0, bot.1)
        .close_path()
        .fill()
        .stroke_color(fg)
        .line_width(1.3)
        .line_cap(LineCap::Round)
        .line_join(LineJoin::Round)
        .begin_path()
        .move_to(top.0, top.1)
        .line_to(tr.0, tr.1)
        .line_to(br.0, br.1)
        .line_to(bot.0, bot.1)
        .line_to(bl.0, bl.1)
        .line_to(tl.0, tl.1)
        .close_path()
        .move_to(tl.0, tl.1)
        .line_to(CENTER, CENTER)
        .line_to(tr.0, tr.1)
        .move_to(CENTER, CENTER)
        .line_to(bot.0, bot.1)
        .stroke()
}

// OpenCode: double nested geometric squares (`▣`).
fn paint_opencode(p: Painter, fg: Hsla) -> Painter {
    let outer = bounds(point(px(3.8), px(3.8)), size(px(16.4), px(16.4)));
    let cutout = bounds(point(px(6.8), px(6.8)), size(px(10.4), px(10.4)));
    let core = bounds(point(px(9.2), px(9.2)), size(px(5.6), px(5.6)));
    p.fill_color(fg)
        .begin_path()
        .rect(outer)
        .rect(cutout)
        .fill_with(FillRule::EvenOdd)
        .begin_path()
        .rect(core)
        .fill()
}

// Copilot: rounded helmet crest, visor goggles, and twin pill eyes.
fn paint_copilot(p: Painter, fg: Hsla) -> Painter {
    let visor = bounds(point(px(3.2), px(8.2)), size(px(17.6), px(10.4)));
    let left_eye = bounds(point(px(8.4), px(11.1)), size(px(2.1), px(4.6)));
    let right_eye = bounds(point(px(13.5), px(11.1)), size(px(2.1), px(4.6)));
    p.stroke_color(fg)
        .line_width(1.8)
        .line_cap(LineCap::Round)
        .line_join(LineJoin::Round)
        .begin_path()
        .round_rect(visor, px(4.4))
        .move_to(6.8, 8.2)
        .bezier_curve_to(
            point(px(8.0), px(4.8)),
            point(px(16.0), px(4.8)),
            point(px(17.2), px(8.2)),
        )
        .stroke()
        .fill_color(fg)
        .begin_path()
        .round_rect(left_eye, px(1.05))
        .round_rect(right_eye, px(1.05))
        .fill()
}

// Cline: friendly bot head + top antenna + twin circular eyes.
fn paint_cline(p: Painter, fg: Hsla) -> Painter {
    let head = bounds(point(px(4.2), px(7.6)), size(px(15.6), px(12.2)));
    p.stroke_color(fg)
        .line_width(1.85)
        .line_cap(LineCap::Round)
        .line_join(LineJoin::Round)
        .begin_path()
        .round_rect(head, px(3.8))
        .move_to(CENTER, 7.6)
        .line_to(CENTER, 5.2)
        .stroke()
        .fill_color(fg)
        .begin_path()
        .arc(CENTER, 4.1, 1.35, 0.0, TAU)
        .move_to(10.2, 13.7)
        .arc(8.8, 13.7, 1.4, 0.0, TAU)
        .move_to(16.6, 13.7)
        .arc(15.2, 13.7, 1.4, 0.0, TAU)
        .fill()
}

// Kimi: geometric K with an orbital star dot.
fn paint_kimi(p: Painter, fg: Hsla) -> Painter {
    p.stroke_color(fg)
        .line_width(2.2)
        .line_cap(LineCap::Round)
        .line_join(LineJoin::Round)
        .begin_path()
        .move_to(6.6, 5.0)
        .line_to(6.6, 19.0)
        .move_to(14.8, 5.4)
        .line_to(7.0, 12.2)
        .line_to(15.4, 19.0)
        .stroke()
        .fill_color(fg)
        .begin_path()
        .arc(18.0, 6.2, 1.65, 0.0, TAU)
        .fill()
}

// CodeBuddy: balanced code chevrons with central spark dot.
fn paint_codebuddy(p: Painter, fg: Hsla) -> Painter {
    p.stroke_color(fg)
        .line_width(2.05)
        .line_cap(LineCap::Round)
        .line_join(LineJoin::Round)
        .begin_path()
        .move_to(8.8, 7.2)
        .line_to(3.8, CENTER)
        .line_to(8.8, 16.8)
        .move_to(15.2, 7.2)
        .line_to(20.2, CENTER)
        .line_to(15.2, 16.8)
        .stroke()
        .fill_color(fg)
        .begin_path()
        .arc(CENTER, CENTER, 1.65, 0.0, TAU)
        .fill()
}

// Aider: angular flat-apex terminal A with solid crossbar.
fn paint_aider(p: Painter, fg: Hsla) -> Painter {
    p.stroke_color(fg)
        .line_width(2.15)
        .line_cap(LineCap::Round)
        .line_join(LineJoin::Round)
        .begin_path()
        .move_to(5.4, 19.4)
        .line_to(10.3, 4.8)
        .line_to(13.7, 4.8)
        .line_to(18.6, 19.4)
        .move_to(7.7, 14.5)
        .line_to(16.3, 14.5)
        .stroke()
}

// Qoder: bold geometric ring with terminal diagonal tail.
fn paint_qoder(p: Painter, fg: Hsla) -> Painter {
    p.stroke_color(fg)
        .line_width(2.2)
        .line_cap(LineCap::Round)
        .begin_path()
        .arc(11.3, 11.3, 6.9, 0.0, TAU)
        .move_to(13.8, 13.8)
        .line_to(19.5, 19.5)
        .stroke()
}

// Factory / Droid: 6-tooth industrial rotor with hollow ring and solid core.
fn paint_factory(p: Painter, fg: Hsla) -> Painter {
    const TEETH: usize = 6;
    const R_OUT: f32 = 9.3;
    const R_ROOT: f32 = 7.0;
    const R_HOLE: f32 = 4.3;

    let mut p = p.fill_color(fg).begin_path();
    let step = TAU / (TEETH as f32);
    for i in 0..TEETH {
        let base = -TAU / 4.0 + (i as f32) * step;
        let pts = [
            (R_ROOT, base - step * 0.30),
            (R_OUT, base - step * 0.16),
            (R_OUT, base + step * 0.16),
            (R_ROOT, base + step * 0.30),
        ];
        for (j, (rad, ang)) in pts.iter().enumerate() {
            let (sin, cos) = ang.sin_cos();
            let x = CENTER + rad * cos;
            let y = CENTER + rad * sin;
            p = if i == 0 && j == 0 {
                p.move_to(x, y)
            } else {
                p.line_to(x, y)
            };
        }
    }
    p.close_path()
        .move_to(CENTER + R_HOLE, CENTER)
        .arc(CENTER, CENTER, R_HOLE, 0.0, TAU)
        .fill_with(FillRule::EvenOdd)
        .begin_path()
        .arc(CENTER, CENTER, 2.05, 0.0, TAU)
        .fill()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{theme::AppTheme, ui::tokens};
    use nsh_core::{canvas::CanvasOp, color::Rgba};

    fn parse_bounds_ok(ops: &[CanvasOp], size: f32) {
        assert!(!ops.is_empty(), "drawing produced no canvas operations");
        assert!(
            ops.iter().any(CanvasOp::paints),
            "drawing has no fill/stroke operation"
        );
        let mut scale = 1.0_f32;
        let check_xy = |x: f32, y: f32, s: f32| {
            assert!(x.is_finite() && y.is_finite(), "non-finite ({x}, {y})");
            let sx = x * s;
            let sy = y * s;
            assert!(
                (-0.5..=size + 0.5).contains(&sx) && (-0.5..=size + 0.5).contains(&sy),
                "coordinate ({sx}, {sy}) out of bounds 0..={size}"
            );
        };
        let check_path = |path_ops: &[PathOp], s: f32| {
            for op in path_ops {
                match op {
                    PathOp::MoveTo(Num::Const(x), Num::Const(y))
                    | PathOp::LineTo(Num::Const(x), Num::Const(y)) => check_xy(*x, *y, s),
                    PathOp::QuadTo(
                        [Num::Const(cx), Num::Const(cy), Num::Const(x), Num::Const(y)],
                    ) => {
                        check_xy(*cx, *cy, s);
                        check_xy(*x, *y, s);
                    }
                    PathOp::CubicTo(
                        [
                            Num::Const(c1x),
                            Num::Const(c1y),
                            Num::Const(c2x),
                            Num::Const(c2y),
                            Num::Const(x),
                            Num::Const(y),
                        ],
                    ) => {
                        check_xy(*c1x, *c1y, s);
                        check_xy(*c2x, *c2y, s);
                        check_xy(*x, *y, s);
                    }
                    PathOp::Arc {
                        x: Num::Const(cx),
                        y: Num::Const(cy),
                        radius: Num::Const(r),
                        ..
                    } => {
                        check_xy(*cx, *cy, s);
                        assert!(r.is_finite() && *r > 0.0);
                    }
                    PathOp::Rect([Num::Const(x), Num::Const(y), Num::Const(w), Num::Const(h)])
                    | PathOp::RoundRect(
                        [Num::Const(x), Num::Const(y), Num::Const(w), Num::Const(h)],
                        _,
                    ) => {
                        check_xy(*x, *y, s);
                        check_xy(*x + *w, *y + *h, s);
                    }
                    PathOp::Close => {}
                    other => panic!("unexpected path op in glyph: {other:?}"),
                }
            }
        };

        let mut in_local_rotate = false;
        for op in ops {
            match op {
                CanvasOp::Scale(Num::Const(sx), Num::Const(sy)) => {
                    assert!(sx.is_finite() && sy.is_finite());
                    scale = *sx;
                }
                CanvasOp::Translate(_, _) => in_local_rotate = true,
                CanvasOp::Restore => in_local_rotate = false,
                CanvasOp::Path(p) => {
                    if !in_local_rotate {
                        check_path(std::slice::from_ref(p), scale);
                    }
                }
                CanvasOp::Fill(Some(path), _) | CanvasOp::Stroke(Some(path)) => {
                    if !in_local_rotate {
                        check_path(path, scale);
                    }
                }
                _ => {}
            }
        }
    }

    fn luminance(c: Rgba) -> f32 {
        let lin = |v: f32| {
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b)
    }

    fn contrast(a: Rgba, b: Rgba) -> f32 {
        let (la, lb) = (luminance(a), luminance(b));
        (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
    }

    fn over(fg: Rgba, bg: Rgba) -> Rgba {
        Rgba {
            r: fg.r * fg.a + bg.r * (1.0 - fg.a),
            g: fg.g * fg.a + bg.g * (1.0 - fg.a),
            b: fg.b * fg.a + bg.b * (1.0 - fg.a),
            a: 1.0,
        }
    }

    #[test]
    fn parses_all_17_brands_and_aliases_and_rejects_unknowns() {
        let cases = [
            ("claude", AgentBrand::Claude),
            ("CLAUDE", AgentBrand::Claude),
            ("claude-code", AgentBrand::Claude),
            ("claude-3", AgentBrand::Claude),
            ("agy", AgentBrand::Agy),
            ("antigravity", AgentBrand::Agy),
            ("antigravity-cli", AgentBrand::Agy),
            ("codex", AgentBrand::Codex),
            ("codex-cli", AgentBrand::Codex),
            ("gemini", AgentBrand::Gemini),
            ("gemini-cli", AgentBrand::Gemini),
            ("cursor", AgentBrand::Cursor),
            ("cursor-agent", AgentBrand::Cursor),
            ("opencode", AgentBrand::OpenCode),
            ("copilot", AgentBrand::Copilot),
            ("gh-copilot", AgentBrand::Copilot),
            ("github-copilot", AgentBrand::Copilot),
            ("cline", AgentBrand::Cline),
            ("kimi", AgentBrand::Kimi),
            ("kimi-cli", AgentBrand::Kimi),
            ("codebuddy", AgentBrand::CodeBuddy),
            ("cbc", AgentBrand::CodeBuddy),
            ("qwen", AgentBrand::Qwen),
            ("qwen-code", AgentBrand::Qwen),
            ("kiro", AgentBrand::Kiro),
            ("kiro-cli", AgentBrand::Kiro),
            ("aider", AgentBrand::Aider),
            ("qoder", AgentBrand::Qoder),
            ("qodercli", AgentBrand::Qoder),
            ("goose", AgentBrand::Goose),
            ("amp", AgentBrand::Amp),
            ("factory", AgentBrand::Factory),
            ("droid", AgentBrand::Factory),
        ];
        for (name, expected) in cases {
            assert_eq!(AgentBrand::parse(name), Some(expected), "failed for {name}");
        }
        assert_eq!(AgentBrand::parse("zsh"), None);
        assert_eq!(AgentBrand::parse(""), None);
        assert_eq!(AgentBrand::parse("unknown-agent"), None);

        let ids: std::collections::BTreeSet<_> = AgentBrand::ALL.iter().map(|b| b.id()).collect();
        assert_eq!(ids.len(), AgentBrand::ALL.len());
    }

    #[test]
    fn every_brand_paints_valid_finite_in_bounds_geometry() {
        let fg: Hsla = nsh_core::color::rgb(0x4E4CD8).into();
        for brand in AgentBrand::ALL {
            let drawing = paint_brand(brand, fg, GLYPH_SIZE).finish();
            parse_bounds_ok(&drawing.ops, GLYPH_SIZE);
        }
    }

    #[test]
    fn every_brand_token_exists_and_reads_on_its_tile_and_card() {
        let colors = tokens::colors(&AppTheme::SIGNAL_ROOM);
        let find = |name: &str| -> (Rgba, Rgba) {
            colors
                .iter()
                .find(|(n, _, _)| *n == name)
                .map(|(_, l, d)| (*l, *d))
                .unwrap_or_else(|| panic!("missing token {name}"))
        };
        let card = find("card");
        for brand in AgentBrand::ALL {
            let (fg_name, bg_name) = brand.tokens();
            let fg = find(fg_name);
            let bg = find(bg_name);
            for (look, fg_c, bg_c, card_c) in
                [("light", fg.0, bg.0, card.0), ("dark", fg.1, bg.1, card.1)]
            {
                let tile = over(bg_c, card_c);
                assert!(
                    contrast(fg_c, tile) >= 3.0,
                    "{} ({fg_name} on {bg_name}) contrast {} < 3.0 in {look}",
                    brand.id(),
                    contrast(fg_c, tile)
                );
            }
        }
    }
}
