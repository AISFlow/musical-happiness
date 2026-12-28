/**
 * A trip on the server: the operations under `/w/{workspaceId}/trips` of the
 * contract (`getTrip`, its notes with their comments and versions, travelers and
 * expenses, `putTripSettings`, the exports, the workbook, and the geo proxy).
 * Fetched as its own chunk the first time a trip is opened (`ServerRequests.trips`).
 *
 * The records are passed through as the contract has them; the assignments
 * typed both ways below keep `logic/trip-wire.ts` from drifting from it.
 */
import { clampStaticMapSize } from '../logic/trip-map.ts';
import type { DownloadedFile } from '../state/backend-model.ts';
import type { Offline } from '../state/offline.svelte.ts';
import type {
  TripDraft,
  TripListName,
  TripLists,
  TripNoteComments,
  TripNoteDetail,
  TripSnapshot,
  Trips,
} from '../state/trip-types.ts';
import { BlockTurns } from '../state/write.ts';

import { ServerNoteVersions } from './body-versions.ts';
import { bodyOf, containerOf, type Schemas } from './convert.ts';
import { downloadWithProgress } from './download.ts';
import type { Http, RequestOptions } from './http.ts';
import { ServerItemComments } from './item-comments.ts';
import { underWorkspace, type WorkspacePath } from './requests.ts';
import { fileForm } from './upload-name.ts';

/** Fails to compile where the web's record and the contract's differ. */
type Same<A, B> = [A] extends [B] ? ([B] extends [A] ? true : false) : false;
type All<T extends readonly true[]> = T;
export type TripTypesAgree = All<
  [
    Same<TripLists['travelers']['row'], Schemas['TripTraveler']>,
    Same<TripLists['expenses']['row'], Schemas['TripExpense']>,
    Same<TripLists['expenses']['draft'], Schemas['NewTripExpense']>,
    Same<Omit<TripSnapshot, 'container'>, Omit<Schemas['TripSnapshot'], 'container'>>,
    Same<Parameters<Trips['addNote']>[2], Schemas['NewTripNote']>,
    Same<Parameters<Trips['patchNote']>[3], Schemas['TripNotePatch']>,
  ]
>;

const LIST_PATHS = {
  travelers: ['/trips/{tripId}/travelers', '/trips/{tripId}/travelers/{travelerId}', 'travelerId'],
  expenses: ['/trips/{tripId}/expenses', '/trips/{tripId}/expenses/{expenseId}', 'expenseId'],
} as const satisfies Record<TripListName, readonly [string, string, string]>;

const EXPORT_PATHS = {
  gpx: '/trips/{tripId}/export.gpx',
  geojson: '/trips/{tripId}/export.geojson',
  ics: '/trips/{tripId}/export.ics',
  xlsx: '/trips/{tripId}/export.xlsx',
} as const satisfies Record<string, WorkspacePath>;

export function noteDetailOf(note: Schemas['TripNote']): TripNoteDetail {
  return { ...note, body: bodyOf(note.body) };
}

export class ServerTrips implements Trips {
  readonly #http: Http;
  readonly #offline: Offline;
  readonly #learn: (containers: readonly Schemas['Container'][]) => void;
  /** The workspace of each trip asked about, for the calls that name only the trip. */
  readonly #places = new Map<string, string>();
  readonly noteComments: TripNoteComments;
  readonly bodyVersions: ServerNoteVersions<TripNoteDetail>;

