//! The courses in the member's own download: `course.json` holds the outline of the
//! chapters and units they wrote as the contract has it (`getUnitTree`), with the
//! course's title while they read it, and the shared schedule (`getCourseSchedule`) of
//! a course they made and read; each live unit they wrote is a Markdown file, in
//! `units/` at the top of the course or in `chapters/{chapter}/` below a chapter they
//! wrote. The outline is made of the rows the Markdown is made of: a unit is in both or
//! in neither. What another member wrote of a course is in neither. The member's own
//! progress, reviews, attendance, scores, unit notes and FSRS cards are in `study/`,
//! and not written twice.

use std::collections::HashMap;

use fvoci_model::{
    Block, BlockType, ContainerKind, CourseSchedule, PAGE_ORDER_FIELD, UNIT_AMOUNT_FIELD,
    UNIT_AMOUNT_UNIT_FIELD, UNIT_SCHEDULED_DATE_FIELD, UnitNode, sort_units,
};
use fvoci_store::personal_export::ExportedContainer;
use serde::Serialize;

use super::Space;
use super::frame::Frame;
use super::json::{to_json, write_item};
use super::markdown::{FrontMatter, MarkdownFile, MarkdownFolder, field_lines, quoted};
use super::pages::{BlockPages, Written};
use super::support::UniqueNames;
use crate::app::App;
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
    /// Its title, while the member reads the course.
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<&'a str>,
    kind: ContainerKind,
    /// The course's shared schedule, if it keeps one and the member made the course and
    /// reads it.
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
    /// Writes the course `container` (of the workspace `space`) into the folder `dir`:
    /// the Markdown of each live unit the member wrote a page at a time, in
    /// `chapters/{chapter}/` below a chapter they wrote or in `units/`, then
    /// `course.json` with the course's title while `frame` shows it, at the start and
    /// after the units alike, its schedule if they made it too, and the outline made of
    /// the very rows the Markdown is made of (the chapters they wrote, read first, and
    /// their units), so that the two never tell of different units. The outline has no bodies, is held whole, and is bounded
    /// by the limits of a course (2,000 units and 200 chapters). Its units written so
    /// far and no `course.json` if it stops being held while it is written.
    pub(super) async fn archive_course(
        &self,
        writer: &mut ArchiveWriter,
        space: Space<'_>,
        (container, frame): (&ExportedContainer, &mut Frame),
        dir: &str,
    ) -> Result<Written<CourseCount>, AppError> {
        let made = container.created_by.as_deref() == Some(space.run.user_id());
        let schedule = if *frame == Frame::Shown && made {
            self.store().get_course_schedule(&container.id).await?
        } else {
            None
        };
        let mut outline = Vec::new();
        let mut pages = BlockPages::new(space, &container.id, BlockType::Chapter, &mut *frame);
        while let Some(page) = pages.next(self).await? {
            outline.extend(page.into_iter().map(UnitNode::from));
        }
        if pages.stopped() {
            return Ok(pages.written(CourseCount::default()));
        }
        sort_units(&mut outline);
        let mut count = CourseCount::default();
        let mut names = UniqueNames::default();
        let mut chapters: HashMap<String, MarkdownFolder> = HashMap::new();
        for chapter in &outline {
            let name = names.claim(&chapter.title, "chapter");
            let folder = MarkdownFolder::new(format!("{dir}/chapters/{name}"), "unit");
            chapters.insert(chapter.id.clone(), folder);
            count.chapters += 1;
        }
        let mut top = MarkdownFolder::new(format!("{dir}/units"), "unit");
        let mut pages = BlockPages::new(space, &container.id, BlockType::Unit, frame);
        while let Some(page) = pages.next(self).await? {
            for unit in page {
                let folder = chapters
                    .get_mut(unit.parent_id.as_str())
                    .unwrap_or(&mut top);
                let file = MarkdownFile {
                    stem: unit.title.clone(),
                    front: unit_front(&unit),
                };
                folder
                    .write(self, writer, space, &container.id, &unit, file)
                    .await?;
                let mut node = UnitNode::from(unit);
                // Below a chapter another member wrote, or made after the chapters were
                // read: at the top of the course, in the outline as in the Markdown.
                if !chapters.contains_key(&node.parent_id) {
                    node.parent_id.clear();
                }
                outline.push(node);
                count.units += 1;
            }
        }
        if pages.stopped() {
            return Ok(pages.written(count));
        }
        // Its title and schedule were read while the member held its frame, and are
        // written only if they still do.
        let frame = match pages.frame() {
            Frame::Shown => match pages.frame_now(self).await? {
                Some(now) => now,
                None => return Ok(pages.written(count)),
            },
            Frame::Withheld => Frame::Withheld,
        };
        sort_units(&mut outline);
        let head = CourseHead {
            id: &container.id,
            title: frame.shows(container.title.as_str()),
            kind: container.kind,
            schedule: schedule.as_ref().filter(|_| frame == Frame::Shown),
        };
        write_course_json(writer, &format!("{dir}/course.json"), &head, &outline).await?;
        Ok(pages.written(count))
    }
}
