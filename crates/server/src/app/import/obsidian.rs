//! An Obsidian vault as a ZIP, made a wiki: a `.md` file is a page and a folder the page
//! of its name, as a Notion export's are ([`build_wiki_plan`]); a note's front matter
//! ([`front_matter`]) gives its page its title, icon, other names, tags and properties;
//! its links by title and embeds are written as Markdown the import reads ([`links`]).
//! What is under a folder whose name starts with a dot (`.obsidian/`, `.trash/`) and a
//! canvas (`.canvas`) are left out, told of as skipped.

mod front_matter;
mod links;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use fvoci_model::knowledge::{
    ALIASES_MAX, PAGE_FRONTMATTER_FIELD, PROPERTIES_MAX, PageFrontmatter, PageProperty,
    PropertyKind, PropertyScalar, TAGS_MAX, check_alias, check_property, check_tag, is_address,
};
use fvoci_model::{
    Block, BlockType, Container, ContainerKind, ContainerVisibility, DiaryDate, JsonMap,
    PAGE_ICON_FIELD, PAGE_ORDER_FIELD, PageLimits,
};
use serde_json::Value;

use self::front_matter::Yaml;
use self::links::VaultIndex;
use super::bundle::SafeBundle;
use super::bundle_stream::{parse_timeout_error, remaining_timeout};
use super::markdown_nodes::BodyBudget;
use super::notion::{
    AssetLookup, LogicalEntry, PlannedPage, build_asset_lookup, build_wiki_plan,
    convert_markdown_off_thread, is_markdown_path, strip_single_wrapper, truncate_title,
};
use super::staged::{StagedArchive, StagedContainer, StagedFile};
use super::summary::{BundleLimits, ImportFormat, ImportSummary, ImportWarningCode};
use crate::error::AppError;

/// Converts a validated bundle of `format`, a Notion export or an Obsidian vault.
///
/// # Errors
///
/// The errors of [`super::notion::convert_notion_bundle`] and [`convert_vault`].
pub(super) async fn convert_bundle(
    format: ImportFormat,
    bundle: &SafeBundle,
    limits: &BundleLimits,
    page_limits: PageLimits,
) -> Result<StagedArchive, AppError> {
    if format == ImportFormat::Obsidian {
        convert_vault(bundle, limits, page_limits).await
    } else {
        super::notion::convert_notion_bundle(bundle, limits, page_limits).await
    }
}

/// Runs CPU-bound parsing off the async runtime within the bundle's parse deadline.
async fn run_blocking_before<T: Send + 'static>(
    deadline: Instant,
    limits: &BundleLimits,
    task: &'static str,
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, AppError> {
    let timeout = remaining_timeout(deadline, limits.parse_timeout)?;
    tokio::time::timeout(timeout, tokio::task::spawn_blocking(work))
        .await
        .map_err(|_| parse_timeout_error(limits.parse_timeout))?
        .map_err(|error| AppError::internal(format_args!("{task} task failed: {error}")))
}

/// What a note's front matter gives its page.
#[derive(Debug, Default)]
struct NoteMeta {
    title: Option<String>,
    icon: Option<String>,
    frontmatter: PageFrontmatter,
}

