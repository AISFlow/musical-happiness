/**
 * Reactive controller for `PageBannerHeader.svelte` (`page_appearances`).
 * Made anew when the target (workspace, kind, id) changes, and only then, so a
 * target switch starts with fresh state and aborts any in-flight load through the
 * attachment's teardown, while an update of the card or board itself keeps it.
 *
 * A failure is shown, never taken for "no cover": a load that failed offers no
 * "add cover" (which would replace a cover the page may have), and a save or a
 * removal that failed says so.
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import {
  defaultAppearance,
  MAX_COVER_BYTES,
  type AppearanceTargetKind,
  type CoverPreset,
  type PageAppearance,
  type PageBannerHost,
} from '$lib/logic/appearance.ts';

export class BannerState {
  readonly host: PageBannerHost;
  readonly workspaceId: string;
  readonly targetKind: AppearanceTargetKind;
  readonly targetId: string;

  appearance = $state<PageAppearance | undefined>(undefined);
  loaded = $state(false);
  loadFailed = $state(false);
  saveFailed = $state(false);
  saveError = $state<string | undefined>(undefined);
  pickerOpen = $state(false);
  iconMenuOpen = $state(false);
  repositioning = $state(false);
  draftPosition = $state(50);
  uploadFailed = $state(false);
  uploadError = $state<string | undefined>(undefined);
  dragStart = $state<{ y: number; pos: number; height: number } | undefined>(undefined);
  #disposed = false;
  #writeSeq = 0;
  #uploads = $state(0);

  constructor(
    host: PageBannerHost,
    workspaceId: string,
    targetKind: AppearanceTargetKind,
    targetId: string,
  ) {
    this.host = host;
    this.workspaceId = workspaceId;
    this.targetKind = targetKind;
    this.targetId = targetId;
  }

  start(): () => void {
    const controller = new AbortController();
    this.#disposed = false;
    void this.host
      .load(controller.signal)
      .then((loaded) => {
        if (controller.signal.aborted || this.#disposed) return;
        this.appearance = loaded;
        this.draftPosition = loaded.coverPosition;
        this.loaded = true;
      })
      .catch(() => {
        if (controller.signal.aborted || this.#disposed) return;
        this.loadFailed = true;
        this.loaded = true;
      });
    return () => {
      this.#disposed = true;
      controller.abort();
    };
  }

  /** Whether an upload is under way, a later one or an earlier still in flight. */
  get uploading(): boolean {
    return this.#uploads > 0;
  }

  get hasCover(): boolean {
    return (
      this.appearance !== undefined &&
      (this.appearance.coverKind === 'gradient' || this.appearance.coverKind === 'blob')
    );
  }

  get shownPosition(): number {
    return this.repositioning ? this.draftPosition : (this.appearance?.coverPosition ?? 50);
  }

  get blobUrl(): string | undefined {
    return this.appearance ? this.host.coverUrl(this.appearance) : undefined;
  }

  async applySave(
    patch: Parameters<PageBannerHost['save']>[0],
  ): Promise<PageAppearance | undefined> {
    const seq = ++this.#writeSeq;
    this.uploadFailed = false;
    this.uploadError = undefined;
    this.saveFailed = false;
    this.saveError = undefined;
    try {
      const saved = await this.host.save(patch);
      if (this.#disposed || seq !== this.#writeSeq) return undefined;
      this.appearance = saved;
      this.draftPosition = saved.coverPosition;
      return saved;
    } catch (error) {
      if (!this.#disposed && seq === this.#writeSeq) {
        this.saveFailed = true;
        this.saveError = this.host.reasonOf?.(error);
      }
      return undefined;
    }
  }

  async pickPreset(preset: CoverPreset): Promise<void> {
    await this.applySave({ coverKind: 'gradient', coverPreset: preset });
  }

  async addDefaultCover(): Promise<void> {
    // Not before the page's appearance is known: a cover it has would be replaced.
    if (!this.loaded || this.loadFailed) return;
    this.pickerOpen = true;
    if (!this.hasCover) {
      await this.pickPreset('ocean');
    }
  }

  async removeCover(): Promise<boolean> {
    const seq = ++this.#writeSeq;
    this.pickerOpen = false;
    this.repositioning = false;
    this.uploadFailed = false;
    this.uploadError = undefined;
    this.saveFailed = false;
    this.saveError = undefined;
    try {
      if (!this.appearance?.icon) {
        await this.host.clear();
        if (this.#disposed || seq !== this.#writeSeq) return false;
        this.appearance = defaultAppearance(this.workspaceId, this.targetKind, this.targetId);
        this.draftPosition = 50;
      } else {
        const saved = await this.host.save({ coverKind: 'none' });
        if (this.#disposed || seq !== this.#writeSeq) return false;
        this.appearance = saved;
      }
      return true;
    } catch (error) {
      if (!this.#disposed && seq === this.#writeSeq) {
        this.saveFailed = true;
        this.saveError = this.host.reasonOf?.(error);
      }
      return false;
    }
  }

  async handleFile(file: File): Promise<void> {
    if (file.size === 0 || file.size > MAX_COVER_BYTES) {
      this.uploadFailed = true;
      this.uploadError = file.size > MAX_COVER_BYTES ? m.problem_file_too_large() : undefined;
      return;
    }
    const seq = ++this.#writeSeq;
    this.#uploads += 1;
    this.uploadFailed = false;
    this.uploadError = undefined;
    this.saveFailed = false;
    this.saveError = undefined;
    try {
      const saved = await this.host.uploadCover(file);
      if (this.#disposed || seq !== this.#writeSeq) return;
      this.appearance = saved;
      this.draftPosition = saved.coverPosition;
      this.pickerOpen = false;
    } catch (error) {
      if (!this.#disposed && seq === this.#writeSeq) {
        this.uploadFailed = true;
        this.uploadError = this.host.reasonOf?.(error);
      }
    } finally {
      // Every upload ends its own count, whether or not a later write took its place.
      this.#uploads -= 1;
    }
  }

  startReposition(): void {
    this.draftPosition = this.appearance?.coverPosition ?? 50;
    this.pickerOpen = false;
    this.repositioning = true;
  }

  async finishReposition(): Promise<void> {
    const next = Math.max(0, Math.min(100, Math.round(this.draftPosition)));
    this.repositioning = false;
    this.dragStart = undefined;
    if (this.appearance && next !== this.appearance.coverPosition) {
      await this.applySave({ coverPosition: next });
    }
  }
}
