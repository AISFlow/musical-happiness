/**
 * Six days before the Korean college entrance exam (CSAT, 수능): a learner's last round of online
 * lectures (인강), played at 1.4x with time after each to go over it. One lecture was left
 * overdue at 24:15, and today's are half done, so that the plan has something to deal out anew.
 * A course of its own (`StoryExtras.csatCourse`): every screen that lists courses would tell of it.
 */
import { writeStored } from '$lib/device-storage.ts';
import { spreadOrders } from '$lib/logic/card-places.ts';
import { lecturePaceKey, type LecturePace } from '$lib/logic/lecture-pacing.ts';
import { createBoard } from '$lib/logic/wire.ts';
import type { UnitProgress } from '$lib/state/course-types.ts';
import { memberOf } from '$lib/state/memory/backend.ts';
import type { StoredBlock, StoredCourseExam, World } from '$lib/state/memory/world.ts';

import { STORY_NOW } from '../fixtures.ts';
import {
  bi,
  doc,
  paragraph,
  STORY_CSAT_COURSE_ID,
  STORY_MEMBER_MINJUN_ID,
  STORY_READER_ID,
  STORY_TEAM_WS_ID,
  type StoryLocaleCode,
} from './ids.ts';

const HOUR = 3_600_000;
const DAY = 24 * HOUR;

interface Lecture {
  readonly en: string;
  readonly ko: string;
  readonly minutes: number;
  /** The day of November it is planned for. */
  readonly day: number;
  /** How far the learner is: a place in the recording, or `done` once through it. */
  readonly at?: string;
}

interface Subject {
  readonly en: string;
  readonly ko: string;
  readonly lectures: readonly Lecture[];
}

const SUBJECTS: readonly Subject[] = [
  {
    en: 'Korean · Final round',
    ko: '국어 · 파이널',
    lectures: [
      {
        en: 'Lecture 1. Reading long passages: marking the argument',
        ko: '01강 독서 장지문: 논지 표시하며 읽기',
        minutes: 52,
        day: 10,
        at: 'done',
      },
      {
        en: 'Lecture 2. Modern poetry and fiction: linking the prompt',
        ko: '02강 현대시·현대소설: <보기> 연결하기',
        minutes: 48,
        day: 11,
        at: 'done',
      },
      {
        en: 'Lecture 3. Grammar: the questions most often missed',
        ko: '03강 언어와 매체: 오답률 높은 문법 문항',
        minutes: 46,
        day: 12,
        at: '24:15',
      },
    ],
  },
  {
    en: 'Math · Calculus',
    ko: '수학 · 미적분',
    lectures: [
      {
        en: 'Lecture 4. Limits of sequences and series',
        ko: '04강 수열의 극한과 급수',
        minutes: 64,
        day: 13,
        at: 'done',
      },
      {
        en: 'Lecture 5. Substitution and integration by parts',
        ko: '05강 치환적분과 부분적분',
        minutes: 58,
        day: 13,
        at: '12:40',
      },
      {
        en: 'Lecture 6. Three-hour mock paper: review of 28 to 30',
        ko: '06강 실전 모의고사 28~30번 해설',
        minutes: 70,
        day: 14,
      },
    ],
  },
  {
    en: 'English · Reading',
    ko: '영어 · 독해',
    lectures: [
      {
        en: 'Lecture 7. Filling in the blank',
        ko: '07강 빈칸 추론 유형 정리',
        minutes: 42,
        day: 14,
      },
      {
        en: 'Lecture 8. Sentence order and insertion',
        ko: '08강 글의 순서·문장 삽입',
        minutes: 44,
        day: 15,
      },
    ],
  },
  {
    en: 'Science · Life Science I',
    ko: '탐구 · 생명과학 I',
    lectures: [
      {
        en: 'Lecture 9. Pedigree problems step by step',
        ko: '09강 가계도 문항 단계별 풀이',
        minutes: 55,
        day: 16,
      },
      {
        en: 'Lecture 10. Nerve signals and muscle contraction',
        ko: '10강 흥분 전도와 근수축',
        minutes: 38,
        day: 17,
      },
    ],
  },
];

const dayOf = (day: number): string => `2026-11-${String(day).padStart(2, '0')}`;

/** The identifier of the chapter at `subject`, or of its lecture numbered `lecture` from 1. */
const nodeId = (subject: number, lecture = 0): string =>
  `01930000-0000-7000-8000-00000001${String(subject * 100 + lecture).padStart(4, '0')}`;

type Node = Pick<StoredBlock, 'id' | 'type' | 'parentId' | 'title' | 'fields' | 'body'>;

