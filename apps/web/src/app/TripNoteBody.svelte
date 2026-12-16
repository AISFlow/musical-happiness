<!--
  The body of a trip's note open in its room, for `TripPage`: edited together
  (`CardBody` of a page, ⌘S keeps a version), the trip's members to mention,
  and the note's comments below it. The trip's screen (`features/trip/`) draws
  it in its note's place; a trip read by its link shows the body as read.
-->
<script lang="ts">
  import type { Editor as TiptapEditor } from '@tiptap/core';
  import { onDestroy, untrack } from 'svelte';

  import { keepVersion, noteVersions } from '$lib/features/card/body-versions.svelte.ts';
  import CardBody from '$lib/features/card/CardBody.svelte';
  import CardComments from '$lib/features/card/CardComments.svelte';
  import CommentComposer from '$lib/features/card/CommentComposer.svelte';
  import { orderMembers } from '$lib/state/order.ts';
  import type { TripNoteStore } from '$lib/state/trip-note.svelte.ts';
  import type { TripStore } from '$lib/state/trip.svelte.ts';

  interface Props {
    note: TripNoteStore;
    trip: TripStore;
    onEditor?: ((noteId: string, editor: TiptapEditor | undefined) => void) | undefined;
  }

  let { note, trip, onEditor }: Props = $props();

  let activeNoteId = untrack(() => note.noteId);

  onDestroy(() => {
    onEditor?.(activeNoteId, undefined);
  });

  const host = $derived.by(() => {
    const workspace = note.workspace;
    return {
      workspace,
      containerId: trip.tripId,
      canEdit: trip.canEdit,
      orderedMembers: orderMembers(
        trip.members,
        (userId) => workspace.userName(userId) ?? '',
        workspace.locale,
      ),
    };
  });
</script>

<CardBody
  container={host}
  card={note}
  of="page"
  testId="trip-note-body"
  keep={() => keepVersion(noteVersions(note))}
  onEditor={(editor: TiptapEditor) => {
    activeNoteId = note.noteId;
    onEditor?.(activeNoteId, editor);
  }}
/>
{#if note.status === 'ready' && note.comments.status === 'ready'}
  <CardComments
    board={note.comments}
    card={note.comments}
    reactions={note.comments}
    readVersions={(commentId: string) => note.comments.commentVersions(commentId)}
    heading="h3"
  />
  {#if note.comments.canComment}
    <CommentComposer
      board={note.comments}
      card={note.comments}
      draftKey={note.noteId}
      placement="inline"
    />
  {/if}
{/if}
