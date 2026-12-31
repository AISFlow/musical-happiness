/**
 * Static route-page and primary-dialog Storybook coverage guard.
 *
 * Scans `apps/web/src/app/` for public route components and checks all 10 primary
 * shell/board dialogs to guarantee every public screen and dialog has a real
 * assembled story in `apps/web/stories/screens/` and is listed in the 6-viewport
 * `Overview.stories.ts` gallery.
 */
import { existsSync, readdirSync, readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

import ts from 'typescript';
import { describe, expect, it } from 'vitest';

const WEB_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const APP_DIR = path.join(WEB_ROOT, 'src/app');
const SCREENS_DIR = path.join(WEB_ROOT, 'stories/screens');

interface CoverageRef {
  readonly componentPath: string;
  readonly storyFile: string;
  readonly exports: readonly string[];
}

/** Public route screens under `src/app/` (plus standalone pre-auth/gate views). */
const ROUTE_COVERAGE: readonly CoverageRef[] = [
  {
    componentPath: 'src/app/TodayHubPage.svelte',
    storyFile: 'TodayAndShell.stories.ts',
    exports: ['TodayAll', 'TodayLearning', 'TodayReviews'],
  },
  {
    componentPath: 'src/app/BoardPage.svelte',
    storyFile: 'BoardViews.stories.ts',
    exports: ['Kanban', 'Table', 'Calendar', 'Gallery', 'Gantt', 'Canvas', 'Map', 'OpenCard'],
  },
  {
    componentPath: 'src/app/WikiPage.svelte',
    storyFile: 'Containers.stories.ts',
    exports: ['WikiReading', 'WikiMobileTreeDrawer'],
  },
  {
    componentPath: 'src/app/CoursePage.svelte',
    storyFile: 'Containers.stories.ts',
    exports: ['Course'],
  },
  {
    componentPath: 'src/app/JournalPage.svelte',
    storyFile: 'Containers.stories.ts',
    exports: ['Journal'],
  },
  {
    componentPath: 'src/app/DiaryPage.svelte',
    storyFile: 'Containers.stories.ts',
    exports: ['ThreeYearDiary'],
  },
  {
    componentPath: 'src/app/TripPage.svelte',
    storyFile: 'Containers.stories.ts',
    exports: ['Trip', 'TripEmpty'],
  },
  {
    componentPath: 'src/app/MyWorkPage.svelte',
    storyFile: 'WorkspacePages.stories.ts',
    exports: ['MyWork'],
  },
  {
    componentPath: 'src/app/GraphPage.svelte',
    storyFile: 'WorkspacePages.stories.ts',
    exports: ['KnowledgeGraph'],
  },
  {
    componentPath: 'src/app/RoutinesPage.svelte',
    storyFile: 'WorkspacePages.stories.ts',
    exports: ['Routines'],
  },
  {
    componentPath: 'src/app/GoalsPage.svelte',
    storyFile: 'WorkspacePages.stories.ts',
    exports: ['Goals'],
  },
  {
    componentPath: 'src/app/MyTimePage.svelte',
    storyFile: 'WorkspacePages.stories.ts',
    exports: ['MyTime'],
  },
  {
    componentPath: 'src/app/LibraryPage.svelte',
    storyFile: 'WorkspacePages.stories.ts',
    exports: ['PaperLibrary'],
  },
  {
    componentPath: 'src/app/CatalogPage.svelte',
    storyFile: 'WorkspacePages.stories.ts',
    exports: ['Catalog'],
  },
  {
    componentPath: 'src/app/ReaderPage.svelte',
    storyFile: 'WorkspacePages.stories.ts',
    exports: ['Reader'],
  },
  {
    componentPath: 'src/lib/features/account/SignInPage.svelte',
    storyFile: 'OuterAndPublic.stories.ts',
    exports: ['SignIn'],
  },
  {
    componentPath: 'src/app/VerifyEmailApp.svelte',
    storyFile: 'OuterAndPublic.stories.ts',
    exports: ['VerifyEmail'],
  },
  {
    componentPath: 'src/app/ConfirmEmailApp.svelte',
    storyFile: 'OuterAndPublic.stories.ts',
    exports: ['ConfirmEmail'],
  },
  {
    componentPath: 'src/app/ResetPasswordApp.svelte',
    storyFile: 'OuterAndPublic.stories.ts',
    exports: ['PasswordForgot', 'PasswordReset'],
  },
  {
    componentPath: 'src/app/RevertEmailApp.svelte',
    storyFile: 'OuterAndPublic.stories.ts',
    exports: ['RevertEmail'],
  },
  {
    componentPath: 'src/lib/features/account/OwnSpaceLocked.svelte',
    storyFile: 'OuterAndPublic.stories.ts',
    exports: ['OwnSpaceLocked'],
  },
  {
    componentPath: 'src/lib/features/shell/WorkspaceStart.svelte',
    storyFile: 'OuterAndPublic.stories.ts',
    exports: ['EmptyWorkspace'],
  },
  {
    componentPath: 'src/app/NotFound.svelte',
    storyFile: 'OuterAndPublic.stories.ts',
    exports: ['NotFound404'],
  },
  {
    componentPath: 'src/app/OrgHost.svelte',
    storyFile: 'OuterAndPublic.stories.ts',
    exports: ['OrganizationAdmin'],
  },
  {
    componentPath: 'src/app/OperatorAdminHost.svelte',
    storyFile: 'OuterAndPublic.stories.ts',
    exports: ['OperatorAdmin'],
  },
  {
    componentPath: 'src/app/MigrationHubPage.svelte',
    storyFile: 'OuterAndPublic.stories.ts',
    exports: ['MigrationHub'],
  },
  {
    componentPath: 'src/app/DocumentStudioPage.svelte',
    storyFile: 'OuterAndPublic.stories.ts',
    exports: ['DocumentStudio'],
  },
  {
    componentPath: 'src/app/PublicSitePage.svelte',
    storyFile: 'OuterAndPublic.stories.ts',
    exports: ['PublicSite'],
  },
  {
    componentPath: 'src/app/FormEntry.svelte',
    storyFile: 'OuterAndPublic.stories.ts',
    exports: ['IntakeForm'],
  },
  {
    componentPath: 'src/app/BookEntry.svelte',
    storyFile: 'OuterAndPublic.stories.ts',
    exports: ['BookingPage'],
  },
  {
    componentPath: 'src/app/SharedApp.svelte',
    storyFile: 'OuterAndPublic.stories.ts',
    exports: ['SharedWiki', 'SharedJournal', 'SharedTrip'],
  },
  {
    componentPath: 'src/app/SharedJournalPage.svelte',
    storyFile: 'OuterAndPublic.stories.ts',
    exports: ['SharedJournal'],
  },
  {
    componentPath: 'src/app/SharedTripPage.svelte',
    storyFile: 'OuterAndPublic.stories.ts',
    exports: ['SharedTrip'],
  },
];

/** Primary shell and board dialog/panel components assembled in `DialogsAndPanels.stories.ts`. */
const DIALOG_COVERAGE: readonly CoverageRef[] = [
  {
    componentPath: 'src/lib/features/search/SearchDialog.svelte',
    storyFile: 'DialogsAndPanels.stories.ts',
    exports: ['Search', 'SearchResults'],
  },
  {
    componentPath: 'src/lib/features/shell/SettingsDialog.svelte',
    storyFile: 'DialogsAndPanels.stories.ts',
    exports: ['Settings'],
  },
  {
    componentPath: 'src/lib/features/shell/ShareDialog.svelte',
    storyFile: 'DialogsAndPanels.stories.ts',
    exports: ['BoardShare'],
  },
  {
    componentPath: 'src/lib/features/shell/TrashDialog.svelte',
    storyFile: 'DialogsAndPanels.stories.ts',
    exports: ['Trash'],
  },
  {
    componentPath: 'src/lib/features/shell/PeopleDialog.svelte',
    storyFile: 'DialogsAndPanels.stories.ts',
    exports: ['Members'],
  },
  {
    componentPath: 'src/lib/features/shell/TemplatePicker.svelte',
    storyFile: 'DialogsAndPanels.stories.ts',
    exports: [
      'AddContainer',
      'AddContainerTemplates',
      'AddContainerKits',
      'AddContainerPrivate',
      'AddContainerPersonal',
    ],
  },
  {
    componentPath: 'src/lib/features/shell/ShortcutsDialog.svelte',
    storyFile: 'DialogsAndPanels.stories.ts',
    exports: ['KeyboardShortcuts'],
  },
  {
    componentPath: 'src/lib/features/board-insights/BoardInsightsDialog.svelte',
    storyFile: 'DialogsAndPanels.stories.ts',
    exports: ['BoardInsights'],
  },
  {
    componentPath: 'src/lib/features/automations/AutomationsSheet.svelte',
    storyFile: 'DialogsAndPanels.stories.ts',
    exports: ['BoardAutomations'],
  },
  {
    componentPath: 'src/lib/features/notifications/NotificationBell.svelte',
    storyFile: 'DialogsAndPanels.stories.ts',
    exports: ['Notifications'],
  },
];

/** Discovers internal Storybook-excluded route components dynamically from shell lazy chunks. */
function storybookGatedAppFiles(): Set<string> {
  const gated = new Set<string>();
  const pattern =
    /import\.meta\.env\.STORYBOOK\s*\?[^;]*?:\s*import\(['"]\.\/([^'"]+\.svelte)['"]\)/g;
  for (const host of ['WorkspacePane.svelte', 'WorkspaceShellHost.svelte']) {
    const source = readFileSync(path.join(APP_DIR, host), 'utf8');
    for (const match of source.matchAll(pattern)) {
      if (match[1]) gated.add(match[1]);
    }
  }
  return gated;
}

/** Discovers all public route page/app/host components in `src/app/`. */
function discoverPublicAppRoutes(): string[] {
  const gated = storybookGatedAppFiles();
  return readdirSync(APP_DIR)
    .filter((name) => name.endsWith('.svelte'))
    .filter((name) => name !== 'App.svelte' && !gated.has(name))
    .filter(
      (name) =>
        name.endsWith('Page.svelte') ||
        name.endsWith('App.svelte') ||
        name === 'OrgHost.svelte' ||
        name === 'OperatorAdminHost.svelte' ||
        name === 'NotFound.svelte' ||
        name === 'FormEntry.svelte' ||
        name === 'BookEntry.svelte',
    )
    .map((name) => `src/app/${name}`)
    .sort();
}

interface ParsedStoryFile {
  readonly title: string;
  readonly exports: string[];
  readonly text: string;
}

function unwrapExpression(expr: ts.Expression): ts.Expression {
  let current = expr;
  while (
    ts.isSatisfiesExpression(current) ||
    ts.isAsExpression(current) ||
    ts.isParenthesizedExpression(current)
  ) {
    current = current.expression;
  }
  return current;
}

function titleFromMetaObject(expr: ts.Expression): string {
  const unwrapped = unwrapExpression(expr);
  if (!ts.isObjectLiteralExpression(unwrapped)) return '';
  for (const prop of unwrapped.properties) {
    if (
      ts.isPropertyAssignment(prop) &&
      ts.isIdentifier(prop.name) &&
      prop.name.text === 'title' &&
      ts.isStringLiteral(prop.initializer)
    ) {
      return prop.initializer.text;
    }
  }
  return '';
}

function parseStoryFile(fileName: string): ParsedStoryFile {
  const fullPath = path.join(SCREENS_DIR, fileName);
  const text = readFileSync(fullPath, 'utf8');
  const sf = ts.createSourceFile(fullPath, text, ts.ScriptTarget.Latest, true);
  const exports: string[] = [];
  let title = '';

  const visit = (node: ts.Node): void => {
    if (
      ts.isVariableStatement(node) &&
      node.modifiers?.some((mod) => mod.kind === ts.SyntaxKind.ExportKeyword)
    ) {
      for (const decl of node.declarationList.declarations) {
        if (ts.isIdentifier(decl.name)) exports.push(decl.name.text);
      }
    }
    if (
      !title &&
      ts.isVariableDeclaration(node) &&
      ts.isIdentifier(node.name) &&
      node.name.text === 'meta' &&
      node.initializer
    ) {
      title = titleFromMetaObject(node.initializer);
    }
    if (!title && ts.isExportAssignment(node)) {
      title = titleFromMetaObject(node.expression);
    }
    ts.forEachChild(node, visit);
  };
  visit(sf);
  return { title, exports, text };
}

function toStoryId(title: string, exportName: string): string {
  const slug = (value: string): string =>
    value
      .replace(/([a-z])([A-Z0-9])/g, '$1-$2')
      .replace(/([0-9])([A-Z])/g, '$1-$2')
      .toLowerCase()
      .replace(/[^a-z0-9]+/g, '-')
      .replace(/^-+|-+$/g, '');
  return `${slug(title)}--${slug(exportName)}`;
}

function parseOverviewStoryIds(): string[] {
  const fullPath = path.join(SCREENS_DIR, 'Overview.stories.ts');
  const text = readFileSync(fullPath, 'utf8');
  const sf = ts.createSourceFile(fullPath, text, ts.ScriptTarget.Latest, true);
  const ids: string[] = [];
  const visit = (node: ts.Node): void => {
    if (
      ts.isVariableDeclaration(node) &&
      ts.isIdentifier(node.name) &&
      node.name.text === 'SCREEN_STORY_OPTIONS' &&
      node.initializer
    ) {
      const expr = ts.isAsExpression(node.initializer)
        ? node.initializer.expression
        : node.initializer;
      if (ts.isArrayLiteralExpression(expr)) {
        for (const el of expr.elements) {
          if (ts.isStringLiteral(el)) ids.push(el.text);
        }
      }
    }
    ts.forEachChild(node, visit);
  };
  visit(sf);
  return ids;
}

describe('Storybook full-screen route and dialog coverage', () => {
  const storyFiles = readdirSync(SCREENS_DIR)
    .filter((name) => name.endsWith('.stories.ts'))
    .sort();
  const parsed = new Map(storyFiles.map((file) => [file, parseStoryFile(file)]));

  it('covers every discovered public route page, app, and host under src/app/', () => {
    const discovered = discoverPublicAppRoutes();
    const covered = new Set(ROUTE_COVERAGE.map((entry) => entry.componentPath));
    const missing = discovered.filter((routePath) => !covered.has(routePath));
    expect(missing, 'un-storied public route components').toEqual([]);
  });

  it('registers real existing components and real exported stories for all routes and dialogs', () => {
    for (const entry of [...ROUTE_COVERAGE, ...DIALOG_COVERAGE]) {
      expect(existsSync(path.join(WEB_ROOT, entry.componentPath)), entry.componentPath).toBe(true);
      const story = parsed.get(entry.storyFile);
      expect(story, `missing story file ${entry.storyFile}`).toBeDefined();
      for (const exportName of entry.exports) {
        expect(story?.exports, `${entry.storyFile} missing ${exportName}`).toContain(exportName);
      }
    }
  });

  it('configures every screen story meta as fullscreen, tagged screen, with controls disabled', () => {
    for (const [file, info] of parsed) {
      if (file === 'Overview.stories.ts') continue;
      expect(info.title, `${file} title`).toMatch(/^Screens\/0[1-7] /);
      expect(info.text, `${file} tags`).toMatch(/tags:\s*\['screen'\]/);
      expect(info.text, `${file} layout`).toMatch(/layout:\s*'fullscreen'/);
      expect(info.text, `${file} controls`).toMatch(/controls:\s*\{\s*disable:\s*true\s*\}/);
    }
  });

  it('keeps Overview.stories.ts SCREEN_STORY_OPTIONS in 1-to-1 sync with all screen stories', () => {
    const allScreenIds: string[] = [];
    for (const [file, info] of parsed) {
      if (file === 'Overview.stories.ts') continue;
      for (const exportName of info.exports) {
        allScreenIds.push(toStoryId(info.title, exportName));
      }
    }
    const overviewIds = parseOverviewStoryIds();
    expect([...overviewIds].sort()).toEqual([...allScreenIds].sort());
  });
});
