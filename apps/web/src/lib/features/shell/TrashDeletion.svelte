<!-- Who deleted one in the trash and when, and how long the trash still keeps it. -->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { displayDateTime, relativeTime } from '$lib/logic/format.ts';
  import { trashDaysLeft } from '$lib/logic/trash-days.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';

  interface Props {
    workspace: Workspace;
    item: { deletedBy: string; deletedAt: number };
    leftTestId?: string | undefined;
  }

  let { workspace, item, leftTestId }: Props = $props();

  const by = $derived(
    (item.deletedBy === '' ? undefined : workspace.userName(item.deletedBy)) ??
      m['centerPanel.unknown-user'](),
  );
  const context = $derived({
    locale: workspace.locale,
    timeZone: workspace.regional.timeZone,
    hourCycle: workspace.regional.hourCycle,
  });
  /** How long it has left in the trash, as of when the list was drawn. */
  const left = $derived.by(() => {
    const retention = workspace.trashRetentionDays;
    if (retention === null) return m.shell_trash_kept_indefinitely();
    const days = trashDaysLeft(item.deletedAt, retention, Date.now());
    if (days === 0) return m.shell_trash_left_today();
    return days === 1 ? m.shell_trash_left_one() : m.shell_trash_left_days({ days });
  });
</script>

{m.shell_trash_deleted_by({ name: by })} ·
<time
  datetime={new Date(item.deletedAt).toISOString()}
  title={displayDateTime(item.deletedAt, context)}
>
  {relativeTime(item.deletedAt, workspace.locale)}
</time>
· <span data-testid={leftTestId}>{left}</span>
