//! The requests and notifications that the server answers.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use brink_ide::{
    CompletionContext, OpenFile, include_path_completions, ref_arg_root_prefix, visible_symbols,
};
use brink_project_config::CONFIG_FILE_NAME;
use tokio::sync::Notify;
use tower_lsp::jsonrpc::{Error, ErrorCode, Result};
use tower_lsp::lsp_types::{
    CodeAction, CodeActionKind, CodeActionOptions, CodeActionOrCommand, CodeActionParams,
    CodeActionProviderCapability, CodeActionResponse, CodeLens, CodeLensOptions, CodeLensParams,
    CompletionItem, CompletionItemKind, CompletionOptions, CompletionParams, CompletionResponse,
    CompletionTextEdit, DidChangeConfigurationParams, DidChangeTextDocumentParams,
    DidChangeWatchedFilesParams, DidChangeWatchedFilesRegistrationOptions,
    DidCloseTextDocumentParams, DidOpenTextDocumentParams, DidSaveTextDocumentParams,
    DocumentFormattingParams, DocumentRangeFormattingParams, DocumentSymbolParams,
    DocumentSymbolResponse, Documentation, FileSystemWatcher, FoldingRange, FoldingRangeKind,
    FoldingRangeParams, FoldingRangeProviderCapability, GlobPattern, GotoDefinitionParams,
    GotoDefinitionResponse, Hover, HoverContents, HoverParams, HoverProviderCapability,
    InitializeParams, InitializeResult, InitializedParams, InlayHint, InlayHintLabel,
    InlayHintParams, Location, MarkupContent, MarkupKind, OneOf, ParameterInformation,
    ParameterLabel, Position, PrepareRenameResponse, ReferenceParams, Registration, RenameOptions,
    RenameParams, SaveOptions, SemanticTokens, SemanticTokensFullOptions, SemanticTokensOptions,
    SemanticTokensParams, SemanticTokensRangeParams, SemanticTokensRangeResult,
    SemanticTokensResult, SemanticTokensServerCapabilities, ServerCapabilities, ServerInfo,
    SignatureHelp, SignatureHelpOptions, SignatureHelpParams, SignatureInformation,
    SymbolInformation, TextDocumentPositionParams, TextDocumentSyncCapability,
    TextDocumentSyncKind, TextDocumentSyncOptions, TextDocumentSyncSaveOptions, TextEdit, Url,
    WorkDoneProgressOptions, WorkspaceEdit, WorkspaceSymbolParams,
};
use tower_lsp::{Client, LanguageServer};

use crate::adapters::{
    diff_to_lsp_edits, domain_symbol_to_lsp, make_completion_item, make_stdlib_completion_item,
    ranges_overlap,
};
use crate::client::ClientSettings;
use crate::code_actions::{
    FIX_ALL_BRINK_KIND, code_action_data_from_json, code_action_data_to_json, fix_all_action,
    fix_code_actions, wants_kind,
};
use crate::convert;
use crate::navigation;
use crate::semantic_tokens;
use crate::stories::{Stories, StoryFiles, lock};
use crate::story::{Snapshot, Story, StoryFile};

pub struct Backend {
    client: Client,
    stories: Arc<Mutex<Stories>>,
    /// Tells the [background check](crate::checker::check_loop) that there is
    /// something to check.
    changed: Arc<Notify>,
    /// What `initialize` said, until `initialized` uses it.
    settings: Mutex<Option<ClientSettings>>,
}

impl Backend {
    pub fn new(client: Client, stories: Arc<Mutex<Stories>>, changed: Arc<Notify>) -> Self {
        Self {
            client,
            stories,
            changed,
            settings: Mutex::new(None),
        }
    }

    /// Pass on that something happened to the files, and have it checked.
    fn update(&self, change: impl FnOnce(&mut Stories)) {
        change(&mut lock(&self.stories));
        self.changed.notify_one();
    }

