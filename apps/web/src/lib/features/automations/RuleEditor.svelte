<!--
  Making or changing a rule of a board: its name, then "when" (what fires it),
  "if" (what the card must be, all of it; none for every card) and "then"
  (what it does, in order). Nothing is sent until "Save"; what the server
  refuses is said above the buttons, by where it is, and the editor stays.
  Saving a rule makes the admin who saves it the one it runs as.
-->
<script lang="ts">
  import ArrowUpIcon from '@lucide/svelte/icons/arrow-up';
  import XIcon from '@lucide/svelte/icons/x';
  import { untrack } from 'svelte';

  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import SubmitButton from '$lib/components/submit-button/SubmitButton.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { PropertyTemplate } from '$lib/logic/wire.ts';
  import type { User } from '$lib/state/backend-model.ts';
  import type {
    Automation,
    AutomationAction,
    AutomationCondition,
    AutomationSettings,
  } from '$lib/state/board-automation-types.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Input } from '$lib/ui/input/index.js';

  import ActionFields from './ActionFields.svelte';
  import Choice from './Choice.svelte';
  import ConditionFields from './ConditionFields.svelte';
  import { automationProblem } from './problems.ts';
  import {
    ACTION_TYPES,
    ACTIONS_MAX,
    actionOf,
    CONDITION_TYPES,
    CONDITIONS_MAX,
    conditionOf,
    kindOf,
    NAME_MAX,
    newRule,
    ruleReady,
  } from './rule-draft.ts';
  import { ACTION_NAMES, CONDITION_NAMES } from './texts.ts';
  import TriggerFields from './TriggerFields.svelte';

  interface Props {
    /** The rule changed; none for a new one. */
    rule: Automation | undefined;
    properties: readonly PropertyTemplate[];
    people: readonly User[];
    hasDue: boolean;
    /** The time zone of a new rule's `today`: the reader's. */
    timeZone: string;
    /** Sends the settings; the editor is left once they are taken. */
    onSave: (settings: AutomationSettings) => Promise<void>;
    onCancel: () => void;
  }

  let { rule, properties, people, hasDue, timeZone, onSave, onCancel }: Props = $props();
  const uid = $props.id();

  function settingsOf(of: Automation | undefined): AutomationSettings {
    if (!of) return newRule(timeZone);
    const { name, enabled, trigger, conditions, actions, timeZone: zone } = of;
    return structuredClone({ name, enabled, trigger, conditions, actions, timeZone: zone });
  }

  // The editor is made anew for each rule it opens on.
  let draft = $state(untrack(() => settingsOf(rule)));
  /** What tells the rows apart as they are added, removed and moved: a part is replaced as it changes. */
  let made = 0;
  const keys = (count: number) => Array.from({ length: count }, () => made++);
  const conditionKeys = $state(untrack(() => keys(draft.conditions.length)));
  const actionKeys = $state(untrack(() => keys(draft.actions.length)));
  let saving = $state(false);
  let failure = $state('');
  const ready = $derived(ruleReady(draft));

  const addable = (kinds: readonly string[], names: Record<string, () => string>, add: string) => [
    { value: '', label: add },
    ...kinds.map((kind) => ({ value: kind, label: names[kind]?.() ?? kind })),
  ];
  const firstPerson = $derived(people[0]?.id ?? '');

  /** What a member of the rule the server refused is called in the editor. */
  function placeOf(pointer: string): string {
    const [, part, index] = pointer.split('/');
    const at = String(Number(index ?? 0) + 1);
    if (part === 'name') return m.automation_name();
    if (part === 'trigger') return m.automation_when();
    if (part === 'conditions') return `${m.automation_if()} ${at}`;
    if (part === 'actions') return `${m.automation_then()} ${at}`;
    return '';
  }

  function moveUp(index: number): void {
    const above = draft.actions[index - 1];
    const here = draft.actions[index];
    const [aboveKey, hereKey] = [actionKeys[index - 1], actionKeys[index]];
    if (!above || !here || aboveKey === undefined || hereKey === undefined) return;
    draft.actions.splice(index - 1, 2, here, above);
    actionKeys.splice(index - 1, 2, hereKey, aboveKey);
  }

  async function save(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (saving || !ready) return;
    saving = true;
    failure = '';
    try {
      const settings = $state.snapshot(draft);
      await onSave({ ...settings, name: settings.name.trim() });
    } catch (error) {
      failure = automationProblem(error, placeOf);
    } finally {
      saving = false;
    }
  }
</script>

