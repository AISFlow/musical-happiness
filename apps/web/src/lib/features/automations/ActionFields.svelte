<!--
  One action of a rule ("then"): its kind, and what the kind asks for (the
  column, the property and its value or date, the person, the words of the
  comment, who is told).
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { userDisplayName } from '$lib/logic/users.ts';
  import type { PropertyTemplate } from '$lib/logic/wire.ts';
  import type { User } from '$lib/state/backend-model.ts';
  import type { AutomationAction } from '$lib/state/board-automation-types.ts';
  import { Textarea } from '$lib/ui/textarea/index.js';

  import Choice from './Choice.svelte';
  import {
    ACTION_TYPES,
    actionOf,
    fits,
    kindOf,
    NOTIFY_MAX,
    TEXT_MAX,
    valueFor,
  } from './rule-draft.ts';
  import { ACTION_NAMES } from './texts.ts';
  import DaysField from './DaysField.svelte';
  import ValueField from './ValueField.svelte';

  interface Props {
    action: AutomationAction;
    properties: readonly PropertyTemplate[];
    people: readonly User[];
    /** Resolves a stored user identifier that is not in `people`. */
    personName: (userId: string) => string;
    /** Its place among the actions, from 1, which its fields are named by. */
    number: number;
    /** Takes the action as it is changed. */
    onChange: (action: AutomationAction) => void;
  }

  let { action, properties, people, personName, number, onChange }: Props = $props();

  const kinds = ACTION_TYPES.map((type) => ({ value: type, label: ACTION_NAMES[type]() }));
  const persons = $derived(
    people.map((user) => ({ value: user.id, label: userDisplayName(user) })),
  );
  const of = (fit: (property: PropertyTemplate) => boolean) =>
    properties.filter(fit).map((property) => ({ value: property.id, label: property.name }));
  const property = (id: string) => properties.find((one) => one.id === id);
  const dates = [
    { value: 'today', label: m.automation_date_today() },
    { value: 'now', label: m.automation_date_now() },
  ];
</script>