    /// Ask something about a file. `None` if no story has it.
    async fn ask<T: Send + 'static>(
        &self,
        uri: &Url,
        question: impl Fn(&StoryFile<'_>) -> Option<T> + Send + 'static,
    ) -> Result<Option<T>> {
        let Ok(path) = uri.to_file_path() else {
            return Ok(None);
        };
        let answer = self.ask_stories(path.clone(), move |stories| {
            let Some(nearest) = stories.into_iter().next() else {
                return Some(None);
            };
            nearest.ask(|story| question(&story.at(&path)?))
        });
        answer.await
    }

    /// Ask something about a file to the stories that have it. The `question`
    /// gives `None` if a story changed before there was an answer. If it was the
    /// file itself that changed, the request was about text that is gone, and
    /// otherwise it's asked again.
    ///
    /// The question runs on another thread, so the server can take in what the
    /// author types next.
    async fn ask_stories<T: Send + 'static>(
        &self,
        path: PathBuf,
        question: impl Fn(Vec<Snapshot>) -> Option<T> + Send + 'static,
    ) -> Result<T> {
        // Before anything else, so that no later edit gets in first.
        let (mut asked, text) = {
            let stories = lock(&self.stories);
            (stories.with_file(&path), stories.buffer(&path))
        };
        let stories = Arc::clone(&self.stories);
        let answer = tokio::task::spawn_blocking(move || {
            loop {
                if let Some(answer) = question(asked) {
                    return Ok(answer);
                }
                let stories = lock(&stories);
                if stories.buffer(&path) != text {
                    return Err(Error::new(ErrorCode::ContentModified));
                }
                asked = stories.with_file(&path);
            }
        });
        answer.await.unwrap_or_else(|error| {
            tracing::error!("a request failed: {error}");
            Err(Error::internal_error())
        })
    }

    async fn formatted(&self, uri: &Url) -> Result<Option<Vec<TextEdit>>> {
        let edits = self.ask(uri, |file| {
            // A file with a syntax error can't be formatted.
            let formatted = brink_ide::format(file.key(), file.source, file.story.indent()).ok()?;
            (formatted != file.source).then(|| diff_to_lsp_edits(file.source, &formatted))
        });
        edits.await
    }
}

fn capabilities() -> ServerCapabilities {
    ServerCapabilities {
        // ── Sync ──
        text_document_sync: Some(TextDocumentSyncCapability::Options(
            TextDocumentSyncOptions {
                open_close: Some(true),
                change: Some(TextDocumentSyncKind::FULL),
                save: Some(TextDocumentSyncSaveOptions::SaveOptions(SaveOptions {
                    include_text: Some(true),
                })),
                ..Default::default()
            },
        )),

        // ── Navigation ──
        definition_provider: Some(OneOf::Left(true)),
        references_provider: Some(OneOf::Left(true)),

        // ── Info ──
        hover_provider: Some(HoverProviderCapability::Simple(true)),
        signature_help_provider: Some(SignatureHelpOptions {
            trigger_characters: Some(vec!["(".into(), ",".into()]),
            ..Default::default()
        }),

        // ── Completion ──
        completion_provider: Some(CompletionOptions {
            // `@` (issue #2134 review finding, blocking): the cue-
            // name completion position (`CompletionContext::CueName`)
            // sits right after `@` at the start of a line — without
            // it as a trigger character, a client that only asks the
            // server for completions on a registered trigger (rather
            // than on every keystroke) never requests them at that
            // position, contradicting the "a real user hits this by
            // typing `@`" reachability claim.
            // `/` continues an `INCLUDE` path (#3731).
            trigger_characters: Some(vec!["->".into(), ".".into(), "@".into(), "/".into()]),
            resolve_provider: Some(true),
            ..Default::default()
        }),

        // ── Symbols ──
        document_symbol_provider: Some(OneOf::Left(true)),
        workspace_symbol_provider: Some(OneOf::Left(true)),

        // ── Semantic tokens ──
        semantic_tokens_provider: Some(SemanticTokensServerCapabilities::SemanticTokensOptions(
            SemanticTokensOptions {
                legend: semantic_tokens::legend(),
                full: Some(SemanticTokensFullOptions::Bool(true)),
                range: Some(true),
                ..Default::default()
            },
        )),

        // ── Refactoring ──
        rename_provider: Some(OneOf::Right(RenameOptions {
            prepare_provider: Some(true),
            work_done_progress_options: WorkDoneProgressOptions::default(),
        })),
        code_action_provider: Some(CodeActionProviderCapability::Options(CodeActionOptions {
            code_action_kinds: Some(vec![
                CodeActionKind::QUICKFIX,
                CodeActionKind::REFACTOR,
                CodeActionKind::SOURCE,
                FIX_ALL_BRINK_KIND,
            ]),
            resolve_provider: Some(true),
            ..Default::default()
        })),

        // ── Formatting ──
        document_formatting_provider: Some(OneOf::Left(true)),
        document_range_formatting_provider: Some(OneOf::Left(true)),

        // ── Structure ──
        folding_range_provider: Some(FoldingRangeProviderCapability::Simple(true)),
        inlay_hint_provider: Some(OneOf::Left(true)),
        code_lens_provider: Some(CodeLensOptions {
            resolve_provider: Some(true),
        }),

        ..Default::default()
    }
}

