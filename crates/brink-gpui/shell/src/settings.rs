//! App settings — this machine's, following the author between projects
//! (`docs/studio-shell-spec.md` §7; "Settings splits App and Project
//! scope", ruled 2026-08-27).
//!
//! What lives here is the **App** scope: the theme, the two font sizes,
//! the editor's gutters and inlay hints, and the keymap overrides. Project
//! settings write `brink.toml` and are the project's, not this file's.
//!
//! One JSON file in the platform's config directory (`settings_dir`),
//! written whole on every change — switches are rare and atomic, so there
//! is nothing to debounce. The file is read once at startup into a gpui
//! global, [`AppSettings`], and every consumer that must follow a change
//! observes that global (`cx.observe_global::<AppSettings>`), the way the
//! editors follow the theme.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub use brink_source_tree::OutsideAnswers;
use gpui::{App, Global};
use serde_json::{Value, json};

/// The editor's shipped text size, and its bounds — the studio's
/// (`packages/ink-editor/src/theme.ts`): below 8 the gutter collides with
/// itself; above 32 a line stops fitting a pane.
pub const DEFAULT_EDITOR_FONT_SIZE: f32 = 14.;
/// Write mode's manuscript column, in characters of the editor's font: the
/// default, and the range. `0` is full width (no column).
pub const DEFAULT_MANUSCRIPT_WIDTH: f32 = 80.;
pub const MIN_MANUSCRIPT_WIDTH: f32 = 40.;
pub const MAX_MANUSCRIPT_WIDTH: f32 = 200.;
/// Autoplay's pace, its bounds, in milliseconds per line.
pub const DEFAULT_AUTOPLAY_MS: f32 = 1200.;
pub const MIN_AUTOPLAY_MS: f32 = 200.;
pub const MAX_AUTOPLAY_MS: f32 = 5000.;

pub const MIN_EDITOR_FONT_SIZE: f32 = 8.;
pub const MAX_EDITOR_FONT_SIZE: f32 = 32.;

/// The app-wide UI size — a separate knob from the editor's: "make the UI
/// bigger" and "make the text I write bigger" are different asks.
pub const DEFAULT_APP_FONT_SIZE: f32 = 12.;
pub const MIN_APP_FONT_SIZE: f32 = 9.;
pub const MAX_APP_FONT_SIZE: f32 = 20.;

/// Clamp and round an arbitrary value (garbage from the file included) to
/// a usable size; NaN lands on the default.
#[must_use]
pub fn clamp_font_size(value: f32, default: f32, min: f32, max: f32) -> f32 {
    if value.is_finite() {
        value.round().clamp(min, max)
    } else {
        default
    }
}

/// A manuscript width as stored: `0` (full width), or within the range —
/// anything under the minimum is full width, the stepper's way down.
#[must_use]
pub fn clamp_manuscript_width(value: f32) -> f32 {
    if !value.is_finite() {
        DEFAULT_MANUSCRIPT_WIDTH
    } else if value < MIN_MANUSCRIPT_WIDTH {
        0.
    } else {
        value.round().min(MAX_MANUSCRIPT_WIDTH)
    }
}

/// A command's keymap override: `Some(chord)` rebinds it, `None` unbinds
/// it. A command absent from the map keeps its shipped default.
pub type KeymapOverride = Option<String>;

#[derive(Debug, Clone, PartialEq)]
pub struct AppSettings {
    /// A built-in theme id (`crate::theme`).
    pub theme: String,
    pub editor_font_size: f32,
    pub app_font_size: f32,
    /// Line numbers in the editor.
    pub show_gutters: bool,
    /// Parameter-name hints drawn inside the line.
    pub show_inlay_hints: bool,
    /// Run the formatter over every dirty file before it is written.
    pub format_on_save: bool,
    /// By the command's full title ("View: Toggle Binder") — the name the
    /// palette shows, and the only identity a data-carrying action has.
    pub keymap: BTreeMap<String, KeymapOverride>,
    /// The window's shape at the last save: which docks were open, how wide
    /// they were, and which editor view was showing.
    ///
    /// **Not the panel tree.** Restoring which documents were open would
    /// mean rebuilding every panel through the toolkit's `PanelRegistry`,
    /// and a `Document` panel is per-file — a much larger thing, and one
    /// that has to decide what a persisted file that no longer exists
    /// means. This is the part with no such question in it, and it is most
    /// of what a person notices: the app opens looking like they left it.
    pub layout: Layout,
    /// Run every Safe fix over the changed files before writing them —
    /// the sibling of `format_on_save`, and applied before it, so what
    /// the formatter lays out is what the fixes wrote.
    pub fix_on_save: bool,
    /// The mode the studio opens in, by `EditorView::persistence_key`
    /// (read through `EditorView::from_persistence_key`, so the old view
    /// keys still resolve). `None` restores the last one used, which is the
    /// default and what the app did before there was a choice.
    pub default_view: Option<String>,
    /// While a story plays, reveal each line's source in the editor.
    ///
    /// The web studio's "Follow in editor", on by default there and here:
    /// it is what makes the Player and the editor one tool rather than
    /// two. It pauses itself while you are editing (an edit means you are
    /// reading your own text, not the story's) and Play or Restart
    /// resumes it.
    pub follow_in_editor: bool,
    /// The Player's prose size in logical pixels; `0` follows the app
    /// type scale. Sizes the reading surface only, never the chrome.
    pub player_font_size: f32,
    /// Autoplay's (`>>`) pace: milliseconds from one line to the next —
    /// the reading pace (decision log 2026-10-09). In the web's unit for
    /// its paced reveal, so the two studios agree on what a number means.
    pub autoplay_ms: f32,
    /// Where a NEW save goes (W14): this computer's app data rather than
    /// the project's `.brink/saves/`. Both are always listed; this picks
    /// only the default target.
    pub saves_on_this_computer: bool,
    /// Write mode's manuscript column width in characters, centred in the
    /// room beside the sidebar and the Player. `0` is full width. In
    /// characters so it follows the editor's font size.
    pub manuscript_width: f32,
    /// Projects opened before, most recent first — the roots the File
    /// menu offers to reopen. Absolute paths, since a recent is only
    /// meaningful as a place on this machine.
    ///
    /// Each is the ANCHOR it was opened by (decision log 2026-08-23, "A
    /// project is anchored on a FILE"): a `.ink` or a `brink.toml`. A bare
    /// folder is a legacy entry from before the landing window.
    pub recents: Vec<String>,
    /// "Reopen last project on launch" — the landing window's checkbox.
    /// Honoured only after a clean exit (see `exit_was_clean`), so a
    /// project that crashed the app cannot crash it again on every launch.
    pub reopen_last: bool,
    /// The grammar the editor checks while the author types. Here rather
    /// than in `[prose]` because it picks between the checkers on this
    /// machine (`docs/gpui-prose-checker-spec.md` §6.1).
    pub prose_grammar: brink_gpui_model::prose::Grammar,
    /// Which brackets and quotes close themselves as they are typed.
    pub auto_close: AutoClose,
    /// Which folders outside its own each project may read `.ink` files from.
    /// Kept here and never in the project, which could allow itself.
    pub outside_folders: OutsideAnswers,
}

