/**
 * Deterministic zero-network `CatalogsApi` stub with curated catalogs, rated
 * and tagged collection entries, and annual recap (zero remote cover URLs).
 */
import { matchesQuery, placed, talliesOf } from '$lib/features/catalog/catalog.ts';
import type { Catalog, CatalogEntry, CatalogRecap, CatalogsApi } from '$lib/state/catalog-types.ts';

import { STORY_NOW } from '../fixtures.ts';
import {
  bi,
  STORY_MEMBER_MINJUN_ID,
  STORY_MEMBER_SEOYEON_ID,
  STORY_READER_ID,
  STORY_TEAM_WS_ID,
  type StoryLocaleCode,
} from './ids.ts';

const DAY = 86_400_000;

function storyCatalogs(locale: StoryLocaleCode): [Catalog, Catalog] {
  return [
    {
      id: 'catalog-coffee',
      workspaceId: STORY_TEAM_WS_ID,
      title: bi(locale, 'Quiet Work Cafes', '작업하기 좋은 카페'),
      icon: '☕',
      category: 'cafe_drink',
      description: bi(
        locale,
        'Tested spots with calm lighting and power outlets.',
        '조용한 조명과 콘센트가 있는 공간 모음.',
      ),
      sortOrder: 0,
      createdBy: STORY_READER_ID,
      createdAt: STORY_NOW - 20 * DAY,
      updatedAt: STORY_NOW - 2 * DAY,
      entryCount: 3,
      placedCount: 3,
    },
    {
      id: 'catalog-books',
      workspaceId: STORY_TEAM_WS_ID,
      title: bi(locale, 'Systems & Design Shelf', '시스템 · 설계 도서'),
      icon: '📚',
      category: 'book',
      description: bi(
        locale,
        'Reference books shared across product and engineering.',
        '제품·엔지니어링 팀이 함께 읽은 참고 도서.',
      ),
      sortOrder: 1,
      createdBy: STORY_MEMBER_MINJUN_ID,
      createdAt: STORY_NOW - 18 * DAY,
      updatedAt: STORY_NOW - 3 * DAY,
      entryCount: 1,
      placedCount: 0,
    },
  ];
}

function cafeEntries(locale: StoryLocaleCode, cafeId: string): [CatalogEntry, ...CatalogEntry[]] {
  return [
    {
      id: 'catalog-entry-1',
      workspaceId: STORY_TEAM_WS_ID,
      catalogId: cafeId,
      title: bi(locale, 'Seongsu Roastery Lab', '성수 로스터리 랩'),
      subtitle: bi(locale, 'Filter coffee & long oak table', '필터 커피와 넓은 원목 테이블'),
      ratingHalf: 9,
      oneLiner: bi(
        locale,
        'Bright natural light and zero glare on laptop screens.',
        '자연광이 부드럽고 모니터 눈부심이 적다.',
      ),
      notes: '',
      experiencedOn: '2026-11-08',
      tags: ['coffee', 'seoul', 'outlets'],
      lat: 37.5446,
      lng: 127.0559,
      placeName: bi(locale, 'Seongsu-dong', '성수동'),
      formattedAddress: bi(locale, 'Seongdong-gu, Seoul', '서울 성동구 성수동'),
      region: bi(locale, 'Seoul', '서울'),
      countryCode: 'KR',
      mapsUrl: '',
      cover: null,
      createdBy: STORY_READER_ID,
      createdAt: STORY_NOW - 5 * DAY,
      updatedAt: STORY_NOW - 5 * DAY,
    },
    {
      id: 'catalog-entry-2',
      workspaceId: STORY_TEAM_WS_ID,
      catalogId: cafeId,
      title: bi(locale, 'Yeonnam Quiet Archive', '연남 조용한 서재 카페'),
      subtitle: bi(locale, 'Hand-drip & acoustic ceiling panels', '핸드드립과 흡음 천장'),
      ratingHalf: 10,
      oneLiner: bi(
        locale,
        'Best spot for long reading blocks and spec reviews.',
        '긴 문서 정독과 설계 리뷰에 가장 쾌적하다.',
      ),
      notes: '',
      experiencedOn: '2026-11-03',
      tags: ['quiet', 'seoul', 'reading'],
      lat: 37.5622,
      lng: 126.9255,
      placeName: bi(locale, 'Yeonnam-dong', '연남동'),
      formattedAddress: bi(locale, 'Mapo-gu, Seoul', '서울 마포구 연남동'),
      region: bi(locale, 'Seoul', '서울'),
      countryCode: 'KR',
      mapsUrl: '',
      cover: null,
      createdBy: STORY_MEMBER_SEOYEON_ID,
      createdAt: STORY_NOW - 10 * DAY,
      updatedAt: STORY_NOW - 10 * DAY,
    },
    {
      id: 'catalog-entry-3',
      workspaceId: STORY_TEAM_WS_ID,
      catalogId: cafeId,
      title: bi(locale, 'Seogwipo Cedar Coffee', '서귀포 삼나무 커피'),
      subtitle: bi(locale, 'Ocean view & fast Wi-Fi', '바다 전망과 안정적인 와이파이'),
      ratingHalf: 8,
      oneLiner: bi(
        locale,
        'Great Plan B spot during Jeju team off-sites.',
        '제주 워크숍 우천 시 대안 작업 공간으로 훌륭하다.',
      ),
      notes: '',
      experiencedOn: '2026-10-22',
      tags: ['jeju', 'coffee'],
      lat: 33.2498,
      lng: 126.5635,
      placeName: bi(locale, 'Seogwipo', '서귀포'),
      formattedAddress: bi(locale, 'Seogwipo-si, Jeju', '제주 서귀포시'),
      region: bi(locale, 'Jeju', '제주'),
      countryCode: 'KR',
      mapsUrl: '',
      cover: null,
      createdBy: STORY_READER_ID,
      createdAt: STORY_NOW - 21 * DAY,
      updatedAt: STORY_NOW - 21 * DAY,
    },
  ];
}

