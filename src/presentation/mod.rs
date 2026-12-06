//! Window presentation: system backdrop and per-pixel transparency fallback.
//!
//! Adapted from Daozai commit 0615f19786d3d5b6b4c2c74be987fbe855e9fe03.
//! Copyright (c) 2026 小唐的Token and Daozai contributors. MIT.
//! See assets/daozai.LICENSE and docs/daozai-reference-notes.md.
//!
//! Two independent pieces are used here:
//!
//! - `composition::Backdrop`: a separate window directly below the island that
//!   carries Windows.UI.Composition host-backdrop visuals, one per row of the
//!   outline, so the blur follows the capsule instead of its bounding box.
//! - `layered::Layered`: Daozai's per-pixel display window. On this build the
//!   eframe/glow swapchain already has a usable alpha channel, so the layered
//!   path would only add a frame of latency and a full-frame readback per frame.
//!   It is therefore a *fallback*: the first readback decides whether the
//!   swapchain carries real alpha. Real alpha keeps the plain window (crisp
//!   GPU antialiasing, zero readbacks); only a readback without alpha switches
//!   to the masked layered display.
//!
//! `NIEOLAND_LAYER=off|auto|force` selects the behaviour (default `auto`).

mod composition;
mod layered;

use eframe::egui::{self, Pos2};
use std::time::{Duration, Instant};
use windows058::Win32::Foundation::HWND;

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct BlurPiece {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub radius: f32,
}

/// Vertical size of one blur row, in physical pixels. Rows are the only way to
/// make a Composition visual follow a bezier outline: rounded rectangles stop
/// at their corners, and window regions are integer masks that produce the
/// stair-stepped shoulder edges this round is fixing.
const ROW: f32 = 4.0;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Mode {
    Off,
    Auto,
    Force,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Alpha {
    Unknown,
    Real,
    Synthetic,
}

fn trace(message: &str) {
    if std::env::var_os("NIEOLAND_TRACE_HOVER").is_some() {
        eprintln!("[nieoland] {message}");
    }
}

fn mode_from_env() -> Mode {
    match std::env::var("NIEOLAND_LAYER").as_deref() {
        Ok("off") | Ok("0") => Mode::Off,
        Ok("force") | Ok("1") => Mode::Force,
        _ => Mode::Auto,
    }
}

pub struct Presentation {
    layer: Option<layered::Layered>,
    backdrop: Option<composition::Backdrop>,
    mode: Mode,
    alpha: Alpha,
    hash: Option<u64>,
    mask: Vec<u8>,
    masked: Vec<u8>,
    mask_key: Option<(Vec<Pos2>, [usize; 2])>,
    last_readback: Option<Instant>,
    /// Outline that was current when the screenshot was requested. The readback
    /// is always one frame old, so the coverage mask must be built from this,
    /// not from the outline of the frame that receives the image.
    requested: Option<Vec<Pos2>>,
    pieces: Vec<BlurPiece>,
    layer_shown: bool,
    probes: u8,
}

impl Presentation {
    pub fn new() -> Self {
        Self {
            layer: None,
            // NIEOLAND_BLUR=off keeps the cost of the blur separate from the
            // cost of the island itself while measuring.
            backdrop: match std::env::var("NIEOLAND_BLUR").as_deref() {
                Ok("off") | Ok("0") => None,
                _ => composition::Backdrop::new().ok(),
            },
            mode: mode_from_env(),
            alpha: Alpha::Unknown,
            hash: None,
            mask: Vec::new(),
            masked: Vec::new(),
            mask_key: None,
            last_readback: None,
            requested: None,
            pieces: Vec::new(),
            layer_shown: false,
            probes: 0,
        }
    }

    /// True while the alpha probe has not decided the path yet. Capture
    /// exclusion stays off until then, otherwise the probe reads a black frame.
    pub fn probing(&self) -> bool {
        self.mode != Mode::Off && self.alpha == Alpha::Unknown
    }

    /// Ask for one readback so the alpha probe can decide the path. If no
    /// screenshot ever arrives the plain window stays in charge.
    pub fn probe(&mut self, ctx: &egui::Context) {
        if !self.probing() || self.requested.is_some() {
            return;
        }
        if self.probes >= 3 {
            self.alpha = Alpha::Real;
            return;
        }
        self.probes += 1;
        self.requested = Some(Vec::new());
        ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(Default::default()));
    }

    pub fn update(
        &mut self,
        owner: windows::Win32::Foundation::HWND,
        ctx: &egui::Context,
        outline: &[Pos2],
        moving: bool,
    ) {
        let scale = ctx.pixels_per_point();
        // `force` keeps presenting even when the probe finds real alpha; that is
        // how the masked fallback stays testable on this machine.
        if self.mode == Mode::Off || (self.alpha == Alpha::Real && self.mode != Mode::Force) {
            return;
        }
        let screenshot = ctx.input(|input| {
            input.events.iter().rev().find_map(|event| {
                if let egui::Event::Screenshot { image, .. } = event {
                    Some(image.clone())
                } else {
                    None
                }
            })
        });
        let now = Instant::now();
        if let Some(image) = screenshot {
            self.last_readback = Some(now);
            let outline_for_image = self.requested.take().unwrap_or_else(|| outline.to_vec());
            if self.alpha == Alpha::Unknown {
                self.alpha = if layered::has_real_alpha(image.size, image.as_raw()) {
                    Alpha::Real
                } else {
                    Alpha::Synthetic
                };
                trace(match self.alpha {
                    Alpha::Real => "layer: swapchain carries alpha, keeping the plain window",
                    Alpha::Synthetic => "layer: no alpha in readback, using masked display",
                    Alpha::Unknown => "layer: undecided",
                });
                if self.alpha == Alpha::Real && self.mode == Mode::Auto {
                    // The window keeps drawing itself: crisp edges, no latency.
                    if let Some(layer) = &mut self.layer {
                        layer.detach(HWND(owner.0));
                    }
                    self.layer = None;
                    self.layer_shown = false;
                    return;
                }
            }
            let polygons = vec![outline_for_image
                .iter()
                .map(|p| (p.x * scale, p.y * scale))
                .collect()];
            let key = (outline_for_image.clone(), image.size);
            if self.mask_key.as_ref() != Some(&key) {
                self.mask = layered::coverage_mask(image.size, &polygons);
                self.mask_key = Some(key);
            }
            layered::apply_mask(image.as_raw(), &self.mask, &mut self.masked);
            let hash = layered::image_hash(image.size, &self.masked);
            if self.layer.is_none() {
                self.layer = layered::Layered::new().ok();
            }
            if let Some(layer) = &mut self.layer {
                // `present` refuses images whose size no longer matches the
                // window, which happens for every frame of an animation.
                // Retry with the live outline and let the next readback catch up.
                if layer
                    .present(HWND(owner.0), image.size, &self.masked)
                    .unwrap_or(false)
                {
                    self.hash = Some(hash);
                    self.layer_shown = true;
                }
            }
        }
        if let Some(layer) = &mut self.layer {
            layer.sync(HWND(owner.0), false);
        }
        let interactive = ctx.input(|input| {
            input.events.iter().any(|event| {
                !matches!(
                    event,
                    egui::Event::Screenshot { .. } | egui::Event::WindowFocused(_)
                )
            })
        });
        let pace = Duration::from_millis(if moving { 16 } else { 33 });
        let wait = layered::readback_delay(self.last_readback, now, interactive, pace);
        match wait {
            None => {
                self.requested = Some(outline.to_vec());
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(Default::default()));
            }
            Some(delay) => {
                self.requested = Some(outline.to_vec());
                ctx.request_repaint_after(delay);
            }
        }
    }

    /// Blur rows for the current outline. Only rebuilt when the shape moves.
    pub fn prepare_backdrop(
        &mut self,
        owner: windows::Win32::Foundation::HWND,
        outline: &[Pos2],
        scale: f32,
        enabled: bool,
    ) {
        let Some(backdrop) = &mut self.backdrop else {
            return;
        };
        // Run immediately after placement, before page layout. A separately
        // throttled backdrop exposed clear desktop while the shell was growing.
        let pieces = if enabled {
            rows(outline, scale)
        } else {
            Vec::new()
        };
        if pieces != self.pieces {
            self.pieces = pieces;
        }
        let _ = backdrop.show(HWND(owner.0), &self.pieces);
    }
}