/// Where the editor closes a bracket or quote as it is typed (decision log
/// 2026-11-28, "Brackets and quotes auto-close in code, not in prose").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AutoClose {
    /// In code, string literals included. In prose only `{` (inline
    /// logic), and in a choice's text also `[` until it has one.
    #[default]
    InCode,
    /// Every pair, prose included (still not inside strings or comments).
    Everywhere,
    /// Nothing closes itself.
    Off,
}

impl AutoClose {
    /// The choices, in the order the settings page offers them.
    pub const ALL: [Self; 3] = [Self::Everywhere, Self::InCode, Self::Off];

    /// The spelling in the app's settings file.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::InCode => "code",
            Self::Everywhere => "everywhere",
            Self::Off => "off",
        }
    }

    /// Read back what [`AutoClose::as_str`] wrote; `None` for anything else.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|a| a.as_str() == value)
    }

    /// What the settings page calls it.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::InCode => "In code only",
            Self::Everywhere => "Everywhere",
            Self::Off => "Off",
        }
    }
}

/// How many recent projects are remembered. A recents list is a
/// convenience, not an archive: past a handful, scanning it costs more
/// than retyping the path.
pub const MAX_RECENTS: usize = 8;

/// The persisted window shape. Sizes are logical pixels.
///
/// Hand-serialized like [`AppSettings`] itself, and read as leniently: a
/// layout from another build must never blank the window.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Layout {
    /// Keyed by the dock's placement name (`left`, `right`, `bottom`).
    pub docks: BTreeMap<String, DockShape>,
    /// `EditorView::persistence_key`.
    pub editor_view: Option<String>,
    /// The project the scrolls below belong to, as an absolute path.
    /// Scrolls are per-file and files are per-project, so they are only
    /// put back when the same project is opened again — and keeping ONE
    /// project's worth is what stops this growing without bound as the
    /// author moves between projects.
    pub scroll_root: Option<String>,
    /// Where each file was scrolled to, by root-relative path.
    pub scroll: BTreeMap<String, f32>,
    /// The documents that were open, in tab order — put back when the
    /// same project is opened again, under the same `scroll_root` rule.
    pub open_files: Vec<String>,
    /// Which of them was showing.
    pub active_file: Option<String>,
    /// Panes the author has sized by hand, by name (`write.files`,
    /// `write.structure`, `write.player`), in logical pixels. A pane not
    /// here takes its own default.
    pub panes: BTreeMap<String, f32>,
    /// Where Write mode's manuscript was scrolled (#3689), under the same
    /// `scroll_root` rule as the per-file scrolls above.
    pub manuscript: Option<ManuscriptAnchor>,
}

/// Where the manuscript is scrolled, said as text rather than pixels: a
/// continuous view's heights move with wrap width, font size and folds,
/// so a pixel offset reopens somewhere else (#3689).
#[derive(Debug, Clone, PartialEq)]
pub struct ManuscriptAnchor {
    /// The file at the top of the view, root-relative.
    pub path: String,
    /// The byte offset of the line at the top. Unused on the chapter break.
    pub offset: usize,
    /// Logical pixels below that line's top — or, on the chapter break,
    /// below the top of the file's item.
    pub into: f32,
    /// The top of the view is in the file's chapter break, above its text.
    pub on_break: bool,
}