{#snippet column(at: Extract<AutomationAction, { type: 'moveToColumn' }>)}
  <Choice
    label={m.automation_property()}
    testId="automation-action-property"
    value={at.propertyId}
    options={of(fits.column)}
    onchange={(propertyId: string) => {
      onChange({ ...at, propertyId, optionId: property(propertyId)?.options[0]?.id ?? '' });
    }}
  />
  <ValueField
    property={property(at.propertyId)}
    label={m.automation_column()}
    value={at.optionId}
    testId="automation-action-column"
    onchange={(optionId: string) => {
      onChange({ ...at, optionId });
    }}
  />
{/snippet}

{#snippet set(at: Extract<AutomationAction, { type: 'setProperty' }>)}
  {@const value = at.value}
  <Choice
    label={m.automation_property()}
    testId="automation-action-property"
    value={at.propertyId}
    options={of(fits.set)}
    onchange={(propertyId: string) => {
      onChange({ ...at, propertyId, value: valueFor(property(propertyId)) });
    }}
  />
  {#if value.kind === 'now' || value.kind === 'today'}
    <Choice
      label={m.automation_value()}
      value={value.kind}
      options={dates}
      testId="automation-action-date"
      onchange={(kind: string) => {
        onChange({ ...at, value: kind === 'now' ? { kind: 'now' } : { kind: 'today', days: 0 } });
      }}
    />
    {#if value.kind === 'today'}
      {#key at.propertyId}
        <DaysField
          days={value.days}
          onchange={(days: number) => {
            onChange({ ...at, value: { kind: 'today', days } });
          }}
        />
      {/key}
    {/if}
  {:else}
    <ValueField
      property={property(at.propertyId)}
      label={m.automation_value()}
      value={value.kind === 'option' ? value.optionId : value.text}
      testId="automation-action-value"
      onchange={(chosen: string) => {
        onChange({
          ...at,
          value:
            value.kind === 'option'
              ? { kind: 'option', optionId: chosen }
              : { kind: 'text', text: chosen },
        });
      }}
    />
  {/if}
{/snippet}

{#snippet notify(at: Extract<AutomationAction, { type: 'notifyUsers' }>)}
  {@const chosen = at.userIds ?? []}
  {@const known = new Set(persons.map((person) => person.value))}
  {@const extra = [...new Set(chosen)].filter((id) => !known.has(id))}
  {@const listed = [...persons, ...extra.map((id) => ({ value: id, label: personName(id) }))]}
  {@const atLimit = chosen.length >= NOTIFY_MAX}
  <fieldset class="grid gap-1 text-sm">
    <legend class="mb-1">{ACTION_NAMES.notifyUsers()}</legend>
    <label class="flex min-h-touch items-center gap-2 text-sm">
      <input
        type="checkbox"
        class="size-4 accent-primary"
        checked={at.assignees === true}
        onchange={(event) => {
          onChange({ ...at, assignees: event.currentTarget.checked });
        }}
      />
      {m.automation_notify_assignees()}
    </label>
    {#each listed as person (person.value)}
      {@const picked = chosen.includes(person.value)}
      <label class="flex min-h-touch items-center gap-2 text-sm">
        <input
          type="checkbox"
          class="size-4 accent-primary"
          checked={picked}
          disabled={atLimit && !picked}
          onchange={(event) => {
            const others = chosen.filter((id) => id !== person.value);
            onChange({
              ...at,
              userIds: event.currentTarget.checked ? [...others, person.value] : others,
            });
          }}
        />
        {person.label}
      </label>
    {/each}
    {#if atLimit}
      <p class="text-xs text-muted-foreground" data-testid="automation-notify-limit">
        {m.automation_notify_limit({ max: String(NOTIFY_MAX) })}
      </p>
    {/if}
  </fieldset>
{/snippet}

<div class="grid gap-3" role="group" aria-label={`${m.automation_then()} ${number}`}>
  <Choice
    label={m.automation_kind()}
    value={action.type}
    options={kinds}
    testId="automation-action"
    onchange={(value: string) => {
      const type = kindOf(ACTION_TYPES, value);
      if (type) onChange(actionOf(type, properties, people[0]?.id ?? ''));
    }}
  />
  {#if action.type === 'moveToColumn'}
    {#if of(fits.column).length === 0}
      <p class="text-sm text-muted-foreground">{m.automation_no_property()}</p>
    {:else}
      {@render column(action)}
    {/if}
  {:else if action.type === 'setProperty'}
    {@render set(action)}
  {:else if action.type === 'clearProperty'}
    <Choice
      label={m.automation_property()}
      testId="automation-action-property"
      value={action.propertyId}
      options={of(fits.any)}
      onchange={(propertyId: string) => {
        onChange({ type: 'clearProperty', propertyId });
      }}
    />
  {:else if action.type === 'addAssignee' || action.type === 'removeAssignee'}
    {@const at = action}
    {#if of(fits.people).length === 0}
      <p class="text-sm text-muted-foreground">{m.automation_no_property()}</p>
    {:else}
      <Choice
        label={m.automation_property()}
        testId="automation-action-property"
        value={at.propertyId}
        options={of(fits.people)}
        onchange={(propertyId: string) => {
          onChange({ ...at, propertyId });
        }}
      />
      <Choice
        label={m.automation_person()}
        value={at.userId}
        options={persons}
        onchange={(userId: string) => {
          onChange({ ...at, userId });
        }}
      />
    {/if}
  {:else if action.type === 'addComment'}
    {@const at = action}
    <label class="grid gap-1 text-sm">
      {m.automation_comment_text()}
      <Textarea
        class="min-h-16 text-base fine:md:text-sm"
        value={at.text}
        maxlength={TEXT_MAX}
        data-testid="automation-action-comment"
        oninput={(event: Event & { currentTarget: HTMLTextAreaElement }) => {
          onChange({ ...at, text: event.currentTarget.value });
        }}
      />
    </label>
  {:else}
    {@render notify(action)}
  {/if}
</div>
