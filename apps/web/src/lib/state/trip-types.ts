/**
 * A trip's part of the data boundary: its snapshot (notes, the places they name,
 * travelers, expenses and their settlement), its notes one by one with their
 * comments and versions, its workbook, its geo helpers and its files for offline
 * use. Loaded on demand (`Backend.trips`): the code of a trip is fetched the first
 * time one is opened, so the app without trips carries none of it.
 */
import type { DocNode } from '../editor/schema.ts';
import type {
  NewTripExpense,
  NewTripNote,
  NewTripTraveler,
  TripExpensePatch,
  TripImportCounts,
  TripNotePatch,
  TripSettingsUpdate,
  TripTravelerPatch,
} from '../logic/trip-inputs.ts';
import type {
  GeoKeySource,
  SharedTripSnapshot,
  TripComputeRouteResponse,
  TripExpense,
  TripNote,
  TripParsedLocation,
  TripPlaceCandidate,
  TripSettings,
  TripSnapshot,
  TripTransitMode,
  TripTraveler,
} from '../logic/trip-wire.ts';
import type { Container, ContainerVisibility } from '../logic/wire.ts';

import type { BodyWrite, Comment, CommentVersion, DownloadedFile } from './backend-model.ts';
import type { BodyVersions } from './body-versions.ts';
import type { WithReactions } from './reaction-types.ts';

export type * from '../logic/trip-wire.ts';
export type * from '../logic/trip-inputs.ts';

/** The lists of a trip, by the name of their path, with what each row, new row and change is. */
export interface TripLists {
  travelers: { row: TripTraveler; draft: NewTripTraveler; patch: TripTravelerPatch };
  expenses: { row: TripExpense; draft: NewTripExpense; patch: TripExpensePatch };
}
export type TripListName = keyof TripLists;

/** A note as one opens it: its body the editor's document. */
export type TripNoteDetail = Omit<TripNote, 'body'> & { body: DocNode | null };

/**
 * A new trip: its title (empty: untitled), in a shared space who finds it, and its
 * dates, which give it a note a day.
 */
export interface TripDraft {
  title: string;
  visibility: ContainerVisibility;
  icon?: string;
  startDate?: string;
  endDate?: string;
}

export interface TripImport {
  container: Container;
  counts: TripImportCounts;
  warnings: string[];
}

export type TripExportFormat = 'gpx' | 'geojson' | 'ics' | 'xlsx';

export interface StaticMapAsk {
  day?: string | undefined;
  width: number;
  height: number;
}

/** The comments of a trip's notes, each call naming its trip and note. */
export interface TripNoteComments {
  comments(tripId: string, noteId: string): Promise<WithReactions<Comment>[]>;
  createComment(tripId: string, noteId: string, body: DocNode): Promise<Comment>;
  patchComment(tripId: string, noteId: string, id: string, write: BodyWrite): Promise<Comment>;
  deleteComment(tripId: string, noteId: string, id: string): Promise<void>;
  restoreComment(tripId: string, noteId: string, id: string): Promise<Comment>;
  commentVersions(tripId: string, noteId: string, id: string): Promise<CommentVersion[]>;
}

