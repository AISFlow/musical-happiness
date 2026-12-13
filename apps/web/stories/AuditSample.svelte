<script lang="ts">
  import AuditList from '$lib/components/audit/AuditList.svelte';
  import { getLocale } from '$lib/i18n/paraglide/runtime.js';
  import { AUDIT_ACTIONS, type AuditRecord } from '$lib/logic/audit.ts';

  import { STORY_NOW } from './fixtures.ts';

  let { count = AUDIT_ACTIONS.length, hidden = false }: { count?: number; hidden?: boolean } =
    $props();
  const person = {
    id: 'example-reader',
    username: 'example-reader',
    displayName: 'Example member · 예시 구성원',
  };
  const records = $derived<AuditRecord[]>(
    Array.from({ length: count }, (_, index) => {
      const action = AUDIT_ACTIONS[index % AUDIT_ACTIONS.length] ?? 'workspace_created';
      const changes =
        action === 'org_ai_updated'
          ? (['enabled', 'model'] as const)
          : action === 'org_embeddings_updated'
            ? (['provider', 'private_only'] as const)
            : action === 'org_geo_updated'
              ? (['enabled', 'key_set'] as const)
              : [];
      const issuer =
        action.startsWith('oidc_former_provider_') || action.startsWith('oidc_identity_')
          ? 'https://login.example.com'
          : null;
      return {
        id: `example-event-${index}`,
        action,
        actor:
          action === 'password_set_by_operator'
            ? { kind: 'server_operator' }
            : action === 'oidc_former_provider_lapsed'
              ? { kind: 'server' }
              : hidden
                ? { kind: 'person', ...person, username: '', displayName: '' }
                : { kind: 'person', ...person },
        subject: hidden ? null : { ...person, id: 'example-guest', username: 'example-guest' },
        targetId: 'example-workspace',
        targetName: hidden ? null : 'Example workspace with a long name · 이름이 긴 예시 작업 공간',
        createdAt: STORY_NOW - index * 60_000,
        changes: [...changes],
        issuer,
        tokenPrefix: action === 'api_token_revoked' ? 'fvoci_ab12' : null,
        identity: action.startsWith('oidc_identity_')
          ? 'example.person.with.a.long.address@login.example.com'
          : null,
      };
    }),
  );
</script>

<div class="max-w-2xl">
  <AuditList {records} locale={getLocale()} timeZone="Asia/Seoul" />
</div>
