//! The shapes of the JSON of a Todoist, `TickTick` or Microsoft To Do export, as
//! [`read_counted`](super::tasks_wire::read_counted) reads them: every key an export may
//! write a value under, of a lenient type, and its arrays of tasks counted.

use std::fmt;

use serde::Deserialize;
use serde::de::{self, Deserializer, SeqAccess, Visitor};

use super::tasks::{MAX_NOTES, MAX_TASKS};
use super::tasks_recurrence::MsTodoRecurrence;
use super::tasks_wire::{
    CheckItems, Kept, Loose, Shape, Tasks, first_text, read_past_map, read_past_others,
};

/// An export's tags: an array of names (or of objects with a name), or one text of them.
#[derive(Debug, Default)]
pub(super) enum TagList {
    #[default]
    Absent,
    Names(Vec<String>),
    Text(String),
}

/// The tags of one task that are kept, as `tags_of` always kept: the rest are read past.
const TAGS_PER_TASK: usize = 32;

impl<'de> Deserialize<'de> for TagList {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(TagListVisitor)
    }
}

struct TagListVisitor;

impl<'de> Visitor<'de> for TagListVisitor {
    type Value = TagList;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("tags")
    }

    fn visit_str<E: de::Error>(self, value: &str) -> Result<TagList, E> {
        Ok(TagList::Text(value.to_owned()))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<TagList, A::Error> {
        let mut names: Vec<String> = Vec::new();
        while let Some(tag) = seq.next_element::<Shape<NamedTag>>()? {
            let name = tag.text().or_else(|| {
                tag.object()
                    .and_then(|named| first_text(&[&named.name, &named.title, &named.label]))
            });
            let Some(clean) = name
                .map(|name| name.trim_start_matches(['#', '@']).trim())
                .filter(|name| !name.is_empty())
            else {
                continue;
            };
            if names.len() < TAGS_PER_TASK
                && !names.iter().any(|kept| kept.eq_ignore_ascii_case(clean))
            {
                names.push(clean.to_owned());
            }
        }
        Ok(TagList::Names(names))
    }

    read_past_others!();
    read_past_map!();
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct NamedTag {
    name: Loose,
    title: Loose,
    label: Loose,
}

/// One project, section, list or column of an export: its id and its name.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(super) struct Named {
    pub(super) id: Loose,
    pub(super) name: Loose,
    pub(super) title: Loose,
}

/// Projects, sections, lists or columns of an export that are kept: as many as the tasks
/// it may hold.
const MAX_NAMED: usize = MAX_TASKS;

