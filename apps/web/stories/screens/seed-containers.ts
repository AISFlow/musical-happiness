/**
 * Orchestrates deterministic seeding for shared workspace containers:
 * Wiki (`wiki-handbook`), Course (`course-rust`), Journal (`journal-log`),
 * and offline-only Trips (`trip-jeju`, `trip-empty`).
 */
import { createBoard, type Container } from '$lib/logic/wire.ts';
import { memberOf } from '$lib/state/memory/backend.ts';
import { seedNotes } from '$lib/state/memory/trip-notes.ts';
import { emptyTrip } from '$lib/state/memory/trip-rows.ts';
import type { World } from '$lib/state/memory/world.ts';

import { STORY_NOW } from '../fixtures.ts';
import {
  bi,
  STORY_READER_ID,
  STORY_TEAM_WS_ID,
  STORY_TRIP_EMPTY_ID,
  type StoryLocaleCode,
} from './ids.ts';
import { seedRustCourse } from './seed-course.ts';
import { seedTeamJournal } from './seed-journal.ts';
import { seedJejuTrip } from './seed-trip.ts';
import { seedHandbookWiki } from './seed-wiki.ts';

const HOUR = 3_600_000;

function seedEmptyTrip(world: World, locale: StoryLocaleCode): void {
  const trip: Container = {
    ...createBoard(),
    id: STORY_TRIP_EMPTY_ID,
    workspaceId: STORY_TEAM_WS_ID,
    kind: 'trip',
    createdBy: STORY_READER_ID,
    modifiedBy: STORY_READER_ID,
    visibility: 'open',
    minimumRole: 'editor',
    title: bi(locale, 'Autumn Kyoto Plan', '가을 교토 일정'),
    description: '',
    icon: '✈️',
    showDescription: false,
    cardProperties: [],
    createdAt: STORY_NOW - HOUR,
    updatedAt: STORY_NOW - HOUR,
  };
  world.containers.set(trip.id, trip);
  world.members.set(trip.id, [memberOf(trip.id, STORY_READER_ID, 'admin')]);
  // Keep allowExternalGeo disabled so zero external map fetches fire in Storybook.
  const data = emptyTrip(trip.id, STORY_NOW - HOUR, false, {});
  data.settings.allowExternalGeo = false;
  world.trips.set(trip.id, data);
  seedNotes(world, trip.id, STORY_READER_ID, {});
}

export function seedTeamContainers(world: World, locale: StoryLocaleCode): void {
  seedHandbookWiki(world, locale);
  seedRustCourse(world, locale);
  seedTeamJournal(world, locale);
  seedJejuTrip(world, locale);
  seedEmptyTrip(world, locale);
}
