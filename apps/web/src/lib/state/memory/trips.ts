/**
 * Trips in memory, answering as the server does (`api/trips.ts`): fetched with
 * the trip screen, the first time one is opened. Its notes are pages
 * (`trip-notes.ts`), their places read as the server reads them
 * (`logic/trip-places.ts`). The map service is the one of the organization in
 * memory (`World.tripGeo`): without a key it is none, the routes are estimated
 * offline, and there is no picture of a map. A workbook is not read here.
 */
import { CONTAINERS } from '../../api/contract-bounds.ts';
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
const XML = '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n';
const SS_NS = 'http://schemas.openxmlformats.org/spreadsheetml/2006/main';
const REL_NS = 'http://schemas.openxmlformats.org/package/2006/relationships';
const DOC_REL = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships';
const UTF8 = new TextEncoder();

function crc32(bytes: Uint8Array): number {
  let crc = 0xffffffff;
  for (const byte of bytes) {
    crc ^= byte;
    for (let bit = 0; bit < 8; bit += 1) crc = (crc >>> 1) ^ (crc & 1 ? 0xedb88320 : 0);
  }
  return (crc ^ 0xffffffff) >>> 0;
}

function storedZip(entries: readonly (readonly [string, string])[]): Uint8Array<ArrayBuffer> {
  let local = 0;
  let central = 0;
  const parts = entries.map(([path, body]) => {
    const name = UTF8.encode(path);
    const data = UTF8.encode(body);
    const offset = local;
    local += 30 + name.length + data.length;
    central += 46 + name.length;
    return { name, data, crc: crc32(data), offset };
  });
  const out = new Uint8Array(local + central + 22);
  const v = new DataView(out.buffer);
  const meta = (off: number, crc: number, size: number, nameLen: number) => {
    v.setUint16(off, 20, true);
    v.setUint16(off + 2, 0x0800, true);
    v.setUint16(off + 8, 0x0021, true);
    v.setUint32(off + 10, crc, true);
    v.setUint32(off + 14, size, true);
    v.setUint32(off + 18, size, true);
    v.setUint16(off + 22, nameLen, true);
  };
  let at = 0;
  for (const p of parts) {
    v.setUint32(at, 0x04034b50, true);
    meta(at + 4, p.crc, p.data.length, p.name.length);
    out.set(p.name, at + 30);
    out.set(p.data, at + 30 + p.name.length);
    at += 30 + p.name.length + p.data.length;
  }
  for (const p of parts) {
    v.setUint32(at, 0x02014b50, true);
    v.setUint16(at + 4, 20, true);
    meta(at + 6, p.crc, p.data.length, p.name.length);
    v.setUint32(at + 42, p.offset, true);
    out.set(p.name, at + 46);
    at += 46 + p.name.length;
  }
  v.setUint32(at, 0x06054b50, true);
  v.setUint16(at + 8, parts.length, true);
  v.setUint16(at + 10, parts.length, true);
  v.setUint32(at + 12, central, true);
  v.setUint32(at + 16, local, true);
  return out;
}

const headerXml = (row: number, cells: readonly string[]) =>
  `<row r="${row}" ht="24" customHeight="1">${cells.map((t, i) => `<c r="${String.fromCharCode(65 + i)}${row}" s="2" t="inlineStr"><is><t>${t}</t></is></c>`).join('')}</row>`;

