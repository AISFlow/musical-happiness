/**
 * Chunk isolation boundaries for `fvoci:check-chunk-isolation`: allowed boot
 * preloads, pre-authentication entry stems, lazy-split modules, and lazy
 * feature folders that must never leak into boot, pre-auth, shell, board,
 * wiki, or file-viewer static closures.
 */

/** Exact set of chunk stems allowed in `index.html` `<link rel="modulepreload">`. */
export const EXPECTED_BOOT_PRELOADS: ReadonlySet<string> = new Set([
  'preload-helper',
  'clsx',
  'svelte',
  'urls',
  'chunk-reload.svelte',
  'display',
  'code-lines',
  'language',
  'runtime',
  'fragment-token',
  // What the device keeps (lib/device-storage.ts), shared by display, code-lines and fragment-token.
  'device-storage',
  // Pure generated contract bounds (lib/api/contract-bounds.ts), shared by language, wire, and lazy features.
  'contract-bounds',
  'back.svelte',
  'dates',
  'wire',
]);

/** Boot entry and pre-authentication chunk stems that must stay isolated from the workspace shell. */
export const PREAUTH_ENTRIES = [
  'index',
  'App',
  'SignInPage',
  'InvitePage',
  'AccountLeaving',
  'ResetPasswordApp',
  'VerifyEmailApp',
  'RevertEmailApp',
  'ConfirmEmailApp',
  'FormEntry',
  'PublicSitePage',
] as const;

/** A page a signed-out reader opens, by its name and its source module (from `apps/web`). */
export interface SignedOutPage {
  readonly name: string;
  readonly source: string;
}

/**
 * The pages a signed-out reader opens past the entry: a booking page, a public link and
 * the readers it picks once its token resolves, a published site and its article, and what
 * draws their maps and code. A public link's board is `BoardPage`, the signed-in board,
 * and its files `FileViewer`: those it loads on demand as they are. The strings these
 * pages' own modules name are pinned by the pages that name them (`signed-out-strings.ts`),
 * and each page's static closure reaches nothing `forbiddenWithoutSession` forbids.
 */
export const SIGNED_OUT_PAGES: readonly SignedOutPage[] = [
  { name: 'BookEntry', source: 'src/app/BookEntry.svelte' },
  { name: 'SharedApp', source: 'src/app/SharedApp.svelte' },
  { name: 'SharedTreeReader', source: 'src/app/SharedTreeReader.svelte' },
  { name: 'SharedTripPage', source: 'src/app/SharedTripPage.svelte' },
  { name: 'SharedJournalPage', source: 'src/app/SharedJournalPage.svelte' },
  { name: 'PublicSitePage', source: 'src/app/PublicSitePage.svelte' },
  { name: 'SiteArticle', source: 'src/lib/features/public-site/SiteArticle.svelte' },
  { name: 'VectorMap', source: 'src/lib/components/vector-map/VectorMap.svelte' },
  { name: 'code-view', source: 'src/lib/editor/code-view.ts' },
];

/** The source module of each pre-authentication entry (from `apps/web`), where its strings are read. */
export const PREAUTH_SOURCES: Readonly<Record<(typeof PREAUTH_ENTRIES)[number], string>> = {
  index: 'src/app/main.ts',
  App: 'src/app/App.svelte',
  SignInPage: 'src/lib/features/account/SignInPage.svelte',
  InvitePage: 'src/lib/features/account/InvitePage.svelte',
  AccountLeaving: 'src/lib/features/account/AccountLeaving.svelte',
  ResetPasswordApp: 'src/app/ResetPasswordApp.svelte',
  VerifyEmailApp: 'src/app/VerifyEmailApp.svelte',
  RevertEmailApp: 'src/app/RevertEmailApp.svelte',
  ConfirmEmailApp: 'src/app/ConfirmEmailApp.svelte',
  FormEntry: 'src/app/FormEntry.svelte',
  PublicSitePage: 'src/app/PublicSitePage.svelte',
};

/** Every page read without a session: the pre-authentication entries, then the signed-out readers', each once. */
export const SESSIONLESS_PAGES: readonly SignedOutPage[] = [
  ...PREAUTH_ENTRIES.map((name) => ({ name, source: PREAUTH_SOURCES[name] })),
  ...SIGNED_OUT_PAGES.filter((page) => !(PREAUTH_ENTRIES as readonly string[]).includes(page.name)),
];

