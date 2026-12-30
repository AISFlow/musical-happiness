/**
 * What the pages anybody opens do beyond showing themselves: a published page is copied
 * and found in, an intake form counts and keeps what is typed, and a booking page is read
 * on two clocks. And what their makers see of them: a form's preview, the slots booked.
 */
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import BookedSlots from '$lib/features/booking/BookedSlots.svelte';
import BookingApp from '$lib/features/booking/BookingApp.svelte';
import FormApp from '$lib/features/forms/FormApp.svelte';
import FormEditorSheet from '$lib/features/forms/FormEditorSheet.svelte';
import SiteSearchDialog from '$lib/features/public-site/SiteSearchDialog.svelte';
import { SiteView } from '$lib/features/public-site/site-view.svelte.ts';
import type { AskedType } from '$lib/logic/intake-form.ts';
import { DEFAULT_REGIONAL_SETTINGS } from '$lib/logic/regional.ts';
import type { Container } from '$lib/logic/wire.ts';
import { setRegionalSettings } from '$lib/regional.ts';
import type { BoardForm, PublicForm } from '$lib/state/board-form-types.ts';
import type { BookedSlot, Bookings, PublicBookings } from '$lib/state/booking-types.ts';
import type { SiteReader } from '$lib/state/site-reader.ts';

import { doc, heading, paragraph, text } from '../support/body-docs.ts';
import { held } from '../support/held.ts';
import { drawn, openSite } from './public-site/site.support.ts';

const HOUR = 3_600_000;
const scrolled: string[] = [];
const copied: string[] = [];
/** What the browser answers a copy. */
let copies = () => Promise.resolve();
const refuses = () => Promise.reject(new DOMException('no', 'NotAllowedError'));
const click = (testId: string) => fireEvent.click(screen.getByTestId(testId));
const type = (testId: string, value: string) =>
  fireEvent.input(screen.getByTestId(testId), { target: { value } });

beforeEach(() => {
  scrolled.length = 0;
  copied.length = 0;
  copies = () => Promise.resolve();
  Element.prototype.scrollIntoView = function (this: Element) {
    scrolled.push(this.textContent.trim());
  };
  const writeText = (written: string) => {
    copied.push(written);
    return copies();
  };
  vi.stubGlobal('navigator', Object.create(navigator, { clipboard: { value: { writeText } } }));
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  sessionStorage.clear();
  setRegionalSettings(DEFAULT_REGIONAL_SETTINGS);
  Reflect.deleteProperty(Element.prototype, 'scrollIntoView');
});

