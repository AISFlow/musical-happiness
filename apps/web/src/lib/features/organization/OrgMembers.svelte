<!--
  Organization members section on `/org/<orgId>`: cursor-paginated list with server-side
  substring search (`q`) and load-more controls, avoiding upfront loading of all pages.
-->
<script lang="ts">
  import SearchIcon from '@lucide/svelte/icons/search';
  import XIcon from '@lucide/svelte/icons/x';
  import { onDestroy, tick } from 'svelte';

  import PersonProfile from '$lib/components/person/PersonProfile.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { OrgAdmin } from '$lib/state/org-admin.svelte.ts';
  import type { OrgMember } from '$lib/state/organization.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Input } from '$lib/ui/input/index.js';
  import { Label } from '$lib/ui/label/index.js';

  interface Props {
    admin: OrgAdmin;
    locale: string;
    meId: string | undefined;
    onHeading?: (node: HTMLElement | null) => void;
    onStepDown: () => void;
    onRemove: (member: OrgMember) => void;
  }

  let { admin, locale, meId, onHeading, onStepDown, onRemove }: Props = $props();

  const uid = $props.id();
  const SEARCH_DEBOUNCE_MS = 200;

  let queryInput = $derived(admin.membersQuery);
  let debounceTimer: ReturnType<typeof setTimeout> | undefined = undefined;
  let headingNode: HTMLElement | null = null;
  let listNode: HTMLUListElement | null = null;

  const canLoadMore = $derived(
    admin.membersNextCursor !== null &&
      admin.membersQuery.trim() === admin.membersLoadedQuery &&
      !(admin.membersError && admin.membersErrorKind === 'replace'),
  );

  function clearTimer(): void {
    if (debounceTimer !== undefined) {
      clearTimeout(debounceTimer);
      debounceTimer = undefined;
    }
  }

  onDestroy(() => {
    clearTimer();
  });

  function onQueryInput(value: string): void {
    queryInput = value;
    clearTimer();
    debounceTimer = setTimeout(() => {
      debounceTimer = undefined;
      void admin.searchMembers(value);
    }, SEARCH_DEBOUNCE_MS);
  }

  function submitSearch(event: SubmitEvent): void {
    event.preventDefault();
    clearTimer();
    void admin.searchMembers(queryInput);
  }

  function clearSearch(): void {
    clearTimer();
    queryInput = '';
    void admin.searchMembers('');
    document.getElementById(`${uid}-search`)?.focus();
  }

  async function loadMore(): Promise<void> {
    const active = document.activeElement;
    const wasOnButton =
      active instanceof HTMLElement && active.dataset.testid === 'org-members-load-more';
    const prevCount = admin.members.length;
    await admin.loadMoreMembers();
    if (wasOnButton && admin.membersNextCursor === null) {
      await tick();
      if (
        document.activeElement === document.body ||
        document.activeElement === null ||
        document.activeElement === active
      ) {
        const appended = listNode?.children.item(prevCount);
        const target = appended?.querySelector<HTMLElement>('button, a, [tabindex]') ?? headingNode;
        target?.focus();
      }
    }
  }

  const named = (member: OrgMember): string =>
    member.displayName ? `${member.displayName} (@${member.username})` : `@${member.username}`;
</script>