/**
 * Chunk stems forbidden inside any pre-authentication entry's static import closure, and
 * a signed-out reader's page's, with the strings only lazy code names
 * (`forbiddenWithoutSession`).
 */
export const FORBIDDEN_IN_PREAUTH: ReadonlySet<string> = new Set([
  'WorkspaceShellHost',
  'BoardPage',
  'OperatorAdminHost',
  // The strings after sign-in: chunks named by their hash alone (`vite.config.ts`).
  'i18n',
  'i18n-rnr',
]);

/** How the stem of a chunk of strings only lazy code names begins (`lazy-strings.ts`). */
export const LAZY_STRINGS_STEM = 'i18n-lazy-';

/**
 * Whether a closure read without a session, a pre-auth entry's or a signed-out reader's
 * page's, may not reach a chunk of `stem`: one `FORBIDDEN_IN_PREAUTH` names, or a chunk of
 * the strings only lazy code names. Such a page's own modules name none of those: the
 * strings they name are pinned to them first.
 */
export function forbiddenWithoutSession(stem: string): boolean {
  return FORBIDDEN_IN_PREAUTH.has(stem) || stem.startsWith(LAZY_STRINGS_STEM);
}

/** Source module suffixes forbidden inside any pre-authentication entry's static import closure. */
export const FORBIDDEN_PREAUTH_MODULES = [
  'src/app/WorkspaceShellHost.svelte',
  'src/app/BoardPage.svelte',
  'src/app/OperatorAdminHost.svelte',
  'src/lib/features/operator-admin/OperatorAdminPage.svelte',
  'src/lib/features/operator-admin/operator-export.ts',
  'src/lib/state/operator-admin.svelte.ts',
  'src/lib/state/operator-deletions.svelte.ts',
  'src/lib/state/operator-growth.svelte.ts',
  'src/lib/state/operator-plans.svelte.ts',
  'src/lib/state/operator-registers.svelte.ts',
  'src/lib/state/operator-subject-changes.ts',
  'src/lib/state/memory/operator-deletions.ts',
  'src/lib/api/operator.ts',
  'src/lib/api/operator-plan-quote.ts',
  'src/lib/state/memory/organizations.ts',
  'src/lib/state/memory/operator.ts',
  'src/lib/state/memory/operator-mail.ts',
  'src/lib/state/memory/operator-shared.ts',
  'src/lib/state/operator-mail.svelte.ts',
  'src/lib/features/operator-admin/MailSuppressionsTab.svelte',
  'src/lib/features/operator-admin/SecretModulesForm.svelte',
  'src/lib/state/memory/secret-modules.ts',
  'src/app/AccountingNavButton.svelte',
  'src/lib/features/operator-admin/GrowthTab.svelte',
  'src/lib/features/shell/FeedbackDialog.svelte',
  'src/lib/features/account/WaitlistPanel.svelte',
  'src/lib/components/file-viewer/FileVersionDiffDialog.svelte',
  'src/lib/components/file-viewer/FileEditor.svelte',
  'src/lib/file-viewer/editing.svelte.ts',
  'src/lib/file-viewer/rhwp-host.ts',
  'src/lib/features/wiki/ImportDocumentDialog.svelte',
  'src/lib/features/board-import/ImportSpreadsheetDialog.svelte',
  'src/lib/features/board-import/BoardExternalImportTab.svelte',
  'src/lib/features/board-import/spreadsheet-mapping.ts',
  'src/lib/features/diary/ImportDayOneDialog.svelte',
  'src/app/MigrationHubPage.svelte',
  'src/lib/api/migrations.ts',
  'src/lib/state/memory/migrations.ts',
] as const;