/// Slice the outline into horizontal rows. Each row spans the polygon's extent
/// at that height, so the blur ends exactly on the drawn contour: no bounding
/// box, no integer window region, no stair-stepped shoulder.
fn rows(outline: &[Pos2], scale: f32) -> Vec<BlurPiece> {
    if outline.len() < 3 {
        return Vec::new();
    }
    let points: Vec<(f64, f64)> = outline
        .iter()
        .map(|p| ((p.x * scale) as f64, (p.y * scale) as f64))
        .collect();
    let top = points.iter().fold(f64::MAX, |t, p| t.min(p.1));
    let bottom = points.iter().fold(f64::MIN, |b, p| b.max(p.1));
    let mut pieces = Vec::new();
    let mut y = top.floor();
    while y < bottom {
        let center = y + ROW as f64 / 2.0;
        let mut xs: Vec<f64> = Vec::new();
        for (index, &(ax, ay)) in points.iter().enumerate() {
            let (bx, by) = points[(index + 1) % points.len()];
            if (ay <= center) != (by <= center) {
                xs.push(ax + (center - ay) / (by - ay) * (bx - ax));
            }
        }
        if xs.len() >= 2 {
            xs.sort_by(|a, b| a.total_cmp(b));
            let left = xs[0];
            let right = xs[xs.len() - 1];
            if right - left > 0.5 {
                pieces.push(BlurPiece {
                    x: left as f32,
                    y: y as f32,
                    w: (right - left) as f32,
                    h: ROW,
                    radius: 0.0,
                });
            }
        }
        y += ROW as f64;
    }
    pieces
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::pos2;

    #[test]
    fn rows_span_the_outline_without_leaving_its_bounds() {
        let outline = vec![
            pos2(0.0, 0.0),
            pos2(100.0, 0.0),
            pos2(100.0, 40.0),
            pos2(0.0, 40.0),
        ];
        let pieces = rows(&outline, 1.0);
        assert!(!pieces.is_empty());
        for piece in &pieces {
            assert!((piece.x - 0.0).abs() < 0.01, "left edge drifts: {piece:?}");
            assert!(
                (piece.w - 100.0).abs() < 0.01,
                "row width drifts: {piece:?}"
            );
            assert!(piece.y >= -0.01 && piece.y < 40.0);
        }
        // Rows must cover the contour, not the bounding box corners.
        assert!(pieces.len() >= 8);
    }

    #[test]
    fn rows_narrow_with_the_contour() {
        let triangle = vec![pos2(0.0, 0.0), pos2(80.0, 0.0), pos2(40.0, 80.0)];
        let pieces = rows(&triangle, 1.0);
        let first = pieces.first().unwrap().w;
        let last = pieces.last().unwrap().w;
        assert!(first > last, "a triangle must taper: {first} -> {last}");
        assert!(last > 0.0);
    }

    #[test]
    fn rows_are_empty_without_a_polygon() {
        assert!(rows(&[], 1.0).is_empty());
        assert!(rows(&[pos2(0.0, 0.0), pos2(1.0, 1.0)], 1.0).is_empty());
    }
}
