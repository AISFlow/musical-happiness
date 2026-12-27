<!--
  When a question of an intake form is shown, as its board's admin sets it:
  always, or by rules on the answers to earlier questions, each a question,
  what is asked of its answer and, where that compares, with what. From two
  rules on, whether all of them have to hold or any is enough. A rule of
  another question starts anew from what may be asked of that one. What a rule
  names that went from the board is told as gone, until another is picked.
-->
<script lang="ts">
  import PlusIcon from '@lucide/svelte/icons/plus';
  import XIcon from '@lucide/svelte/icons/x';

  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import {
    CONDITIONS_MAX,
    operatorsOf,
    rulesOf,
    shownBy,
    takesValue,
    type Condition,
    type ConditionMode,
    type ConditionOperator,
    type Shown,
    type ShownBy,
  } from '$lib/logic/intake-form.ts';
  import type { PropertyTemplate } from '$lib/logic/wire.ts';
  import { Button } from '$lib/ui/button/index.js';

  interface Props {
    /** What the question says of when it is shown. */
    shown: Shown;
    /** The questions before it that a rule may ask of, in order, as the form calls them. */
    earlier: readonly { readonly label: string; readonly property: PropertyTemplate }[];
    /** Takes what it says from now on. */
    onChange: (shown: ShownBy) => void;
  }

  let { shown, earlier, onChange }: Props = $props();
  const uid = $props.id();

  const rules = $derived(rulesOf(shown));
  const byId = $derived(new Map(earlier.map(({ property }) => [property.id, property])));

  const SELECT_CLASS =
    'border-input-border min-h-touch w-full min-w-0 rounded-lg border bg-transparent px-2.5 text-base fine:md:text-sm';

  const OPERATORS: Record<ConditionOperator, () => string> = {
    equals: m.boardform_rule_equals,
    notEquals: m.boardform_rule_not_equals,
    includes: m.boardform_rule_includes,
    isNotEmpty: m.boardform_rule_answered,
    isEmpty: m.boardform_rule_unanswered,
  };

  /** What an answer to a question may be compared with. */
  function valuesOf(property: PropertyTemplate | undefined): { id: string; label: string }[] {
    if (property?.type === 'checkbox') {
      return [
        { id: 'true', label: m.boardform_rule_checked() },
        { id: 'false', label: m.boardform_rule_unchecked() },
      ];
    }
    return property?.options ?? [];
  }

  /** What may be asked of a question: a choice that has no options is compared with none. */
  function askedOf(property: PropertyTemplate | undefined): ConditionOperator[] {
    if (!property) return [];
    const compares = valuesOf(property).length > 0;
    return operatorsOf(property.type).filter((operator) => compares || !takesValue(operator));
  }

  /** The rule that asks `operator` of `property`, of the value it had where that still stands. */
  function ruleOf(property: PropertyTemplate, operator: ConditionOperator, was = ''): Condition {
    const values = takesValue(operator) ? valuesOf(property) : [];
    const equalsOptionId = values.some(({ id }) => id === was) ? was : (values[0]?.id ?? '');
    return {
      propertyId: property.id,
      equalsOptionId,
      ...(operator === 'equals' ? {} : { operator }),
    };
  }

  /** The rule a question starts with. */
  function firstRuleOf(property: PropertyTemplate): Condition {
    return ruleOf(property, askedOf(property)[0] ?? 'isNotEmpty');
  }

  function set(next: readonly Condition[], mode: ConditionMode | undefined = shown.conditionMode) {
    onChange(shownBy(next, mode));
  }

  /** Puts `rule`, if there is one, in place of the rule at `at`. */
  function change(at: number, rule: Condition | undefined): void {
    if (rule) set(rules.map((each, index) => (index === at ? rule : each)));
  }

  /** Adds a rule on the nearest question before this one that no rule asks of yet. */
  function add(): void {
    const nearest = earlier.map(({ property }) => property).reverse();
    const property =
      nearest.find(({ id }) => !rules.some((rule) => rule.propertyId === id)) ?? nearest[0];
    if (property && rules.length < CONDITIONS_MAX) set([...rules, firstRuleOf(property)]);
  }
