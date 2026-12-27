<!--
  The commands of the palette as options of the list of the search, under the
  headings of their groups; found by what is typed, the nearest first under
  one. One that only goes somewhere is a link, as a place is: ⌘/Ctrl and a
  click open it in a new tab. The focus stays in the field: the row is chosen
  by `active`.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';

  import type { CommandGroup, PaletteCommand } from './palette-host.ts';

  interface Props {
    sections: readonly { group: CommandGroup | undefined; commands: readonly PaletteCommand[] }[];
    /** The rows of the list before these. */
    start: number;
    /** The row chosen, by its place in the whole list. */
    active: number;
    optionId: (index: number) => string;
    onRun: (command: PaletteCommand) => void;
    onPoint: (index: number) => void;
  }

  let { sections, start, active, optionId, onRun, onPoint }: Props = $props();

  const HEADINGS: Record<CommandGroup, () => string> = {
    create: m.command_group_create,
    go: m.command_group_go,
    views: m.command_group_views,
    look: m.command_group_look,
    more: m.command_group_more,
  };

  const places = $derived(
    new Map(
      sections
        .flatMap((section) => section.commands)
        .map((command, at) => [command.id, start + at]),
    ),
  );

  function click(event: MouseEvent, command: PaletteCommand): void {
    const modified = event.metaKey || event.ctrlKey || event.shiftKey || event.altKey;
    if (command.href !== undefined && modified) return;
    event.preventDefault();
    onRun(command);
  }
</script>

{#each sections as { group, commands } (group ?? 'found')}
  {@const heading = group ? HEADINGS[group]() : m.command_mode()}
  <div
    role="group"
    aria-label={heading}
    class="grid gap-0.5"
    data-testid="command-{group ?? 'found'}"
  >
    <div class="px-2 pb-0.5 text-xs font-medium text-muted-foreground" aria-hidden="true">
      {heading}
    </div>
    {#each commands as command (command.id)}
      {@const index = places.get(command.id) ?? 0}
      {@const Icon = command.icon}
      <!-- The field has the keys (`aria-activedescendant`); a press is the pointer's own. -->
      <svelte:element
        this={command.href === undefined ? 'button' : 'a'}
        id={optionId(index)}
        type={command.href === undefined ? 'button' : undefined}
        href={command.href}
        role="option"
        tabindex="-1"
        aria-selected={index === active}
        aria-disabled={command.disabled || undefined}
        data-command={command.id}
        class={[
          'command flex min-h-9 items-center gap-2.5 rounded-md px-2 text-sm outline-none roomy:min-h-touch',
          index === active && 'bg-accent text-accent-foreground',
        ]}
        onclick={(event: MouseEvent) => {
          click(event, command);
        }}
        onmousedown={(event: MouseEvent) => {
          event.preventDefault();
        }}
        onpointermove={() => {
          onPoint(index);
        }}
      >
        <Icon class="size-4 shrink-0 text-muted-foreground" />
        <span class="min-w-0 truncate" data-command-label>{command.label}</span>
        {#if command.note}
          <span class="note text-xs text-muted-foreground" data-command-note>{command.note}</span>
        {/if}
      </svelte:element>
    {/each}
  </div>
{/each}

<style>
  /* Its own rules, not the utilities': the boot's style sheet stays as it is. */
  .command {
    width: 100%;
    text-align: start;
  }

  .command[aria-disabled='true'] {
    cursor: default;
    color: var(--muted-foreground);
  }

  .note {
    flex: none;
    margin-inline-start: auto;
  }
</style>