  constructor(
    http: Http,
    offline: Offline,
    learn: (containers: readonly Schemas['Container'][]) => void,
  ) {
    this.#http = http;
    this.#offline = offline;
    this.#learn = learn;
    const inTrip = <T>(
      path: WorkspacePath,
      params: Record<string, string>,
      options: RequestOptions = {},
    ): Promise<T> => {
      const workspaceId = this.#places.get(params.tripId ?? '') ?? '';
      return this.#http.request<T>(underWorkspace(path), { ...params, workspaceId }, options);
    };
    this.bodyVersions = new ServerNoteVersions(inTrip, noteDetailOf);
    const comments = new ServerItemComments(inTrip, new BlockTurns(), {
      list: '/trips/{tripId}/notes/{noteId}/comments',
      one: '/trips/{tripId}/notes/{noteId}/comments/{commentId}',
      restore: '/trips/{tripId}/notes/{noteId}/comments/{commentId}/restore',
      versions: '/trips/{tripId}/notes/{noteId}/comments/{commentId}/versions',
      containerKey: 'tripId',
      itemKey: 'noteId',
    });
    this.noteComments = {
      comments: (tripId, noteId) => comments.comments(tripId, noteId),
      createComment: (tripId, noteId, body) => comments.createComment(tripId, noteId, body),
      patchComment: (tripId, noteId, id, write) => comments.patchComment(tripId, noteId, id, write),
      deleteComment: (tripId, noteId, id) => comments.deleteComment(tripId, noteId, id),
      restoreComment: (tripId, noteId, id) => comments.restoreComment(tripId, noteId, id),
      commentVersions: (tripId, noteId, id) => comments.commentVersions(tripId, noteId, id),
    };
  }

