<!--
  Form for issuing a WebDAV & library-sync device token: device label, personal-space or
  single-workspace root restriction, capability scopes (`dav`, `library_sync`), and
  optional expiration.
-->
<script lang="ts">
  import { tick } from 'svelte';

  import { TOKENS } from '$lib/api/contract-bounds.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type {
    DavTokenAccess,
    DavTokenScope,
    IssuedDavToken,
    NewDavToken,
  } from '$lib/state/dav-tokens.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Checkbox } from '$lib/ui/checkbox/index.js';
  import { Input } from '$lib/ui/input/index.js';
  import { Label } from '$lib/ui/label/index.js';

  import type { TokenWorkspace } from './api-tokens.ts';
  import { davTokenProblemOf, type DavTokenProblem } from './dav-tokens.ts';

  interface Props {
    workspaces: readonly TokenWorkspace[];
    hasOwnSpace: boolean;
    issue: (token: NewDavToken) => Promise<IssuedDavToken | undefined>;
    onIssued: (issued: IssuedDavToken) => void;
  }

  let { workspaces, hasOwnSpace, issue, onIssued }: Props = $props();

  const uid = $props.id();
  let name = $state('');
  let target = $state('personal');
  let allowDav = $state(true);
  let allowLibrarySync = $state(false);
  let access = $state<DavTokenAccess>('read_write');
  let expiry = $state<'none' | '90' | '365'>('365');
  let working = $state(false);
  let problem = $state.raw<DavTokenProblem | undefined>(undefined);
  let nameField = $state<HTMLInputElement | null>(null);

  const selectedScopes = $derived.by<DavTokenScope[]>(() => {
    const list: DavTokenScope[] = [];
    if (allowDav) list.push('dav');
    if (allowLibrarySync) list.push('library_sync');
    return list;
  });

  const resolvedTarget = $derived(
    target === 'personal' && !hasOwnSpace ? (workspaces[0]?.id ?? 'personal') : target,
  );

  const cannotSubmit = $derived(working || name.trim().length === 0 || selectedScopes.length === 0);

  async function submit(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (cannotSubmit) return;
    working = true;
    problem = undefined;
    try {
      const workspaceId = resolvedTarget === 'personal' ? undefined : resolvedTarget;
      const expiresInDays = expiry === 'none' ? undefined : Number(expiry);
      const created = await issue({
        name: name.trim(),
        workspaceId,
        scopes: selectedScopes,
        access: allowDav ? access : 'read_write',
        expiresInDays,
      });
      if (created) onIssued(created);
    } catch (error) {
      problem = davTokenProblemOf(error);
      await tick();
      if (problem.field === 'name') nameField?.focus();
    } finally {
      working = false;
    }
  }
</script>

<form class="grid gap-4" data-testid="dav-token-form" onsubmit={(event) => void submit(event)}>
  <div class="grid gap-1.5">
    <Label for="{uid}-name">{m.account_dav_tokens_name()}</Label>
    <Input
      bind:ref={nameField}
      id="{uid}-name"
      bind:value={name}
      placeholder={m.account_dav_tokens_name_placeholder()}
      maxlength={TOKENS.davTokenNameMaxChars}
      required
      aria-invalid={problem?.field === 'name' ? 'true' : undefined}
      aria-describedby={problem?.field === 'name' ? `${uid}-problem` : undefined}
      class="roomy:h-touch roomy:text-base"
    />
  </div>

  <div class="grid gap-1.5">
    <Label for="{uid}-target">{m.account_dav_tokens_target()}</Label>
    <select
      id="{uid}-target"
      value={resolvedTarget}
      onchange={(event) => {
        target = event.currentTarget.value;
      }}
      class="h-9 rounded-md border bg-background px-3 text-sm roomy:h-touch roomy:text-base"
    >
      {#if hasOwnSpace}
        <option value="personal">{m.account_dav_tokens_target_personal()}</option>
      {/if}
      {#each workspaces as ws (ws.id)}
        <option value={ws.id}>{m.account_dav_tokens_target_workspace({ name: ws.name })}</option>
      {/each}
    </select>
  </div>

  <fieldset class="grid gap-2">
    <legend class="mb-1 text-sm font-medium">{m.account_dav_tokens_scopes()}</legend>
    <label class="flex min-h-8 items-center gap-2 roomy:min-h-touch">
      <Checkbox
        checked={allowDav}
        onCheckedChange={(on: boolean) => {
          allowDav = on;
        }}
      />
      <span class="text-sm">{m.account_dav_tokens_scope_dav_desc()}</span>
    </label>
    <label class="flex min-h-8 items-center gap-2 roomy:min-h-touch">
      <Checkbox
        checked={allowLibrarySync}
        onCheckedChange={(on: boolean) => {
          allowLibrarySync = on;
        }}
      />
      <span class="text-sm">{m.account_dav_tokens_scope_library_sync_desc()}</span>
    </label>
  </fieldset>

  {#if allowDav}
    <fieldset class="grid gap-2" data-setting="davTokenAccess">
      <legend class="mb-1 text-sm font-medium">{m.account_dav_tokens_access()}</legend>
      <label class="flex min-h-8 items-center gap-2 roomy:min-h-touch">
        <input
          type="radio"
          name="{uid}-access"
          value="read_write"
          bind:group={access}
          class="size-4"
        />
        <span class="text-sm">{m.account_dav_tokens_access_read_write()}</span>
      </label>
      <label class="flex min-h-8 items-center gap-2 roomy:min-h-touch">
        <input
          type="radio"
          name="{uid}-access"
          value="read_only"
          bind:group={access}
          class="size-4"
        />
        <span class="text-sm">{m.account_dav_tokens_access_read_only()}</span>
      </label>
    </fieldset>
  {/if}

  <div class="grid gap-1.5">
    <Label for="{uid}-expiry">{m.account_dav_tokens_expiry()}</Label>
    <select
      id="{uid}-expiry"
      bind:value={expiry}
      class="h-9 rounded-md border bg-background px-3 text-sm roomy:h-touch roomy:text-base"
    >
      <option value="365">{m.account_dav_tokens_expiry_days({ days: '365' })}</option>
      <option value="90">{m.account_dav_tokens_expiry_days({ days: '90' })}</option>
      <option value="none">{m.account_dav_tokens_expiry_none()}</option>
    </select>
  </div>

  <p id="{uid}-problem" class="text-sm text-destructive empty:hidden" role="alert">
    {problem?.text ?? ''}
  </p>

  <Button
    type="submit"
    class="justify-self-start roomy:min-h-touch"
    disabled={cannotSubmit}
    data-testid="dav-token-submit"
  >
    {m.account_api_tokens_make()}
  </Button>
</form>
