/**
 * Trips in memory, answering as the server does (`api/trips.ts`): fetched with
 * the trip screen, the first time one is opened. Its notes are pages
 * (`trip-notes.ts`), their places read as the server reads them
 * (`logic/trip-places.ts`). The map service is the one of the organization in
 * memory (`World.tripGeo`): without a key it is none, the routes are estimated
 * offline, and there is no picture of a map. A workbook is not read here.
 */
import { parseLocationText } from '../../logic/trip-location.ts';
import { estimateRoute } from '../../logic/trip-places.ts';
import { encodePolyline, geodesicPoints } from '../../logic/trip-polyline.ts';
import { createBoard, type Container } from '../../logic/wire.ts';
import type { DownloadedFile } from '../backend-model.ts';
import type {
  NewTripNote,
  StaticMapAsk,
  TripDraft,
  TripExportFormat,
  TripGeoStatus,
  TripListName,
  TripLists,
  TripNoteComments,
  TripNotePatch,
  TripPlaceCandidate,
  Trips,
  TripSettingsUpdate,
  TripSnapshot,
  TripTransitMode,
} from '../trip-types.ts';

import { MemoryBodyVersions } from './body-versions.ts';
import { fileAsNew } from './categories.ts';
import { memberRole, memoryPermissionsOf } from './container-access.ts';
import { fail } from './refuse.ts';
import { copy, memberOf } from './shapes.ts';
import { checkWorkspace } from './spaces.ts';
import { exportText } from './trip-exports.ts';
import { MemoryTripNoteWrites, noteOf, notesOf, seedNotes } from './trip-notes.ts';
import { emptyTrip, newRow, patched, snapshotOf, type MemoryTripData } from './trip-rows.ts';
import type { World } from './world.ts';

const XLSX = 'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet';

function isUnrenamedTripTemplateFilename(name: string): boolean {
  return /^trip-template(?:\s*\(\d+\))?(?:\.xlsx)?$/i.test(name.trim());
}

export class MemoryTrips implements Trips {
  readonly #world: World;
  readonly #userId: string;
  readonly #gate: () => Promise<void>;
  readonly #notes: MemoryTripNoteWrites;
  readonly noteComments: TripNoteComments;
  readonly bodyVersions: MemoryBodyVersions;

  constructor(world: World, userId: string, gate: () => Promise<void>) {
    this.#world = world;
    this.#userId = userId;
    this.#gate = gate;
    this.#notes = new MemoryTripNoteWrites(world, userId);
    this.noteComments = this.#notes.comments(gate);
    this.bodyVersions = new MemoryBodyVersions(world, userId, gate, 'page', 'trip');
  }

  #personal(workspaceId: string): boolean {
    return [...this.#world.ownSpaces.values()].some((space) => space.id === workspaceId);
  }

  /** The trip, read: 404 for none or one the reader cannot see. */
  #read(workspaceId: string, tripId: string): { container: Container; trip: MemoryTripData } {
    checkWorkspace(this.#world, this.#userId, workspaceId);
    memberRole(this.#world, this.#userId, tripId, 'trip');
    const container = this.#world.containers.get(tripId);
    const trip = this.#world.trips.get(tripId);
    if (container?.workspaceId !== workspaceId || !trip) fail(404, 'no such trip');
    return { container, trip };
  }

  /** The trip, to be changed: 403 for a reader who only reads it. */
  #write(workspaceId: string, tripId: string): MemoryTripData {
    const { trip } = this.#read(workspaceId, tripId);
    const role = memberRole(this.#world, this.#userId, tripId, 'trip');
    if (role !== 'admin' && role !== 'editor') fail(403, 'access denied to trip');
    return trip;
  }

  /** Tells the trip's readers that a part of it changed, as `tripChanged` does. */
  #told(tripId: string, area: string): void {
    this.#world.tellContainer(tripId, { kind: 'trip', containerId: tripId, area });
  }

