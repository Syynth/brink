//! The performance overlay (decision log 2026-12-04, "The studio's
//! performance overlay is a build feature"): the kit's `gpui-fps` HUD —
//! frames per second, a rolling frame-time chart, CPU, GPU and memory —
//! over the window's bottom-left corner, toggled from the View menu.
//!
//! Compiled only with the `perf-hud` feature, since the HUD needs gpui's
//! frame profiler, which keeps per-frame timings even while it is hidden.

use gpui::{Anchor, App, Global, Window};

gpui::actions!(
    brink,
    [
        /// Show or hide the performance overlay.
        TogglePerformanceOverlay,
    ]
);

/// Whether the overlay is shown, for every window.
#[derive(Default)]
struct Shown(bool);

impl Global for Shown {}

/// Flip the overlay.
pub(crate) fn toggle(cx: &mut App) {
    let shown = cx.try_global::<Shown>().is_some_and(|s| s.0);
    cx.set_global(Shown(!shown));
    cx.refresh_windows();
}

/// Whether the overlay is shown, for the tests.
#[cfg(test)]
pub(crate) fn shown(cx: &App) -> bool {
    cx.try_global::<Shown>().is_some_and(|s| s.0)
}

/// The overlay, when it is shown: a child of the window's root, which is
/// `relative()`.
pub(crate) fn overlay(window: &mut Window, cx: &mut App) -> Option<gpui_fps::FpsOverlay> {
    cx.try_global::<Shown>()
        .is_some_and(|s| s.0)
        .then(|| gpui_fps::fps_monitor(window, cx).anchor(Anchor::BottomLeft))
}