/// The files an `INCLUDE` path can name, each an edit over the path typed so
/// far, which is from `start` to `caret`.
fn include_completion_items(
    file: &StoryFile<'_>,
    main: &str,
    start: usize,
    caret: usize,
    files: &[String],
) -> Vec<CompletionItem> {
    let place = |offset| rowan::TextSize::from(u32::try_from(offset).unwrap_or(u32::MAX));
    let range = file.range(rowan::TextRange::new(place(start), place(caret)));
    let files = files.iter().map(String::as_str);
    include_path_completions(file.key(), main, file.source, start, caret, files)
        .into_iter()
        .map(|path| CompletionItem {
            label: path.clone(),
            kind: Some(CompletionItemKind::FILE),
            detail: Some("file".to_owned()),
            filter_text: Some(path.clone()),
            text_edit: Some(CompletionTextEdit::Edit(TextEdit {
                range,
                new_text: path,
            })),
            ..Default::default()
        })
        .collect()
}

/// Map a domain `InlayHintKind` to the LSP's own (`PARAMETER`/`TYPE` are the
/// only two the spec defines). TM-5's new `InferredType` kind is a type
/// hint, not a parameter-name hint — an explicit arm here rather than a
/// blanket default, so a future new variant fails to compile instead of
/// silently inheriting `PARAMETER` (CLAUDE.md's wildcard-arm rule).
fn lsp_inlay_hint_kind(
    kind: &brink_ide::inlay_hints::InlayHintKind,
) -> tower_lsp::lsp_types::InlayHintKind {
    match kind {
        brink_ide::inlay_hints::InlayHintKind::Parameter
        | brink_ide::inlay_hints::InlayHintKind::Value => {
            tower_lsp::lsp_types::InlayHintKind::PARAMETER
        }
        brink_ide::inlay_hints::InlayHintKind::InferredType => {
            tower_lsp::lsp_types::InlayHintKind::TYPE
        }
    }
}

/// Ask the client to watch the story files and every `brink.toml` in the folders
/// that are open. It doesn't wait for an answer, because some clients never give
/// one.
fn watch_story_files(client: &Client) {
    let watchers = ["*.ink", "*.brink", CONFIG_FILE_NAME].map(|name| FileSystemWatcher {
        glob_pattern: GlobPattern::String(format!("**/{name}")),
        kind: None,
    });
    let options = DidChangeWatchedFilesRegistrationOptions {
        watchers: watchers.to_vec(),
    };
    let registration = Registration {
        id: "ink-file-watcher".to_owned(),
        method: "workspace/didChangeWatchedFiles".to_owned(),
        register_options: serde_json::to_value(options).ok(),
    };
    let client = client.clone();
    tokio::spawn(async move {
        if let Err(error) = client.register_capability(vec![registration]).await {
            tracing::warn!("failed to register file watcher: {error}");
        }
    });
}

