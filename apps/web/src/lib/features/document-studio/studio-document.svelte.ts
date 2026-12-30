/**
 * One file open in the studio: read as its newest version, edited (as text or paragraph by
 * paragraph: `studio-package.ts`), kept as a local draft (`studio-drafts.ts`), and saved as
 * a new version from the version it was read as.
 *
 * When a newer version exists, saves stay blocked (`stale`) without uploading while edits and
 * drafts stay copyable; older versions open read-only (`older`). Hangul documents respect
 * `hangul.ts` and `can_edit_hwp_studio` by both name and sniffed bytes (including `.docx`-named
 * HWPX), failing closed to read-only if the plan check cannot be verified.
 */
import { SvelteMap } from 'svelte/reactivity';

import { VIEW_LIMIT_BYTES } from '$lib/file-viewer/extensions.ts';
import { hangulAllowed, isHangulName } from '$lib/file-viewer/hangul.ts';
import { studioKindOf, type StudioKind } from '$lib/file-viewer/studio.ts';
import {
  VersionsList,
  type FileVersion,
  type VersionsSource,
} from '$lib/file-viewer/versions.svelte.ts';
import { createId } from '$lib/logic/wire.ts';
import { isBackendError } from '$lib/state/backend.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

import {
  DraftKeeper,
  draftsOf,
  dropDraft,
  keepDraft,
  pickDrafts,
  type DraftBody,
  type DraftPlace,
  type StudioDraft,
} from './studio-drafts.ts';
import { StudioGoal } from './studio-goal.svelte.ts';
import { openPackage, savePackage, type StudioPackage } from './studio-package.ts';
import { studioVersions, writesOnJoin, type StudioFile } from './studio-source.ts';
import type { OpenFailure, OpenStatus, ReadVersion, SaveStatus } from './studio-status.ts';

/** The largest text file edited here, in bytes. */
export const TEXT_LIMIT_BYTES = 5 * 1024 * 1024;

const encoder = new TextEncoder();
const MIME: Record<string, string> = {
  docx: 'application/vnd.openxmlformats-officedocument.wordprocessingml.document',
  hwpx: 'application/hwp+zip',
};

export class StudioDocument {
  status = $state.raw<OpenStatus>({ name: 'loading' });
  saving = $state.raw<SaveStatus>({ name: 'idle' });
  name = $state('');
  canWrite = $state(false);
  /** Hangul editing is gated off by the organization's plan (`can_edit_hwp_studio = false`). */
  hwpPlanLimited = $state(false);
  /** Hangul plan eligibility could not be verified (`lease()` failed), so editing stays locked. */
  hwpPlanCheckFailed = $state(false);
  /** The version edited: read, then each one saved here. */
  base = $state(0);
  /** A text file's text, as read or saved, and as edited. */
  original = $state('');
  text = $state('');
  /** A Word or Hangul document as read or saved; its paragraphs as edited, by index. */
  document = $state.raw<StudioPackage>();
  readonly edits = new SvelteMap<number, string>();
  /** A draft offered back, one written from an older version, and whether one was taken back. */
  offer = $state.raw<StudioDraft>();
  conflict = $state.raw<StudioDraft>();
  restored = $state(false);
  /** An older version shown, to be read. */
  older = $state.raw<ReadVersion>();
  /** A draft could not be kept (the browser's storage is full). */
  unkept = $state(false);