<form class="flex min-h-0 flex-1 flex-col" onsubmit={save} data-testid="automation-editor">
  <div class="grid min-h-0 flex-1 content-start gap-5 overflow-y-auto px-4 py-4">
    <h3 class="text-base font-semibold">
      {rule ? m.automation_editor_edit() : m.automation_editor_new()}
    </h3>
    <label class="grid gap-1 text-sm">
      {m.automation_name()}
      <Input
        class="min-h-touch"
        bind:value={draft.name}
        required
        maxlength={NAME_MAX}
        data-testid="automation-name"
      />
    </label>

    <fieldset class="grid gap-3 rounded-lg border p-3">
      <legend class="px-1 text-sm font-semibold">{m.automation_when()}</legend>
      <TriggerFields bind:trigger={draft.trigger} {properties} {hasDue} />
    </fieldset>

    <fieldset class="grid gap-3 rounded-lg border p-3">
      <legend class="px-1 text-sm font-semibold">{m.automation_if()}</legend>
      {#if draft.conditions.length === 0}
        <p class="text-sm text-muted-foreground">{m.automation_every_card()}</p>
      {/if}
      {#each draft.conditions as condition, index (conditionKeys[index])}
        <div class="flex items-start gap-2 border-b pb-3">
          <div class="min-w-0 flex-1">
            <ConditionFields
              {condition}
              {properties}
              {people}
              number={index + 1}
              onChange={(changed: AutomationCondition) => {
                draft.conditions[index] = changed;
              }}
            />
          </div>
          <IconButton
            label={m.automation_remove_condition({ number: String(index + 1) })}
            onclick={() => {
              draft.conditions.splice(index, 1);
              conditionKeys.splice(index, 1);
            }}
          >
            <XIcon aria-hidden="true" />
          </IconButton>
        </div>
      {/each}
      {#if draft.conditions.length < CONDITIONS_MAX}
        <Choice
          label={m.automation_add_condition()}
          value=""
          options={addable(CONDITION_TYPES, CONDITION_NAMES, m.automation_add_condition())}
          testId="automation-add-condition"
          onchange={(value: string) => {
            const type = kindOf(CONDITION_TYPES, value);
            if (!type) return;
            draft.conditions.push(conditionOf(type, properties, firstPerson));
            conditionKeys.push(made++);
          }}
        />
      {/if}
    </fieldset>

    <fieldset class="grid gap-3 rounded-lg border p-3">
      <legend class="px-1 text-sm font-semibold">{m.automation_then()}</legend>
      {#each draft.actions as action, index (actionKeys[index])}
        <div class="flex items-start gap-2 border-b pb-3">
          <div class="min-w-0 flex-1">
            <ActionFields
              {action}
              {properties}
              {people}
              number={index + 1}
              onChange={(changed: AutomationAction) => {
                draft.actions[index] = changed;
              }}
            />
          </div>
          <div class="flex flex-col">
            {#if draft.actions.length > 1}
              <IconButton
                label={m.automation_remove_action({ number: String(index + 1) })}
                onclick={() => {
                  draft.actions.splice(index, 1);
                  actionKeys.splice(index, 1);
                }}
              >
                <XIcon aria-hidden="true" />
              </IconButton>
            {/if}
            {#if index > 0}
              <IconButton
                label={m.automation_action_up({ number: String(index + 1) })}
                onclick={() => {
                  moveUp(index);
                }}
              >
                <ArrowUpIcon aria-hidden="true" />
              </IconButton>
            {/if}
          </div>
        </div>
      {/each}
      {#if draft.actions.length < ACTIONS_MAX}
        <Choice
          label={m.automation_add_action()}
          value=""
          options={addable(ACTION_TYPES, ACTION_NAMES, m.automation_add_action())}
          testId="automation-add-action"
          onchange={(value: string) => {
            const type = kindOf(ACTION_TYPES, value);
            if (!type) return;
            draft.actions.push(actionOf(type, properties, firstPerson));
            actionKeys.push(made++);
          }}
        />
      {/if}
    </fieldset>
  </div>
  <div class="grid gap-2 border-t px-4 py-3">
    <p id={`${uid}-failure`} class="text-sm text-destructive empty:hidden" role="alert">
      {failure}
    </p>
    <div class="flex justify-end gap-2">
      <!-- While it saves, the editor waits for the answer, which may refuse the rule. -->
      <Button variant="outline" class="min-h-touch" disabled={saving} onclick={onCancel}>
        {m.automation_cancel()}
      </Button>
      <SubmitButton working={saving} disabled={!ready} testId="automation-save">
        {m.automation_save()}
      </SubmitButton>
    </div>
  </div>
</form>