/** Lazy-split module suffixes forbidden inside `WorkspaceShellHost`, `BoardPage`, `WikiPage`, and `FileViewer` static closures. */
export const LAZY_SPLIT_MODULES = [
  // The previews of inline citations (`[@key]`): fetched apart by the wiki's page and the
  // card's dialog, what watches for a reader meaning a citation with them; the library's
  // host after (its folder is a lazy feature).
  'src/app/CitationPreviews.svelte',
  'src/lib/editor/citation-intent.ts',
  'src/lib/features/search/SearchDialogBody.svelte',
  'src/lib/features/notifications/NotificationBellPanel.svelte',
  'src/lib/features/view-header/FilterEditor.svelte',
  'src/lib/features/view-header/SortEditor.svelte',
  'src/lib/features/view-header/PropertiesPanel.svelte',
  'src/lib/features/view-header/view-csv.ts',
  'src/lib/features/view-header/view-ics.ts',
  'src/lib/features/shell/NewOrganizationDialog.svelte',
  'src/lib/features/shell/ShortcutsDialogBody.svelte',
  'src/lib/features/shell/FeedbackDialog.svelte',
  'src/lib/features/operator-admin/GrowthTab.svelte',
  'src/lib/components/file-viewer/FileVersionDiffDialog.svelte',
  'src/lib/components/file-viewer/FileEditor.svelte',
  'src/lib/file-viewer/editing.svelte.ts',
  'src/lib/file-viewer/rhwp-host.ts',
  'src/lib/features/wiki/ImportDocumentDialog.svelte',
  'src/lib/features/board-import/ImportSpreadsheetDialog.svelte',
  'src/lib/features/board-import/BoardExternalImportTab.svelte',
  'src/lib/features/board-import/spreadsheet-mapping.ts',
  'src/lib/features/diary/ImportDayOneDialog.svelte',
  'src/app/TimeHost.svelte',
  'src/app/PasswordNoticeHost.svelte',
  'src/app/OperatorAdminHost.svelte',
  'src/lib/features/operator-admin/OperatorAdminPage.svelte',
  'src/lib/features/operator-admin/operator-export.ts',
  'src/lib/state/operator-admin.svelte.ts',
  'src/lib/state/operator-deletions.svelte.ts',
  'src/lib/state/operator-growth.svelte.ts',
  'src/lib/state/operator-plans.svelte.ts',
  'src/lib/state/operator-registers.svelte.ts',
  'src/lib/state/operator-subject-changes.ts',
  'src/lib/state/memory/operator-deletions.ts',
  'src/lib/api/operator.ts',
  'src/lib/api/operator-plan-quote.ts',
  'src/lib/state/memory/organizations.ts',
  'src/lib/state/memory/operator.ts',
  'src/lib/state/memory/operator-mail.ts',
  'src/lib/state/memory/operator-shared.ts',
  'src/lib/state/operator-mail.svelte.ts',
  'src/lib/features/operator-admin/MailSuppressionsTab.svelte',
  'src/lib/features/operator-admin/SecretModulesForm.svelte',
  'src/lib/state/memory/secret-modules.ts',
  'src/app/AccountingNavButton.svelte',
  'src/lib/features/operator-admin/GrowthTab.svelte',
  'src/lib/features/shell/FeedbackDialog.svelte',
  'src/lib/features/account/WaitlistPanel.svelte',
  'src/lib/features/academic/AcademicStudio.svelte',
  'src/lib/features/academic/stats/ols.ts',
  'src/lib/features/academic/export/docx.ts',
  'src/lib/features/academic/export/hwpx.ts',
  'src/lib/features/academic/cite/format.ts',
  'src/app/TripPage.svelte',
  'src/lib/features/forms/BoardFormsSection.svelte',
  'src/lib/features/forms/FormEditorSheet.svelte',
  'src/app/SharedTripPage.svelte',
  'src/lib/features/trip/TripScreen.svelte',
  'src/lib/features/trip/TripRouteMap.svelte',
  'src/lib/state/trip.svelte.ts',
  'src/lib/state/trip-create.ts',
  'src/lib/api/trips.ts',
  'src/lib/api/shared-trip.ts',
  'src/lib/state/memory/trips.ts',
  'src/lib/features/academic-rnr/AcademicRnrStudio.svelte',
  'src/lib/features/academic-rnr/studio.svelte.ts',
  'src/lib/features/academic-rnr/coverage.ts',
  'src/lib/features/academic-rnr/parse/decision-letter.ts',
  'src/lib/features/academic-rnr/parse/package-text.ts',
  'src/lib/features/academic-rnr/export/latex.ts',
  'src/lib/features/academic-rnr/export/docx.ts',
  'src/lib/features/academic-rnr/export/hwpx.ts',
  'src/lib/features/academic-rnr/export/markdown.ts',
  'src/lib/features/academic-rnr/export/html.ts',
  'src/lib/state/rnr-board.ts',
  'src/app/DocumentStudioPage.svelte',
  'src/lib/features/document-studio/DocumentStudio.svelte',
  'src/lib/features/document-studio/studio-package.ts',
  'src/lib/features/card/CardLocationMap.svelte',
  'src/lib/api/wiki-revisions.ts',
  'src/lib/api/starter-templates.ts',
  'src/lib/state/memory/wiki-revisions.ts',
  'src/lib/features/shell/folder-zip.ts',
  'src/lib/api/fsrs.ts',
  'src/lib/state/fsrs.svelte.ts',
  'src/lib/state/memory/fsrs.ts',
  'src/lib/api/inline-comments.ts',
  'src/lib/state/memory/inline-comments.ts',
  'src/app/JournalPage.svelte',
  'src/app/SharedJournalPage.svelte',
  'src/lib/api/journals.ts',
  'src/lib/api/shared-journal.ts',
  'src/lib/state/journal.svelte.ts',
  'src/lib/state/journal-watch.ts',
  'src/lib/state/journal-entry.svelte.ts',
  'src/lib/state/journal-create.ts',
  'src/lib/state/memory/journals.ts',
  'src/lib/api/routines.ts',
  'src/lib/state/memory/routines.ts',
  'src/app/MigrationHubPage.svelte',
  'src/lib/api/migrations.ts',
  'src/lib/state/memory/migrations.ts',
  'src/app/AccountingNavButton.svelte',
  'src/app/AccountingDataPage.svelte',
  'src/lib/api/accounting-data.ts',
  'src/lib/features/accounting-data/AccountingWorkbench.svelte',
  'src/lib/features/accounting-data/workbench.svelte.ts',
  'src/lib/api/goals.ts',
  'src/lib/state/goals.svelte.ts',
  'src/app/CatalogPage.svelte',
  'src/lib/api/catalogs.ts',
  'src/lib/components/page-banner/PageBannerHeader.svelte',
  'src/lib/components/page-banner/banner-state.svelte.ts',
  'src/lib/api/appearances.ts',
  'src/lib/state/memory/appearances.ts',
  'src/app/ReaderPage.svelte',
  'src/lib/api/reader.ts',
  'src/app/MyWorkPage.svelte',
  'src/app/LibraryPage.svelte',
  'src/lib/api/library.ts',
  'src/lib/state/library.svelte.ts',
  'src/lib/features/ai/WorkspaceAiDialog.svelte',
  'src/lib/features/ai/WorkspaceAiAnswerView.svelte',
  'src/lib/features/ai/WorkspaceAiSources.svelte',
  'src/lib/features/ai/workspace-qa-session.svelte.ts',
  'src/lib/features/ai/citation-markdown.ts',
  'src/lib/features/ai/BoardAiAutofillDialog.svelte',
  'src/lib/features/ai/autofill-report.ts',
  'src/lib/features/ai/SaveBriefing.svelte',
  'src/lib/features/ai/briefing-page.ts',
  'src/lib/features/ai/DraftsDialog.svelte',
  'src/lib/features/ai/ActionItemsDialog.svelte',
  'src/lib/features/ai/FlashcardDraftsDialog.svelte',
  'src/lib/features/ai/draft-rows.svelte.ts',
  'src/lib/features/ai/editable-containers.ts',
] as const;

