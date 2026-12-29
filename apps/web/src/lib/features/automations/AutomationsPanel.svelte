<!--
  The rules of a board for its admins, inside the sheet: each rule with its
  "when … if … then …", whether it runs (a switch that shows what the server
  holds), why it is paused, and to change it, read its log or delete it (asked
  first); a new rule; trying the rules on a card. One screen at a time: the
  list, a rule's editor, its log, or the trial, each but the list with a way
  back. What of the rules may not do what it seems to (two that write the same
  property, one that waits for what another does) is said over the list, and
  marked on each rule it is about. The rules are read as the sheet opens. The
  switch of one rule sends its changes one after another, each once the one
  before is answered, so that its last answer is its last change.
-->
<script lang="ts" module>
  /** Active panels per board, notified when a late write from a closed sheet finishes. */
  // eslint-disable-next-line svelte/prefer-svelte-reactivity -- callback registry, never shown
  const boardListeners = new Map<string, Set<() => void>>();

  function subscribeBoard(key: string, reload: () => void): () => void {
    let listeners = boardListeners.get(key);
    if (!listeners) {
      // eslint-disable-next-line svelte/prefer-svelte-reactivity -- callback registry, never shown
      listeners = new Set();
      boardListeners.set(key, listeners);
    }
    listeners.add(reload);
    return () => {
      listeners.delete(reload);
      if (listeners.size === 0) boardListeners.delete(key);
    };
  }

  function notifyBoard(key: string, skip?: () => void): void {
    const listeners = boardListeners.get(key);
    if (!listeners) return;
    for (const reload of listeners) {
      if (reload !== skip) reload();
    }
  }
</script>