/// Converts a validated vault into a [`StagedArchive`] of one wiki.
///
/// # Errors
///
/// Returns 400 if the vault holds no note, and 400 or 413 as a Notion export's import
/// does for an entry or a tree over the limits.
pub(super) async fn convert_vault(
    bundle: &SafeBundle,
    limits: &BundleLimits,
    page_limits: PageLimits,
) -> Result<StagedArchive, AppError> {
    let deadline = Instant::now() + limits.parse_timeout;
    let (wrapper_title, logical) = strip_single_wrapper(bundle.entries());
    let mut summary = ImportSummary::new(ImportFormat::Obsidian);
    for skipped in bundle.skipped() {
        let why = "what macOS adds beside the files, which is no note or file of the vault";
        summary.push_skipped(ImportWarningCode::UnsupportedEntrySkipped, skipped, why);
    }
    let mut notes: Vec<&LogicalEntry<'_>> = Vec::new();
    let mut index = VaultIndex::default();
    let mut kept = Vec::new();
    for item in &logical {
        let path = item.logical_path.as_str();
        if path.split('/').any(|part| part.starts_with('.')) {
            let why = "hidden vault metadata or trash entry";
            summary.push_skipped(ImportWarningCode::UnsupportedEntrySkipped, path, why);
            continue;
        }
        if path.to_ascii_lowercase().ends_with(".canvas") {
            let why = "a canvas is imported on a board, by importCanvas";
            summary.push_skipped(ImportWarningCode::UnsupportedEntrySkipped, path, why);
            continue;
        }
        if is_markdown_path(path) {
            notes.push(item);
            index.note(path);
        } else {
            index.file(path);
        }
        kept.push(item.clone());
    }
    if notes.is_empty() {
        return Err(AppError::bad_request("the vault holds no Markdown note"));
    }
    let mut md_to_block_id = HashMap::new();
    let plan = build_wiki_plan(
        &notes,
        &mut md_to_block_id,
        &mut summary,
        0,
        limits.max_entries,
        page_limits,
    )?;
    let mut metas = notes_named(bundle, &notes, &mut index, limits, deadline, &mut summary).await?;
    let index = Arc::new(index);
    let lookup = Arc::new(build_asset_lookup(&kept, md_to_block_id));
    let wiki_id = fvoci_model::new_id();
    let mut converted = Converted {
        deadline,
        placeholders: HashMap::new(),
        files: Vec::new(),
        budget: BodyBudget::default(),
    };
    let mut blocks = Vec::with_capacity(plan.pages.len());
    for page in &plan.pages {
        let meta = page
            .source
            .and_then(|source| metas.remove(&source.logical_path))
            .unwrap_or_default();
        let mut block = page_block(page, &wiki_id, meta, &mut summary);
        if let Some(source) = page.source {
            block.body = converted
                .body_of(
                    bundle,
                    source,
                    &block.title,
                    &index,
                    &lookup,
                    limits,
                    &mut summary,
                )
                .await?;
        }
        blocks.push(block);
    }
    let title = wrapper_title.unwrap_or_else(|| "Obsidian vault".to_owned());
    let container = Container {
        id: wiki_id,
        visibility: ContainerVisibility::Private,
        kind: ContainerKind::Wiki,
        title: truncate_title(&title, &mut summary),
        ..Container::default()
    };
    Ok(StagedArchive {
        containers: vec![StagedContainer {
            container,
            blocks,
            files: converted.files,
        }],
        summary,
        // A vault names no accounts: its notes are the importer's own.
        authors: super::staged_authors::StagedAuthors::default(),
    })
}

/// The front matter of every note, read before any body: its title and other names go
/// into `index`, which the links of the notes name them by.
async fn notes_named(
    bundle: &SafeBundle,
    notes: &[&LogicalEntry<'_>],
    index: &mut VaultIndex,
    limits: &BundleLimits,
    deadline: Instant,
    summary: &mut ImportSummary,
) -> Result<HashMap<String, NoteMeta>, AppError> {
    let mut metas = HashMap::with_capacity(notes.len());
    for note in notes {
        let text = bundle
            .read_text_before(note.entry, limits.max_text_entry_bytes, deadline)
            .await?;
        let path = note.logical_path.clone();
        let (meta, warnings) =
            run_blocking_before(deadline, limits, "front matter parsing", move || {
                note_meta(&text, &path)
            })
            .await?;
        for (target, reason) in warnings {
            summary.push_warning(ImportWarningCode::ContentTruncated, target, reason);
        }
        for name in meta.title.iter().chain(&meta.frontmatter.aliases) {
            index.named(name, &note.logical_path);
        }
        metas.insert(note.logical_path.clone(), meta);
    }
    Ok(metas)
}

/// The files the bodies show so far, the budget of the bodies, and when the reading of
/// the vault is to be done by.
struct Converted {
    deadline: Instant,
    placeholders: HashMap<String, String>,
    files: Vec<StagedFile>,
    budget: BodyBudget,
}

impl Converted {
    /// The body of a note: its Markdown without its front matter and without a first
    /// heading that is its title, its links by title written as the import reads them.
    #[expect(
        clippy::too_many_arguments,
        reason = "what one note's body is made with"
    )]
    async fn body_of(
        &mut self,
        bundle: &SafeBundle,
        source: &LogicalEntry<'_>,
        title: &str,
        index: &Arc<VaultIndex>,
        lookup: &Arc<AssetLookup>,
        limits: &BundleLimits,
        summary: &mut ImportSummary,
    ) -> Result<Option<fvoci_model::Body>, AppError> {
        let text = bundle
            .read_text_before(source.entry, limits.max_text_entry_bytes, self.deadline)
            .await?;
        let base_dir = source
            .logical_path
            .rsplit_once('/')
            .map_or("", |(dir, _)| dir)
            .to_owned();
        let title = title.to_owned();
        let rewrite_base = base_dir.clone();
        let index = Arc::clone(index);
        let markdown =
            run_blocking_before(self.deadline, limits, "vault link rewrite", move || {
                let (_, rest) = front_matter::split(&text);
                let rest = without_title_heading(rest, &title);
                links::rewrite(rest, &rewrite_base, &index)
            })
            .await?;
        let timeout = remaining_timeout(self.deadline, limits.parse_timeout)?;
        let (body, notices, placeholders, files) = tokio::time::timeout(
            timeout,
            convert_markdown_off_thread(
                markdown,
                base_dir,
                limits.max_markdown_depth,
                Arc::clone(lookup),
                std::mem::take(&mut self.placeholders),
                std::mem::take(&mut self.files),
            ),
        )
        .await
        .map_err(|_| parse_timeout_error(limits.parse_timeout))??;
        self.budget.charge(body.as_ref())?;
        self.placeholders = placeholders;
        self.files = files;
        for notice in notices {
            summary.push_warning(notice.code, &source.logical_path, notice.reason);
        }
        Ok(body)
    }
}