/** What one trip asks of its backend, every call under the trip's workspace. */
export interface Trips {
  createTrip(workspaceId: string, draft: TripDraft): Promise<Container>;
  /** Makes a trip of a `.xlsx` workbook (the template's two sheets); the reader its admin. */
  importXlsx(workspaceId: string, file: File, title: string): Promise<TripImport>;
  /** Writes a workbook over the trip: its notes, travelers, expenses and settings. */
  replaceXlsx(workspaceId: string, tripId: string, file: File): Promise<TripImport>;
  /** The workbook to fill in: the two sheets a trip is read from. */
  templateXlsx(workspaceId: string): Promise<DownloadedFile>;
  /** With `held`, for one on the screen already: no copy takes its place. */
  snapshot(
    workspaceId: string,
    tripId: string,
    signal?: AbortSignal,
    held?: boolean,
  ): Promise<TripSnapshot>;
  putSettings(
    workspaceId: string,
    tripId: string,
    update: TripSettingsUpdate,
  ): Promise<TripSettings>;
  add<L extends TripListName>(
    workspaceId: string,
    tripId: string,
    list: L,
    draft: TripLists[L]['draft'],
  ): Promise<TripLists[L]['row']>;
  patch<L extends TripListName>(
    workspaceId: string,
    tripId: string,
    list: L,
    id: string,
    patch: TripLists[L]['patch'],
  ): Promise<TripLists[L]['row']>;
  remove(workspaceId: string, tripId: string, list: TripListName, id: string): Promise<void>;
  /** One note with its body, as its room's document begins. */
  note(
    workspaceId: string,
    tripId: string,
    noteId: string,
    held?: boolean,
  ): Promise<TripNoteDetail>;
  addNote(workspaceId: string, tripId: string, draft: NewTripNote): Promise<TripNote>;
  /** A note's title, section, day or place; its body only with `readAt`. */
  patchNote(
    workspaceId: string,
    tripId: string,
    noteId: string,
    patch: TripNotePatch,
  ): Promise<TripNote>;
  removeNote(workspaceId: string, tripId: string, noteId: string): Promise<void>;
  /** The comments of the notes, the trip's workspace known from the trip's calls before. */
  readonly noteComments: TripNoteComments;
  /** The versions of the notes' bodies (the trip as the container, the note as the item). */
  readonly bodyVersions: BodyVersions;
  exportFile(
    workspaceId: string,
    tripId: string,
    format: TripExportFormat,
  ): Promise<DownloadedFile>;
  /** Places by name through the server's map service (only where the trip allows it). */
  searchPlaces(
    workspaceId: string,
    tripId: string,
    query: string,
    signal?: AbortSignal,
  ): Promise<TripPlaceCandidate[]>;
  computeRoute(
    workspaceId: string,
    tripId: string,
    origin: { lat: number; lng: number },
    destination: { lat: number; lng: number },
    transitMode: TripTransitMode,
  ): Promise<TripComputeRouteResponse>;
  parseLocation(workspaceId: string, tripId: string, text: string): Promise<TripParsedLocation>;
  /** A picture of the day's places from the server's map service (PNG), for behind the route. */
  staticMap(
    workspaceId: string,
    tripId: string,
    ask: StaticMapAsk,
    signal?: AbortSignal,
  ): Promise<Blob>;
}

/** What a trip's public link reads. */
export interface TripsOfBackend {
  /**
   * The trips of the workspace the reader can read, listed with its boards
   * (`modulesOf`): with the app's own code, as a board's list is, so that the
   * sidebar has them before any trip is opened.
   */
  readonly tripList?: (workspaceId: string) => Promise<Container[]>;
  /** The trips' calls, fetched with their code the first time a trip is opened. */
  readonly trips?: () => Promise<Trips>;
  /** The trip of a public link, for a reader by the link (`SharedBackend`). */
  readonly sharedTrip?: (signal?: AbortSignal) => Promise<SharedTripSnapshot>;
}

/** The organization's map service: its own Google key and whether its members may use one. */
export interface OrgGeoSettings {
  enabled: boolean;
  hasOrgApiKey: boolean;
  /** The last characters of the stored key (`…abcd`), never the key. */
  keyHint: string;
  operatorKeyAvailable: boolean;
  effectiveSource: GeoKeySource;
  updatedAt: number;
}

export interface OrgGeoChange {
  enabled: boolean;
  apiKey?: string;
  clearApiKey?: boolean;
}

export interface OrgGeo {
  settings(orgId: string): Promise<OrgGeoSettings>;
  save(orgId: string, change: OrgGeoChange): Promise<OrgGeoSettings>;
  remove(orgId: string): Promise<OrgGeoSettings>;
}