function bookEntry(locale: StoryLocaleCode, bookId: string): CatalogEntry {
  return {
    id: 'catalog-entry-4',
    workspaceId: STORY_TEAM_WS_ID,
    catalogId: bookId,
    title: bi(locale, 'Designing Data-Intensive Interfaces', '데이터 중심 인터페이스 설계'),
    subtitle: bi(locale, 'Local-first replication & UI invariants', '로컬 우선 복제와 UI 불변성'),
    ratingHalf: 9,
    oneLiner: bi(
      locale,
      'Clear mental model for optimistic mutations and undo stacks.',
      '낙관적 갱신과 실행 취소 스택의 명쾌한 멘탈 모델.',
    ),
    notes: '',
    experiencedOn: '2026-10-14',
    tags: ['systems', 'local-first'],
    lat: null,
    lng: null,
    placeName: '',
    formattedAddress: '',
    region: '',
    countryCode: '',
    mapsUrl: '',
    cover: null,
    createdBy: STORY_MEMBER_MINJUN_ID,
    createdAt: STORY_NOW - 29 * DAY,
    updatedAt: STORY_NOW - 29 * DAY,
  };
}

function storyCatalogEntries(
  locale: StoryLocaleCode,
  cafeId: string,
  bookId: string,
): [CatalogEntry, ...CatalogEntry[]] {
  const [firstCafe, ...restCafes] = cafeEntries(locale, cafeId);
  return [firstCafe, ...restCafes, bookEntry(locale, bookId)];
}

/** The recap of `entries`, those of `year` or of all time, counted as the server counts them. */
function recapOf(entries: readonly CatalogEntry[], year: number | undefined): CatalogRecap {
  const ratings = entries.flatMap(({ ratingHalf }) => ratingHalf ?? []);
  const days = entries.flatMap(({ experiencedOn }) => experiencedOn || []).sort();
  const months = days.map((day) => Number(day.slice(5, 7)));
  /** How many of `values` are 1, 2 and so on up to `most`. */
  const countsTo = (most: number, values: readonly number[]): number[] =>
    Array.from({ length: most }, (_, index) => values.filter((one) => one === index + 1).length);
  return {
    year: year ?? null,
    totalCount: entries.length,
    placedCount: entries.filter(placed).length,
    ratedCount: ratings.length,
    photoCount: entries.filter(({ cover }) => cover !== null).length,
    averageRatingHalf:
      ratings.length > 0 ? ratings.reduce((sum, one) => sum + one, 0) / ratings.length : null,
    ratingHistogram: countsTo(10, ratings),
    monthlyCounts: countsTo(12, months),
    topEntries: entries
      .filter(({ ratingHalf }) => ratingHalf !== null)
      .sort(
        (a, b) =>
          (b.ratingHalf ?? 0) - (a.ratingHalf ?? 0) ||
          b.experiencedOn.localeCompare(a.experiencedOn),
      )
      .slice(0, 5),
    topCountries: talliesOf(entries.map(({ countryCode }) => countryCode ?? '')),
    topRegions: talliesOf(entries.map(({ region }) => region)),
    firstDay: days[0] ?? '',
    lastDay: days.at(-1) ?? '',
  };
}

export function createStoryCatalogsApi(locale: StoryLocaleCode): CatalogsApi {
  const catalogs = storyCatalogs(locale);
  const [cafes, books] = catalogs;
  const entries = storyCatalogEntries(locale, cafes.id, books.id);
  const [firstEntry] = entries;
  return {
    listCatalogs: () => Promise.resolve(catalogs),
    createCatalog: () => Promise.resolve(cafes),
    updateCatalog: () => Promise.resolve(cafes),
    deleteCatalog: () => Promise.resolve(),
    listEntries: (_ws, query) =>
      Promise.resolve({
        entries: entries.filter((one) => matchesQuery(one, query)),
        nextCursor: null,
      }),
    createEntry: () => Promise.resolve(firstEntry),
    updateEntry: () => Promise.resolve(firstEntry),
    deleteEntry: () => Promise.resolve(),
    putCover: () => Promise.resolve(firstEntry),
    removeCover: () => Promise.resolve(firstEntry),
    coverUrl: () => undefined,
    recap: (_ws, catalogId, year) =>
      Promise.resolve(
        recapOf(
          entries.filter((one) => matchesQuery(one, { catalogId, year })),
          year,
        ),
      ),
    importPlaces: () =>
      Promise.resolve({
        catalog: cafes,
        catalogCreated: false,
        added: 0,
        placed: 0,
        existing: entries.length,
        skipped: 0,
        overLimit: 0,
        warnings: [],
        warningsLeftOut: 0,
      }),
  };
}