/// A note's text without a first heading that is its title, which a vault's export of
/// another tool writes above the body.
fn without_title_heading<'a>(text: &'a str, title: &str) -> &'a str {
    let trimmed = text.trim_start_matches(['\n', '\r']);
    let Some(line) = trimmed.lines().next() else {
        return text;
    };
    match line.strip_prefix("# ") {
        Some(heading) if heading.trim() == title.trim() => {
            trimmed[line.len()..].trim_start_matches(['\n', '\r'])
        }
        _ => text,
    }
}

/// The page of a planned note or folder, with what its front matter gives it.
fn page_block(
    page: &PlannedPage<'_>,
    wiki_id: &str,
    meta: NoteMeta,
    summary: &mut ImportSummary,
) -> Block {
    let mut fields = JsonMap::new();
    fields.insert(
        PAGE_ORDER_FIELD.to_owned(),
        Value::String(page.order.clone()),
    );
    if let Some(icon) = meta.icon.filter(|icon| icon.chars().count() <= 32) {
        fields.insert(PAGE_ICON_FIELD.to_owned(), Value::String(icon));
    }
    if let Some(value) = meta.frontmatter.to_field() {
        fields.insert(PAGE_FRONTMATTER_FIELD.to_owned(), value);
    }
    let title = meta.title.unwrap_or_else(|| page.title.clone());
    Block {
        id: page.id.clone(),
        container_id: wiki_id.to_owned(),
        parent_id: page.parent_id.clone(),
        block_type: BlockType::Page,
        title: truncate_title(&title, summary),
        fields,
        ..Block::default()
    }
}

/// What the front matter of the note at `path` gives its page; what it does not keep is
/// returned as `(target, reason)` truncation warnings.
fn note_meta(text: &str, path: &str) -> (NoteMeta, Vec<(String, String)>) {
    let mut meta = NoteMeta::default();
    let mut warnings = Vec::new();
    let Some(yaml) = front_matter::split(text).0 else {
        return (meta, warnings);
    };
    let parsed = front_matter::read(yaml);
    if parsed.truncated {
        warnings.push((
            path.to_owned(),
            "front matter truncated past the size or key limit".to_owned(),
        ));
    }
    let mut wanted = PageFrontmatter::default();
    for (key, value) in parsed.entries {
        let mut left_out = |why: &str| warnings.push((format!("{path}: {key}"), why.to_owned()));
        match (key.to_ascii_lowercase().as_str(), value) {
            ("title", Yaml::Plain(text) | Yaml::Quoted(text)) => {
                meta.title.get_or_insert(text);
            }
            ("icon", Yaml::Plain(text) | Yaml::Quoted(text)) => {
                meta.icon.get_or_insert(text);
            }
            ("aliases" | "alias", value) => wanted.aliases.extend(list_of(value)),
            ("tags" | "tag", value) => wanted.tags.extend(list_of(value)),
            ("created" | "updated" | "cssclasses" | "cssclass" | "publish", _)
            | (_, Yaml::Empty) => {}
            (_, Yaml::Plain(text)) => wanted.properties.push(property(&key, text)),
            (_, Yaml::Quoted(text)) => wanted.properties.push(PageProperty {
                key: key.clone(),
                kind: PropertyKind::Text,
                value: PropertyScalar::Text(text),
            }),
            (_, Yaml::List(_)) => left_out("a list of values is no property of a page"),
            (_, Yaml::Unread) => left_out("front matter this import does not read"),
        }
    }
    meta.frontmatter = kept_front_matter(wanted, path, &mut warnings);
    (meta, warnings)
}