<section class="flex flex-col gap-3" aria-labelledby="org-members">
  <h2
    id="org-members"
    tabindex="-1"
    class="text-base font-semibold outline-none"
    {@attach (node: HTMLElement) => {
      headingNode = node;
      onHeading?.(node);
      return () => {
        headingNode = null;
        onHeading?.(null);
      };
    }}
  >
    {m.org_members()}
  </h2>

  <form class="flex items-center gap-2" onsubmit={submitSearch}>
    <div class="relative min-w-0 flex-1">
      <Label for="{uid}-search" class="sr-only">{m.org_members_search_label()}</Label>
      <SearchIcon
        class="pointer-events-none absolute top-1/2 left-2.5 size-4 -translate-y-1/2 text-muted-foreground"
        aria-hidden="true"
      />
      <Input
        id="{uid}-search"
        type="search"
        autocomplete="off"
        maxlength={200}
        placeholder={m.org_members_search_placeholder()}
        bind:value={() => queryInput, onQueryInput}
        data-testid="org-members-search"
        class="pl-8 text-base md:text-sm roomy:h-touch"
      />
    </div>
    {#if queryInput !== ''}
      <Button
        type="button"
        variant="ghost"
        size="icon"
        aria-label={m.org_members_search_clear()}
        data-testid="org-members-search-clear"
        class="roomy:size-touch"
        onclick={clearSearch}
      >
        <XIcon class="size-4" aria-hidden="true" />
      </Button>
    {/if}
  </form>

  {#if admin.membersError}
    <div class="flex items-center gap-3" data-testid="org-members-error">
      <p class="min-w-0 flex-1 text-sm text-destructive" role="alert">
        {m.org_members_load_failed()}
      </p>
      <Button
        size="sm"
        variant="outline"
        class="roomy:min-h-touch"
        onclick={() => {
          void admin.retryMembers();
        }}
      >
        {m.app_retry()}
      </Button>
    </div>
  {/if}

  {#if !admin.membersError && admin.members.length === 0 && !admin.membersLoading}
    <p class="text-sm text-muted-foreground" data-testid="org-members-empty">
      {admin.membersLoadedQuery !== '' ? m.org_members_search_empty() : m.org_members_empty()}
    </p>
  {:else if admin.members.length > 0}
    <ul
      class="flex flex-col gap-2"
      data-testid="org-members"
      {@attach (node: HTMLUListElement) => {
        listNode = node;
        return () => {
          listNode = null;
        };
      }}
    >
      {#each admin.members as member (member.userId)}
        <li
          class="flex flex-wrap items-center gap-2 rounded-md border px-3 py-2"
          data-username={member.username}
        >
          <span class="flex min-w-0 flex-1">
            <PersonProfile
              userId={member.userId}
              username={member.username}
              displayName={member.displayName}
              name={member.name}
              {locale}
            />
          </span>
          <span class="text-xs text-muted-foreground">
            {member.role === 'admin' ? m.org_role_admin() : m.org_role_member()}
          </span>
          <Button
            size="sm"
            class="roomy:min-h-touch"
            variant="outline"
            disabled={admin.busy}
            aria-label={member.role === 'admin'
              ? member.userId === meId
                ? m.org_step_down()
                : m.org_make_member_named({ name: named(member) })
              : m.org_make_admin_named({ name: named(member) })}
            onclick={() => {
              if (member.userId === meId) onStepDown();
              else void admin.setRole(member.userId, member.role === 'admin' ? 'member' : 'admin');
            }}
          >
            {member.role === 'admin'
              ? member.userId === meId
                ? m.org_step_down()
                : m.org_make_member()
              : m.org_make_admin()}
          </Button>
          {#if meId !== undefined && member.userId !== meId}
            <Button
              size="sm"
              class="text-muted-foreground hover:text-destructive roomy:min-h-touch"
              variant="outline"
              disabled={admin.busy}
              aria-label={m.org_remove_member_named({ name: named(member) })}
              onclick={() => {
                onRemove(member);
              }}
            >
              {m.org_remove_member()}
            </Button>
          {/if}
        </li>
      {/each}
    </ul>
  {/if}

  {#if canLoadMore}
    <Button
      variant="outline"
      class="self-start roomy:min-h-touch"
      disabled={admin.membersLoading}
      data-testid="org-members-load-more"
      onclick={() => {
        void loadMore();
      }}
    >
      {admin.membersLoadingMore ? m.app_loading() : m.org_members_load_more()}
    </Button>
  {/if}
</section>