/** Minimal valid OOXML workbook for in-memory preview/demo downloads. */
function minimalTripXlsx(): Blob {
  const styles = `${XML}<styleSheet xmlns="${SS_NS}"><fonts count="3"><font><sz val="11"/><name val="맑은 고딕"/></font><font><b/><sz val="13"/><name val="맑은 고딕"/></font><font><b/><sz val="11"/><name val="맑은 고딕"/></font></fonts><fills count="3"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill><fill><patternFill patternType="solid"><fgColor rgb="FFF3F4F6"/><bgColor indexed="64"/></patternFill></fill></fills><borders count="2"><border><left/><right/><top/><bottom/><diagonal/></border><border><left/><right/><top/><bottom style="thin"><color rgb="FFD1D5DB"/></bottom><diagonal/></border></borders><cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs><cellXfs count="4"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0" applyAlignment="1"><alignment vertical="center"/></xf><xf numFmtId="0" fontId="1" fillId="0" borderId="0" xfId="0" applyFont="1" applyAlignment="1"><alignment vertical="center"/></xf><xf numFmtId="0" fontId="2" fillId="2" borderId="1" xfId="0" applyFont="1" applyFill="1" applyBorder="1" applyAlignment="1"><alignment vertical="center"/></xf><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0" applyAlignment="1"><alignment vertical="center" wrapText="1"/></xf></cellXfs><cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles></styleSheet>`;
  const guide = `${XML}<worksheet xmlns="${SS_NS}"><cols><col min="1" max="1" width="28" customWidth="1"/><col min="2" max="2" width="108" customWidth="1"/></cols><sheetData><row r="1" ht="28" customHeight="1"><c r="A1" s="1" t="inlineStr"><is><t>FVOCI 여행 양식 · FVOCI trip workbook</t></is></c></row>${headerXml(2, ['항목 · Section', '작성 방법 (가져오기는 이 시트를 읽지 않습니다 · Importing never reads this sheet)'])}</sheetData><mergeCells count="1"><mergeCell ref="A1:B1"/></mergeCells></worksheet>`;
  const notes = `${XML}<worksheet xmlns="${SS_NS}"><sheetData>${headerXml(1, ['구분/날짜', '시각', '장소 또는 내용', '지도 링크/좌표', '체크(Y/N)', '메모'])}</sheetData></worksheet>`;
  const money = `${XML}<worksheet xmlns="${SS_NS}"><sheetData>${headerXml(1, ['여행 설정', '값'])}${headerXml(3, ['동행자', '역할', '합류일', '종료일'])}${headerXml(5, ['날짜', '내역', '분류', '결제자', '금액', '통화', '분담 방식', '분담 상세', '메모'])}</sheetData></worksheet>`;
  const sheetCt = 'application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml';
  const types = `${XML}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="${sheetCt}"/><Override PartName="/xl/worksheets/sheet2.xml" ContentType="${sheetCt}"/><Override PartName="/xl/worksheets/sheet3.xml" ContentType="${sheetCt}"/></Types>`;
  const rootRels = `${XML}<Relationships xmlns="${REL_NS}"><Relationship Id="rId1" Type="${DOC_REL}/officeDocument" Target="xl/workbook.xml"/></Relationships>`;
  const workbook = `${XML}<workbook xmlns="${SS_NS}" xmlns:r="${DOC_REL}"><workbookPr/><sheets><sheet name="00_안내" sheetId="1" r:id="rId1"/><sheet name="1_일정_노트" sheetId="2" r:id="rId2"/><sheet name="2_경비_정산" sheetId="3" r:id="rId3"/></sheets></workbook>`;
  const wbRels = `${XML}<Relationships xmlns="${REL_NS}"><Relationship Id="rId1" Type="${DOC_REL}/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="${DOC_REL}/worksheet" Target="worksheets/sheet2.xml"/><Relationship Id="rId3" Type="${DOC_REL}/worksheet" Target="worksheets/sheet3.xml"/><Relationship Id="rIdStyles" Type="${DOC_REL}/styles" Target="styles.xml"/></Relationships>`;
  const entries: (readonly [string, string])[] = [
    ['[Content_Types].xml', types],
    ['_rels/.rels', rootRels],
    ['xl/workbook.xml', workbook],
    ['xl/_rels/workbook.xml.rels', wbRels],
    ['xl/styles.xml', styles],
    ['xl/worksheets/sheet1.xml', guide],
    ['xl/worksheets/sheet2.xml', notes],
    ['xl/worksheets/sheet3.xml', money],
  ];
  return new Blob([storedZip(entries)], { type: XLSX });
}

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

  async replaceXlsx(workspaceId: string, tripId: string, file: File) {
    await this.#gate();
    this.#write(workspaceId, tripId);
    const { container } = this.#read(workspaceId, tripId);
    if (container.title.trim() === '' && !isUnrenamedTripTemplateFilename(file.name)) {
      const stem = file.name.replace(/\.xlsx$/i, '').trim();
      if (stem.length > 0 && Array.from(stem).length <= CONTAINERS.titleMaxChars) {
        container.title = stem;
        container.modifiedBy = this.#userId;
        container.updatedAt = this.#world.now();
        this.#world.tellContainer(tripId, { kind: 'container', container: copy(container) });
        this.#world.tellUsers([this.#userId], { kind: 'container', container: copy(container) });
      }
    }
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
    return { bytes: minimalTripXlsx(), name: 'trip-template.xlsx' };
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
    if (format === 'xlsx') return { bytes: minimalTripXlsx(), name };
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
