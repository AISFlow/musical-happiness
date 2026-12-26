<!--
  Between the focus timer and the time log: focus that was not logged as it
  went, each stretch put in the log at a press or let go, and what still runs
  or could not be ended there. A stretch on a thing the log has a timer running
  for would be counted twice, so that timer is offered to be stopped first.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { displayDateTime } from '$lib/logic/format.ts';
  import { blockOf } from '$lib/logic/pomodoro-log.ts';
  import type { FocusRecord } from '$lib/logic/pomodoro-timer.ts';
  import { problemLine } from '$lib/state/problem-line.ts';
  import { Button } from '$lib/ui/button/index.js';

  import type { FocusSession } from './focus-session.svelte.ts';
  import { minutesText } from './plan-text.ts';

  interface Props {
    session: FocusSession;
  }

  let { session }: Props = $props();

  const timer = $derived(session.state);
  const tracker = $derived(session.tracker);
  /** A timer of the log that runs while no focus does, whoever started it. */
  const leftRunning = $derived(timer.status === 'running' ? null : (tracker?.active ?? null));

  let saving = $state<string>();
  let problem = $state('');

  const isRunning = (record: FocusRecord): boolean => {
    const block = blockOf(record.target);
    return block !== undefined && tracker?.isRunningFor(block) === true;
  };

  async function save(record: FocusRecord): Promise<void> {
    if (saving !== undefined) return;
    saving = record.id;
    problem = '';
    try {
      if ((await session.save(record)) === 'elsewhere') problem = m.pomodoro_save_elsewhere();
    } catch (error) {
      problem = problemLine(error, m.pomodoro_save_failed);
    } finally {
      saving = undefined;
    }
  }
</script>

{#if timer.closing.length > 0 && session.closingFailed}
  <div class="flex flex-wrap items-center gap-2 text-xs text-destructive" role="alert">
    <span data-testid="focus-closing-failed">{m.pomodoro_closing_failed()}</span>
    <Button
      variant="outline"
      size="xs"
      class="roomy:min-h-touch"
      onclick={() => void session.closeEntries()}
    >
      {m.app_retry()}
    </Button>
  </div>
{/if}

{#if leftRunning && timer.closing.length === 0}
  <Button
    variant="outline"
    size="sm"
    class="roomy:min-h-touch"
    disabled={tracker?.busy}
    data-testid="focus-stop-log"
    onclick={() => void tracker?.stopTimer()}
  >
    {m.pomodoro_stop_log()}
  </Button>
{/if}

{#if timer.records.length > 0}
  <div class="grid gap-1.5" data-testid="focus-records">
    <h4 class="text-xs font-medium text-muted-foreground">{m.pomodoro_records()}</h4>
    <ul class="grid gap-1.5">
      {#each timer.records as record (record.id)}
        {@const title = session.titleOf(record.target)}
        {@const length = minutesText(Math.round(record.ms / 60_000))}
        <li class="flex flex-wrap items-center gap-2 rounded-md border py-1 pr-1 pl-3">
          <span class="min-w-0 flex-1 basis-32">
            <span class="block truncate text-sm">
              <span class="tabular-nums">{length}</span>{title ? ` · ${title}` : ''}
            </span>
            <span class="block truncate text-xs text-muted-foreground tabular-nums">
              {displayDateTime(record.endedAt, session.display)}
            </span>
          </span>
          <Button
            variant="outline"
            size="sm"
            class="roomy:min-h-touch"
            disabled={saving !== undefined || isRunning(record)}
            title={isRunning(record) ? m.pomodoro_save_running() : undefined}
            data-testid="focus-save"
            onclick={() => void save(record)}
          >
            {m.pomodoro_save()}
          </Button>
          <Button
            variant="ghost"
            size="sm"
            class="roomy:min-h-touch"
            disabled={saving === record.id}
            aria-label={m.pomodoro_dismiss({ length })}
            data-testid="focus-dismiss"
            onclick={() => {
              session.dismiss(record);
            }}
          >
            {m.app_problem_dismiss()}
          </Button>
        </li>
      {/each}
    </ul>
    {#if problem}
      <p class="text-xs text-destructive" role="alert" data-testid="focus-save-problem">
        {problem}
      </p>
    {/if}
  </div>
{/if}