</script>

<div class="grid gap-2 text-sm" role="group" aria-labelledby={`${uid}-when`}>
  <span id={`${uid}-when`}>{m.boardform_show_when()}</span>
  {#if rules.length === 0}
    <p class="text-muted-foreground" data-testid="form-rules-none">{m.boardform_show_always()}</p>
  {:else if rules.length > 1}
    <select
      class={SELECT_CLASS}
      value={shown.conditionMode ?? 'all'}
      aria-label={m.boardform_rule_mode()}
      data-testid="form-rule-mode"
      onchange={(event) => {
        set(rules, event.currentTarget.value === 'any' ? 'any' : 'all');
      }}
    >
      <option value="all">{m.boardform_rule_all()}</option>
      <option value="any">{m.boardform_rule_any()}</option>
    </select>
  {/if}
  {#each rules as rule, at (at)}
    {@const property = byId.get(rule.propertyId)}
    {@const operator = rule.operator ?? 'equals'}
    <div class="grid gap-2 rounded-lg border p-2" data-testid="form-rule">
      <div class="flex items-center gap-1">
        <select
          class={SELECT_CLASS}
          value={rule.propertyId}
          aria-label={m.boardform_rule_question()}
          data-testid="form-rule-question"
          onchange={(event) => {
            const next = byId.get(event.currentTarget.value);
            change(at, next && firstRuleOf(next));
          }}
        >
          {#if !property}
            <option value={rule.propertyId} disabled>{m.boardform_rule_gone()}</option>
          {/if}
          {#each earlier as question (question.property.id)}
            <option value={question.property.id}>{question.label}</option>
          {/each}
        </select>
        <IconButton
          label={m.boardform_rule_remove()}
          data-testid="form-rule-remove"
          onclick={() => {
            set(rules.filter((_, index) => index !== at));
          }}
        >
          <XIcon aria-hidden="true" />
        </IconButton>
      </div>
      <div class="flex gap-2">
        <select
          class={SELECT_CLASS}
          value={operator}
          aria-label={m.boardform_rule_operator()}
          data-testid="form-rule-operator"
          onchange={(event) => {
            const next = askedOf(property).find((one) => one === event.currentTarget.value);
            change(at, property && next && ruleOf(property, next, rule.equalsOptionId));
          }}
        >
          {#if !askedOf(property).includes(operator)}
            <option value={operator} disabled>{OPERATORS[operator]()}</option>
          {/if}
          {#each askedOf(property) as one (one)}
            <option value={one}>{OPERATORS[one]()}</option>
          {/each}
        </select>
        {#if takesValue(operator)}
          <select
            class={SELECT_CLASS}
            value={rule.equalsOptionId}
            aria-label={m.boardform_rule_value()}
            data-testid="form-rule-value"
            onchange={(event) => {
              change(at, property && ruleOf(property, operator, event.currentTarget.value));
            }}
          >
            {#if !valuesOf(property).some(({ id }) => id === rule.equalsOptionId)}
              <option value={rule.equalsOptionId} disabled>{m.boardform_rule_gone()}</option>
            {/if}
            {#each valuesOf(property) as value (value.id)}
              <option value={value.id}>{value.label}</option>
            {/each}
          </select>
        {/if}
      </div>
    </div>
  {/each}
  {#if earlier.length > 0 && rules.length < CONDITIONS_MAX}
    <Button
      variant="outline"
      size="sm"
      class="justify-self-start roomy:min-h-touch"
      data-testid="form-rule-add"
      onclick={add}
    >
      <PlusIcon aria-hidden="true" />
      {m.boardform_rule_add()}
    </Button>
  {/if}
</div>