impl ManuscriptAnchor {
    fn to_json(&self) -> Value {
        json!({
            "path": self.path,
            "offset": self.offset,
            "into": self.into,
            "break": self.on_break,
        })
    }

    /// Read leniently: anything malformed reopens at the top, as a first
    /// run does, rather than somewhere wrong.
    fn from_json(value: &Value) -> Option<Self> {
        let path = value.get("path")?.as_str().filter(|p| !p.is_empty())?;
        let offset = usize::try_from(value.get("offset")?.as_u64()?).ok()?;
        let into = value
            .get("into")?
            .as_f64()
            .map(|n| n as f32)
            .filter(|n| n.is_finite() && *n >= 0.)?;
        let on_break = value.get("break").and_then(Value::as_bool).unwrap_or(false);
        Some(Self {
            path: path.to_owned(),
            offset,
            into,
            on_break,
        })
    }
}

/// What the app knows about the open documents when a layout is saved.
/// The shell owns the docks and the view; the documents belong to
/// whoever holds them, so they arrive from outside rather than being
/// read here.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Documents {
    /// The project they belong to, as an absolute path.
    pub root: String,
    /// Where each file is scrolled to, by root-relative path.
    pub scroll: BTreeMap<String, f32>,
    /// The open documents in tab order.
    pub open: Vec<String>,
    /// Which of them is showing.
    pub active: Option<String>,
    /// Where Write mode's manuscript is scrolled, if it has a place yet.
    pub manuscript: Option<ManuscriptAnchor>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct DockShape {
    pub open: bool,
    /// Absent when the dock has never been sized by hand.
    pub size: Option<f32>,
}

impl Layout {
    fn to_json(&self) -> Value {
        let docks: serde_json::Map<String, Value> = self
            .docks
            .iter()
            .map(|(k, shape)| (k.clone(), json!({ "open": shape.open, "size": shape.size })))
            .collect();
        let scroll: serde_json::Map<String, Value> = self
            .scroll
            .iter()
            .map(|(k, top)| (k.clone(), json!(top)))
            .collect();
        json!({
            "docks": Value::Object(docks),
            "editor_view": self.editor_view,
            "scroll_root": self.scroll_root,
            "scroll": Value::Object(scroll),
            "open_files": self.open_files,
            "active_file": self.active_file,
            "panes": self.panes,
            "manuscript": self.manuscript.as_ref().map(ManuscriptAnchor::to_json),
        })
    }

    fn from_json(value: &Value) -> Self {
        let docks = value
            .get("docks")
            .and_then(Value::as_object)
            .map(|map| {
                map.iter()
                    .map(|(k, v)| {
                        let open = v.get("open").and_then(Value::as_bool).unwrap_or(false);
                        // A size is only meaningful as a positive, finite
                        // number of pixels; anything else takes the dock's
                        // own default rather than collapsing it.
                        let size = v
                            .get("size")
                            .and_then(Value::as_f64)
                            .map(|n| n as f32)
                            .filter(|n| n.is_finite() && *n > 0.0);
                        (k.clone(), DockShape { open, size })
                    })
                    .collect()
            })
            .unwrap_or_default();
        let editor_view = value
            .get("editor_view")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let scroll_root = value
            .get("scroll_root")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let scroll = value
            .get("scroll")
            .and_then(Value::as_object)
            .map(|map| {
                map.iter()
                    .filter_map(|(k, v)| {
                        // A non-finite offset would put a file at an
                        // unreachable place; drop it and keep the top.
                        let top = v.as_f64().map(|n| n as f32).filter(|n| n.is_finite())?;
                        Some((k.clone(), top))
                    })
                    .collect()
            })
            .unwrap_or_default();
        // A path is only useful as a non-empty string; anything else in
        // the list is dropped rather than opened as a file with no name.
        let open_files = value
            .get("open_files")
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .filter_map(Value::as_str)
                    .filter(|p| !p.is_empty())
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        let active_file = value
            .get("active_file")
            .and_then(Value::as_str)
            .filter(|p| !p.is_empty())
            .map(str::to_owned);
        // A pane width is only meaningful as a positive, finite number of
        // pixels; anything else takes the pane's own default.
        let panes = value
            .get("panes")
            .and_then(Value::as_object)
            .map(|map| {
                map.iter()
                    .filter_map(|(k, v)| {
                        let w = v
                            .as_f64()
                            .map(|n| n as f32)
                            .filter(|n| n.is_finite() && *n > 0.)?;
                        Some((k.clone(), w))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let manuscript = value
            .get("manuscript")
            .and_then(ManuscriptAnchor::from_json);
        Self {
            docks,
            editor_view,
            scroll_root,
            scroll,
            open_files,
            active_file,
            panes,
            manuscript,
        }
    }
}

impl Global for AppSettings {}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme: crate::theme::DEFAULT_ID.to_owned(),
            editor_font_size: DEFAULT_EDITOR_FONT_SIZE,
            app_font_size: DEFAULT_APP_FONT_SIZE,
            show_gutters: true,
            show_inlay_hints: true,
            format_on_save: false,
            keymap: BTreeMap::new(),
            layout: Layout::default(),
            fix_on_save: false,
            default_view: None,
            follow_in_editor: true,
            player_font_size: 0.,
            autoplay_ms: DEFAULT_AUTOPLAY_MS,
            saves_on_this_computer: false,
            manuscript_width: DEFAULT_MANUSCRIPT_WIDTH,
            recents: Vec::new(),
            reopen_last: false,
            prose_grammar: brink_gpui_model::prose::Grammar::default(),
            auto_close: AutoClose::default(),
            outside_folders: OutsideAnswers::default(),
        }
    }
}

impl AppSettings {
    #[must_use]
    pub fn global(cx: &App) -> &Self {
        cx.global::<Self>()
    }