/// The names in all the stories that match a search.
fn symbols_named(stories: &Mutex<Stories>, query: &str) -> Vec<SymbolInformation> {
    let mut found: Vec<SymbolInformation> = Vec::new();
    let ids = lock(stories).ids();
    for id in ids {
        let in_story = loop {
            let Some(story) = lock(stories).story(&id) else {
                break Vec::new();
            };
            // If it changes, what it is now is as good an answer.
            if let Some(symbols) = story.ask(|story| symbols_in(story, query)) {
                break symbols;
            }
        };
        for symbol in in_story {
            // A file can be in several stories.
            if !found.iter().any(|other| other.location == symbol.location) {
                found.push(symbol);
            }
        }
    }
    found
}

fn symbols_in(story: Story<'_>, query: &str) -> Vec<SymbolInformation> {
    let names = std::iter::once(story.db().names());
    let symbols = brink_ide::document::workspace_symbols(names, query).into_iter();
    let symbols = symbols.filter_map(|symbol| {
        #[expect(deprecated, reason = "SymbolInformation requires this field")]
        Some(SymbolInformation {
            location: story.location(symbol.file, symbol.range)?,
            name: symbol.name,
            kind: convert::symbol_kind_to_lsp(symbol.kind),
            tags: None,
            deprecated: None,
            container_name: None,
        })
    });
    symbols.collect()
}

/// What can be written at a place in a file.
fn completions(
    story_files: &StoryFiles,
    file: &StoryFile<'_>,
    position: Position,
) -> Option<Vec<CompletionItem>> {
    let story = file.story;
    let offset: usize = file.offset(position).into();
    let (context, scope) = brink_ide::completion_position(story.db(), file.id, offset)?;
    let names = story.live.names();
    let index = &names.index;
    let mut items: Vec<CompletionItem> = Vec::new();
    match &context {
        // Every `@NAME` cue anywhere in the story (#2134,
        // `docs/prose-dialect-spec.md` §5).
        CompletionContext::CueName => {
            let names = story.db().harvest_completion_names();
            let cue = |cue: &String| CompletionItem {
                label: cue.clone(),
                kind: Some(CompletionItemKind::CONSTANT),
                detail: Some("cue".to_owned()),
                ..Default::default()
            };
            return Some(names.cues.iter().map(cue).collect());
        }
        // The files that an `INCLUDE` can name (#3731), each an edit over the
        // whole path typed so far: clients replace only the word at the caret
        // otherwise, and a path's `/` and `.` split it.
        CompletionContext::IncludePath { start } => {
            let main = story.db().main_path(file.id).unwrap_or(file.key());
            let files = story_files.includable(story);
            return Some(include_completion_items(file, main, *start, offset, &files));
        }
        // After `knot.`, only what is in that knot.
        CompletionContext::DottedPath { knot } => {
            let prefix = format!("{knot}.");
            for (name, ids) in &index.by_name {
                let Some(suffix) = name.strip_prefix(&prefix) else {
                    continue;
                };
                let symbols = ids.iter().filter_map(|id| index.symbols.get(id));
                let inside = symbols.filter(|symbol| {
                    matches!(
                        symbol.kind,
                        brink_ir::SymbolKind::Stitch | brink_ir::SymbolKind::Label
                    )
                });
                items.extend(
                    inside.map(|symbol| make_completion_item(symbol, Some(suffix.to_owned()))),
                );
            }
            return Some(items);
        }
        _ => {}
    }

    // Right after `ref `, only a `VAR` can start the path (#850).
    let only_variables = ref_arg_root_prefix(file.source, offset).is_some();
    let symbols = visible_symbols(index, &context, &scope).into_iter();
    let symbols =
        symbols.filter(|symbol| !only_variables || symbol.kind == brink_ir::SymbolKind::Variable);
    items.extend(symbols.map(|symbol| make_completion_item(symbol, None)));
    // A symbol of the author's with the same name is in the list already.
    if let Some(rules) = file.rules() {
        let built_ins = brink_ide::stdlib_completions(&context, rules);
        items.extend(built_ins.iter().map(make_stdlib_completion_item));
    }
    if matches!(
        context,
        CompletionContext::Divert | CompletionContext::InlineExpr
    ) {
        items.extend(["DONE", "END"].map(|label| CompletionItem {
            label: label.to_owned(),
            kind: Some(CompletionItemKind::KEYWORD),
            detail: Some("built-in".to_owned()),
            ..Default::default()
        }));
    }
    Some(items)
}