/// Names kept of an export's projects, sections, lists or columns.
pub(super) type Names = Kept<Named, MAX_NAMED>;

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(super) struct TodoistExport {
    pub(super) project_name: Loose,
    pub(super) name: Loose,
    pub(super) title: Loose,
    pub(super) projects: Names,
    pub(super) sections: Names,
    pub(super) notes: Option<Kept<TodoistNote, MAX_NOTES>>,
    pub(super) comments: Kept<TodoistNote, MAX_NOTES>,
    pub(super) items: Option<Tasks<TodoistItem>>,
    pub(super) tasks: Option<Tasks<TodoistItem>>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(super) struct TodoistNote {
    pub(super) item_id: Loose,
    pub(super) task_id: Loose,
    #[serde(rename = "taskId")]
    pub(super) task_id_camel: Loose,
    pub(super) content: Loose,
    pub(super) text: Loose,
    pub(super) body: Loose,
    pub(super) posted_uid: Loose,
    pub(super) author: Loose,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(super) struct TodoistItem {
    pub(super) content: Loose,
    pub(super) title: Loose,
    pub(super) name: Loose,
    pub(super) id: Loose,
    pub(super) parent_id: Loose,
    #[serde(rename = "parentId")]
    pub(super) parent_id_camel: Loose,
    pub(super) section_name: Loose,
    pub(super) section: Loose,
    pub(super) project_name: Loose,
    pub(super) column: Loose,
    pub(super) section_id: Loose,
    #[serde(rename = "sectionId")]
    pub(super) section_id_camel: Loose,
    pub(super) project_id: Loose,
    #[serde(rename = "projectId")]
    pub(super) project_id_camel: Loose,
    pub(super) due: Shape<TodoistDue>,
    pub(super) due_date: Loose,
    #[serde(rename = "dueDate")]
    pub(super) due_date_camel: Loose,
    pub(super) date: Loose,
    pub(super) recurrence: Loose,
    pub(super) repeat: Loose,
    pub(super) priority: Loose,
    pub(super) checked: Loose,
    pub(super) is_completed: Loose,
    pub(super) completed: Loose,
    pub(super) description: Loose,
    pub(super) notes: Loose,
    pub(super) labels: TagList,
    pub(super) tags: TagList,
    pub(super) subtasks: Tasks<TodoistItem>,
    pub(super) children: Tasks<TodoistItem>,
    pub(super) items: Tasks<TodoistItem>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(super) struct TodoistDue {
    pub(super) datetime: Loose,
    pub(super) date: Loose,
    pub(super) timezone: Loose,
    pub(super) recurrence: Loose,
    pub(super) string: Loose,
    pub(super) is_recurring: Loose,
    #[serde(rename = "isRecurring")]
    pub(super) is_recurring_camel: Loose,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(super) struct TickTickExport {
    pub(super) name: Loose,
    pub(super) title: Loose,
    pub(super) projects: Names,
    pub(super) lists: Names,
    #[serde(rename = "projectProfiles")]
    pub(super) project_profiles: Names,
    pub(super) columns: Names,
    pub(super) tasks: Option<Tasks<TickTickTask>>,
    pub(super) items: Option<Tasks<TickTickTask>>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct TickTickTask {
    pub(super) title: Loose,
    pub(super) content: Loose,
    pub(super) name: Loose,
    pub(super) status: Loose,
    pub(super) deleted: Loose,
    pub(super) is_deleted: Loose,
    pub(super) id: Loose,
    pub(super) task_id: Loose,
    pub(super) column_name: Loose,
    pub(super) list_name: Loose,
    pub(super) project_name: Loose,
    pub(super) column_id: Loose,
    pub(super) project_id: Loose,
    pub(super) list_id: Loose,
    pub(super) priority: Loose,
    pub(super) time_zone: Loose,
    #[serde(rename = "timezone")]
    pub(super) timezone_lower: Loose,
    pub(super) is_all_day: Loose,
    pub(super) all_day: Loose,
    pub(super) start_date: Loose,
    pub(super) due_date: Loose,
    pub(super) date: Loose,
    pub(super) repeat_flag: Loose,
    pub(super) repeat: Loose,
    pub(super) recurrence: Loose,
    pub(super) items: CheckItems<TickTickCheckItem>,
    pub(super) parent_id: Loose,
    #[serde(rename = "parent_id")]
    pub(super) parent_id_snake: Loose,
    pub(super) desc: Loose,
    pub(super) notes: Loose,
    pub(super) completed: Loose,
    pub(super) tags: TagList,
    pub(super) labels: TagList,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(super) struct TickTickCheckItem {
    pub(super) title: Loose,
    pub(super) content: Loose,
    pub(super) status: Loose,
    pub(super) completed: Loose,
    pub(super) checked: Loose,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct MsTodoExport {
    pub(super) lists: Option<Kept<MsTodoList, MAX_NAMED>>,
    pub(super) task_lists: Option<Kept<MsTodoList, MAX_NAMED>>,
    pub(super) display_name: Loose,
    pub(super) name: Loose,
    pub(super) title: Loose,
    pub(super) value: Option<Tasks<MsTodoTask>>,
    pub(super) tasks: Option<Tasks<MsTodoTask>>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct MsTodoList {
    pub(super) display_name: Loose,
    pub(super) name: Loose,
    pub(super) title: Loose,
    pub(super) tasks: Option<Tasks<MsTodoTask>>,
    pub(super) items: Tasks<MsTodoTask>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct MsTodoTask {
    pub(super) title: Loose,
    pub(super) subject: Loose,
    pub(super) display_name: Loose,
    pub(super) name: Loose,
    pub(super) id: Loose,
    pub(super) task_id: Loose,
    pub(super) list_name: Loose,
    pub(super) list: Loose,
    pub(super) folder: Loose,
    pub(super) body: Shape<MsTodoBody>,
    pub(super) notes: Loose,
    pub(super) description: Loose,
    pub(super) due_date_time: Shape<MsTodoDateTime>,
    pub(super) due_date: Loose,
    pub(super) due: Loose,
    pub(super) start_date_time: Shape<MsTodoDateTime>,
    pub(super) recurrence: Shape<MsTodoRecurrence>,
    pub(super) status: Loose,
    pub(super) is_checked: Loose,
    pub(super) completed: Loose,
    pub(super) importance: Loose,
    pub(super) priority: Loose,
    pub(super) parent_id: Loose,
    #[serde(rename = "parent_id")]
    pub(super) parent_id_snake: Loose,
    pub(super) categories: TagList,
    pub(super) tags: TagList,
    pub(super) checklist_items: Tasks<MsTodoTask>,
    pub(super) steps: Tasks<MsTodoTask>,
    pub(super) subtasks: Tasks<MsTodoTask>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(super) struct MsTodoBody {
    pub(super) content: Loose,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct MsTodoDateTime {
    pub(super) date_time: Loose,
    pub(super) time_zone: Loose,
}
