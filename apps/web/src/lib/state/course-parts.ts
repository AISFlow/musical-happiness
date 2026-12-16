/** Making a course in the workspace shown, in the sidebar at once. */
import type { Container } from '../logic/wire.ts';

import type { CourseDraft } from './course-types.ts';
import type { Workspace } from './workspace.svelte.ts';

export async function createCourse(
  workspace: Workspace,
  draft: CourseDraft,
  into: Workspace['info'] = workspace.info,
): Promise<Container | undefined> {
  const courses = workspace.backend.course;
  if (!courses || !into) return undefined;
  try {
    const made = await courses.createCourse(into.id, draft);
    if (workspace.info?.id === into.id) workspace.receiveContainer(made);
    return made;
  } catch (error) {
    workspace.report('save', error);
    return undefined;
  }
}
