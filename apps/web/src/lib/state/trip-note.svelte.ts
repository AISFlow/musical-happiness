/**
 * One open note of a trip: its body, edited together in its room, and its comment
 * thread, built on `OpenTreeItem` as a wiki's page is. The trip's reads tell it
 * when the note changed (`notesRead`); a workbook written over the trip makes its
 * room anew, and the room says so itself (another document).
 */
import { READ_ONLY_PERMISSIONS } from './authority-types.ts';
import type { UploadedFile } from './backend.ts';
import { roleOf } from './board-parts.ts';
import type { CommentThreadApi } from './comment-thread.svelte.ts';
import { OpenTreeItem } from './open-tree-item.svelte.ts';
import type { WithReactions } from './reaction-types.ts';
import type { TransferOptions } from './transfers.svelte.ts';
import type { TripNote, TripNoteDetail } from './trip-types.ts';
import type { TripStore } from './trip.svelte.ts';
import type { Workspace } from './workspace.svelte.ts';

function noteCommentApi(trip: TripStore, noteId: string): CommentThreadApi {
  const comments = async () => (await trip.api()).noteComments;
  const { tripId } = trip;
  return {
    list: async () => (await comments()).comments(tripId, noteId),
    create: async (body) => (await comments()).createComment(tripId, noteId, body),
    patch: async (id, write) => (await comments()).patchComment(tripId, noteId, id, write),
    remove: async (id) => (await comments()).deleteComment(tripId, noteId, id),
    restore: async (id) => (await comments()).restoreComment(tripId, noteId, id),
    versions: async (id) => (await comments()).commentVersions(tripId, noteId, id),
  };
}

export class TripNoteStore extends OpenTreeItem<TripNote, TripNoteDetail> {
  readonly trip: TripStore;
  readonly workspace: Workspace;
  readonly noteId: string;
  title = $state('');

  constructor(trip: TripStore, workspace: Workspace, noteId: string) {
    super({
      workspace,
      containerId: trip.tripId,
      itemId: noteId,
      commentHost: {
        role: () => roleOf(trip.members.find((one) => one.userId === workspace.me?.id)),
        permissions: () => trip.permissions ?? READ_ONLY_PERMISSIONS,
        api: noteCommentApi(trip, noteId),
      },
    });
    this.trip = trip;
    this.workspace = workspace;
    this.noteId = noteId;
  }

  override load(): Promise<void> {
    this.trip.openNoteId = this.noteId;
    return super.load();
  }

  override close(): void {
    if (this.trip.openNoteId === this.noteId) this.trip.openNoteId = undefined;
    super.close();
  }

  protected override async readItem(held: boolean): Promise<WithReactions<TripNoteDetail>> {
    const api = await this.trip.api();
    return api.note(this.trip.workspaceId, this.trip.tripId, this.noteId, held);
  }

  protected override isStillSpeculative(): boolean {
    return false;
  }

  protected override onSpeculativeFailed(): void {
    // A note is never shown before the server has it.
  }

  protected override onApplyDetail(detail: TripNoteDetail): void {
    this.title = detail.title;
  }

  protected override itemTitle(): string {
    return this.title;
  }

  protected override sendUpload(file: File, options: TransferOptions): Promise<UploadedFile> {
    return this.workspace.backend.upload(this.trip.tripId, file, options);
  }

  /** The trip was read: the note is read again if it changed, gone if it is not there. */
  notesRead(notes: readonly TripNote[]): void {
    const note = notes.find((one) => one.id === this.noteId);
    if (!note) {
      if (this.status === 'ready') this.gone('others', this.title);
      return;
    }
    this.title = note.title;
    this.itemChanged(note);
  }

  /** Applies a version written back to the note at once. */
  applyRestored(detail: TripNoteDetail): void {
    if (this.isClosed) return;
    this.applyDetail(detail);
  }
}
