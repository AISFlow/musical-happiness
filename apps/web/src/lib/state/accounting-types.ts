/**
 * The secret accounting data module of a workspace (`/w/{workspaceId}/accounting-data`),
 * part of the data boundary (`backend.ts`): a read-only bridge, through the server, to the
 * accounting data service the server's operator runs. The app knows no dataset of it:
 * the variables, curated views, licence classes and releases are the service's, read
 * from its dictionary and status, and the documents it answers are read where they are
 * shown (`features/accounting-data/documents.ts`).
 */

/** The format an extraction is stored in. */
export type AccountingExportFormat = 'csv' | 'parquet';

/** A declarative specification of an extraction, by the service's identifiers. */
export interface AccountingSpec {
  variables: string[];
  releaseId?: string;
  curatedView?: string;
  periodFrom?: string;
  periodTo?: string;
  corpCodes?: string[];
  basis?: string;
  pointInTime?: boolean;
  selectionPolicy?: string;
  missingPolicy?: string;
  dictionaryVersion?: string;
}

/** What an extraction takes: a specification, or its TOML text, exactly one. */
export type AccountingExtraction = { spec: AccountingSpec } | { specToml: string };

/** A preview of up to `limit` (1-500) rows. */
export interface AccountingPreviewRequest {
  extraction: AccountingExtraction;
  limit: number;
  allowLicensed?: boolean;
}

/** An extraction stored as a file of the board `containerId`, on a new card. */
export interface AccountingExportRequest {
  extraction: AccountingExtraction;
  format: AccountingExportFormat;
  fileName: string;
  containerId: string;
  allowLicensed?: boolean;
}

/** The file an extraction was stored as, and what the service said of it. */
export interface AccountingExport {
  fileId: string;
  containerId: string;
  cardId: string;
  name: string;
  size: number;
  format: AccountingExportFormat;
  releaseId: string;
  licenseClass: string;
  specSha256: string;
  rows?: number;
}

/** Where a value came from: an observation of a table, or raw bytes at a locator. */
export type AccountingLineageRequest = (
  { table: string; obsId: string } | { rawId: string; locator: string; resolver: string }
) & { allowLicensed?: boolean };

/** A JSON object the service answered, as it answered it. */
export type AccountingDocument = Readonly<Record<string, unknown>>;

/** The module's calls, each for the workspace `workspaceId`. */
export interface AccountingData {
  status(workspaceId: string, signal?: AbortSignal): Promise<AccountingDocument>;
  dictionary(workspaceId: string, signal?: AbortSignal): Promise<AccountingDocument>;
  preview(
    workspaceId: string,
    request: AccountingPreviewRequest,
    signal?: AbortSignal,
  ): Promise<AccountingDocument>;
  exportToDrive(workspaceId: string, request: AccountingExportRequest): Promise<AccountingExport>;
  lineage(
    workspaceId: string,
    request: AccountingLineageRequest,
    signal?: AbortSignal,
  ): Promise<AccountingDocument>;
}

/** Where a backend has the module; none in memory or through a public link. */
export interface AccountingDataOfBackend {
  /** The module's calls, fetched with their code the first time its page opens. */
  readonly accountingData?: () => Promise<AccountingData>;
}