describe('a page of a published site', () => {
  const WEEK = ['Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Weekend'];
  const PLAN = doc(
    ...WEEK.flatMap((day) => [heading(2, text(day)), paragraph(text(`Read for ${day}.`))]),
  );

  it('says how long it is, and is copied with its title', async () => {
    await openSite('/s/handbook/p1', {}, PLAN);
    await drawn('Welcome');
    expect(screen.getByTestId('site-reading')).toHaveTextContent('1 min read 24 words 6 sections');
    await click('site-copy-markdown');
    expect(copied[0]).toMatch(/^# Welcome\n\n## Monday\n\nRead for Monday\.\n/);
    copies = refuses;
    await click('site-copy-markdown');
    expect(await screen.findByRole('alert')).toHaveTextContent('did not let the page be copied');
    // Neither what was said of a page nor an answer that comes late is of the next one.
    const late = held<undefined>();
    copies = () => late.promise;
    for (const other of ['Policies', 'Welcome']) {
      await fireEvent.click(screen.getByRole('link', { name: other, hidden: true }));
      await drawn(other);
      expect(screen.queryByRole('alert')).toBeNull();
      if (other === 'Policies') await click('site-copy-markdown');
    }
    late.refuse(new Error('no'));
    await new Promise(requestAnimationFrame);
    expect(screen.queryByRole('alert')).toBeNull();
  });

  it('lists its sections in the contents, which close for the one picked', async () => {
    await openSite('/s/handbook', {}, PLAN);
    await drawn('Welcome');
    await click('site-contents-toggle');
    const outline = within(screen.getByTestId('site-contents-outline'));
    const field = outline.getByTestId('site-outline-filter');
    await fireEvent.input(field, { target: { value: 'ES' } });
    const listed = () => outline.queryAllByRole('button').map((one) => one.textContent.trim());
    expect(listed()).toEqual(['Tuesday', 'Wednesday']);
    await fireEvent.keyDown(field, { key: 'Enter' });
    await waitFor(() => {
      expect(scrolled).toEqual(['Tuesday']);
    });
    expect(screen.getByTestId('site-contents-toggle')).toHaveAttribute('aria-expanded', 'false');
    expect(screen.getByRole('heading', { name: /^Tuesday/ })).toHaveFocus();
    expect(location.pathname).toBe('/s/handbook');
    await click('site-contents-toggle');
    await fireEvent.input(field, { target: { value: 'none' } });
    expect(outline.getByRole('status')).toHaveTextContent('No heading has these words.');
    await fireEvent.keyDown(field, { key: 'Escape' });
    expect(listed()).toEqual(WEEK);
  });

  it('has no field to narrow fewer than six sections', async () => {
    await openSite('/s/handbook/p1', {}, doc(...(PLAN.content ?? []).slice(0, 10)));
    await drawn('Welcome');
    const outline = within(await screen.findByTestId('site-contents-outline'));
    expect(outline.getAllByRole('button', { hidden: true })).toHaveLength(5);
    expect(outline.queryByTestId('site-outline-filter')).toBeNull();
  });

  it('is found with the words marked, and remembers them for where it opens', async () => {
    const reader = {
      page: (_: string, id: string) => Promise.resolve({ id, title: '', icon: '', body: PLAN }),
      search: () =>
        Promise.resolve([{ id: 'p2', title: 'Tools <b>', snippet: 'The tools of the week' }]),
    } as unknown as SiteReader;
    const view = new SiteView(() => Promise.resolve(reader));
    const onpick = vi.fn((id: string) => void view.openPage('handbook', id));
    const hrefOf = (id: string) => `/s/handbook/${id}`;
    render(SiteSearchDialog, { open: true, view, slug: 'handbook', hrefOf, onpick });
    await fireEvent.input(await screen.findByTestId('site-search-input'), {
      target: { value: 'week tools' },
    });
    const hit = await screen.findByTestId('site-search-hit');
    expect([...hit.querySelectorAll('mark')].map((mark) => mark.textContent)).toEqual([
      'Tools',
      'tools',
      'week',
    ]);
    expect(hit).toHaveTextContent('Tools <b>');
    // Typed and not found yet: the page still listed was found by the words before.
    await type('site-search-input', 'other');
    expect(hit.querySelectorAll('mark')).toHaveLength(3);
    await fireEvent.click(hit);
    expect(onpick).toHaveBeenCalledExactlyOnceWith('p2');
    await waitFor(() => {
      expect(view.sought).toEqual({ id: 'p2', words: ['week', 'tools'] });
    });
    await view.openPage('handbook', 'p3');
    view.seek('p2', ['week']);
    expect(view.sought).toBeUndefined();
  });
});

describe('an intake form', () => {
  const asked = (propertyId: string, label: string, type: AskedType, required = false) => ({
    ...{ propertyId, label, type, required, helpText: '', options: [] },
  });
  const URGENT = asked('urgent', 'Urgent', 'checkbox');
  const FORM: PublicForm = {
    title: 'Report',
    description: '',
    titleFieldLabel: 'Summary',
    submitLabel: '',
    thankYouMessage: '',
    consentRequired: true,
    consentText: 'You may write back.',
    consentDigest: 'a'.repeat(64),
    fields: [asked('mail', 'Mail', 'email', true), asked('day', 'Day', 'date'), URGENT],
  };
  const KEY = 'fvoci:intake-draft:secret';
  const stored = () => JSON.parse(sessionStorage.getItem(KEY) ?? 'null') as unknown;
  const thanked = () => Promise.resolve({ thankYouMessage: '' });

  async function opened(submit = thanked): Promise<void> {
    const forms = { read: () => Promise.resolve(FORM), submit };
    render(FormApp, { forms: Promise.resolve(forms), token: 'secret' });
    await screen.findByTestId('intake-form');
  }

  it('counts the answers it needs, and moves to the first one missing', async () => {
    await opened();
    const bar = screen.getByRole('progressbar', { name: 'Required answers' });
    expect(bar).toHaveAttribute('aria-valuetext', '0 of 3 required');
    await type('intake-title', 'Broken');
    expect(bar).toHaveAttribute('aria-valuenow', '1');
    await click('intake-submit');
    await waitFor(() => {
      expect(screen.getByLabelText(/^Mail/)).toHaveFocus();
    });
  });

  it('keeps what is typed for the tab alone, and never the consent', async () => {
    await opened();
    expect(sessionStorage.getItem(KEY)).toBeNull();
    await type('intake-title', 'Broken');
    await fireEvent.input(screen.getByLabelText(/^Mail/), { target: { value: 'ada@x.test' } });
    await click('intake-consent');
    const kept = stored();
    expect(kept).toEqual({
      savedAt: expect.any(Number) as number,
      title: 'Broken',
      note: '',
      answers: { mail: { type: 'email', answer: 'ada@x.test' } },
    });
    expect(localStorage).toHaveLength(0);

    cleanup();
    vi.spyOn(Date, 'now').mockReturnValue(Date.now() + HOUR / 2);
    await opened();
    // The region is there first, and then says so.
    expect(screen.getByTestId('intake-draft')).toHaveTextContent(/^$/);
    await waitFor(() => {
      expect(screen.getByTestId('intake-draft')).toHaveTextContent(/^Draft restored$/);
    });
    // Opened again it is no newer.
    expect(stored()).toEqual(kept);
    expect(screen.getByTestId('intake-title')).toHaveValue('Broken');
    expect(screen.getByLabelText(/^Mail/)).toHaveValue('ada@x.test');
    expect(screen.getByTestId('intake-consent')).not.toBeChecked();
    await click('intake-draft-clear');
    expect(sessionStorage.getItem(KEY)).toBeNull();
    expect(screen.queryByTestId('intake-draft-clear')).toBeNull();
    await waitFor(() => {
      expect(screen.getByTestId('intake-title')).toHaveFocus();
    });
    expect(screen.getByTestId('intake-title')).toHaveValue('');
  });

  it('is no draft while nothing is filled in', async () => {
    await opened();
    await type('intake-title', '  ');
    await fireEvent.click(screen.getByLabelText('Urgent'));
    expect(stored()).toMatchObject({ answers: { urgent: { answer: 'true' } } });
    await fireEvent.click(screen.getByLabelText('Urgent'));
    expect(stored()).toBeNull();
  });

  it.each([
    ['of other questions', 0, { mail: { type: 'multiSelect', answer: ['x'] }, gone: 'y' }],
    ['of a text that is asked as a date now', 0, { day: { type: 'text', answer: 'next week' } }],
    ['older than an hour', HOUR + 1, { mail: { type: 'email', answer: 'ada@x.test' } }],
  ])('has no draft back %s', async (_, age, answers) => {
    const savedAt = Date.now() - age;
    sessionStorage.setItem(KEY, JSON.stringify({ savedAt, title: '', note: '', answers }));
    await opened();
    await new Promise(requestAnimationFrame);
    expect(screen.queryByTestId('intake-draft-clear')).toBeNull();
    expect(screen.getByTestId('intake-progress')).toHaveAttribute('aria-valuenow', '0');
    expect(stored()).toBeNull();
  });

  it('is held still while it is sent, and forgets only what was sent', async () => {
    const answers = { mail: { type: 'email', answer: 'ada@x.test' } };
    const draft = { savedAt: Date.now(), title: 'Broken', note: '', answers };
    for (const correction of [undefined, 'Corrected']) {
      sessionStorage.setItem(KEY, JSON.stringify(draft));
      const received = held<{ thankYouMessage: string }>();
      await opened(() => received.promise);
      await screen.findByTestId('intake-draft-clear');
      await click('intake-consent');
      await click('intake-submit');
      for (const id of ['title', 'draft-clear', 'note', 'consent']) {
        expect(screen.getByTestId(`intake-${id}`)).toBeDisabled();
      }
      expect(screen.getByLabelText(/^Mail/)).toBeDisabled();
      // As another form of this address would, in the same tab: no person can here.
      if (correction) await type('intake-title', correction);
      received.answer({ thankYouMessage: '' });
      await screen.findByTestId('intake-thanks');
      if (correction) expect(stored()).toMatchObject({ title: correction });
      else expect(stored()).toBeNull();
      cleanup();
    }
  });

  it('is previewed as its editor has it, and sends and saves nothing', async () => {
    const onSave = vi.fn(() => Promise.resolve());
    const board = { cardProperties: [] } as unknown as Container;
    render(FormEditorSheet, { open: true, board, form: undefined, onSave });
    await fireEvent.input(await screen.findByTestId('form-editor-title'), {
      target: { value: 'Ask us' },
    });
    await click('form-editor-preview');
    const preview = within(screen.getByTestId('form-preview'));
    expect(preview.getByRole('heading', { name: 'Ask us' })).toBeInTheDocument();
    expect(screen.getByTestId('form-editor-save')).not.toBeVisible();
    await type('intake-title', 'Hello');
    await click('intake-submit');
    expect(await preview.findByTestId('intake-thanks')).toBeInTheDocument();
    expect(onSave).not.toHaveBeenCalled();
    expect(sessionStorage).toHaveLength(0);
    await click('form-editor-edit');
    expect(screen.getByTestId('form-editor-title')).toHaveValue('Ask us');
  });

  it('is previewed with its rules, and left for what is wrong with it', async () => {
    const board = {
      cardProperties: [
        { id: 'kind', name: 'Kind', type: 'select', options: [{ id: 'bug', label: 'Bug' }] },
        { id: 'steps', name: 'Steps', type: 'text', options: [] },
      ],
    } as unknown as Container;
    const form = {
      ...{ id: 'f1', title: 'Ask us', description: '', titleFieldLabel: '', submitLabel: '' },
      ...{ thankYouMessage: '', consentRequired: false, consentText: '', defaultProperties: {} },
      fields: [
        { propertyId: 'kind', label: '' },
        { propertyId: 'steps', label: '', showWhen: { propertyId: 'kind', equalsOptionId: 'bug' } },
      ],
    } as unknown as BoardForm;
    const saved = held<undefined>();
    const props = { open: true, board, form, onSave: () => saved.promise };
    const { rerender } = render(FormEditorSheet, props);
    await click('form-editor-save');
    await click('form-editor-preview');
    const preview = within(screen.getByTestId('form-preview'));
    expect(preview.queryByLabelText('Steps')).toBeNull();
    await fireEvent.change(preview.getByLabelText('Kind'), { target: { value: 'bug' } });
    expect(preview.getByLabelText('Steps')).toBeInTheDocument();
    saved.refuse(new Error('no answer'));
    await waitFor(() => {
      expect(screen.getByTestId('form-editor-save')).toBeVisible();
    });
    expect(screen.getByRole('alert')).not.toBeEmptyDOMElement();

    await click('form-editor-preview');
    await rerender({ form: { ...form, id: 'f2' } });
    expect(screen.getByTestId('form-editor-save')).toBeVisible();
  });
});

describe('a booking page', () => {
  const FIRST = Date.UTC(2026, 11, 14, 1);
  const half = (start: number) => ({ start, end: start + HOUR / 2 });
  const booked = (id: string, slotStart: number, guestName: string): BookedSlot => ({
    ...{ id, pageId: 'p1', slotStart, slotEnd: slotStart + HOUR / 2, guestName, cardId: 'c' },
    ...{ guestEmail: `${id}@example.com`, note: '', status: 'booked', createdAt: 1 },
  });
  const hosted = (slots: BookedSlot[]) => {
    const calls = () =>
      Promise.resolve({
        slots: () => Promise.resolve(slots),
        cancel: () => Promise.resolve({ ...slots[0], status: 'cancelled' }),
      } as unknown as Bookings);
    const context = { locale: 'en', timeZone: 'UTC', hourCycle: 'h23' as const };
    render(BookedSlots, {
      props: { calls, workspaceId: 'w', pageId: 'p1', context, title: 'Thesis' },
    });
  };

  it('is read on both clocks, its days a press away, and what was booked is copied', async () => {
    setRegionalSettings({
      ...DEFAULT_REGIONAL_SETTINGS,
      timeZone: 'America/New_York',
      hourCycle: 'h23',
    });
    const page = {
      title: 'Office hours',
      description: '',
      timeZone: 'Asia/Seoul',
      slotMinutes: 30,
      slots: [half(FIRST), half(FIRST + 5 * HOUR), half(FIRST + 6 * HOUR)],
    };
    const { timeZone } = page;
    const bookings: PublicBookings = {
      read: () => Promise.resolve(page),
      claim: (_, { slotStart }) =>
        Promise.resolve({ id: 'b1', slotStart, slotEnd: slotStart + HOUR / 2, timeZone }),
    };
    render(BookingApp, { bookings: Promise.resolve(bookings), token: 'secret-token' });
    const days = await screen.findAllByTestId('booking-day');
    expect(days.map((day) => day.textContent.replace(/\s+/g, ' ').trim())).toEqual([
      'Sun December 13 1 open',
      'Mon December 14 2 open',
    ]);
    const [first, second] = days;
    if (!first || !second) throw new Error('two days were offered');
    await fireEvent.click(second);
    expect(screen.getByRole('heading', { name: 'Monday, December 14' })).toHaveFocus();
    expect(scrolled).toEqual(['Monday, December 14']);

    const slot = screen.getByRole('button', { name: '20:00' });
    expect(slot).toHaveAccessibleDescription('Host Mon, 10:00');
    const book = async (at: string) => {
      await fireEvent.click(await screen.findByRole('button', { name: at }));
      await type('booking-name', 'Ada');
      await type('booking-email', 'ada@example.com');
      await fireEvent.submit(screen.getByTestId('booking-form'));
      await fireEvent.click(await screen.findByTestId('booking-copy'));
    };
    const late = held<undefined>();
    copies = () => late.promise;
    await book('20:00');
    expect(copied).toEqual([
      [
        'Office hours',
        'Sunday, December 13, 20:00–20:30, America/New_York (GMT-5)',
        'Host’s time: Monday, December 14, 10:00–10:30, Asia/Seoul (GMT+9)',
      ].join('\n'),
    ]);

    // Refused once another slot is booked, whose copy was not.
    await fireEvent.click(screen.getByRole('button', { name: 'Book another time' }));
    copies = () => Promise.resolve();
    await book('01:00');
    late.refuse(new Error('no'));
    await new Promise(requestAnimationFrame);
    expect(screen.queryByText(/did not let/)).toBeNull();
  });

  it('gives its host the slots booked narrowed, and saves the ones left', async () => {
    const soon = Date.now() + HOUR;
    const saved: Blob[] = [];
    const names: string[] = [];
    vi.spyOn(URL, 'createObjectURL').mockImplementation((blob) => {
      saved.push(blob as Blob);
      return 'blob:saved';
    });
    vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(function (
      this: HTMLAnchorElement,
    ) {
      names.push(this.download);
    });
    hosted([booked('ada', soon, 'Ada'), booked('sky', soon - 48 * HOUR, '하늘')]);
    expect(await screen.findAllByTestId('booked-slot')).toHaveLength(2);
    expect(screen.queryByTestId('booked-latest')).toBeNull();
    const chips = () =>
      within(screen.getByRole('group', { name: 'Which bookings to show' }))
        .getAllByRole('button')
        .map((chip) => chip.textContent.replace(/\s+/g, ' ').trim());
    expect(chips()).toEqual(['Upcoming 1', 'Past 1', 'Cancelled 0', 'All 2']);

    await click('booked-filter-upcoming');
    await click('booked-csv');
    await click('booked-ics');
    expect(names).toEqual(['Thesis – Booked slots.csv', 'Thesis – Booked slots.ics']);
    const [csv, ics] = await Promise.all(saved.map((blob) => blob.text()));
    expect(csv).toContain('"ada@example.com"');
    expect(csv).not.toContain('sky@example.com');
    expect(ics?.match(/BEGIN:VEVENT/g)).toHaveLength(1);

    await click('booked-slot-cancel');
    await waitFor(() => {
      expect(chips()).toEqual(['Upcoming 0', 'Past 1', 'Cancelled 1', 'All 2']);
    });
    expect(screen.getByTestId('booked-no-match')).toBeInTheDocument();
    expect(screen.getByTestId('booked-csv')).toBeDisabled();
    await type('booked-search', '하늘');
    expect(chips()).toEqual(['Upcoming 0', 'Past 1', 'Cancelled 0', 'All 1']);
  });

  it('tells its host where the list has only the latest', async () => {
    hosted(Array.from({ length: 500 }, (_, at) => booked(`g${at}`, FIRST - at * HOUR, 'Ada')));
    expect(await screen.findByTestId('booked-latest')).toHaveTextContent('latest 500 bookings');
  });
});
