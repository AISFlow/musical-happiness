<!--
  1-click atomic EDU / IRB / TEAM starter template kits rendered inside lazy
  `TemplatePicker.svelte`. IRB recruitment is disabled inside personal spaces
  (personal spaces never expose public intake forms).
-->
<script lang="ts">
  import FlaskConicalIcon from '@lucide/svelte/icons/flask-conical';
  import GraduationCapIcon from '@lucide/svelte/icons/graduation-cap';
  import RocketIcon from '@lucide/svelte/icons/rocket';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { Container, ContainerVisibility } from '$lib/logic/wire.ts';
  import { problemLine } from '$lib/state/problem-line.ts';
  import type { StarterTemplatePreset } from '$lib/state/wiki-revisions-types.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';

  interface Props {
    workspace: Workspace;
    alone: boolean;
    visibility: ContainerVisibility;
    session?: number;
    onCreated: (primary: Container, session: number) => void;
  }

  let { workspace, alone, visibility, session = 0, onCreated }: Props = $props();

  let creating = $state<StarterTemplatePreset | undefined>(undefined);
  let errorText = $state<string | undefined>(undefined);

  interface KitOption {
    preset: StarterTemplatePreset;
    title: string;
    description: string;
    sharedOnly?: boolean;
  }

  const kits = $derived<KitOption[]>([
    {
      preset: 'edu_lab_seminar',
      title: m.starter_tpl_edu_title(),
      description: m.starter_tpl_edu_desc(),
    },
    {
      preset: 'irb_recruitment',
      title: m.starter_tpl_irb_title(),
      description: m.starter_tpl_irb_desc(),
      sharedOnly: true,
    },
    {
      preset: 'team_project',
      title: m.starter_tpl_team_title(),
      description: m.starter_tpl_team_desc(),
    },
  ]);

  async function applyKit(preset: StarterTemplatePreset): Promise<void> {
    const workspaceId = workspace.info?.id;
    const loader = workspace.backend.starterTemplates;
    if (!workspaceId || !loader || creating) return;
    const startedSession = session;
    const chosen = alone ? 'private' : visibility;
    creating = preset;
    errorText = undefined;
    try {
      const api = await loader();
      const result = await api.create(workspaceId, preset, chosen);
      for (const created of result.containers) workspace.receiveContainer(created);
      const primary = result.containers[0];
      if (primary) onCreated(primary, startedSession);
    } catch (error) {
      errorText = problemLine(error, m.starter_tpl_failed);
    } finally {
      creating = undefined;
    }
  }
</script>

{#if workspace.backend.starterTemplates}
  <section class="grid gap-2" data-testid="starter-templates">
    <div>
      <h3 class="text-xs font-semibold text-foreground">{m.starter_tpl_heading()}</h3>
      <p class="text-xs text-muted-foreground">{m.starter_tpl_description()}</p>
    </div>

    {#if errorText}
      <p
        class="rounded-md border border-destructive/40 bg-destructive/10 px-2.5 py-1.5 text-xs text-destructive"
        role="alert"
        data-testid="starter-template-error"
      >
        {errorText}
      </p>
    {/if}

    <ul class="grid gap-1.5">
      {#each kits as kit (kit.preset)}
        {@const blocked = Boolean(kit.sharedOnly && alone)}
        <li
          class="flex items-start gap-2.5 rounded-md border bg-card p-2.5"
          data-testid="starter-template-{kit.preset}"
        >
          <span class="mt-0.5 shrink-0 text-primary" aria-hidden="true">
            {#if kit.preset === 'edu_lab_seminar'}
              <GraduationCapIcon class="size-4" />
            {:else if kit.preset === 'irb_recruitment'}
              <FlaskConicalIcon class="size-4" />
            {:else}
              <RocketIcon class="size-4" />
            {/if}
          </span>
          <div class="min-w-0 flex-1">
            <p class="text-sm font-medium">{kit.title}</p>
            <p class="text-xs text-muted-foreground">
              {blocked ? m.starter_tpl_irb_shared_only() : kit.description}
            </p>
          </div>
          <Button
            variant="outline"
            size="sm"
            class="shrink-0 roomy:min-h-touch"
            disabled={blocked || creating !== undefined}
            data-testid="create-starter-{kit.preset}"
            onclick={() => void applyKit(kit.preset)}
          >
            {creating === kit.preset ? m.starter_tpl_creating() : m.starter_tpl_use()}
          </Button>
        </li>
      {/each}
    </ul>
  </section>
{/if}
