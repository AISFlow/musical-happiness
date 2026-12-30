/** How far an intake form is filled in, and the form its editor's preview shows. */
import { describe, expect, it } from 'vitest';

import { formShown } from '$lib/features/forms/form-settings.ts';
import { intakeProgress, type Filled } from '$lib/features/forms/intake-progress.ts';
import type { AskedType } from '$lib/logic/intake-form.ts';
import type { PropertyTemplate } from '$lib/logic/wire.ts';
import type { BoardFormSettings, PublicFormField } from '$lib/state/board-form-types.ts';

const field = (
  propertyId: string,
  type: AskedType,
  more: Partial<PublicFormField> = {},
): PublicFormField => ({
  propertyId,
  label: propertyId,
  helpText: '',
  required: true,
  type,
  options: [],
  ...more,
});

const FIELDS = [
  field('kind', 'select', { required: false }),
  field('a/b', 'text', { showWhen: { propertyId: 'kind', equalsOptionId: 'bug' } }),
  field('tags', 'multiSelect'),
  field('sure', 'checkbox'),
];

describe('how far a form is filled in', () => {
  const progress = (filled: Partial<Filled>, consentRequired = true) =>
    intakeProgress(
      { fields: FIELDS, consentRequired },
      { title: '', answers: {}, consented: false, ...filled },
    );

  it('counts the title and the consent with the questions shown', () => {
    expect(progress({})).toEqual({
      answeredRequired: 0,
      totalRequired: 4,
      percent: 0,
      missing: ['/title', '/values/tags', '/values/sure', '/consentAccepted'],
      firstMissingId: '/title',
    });
    expect(progress({}, false).totalRequired).toBe(3);
  });

  it('asks for a question only while the answers show it', () => {
    const shown = progress({ title: 'A', answers: { kind: 'bug' } });
    expect(shown).toMatchObject({ answeredRequired: 1, totalRequired: 5, percent: 20 });
    expect(shown.firstMissingId).toBe('/values/a~1b');
    const hidden = progress({ title: 'A', answers: { 'a/b': 'typed', kind: 'idea' } });
    expect(hidden).toMatchObject({ answeredRequired: 1, totalRequired: 4 });
  });

  it('takes a blank answer for none, and is whole only with every one', () => {
    const blank = { title: '  ', answers: { tags: [], sure: 'false' }, consented: true };
    expect(progress(blank)).toMatchObject({ answeredRequired: 1, percent: 25 });
    const given = { title: 'A', answers: { tags: ['x'], sure: 'true' }, consented: true };
    expect(progress(given)).toMatchObject({
      answeredRequired: 4,
      percent: 100,
      missing: [],
      firstMissingId: undefined,
    });
  });
});

describe('the form a preview shows', () => {
  const property = (
    id: string,
    type: PropertyTemplate['type'],
    options: string[] = [],
  ): PropertyTemplate => ({
    id,
    name: `The ${id}`,
    type,
    options: options.map((one) => ({ id: one, label: one, color: 'blue' })),
  });
  const PROPERTIES = [property('kind', 'select', ['bug']), property('steps', 'text', ['stray'])];
  const asked = { label: ' ', helpText: '', required: true };
  const BUG = { propertyId: 'kind', equalsOptionId: 'bug' };
  const SETTINGS: BoardFormSettings = {
    title: ' Report ',
    description: '',
    enabled: false,
    submitLabel: '',
    thankYouMessage: 'Thanks',
    titleFieldLabel: '',
    fields: [
      { ...asked, propertyId: 'kind' },
      { ...asked, propertyId: 'steps', label: 'Steps', showWhen: BUG },
      { ...asked, propertyId: 'gone' },
    ],
    defaultProperties: {},
    consentRequired: false,
    consentText: '',
  };

  it('is the one the server would make of the settings', () => {
    const { title, fields } = formShown(SETTINGS, PROPERTIES);
    expect(title).toBe('Report');
    expect(fields).toEqual([
      {
        ...asked,
        propertyId: 'kind',
        label: 'The kind',
        type: 'select',
        options: PROPERTIES[0]?.options,
      },
      { ...asked, propertyId: 'steps', label: 'Steps', type: 'text', options: [], showWhen: BUG },
    ]);
  });
});
