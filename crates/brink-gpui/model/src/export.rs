//! The files an author gives to others: the compiled story for an engine, and
//! its text for a translator.

use brink_db::LiveProject;

use crate::story::{NoStory, compile};

/// What to export.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportKind {
    /// The compiled story, `.inkb`.
    Story,
    /// The story's text to translate, `.xlf`.
    Xliff,
}

/// An export, not written to disk yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exported {
    /// The file that the story starts in.
    pub entry: String,
    pub bytes: Vec<u8>,
    /// The project's dialogue conventions as JSON, if it has any. An engine
    /// reads them from `<name>.dialect.json`, beside the story (#3393).
    pub dialect: Option<String>,
}

/// Compile the story for an export, or say what is in the way.
pub(crate) fn export(project: &mut LiveProject, kind: ExportKind) -> Result<Exported, String> {
    let (entry, data) = compile(project).map_err(|why| match why {
        NoStory::NoEntry => "nothing says which file the story starts in".to_owned(),
        NoStory::Errors { entry, messages } => match messages.as_slice() {
            [message] => format!("{entry} doesn't compile. {message}"),
            messages => {
                let count = messages.len();
                format!("{entry} doesn't compile. Problems lists the {count} errors")
            }
        },
    })?;
    let mut bytes = Vec::new();
    brink_format::write_inkb(&data, &mut bytes);
    match kind {
        ExportKind::Story => {
            let settings = project.settings();
            if let Some(message) = &settings.dialogue_error {
                return Err(format!("brink.toml [dialogue]: {message}"));
            }
            let dialect = settings.dialogue.as_ref().map(serde_json::to_string_pretty);
            let dialect = dialect.transpose().map_err(|e| e.to_string())?;
            Ok(Exported {
                entry,
                bytes,
                dialect,
            })
        }
        ExportKind::Xliff => {
            // Made from the story as it is written, like `brink export-xliff`:
            // the translation is tied to that file by its checksum.
            let data = brink_format::read_inkb(&bytes).map_err(|e| e.to_string())?;
            let doc = brink_intl::generate_locale(&data, data.source_checksum, "en", None);
            let text = xliff2::write::to_string(&doc).map_err(|e| e.to_string())?;
            Ok(Exported {
                entry,
                bytes: text.into_bytes(),
                dialect: None,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use brink_db::{Change, Found};

    fn project(files: &[(&str, &str)]) -> LiveProject {
        let mut project = crate::story::new_project();
        let text = |path: &str| files.iter().find(|(name, _)| *name == path);
        project.apply([Change::MainFile(Some("main.ink".to_owned()))]);
        project.load(|path| text(path).map_or(Found::Missing, |(_, t)| Found::Text((*t).into())));
        project
    }

    #[test]
    fn a_story_comes_with_the_conventions_it_declares() {
        let config = ("brink.toml", "[dialogue]\npreset = \"at-cue\"\n");
        let story = ("main.ink", "Hello.\n");
        let plain = export(&mut project(&[story]), ExportKind::Story).expect("compiles");
        assert_eq!((plain.entry.as_str(), plain.dialect), ("main.ink", None));
        brink_format::read_inkb(&plain.bytes).expect("a story");
        let with = export(&mut project(&[story, config]), ExportKind::Story).expect("compiles");
        assert!(with.dialect.is_some_and(|json| json.contains("character")));
    }

    #[test]
    fn a_translation_has_the_storys_text() {
        let mut project = project(&[("main.ink", "Hello there.\n")]);
        let exported = export(&mut project, ExportKind::Xliff).expect("compiles");
        let text = String::from_utf8(exported.bytes).expect("XML");
        assert!(text.contains("Hello there."), "{text}");
    }

    #[test]
    fn a_story_with_an_error_is_not_exported() {
        let mut project = project(&[("main.ink", "-> nowhere\n")]);
        for kind in [ExportKind::Story, ExportKind::Xliff] {
            let why = export(&mut project, kind).expect_err("has an error");
            assert!(why.starts_with("main.ink doesn't compile. E"), "{why}");
        }
    }
}
