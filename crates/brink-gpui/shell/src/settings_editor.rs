//! Settings ▸ Editor (App scope): which mode the studio opens in, and
//! what happens to a file on the way to disk.
//!
//! The web studio's `EditorViewSection` + `EditorSection`. The parts of
//! its Editor section that are about type and gutters live in Appearance
//! here (they landed with the theme picker, beside the font sizes they
//! belong with) — this section is the two that were missing: the default
//! mode, and fix-on-save beside the format-on-save already there.

use gpui::prelude::*;
use gpui::{App, ClickEvent, Context, IntoElement, Render, Window, div};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::switch::Switch;
use gpui_component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};

use crate::editor_view::EditorView;
use crate::settings::{self, AppSettings, AutoClose};
use crate::settings_modal::{setting_group, setting_row};

pub struct EditorSection;

impl EditorSection {
    pub fn new(cx: &mut Context<Self>) -> Self {
        cx.observe_global::<AppSettings>(|_, cx| cx.notify())
            .detach();
        Self
    }

    /// One choice in the default-mode row: the two modes, plus the
    /// "restore the last one" that is the default.
    fn choice(
        id: &'static str,
        label: &'static str,
        on: bool,
        key: Option<&'static str>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        Button::new(id)
            .ghost()
            .xsmall()
            .toggled(on)
            .label(label)
            .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                let key = key.map(str::to_owned);
                settings::update(cx, |s| s.default_view = key.clone());
            }))
    }
}

impl EditorSection {
    /// One choice in the auto-close row.
    fn auto_close_choice(choice: AutoClose, on: bool) -> impl IntoElement {
        Button::new(match choice {
            AutoClose::Everywhere => "auto-close-everywhere",
            AutoClose::InCode => "auto-close-code",
            AutoClose::Off => "auto-close-off",
        })
        .ghost()
        .xsmall()
        .toggled(on)
        .label(choice.label())
        .on_click(move |_: &ClickEvent, _, cx: &mut App| {
            settings::update(cx, |s| s.auto_close = choice);
        })
    }
}

impl Render for EditorSection {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = AppSettings::get(cx);
        let current = settings.default_view.clone();
        let restore = current.is_none();
        // A key saved before the two modes (`code`, `single`, `continuous`)
        // still names one, so the right choice stays lit.
        let chosen = current
            .as_deref()
            .and_then(EditorView::from_persistence_key);
        let hint = match (&current, chosen) {
            (None, _) => "The studio opens in whichever mode you left it in.".to_owned(),
            (Some(_), Some(view)) => format!("The studio always opens in {} mode.", view.title()),
            (Some(_), None) => "The studio always opens in that mode.".to_owned(),
        };
        let mut views = Vec::new();
        for view in EditorView::ALL {
            let key = view.persistence_key();
            let on = chosen == Some(view);
            views.push(
                Self::choice(
                    match view {
                        EditorView::Write => "default-view-write",
                        EditorView::Script => "default-view-script",
                    },
                    view.title(),
                    on,
                    Some(key),
                    cx,
                )
                .into_any_element(),
            );
        }
        v_flex()
            .w_full()
            .child(setting_group("Mode", cx))
            .child(setting_row(
                "Open in",
                "Which mode a new window starts in.",
                h_flex()
                    .gap_1()
                    .child(Self::choice(
                        "default-view-last",
                        "Restore last",
                        restore,
                        None,
                        cx,
                    ))
                    // Built with a plain loop, not a `map` over `cx`: a
                    // closure capturing the context cannot hand out
                    // listeners that outlive its own call.
                    .children(views),
                cx,
            ))
            .child(
                div()
                    .pb_1()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(hint),
            )
            .child(setting_group("Typing", cx))
            .child(setting_row(
                "Auto-close brackets and quotes",
                "Close ( [ { \" ' as you type them. In code only: in prose just { closes, for inline logic, and [ in a choice's text.",
                h_flex().gap_1().children(
                    AutoClose::ALL
                        .map(|choice| Self::auto_close_choice(choice, choice == settings.auto_close)),
                ),
                cx,
            ))
            .child(setting_group("On save", cx))
            .child(setting_row(
                "Fix on save",
                "Apply every Safe fix to the changed files before they are written. Runs before Format on save, so the formatter lays out what the fixes wrote.",
                Switch::new("fix-on-save")
                    .checked(settings.fix_on_save)
                    .on_click(|on, _, cx: &mut App| {
                        let on = *on;
                        settings::update(cx, |s| s.fix_on_save = on);
                    }),
                cx,
            ))
    }
}
