<!--
  The window of new things: a title (may stay empty) and, in a shared space,
  who finds it (open by default) asked once at the top; then three mode tabs
  (blank container cards, workspace and built-in templates with a kind filter,
  and 1-click starter kits). Templates are read anew each time the dialog opens.
-->
<script lang="ts">
  import { untrack } from 'svelte';

  import XIcon from '@lucide/svelte/icons/x';

  import { CONTAINERS } from '$lib/api/contract-bounds.ts';
  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { closeOnBack } from '$lib/layout/back.svelte.ts';
  import { page } from '$lib/layout/room.svelte.ts';
  import type { Container, ContainerVisibility } from '$lib/logic/wire.ts';
  import type { InitialContainerMember, InitialContainerTeam } from '$lib/state/backend.ts';
  import {
    newKinds,
    type ContainerDraft,
    type LocalTemplate,
    type NewKind,
  } from '$lib/state/new-container.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';
  import * as Dialog from '$lib/ui/dialog/index.js';
  import { Input } from '$lib/ui/input/index.js';

  import NewInitialMembersPicker from './NewInitialMembersPicker.svelte';
  import NewKindCards from './NewKindCards.svelte';
  import NewVisibility from './NewVisibility.svelte';
  import StarterTemplatesSection from './StarterTemplatesSection.svelte';
  import TemplateRows from './TemplateRows.svelte';

  type PickerTab = 'blank' | 'templates' | 'kits';
  type TemplateKindFilter = 'all' | 'board' | 'wiki' | 'course';

  const TEMPLATE_FILTER_KINDS: readonly {
    id: Exclude<TemplateKindFilter, 'all'>;
    label: () => string;
  }[] = [
    { id: 'board', label: m.new_kind_board },
    { id: 'wiki', label: m.new_kind_wiki },
    { id: 'course', label: m.new_kind_course },
  ];

  interface Props {
    open: boolean;
    workspace: Workspace;
    /** The reader's own space: nobody to open it to, and diaries to keep. */
    alone: boolean;
    workspaceName: string;
    onCreate: (kind: NewKind, draft: ContainerDraft) => void;
    onFromTemplate: (template: Container, draft: ContainerDraft) => void;
    /** Opens a template of the workspace on its page, to be changed. */
    onEditTemplate: (template: Container) => void;
  }

  let {
    open = $bindable(),
    workspace,
    alone,
    workspaceName,
    onCreate,
    onFromTemplate,
    onEditTemplate,
  }: Props = $props();

  const compact = $derived(page.stage === 'compact');
  const uid = $props.id();
  let title = $state('');
  let visibility = $state<ContainerVisibility>('open');
  let initialUsers = $state.raw<InitialContainerMember[]>([]);
  let initialTeams = $state.raw<InitialContainerTeam[]>([]);
  let templates = $state.raw<Container[] | undefined>(undefined);
  let activeTab = $state<PickerTab>('blank');
  let kitsVisited = $state(false);
  let kitsSession = $state(0);
  let kindFilter = $state<TemplateKindFilter>('all');
  /** Readings of the templates begun: only the latest is shown. */
  let readings = 0;

  const kinds = $derived<NewKind[]>([
    ...newKinds(workspace, alone),
    ...(workspace.backend.trips ? (['trip'] as const) : []),
  ]);
  const hasInitialMembers = $derived(
    !alone && visibility === 'private' && (initialUsers.length > 0 || initialTeams.length > 0),
  );
  const visibleKinds = $derived<NewKind[]>(
    hasInitialMembers ? kinds.filter((kind) => kind === 'board' || kind === 'wiki') : kinds,
  );
  const showKitsTab = $derived(Boolean(workspace.backend.starterTemplates) && !hasInitialMembers);
  const effectiveTab = $derived<PickerTab>(
    activeTab === 'kits' && !showKitsTab ? 'blank' : activeTab,
  );
  const tabs = $derived<readonly { id: PickerTab; label: string }[]>([
    { id: 'blank', label: m.new_tab_blank() },
    { id: 'templates', label: m.new_tab_templates() },
    ...(showKitsTab ? [{ id: 'kits' as const, label: m.new_tab_kits() }] : []),
  ]);

  /** The templates made in the browser: a journal's R&R board (`state/rnr-board.ts`). */
  const local = $derived<readonly LocalTemplate[]>([
    {
      key: 'academic-rnr',
      kind: 'board',
      icon: '🎓',
      title: m.new_template_rnr(),
      description: m.new_template_rnr_description(),
    },
  ]);

  const availableTemplates = $derived(hasInitialMembers ? [] : (templates ?? []));
  const availableTemplateKinds = $derived(
    TEMPLATE_FILTER_KINDS.filter(
      (kind) =>
        availableTemplates.some((template) => template.kind === kind.id) ||
        local.some((template) => template.kind === kind.id),
    ),
  );
  const showTemplateFilter = $derived(!hasInitialMembers && availableTemplateKinds.length > 1);
  const activeKindFilter = $derived<TemplateKindFilter>(
    showTemplateFilter &&
      (kindFilter === 'all' || availableTemplateKinds.some((kind) => kind.id === kindFilter))
      ? kindFilter
      : 'all',
  );
  const templateFilterOptions = $derived<{ id: TemplateKindFilter; label: string }[]>([
    { id: 'all', label: m.new_template_filter_all() },
    ...availableTemplateKinds.map((kind) => ({ id: kind.id, label: kind.label() })),
  ]);
  const filteredTemplates = $derived(
    activeKindFilter === 'all'
      ? availableTemplates
      : availableTemplates.filter((template) => template.kind === activeKindFilter),
  );
  const filteredLocal = $derived(
    activeKindFilter === 'all'
      ? local
      : local.filter((template) => template.kind === activeKindFilter),
  );

  closeOnBack(
    () => open,
    () => {
      open = false;
    },
  );

  function selectTab(next: PickerTab): void {
    activeTab = next;
    if (next === 'kits') kitsVisited = true;
  }

  function syncKitsTab(
    nextVisibility: ContainerVisibility,
    nextUsers: readonly InitialContainerMember[],
    nextTeams: readonly InitialContainerTeam[],
  ): void {
    const hasMembers =
      !alone && nextVisibility === 'private' && (nextUsers.length > 0 || nextTeams.length > 0);
    if (!hasMembers) return;
    kitsVisited = false;
    kitsSession += 1;
    if (activeTab === 'kits') activeTab = 'blank';
  }

  function setVisibility(next: ContainerVisibility): void {
    visibility = next;
    syncKitsTab(next, initialUsers, initialTeams);
  }

  function setInitialUsers(next: InitialContainerMember[]): void {
    initialUsers = next;
    syncKitsTab(visibility, next, initialTeams);
  }

  function setInitialTeams(next: InitialContainerTeam[]): void {
    initialTeams = next;
    syncKitsTab(visibility, initialUsers, next);
  }

  /** Each time the window opens: fresh inputs, blank tab, and templates read anew. */
  function opened(): void {
    untrack(() => {
      title = '';
      visibility = 'open';
      initialUsers = [];
      initialTeams = [];
      activeTab = 'blank';
      kitsVisited = false;
      kitsSession += 1;
      kindFilter = 'all';
      templates = undefined;
      readings += 1;
      const reading = readings;
      void workspace.templates().then((read) => {
        if (reading === readings) templates = read;
      });
    });
  }

  let wasOpen = false;
  $effect.pre(() => {
    const now = open;
    if (now && !wasOpen) opened();
    wasOpen = now;
  });

  /** Where the blank kind cards sit: Enter in the title moves focus to the first one. */
  let kindsArea = $state<HTMLElement>();
  /** The mounted `templates` tab panel, for Enter-from-title focus. */
  let templatesPanel = $state<HTMLElement>();
  /** The `kits` tab panel, kept mounted once visited so in-flight kit state survives tab switches. */
  let kitsPanel = $state<HTMLElement>();

  /**
   * Enter in the title moves focus to the first primary action of the active tab
   * (and dismisses the phone keyboard), falling back to the panel when actions
   * are loading or disabled. Ignored while composing IME text.
   */
  function onTitleKey(event: KeyboardEvent): void {
    if (event.key !== 'Enter' || event.isComposing) return;
    const target =
      effectiveTab === 'blank'
        ? kindsArea?.querySelector<HTMLElement>('button:not(:disabled)')
        : effectiveTab === 'templates'
          ? (templatesPanel?.querySelector<HTMLElement>(
              '[data-testid^="use-template-"]:not(:disabled)',
            ) ??
            templatesPanel?.querySelector<HTMLElement>('button:not(:disabled)') ??
            templatesPanel)
          : (kitsPanel?.querySelector<HTMLElement>('button:not(:disabled)') ?? kitsPanel);
    if (!target) return;
    event.preventDefault();
    target.focus();
  }

  function onTabKey(event: KeyboardEvent): void {
    const order = tabs.map((one) => one.id);
    const index = order.indexOf(effectiveTab);
    if (index === -1) return;
    const moves: Partial<Record<string, number>> = {
      ArrowRight: (index + 1) % order.length,
      ArrowLeft: (index - 1 + order.length) % order.length,
      Home: 0,
      End: order.length - 1,
    };
    const at = moves[event.key];
    const next = at === undefined ? undefined : order[at];
    if (!next) return;
    event.preventDefault();
    selectTab(next);
    const parent = (event.currentTarget as HTMLElement | null)?.parentElement;
    parent?.querySelector<HTMLButtonElement>(`[data-testid="new-tab-${next}"]`)?.focus();
  }

  function draft(): ContainerDraft {
    const resolvedVisibility = alone ? 'private' : visibility;
    const hasMembers =
      !alone &&
      resolvedVisibility === 'private' &&
      (initialUsers.length > 0 || initialTeams.length > 0);
    return {
      title: title.trim(),
      visibility: resolvedVisibility,
      ...(hasMembers
        ? {
            members: {
              ...(initialUsers.length > 0 ? { users: [...initialUsers] } : {}),
              ...(initialTeams.length > 0 ? { teams: [...initialTeams] } : {}),
            },
          }
        : {}),
    };
  }
