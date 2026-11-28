/// Fade the current content out before committing a new view, then fade it in.
/// Reversing a selection reuses the current opacity rather than restarting a flash.
pub(super) struct Swap {
    pub visible: u64,
    opacity: f32,
    last: Option<f64>,
}
impl Default for Swap {
    fn default() -> Self {
        Self {
            visible: 0,
            opacity: 1.0,
            last: None,
        }
    }
}
impl Swap {
    pub fn frame(&mut self, target: u64, now: f64) -> (f32, bool) {
        let dt = self
            .last
            .map(|last| (now - last).clamp(0.0, 0.05) as f32)
            .unwrap_or(0.0);
        self.last = Some(now);
        if self.visible != target {
            self.opacity = (self.opacity - dt / 0.08).max(0.0);
            if self.opacity <= 0.0 {
                self.visible = target;
            }
        } else {
            self.opacity = (self.opacity + dt / 0.12).min(1.0);
        }
        let alpha = self.opacity * self.opacity * (3.0 - 2.0 * self.opacity);
        (alpha, self.visible != target || self.opacity < 1.0)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn swapping_fades_before_commit_and_rapid_reversal_does_not_flash() {
        let mut swap = Swap::default();
        assert_eq!(swap.frame(0, 0.0), (1.0, false));
        let (a, moving) = swap.frame(1, 0.04);
        assert!(a > 0.0 && a < 1.0 && moving);
        assert_eq!(swap.visible, 0);
        let (b, _) = swap.frame(0, 0.06);
        assert!(b >= a && b < 1.0);
        assert_eq!(swap.visible, 0);
        swap.frame(1, 0.10);
        let (a, _) = swap.frame(1, 0.15);
        assert_eq!(swap.visible, 1);
        assert_eq!(a, 0.0);
        let (a, _) = swap.frame(1, 0.20);
        assert!(a > 0.0 && a < 1.0);
        swap.frame(1, 0.25);
        assert_eq!(swap.frame(1, 0.30), (1.0, false));
    }
}
