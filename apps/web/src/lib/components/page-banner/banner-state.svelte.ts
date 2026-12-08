/**
 * Reactive controller for `PageBannerHeader.svelte` (`page_appearances`).
 * Instantiated via `$derived(new BannerState(...))` so target switches start
 * with fresh state and abort any in-flight load cleanly via attachment teardown.
 */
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
  pickerOpen = $state(false);
  iconMenuOpen = $state(false);
  repositioning = $state(false);
  draftPosition = $state(50);
  uploading = $state(false);
  uploadFailed = $state(false);
  dragStart = $state<{ y: number; pos: number; height: number } | undefined>(undefined);
  #disposed = false;
  #writeSeq = 0;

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
        this.appearance = defaultAppearance(this.workspaceId, this.targetKind, this.targetId);
        this.draftPosition = 50;
        this.loaded = true;
      });
    return () => {
      this.#disposed = true;
      controller.abort();
    };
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
    try {
      const saved = await this.host.save(patch);
      if (this.#disposed || seq !== this.#writeSeq) return undefined;
      this.appearance = saved;
      this.draftPosition = saved.coverPosition;
      return saved;
    } catch {
      return undefined;
    }
  }

  async pickPreset(preset: CoverPreset): Promise<void> {
    await this.applySave({ coverKind: 'gradient', coverPreset: preset });
  }

  async addDefaultCover(): Promise<void> {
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
    } catch {
      return false;
    }
  }

  async handleFile(file: File): Promise<void> {
    if (file.size === 0 || file.size > MAX_COVER_BYTES) {
      this.uploadFailed = true;
      return;
    }
    const seq = ++this.#writeSeq;
    this.uploading = true;
    this.uploadFailed = false;
    try {
      const saved = await this.host.uploadCover(file);
      if (this.#disposed || seq !== this.#writeSeq) return;
      this.appearance = saved;
      this.draftPosition = saved.coverPosition;
      this.pickerOpen = false;
    } catch {
      if (!this.#disposed && seq === this.#writeSeq) {
        this.uploadFailed = true;
      }
    } finally {
      if (!this.#disposed && seq === this.#writeSeq) {
        this.uploading = false;
      }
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