  #ask<T>(
    path: WorkspacePath,
    params: Record<string, string>,
    options: RequestOptions = {},
  ): Promise<T> {
    if (params.tripId && params.workspaceId) this.#places.set(params.tripId, params.workspaceId);
    return this.#http.request<T>(underWorkspace(path), params, options);
  }

  async createTrip(workspaceId: string, draft: TripDraft) {
    const json: Schemas['NewTrip'] = {
      title: draft.title,
      visibility: draft.visibility,
      ...(draft.icon ? { icon: draft.icon } : {}),
      ...(draft.startDate ? { startDate: draft.startDate } : {}),
      ...(draft.endDate ? { endDate: draft.endDate } : {}),
    };
    const made = await this.#ask<Schemas['Container']>(
      '/trips',
      { workspaceId },
      { method: 'POST', json },
    );
    this.#learn([made]);
    return containerOf(made);
  }

  async importXlsx(workspaceId: string, file: File, title: string) {
    const form = fileForm(file);
    if (title) form.set('title', title);
    const made = await this.#ask<Schemas['TripImportResult']>(
      '/trips/import-xlsx',
      { workspaceId },
      { method: 'POST', form },
    );
    this.#learn([made.container]);
    return { ...made, container: containerOf(made.container) };
  }

  async replaceXlsx(workspaceId: string, tripId: string, file: File) {
    const made = await this.#ask<Schemas['TripImportResult']>(
      '/trips/{tripId}/import-xlsx',
      { workspaceId, tripId },
      { method: 'PUT', form: fileForm(file) },
    );
    return { ...made, container: containerOf(made.container) };
  }

  templateXlsx(workspaceId: string): Promise<DownloadedFile> {
    const path = underWorkspace('/trips/template.xlsx');
    return downloadWithProgress(this.#http, path, { workspaceId }, 'trip-template.xlsx');
  }

  snapshot(
    workspaceId: string,
    tripId: string,
    signal?: AbortSignal,
    held?: boolean,
  ): Promise<TripSnapshot> {
    return this.#offline.read(
      { kind: 'tripSnapshots', workspaceId, ids: [tripId] },
      async () => {
        const read = await this.#ask<Schemas['TripSnapshot']>(
          '/trips/{tripId}',
          { workspaceId, tripId },
          signal ? { signal } : {},
        );
        this.#learn([read.container]);
        return { ...read, container: containerOf(read.container) };
      },
      signal,
      held,
    );
  }

  putSettings(workspaceId: string, tripId: string, update: Schemas['TripSettingsUpdate']) {
    return this.#ask<Schemas['TripSettings']>(
      '/trips/{tripId}/settings',
      { workspaceId, tripId },
      { method: 'PUT', json: update },
    );
  }

  add<L extends TripListName>(
    workspaceId: string,
    tripId: string,
    list: L,
    draft: TripLists[L]['draft'],
  ): Promise<TripLists[L]['row']> {
    return this.#ask(LIST_PATHS[list][0], { workspaceId, tripId }, { method: 'POST', json: draft });
  }

  patch<L extends TripListName>(
    workspaceId: string,
    tripId: string,
    list: L,
    id: string,
    patch: TripLists[L]['patch'],
  ): Promise<TripLists[L]['row']> {
    const [, path, key] = LIST_PATHS[list];
    return this.#ask(path, { workspaceId, tripId, [key]: id }, { method: 'PATCH', json: patch });
  }

  async remove(workspaceId: string, tripId: string, list: TripListName, id: string) {
    const [, path, key] = LIST_PATHS[list];
    await this.#ask(path, { workspaceId, tripId, [key]: id }, { method: 'DELETE' });
  }

  note(
    workspaceId: string,
    tripId: string,
    noteId: string,
    held?: boolean,
  ): Promise<TripNoteDetail> {
    const path = '/trips/{tripId}/notes/{noteId}';
    const place = { workspaceId, tripId, noteId };
    return this.#offline.read(
      { kind: 'tripNotes', workspaceId, ids: [tripId, noteId] },
      async () => noteDetailOf(await this.#ask<Schemas['TripNote']>(path, place)),
      undefined,
      held,
    );
  }

  addNote(workspaceId: string, tripId: string, draft: Schemas['NewTripNote']) {
    return this.#ask<Schemas['TripNote']>(
      '/trips/{tripId}/notes',
      { workspaceId, tripId },
      { method: 'POST', json: draft },
    );
  }

  patchNote(workspaceId: string, tripId: string, noteId: string, patch: Schemas['TripNotePatch']) {
    return this.#ask<Schemas['TripNote']>(
      '/trips/{tripId}/notes/{noteId}',
      { workspaceId, tripId, noteId },
      { method: 'PATCH', json: patch },
    );
  }

  async removeNote(workspaceId: string, tripId: string, noteId: string) {
    await this.#ask(
      '/trips/{tripId}/notes/{noteId}',
      { workspaceId, tripId, noteId },
      { method: 'DELETE' },
    );
  }

  exportFile(
    workspaceId: string,
    tripId: string,
    format: keyof typeof EXPORT_PATHS,
  ): Promise<DownloadedFile> {
    const path = underWorkspace(EXPORT_PATHS[format]);
    return downloadWithProgress(this.#http, path, { workspaceId, tripId }, `trip.${format}`);
  }

  async searchPlaces(workspaceId: string, tripId: string, query: string, signal?: AbortSignal) {
    const json: Schemas['TripPlacesSearchRequest'] = { query };
    const found = await this.#ask<Schemas['TripPlacesSearchResponse']>(
      '/trips/{tripId}/geo/places-search',
      { workspaceId, tripId },
      { method: 'POST', json, ...(signal ? { signal } : {}) },
    );
    return found.places;
  }

  computeRoute(
    workspaceId: string,
    tripId: string,
    origin: Schemas['GeoPoint'],
    destination: Schemas['GeoPoint'],
    transitMode: Schemas['TripTransitMode'],
  ) {
    const json: Schemas['TripComputeRouteRequest'] = { origin, destination, transitMode };
    return this.#ask<Schemas['TripComputeRouteResponse']>(
      '/trips/{tripId}/geo/compute-route',
      { workspaceId, tripId },
      { method: 'POST', json },
    );
  }

  parseLocation(workspaceId: string, tripId: string, text: string) {
    const json: Schemas['TripLocationParseRequest'] = { text };
    return this.#ask<Schemas['TripParsedLocation']>(
      '/trips/{tripId}/geo/parse-location',
      { workspaceId, tripId },
      { method: 'POST', json },
    );
  }

  staticMap(
    workspaceId: string,
    tripId: string,
    ask: { day?: string | undefined; width: number; height: number },
    signal?: AbortSignal,
  ): Promise<Blob> {
    const { width, height } = clampStaticMapSize(ask.width, ask.height);
    return this.#http.bytes(
      underWorkspace('/trips/{tripId}/geo/static-map'),
      { workspaceId, tripId },
      { day: ask.day, width, height },
      signal,
    );
  }
}