  #geoStatus(settings: MemoryTripData['settings']): TripGeoStatus {
    const geo = this.#world.tripGeo;
    const usable = geo.enabled && geo.hasKey;
    return {
      effectiveSource: geo.hasKey ? 'org' : 'none',
      externalGeoAllowed: settings.allowExternalGeo && usable,
      operatorKeyAvailable: false,
    };
  }

  #geoAllowed(workspaceId: string, tripId: string): void {
    const { trip } = this.#read(workspaceId, tripId);
    const geo = this.#world.tripGeo;
    if (!geo.hasKey) fail(503, 'no map service is set up', { reason: 'geo_not_configured' });
    if (!trip.settings.allowExternalGeo || !geo.enabled) {
      fail(403, 'the trip keeps its places to itself', { reason: 'external_geo_disabled' });
    }
  }

  async createTrip(workspaceId: string, draft: TripDraft): Promise<Container> {
    await this.#gate();
    checkWorkspace(this.#world, this.#userId, workspaceId);
    const now = this.#world.now();
    const trip: Container = {
      ...createBoard(),
      id: this.#world.newId(),
      workspaceId,
      kind: 'trip',
      createdBy: this.#userId,
      modifiedBy: this.#userId,
      visibility: this.#personal(workspaceId) ? 'private' : draft.visibility,
      minimumRole: 'editor',
      title: draft.title,
      description: '',
      icon: draft.icon ?? '',
      cardProperties: [],
      createdAt: now,
      updatedAt: now,
    };
    this.#world.containers.set(trip.id, trip);
    this.#world.members.set(trip.id, [memberOf(trip.id, this.#userId, 'admin')]);
    const dates = { startDate: draft.startDate, endDate: draft.endDate };
    this.#world.trips.set(trip.id, emptyTrip(trip.id, now, this.#personal(workspaceId), dates));
    seedNotes(this.#world, trip.id, this.#userId, dates);
    this.#world.tellContainer(trip.id, { kind: 'container', container: copy(trip) });
    this.#world.tellUsers([this.#userId], { kind: 'container', container: copy(trip) });
    fileAsNew(this.#world, this.#userId, trip);
    return copy(trip);
  }

  async importXlsx(workspaceId: string, file: File, title: string) {
    const trimmed = title.trim();
    const name =
      trimmed ||
      (isUnrenamedTripTemplateFilename(file.name) ? '' : file.name.replace(/\.xlsx$/i, '').trim());
    const container = await this.createTrip(workspaceId, { title: name, visibility: 'open' });
    const counts = {
      notes: notesOf(this.#world, container.id).length,
      lines: 0,
      travelers: 0,
      expenses: 0,
    };
    return { container, counts, warnings: ['workbook_not_read_in_memory'] };
  }

  async replaceXlsx(workspaceId: string, tripId: string, _file: File) {
    await this.#gate();
    this.#write(workspaceId, tripId);
    const { container } = this.#read(workspaceId, tripId);
    const counts = {
      notes: notesOf(this.#world, tripId).length,
      lines: 0,
      travelers: 0,
      expenses: 0,
    };
    return { container: copy(container), counts, warnings: ['workbook_not_read_in_memory'] };
  }

  async templateXlsx(): Promise<DownloadedFile> {
    await this.#gate();
    return { bytes: new Blob([], { type: XLSX }), name: 'trip-template.xlsx' };
  }

  async snapshot(workspaceId: string, tripId: string): Promise<TripSnapshot> {
    await this.#gate();
    const { container, trip } = this.#read(workspaceId, tripId);
    const { joinPermissions, joinRole, ...permissions } = memoryPermissionsOf(
      this.#world,
      this.#userId,
      tripId,
    );
    return {
      ...snapshotOf(container, trip, notesOf(this.#world, tripId), this.#geoStatus(trip.settings)),
      permissions,
      ...(joinPermissions === undefined ? {} : { joinPermissions }),
      ...(joinRole === undefined ? {} : { joinRole }),
    };
  }

  async putSettings(workspaceId: string, tripId: string, update: TripSettingsUpdate) {
    await this.#gate();
    const trip = this.#write(workspaceId, tripId);
    const { homeCurrency, budgetHomeMinor } = trip.settings;
    if (
      typeof update.homeCurrency === 'string' &&
      update.homeCurrency.trim().toUpperCase() !== homeCurrency.toUpperCase() &&
      typeof budgetHomeMinor === 'number' &&
      update.budgetHomeMinor === undefined
    ) {
      // The budget is minor units of the home currency: a new one says it in it, or none.
      fail(
        400,
        'budgetHomeMinor must be given in the new homeCurrency, or null, when homeCurrency changes on a trip with a budget',
        { field: 'budgetHomeMinor', reason: 'required' },
      );
    }
    trip.settings = { ...patched(trip.settings, update), updatedAt: this.#world.now() };
    this.#told(tripId, 'settings');
    return structuredClone(trip.settings);
  }

  #rows<L extends TripListName>(trip: MemoryTripData, list: L): TripLists[L]['row'][] {
    return trip[list];
  }

  async add<L extends TripListName>(
    workspaceId: string,
    tripId: string,
    list: L,
    draft: TripLists[L]['draft'],
  ): Promise<TripLists[L]['row']> {
    await this.#gate();
    const trip = this.#write(workspaceId, tripId);
    const rows = this.#rows(trip, list);
    const ids = { id: this.#world.newId(), containerId: tripId, now: this.#world.now() };
    const row = newRow(list, draft, rows, ids);
    rows.push(row);
    this.#told(tripId, list);
    return structuredClone(row);
  }

  async patch<L extends TripListName>(
    workspaceId: string,
    tripId: string,
    list: L,
    id: string,
    patch: TripLists[L]['patch'],
  ): Promise<TripLists[L]['row']> {
    await this.#gate();
    const rows = this.#rows(this.#write(workspaceId, tripId), list);
    const at = rows.findIndex((row) => row.id === id);
    const row = rows[at];
    if (!row) fail(404, `no such row of ${list}`);
    const next = { ...patched(row, patch), updatedAt: this.#world.now() };
    rows[at] = next;
    this.#told(tripId, list);
    return structuredClone(next);
  }

  async remove(workspaceId: string, tripId: string, list: TripListName, id: string) {
    await this.#gate();
    const rows = this.#rows(this.#write(workspaceId, tripId), list);
    const at = rows.findIndex((row) => row.id === id);
    if (at === -1) fail(404, `no such row of ${list}`);
    rows.splice(at, 1);
    this.#told(tripId, list);
  }

  async note(workspaceId: string, tripId: string, noteId: string) {
    await this.#gate();
    this.#read(workspaceId, tripId);
    return noteOf(this.#notes.page(tripId, noteId));
  }

  async addNote(workspaceId: string, tripId: string, draft: NewTripNote) {
    await this.#gate();
    this.#write(workspaceId, tripId);
    const note = this.#notes.add(tripId, draft);
    this.#told(tripId, 'notes');
    return note;
  }

  async patchNote(workspaceId: string, tripId: string, noteId: string, patch: TripNotePatch) {
    await this.#gate();
    this.#write(workspaceId, tripId);
    const note = this.#notes.patch(tripId, noteId, patch);
    this.#told(tripId, 'notes');
    return note;
  }

  async removeNote(workspaceId: string, tripId: string, noteId: string) {
    await this.#gate();
    this.#write(workspaceId, tripId);
    this.#notes.remove(tripId, noteId);
    this.#told(tripId, 'notes');
  }

  async exportFile(
    workspaceId: string,
    tripId: string,
    format: TripExportFormat,
  ): Promise<DownloadedFile> {
    const read = await this.snapshot(workspaceId, tripId);
    const name = `${read.container.title || 'trip'}.${format}`;
    if (format === 'xlsx') return { bytes: new Blob([], { type: XLSX }), name };
    const type = {
      gpx: 'application/gpx+xml',
      geojson: 'application/geo+json',
      ics: 'text/calendar',
    }[format];
    return { bytes: new Blob([exportText(read, format)], { type }), name };
  }

  async searchPlaces(
    workspaceId: string,
    tripId: string,
    query: string,
  ): Promise<TripPlaceCandidate[]> {
    await this.#gate();
    this.#geoAllowed(workspaceId, tripId);
    const text = query.trim();
    if (!text) return [];
    // Made-up places near a made-up centre, the same for the same words.
    let seed = 0;
    for (const char of text) seed = (seed * 31 + (char.codePointAt(0) ?? 0)) % 10_007;
    return [0, 1, 2].map((i) => ({
      googlePlaceId: `memory-place-${seed}-${i}`,
      title: i === 0 ? text : `${text} ${i + 1}`,
      formattedAddress: `${text} · ${i + 1}`,
      lat: 37.5 + ((seed + i * 97) % 200) / 1000,
      lng: 127 + ((seed * 7 + i * 53) % 200) / 1000,
      countryCode: 'KR',
      ianaTz: 'Asia/Seoul',
      openHours: '09:00-18:00',
    }));
  }

  async computeRoute(
    workspaceId: string,
    tripId: string,
    origin: { lat: number; lng: number },
    destination: { lat: number; lng: number },
    transitMode: TripTransitMode,
  ) {
    await this.#gate();
    const { trip } = this.#read(workspaceId, tripId);
    const estimate = estimateRoute(origin, destination, transitMode);
    if (!this.#geoStatus(trip.settings).externalGeoAllowed) return estimate;
    return {
      ...estimate,
      source: 'google_routes' as const,
      routePolyline: encodePolyline(geodesicPoints(origin, destination, 12)),
    };
  }

  async parseLocation(_workspaceId: string, _tripId: string, text: string) {
    await this.#gate();
    const found = parseLocationText(text);
    if (!found) fail(400, 'no place in the text', { field: 'text' });
    return found;
  }

  async staticMap(workspaceId: string, tripId: string, _ask: StaticMapAsk): Promise<Blob> {
    await this.#gate();
    this.#geoAllowed(workspaceId, tripId);
    return fail(503, 'the map service did not answer', { reason: 'geo_unavailable' });
  }
}