#[tower_lsp::async_trait]
impl LanguageServer for Backend {
    async fn initialize(&self, params: InitializeParams) -> Result<InitializeResult> {
        let mut settings = self.settings.lock().unwrap_or_else(PoisonError::into_inner);
        *settings = Some(ClientSettings::of(&params));
        Ok(InitializeResult {
            capabilities: capabilities(),
            server_info: Some(ServerInfo {
                name: "brink-lsp".to_owned(),
                version: Some(env!("CARGO_PKG_VERSION").to_owned()),
            }),
        })
    }

    async fn shutdown(&self) -> Result<()> {
        Ok(())
    }

    async fn initialized(&self, _: InitializedParams) {
        tracing::debug!("initialized");
        watch_story_files(&self.client);
        let settings = self
            .settings
            .lock()
            .map_or(None, |mut settings| settings.take());
        self.update(|stories| stories.load(settings.unwrap_or_default()));
    }

    async fn did_change_configuration(&self, _params: DidChangeConfigurationParams) {
        tracing::debug!("did_change_configuration");
        self.update(Stories::reload_settings);
    }

    async fn did_change_watched_files(&self, params: DidChangeWatchedFilesParams) {
        tracing::debug!(count = params.changes.len(), "did_change_watched_files");
        let changes = params.changes.into_iter();
        let paths: Vec<PathBuf> = changes
            .filter_map(|change| change.uri.to_file_path().ok())
            .collect();
        self.update(|stories| stories.changed_on_disk(paths));
    }

    // ── Sync ─────────────────────────────────────────────────────────

    async fn did_open(&self, params: DidOpenTextDocumentParams) {
        let document = params.text_document;
        tracing::debug!(uri = %document.uri, language_id = %document.language_id, "did_open");
        if let Ok(path) = document.uri.to_file_path() {
            self.update(|stories| stories.open(&path, &document.text));
        }
    }

    async fn did_change(&self, params: DidChangeTextDocumentParams) {
        let uri = params.text_document.uri;
        tracing::debug!(%uri, version = params.text_document.version, "did_change");
        // Each change is the whole text.
        let change = params.content_changes.into_iter().last();
        if let (Ok(path), Some(change)) = (uri.to_file_path(), change) {
            self.update(|stories| stories.edit(&path, &change.text));
        }
    }

    async fn did_save(&self, params: DidSaveTextDocumentParams) {
        tracing::debug!(uri = %params.text_document.uri, "did_save");
        if let Ok(path) = params.text_document.uri.to_file_path() {
            self.update(|stories| stories.save(&path, params.text));
        }
    }

    async fn did_close(&self, params: DidCloseTextDocumentParams) {
        tracing::debug!(uri = %params.text_document.uri, "did_close");
        if let Ok(path) = params.text_document.uri.to_file_path() {
            self.update(|stories| stories.close(&path));
        }
    }

    // ── Navigation ───────────────────────────────────────────────────

    async fn goto_definition(
        &self,
        params: GotoDefinitionParams,
    ) -> Result<Option<GotoDefinitionResponse>> {
        let at = params.text_document_position_params;
        tracing::debug!(uri = %at.text_document.uri, "goto_definition");
        self.ask(&at.text_document.uri, move |file| {
            let story = file.story;
            let place = brink_ide::navigation::goto_definition(
                story.db(),
                story.db().names(),
                file.id,
                file.offset(at.position),
            )?;
            let place = story.location(place.file, place.range)?;
            Some(GotoDefinitionResponse::Scalar(place))
        })
        .await
    }

    async fn references(&self, params: ReferenceParams) -> Result<Option<Vec<Location>>> {
        let at = params.text_document_position;
        tracing::debug!(uri = %at.text_document.uri, "references");
        let Ok(path) = at.text_document.uri.to_file_path() else {
            return Ok(None);
        };
        let with_declaration = params.context.include_declaration;
        let places = self.ask_stories(path.clone(), move |stories| {
            navigation::references(stories, &path, at.position, with_declaration)
        });
        let places = places.await?;
        Ok((!places.is_empty()).then_some(places))
    }

