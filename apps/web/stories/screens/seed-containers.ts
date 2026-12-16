/**
 * Orchestrates deterministic seeding for shared workspace containers:
 * Wiki (`wiki-handbook`), Course (`course-rust`), Journal (`journal-log`),
 * and offline-only Trip (`trip-jeju`).
 */
import type { World } from '$lib/state/memory/world.ts';

import type { StoryLocaleCode } from './ids.ts';
import { seedRustCourse } from './seed-course.ts';
import { seedJejuTrip, seedTeamJournal } from './seed-journal-trip.ts';
import { seedHandbookWiki } from './seed-wiki.ts';

export function seedTeamContainers(world: World, locale: StoryLocaleCode): void {
  seedHandbookWiki(world, locale);
  seedRustCourse(world, locale);
  seedTeamJournal(world, locale);
  seedJejuTrip(world, locale);
}