</script>

<Dialog.Root bind:open>
  <Dialog.Content
    data-testid="template-picker"
    showCloseButton={false}
    class={[
      'flex flex-col gap-0 p-0',
      compact
        ? 'top-0 left-0 h-dvh max-w-none translate-x-0 translate-y-0 rounded-none pt-(--safe-top) pr-(--safe-right) pb-(--safe-bottom) pl-(--safe-left) ring-0 sm:max-w-none'
        : 'top-[calc(50%-var(--keyboard)/2)] max-h-[calc(100dvh-2rem-var(--safe-top)-var(--safe-bottom)-var(--keyboard))] w-[min(36rem,calc(100%-2rem))] max-w-none sm:max-w-none',
    ]}
  >
    <Dialog.Header class="shrink-0 flex-row items-center gap-2 border-b py-2 pr-2 pl-4">
      <div class="min-w-0 flex-1 py-1">
        <Dialog.Title class="text-base font-semibold">
          {m['BoardTemplateSelector.title']()}
        </Dialog.Title>
        <Dialog.Description class="sr-only">
          {m['BoardTemplateSelector.description']()}
        </Dialog.Description>
      </div>
      <Dialog.Close>
        {#snippet child({ props }: { props: Record<string, unknown> })}
          <IconButton {...props} label={m.ui_close()}>
            <XIcon />
          </IconButton>
        {/snippet}
      </Dialog.Close>
    </Dialog.Header>

    <!--
      Full screen, its foot is under the keyboard: the list keeps room for it there. The window
      takes the keyboard off its height and is centred above it, so its foot is clear of it.
    -->
    <div
      class={[
        'grid min-h-0 flex-1 content-start gap-3 overflow-y-auto overscroll-contain p-4',
        compact && 'pb-[calc(1rem+var(--keyboard))]',
      ]}
    >
      <div class="min-w-0">
        <label for="{uid}-title" class="sr-only">{m.new_title_label()}</label>
        <Input
          id="{uid}-title"
          bind:value={title}
          placeholder={m.new_title_placeholder()}
          maxlength={CONTAINERS.titleMaxChars}
          autocomplete="off"
          enterkeyhint="done"
          onkeydown={onTitleKey}
          data-testid="new-title"
          class="text-base roomy:h-touch"
        />
      </div>

      {#if !alone}
        <NewVisibility bind:visibility={() => visibility, setVisibility} {workspaceName} />
        {#if visibility === 'private'}
          <NewInitialMembersPicker
            {workspace}
            bind:users={() => initialUsers, setInitialUsers}
            bind:teams={() => initialTeams, setInitialTeams}
          />
          {#if hasInitialMembers}
            <p
              class="text-xs text-muted-foreground"
              role="status"
              data-testid="new-private-members-scope-note"
            >
              {m.new_private_members_board_wiki_only()}
            </p>
          {/if}
        {/if}
      {/if}

      <div
        role="tablist"
        aria-label={m.new_mode_tabs()}
        class="flex min-w-0 items-center gap-1 overflow-x-auto shadow-[inset_0_-1px_0_var(--border)]"
      >
        {#each tabs as one (one.id)}
          {@const selected = effectiveTab === one.id}
          <button
            type="button"
            role="tab"
            id="{uid}-tab-{one.id}"
            aria-selected={selected}
            aria-controls={selected || (one.id === 'kits' && showKitsTab && kitsVisited)
              ? `${uid}-panel-${one.id}`
              : undefined}
            tabindex={selected ? 0 : -1}
            data-testid="new-tab-{one.id}"
            class={[
              'relative inline-flex min-h-8 shrink-0 items-center border-b-2 px-3 py-1.5 text-sm transition-colors focus-visible:rounded-t-md focus-visible:ring-[3px] focus-visible:ring-ring/50 focus-visible:outline-none focus-visible:ring-inset roomy:min-h-touch',
              selected
                ? 'border-primary font-semibold text-foreground'
                : 'border-transparent font-medium text-muted-foreground hover:text-foreground',
            ]}
            onclick={() => {
              selectTab(one.id);
            }}
            onkeydown={onTabKey}
          >
            {one.label}
          </button>
        {/each}
      </div>

      {#if effectiveTab === 'blank'}
        <div
          bind:this={kindsArea}
          role="tabpanel"
          id="{uid}-panel-blank"
          aria-labelledby="{uid}-tab-blank"
          class="min-w-0"
        >
          <NewKindCards
            kinds={visibleKinds}
            onPick={(kind: NewKind) => {
              const asked = draft();
              open = false;
              onCreate(kind, asked);
            }}
          />
        </div>
      {:else if effectiveTab === 'templates'}
        <div
          bind:this={templatesPanel}
          role="tabpanel"
          id="{uid}-panel-templates"
          aria-labelledby="{uid}-tab-templates"
          tabindex={-1}
          class="grid min-w-0 gap-3"
        >
          {#if templates === undefined}
            <p class="text-muted-foreground" role="status">{m.app_loading()}</p>
          {:else}
            {#if showTemplateFilter}
              <div
                role="group"
                aria-label={m.new_template_filter_label()}
                class="flex flex-wrap items-center gap-1.5"
              >
                {#each templateFilterOptions as option (option.id)}
                  {@const pressed = activeKindFilter === option.id}
                  <button
                    type="button"
                    aria-pressed={pressed}
                    data-testid="template-filter-{option.id}"
                    class={[
                      'inline-flex min-h-7 items-center rounded-full border px-2.5 py-0.5 text-xs transition-colors focus-visible:ring-[3px] focus-visible:ring-ring/50 focus-visible:outline-none roomy:min-h-touch',
                      pressed
                        ? 'border-primary bg-primary/10 font-semibold text-foreground'
                        : 'border-border bg-background font-medium text-muted-foreground hover:bg-accent hover:text-foreground',
                    ]}
                    onclick={() => {
                      kindFilter = option.id;
                    }}
                  >
                    {option.label}
                  </button>
                {/each}
              </div>
            {/if}
            <TemplateRows
              templates={filteredTemplates}
              local={filteredLocal}
              locale={workspace.locale}
              onUse={(template: Container) => {
                const asked = draft();
                open = false;
                onFromTemplate(template, asked);
              }}
              onUseLocal={() => {
                const asked: ContainerDraft = { ...draft(), template: 'academic-rnr' };
                open = false;
                onCreate('board', asked);
              }}
              onEdit={(template: Container) => {
                open = false;
                onEditTemplate(template);
              }}
            />
          {/if}
        </div>
      {/if}

      {#if showKitsTab && kitsVisited}
        <div
          bind:this={kitsPanel}
          role="tabpanel"
          id="{uid}-panel-kits"
          aria-labelledby="{uid}-tab-kits"
          tabindex={-1}
          hidden={effectiveTab !== 'kits' || undefined}
          class="min-w-0"
        >
          <StarterTemplatesSection
            {workspace}
            {alone}
            {visibility}
            session={kitsSession}
            onCreated={(primary: Container, startedSession: number) => {
              if (!open || startedSession !== kitsSession) return;
              open = false;
              onEditTemplate(primary);
            }}
          />
        </div>
      {/if}
    </div>
  </Dialog.Content>
</Dialog.Root>
