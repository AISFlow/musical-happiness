//! The courses in the member's own download: `course.json` holds the course's outline
//! and shared schedule as the contract has them (`getUnitTree`, `getCourseSchedule`),
//! and each live unit's body is a Markdown file, in `units/` at the top of the course or
//! in `chapters/{chapter}/` below its chapter. The member's own progress, reviews and
//! FSRS cards are in `study/` already, and not written twice.

use std::collections::HashMap;
use std::sync::Arc;

use fvoci_model::{
    Block, BlockType, Container, ContainerKind, CourseSchedule, PAGE_ORDER_FIELD,
    UNIT_AMOUNT_FIELD, UNIT_AMOUNT_UNIT_FIELD, UNIT_SCHEDULED_DATE_FIELD, UnitKind, UnitNode,
};
use serde::Serialize;

use super::json::{to_json, write_item};
use super::markdown::{FrontMatter, field_lines, quoted};
use super::pages::BlockPages;
use super::support::UniqueNames;
use crate::app::App;
use crate::app::body_markdown::{ExportPlaces, MarkdownReader};
use crate::app::export::ArchiveWriter;
use crate::error::AppError;

/// What the download counts of one course.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct CourseCount {
    pub(super) chapters: u64,
    pub(super) units: u64,
}

/// The course at the head of its `course.json`.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct CourseHead<'a> {
    id: &'a str,
    title: &'a str,
    kind: ContainerKind,
    /// The course's shared schedule, if it keeps one.
    schedule: Option<&'a CourseSchedule>,
}

/// The front matter of the unit `unit` past its title and times.
fn unit_front(unit: &Block) -> FrontMatter {
    let mut front = vec![("id", quoted(&unit.id))];
    front.extend(field_lines(
        unit,
        &[
            ("order", PAGE_ORDER_FIELD),
            ("amount", UNIT_AMOUNT_FIELD),
            ("amountUnit", UNIT_AMOUNT_UNIT_FIELD),
            ("scheduledDate", UNIT_SCHEDULED_DATE_FIELD),
        ],
    ));
    front
}

/// Writes `course.json`: the course, its schedule, and its outline (`outline`) a node a
/// line, as the outline lists them.
async fn write_course_json(
    writer: &mut ArchiveWriter,
    path: &str,
    head: &CourseHead<'_>,
    outline: &[UnitNode],
) -> Result<(), AppError> {
    writer.start_entry(path).await?;
    writer.write(b"{\"course\":").await?;
    writer.write(&to_json(head, "course")?).await?;
    writer.write(b",\"outline\":[").await?;
    let mut written = 0;
    for node in outline {
        write_item(writer, &mut written, node, "unit").await?;
    }
    writer.write(b"]}\n").await
}

impl App {
    /// Writes the course `container` into the folder `dir`: its `course.json`, then each
    /// live unit's Markdown a page at a time. The outline it holds whole has no bodies
    /// and is bounded by the limits of a course (2,000 units and 200 chapters).
    pub(super) async fn archive_course(
        &self,
        writer: &mut ArchiveWriter,
        reader: MarkdownReader<'_>,
        container: &Container,
        dir: &str,
    ) -> Result<CourseCount, AppError> {
        self.write_container_bodies(&container.id).await?;
        let outline = self.store().get_unit_tree(&container.id).await?;
        let schedule = self.store().get_course_schedule(&container.id).await?;
        let head = CourseHead {
            id: &container.id,
            title: &container.title,
            kind: container.kind,
            schedule: schedule.as_ref(),
        };
        write_course_json(writer, &format!("{dir}/course.json"), &head, &outline).await?;
        let mut count = CourseCount::default();
        let mut folders = UniqueNames::default();
        let mut chapters: HashMap<&str, (String, UniqueNames)> = HashMap::new();
        for chapter in outline.iter().filter(|node| node.kind == UnitKind::Chapter) {
            let folder = folders.claim(&chapter.title, "chapter");
            chapters.insert(&chapter.id, (folder, UniqueNames::default()));
            count.chapters += 1;
        }
        let places = Arc::new(ExportPlaces::default());
        let mut top = UniqueNames::default();
        let mut pages = BlockPages::new(&container.id, BlockType::Unit);
        while let Some(page) = pages.next(self).await? {
            for unit in &page {
                let (folder, names) = match chapters.get_mut(unit.parent_id.as_str()) {
                    Some((chapter, names)) => (format!("{dir}/chapters/{chapter}"), names),
                    None => (format!("{dir}/units"), &mut top),
                };
                let name = names.claim(&unit.title, "unit");
                let text = self
                    .render_block_markdown(reader, &container.id, unit, &places, &unit_front(unit))
                    .await?;
                writer.start_entry(&format!("{folder}/{name}.md")).await?;
                writer.write(text.as_bytes()).await?;
                count.units += 1;
            }
        }
        Ok(count)
    }
}