/**
 * Features fetched only when they are opened (a body's `/`, a board's insights), kept out
 * by folder: no module of one is in the static closure of the boot or a pre-auth entry
 * (`PREAUTH_ENTRIES`) or of `WorkspaceShellHost`; the pages that open one (`BoardPage`,
 * `WikiPage`, `FileViewer`, `OrgHost`) hold only the modules that open it (`opens`, a host
 * and its opener), never the feature itself. The board's insights and its automations have
 * no opener of their own: `BoardPage` imports their dialog on demand, as the organization's
 * screen (`OrgHost`) does its webhooks. A module of a feature kept outside its folder
 * (`elsewhere`) is kept out the same way, and a pre-auth entry names it to preload for
 * nothing it imports on demand either.
 */
export const LAZY_FEATURES: readonly {
  directory: string;
  opens: readonly string[];
  elsewhere?: readonly string[];
}[] = [
  {
    directory: 'src/lib/features/filing-compare/',
    opens: ['FilingCompareHost.svelte', 'opener.svelte.ts'],
  },
  { directory: 'src/lib/features/board-insights/', opens: [] },
  { directory: 'src/lib/features/automations/', opens: [] },
  // An organization's webhooks: fetched when an administrator opens them on its screen.
  // Their state's values go with them: the memory backend, in every pre-auth closure,
  // and the organization's state import its types alone.
  {
    directory: 'src/lib/features/organization/webhooks/',
    opens: [],
    elsewhere: ['src/lib/state/org-webhooks.ts'],
  },
  { directory: 'src/lib/features/card/wiki-revisions/', opens: [] },
  // Self-hosted vector maps (MapLibre GL + PMTiles): dynamically imported only when a
  // Map board view, card location/route map, or TripRouteMap vector mode is opened.
  { directory: 'src/lib/components/vector-map/', opens: [] },
  { directory: 'src/lib/features/views/map/', opens: [] },
  { directory: 'node_modules/maplibre-gl/', opens: [] },
  { directory: 'node_modules/pmtiles/', opens: [] },
  // The canvas view of a board and its engines (Svelte Flow, dagre): dynamically imported
  // when one is opened, dagre when its layout is asked for.
  { directory: 'src/lib/features/canvas/', opens: [] },
  { directory: 'node_modules/@xyflow/', opens: [] },
  { directory: 'node_modules/@dagrejs/', opens: [] },
  // Sandboxed HWP/HWPX web studio (`vendor/rhwp-studio` + `@rhwp/core`): isolated inside
  // `editor-frame.html` and reached only behind dynamic `import()` of `FileEditor`.
  { directory: 'src/editor-frame/', opens: [] },
  { directory: 'vendor/rhwp-studio/', opens: [] },
  { directory: 'node_modules/@fvoci/rhwp-studio/', opens: [] },
  { directory: 'node_modules/@rhwp/core/', opens: [] },
  // Strictly lazy KaTeX renderer and FSRS flashcard feature: never statically bundled
  // into pre-auth boot, WorkspaceShellHost, Kanban, BoardPage, WikiPage, or FileViewer.
  { directory: 'node_modules/katex/', opens: [] },
  { directory: 'src/lib/features/fsrs/', opens: [] },
  // What is kept on the browser for when the connection drops: fetched once somebody is
  // signed in, with what sends the changes that waited (`AccountRequests.offline`).
  {
    directory: 'src/lib/offline/',
    opens: [],
    elsewhere: ['src/lib/api/offline.ts'],
  },
  { directory: 'node_modules/idb/', opens: [] },
  // Strictly lazy inline comment threads & Suggest Edits review UI.
  { directory: 'src/lib/features/card/inline-review/', opens: [] },
  { directory: 'src/lib/features/journal/', opens: [] },
  // Routines and their grass: their page, and Today's strip, which the hub fetches when shown.
  { directory: 'src/lib/features/routines/', opens: [] },
  { directory: 'src/lib/features/migration-hub/', opens: [] },
  // The secret accounting data workbench: fetched only when its page opens, which only an
  // organization the operator turned the module on for has (`WorkspacePane`); its calls
  // come with it (`ServerRequests.accountingData`).
  {
    directory: 'src/lib/features/accounting-data/',
    opens: [],
    elsewhere: [
      'src/app/AccountingDataPage.svelte',
      'src/app/AccountingNavButton.svelte',
      'src/lib/api/accounting-data.ts',
    ],
  },
  // The goals of a workspace: only their page opens them.
  { directory: 'src/lib/features/goals/', opens: [] },
  // A wiki's page shown as slides: fetched when a reader first presents one.
  { directory: 'src/lib/features/wiki-slides/', opens: [] },
  // The taste and place catalogs: fetched with their page (`CatalogPage`), their client
  // with them (`ServerRequests.catalogs`), the vector map only when the map is shown.
  {
    directory: 'src/lib/features/catalog/',
    opens: [],
    elsewhere: ['src/lib/api/catalogs.ts', 'src/app/CatalogPage.svelte'],
  },
  // The reader (clips, feeds, highlights): its page is fetched when it is opened, its
  // client (`api/reader.ts`) on its first request.
  { directory: 'src/lib/features/reader/', opens: [], elsewhere: ['src/lib/api/reader.ts'] },
  { directory: 'src/lib/features/library/', opens: [] },
  // The reader's work across the boards: its page is fetched when it is opened, and with it
  // the virtual list, which nothing else draws with.
  {
    directory: 'src/lib/features/my-work/',
    opens: [],
    elsewhere: ['src/app/MyWorkPage.svelte'],
  },
  { directory: 'node_modules/@tanstack/svelte-virtual/', opens: [] },
  { directory: 'node_modules/@tanstack/virtual-core/', opens: [] },
  // Zotero bootstrap plugin download and setup guide: loaded lazily inside AccountSettings.
  { directory: 'src/lib/features/zotero-plugin/', opens: [] },
];
