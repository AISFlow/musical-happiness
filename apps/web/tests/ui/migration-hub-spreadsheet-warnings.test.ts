/**
 * Structured spreadsheet warnings inside Migration Hub preview and launchpad
 * render localized sentences in both English and Korean, never raw wire codes.
 */
import { cleanup, render, screen } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import MigrationPreviewStep from '$lib/features/migration-hub/MigrationPreviewStep.svelte';
import SoftLandingLaunchpad from '$lib/features/migration-hub/SoftLandingLaunchpad.svelte';
import { setLocale } from '$lib/i18n/paraglide/runtime.js';
import type { ContainerPlace } from '$lib/logic/urls.ts';
import type { ImportWarning } from '$lib/state/import-types.ts';
import type {
  CommitMigrationResponse,
  PreparedMigrationUpload,
} from '$lib/state/migration-types.ts';

afterEach(() => {
  cleanup();
  void setLocale('en', { reload: false });
  document.body.replaceChildren();
});

const SPREADSHEET_WARNINGS: ImportWarning[] = [
  {
    code: 'csv_row_warning',
    item: 'row 1',
    reason: '',
    spreadsheetWarning: { code: 'headerMissing', row: 1, column: 1, name: 'B' },
  },
  {
    code: 'csv_row_warning',
    item: 'row 4',
    reason: '',
    spreadsheetWarning: { code: 'valueMismatch', row: 4, column: 2, propertyType: 'number' },
  },
  {
    code: 'csv_row_warning',
    item: 'warn.csv',
    reason: '',
    spreadsheetWarning: { code: 'more', count: 6 },
  },
];

const PREPARED: PreparedMigrationUpload = {
  uploadId: 'u-1',
  fileName: 'warn.csv',
  fileBytes: 512,
  inspection: {
    detectedFormat: 'spreadsheet',
    sourceProduct: 'CSV / TSV',
    targetModules: ['board'],
    estimatedItems: 105,
    attachmentCount: 0,
    detectedAuthors: [],
    availableMembers: [],
    warnings: SPREADSHEET_WARNINGS,
    conceptBridgeKey: 'spreadsheet_csv',
  },
};

const COMMITTED: CommitMigrationResponse = {
  detectedFormat: 'spreadsheet',
  sourceProduct: 'CSV / TSV',
  conceptBridgeKey: 'spreadsheet_csv',
  createdContainers: [{ id: 'b-1', kind: 'board', title: 'Warn', path: '/w/ws-1/boards/b-1' }],
  summary: {
    format: 'spreadsheet',
    imported: {
      boards: 1,
      wikis: 0,
      cards: 105,
      pages: 0,
      comments: 0,
      files: 0,
    },
    membersLeftOut: 0,
    containerIds: ['b-1'],
    skipped: [],
    warnings: SPREADSHEET_WARNINGS,
  },
};

const RAW_CODES = ['headerMissing', 'valueMismatch', 'csv_row_warning'];

describe('Migration Hub structured spreadsheet warnings', () => {
  it('renders localized English and Korean sentences in preview and launchpad, never raw codes', async () => {
    for (const [locale, expected] of [
      [
        'en',
        [
          'Row 1, column B: The column has no header, and is named B',
          'Row 4, column C: The value doesn’t fit this property type (Number), and was left out',
          '6 more notes',
        ],
      ],
      [
        'ko',
        [
          '1행 B열: 머리글이 없는 열이라 이름을 B(으)로 붙였습니다',
          '4행 C열: 숫자 유형 속성에 맞는 값이 아니어서 뺐습니다',
          '알림 6개 더',
        ],
      ],
    ] as const) {
      await setLocale(locale, { reload: false });
      render(MigrationPreviewStep, {
        prepared: PREPARED,
        ownSpace: true,
        members: [],
        authorMap: {},
        skipDuplicates: false,
        keepScheduling: false,
        committing: false,
        onAuthorChange: vi.fn(),
        onSkipDuplicatesChange: vi.fn(),
        onKeepSchedulingChange: vi.fn(),
        onChangeFile: vi.fn(),
        onCommit: vi.fn(),
      });
      const previewList = screen.getByTestId('migration-preview-warnings');
      for (const line of expected) expect(previewList).toHaveTextContent(line);
      for (const raw of RAW_CODES) expect(previewList).not.toHaveTextContent(raw);
      cleanup();

      render(SoftLandingLaunchpad, {
        workspaceId: 'ws-1',
        workspaceName: 'Personal',
        result: COMMITTED,
        inspection: { targetModules: ['board'], detectedAuthors: [] },
        ownSpace: true,
        containerHref: (place: ContainerPlace) => `/w/${place.workspaceId}/boards/${place.id}`,
        onOpenContainer: vi.fn(),
        onImportAnother: vi.fn(),
      });
      const launchpadList = screen.getByTestId('launchpad-warnings');
      for (const line of expected) expect(launchpadList).toHaveTextContent(line);
      for (const raw of RAW_CODES) expect(launchpadList).not.toHaveTextContent(raw);
      cleanup();
    }
  });
});