/// The texts of a list, or of a scalar that names several, divided by commas.
fn list_of(value: Yaml) -> Vec<String> {
    match value {
        Yaml::List(items) => items,
        Yaml::Plain(text) | Yaml::Quoted(text) => text
            .split(',')
            .map(str::trim)
            .filter(|item| !item.is_empty())
            .map(str::to_owned)
            .collect(),
        Yaml::Empty | Yaml::Unread => Vec::new(),
    }
}

/// A property of the kind its value written plain is: `true` or `false`, a finite number,
/// a day, an `http`, `https` or `mailto` address ([`is_address`]), else a text.
fn property(key: &str, text: String) -> PageProperty {
    let (kind, value) = if let Ok(yes) = text.parse::<bool>() {
        (PropertyKind::Checkbox, PropertyScalar::Bool(yes))
    } else if let Some(number) = text.parse::<f64>().ok().filter(|number| number.is_finite()) {
        (PropertyKind::Number, PropertyScalar::Number(number))
    } else if text.parse::<DiaryDate>().is_ok() {
        (PropertyKind::Date, PropertyScalar::Text(text))
    } else {
        (PropertyKind::Text, PropertyScalar::Text(text))
    };
    let kind = match &value {
        PropertyScalar::Text(text) if kind == PropertyKind::Text && is_address(text) => {
            PropertyKind::Url
        }
        _ => kind,
    };
    PageProperty {
        key: key.to_owned(),
        kind,
        value,
    }
}

/// The front matter as a page keeps it: each name, tag and property that the page's
/// rules refuse is left out, and told of.
fn kept_front_matter(
    wanted: PageFrontmatter,
    path: &str,
    warnings: &mut Vec<(String, String)>,
) -> PageFrontmatter {
    let wanted = wanted.normalized();
    let mut kept = PageFrontmatter::default();
    let mut warn = |what: &str, why: &str| {
        warnings.push((
            format!("{path}: {what}"),
            format!("left out of the page's front matter: {why}"),
        ));
    };
    for alias in wanted.aliases {
        if kept.aliases.len() >= ALIASES_MAX {
            warn(&alias, "at most 20 other names");
            break;
        }
        match check_alias(&alias) {
            Ok(()) => kept.aliases.push(alias),
            Err(why) => warn(&alias, why),
        }
    }
    for tag in wanted.tags {
        if kept.tags.len() >= TAGS_MAX {
            warn(&tag, "at most 30 tags");
            break;
        }
        match check_tag(&tag) {
            Ok(()) => kept.tags.push(tag),
            Err(why) => warn(&tag, why),
        }
    }
    for property in wanted.properties {
        if kept.properties.len() >= PROPERTIES_MAX {
            warn(&property.key, "at most 40 properties");
            break;
        }
        match check_property(&property) {
            Ok(()) => kept.properties.push(property),
            Err((_, why)) => warn(&property.key, why),
        }
    }
    if let Err(refusal) = kept.check() {
        tracing::warn!(path, %refusal, "normalized front matter failed final check");
        return PageFrontmatter::default();
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn front_matter_gives_the_page_its_names_tags_and_typed_properties() {
        let text = concat!(
            "---\nTitle: \"Plan: Q3\"\nAliases: [Roadmap, roadmap]\nTags: \"#work/q3, idea\"\n",
            "due: 2026-12-08\ndone: true\nscore: 3\nsite: https://example.com\n",
            "note: \"42\"\ncssclasses: [wide]\nauthors: [a, b]\nbad key: [x\n",
            "created: 2026-01-01T00:00:00Z\n---\n# Plan: Q3\n\nBody\n",
        );
        let (meta, warnings) = note_meta(text, "Plan.md");
        assert_eq!(meta.title.as_deref(), Some("Plan: Q3"));
        assert_eq!(meta.frontmatter.aliases, ["Roadmap"]);
        assert_eq!(meta.frontmatter.tags, ["work/q3", "idea"]);
        let kinds: Vec<(&str, PropertyKind)> = meta
            .frontmatter
            .properties
            .iter()
            .map(|property| (property.key.as_str(), property.kind))
            .collect();
        assert_eq!(
            kinds,
            [
                ("due", PropertyKind::Date),
                ("done", PropertyKind::Checkbox),
                ("score", PropertyKind::Number),
                ("site", PropertyKind::Url),
                ("note", PropertyKind::Text),
            ]
        );
        assert_eq!(warnings.len(), 2);
        let rest = front_matter::split(text).1;
        assert_eq!(without_title_heading(rest, "Plan: Q3"), "Body\n");
    }
}
