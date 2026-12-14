<!--
  Sticky Settings IA navigation rail for `/org/<orgId>`: chunks the 12 organization
  sections into four scannable groups (Space & People, Plan & Services, Access &
  Activity, Danger Zone) while keeping every section mounted in the DOM. Uses buttons
  with `scrollIntoView` + heading focus (zero URL hash writes) and tracks the active
  section on scroll via `IntersectionObserver`.
-->
<script lang="ts">
  import { onDestroy } from 'svelte';

  import { m } from '$lib/i18n/paraglide/messages.js';

  interface Props {
    showDanger: boolean;
  }

  let { showDanger }: Props = $props();
  let activeSection = $state('org-sec-workspaces');

  interface NavItem {
    id: string;
    label: () => string;
  }

  const NAV_GROUPS: readonly (readonly NavItem[])[] = [
    [
      { id: 'org-sec-workspaces', label: m.org_workspaces },
      { id: 'org-sec-sso', label: m.org_sso_title },
      { id: 'org-sec-members', label: m.org_members },
      { id: 'org-sec-policy', label: m.org_policy },
    ],
    [
      { id: 'org-sec-usage', label: m.org_usage_title },
      { id: 'org-sec-ai', label: m.org_ai },
      { id: 'org-sec-embeddings', label: m.org_embeddings },
      { id: 'org-sec-geo', label: m.org_geo },
    ],
    [
      { id: 'org-sec-tokens', label: m.org_api_tokens_list },
      { id: 'org-sec-integrations', label: m.org_integrations },
      { id: 'org-sec-records', label: m.org_records },
    ],
  ];

  const sectionIds = $derived([
    ...NAV_GROUPS.flatMap((group) => group.map((item) => item.id)),
    ...(showDanger ? ['org-sec-danger'] : []),
  ]);
  const currentSection = $derived(
    sectionIds.includes(activeSection) ? activeSection : (sectionIds[0] ?? 'org-sec-workspaces'),
  );

  // eslint-disable-next-line svelte/prefer-svelte-reactivity -- observer/scroll scratch set, never rendered directly
  const visible = new Set<string>();
  let observedIds: string[] = [];
  let pinnedSection: string | undefined;
  let pinTimer: ReturnType<typeof setTimeout> | undefined;

  function isAtScrollBottom(): boolean {
    const doc = document.documentElement;
    if (doc.scrollHeight <= window.innerHeight) return false;
    return window.scrollY + window.innerHeight >= doc.scrollHeight - 4;
  }

  function syncActiveFromScroll(): void {
    if (pinnedSection) return;
    if (isAtScrollBottom() && observedIds.length > 0) {
      const last = observedIds[observedIds.length - 1];
      if (last) activeSection = last;
      return;
    }
    const first = observedIds.find((id) => visible.has(id));
    if (first) activeSection = first;
  }

  onDestroy(() => {
    clearTimeout(pinTimer);
    pinnedSection = undefined;
  });

  $effect(() => {
    const ids = sectionIds;
    visible.clear();
    observedIds = [];
    if (typeof IntersectionObserver === 'undefined') return;
    const observer = new IntersectionObserver(
      (entries) => {
        for (const entry of entries) {
          if (entry.isIntersecting) visible.add(entry.target.id);
          else visible.delete(entry.target.id);
        }
        syncActiveFromScroll();
      },
      { rootMargin: '-10% 0px -70% 0px', threshold: 0 },
    );
    for (const id of ids) {
      const element = document.getElementById(id);
      if (element) {
        observedIds.push(id);
        observer.observe(element);
      }
    }
    return () => {
      observer.disconnect();
      visible.clear();
      observedIds = [];
    };
  });

  function jumpTo(id: string): void {
    activeSection = id;
    // Keep the chosen section active while smooth/programmatic scroll settles,
    // including short last sections (Danger Zone) that cannot reach the top band.
    pinnedSection = id;
    clearTimeout(pinTimer);
    pinTimer = setTimeout(() => {
      pinnedSection = undefined;
    }, 450);
    const section = document.getElementById(id);
    if (!section) return;
    section.scrollIntoView({ block: 'start' });
    const heading = section.querySelector<HTMLElement>('h2, h3') ?? section;
    if (!heading.hasAttribute('tabindex')) heading.setAttribute('tabindex', '-1');
    heading.focus({ preventScroll: true });
  }
</script>

<svelte:window onscroll={syncActiveFromScroll} />

<nav class="org-nav" aria-label={m.org_title()} data-testid="org-settings-nav">
  {#each NAV_GROUPS as group, idx (idx)}
    <div class="org-nav-group">
      {#each group as item (item.id)}
        <button
          type="button"
          class="org-nav-link min-h-9 roomy:min-h-touch"
          data-section-id={item.id}
          aria-current={currentSection === item.id ? 'location' : undefined}
          onclick={() => {
            jumpTo(item.id);
          }}
        >
          {item.label()}
        </button>
      {/each}
    </div>
  {/each}
  {#if showDanger}
    <div class="org-nav-group">
      <button
        type="button"
        class="org-nav-link min-h-9 roomy:min-h-touch"
        data-section-id="org-sec-danger"
        data-danger="true"
        aria-current={currentSection === 'org-sec-danger' ? 'location' : undefined}
        onclick={() => {
          jumpTo('org-sec-danger');
        }}
      >
        {m.org_danger_title()}
      </button>
    </div>
  {/if}
</nav>
