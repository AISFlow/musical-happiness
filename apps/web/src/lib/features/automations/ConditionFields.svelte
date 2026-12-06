<!--
  One condition of a rule ("if"): its kind, and what the kind asks for (the
  property and its value, the person among the assignees).
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { userDisplayName } from '$lib/logic/users.ts';
  import type { PropertyTemplate } from '$lib/logic/wire.ts';
  import type { User } from '$lib/state/backend-model.ts';
  import type { AutomationCondition } from '$lib/state/board-automation-types.ts';

  import Choice from './Choice.svelte';
  import { comparedWith, CONDITION_TYPES, conditionOf, fits, kindOf } from './rule-draft.ts';
  import { CONDITION_NAMES } from './texts.ts';
  import ValueField from './ValueField.svelte';

  interface Props {
    condition: AutomationCondition;
    properties: readonly PropertyTemplate[];
    people: readonly User[];
    /** Its place among the conditions, from 1, which its fields are named by. */
    number: number;
    /** Takes the condition as it is changed. */
    onChange: (condition: AutomationCondition) => void;
  }

  let { condition, properties, people, number, onChange }: Props = $props();

  const kinds = CONDITION_TYPES.map((type) => ({ value: type, label: CONDITION_NAMES[type]() }));
  const persons = $derived(
    people.map((user) => ({ value: user.id, label: userDisplayName(user) })),
  );
  const of = (fit: (property: PropertyTemplate) => boolean) =>
    properties.filter(fit).map((property) => ({ value: property.id, label: property.name }));
</script>

{#snippet equals(at: Extract<AutomationCondition, { type: 'propertyEquals' }>)}
  {@const compared = of(fits.compared)}
  {#if compared.length === 0}
    <p class="text-sm text-muted-foreground">{m.automation_no_property()}</p>
  {:else}
    <Choice
      label={m.automation_property()}
      value={at.propertyId}
      options={compared}
      onchange={(propertyId: string) => {
        const property = properties.find((one) => one.id === propertyId);
        onChange({ ...at, propertyId, value: comparedWith(property) });
      }}
    />
    <ValueField
      property={properties.find((one) => one.id === at.propertyId)}
      label={m.automation_value()}
      value={at.value}
      testId="automation-condition-value"
      onchange={(value: string) => {
        onChange({ ...at, value });
      }}
    />
  {/if}
{/snippet}

<div class="grid gap-3" role="group" aria-label={`${m.automation_if()} ${number}`}>
  <Choice
    label={m.automation_kind()}
    value={condition.type}
    options={kinds}
    testId="automation-condition"
    onchange={(value: string) => {
      const type = kindOf(CONDITION_TYPES, value);
      if (type) onChange(conditionOf(type, properties, people[0]?.id ?? ''));
    }}
  />
  {#if condition.type === 'propertyEquals'}
    {@render equals(condition)}
  {:else if condition.type === 'propertyEmpty' || condition.type === 'propertyNotEmpty'}
    {@const type = condition.type}
    <Choice
      label={m.automation_property()}
      value={condition.propertyId}
      options={of(fits.any)}
      onchange={(propertyId: string) => {
        onChange({ type, propertyId });
      }}
    />
  {:else if condition.type === 'assigneeIncludes'}
    {@const at = condition}
    {@const peopleProperties = of(fits.people)}
    {@const staleProperty =
      at.propertyId && !peopleProperties.some((one) => one.value === at.propertyId)
        ? [{ value: at.propertyId, label: at.propertyId }]
        : []}
    <Choice
      label={m.automation_property()}
      testId="automation-condition-property"
      value={at.propertyId ?? ''}
      options={[
        { value: '', label: m.automation_any_person_property() },
        ...peopleProperties,
        ...staleProperty,
      ]}
      onchange={(propertyId: string) => {
        onChange({ ...at, propertyId: propertyId === '' ? null : propertyId });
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
</div>