function seedLectures(world: World, locale: StoryLocaleCode): void {
  const progress = new Map<string, UnitProgress>(world.unitProgress.get(STORY_READER_ID));
  const add = (node: Node): void => {
    world.blocks.set(node.id, {
      ...node,
      containerId: STORY_CSAT_COURSE_ID,
      createdBy: STORY_READER_ID,
      modifiedBy: STORY_READER_ID,
      createdAt: STORY_NOW - 12 * DAY,
      updatedAt: STORY_NOW - DAY,
    });
  };
  const orders = spreadOrders(SUBJECTS.length);
  SUBJECTS.forEach((subject, at) => {
    const chapterId = nodeId(at + 1);
    const title = bi(locale, subject.en, subject.ko);
    const fields = { order: orders[at] };
    add({ id: chapterId, type: 'chapter', parentId: '', title, fields, body: null });
    const places = spreadOrders(subject.lectures.length);
    subject.lectures.forEach((lecture, place) => {
      const id = nodeId(at + 1, place + 1);
      add({
        id,
        type: 'unit',
        parentId: chapterId,
        title: bi(locale, lecture.en, lecture.ko),
        fields: {
          order: places[place],
          amount: lecture.minutes,
          amountUnit: 'minutes',
          scheduledDate: dayOf(lecture.day),
        },
        body: doc(
          paragraph(
            bi(
              locale,
              'Write down the questions missed, and go over them right after the lecture.',
              '틀린 문항을 적어 두고 강의가 끝난 직후에 복습합니다.',
            ),
          ),
        ),
      });
      if (lecture.at === undefined) return;
      const isDone = lecture.at === 'done';
      progress.set(id, {
        unitId: id,
        completedAt: isDone ? STORY_NOW - (13 - lecture.day) * DAY - HOUR : null,
        plannedDate: null,
        lastPosition: isDone ? null : lecture.at,
        updatedAt: STORY_NOW - HOUR,
      });
    });
  });
  world.unitProgress.set(STORY_READER_ID, progress);
}

/** The exams of the year: the mock exams of June and September past, the CSAT, and the school's own. */
function exams(locale: StoryLocaleCode): StoredCourseExam[] {
  const told: readonly (readonly [date: string, en: string, ko: string, maxScore: number])[] = [
    ['2026-06-04', 'June mock exam', '6월 모의평가', 300],
    ['2026-09-02', 'September mock exam', '9월 모의평가', 300],
    ['2026-11-19', 'CSAT', '수능', 300],
    ['2026-12-08', 'School finals', '2학기 기말고사(내신)', 100],
  ];
  return told.map(([examDate, en, ko, maxScore], at) => ({
    id: `01930000-0000-7000-8000-0000000200${String(at + 1).padStart(2, '0')}`,
    containerId: STORY_CSAT_COURSE_ID,
    title: bi(locale, en, ko),
    examDate,
    deadlineTzMode: 'local',
    maxScore,
    description: '',
    createdAt: STORY_NOW - 12 * DAY,
    updatedAt: STORY_NOW - 12 * DAY,
  }));
}

export function seedCsatCourse(world: World, locale: StoryLocaleCode): void {
  world.containers.set(STORY_CSAT_COURSE_ID, {
    ...createBoard(),
    id: STORY_CSAT_COURSE_ID,
    workspaceId: STORY_TEAM_WS_ID,
    kind: 'course',
    createdBy: STORY_READER_ID,
    modifiedBy: STORY_READER_ID,
    visibility: 'open',
    minimumRole: 'editor',
    title: bi(locale, 'CSAT Final Lectures', '수능 파이널 인강 완강'),
    description: bi(
      locale,
      'The last round of Korean, math, English and science lectures before the CSAT.',
      '수능 전 마지막으로 끝내는 국어·수학·영어·탐구 인강.',
    ),
    icon: '🎧',
    showDescription: true,
    cardProperties: [],
    createdAt: STORY_NOW - 12 * DAY,
    updatedAt: STORY_NOW - HOUR,
  });
  world.members.set(STORY_CSAT_COURSE_ID, [
    memberOf(STORY_CSAT_COURSE_ID, STORY_READER_ID, 'admin'),
    memberOf(STORY_CSAT_COURSE_ID, STORY_MEMBER_MINJUN_ID, 'editor'),
  ]);
  world.courseSchedules.set(STORY_CSAT_COURSE_ID, {
    startDate: dayOf(10),
    targetDate: dayOf(18),
    studyDays: 127, // Every day of the week, this close to the exam.
    updatedAt: STORY_NOW - 4 * DAY,
  });
  world.courseExams.set(STORY_CSAT_COURSE_ID, exams(locale));
  seedLectures(world, locale);
}

/** What a learner of such a course listens at: 1.4x, with 15 minutes after each lecture. */
export const CSAT_PACE: LecturePace = { speed: 1.4, bufferMin: 15 };

/**
 * Keeps `pace` for a course, or for `today`, as the browser of a learner who set it there has it:
 * for the `keep` of a story's shell; what it gives back takes it away again.
 */
export function keepLecturePace(courseId: string, pace: LecturePace): () => void {
  const key = lecturePaceKey(STORY_READER_ID, courseId);
  writeStored(key, JSON.stringify(pace));
  return () => {
    writeStored(key, null);
  };
}