    /// The settings as they are, or the defaults before `init` has run
    /// (tests, and any read that races startup).
    #[must_use]
    pub fn get(cx: &App) -> Self {
        cx.try_global::<Self>().cloned().unwrap_or_default()
    }

    /// The Player's prose size in pixels: its own, or the app's when it
    /// is set to follow (`0`).
    #[must_use]
    pub fn player_size(&self) -> f32 {
        if self.player_font_size > 0. {
            self.player_font_size
        } else {
            self.app_font_size
        }
    }

    /// The window's rem size for this app font size: gpui's text scale is
    /// rem-based, and the studio's default UI text is 12px at the default
    /// 16px rem, so the app size scales the rem.
    #[must_use]
    pub fn rem_size(&self) -> f32 {
        16. * self.app_font_size / DEFAULT_APP_FONT_SIZE
    }

    #[must_use]
    pub fn to_json(&self) -> Value {
        let keymap: serde_json::Map<String, Value> = self
            .keymap
            .iter()
            .map(|(k, v)| (k.clone(), v.clone().map_or(Value::Null, Value::String)))
            .collect();
        json!({
            "theme": self.theme,
            "editor_font_size": self.editor_font_size,
            "app_font_size": self.app_font_size,
            "show_gutters": self.show_gutters,
            "show_inlay_hints": self.show_inlay_hints,
            "format_on_save": self.format_on_save,
            "keymap": Value::Object(keymap),
            "layout": self.layout.to_json(),
            "fix_on_save": self.fix_on_save,
            "default_view": self.default_view.clone(),
            "follow_in_editor": self.follow_in_editor,
            "player_font_size": self.player_font_size,
            "autoplay_ms": self.autoplay_ms,
            "saves_on_this_computer": self.saves_on_this_computer,
            "manuscript_width": self.manuscript_width,
            "recents": self.recents.clone(),
            "reopen_last": self.reopen_last,
            "prose_grammar": self.prose_grammar.as_str(),
            "auto_close": self.auto_close.as_str(),
            "outside_folders": self.outside_folders.0,
        })
    }

    /// Read leniently: a missing or malformed field takes its default, so
    /// a file from an older or newer build never blanks the app.
    #[must_use]
    pub fn from_json(value: &Value) -> Self {
        let defaults = Self::default();
        let num = |key: &str| value.get(key).and_then(Value::as_f64).map(|n| n as f32);
        let theme = value
            .get("theme")
            .and_then(Value::as_str)
            .filter(|id| crate::theme::find(id).is_some())
            .map_or(defaults.theme, str::to_owned);
        let keymap = value
            .get("keymap")
            .and_then(Value::as_object)
            .map(|map| {
                map.iter()
                    .filter_map(|(k, v)| match v {
                        Value::Null => Some((k.clone(), None)),
                        Value::String(s) if !s.is_empty() => Some((k.clone(), Some(s.clone()))),
                        _ => None,
                    })
                    .collect()
            })
            .unwrap_or_default();
        Self {
            theme,
            editor_font_size: clamp_font_size(
                num("editor_font_size").unwrap_or(defaults.editor_font_size),
                DEFAULT_EDITOR_FONT_SIZE,
                MIN_EDITOR_FONT_SIZE,
                MAX_EDITOR_FONT_SIZE,
            ),
            app_font_size: clamp_font_size(
                num("app_font_size").unwrap_or(defaults.app_font_size),
                DEFAULT_APP_FONT_SIZE,
                MIN_APP_FONT_SIZE,
                MAX_APP_FONT_SIZE,
            ),
            show_gutters: value
                .get("show_gutters")
                .and_then(Value::as_bool)
                .unwrap_or(defaults.show_gutters),
            format_on_save: value
                .get("format_on_save")
                .and_then(Value::as_bool)
                .unwrap_or(defaults.format_on_save),
            show_inlay_hints: value
                .get("show_inlay_hints")
                .and_then(Value::as_bool)
                .unwrap_or(defaults.show_inlay_hints),
            keymap,
            layout: value
                .get("layout")
                .map(Layout::from_json)
                .unwrap_or_default(),
            fix_on_save: value
                .get("fix_on_save")
                .and_then(Value::as_bool)
                .unwrap_or(defaults.fix_on_save),
            default_view: value
                .get("default_view")
                .and_then(Value::as_str)
                .filter(|key| !key.is_empty())
                .map(str::to_owned),
            follow_in_editor: value
                .get("follow_in_editor")
                .and_then(Value::as_bool)
                .unwrap_or(defaults.follow_in_editor),
            saves_on_this_computer: value
                .get("saves_on_this_computer")
                .and_then(Value::as_bool)
                .unwrap_or(defaults.saves_on_this_computer),
            autoplay_ms: num("autoplay_ms").map_or(defaults.autoplay_ms, |ms| {
                ms.clamp(MIN_AUTOPLAY_MS, MAX_AUTOPLAY_MS)
            }),
            // `0` means "follow the app", so it is not clamped to the
            // minimum the way a real size is.
            player_font_size: match num("player_font_size") {
                // Anything under the minimum is "follow the app", which is
                // also where the stepper lands when it steps off the
                // bottom — one rule, so a file and the UI agree.
                Some(size) if size < MIN_EDITOR_FONT_SIZE => 0.,
                Some(size) => clamp_font_size(
                    size,
                    defaults.player_font_size,
                    MIN_EDITOR_FONT_SIZE,
                    MAX_EDITOR_FONT_SIZE,
                ),
                None => defaults.player_font_size,
            },
            manuscript_width: clamp_manuscript_width(
                num("manuscript_width").unwrap_or(defaults.manuscript_width),
            ),
            recents: value
                .get("recents")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                        .take(MAX_RECENTS)
                        .collect()
                })
                .unwrap_or_default(),
            reopen_last: value
                .get("reopen_last")
                .and_then(Value::as_bool)
                .unwrap_or(defaults.reopen_last),
            // A value from a build with a checker this one lacks (say, a
            // macOS file copied to Linux) is the default, not an error.
            prose_grammar: value
                .get("prose_grammar")
                .and_then(Value::as_str)
                .and_then(brink_gpui_model::prose::Grammar::parse)
                .unwrap_or(defaults.prose_grammar),
            auto_close: value
                .get("auto_close")
                .and_then(Value::as_str)
                .and_then(AutoClose::parse)
                .unwrap_or(defaults.auto_close),
            outside_folders: read_outside_folders(value.get("outside_folders")),
        }
    }
}