<script lang="ts">
  import ArrowLeftIcon from '@lucide/svelte/icons/arrow-left';
  import FlaskConicalIcon from '@lucide/svelte/icons/flask-conical';
  import HistoryIcon from '@lucide/svelte/icons/history';
  import PencilIcon from '@lucide/svelte/icons/pencil';
  import PlusIcon from '@lucide/svelte/icons/plus';
  import Trash2Icon from '@lucide/svelte/icons/trash-2';
  import { untrack } from 'svelte';

  import ConfirmDialog from '$lib/components/confirm/ConfirmDialog.svelte';
  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { closeOnBack } from '$lib/layout/back.svelte.ts';
  import type { DisplayContext } from '$lib/logic/format.ts';
  import type { BoardStore } from '$lib/state/board.svelte.ts';
  import type {
    Automation,
    AutomationSettings,
    BoardAutomations,
  } from '$lib/state/board-automation-types.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';
  import { Badge } from '$lib/ui/badge/index.js';
  import { Button } from '$lib/ui/button/index.js';
  import { Switch } from '$lib/ui/switch/index.js';

  import DryRunPanel from './DryRunPanel.svelte';
  import { NOTICE_NAMES } from './notice-texts.ts';
  import { presetsFor } from './presets.ts';
  import { automationProblem } from './problems.ts';
  import { ruleNotices } from './rule-conflicts.ts';
  import { AUTOMATIONS_MAX, changeOf, namesOf, ruleSummary } from './rule-draft.ts';
  import RuleEditor from './RuleEditor.svelte';
  import RuleNotices from './RuleNotices.svelte';
  import RuleRuns from './RuleRuns.svelte';

  interface Props {
    workspace: Workspace;
    board: BoardStore;
  }

  let { workspace, board }: Props = $props();

  type Screen =
    | { kind: 'list' }
    | { kind: 'edit'; rule: Automation | undefined }
    | { kind: 'runs'; rule: Automation }
    | { kind: 'try' };
  let screen = $state.raw<Screen>({ kind: 'list' });
  let rules = $state.raw<Automation[]>([]);
  let loaded = $state(false);
  let loadFailed = $state(false);
  let loadSeq = 0;
  let failure = $state('');
  let deleting = $state.raw<Automation>();
  let askOpen = $state(false);
  // Over the sheet, the question has an entry of its own that "back" closes first.
  closeOnBack(
    () => askOpen,
    () => {
      askOpen = false;
    },
  );
  /** The last change sent of each rule, which its next one waits for. */
  // eslint-disable-next-line svelte/prefer-svelte-reactivity -- consulted, never shown
  const sending = new Map<string, Promise<unknown>>();

  const workspaceId = $derived(workspace.info?.id ?? '');
  const container = $derived(board.board);
  const boardId = $derived(container?.id ?? '');
  const properties = $derived(container?.cardProperties ?? []);
  /** The board has a due date: the date property it names, or its first (`duePropertyOf`). */
  const hasDue = $derived(
    properties.some((property) => property.type === 'date' && property.id !== ''),
  );
  const presets = $derived(
    presetsFor({
      properties,
      doneWhen: container?.doneWhen,
      dueDatePropertyId: container?.dueDatePropertyId,
      userId: workspace.me?.id ?? '',
    }),
  );
  const personName = (id: string) => workspace.userName(id) ?? m['centerPanel.unknown-user']();
  const context = $derived<DisplayContext>({
    locale: workspace.locale,
    timeZone: workspace.regional.timeZone,
    hourCycle: workspace.regional.hourCycle,
  });
  const names = $derived(namesOf(properties, personName, context));
  const cards = $derived(board.realCards.map((card) => ({ id: card.id, title: card.title })));
  const notices = $derived(ruleNotices(rules, properties));
  /** The kinds of what is said of a rule, each once. */
  const noticeKinds = (ruleId: string) => [
    ...new Set(
      notices.filter(({ ruleIds }) => ruleIds.some((id) => id === ruleId)).map(({ kind }) => kind),
    ),
  ];
  const boardKey = $derived(`${workspaceId}:${boardId}`);

  async function calls(): Promise<BoardAutomations> {
    const make = workspace.backend.boardAutomations;
    if (!make) throw new Error('the backend has no automations');
    return make();
  }

  async function load(): Promise<void> {
    const token = ++loadSeq;
    loadFailed = false;
    failure = '';
    try {
      const listed = await (await calls()).list(workspaceId, boardId);
      if (token !== loadSeq) return;
      rules = listed;
      loaded = true;
    } catch {
      if (token !== loadSeq) return;
      loadFailed = true;
      failure = m.automation_load_failed();
    }
  }

  const reload = () => {
    void load();
  };

  $effect(() => {
    const key = boardKey;
    const stop = subscribeBoard(key, reload);
    untrack(() => {
      void load();
    });
    return stop;
  });

  function show(next: Screen): void {
    failure = '';
    screen = next;
  }

  function replace(changed: Automation): void {
    rules = rules.some((rule) => rule.id === changed.id)
      ? rules.map((rule) => (rule.id === changed.id ? changed : rule))
      : [...rules, changed];
  }

  /** Sends `change` of the rule `ruleId` once its change before is answered, whatever that was. */
  function inTurn<T>(ruleId: string, change: () => Promise<T>): Promise<T> {
    const sent = (sending.get(ruleId) ?? Promise.resolve()).then(change, change);
    sending.set(ruleId, sent);
    const done = () => {
      if (sending.get(ruleId) === sent) sending.delete(ruleId);
    };
    sent.then(done, done);
    return sent;
  }

  async function toggle(rule: Automation, enabled: boolean): Promise<void> {
    failure = '';
    const key = boardKey;
    try {
      const api = await calls();
      replace(await inTurn(rule.id, () => api.setEnabled(workspaceId, boardId, rule.id, enabled)));
      // What the switch shows is taken: a refusal of a change before it is said no more.
      failure = '';
      notifyBoard(key, reload);
    } catch (error) {
      failure = automationProblem(error);
    }
  }

  async function save(rule: Automation | undefined, settings: AutomationSettings): Promise<void> {
    const at = screen;
    const key = boardKey;
    const api = await calls();
    const saved = rule
      ? await inTurn(rule.id, () => api.update(workspaceId, boardId, rule.id, changeOf(settings)))
      : await api.create(workspaceId, boardId, settings);
    replace(saved);
    failure = '';
    notifyBoard(key, reload);
    // Only the editor that saved is left: one opened since stays as it is.
    if (screen === at) screen = { kind: 'list' };
  }

  async function remove(rule: Automation): Promise<void> {
    failure = '';
    const key = boardKey;
    try {
      const api = await calls();
      await inTurn(rule.id, () => api.remove(workspaceId, boardId, rule.id));
      rules = rules.filter((one) => one.id !== rule.id);
      notifyBoard(key, reload);
    } catch (error) {
      failure = automationProblem(error);
    }
  }
</script>

