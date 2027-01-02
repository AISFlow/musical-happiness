/**
 * The workspace of the page over a backend that has started (`startBackend`), before it has
 * read anything: who is in it and whom it invites, and the files that bodies name.
 */
import { setViewedFileSource } from '$lib/components/file-viewer/viewing.svelte.ts';
import { m } from '$lib/i18n/paraglide/messages.js';
import { fileSourceOf } from '$lib/state/file-source.ts';
import { providePeople } from '$lib/state/people.ts';
import { Workspace } from '$lib/state/workspace.svelte.ts';

import type { StartedBackend } from './backend.ts';
import { lastWorkspace } from './last-workspace.ts';
import { currentLocale } from './locale.ts';
import { shownContainerId, type Router } from './router.svelte.ts';

export function startWorkspace(started: StartedBackend, router: Router): Workspace {
  const { backend } = started;
  const goneUserName = (): string => m.people_deleted_user();
  const made = new Workspace({ backend, locale: currentLocale, lastWorkspace, goneUserName });
  if (started.people) {
    providePeople(made, {
      people: started.people,
      inviteLink: (token: string) => new URL(router.inviteHref(token), location.origin).href,
    });
  }
  // The bodies of cards and pages name their images and file blocks by file; only the
  // container currently shown in the route provides them (W2.5: never stale off-board).
  const files = fileSourceOf(
    backend,
    () => shownContainerId(router.route),
    (error) => {
      made.report('load', error);
    },
  );
  setViewedFileSource(files, started.hangul);
  return made;
}