/// What isn't an answer is left out, so the author is asked again.
fn read_outside_folders(value: Option<&Value>) -> OutsideAnswers {
    let mut answers = OutsideAnswers::default();
    let projects = value.and_then(Value::as_object).into_iter().flatten();
    for (root, folders) in projects {
        for (folder, allowed) in folders.as_object().into_iter().flatten() {
            if let Some(allowed) = allowed.as_bool() {
                answers.set(root, folder, allowed);
            }
        }
    }
    answers
}

const SETTINGS_FILE: &str = "settings.json";
/// The theme's own file from before there was a settings file — read once
/// when `settings.json` is absent, so a chosen theme survives the upgrade.
const LEGACY_THEME_FILE: &str = "theme";

/// Where the app keeps its settings: `$BRINK_STUDIO_CONFIG_DIR` if set,
/// otherwise the platform's config directory plus `brink-studio`.
#[must_use]
pub fn settings_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("BRINK_STUDIO_CONFIG_DIR") {
        return Some(PathBuf::from(dir));
    }
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let base = if cfg!(target_os = "macos") {
        home.map(|h| h.join("Library/Application Support"))
    } else if cfg!(target_os = "windows") {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| home.map(|h| h.join(".config")))
    };
    base.map(|b| b.join("brink-studio"))
}

/// Read the settings in `dir`, or the defaults when there are none.
#[must_use]
pub fn load_from(dir: &Path) -> AppSettings {
    if let Ok(raw) = std::fs::read_to_string(dir.join(SETTINGS_FILE))
        && let Ok(value) = serde_json::from_str::<Value>(&raw)
    {
        return AppSettings::from_json(&value);
    }
    let mut settings = AppSettings::default();
    if let Ok(raw) = std::fs::read_to_string(dir.join(LEGACY_THEME_FILE)) {
        let id = raw.trim();
        if crate::theme::find(id).is_some() {
            settings.theme = id.to_owned();
        }
    }
    settings
}

pub fn save_to(dir: &Path, settings: &AppSettings) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let text = serde_json::to_string_pretty(&settings.to_json())
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    std::fs::write(dir.join(SETTINGS_FILE), text)
}

/// Where the settings global was loaded from, and so where [`update`]
/// writes it back. Held rather than re-derived on every write so a caller
/// that chose a different place (the test harness: a temp directory, never
/// the author's real settings) cannot have its writes land elsewhere.
struct SettingsLocation(Option<PathBuf>);

impl Global for SettingsLocation {}

/// Load the settings into the global. Before `theme::init`, which reads
/// them.
pub fn init(cx: &mut App) {
    init_at(settings_dir(), cx);
}

/// [`init`], from `dir` instead of the platform's place. `None` keeps the
/// defaults and persists nothing.
pub fn init_at(dir: Option<PathBuf>, cx: &mut App) {
    let settings = dir.as_deref().map_or_else(AppSettings::default, load_from);
    cx.set_global(SettingsLocation(dir));
    cx.set_global(settings);
}

/// The file that says whether the last session ended cleanly: `running`
/// while one is up, `clean` once it quits. A crash never writes `clean`.
const EXIT_STATE_FILE: &str = "exit-state";

/// Mark this session as running, answering whether the PREVIOUS one ended
/// cleanly. No file at all is a first launch, which counts as clean.
///
/// Gates "Reopen last project on launch" (the Tauri app's #3016 crash
/// guard): reopening must not walk the author straight back into whatever
/// killed the last session.
pub fn begin_session(cx: &App) -> bool {
    let Some(dir) = cx
        .try_global::<SettingsLocation>()
        .and_then(|location| location.0.clone())
    else {
        return true;
    };
    let path = dir.join(EXIT_STATE_FILE);
    let clean = std::fs::read_to_string(&path).map_or(true, |s| s.trim() != "running");
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::write(&path, "running");
    clean
}