    // ── Info ─────────────────────────────────────────────────────────

    async fn hover(&self, params: HoverParams) -> Result<Option<Hover>> {
        let at = params.text_document_position_params;
        tracing::debug!(uri = %at.text_document.uri, "hover");
        self.ask(&at.text_document.uri, move |file| {
            let info = brink_ide::hover::hover(
                file.story.db().names(),
                file.story.db(),
                file.id,
                file.source,
                file.offset(at.position),
                &file.story.db().file_metadata(),
            )?;
            Some(Hover {
                contents: HoverContents::Markup(MarkupContent {
                    kind: MarkupKind::Markdown,
                    // The links are for hosts that understand `brink:` links;
                    // an LSP client would offer them as broken web links.
                    value: brink_ide::hover::strip_link_refs(&info.content),
                }),
                range: info.range.map(|range| file.range(range)),
            })
        })
        .await
    }

    async fn signature_help(&self, params: SignatureHelpParams) -> Result<Option<SignatureHelp>> {
        let at = params.text_document_position_params;
        tracing::debug!(uri = %at.text_document.uri, "signature_help");
        self.ask(&at.text_document.uri, move |file| {
            let signature = brink_ide::signature::signature_help_with_builtins(
                file.story.db().names(),
                file.source,
                file.offset(at.position).into(),
                file.rules()?,
            )?;
            let parameters = signature.parameters.iter();
            let parameters = parameters.map(|parameter| ParameterInformation {
                label: ParameterLabel::Simple(parameter.label.clone()),
                documentation: None,
            });
            Some(SignatureHelp {
                signatures: vec![SignatureInformation {
                    label: signature.label,
                    documentation: signature.documentation.map(Documentation::String),
                    parameters: Some(parameters.collect()),
                    active_parameter: Some(signature.active_parameter),
                }],
                active_signature: Some(0),
                active_parameter: Some(signature.active_parameter),
            })
        })
        .await
    }

    // ── Completion ───────────────────────────────────────────────────

    async fn completion(&self, params: CompletionParams) -> Result<Option<CompletionResponse>> {
        let at = params.text_document_position;
        tracing::debug!(uri = %at.text_document.uri, "completion");
        let story_files = lock(&self.stories).story_files();
        let items = self.ask(&at.text_document.uri, move |file| {
            completions(&story_files, file, at.position)
        });
        let items = items.await?;
        Ok(items.map(CompletionResponse::Array))
    }

    async fn completion_resolve(&self, item: CompletionItem) -> Result<CompletionItem> {
        tracing::debug!(label = %item.label, "completion_resolve");
        Ok(item)
    }

    // ── Symbols ──────────────────────────────────────────────────────

    async fn document_symbol(
        &self,
        params: DocumentSymbolParams,
    ) -> Result<Option<DocumentSymbolResponse>> {
        tracing::debug!(uri = %params.text_document.uri, "document_symbol");
        let symbols = self.ask(&params.text_document.uri, move |file| {
            let db = file.story.db();
            let (hir, manifest) = (db.hir(file.id)?, db.manifest(file.id)?);
            let symbols = brink_ide::document::document_symbols(hir, manifest, file.source);
            let symbols = symbols.into_iter();
            Some(
                symbols
                    .map(|symbol| domain_symbol_to_lsp(symbol, &file.lines))
                    .collect(),
            )
        });
        Ok(Some(symbols.await?.map_or_else(
            || DocumentSymbolResponse::Flat(Vec::new()),
            DocumentSymbolResponse::Nested,
        )))
    }

    async fn symbol(
        &self,
        params: WorkspaceSymbolParams,
    ) -> Result<Option<Vec<SymbolInformation>>> {
        tracing::debug!(query = %params.query, "workspace_symbol");
        let stories = Arc::clone(&self.stories);
        let found = tokio::task::spawn_blocking(move || symbols_named(&stories, &params.query));
        found.await.map(Some).map_err(|_| Error::internal_error())
    }

