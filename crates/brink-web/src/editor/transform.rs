use brink_ide::OpenFile;
use wasm_bindgen::prelude::*;

use super::{EditorSession, ViewContext};

#[wasm_bindgen]
impl EditorSession {
    /// Convert a line element for a document handle. Returns JSON text edit or "null".
    ///
    /// Target values: `"narrative"`, `"choice"`, `"sticky_choice"`, `"gather"`, `"choice_body"`.
    pub fn convert_element_doc(&self, doc: u32, offset: u32, target: &str) -> String {
        let Some(d) = self.docs.get(&doc) else {
            return "null".to_owned();
        };
        crate::perf::time("ide.convertElement", || {
            self.convert_element_impl(&d.path, d.view.as_ref(), offset, target)
        })
    }

    /// Convert a line element to a different type. Returns JSON text edit or "null".
    ///
    /// Target values: `"narrative"`, `"choice"`, `"sticky_choice"`, `"gather"`, `"choice_body"`.
    pub fn convert_element(&self, offset: u32, target: &str) -> String {
        crate::perf::time("ide.convertElement", || {
            self.convert_element_impl(&self.active_path, self.view.as_ref(), offset, target)
        })
    }

    /// Format a document handle's file. Returns the formatted
    /// source as a JSON string.
    pub fn format_document_doc(&self, doc: u32) -> String {
        let Some(d) = self.docs.get(&doc) else {
            return "\"\"".to_owned();
        };
        crate::perf::time("ide.formatDocument", || self.format_document_impl(&d.path))
    }

    /// Format the document. Returns the formatted source as a JSON string.
    pub fn format_document(&self) -> String {
        crate::perf::time("ide.formatDocument", || {
            self.format_document_impl(&self.active_path)
        })
    }
}

impl EditorSession {
    fn convert_element_impl(
        &self,
        path: &str,
        view: Option<&ViewContext>,
        offset: u32,
        target: &str,
    ) -> String {
        let convert_target = match target {
            "narrative" => brink_ide::line_convert::ConvertTarget::Narrative,
            "choice" => brink_ide::line_convert::ConvertTarget::Choice { sticky: false },
            "sticky_choice" => brink_ide::line_convert::ConvertTarget::Choice { sticky: true },
            "gather" => brink_ide::line_convert::ConvertTarget::Gather,
            "choice_body" => brink_ide::line_convert::ConvertTarget::ChoiceBody,
            _ => return "null".to_owned(),
        };

        let abs_offset = self.to_absolute(path, view, offset);
        let Some(file) = OpenFile::at(&self.project, path) else {
            return "null".to_owned();
        };
        match brink_ide::line_convert::convert_element(file, abs_offset, convert_target) {
            Some(edit) => match (
                self.to_relative(path, view, edit.from),
                self.to_relative(path, view, edit.to),
            ) {
                (Some(from), Some(to)) => {
                    let adjusted = brink_ide::line_convert::TextEdit {
                        from,
                        to,
                        insert: edit.insert,
                    };
                    serde_json::to_string(&adjusted).unwrap_or_default()
                }
                _ => "null".to_owned(),
            },
            None => "null".to_owned(),
        }
    }

    fn format_document_impl(&self, path: &str) -> String {
        let Some(file_id) = self.project.db().file_id(path) else {
            return "\"\"".to_owned();
        };
        let Some(source) = self.project.db().source(file_id) else {
            return "\"\"".to_owned();
        };

        // A file that can't be formatted comes back as it is.
        let formatted = brink_ide::format(path, source, self.project.settings().indent())
            .unwrap_or_else(|_| source.to_owned());
        serde_json::to_string(&formatted).unwrap_or_default()
    }
}