/// Mark this session as ended cleanly. From the quit hook.
pub fn end_session(cx: &App) {
    if let Some(dir) = cx
        .try_global::<SettingsLocation>()
        .and_then(|location| location.0.clone())
    {
        let _ = std::fs::write(dir.join(EXIT_STATE_FILE), "clean");
    }
}

/// Note a project as opened: it goes to the front of the recents, at most
/// once, and the list is capped. Moving an already-listed project to the
/// front is a real change and is written — "most recent first" is the
/// whole content of the list.
pub fn remember_project(root: &Path, cx: &mut App) {
    let path = root.to_string_lossy().into_owned();
    if path.is_empty() {
        return;
    }
    update(cx, |settings| push_recent(&mut settings.recents, path));
}

/// The recents rule, without the globals: newest first, listed once,
/// capped.
pub fn push_recent(recents: &mut Vec<String>, path: String) {
    recents.retain(|p| p != &path);
    recents.insert(0, path);
    recents.truncate(MAX_RECENTS);
}

/// Change the settings: `f` edits them, the file is rewritten, and every
/// observer of the global is told. No-op when `f` changes nothing.
pub fn update(cx: &mut App, f: impl FnOnce(&mut AppSettings)) {
    let mut next = AppSettings::get(cx);
    let before = next.clone();
    f(&mut next);
    if next == before {
        return;
    }
    let dir = cx
        .try_global::<SettingsLocation>()
        .and_then(|location| location.0.clone());
    if let Some(dir) = dir
        && let Err(err) = save_to(&dir, &next)
    {
        eprintln!("settings: could not persist: {err}");
    }
    cx.set_global(next);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "brink-gpui-settings-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ))
    }

    #[test]
    fn settings_round_trip_through_json() {
        let mut s = AppSettings {
            theme: "inky-dark".to_owned(),
            editor_font_size: 16.,
            app_font_size: 13.,
            show_gutters: false,
            show_inlay_hints: true,
            format_on_save: false,
            keymap: BTreeMap::new(),
            layout: Layout::default(),
            fix_on_save: true,
            default_view: Some("continuous".to_owned()),
            follow_in_editor: false,
            player_font_size: 20.,
            autoplay_ms: 900.,
            saves_on_this_computer: true,
            manuscript_width: 72.,
            recents: vec!["/home/me/harbour/story.ink".to_owned()],
            reopen_last: true,
            prose_grammar: brink_gpui_model::prose::Grammar::Off,
            auto_close: AutoClose::Everywhere,
            outside_folders: OutsideAnswers::default(),
        };
        s.layout.panes.insert("write.files".to_owned(), 312.);
        s.keymap
            .insert("File: Save".to_owned(), Some("cmd-shift-s".to_owned()));
        s.keymap.insert("View: Toggle Binder".to_owned(), None);
        let back = AppSettings::from_json(&s.to_json());
        assert_eq!(back, s);
    }

    #[test]
    fn answers_about_outside_folders_round_trip_and_garbage_is_no_answer() {
        let mut settings = AppSettings::default();
        settings.outside_folders.set("/story", "/shared", true);
        settings.outside_folders.set("/story", "/secret", false);
        let read = AppSettings::from_json(&settings.to_json());
        assert_eq!(read.outside_folders, settings.outside_folders);
        let garbage = json!({ "outside_folders": { "/story": { "/shared": "yes" }, "/b": 3 } });
        let read = AppSettings::from_json(&garbage);
        assert_eq!(read.outside_folders, OutsideAnswers::default());
    }

    #[test]
    fn a_layout_round_trips_through_json() {
        let mut s = AppSettings::default();
        s.layout.docks.insert(
            "left".to_owned(),
            DockShape {
                open: true,
                size: Some(260.0),
            },
        );
        s.layout.docks.insert(
            "right".to_owned(),
            DockShape {
                open: false,
                size: None,
            },
        );
        s.layout.editor_view = Some("continuous".to_owned());
        assert_eq!(AppSettings::from_json(&s.to_json()), s);
    }

    #[test]
    fn the_open_tabs_round_trip_and_a_nameless_one_is_dropped() {
        let mut s = AppSettings::default();
        s.layout.scroll_root = Some("/w/story".to_owned());
        s.layout.open_files = vec!["main.ink".to_owned(), "shore.ink".to_owned()];
        s.layout.active_file = Some("shore.ink".to_owned());
        assert_eq!(AppSettings::from_json(&s.to_json()), s);

        // An empty path is not a file, and neither is a number — both are
        // dropped rather than opened as a document with no name.
        let value = json!({
            "layout": {
                "open_files": ["a.ink", "", 7, "b.ink"],
                "active_file": ""
            }
        });
        let layout = AppSettings::from_json(&value).layout;
        assert_eq!(layout.open_files, ["a.ink", "b.ink"]);
        assert_eq!(layout.active_file, None);
    }

    #[test]
    fn a_nonsense_dock_size_is_dropped_rather_than_collapsing_the_dock() {
        // A zero or negative width would leave a dock present and
        // invisible, which reads as a broken window rather than a small
        // one; an absent size takes the dock's own default instead.
        let value = json!({
            "layout": {
                "docks": {
                    "left": { "open": true, "size": 0.0 },
                    "right": { "open": true, "size": -5.0 },
                    "bottom": { "open": true }
                }
            }
        });
        let layout = AppSettings::from_json(&value).layout;
        assert_eq!(layout.docks["left"].size, None);
        assert_eq!(layout.docks["right"].size, None);
        assert_eq!(layout.docks["bottom"].size, None);
        assert!(layout.docks["left"].open, "the open flag still counts");
    }

    #[test]
    fn a_scroll_map_round_trips_with_its_project() {
        let mut s = AppSettings::default();
        s.layout.scroll_root = Some("/work/harbour".to_owned());
        s.layout.scroll.insert("story.ink".to_owned(), -252.0);
        s.layout.scroll.insert("scenes/act1.ink".to_owned(), 0.0);
        assert_eq!(AppSettings::from_json(&s.to_json()), s);
    }

    /// #3689: Write mode's place round-trips with its project, and a
    /// malformed one reads as none — the top — rather than somewhere wrong.
    #[test]
    fn the_manuscripts_place_round_trips_and_garbage_is_no_place() {
        let mut s = AppSettings::default();
        s.layout.scroll_root = Some("/work/harbour".to_owned());
        s.layout.manuscript = Some(ManuscriptAnchor {
            path: "acts/one.ink".to_owned(),
            offset: 1088,
            into: 7.5,
            on_break: false,
        });
        assert_eq!(AppSettings::from_json(&s.to_json()), s);
        for bad in [
            json!({ "path": "", "offset": 3, "into": 0.0 }),
            json!({ "path": "a.ink", "offset": -1, "into": 0.0 }),
            json!({ "path": "a.ink", "offset": 3, "into": -4.0 }),
            json!({ "path": "a.ink", "into": 0.0 }),
            json!("a.ink"),
        ] {
            let value = json!({ "layout": { "manuscript": bad } });
            assert_eq!(
                AppSettings::from_json(&value).layout.manuscript,
                None,
                "{bad}"
            );
        }
    }

    #[test]
    fn a_non_finite_scroll_is_dropped() {
        // NaN or infinity would put a file at an unreachable place; the
        // top is the honest fallback.
        let value = json!({
            "layout": { "scroll": { "a.ink": "nonsense", "b.ink": -10.0 } }
        });
        let layout = AppSettings::from_json(&value).layout;
        assert_eq!(layout.scroll.get("a.ink"), None);
        assert_eq!(layout.scroll.get("b.ink"), Some(&-10.0));
    }

    #[test]
    fn a_file_with_no_layout_reads_as_the_default() {
        let value = json!({ "theme": "inky-dark" });
        assert_eq!(AppSettings::from_json(&value).layout, Layout::default());
    }

    #[test]
    fn garbage_falls_back_field_by_field() {
        let value = json!({
            "theme": "no-such-theme",
            "editor_font_size": 400,
            "app_font_size": "big",
            "show_gutters": "yes",
            "keymap": { "File: Save": 3, "X: Y": "", "Z: W": null }
        });
        let s = AppSettings::from_json(&value);
        assert_eq!(s.theme, crate::theme::DEFAULT_ID);
        assert_eq!(
            s.editor_font_size, MAX_EDITOR_FONT_SIZE,
            "clamped, not dropped"
        );
        assert_eq!(s.app_font_size, DEFAULT_APP_FONT_SIZE);
        assert!(s.show_gutters, "a non-bool is the default");
        assert_eq!(
            s.keymap.len(),
            1,
            "only the unbound entry survives: {:?}",
            s.keymap
        );
        assert_eq!(s.keymap.get("Z: W"), Some(&None));
        assert_eq!(AppSettings::from_json(&json!(42)), AppSettings::default());
    }

    #[test]
    fn the_file_round_trips_and_the_legacy_theme_file_is_read_once() {
        let dir = scratch("file");
        assert_eq!(load_from(&dir), AppSettings::default());
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(LEGACY_THEME_FILE), "latte\n").unwrap();
        let legacy = load_from(&dir);
        assert_eq!(legacy.theme, "latte", "the old theme file is honoured");
        let mut s = legacy;
        s.app_font_size = 14.;
        save_to(&dir, &s).unwrap();
        assert_eq!(load_from(&dir), s, "settings.json now wins");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_reopened_project_moves_to_the_front_and_the_list_is_capped() {
        let mut recents = Vec::new();
        for i in 0..MAX_RECENTS + 3 {
            push_recent(&mut recents, format!("/p/{i}"));
        }
        assert_eq!(recents.len(), MAX_RECENTS, "capped");
        assert_eq!(
            recents[0],
            format!("/p/{}", MAX_RECENTS + 2),
            "newest first"
        );
        assert!(!recents.contains(&"/p/0".to_owned()), "oldest fell off");

        // Reopening one already listed moves it; it is not listed twice.
        let again = recents[3].clone();
        push_recent(&mut recents, again.clone());
        assert_eq!(recents[0], again);
        assert_eq!(
            recents.iter().filter(|p| **p == again).count(),
            1,
            "listed once"
        );
        assert_eq!(recents.len(), MAX_RECENTS, "and no longer than before");
    }

    #[test]
    fn recents_round_trip_and_a_malformed_list_is_not_fatal() {
        let s = AppSettings {
            recents: vec!["/a".to_owned(), "/b".to_owned()],
            ..AppSettings::default()
        };
        assert_eq!(AppSettings::from_json(&s.to_json()).recents, s.recents);

        let junk = json!({ "recents": [1, "", "/c", { "x": 1 }] });
        assert_eq!(
            AppSettings::from_json(&junk).recents,
            vec!["/c".to_owned()],
            "only the usable entries survive; the file is never fatal"
        );
        assert_eq!(
            AppSettings::from_json(&json!({ "recents": "not a list" })).recents,
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_default_view_round_trips_and_an_empty_one_is_no_choice() {
        let s = AppSettings {
            default_view: Some("continuous".to_owned()),
            fix_on_save: true,
            ..AppSettings::default()
        };
        let back = AppSettings::from_json(&s.to_json());
        assert_eq!(back.default_view.as_deref(), Some("continuous"));
        assert!(back.fix_on_save);

        assert_eq!(
            AppSettings::from_json(&json!({ "default_view": "" })).default_view,
            None,
            "an empty key is no choice, not a view called nothing"
        );
        assert_eq!(
            AppSettings::from_json(&json!({ "default_view": 3 })).default_view,
            None
        );
        let defaults = AppSettings::default();
        assert_eq!(defaults.default_view, None, "restore the last view");
        assert!(!defaults.fix_on_save, "and change nothing on save");
    }

    #[test]
    fn the_player_size_follows_the_app_until_it_is_set() {
        let mut s = AppSettings::default();
        assert_eq!(s.player_font_size, 0., "0 means follow the app");
        assert!((s.player_size() - s.app_font_size).abs() < f32::EPSILON);
        s.player_font_size = 20.;
        assert!((s.player_size() - 20.).abs() < f32::EPSILON);
    }

    #[test]
    fn the_player_settings_round_trip_and_zero_survives_the_clamp() {
        let s = AppSettings {
            follow_in_editor: false,
            player_font_size: 20.,
            autoplay_ms: 700.,
            ..AppSettings::default()
        };
        let back = AppSettings::from_json(&s.to_json());
        assert!(!back.follow_in_editor);
        assert!((back.autoplay_ms - 700.).abs() < f32::EPSILON);
        assert!(
            (AppSettings::from_json(&json!({"autoplay_ms": 5.})).autoplay_ms - MIN_AUTOPLAY_MS)
                .abs()
                < f32::EPSILON,
            "a pace too fast to read is pulled up to the floor"
        );
        assert!((back.player_font_size - 20.).abs() < f32::EPSILON);

        // 0 is "follow the app", not a size, so it is not pulled up to the
        // minimum the way a real one is.
        let zero = AppSettings::from_json(&json!({ "player_font_size": 0.0 }));
        assert_eq!(zero.player_font_size, 0.);
        let tiny = AppSettings::from_json(&json!({ "player_font_size": 3.0 }));
        assert_eq!(tiny.player_font_size, 0., "below the minimum is a step off");
        let huge = AppSettings::from_json(&json!({ "player_font_size": 400.0 }));
        assert!(
            (huge.player_font_size - MAX_EDITOR_FONT_SIZE).abs() < f32::EPSILON,
            "a size above the maximum is clamped, not taken"
        );
        assert!(
            AppSettings::from_json(&json!({})).follow_in_editor,
            "following is on by default, as the web studio has it"
        );
    }

    #[test]
    fn auto_close_is_code_only_by_default_and_reads_leniently() {
        assert_eq!(
            AppSettings::from_json(&json!({})).auto_close,
            AutoClose::InCode
        );
        for choice in AutoClose::ALL {
            assert_eq!(
                AppSettings::from_json(&json!({ "auto_close": choice.as_str() })).auto_close,
                choice
            );
        }
        assert_eq!(
            AppSettings::from_json(&json!({ "auto_close": "sometimes" })).auto_close,
            AutoClose::InCode
        );
    }

    #[test]
    fn an_unknown_grammar_checker_reads_as_the_default() {
        use brink_gpui_model::prose::Grammar;
        assert_eq!(
            AppSettings::from_json(&json!({})).prose_grammar,
            Grammar::Harper
        );
        assert_eq!(
            AppSettings::from_json(&json!({ "prose_grammar": "off" })).prose_grammar,
            Grammar::Off
        );
        assert_eq!(
            AppSettings::from_json(&json!({ "prose_grammar": "languagetool" })).prose_grammar,
            Grammar::Harper,
            "a checker this build lacks is the default, not an error"
        );
        #[cfg(target_os = "macos")]
        assert_eq!(
            AppSettings::from_json(&json!({ "prose_grammar": "macos" })).prose_grammar,
            Grammar::MacOs,
            "macOS's own grammar is a choice on macOS"
        );
    }

    #[test]
    fn the_rem_size_scales_from_the_studio_default() {
        let mut s = AppSettings::default();
        assert!((s.rem_size() - 16.).abs() < f32::EPSILON);
        s.app_font_size = 18.;
        assert!((s.rem_size() - 24.).abs() < f32::EPSILON);
        assert_eq!(clamp_font_size(f32::NAN, 14., 8., 32.), 14.);
        assert_eq!(clamp_font_size(13.6, 14., 8., 32.), 14.);
    }
}