    // ── Semantic tokens ──────────────────────────────────────────────

    async fn semantic_tokens_full(
        &self,
        params: SemanticTokensParams,
    ) -> Result<Option<SemanticTokensResult>> {
        tracing::debug!(uri = %params.text_document.uri, "semantic_tokens_full");
        self.ask(&params.text_document.uri, move |file| {
            let db = file.story.db();
            let tokens = brink_ide::semantic_tokens::semantic_tokens(db, db.names(), file.id)?;
            Some(SemanticTokensResult::Tokens(SemanticTokens {
                result_id: None,
                data: semantic_tokens::encode(&tokens),
            }))
        })
        .await
    }

    async fn semantic_tokens_range(
        &self,
        params: SemanticTokensRangeParams,
    ) -> Result<Option<SemanticTokensRangeResult>> {
        tracing::debug!(uri = %params.text_document.uri, "semantic_tokens_range");
        let range = params.range;
        self.ask(&params.text_document.uri, move |file| {
            let tokens = brink_ide::semantic_tokens::semantic_tokens_range(
                file.story.db(),
                file.story.db().names(),
                file.id,
                range.start.line,
                range.end.line,
            )?;
            Some(SemanticTokensRangeResult::Tokens(SemanticTokens {
                result_id: None,
                data: semantic_tokens::encode(&tokens),
            }))
        })
        .await
    }

    // ── Refactoring ──────────────────────────────────────────────────

    async fn prepare_rename(
        &self,
        params: TextDocumentPositionParams,
    ) -> Result<Option<PrepareRenameResponse>> {
        tracing::debug!(uri = %params.text_document.uri, "prepare_rename");
        self.ask(&params.text_document.uri, move |file| {
            let db = file.story.db();
            let offset = file.offset(params.position);
            let range = brink_ide::rename::prepare_rename(db, db.names(), file.id, offset)?;
            Some(PrepareRenameResponse::Range(file.range(range)))
        })
        .await
    }

    async fn rename(&self, params: RenameParams) -> Result<Option<WorkspaceEdit>> {
        let at = params.text_document_position;
        tracing::debug!(uri = %at.text_document.uri, new_name = %params.new_name, "rename");
        let Ok(path) = at.text_document.uri.to_file_path() else {
            return Ok(None);
        };
        let new_name = params.new_name;
        let edit = self.ask_stories(path.clone(), move |stories| {
            navigation::rename(stories, &path, at.position, &new_name)
        });
        edit.await
    }

    async fn code_action(&self, params: CodeActionParams) -> Result<Option<CodeActionResponse>> {
        let uri = params.text_document.uri;
        tracing::debug!(%uri, "code_action");
        let want_fix_all = wants_kind(params.context.only.as_deref(), FIX_ALL_BRINK_KIND.as_str());
        let in_file = uri.to_string();
        let actions = self.ask(&uri, move |file| {
            let offset = file.offset(params.range.start);
            let mut actions = fix_code_actions(file, offset);
            if want_fix_all {
                actions.extend(fix_all_action(file.story));
            }
            let refactors = brink_ide::code_actions::code_actions(open_file(file), offset.into());
            actions.extend(refactors.into_iter().map(|action| {
                let kind = match action.kind {
                    brink_ide::code_actions::CodeActionKind::QuickFix => CodeActionKind::QUICKFIX,
                    brink_ide::code_actions::CodeActionKind::Refactor => CodeActionKind::REFACTOR,
                    brink_ide::code_actions::CodeActionKind::Source => CodeActionKind::SOURCE,
                };
                CodeActionOrCommand::CodeAction(CodeAction {
                    title: action.title,
                    kind: Some(kind),
                    data: Some(code_action_data_to_json(&action.data, &in_file)),
                    ..Default::default()
                })
            }));
            Some(actions)
        });
        Ok(Some(actions.await?.unwrap_or_default()))
    }