{#snippet row(rule: Automation)}
  {@const summary = ruleSummary(rule, names)}
  {@const kinds = noticeKinds(rule.id)}
  <li class="grid gap-2 rounded-lg border p-3" data-testid="automation-rule" data-rule-id={rule.id}>
    <div class="flex min-w-0 items-center justify-between gap-2">
      <span class="min-w-0 truncate font-medium">{rule.name}</span>
      <label class="flex min-h-touch shrink-0 items-center justify-center roomy:min-w-touch">
        <span class="sr-only">{m.automation_run_switch({ name: rule.name })}</span>
        <!-- Shows what the server holds: a refused change leaves it as it was. -->
        <Switch
          bind:checked={() => rule.enabled, (enabled: boolean) => void toggle(rule, enabled)}
          data-testid="automation-enabled"
        />
      </label>
    </div>
    {#if rule.enabled && rule.paused}
      <p class="text-sm text-destructive" data-testid="automation-paused">
        {rule.paused === 'ownerLostAccess'
          ? m.automation_paused_owner()
          : m.automation_paused_stale()}
      </p>
    {/if}
    {#if kinds.length > 0}
      <p class="flex flex-wrap gap-1">
        {#each kinds as kind (kind)}
          <Badge variant="outline" data-testid="automation-notice-chip" data-notice={kind}>
            {NOTICE_NAMES[kind]()}
          </Badge>
        {/each}
      </p>
    {/if}
    <dl class="grid gap-1 text-sm">
      <div class="flex min-w-0 gap-2">
        <dt class="shrink-0 font-medium">{m.automation_when()}</dt>
        <dd class="min-w-0 break-words text-muted-foreground">{summary.when}</dd>
      </div>
      <div class="flex min-w-0 gap-2">
        <dt class="shrink-0 font-medium">{m.automation_if()}</dt>
        <dd class="min-w-0 break-words text-muted-foreground">{summary.if}</dd>
      </div>
      <div class="flex min-w-0 gap-2">
        <dt class="shrink-0 font-medium">{m.automation_then()}</dt>
        <dd class="min-w-0 break-words text-muted-foreground">{summary.then}</dd>
      </div>
    </dl>
    <div class="flex flex-wrap items-center justify-end gap-1">
      <IconButton
        label={m.automation_edit({ name: rule.name })}
        data-testid="automation-edit"
        onclick={() => {
          show({ kind: 'edit', rule });
        }}
      >
        <PencilIcon aria-hidden="true" />
      </IconButton>
      <IconButton
        label={m.automation_runs({ name: rule.name })}
        data-testid="automation-runs-open"
        onclick={() => {
          show({ kind: 'runs', rule });
        }}
      >
        <HistoryIcon aria-hidden="true" />
      </IconButton>
      <IconButton
        label={m.automation_delete({ name: rule.name })}
        data-testid="automation-delete"
        onclick={() => {
          deleting = rule;
          askOpen = true;
        }}
      >
        <Trash2Icon aria-hidden="true" />
      </IconButton>
    </div>
  </li>
{/snippet}

{#if screen.kind === 'edit'}
  <RuleEditor
    rule={screen.rule}
    {rules}
    {properties}
    people={board.people}
    {personName}
    {hasDue}
    timeZone={workspace.regional.timeZone}
    locale={workspace.locale}
    {presets}
    onSave={(settings: AutomationSettings) =>
      save(screen.kind === 'edit' ? screen.rule : undefined, settings)}
    onCancel={() => {
      screen = { kind: 'list' };
    }}
  />
{:else}
  <div class="grid min-h-0 flex-1 content-start gap-4 overflow-y-auto px-4 py-4">
    {#if screen.kind === 'list'}
      <p class="text-sm text-muted-foreground">{m.automation_lead()}</p>
      <div class="flex flex-wrap gap-2">
        <Button
          class="min-h-touch"
          disabled={!loaded || loadFailed || rules.length >= AUTOMATIONS_MAX}
          data-testid="automation-new"
          onclick={() => {
            show({ kind: 'edit', rule: undefined });
          }}
        >
          <PlusIcon aria-hidden="true" />
          {m.automation_new()}
        </Button>
        <Button
          variant="outline"
          class="min-h-touch"
          disabled={rules.length === 0}
          data-testid="automation-try"
          onclick={() => {
            show({ kind: 'try' });
          }}
        >
          <FlaskConicalIcon aria-hidden="true" />
          {m.automation_dry_run()}
        </Button>
      </div>
      {#if loaded && !loadFailed && rules.length === 0 && !failure}
        <p class="text-sm text-muted-foreground">{m.automation_empty()}</p>
      {/if}
      <RuleNotices
        {notices}
        ruleName={(id: string) => rules.find((rule) => rule.id === id)?.name ?? ''}
        propertyName={names.property}
        heading="h3"
      />
      <ul class="grid gap-2">
        {#each rules as rule (rule.id)}
          {@render row(rule)}
        {/each}
      </ul>
      <p class="text-sm text-destructive empty:hidden" role="alert">{failure}</p>
      {#if loadFailed}
        <Button
          variant="outline"
          class="min-h-touch justify-self-start"
          data-testid="automation-retry"
          onclick={() => {
            void load();
          }}
        >
          {m.app_retry()}
        </Button>
      {/if}
    {:else}
      <Button
        variant="ghost"
        class="min-h-touch justify-self-start"
        data-testid="automation-back"
        onclick={() => {
          screen = { kind: 'list' };
        }}
      >
        <ArrowLeftIcon aria-hidden="true" />
        {m.automation_back()}
      </Button>
      {#if screen.kind === 'runs'}
        <RuleRuns
          {calls}
          {workspaceId}
          rule={screen.rule}
          {names}
          {context}
          cardTitle={(cardId: string) => {
            const card = board.card(cardId);
            return card ? card.title || m['KanbanCard.untitled']() : undefined;
          }}
        />
      {:else}
        <DryRunPanel {calls} {workspaceId} {boardId} {cards} {names} />
      {/if}
    {/if}
  </div>
{/if}

<ConfirmDialog
  bind:open={askOpen}
  title={m.automation_delete_title()}
  description={m.automation_delete_body({ name: deleting?.name ?? '' })}
  confirmLabel={m.automation_delete_confirm()}
  destructive
  onConfirm={() => {
    if (deleting) void remove(deleting);
  }}
/>
