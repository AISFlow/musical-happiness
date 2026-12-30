<!--
  Making or changing a rule of a board: its name, then "when" (what fires it),
  "if" (what the card must be, all of it; none for every card) and "then"
  (what it does, in order). Nothing is sent until "Save"; what the server
  refuses is said above the buttons, by where it is, and the editor stays.
  Saving a rule makes the admin who saves it the one it runs as. What the rule
  as it stands will do is said in a sentence under its parts, and under that what
  of it may not go as it seems to, by itself or beside the board's other rules:
  it can be saved all the same. A new rule can start from a template, which fills
  in the parts; a name the admin gave stays, and what the template took the place
  of can be brought back.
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
  import AddPart from './AddPart.svelte';
  import AutomationPresets from './AutomationPresets.svelte';
  import ConditionFields from './ConditionFields.svelte';
  import type { Preset, PresetRule } from './presets.ts';
  import { automationProblem } from './problems.ts';
  import { draftNotices } from './rule-conflicts.ts';
  import {
    ACTION_TYPES,
    ACTIONS_MAX,
    actionOf,
    CONDITION_TYPES,
    CONDITIONS_MAX,
    conditionOf,
    NAME_MAX,
    newRule,
    ruleReady,
  } from './rule-draft.ts';
  import RuleNotices from './RuleNotices.svelte';
  import { ruleSentence, type RuleParts } from './rule-summary.ts';
  import { ACTION_NAMES, CONDITION_NAMES } from './texts.ts';
  import TriggerFields from './TriggerFields.svelte';

  interface Props {
    /** The rule changed; none for a new one. */
    rule: Automation | undefined;
    /** The board's rules, in the order they run. */
    rules: readonly Automation[];
    properties: readonly PropertyTemplate[];
    people: readonly User[];
    personName: (userId: string) => string;
    hasDue: boolean;
    /** The time zone of a new rule's `today`: the reader's. */
    timeZone: string;
    /** The reader's language, for the days and lists of the sentence. */
    locale: string;
    /** The templates a new rule may start from. */
    presets: readonly Preset[];
    /** Sends the settings; the editor is left once they are taken. */
    onSave: (settings: AutomationSettings) => Promise<void>;
    onCancel: () => void;
  }

  let {
    rule,
    rules,
    properties,
    people,
    personName,
    hasDue,
    timeZone,
    locale,
    presets,
    onSave,
    onCancel,
  }: Props = $props();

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
  const notices = $derived(draftNotices(draft, rule?.id, rules, properties));
  /** A rule by its name; the one written here by the name it has now, if it has one. */
  function ruleName(id: string): string {
    const other = rules.find((one) => one.id === id && one.id !== rule?.id);
    return other?.name ?? (draft.name.trim() || rule?.name || m.automation_editor_new());
  }
  const sentence = (of: RuleParts): string => ruleSentence(of, { properties, personName, locale });

  /** The draft as it was made or last filled in, to tell whether anybody has written in it since. */
  let filled = JSON.stringify($state.snapshot(untrack(() => draft)));
  /** The admin wrote the name: no template has filled it in since. */
  let named = false;
  /** What a template took the place of, where somebody had written in it, and whose its name was. */
  let replaced = $state.raw<{ settings: AutomationSettings; named: boolean }>();

  function fill(settings: AutomationSettings): void {
    draft = settings;
    filled = JSON.stringify(settings);
    conditionKeys.splice(0, conditionKeys.length, ...keys(settings.conditions.length));
    actionKeys.splice(0, actionKeys.length, ...keys(settings.actions.length));
    failure = '';
  }

  /** Fills in the parts of a template; its name too, unless the admin gave the rule one. */
  function start(preset: PresetRule): void {
    const before = $state.snapshot(draft);
    const written = JSON.stringify(before) !== filled;
    named &&= before.name.trim() !== '';
    fill({ ...before, ...structuredClone(preset), name: named ? before.name : preset.name });
    // One template after another still leads back to what was written before the first.
    if (written) replaced = { settings: before, named };
  }

  function bringBack(): void {
    if (!replaced) return;
    fill(replaced.settings);
    named = replaced.named;
    replaced = undefined;
    // It is somebody's writing: the next template offers it back again.
    filled = '';
  }

  /** The kinds a part may be added as, each by its name. */
  const kindsOf = <Kind extends string>(
    kinds: readonly Kind[],
    names: Record<Kind, () => string>,
  ) => kinds.map((kind) => ({ value: kind, label: names[kind]() }));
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
    {#if !rule}
      <AutomationPresets
        {presets}
        {sentence}
        onStart={start}
        onUndo={replaced ? bringBack : undefined}
      />
    {/if}
    <label class="grid gap-1 text-sm">
      {m.automation_name()}
      <Input
        class="min-h-touch"
        bind:value={draft.name}
        required
        maxlength={NAME_MAX}
        data-testid="automation-name"
        oninput={() => {
          named = true;
        }}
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
        <AddPart
          label={m.automation_condition_kind()}
          add={m.automation_add_condition()}
          kinds={kindsOf(CONDITION_TYPES, CONDITION_NAMES)}
          testId="automation-add-condition"
          onadd={(type: AutomationCondition['type']) => {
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
              {personName}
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
        <AddPart
          label={m.automation_action_kind()}
          add={m.automation_add_action()}
          kinds={kindsOf(ACTION_TYPES, ACTION_NAMES)}
          testId="automation-add-action"
          onadd={(type: AutomationAction['type']) => {
            draft.actions.push(actionOf(type, properties, firstPerson));
            actionKeys.push(made++);
          }}
        />
      {/if}
    </fieldset>
    <section class="grid gap-1 text-sm" aria-labelledby="{uid}-summary">
      <h4 id="{uid}-summary" class="font-semibold">{m.automations_summary_title()}</h4>
      <p class="min-w-0 break-words text-muted-foreground" data-testid="automation-summary">
        {sentence(draft)}
      </p>
    </section>
    <RuleNotices
      {notices}
      {ruleName}
      propertyName={(id: string) =>
        properties.find((one) => one.id === id)?.name ?? m.automations_gone()}
    />
  </div>
  <div class="grid gap-2 border-t px-4 py-3">
    <p class="text-sm text-destructive empty:hidden" role="alert">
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