    async fn code_action_resolve(&self, mut action: CodeAction) -> Result<CodeAction> {
        tracing::debug!(title = %action.title, "code_action_resolve");
        let Some(data) = &action.data else {
            return Ok(action);
        };
        let text = |key| data.get(key).and_then(serde_json::Value::as_str);
        let uri = text("uri").and_then(|uri| Url::parse(uri).ok());
        let wanted = code_action_data_from_json(text("kind"), data);
        if let (Some(uri), Some(wanted)) = (uri, wanted) {
            let edits = self.ask(&uri, move |file| {
                let new = brink_ide::code_actions::resolve_code_action(open_file(file), &wanted)?;
                Some(diff_to_lsp_edits(file.source, &new))
            });
            let edits = edits.await?;
            action.edit = edits.map(|edits| WorkspaceEdit {
                changes: Some([(uri, edits)].into()),
                ..Default::default()
            });
        }
        Ok(action)
    }

    // ── Formatting ───────────────────────────────────────────────────

    async fn formatting(&self, params: DocumentFormattingParams) -> Result<Option<Vec<TextEdit>>> {
        tracing::debug!(uri = %params.text_document.uri, "formatting");
        self.formatted(&params.text_document.uri).await
    }

    async fn range_formatting(
        &self,
        params: DocumentRangeFormattingParams,
    ) -> Result<Option<Vec<TextEdit>>> {
        tracing::debug!(uri = %params.text_document.uri, "range_formatting");
        let mut edits = self
            .formatted(&params.text_document.uri)
            .await?
            .unwrap_or_default();
        edits.retain(|edit| ranges_overlap(&edit.range, &params.range));
        Ok((!edits.is_empty()).then_some(edits))
    }

    // ── Structure ────────────────────────────────────────────────────

    async fn folding_range(&self, params: FoldingRangeParams) -> Result<Option<Vec<FoldingRange>>> {
        tracing::debug!(uri = %params.text_document.uri, "folding_range");
        self.ask(&params.text_document.uri, move |file| {
            let (hir, source) = (file.story.db().hir(file.id)?, file.source);
            let projection = brink_ide::hir_projection::project_hir_structural(hir, source);
            let mut folds = brink_ide::folding::folding_ranges(hir, source, &projection);
            folds.extend(brink_ide::folding::block_folds(hir, source));
            let folds = folds.into_iter().map(|fold| FoldingRange {
                start_line: fold.start_line,
                start_character: None,
                end_line: fold.end_line,
                end_character: None,
                kind: Some(FoldingRangeKind::Region),
                collapsed_text: fold.collapsed_text,
            });
            Some(folds.collect())
        })
        .await
    }

    async fn inlay_hint(&self, params: InlayHintParams) -> Result<Option<Vec<InlayHint>>> {
        tracing::debug!(uri = %params.text_document.uri, "inlay_hint");
        self.ask(&params.text_document.uri, move |file| {
            let (start, end) = (params.range.start, params.range.end);
            let range = rowan::TextRange::new(file.offset(start), file.offset(end));
            let db = file.story.db();
            let hints = brink_ide::inlay_hints::inlay_hints(db.names(), db, file.id, range, None);
            let hints = hints.into_iter().map(|hint| {
                let (line, column) = file.lines.line_col(hint.offset);
                InlayHint {
                    position: Position::new(line, column),
                    label: InlayHintLabel::String(hint.label),
                    kind: Some(lsp_inlay_hint_kind(&hint.kind)),
                    text_edits: None,
                    tooltip: None,
                    padding_left: None,
                    padding_right: Some(hint.padding_right),
                    data: None,
                }
            });
            let hints: Vec<_> = hints.collect();
            (!hints.is_empty()).then_some(hints)
        })
        .await
    }

    async fn code_lens(&self, params: CodeLensParams) -> Result<Option<Vec<CodeLens>>> {
        tracing::debug!(uri = %params.text_document.uri, "code_lens");
        Ok(None)
    }

    async fn code_lens_resolve(&self, lens: CodeLens) -> Result<CodeLens> {
        tracing::debug!("code_lens_resolve");
        Ok(lens)
    }
}

fn open_file<'a>(file: &StoryFile<'a>) -> OpenFile<'a> {
    OpenFile {
        db: file.story.db(),
        file: file.id,
        indent: file.story.indent(),
    }
}