  readonly file: StudioFile;
  readonly source: VersionsSource | undefined;
  readonly list: VersionsList | undefined;
  /** How long the reader means it to be. */
  readonly goal: StudioGoal;
  readonly #workspace: Workspace;
  readonly #place: DraftPlace | undefined;
  /** This open document, as its drafts name it: what it saves forgets its own draft alone. */
  readonly #writer = createId('none');
  readonly #keeper = new DraftKeeper(() => {
    this.#keep();
  });
  /** The reader's next write joins the container first (`writesOnJoin`). */
  #joins = false;
  #closed = false;
  /** Counts every `open()` and `close()` so overlapping or post-close opens drop stale results. */
  #opening = 0;
  /** Counts what was asked to be shown, an older version or the edited one, so a late read is let go. */
  #showing = 0;
  /** Whether `open` ran already: the list reads itself once, made, for the first open alone. */
  #listed = false;
  /** What was typed while a save went up that could not be read back here, to put back over it. */
  #typedOver: { version: number; count: number; edits: [number, string][] } | undefined;

  constructor(workspace: Workspace, file: StudioFile, keepsDrafts: boolean) {
    this.#workspace = workspace;
    this.file = file;
    this.source = studioVersions(workspace, file, {
      canWrite: () => this.canWrite,
      joins: () => this.#joins,
      joined: (canEdit) => {
        [this.#joins, this.canWrite] = [false, canEdit];
      },
    });
    this.list = this.source ? new VersionsList(this.source) : undefined;
    const userId = workspace.me?.id;
    this.#place = keepsDrafts && userId ? { userId, ...file } : undefined;
    this.goal = new StudioGoal(this.#place);
  }

  get kind(): StudioKind | undefined {
    return studioKindOf(this.name);
  }
  /** There are changes not saved. */
  get dirty(): boolean {
    if (this.kind === 'text') return this.text !== this.original;
    const blocks = this.document?.blocks ?? [];
    for (const [index, text] of this.edits) if (blocks[index]?.text !== text) return true;
    return false;
  }
  /** What the header says of the document. */
  get badge(): 'saved' | 'editing' | 'restored' {
    if (this.restored && this.dirty) return 'restored';
    return this.dirty ? 'editing' : 'saved';
  }
  /** The paragraph's text as edited. */
  blockText(index: number): string {
    return this.edits.get(index) ?? this.document?.blocks[index]?.text ?? '';
  }
  setBlock(index: number, text: string): void {
    if (this.document?.blocks[index]?.locked) return;
    this.edits.set(index, text);
    this.#changed();
  }
  setText(text: string): void {
    this.text = text;
    this.#changed();
  }
  #changed(): void {
    if (this.saving.name === 'saved' || this.saving.name === 'failed')
      this.saving = { name: 'idle' };
    this.#keeper.schedule();
  }

  #body(): DraftBody {
    if (this.kind === 'text') return { kind: 'text', text: this.text };
    const blocks = this.document?.blocks ?? [];
    const edits = [...this.edits].filter(([index, text]) => blocks[index]?.text !== text);
    return { kind: 'blocks', count: blocks.length, edits };
  }

  /**
   * Keeps what is edited as the draft of `base`, or forgets that draft where nothing is. Not
   * while a draft is offered back and not answered: that one is kept as it is until then.
   */
  #keep(): void {
    const place = this.#place;
    if (!place || this.status.name !== 'ready' || this.offer) return;
    if (!this.dirty) {
      dropDraft(place, this.base, this.#writer);
      return;
    }
    this.unkept = !keepDraft(place, this.base, this.#body(), this.#writer);
  }

  #staleOpen(turn: number): boolean {
    return this.#closed || turn !== this.#opening;
  }

  /** Reads the file as its newest version, and what drafts there are of it; never throws. */
  async open(): Promise<void> {
    if (this.#closed) return;
    const turn = ++this.#opening;
    try {
      const failed = await this.#open(turn);
      if (failed && !this.#staleOpen(turn)) this.status = { name: 'failed', reason: failed };
    } catch {
      // Whatever it was (a document made to be too deep to read), it is said, with "Try again".
      if (!this.#staleOpen(turn)) this.status = { name: 'failed', reason: 'unreadable' };
    }
  }

  async #open(turn: number): Promise<OpenFailure | undefined> {
    this.status = { name: 'loading' };
    [this.hwpPlanLimited, this.hwpPlanCheckFailed] = [false, false];
    // The list's own first read serves the first open only; any later one (retry, reload) re-reads.
    const listed = this.#listed;
    this.#listed = true;
    const { backend } = this.#workspace;
    const { containerId, fileId } = this.file;
    try {
      const [permissions, details] = await Promise.all([
        backend.myPermissions(containerId),
        backend.fileDetails(containerId, fileId),
      ]);
      if (this.#staleOpen(turn)) return undefined;
      const joins = !permissions.canEdit && (await writesOnJoin(this.#workspace, containerId));
      if (this.#staleOpen(turn)) return undefined;
      [this.#joins, this.canWrite, this.name] = [joins, permissions.canEdit || joins, details.name];
    } catch (error) {
      if (this.#staleOpen(turn)) return undefined;
      return isBackendError(error) && error.status >= 500 ? 'unreadable' : 'missing';
    }
    if (!this.kind) return 'unsupported';
    await (listed ? this.list?.read() : this.list?.first);
    if (this.#staleOpen(turn)) return undefined;
    const current = this.list?.current;
    if (!current) return 'unreadable';
    // Asked each time, as the viewer asks: the server's answer may have changed.
    if (isHangulName(this.name) && !(await hangulAllowed()))
      return this.#staleOpen(turn) ? undefined : 'hangul-off';
    if (this.#staleOpen(turn)) return undefined;
    const read = await this.#read(current);
    if (this.#staleOpen(turn)) return undefined;
    if (typeof read === 'string') return read;
    if (
      (isHangulName(this.name) || read.document?.format === 'hwpx') &&
      this.source &&
      !(await this.#checkHangulPlan(this.source, turn))
    )
      return undefined;
    this.#take(read);
    this.status = { name: 'ready' };
    this.#lookForDrafts();
    this.#putBack();
    return undefined;
  }

  /** Puts back what was typed while a save went up, once the version saved is open as saved. */
  #putBack(): void {
    const typed = this.#typedOver;
    if (!typed || this.base < typed.version) return;
    this.#typedOver = undefined;
    if (this.base !== typed.version || this.document?.blocks.length !== typed.count) return;
    for (const [index, value] of typed.edits) this.edits.set(index, value);
    this.offer = undefined;
    this.#keeper.schedule();
  }

  /**
   * Checks `can_edit_hwp_studio` before unlocking Hangul editing (by name or sniffed bytes),
   * failing closed to read-only if the plan check fails. Returns `false` if stale or closed.
   */
  async #checkHangulPlan(source: VersionsSource, turn: number): Promise<boolean> {
    try {
      const lease = await source.lease();
      if (this.#staleOpen(turn)) return false;
      if (lease.canEditHwpStudio === false) [this.hwpPlanLimited, this.canWrite] = [true, false];
      return true;
    } catch (error) {
      if (this.#staleOpen(turn)) return false;
      this.canWrite = false;
      if (source.refusalOf(error) === 'plan') this.hwpPlanLimited = true;
      else this.hwpPlanCheckFailed = true;
      return true;
    }
  }

  /** What a version holds; why it cannot be edited here, where it cannot. */
  async #read(version: FileVersion): Promise<ReadVersion | OpenFailure> {
    try {
      const limit = this.kind === 'text' ? TEXT_LIMIT_BYTES : VIEW_LIMIT_BYTES;
      if (version.size > limit) return 'too-large';
      // dropped: bytes unread are 'unreadable', on the next line
      const blob = await this.source?.bytes(version.version).catch(() => undefined);
      if (!blob) return 'unreadable';
      const bytes = new Uint8Array(await blob.arrayBuffer());
      if (this.kind === 'text') {
        try {
          const text = new TextDecoder('utf-8', { fatal: true, ignoreBOM: true }).decode(bytes);
          return { version: version.version, text, document: undefined };
        } catch {
          return 'encoding';
        }
      }
      const document = await openPackage(bytes);
      if (!document) return 'unsupported';
      // Asked by what the bytes are, not by the name, as the viewer asks.
      if (document.format === 'hwpx' && !(await hangulAllowed())) return 'hangul-off';
      return { version: version.version, text: '', document };
    } catch {
      return 'unreadable';
    }
  }

  #take(read: ReadVersion): void {
    [this.base, this.original, this.text] = [read.version, read.text, read.text];
    [this.document, this.restored] = [read.document, false];
    this.edits.clear();
  }

  #lookForDrafts(): void {
    const place = this.#place;
    if (!place) return;
    const { restore, conflict } = pickDrafts(draftsOf(place), this.base);
    const fits =
      restore?.body.kind === 'text' ||
      (restore?.body.kind === 'blocks' && restore.body.count === this.document?.blocks.length);
    this.offer = fits ? restore : undefined;
    this.conflict = conflict;
  }

  /** Takes the draft offered back. */
  restore(): void {
    const body = this.offer?.body;
    if (!body) return;
    if (body.kind === 'text') this.text = body.text;
    else for (const [index, text] of body.edits) this.setBlock(index, text);
    this.offer = undefined;
    this.restored = true;
    this.#keeper.schedule();
  }

  /** Throws the draft offered back away; what was typed since is kept again. */
  discardOffer(): void {
    if (this.#place) dropDraft(this.#place, this.base);
    this.offer = undefined;
    if (this.dirty) this.#keeper.schedule();
  }
  /** Throws the draft written from an older version away. */
  discardConflict(): void {
    if (this.#place && this.conflict) dropDraft(this.#place, this.conflict.base);
    this.conflict = undefined;
  }
  /** The text of a draft, to be copied out: a text file's, or the paragraphs it changed. */
  draftText(draft: StudioDraft): string {
    const body = draft.body;
    return body.kind === 'text' ? body.text : body.edits.map(([, text]) => text).join('\n\n');
  }
  /** The text of what is edited, to be copied out: a text file's, or every paragraph. */
  wholeText(): string {
    return this.kind === 'text'
      ? this.text
      : (this.document?.blocks ?? []).map((_, index) => this.blockText(index)).join('\n');
  }

  async #bytes(): Promise<Uint8Array<ArrayBuffer> | 'export' | 'too-large'> {
    const document = this.document;
    const bytes =
      this.kind === 'text'
        ? encoder.encode(this.text)
        : // eslint-disable-next-line svelte/prefer-svelte-reactivity -- the edits as they are at the save, read once
          document && (await savePackage(document, new Map(this.edits)).catch(() => undefined)); // dropped: a package that cannot be written is the 'export' failure on the next line
    if (!bytes) return 'export';
    return bytes.byteLength > (this.kind === 'text' ? TEXT_LIMIT_BYTES : VIEW_LIMIT_BYTES)
      ? 'too-large'
      : bytes;
  }

  /** Saves what is edited as the file's new version. */
  async save(): Promise<void> {
    const source = this.source;
    if (!source || !this.canWrite || this.status.name !== 'ready' || this.saving.name === 'saving')
      return;
    // Nothing to save, or an older version shown in its place (the header's button is off too).
    if (!this.dirty || this.older) return;
    // A newer version is there already: saving over this one again would be refused too
    // and leave an orphan upload in the container. The banner says what to do.
    if (this.saving.name === 'stale' && this.saving.base === this.base) return;
    this.saving = { name: 'saving' };
    this.#keeper.flush();
    // Keep the version saved from: reopening meanwhile moves `base`, while the server must
    // still refuse a write over a version this text was not written from.
    const base = this.base;
    // Refuse here when a newer version already exists so nothing is uploaded and left behind.
    await this.list?.read();
    const newest = this.list?.current?.version;
    if (newest !== undefined && newest > base) {
      this.saving = { name: 'stale', base };
      return;
    }
    const text = this.text;
    // eslint-disable-next-line svelte/prefer-svelte-reactivity -- the edits saved, to tell those typed since
    const edits = new Map(this.edits);
    const bytes = await this.#bytes();
    if (typeof bytes === 'string') {
      this.saving = { name: 'failed', reason: bytes };
      return;
    }
    const extension = /\.([^.]+)$/.exec(this.name)?.[1]?.toLowerCase() ?? '';
    const file = new File([bytes], this.name, { type: MIME[extension] ?? 'text/plain' });
    // dropped: an upload that fails is the 'upload' failure on the next lines
    const upload = await source.upload(file).catch(() => undefined);
    if (!upload || upload === 'stopped') {
      this.saving = { name: 'failed', reason: 'upload' };
      return;
    }
    let version: FileVersion;
    try {
      version = await source.add(base, upload);
    } catch (error) {
      const refusal = source.refusalOf(error);
      if (refusal === 'plan') {
        this.hwpPlanLimited = true;
        this.canWrite = false;
      }
      this.saving =
        refusal === 'stale'
          ? { name: 'stale', base }
          : { name: 'failed', reason: refusal === 'plan' ? 'plan' : 'refused' };
      return;
    }
    await this.#saved(version, base, bytes, text, edits);
  }

  /**
   * The save went through: replace the baseline while keeping edits typed during upload,
   * dropping only this writer's draft of `base` and preserving any older conflict draft.
   */
  async #saved(
    version: FileVersion,
    base: number,
    bytes: Uint8Array,
    text: string,
    edits: ReadonlyMap<number, string>,
  ): Promise<void> {
    const document =
      // dropped: a package that cannot be opened is said on the next lines
      this.kind === 'text' ? undefined : await openPackage(bytes).catch(() => undefined);
    const typed = [...this.edits].filter(([index, value]) => edits.get(index) !== value);
    if (this.kind !== 'text' && !document) {
      // Saved, but not to be read back here: the newest version is opened from the server. What
      // was typed since is kept first, as the draft of the version saved (offered there, or in
      // conflict over a newer one), and put back over that version once it opens.
      const count = this.document?.blocks.length ?? 0;
      this.#typedOver =
        typed.length > 0 ? { version: version.version, count, edits: typed } : undefined;
      if (this.#place && typed.length > 0) {
        const body: DraftBody = { kind: 'blocks', count, edits: typed };
        this.unkept = !keepDraft(this.#place, version.version, body, this.#writer);
      }
      if (this.#place) dropDraft(this.#place, base, this.#writer);
      this.saving = { name: 'saved', version: version.version };
      await this.open();
      return;
    }
    if (this.#place) dropDraft(this.#place, base, this.#writer);
    const current = this.text;
    this.#take({ version: version.version, text, document });
    this.text = current;
    for (const [index, value] of typed) this.edits.set(index, value);
    this.offer = undefined;
    this.saving = { name: 'saved', version: version.version };
    // What was typed while it saved is kept as a draft of the version saved: at once where the
    // tab was closed meanwhile (the page lets go of a closed document, unflushed, as it goes).
    if (this.dirty && this.#closed) this.#keep();
    else if (this.dirty) this.#keeper.schedule();
    void this.list?.read();
  }

  /** Opens the newest version again, leaving what was edited here (its draft stays to be copied). */
  async reload(): Promise<void> {
    if (this.#closed) return;
    this.#keeper.flush();
    [this.saving, this.#showing, this.older] = [{ name: 'idle' }, this.#showing + 1, undefined];
    await this.open();
  }

  /**
   * Shows an older version in the edited one's place, to be read; none goes
   * back. Only the last asked for is shown: one read late, after another was
   * asked for (or the edited one again), is let go.
   */
  async showVersion(version: FileVersion | undefined): Promise<boolean> {
    const turn = (this.#showing += 1);
    if (!version || version.version === this.base) {
      this.older = undefined;
      return true;
    }
    const read = await this.#read(version);
    if (typeof read === 'string' || this.#closed || turn !== this.#showing) return false;
    this.older = read;
    return true;
  }

  /** The file got a version written in the list (gone back to one): read it, unless edits wait. */
  async written(): Promise<void> {
    if (this.#closed) return;
    if (this.dirty) this.saving = { name: 'stale', base: this.base };
    else await this.reload();
  }

  /** Keeps a draft waiting, and stops. */
  close(): void {
    this.#keeper.flush();
    [this.#closed, this.#opening] = [true, this.#opening + 1];
  }
  /** Keeps a draft waiting at once (the page goes). */
  flush(): void {
    this.#keeper.flush();
  }
}
