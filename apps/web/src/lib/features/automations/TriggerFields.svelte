<!--
  What fires a rule ("when"): its kind, and what the kind asks for (where a
  new card came from, which property changed and to what, which person
  property). The due date is offered only on a board that has one.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { PropertyTemplate } from '$lib/logic/wire.ts';
  import type { AutomationTrigger } from '$lib/state/board-automation-types.ts';

  import Choice from './Choice.svelte';
  import { fits, kindOf, TRIGGER_TYPES, triggerOf } from './rule-draft.ts';
  import { TRIGGER_NAMES } from './texts.ts';
  import ValueField from './ValueField.svelte';

  interface Props {
    trigger: AutomationTrigger;
    properties: readonly PropertyTemplate[];
    /** The board has a due date. */
    hasDue: boolean;
  }

  let { trigger = $bindable(), properties, hasDue }: Props = $props();

  const kinds = $derived(
    TRIGGER_TYPES.filter((type) => type !== 'dueReached' || hasDue || trigger.type === type).map(
      (type) => ({ value: type, label: TRIGGER_NAMES[type]() }),
    ),
  );
  const changeable = $derived(
    properties.filter(fits.any).map((property) => ({ value: property.id, label: property.name })),
  );
  const people = $derived([
    { value: '', label: m.automation_any_person_property() },
    ...properties
      .filter(fits.people)
      .map((property) => ({ value: property.id, label: property.name })),
  ]);
  const origins = [
    { value: 'anywhere', label: m.automation_from_anywhere() },
    { value: 'form', label: m.automation_from_form() },
  ];
</script>

{#snippet changed(at: Extract<AutomationTrigger, { type: 'propertyChanged' }>)}
  {#if changeable.length === 0}
    <p class="text-sm text-muted-foreground">{m.automation_no_property()}</p>
  {:else}
    <Choice
      label={m.automation_property()}
      value={at.propertyId}
      options={changeable}
      testId="automation-trigger-property"
      onchange={(propertyId: string) => {
        trigger = { type: 'propertyChanged', propertyId };
      }}
    />
    {@const property = properties.find((one) => one.id === at.propertyId)}
    {#if property && fits.compared(property)}
      <ValueField
        {property}
        label={property.type === 'multiSelect'
          ? m.automations_option_added()
          : m.automation_changed_to()}
        value={at.to ?? ''}
        any={m.automation_any_value()}
        testId="automation-trigger-to"
        onchange={(to: string) => {
          trigger = to === '' ? { ...at, to: null } : { ...at, to };
        }}
      />
    {/if}
  {/if}
{/snippet}

<div class="grid gap-3">
  <Choice
    label={m.automation_kind()}
    value={trigger.type}
    options={kinds}
    testId="automation-trigger"
    onchange={(value: string) => {
      const type = kindOf(TRIGGER_TYPES, value);
      if (type) trigger = triggerOf(type, properties);
    }}
  />
  {#if trigger.type === 'cardCreated'}
    <Choice
      label={m.automation_from()}
      value={trigger.from ?? 'anywhere'}
      options={origins}
      onchange={(from: string) => {
        trigger = from === 'form' ? { type: 'cardCreated', from } : { type: 'cardCreated' };
      }}
    />
  {:else if trigger.type === 'propertyChanged'}
    {@render changed(trigger)}
  {:else if trigger.type === 'assigned' || trigger.type === 'unassigned'}
    {@const type = trigger.type}
    <Choice
      label={m.automation_property()}
      value={trigger.propertyId ?? ''}
      options={people}
      onchange={(propertyId: string) => {
        trigger = { type, propertyId: propertyId === '' ? null : propertyId };
      }}
    />
  {/if}
</div>
