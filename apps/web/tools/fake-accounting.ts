/**
 * The operator's read-only accounting data service, faked for the end-to-end tests
 * against the real server (`tools/live-server.ts`): the server's accounting data module is
 * pointed at it (`accounting_data_url`, with the token `FAKE_ACCOUNTING_TOKEN`). It speaks
 * the service's protocol (`/v1/health`, `/v1/releases/current`, `/v1/dictionary`,
 * `/v1/extract/preview`, `/v1/extract/export`, `/v1/lineage/resolve`) over a small
 * synthetic dataset: made-up entities, periods and variables, nothing of any real
 * company, filing or licensed source. The variable `v_licensed` is of the class
 * `licensed_demo`, refused (403 `licensed_data`) unless the request allows licensed data.
 *
 * Every request is kept, and `GET /_fake/requests` answers them (method, path, the
 * authorization's scheme, body), so that a test can say what reached the service and
 * that nothing of the reader did. It listens on a port of the loopback interface that
 * the system picks.
 */
import { createServer, type IncomingMessage, type ServerResponse } from 'node:http';

/** The token the live server is given as its operator's: printable ASCII, 32 characters or more. */
export const FAKE_ACCOUNTING_TOKEN = 'synthetic-live-accounting-token-0123456789';

const RELEASE_ID = 'rel-synthetic-1';
const DICTIONARY_VERSION = 'dict-synthetic-1';
const SPEC_SHA256 = '5e'.repeat(32);

interface Variable {
  name: string;
  labelKo: string;
  category: string;
  sourceTable: string;
  unit: string;
  licenseClass: string;
}

const variable = (name: string, labelKo: string, table: string, unit: string): Variable => ({
  name,
  labelKo,
  category: 'synthetic',
  sourceTable: table,
  unit,
  licenseClass: table === 'obs_licensed' ? 'licensed_demo' : 'public_demo',
});

const VARIABLES: readonly Variable[] = [
  variable('v_alpha', '합성 지표 알파', 'obs_public', 'KRW'),
  variable('v_beta', '합성 지표 베타', 'obs_public', 'ratio'),
  variable('v_gamma', '합성 지표 감마', 'obs_public', 'count'),
  variable('v_delta', '합성 지표 델타', 'obs_public', 'KRW'),
  variable('v_licensed', '합성 라이선스 지표', 'obs_licensed', 'KRW'),
];

const view = (name: string, labelKo: string, variables: string[]) => ({
  name,
  labelKo,
  descriptionKo: `합성 데이터의 ${labelKo}`,
  grain: ['entity', 'period'],
  columns: ['entity', 'period', 'basis'],
  corpColumn: 'entity',
  periodColumn: 'period',
  basisColumn: 'basis',
  sources: ['obs_public'],
  defaultVariables: variables,
  variables: VARIABLES.map((one) => one.name),
});

const VIEWS = [
  view('panel_entity_period', '기업-연도 패널', ['v_alpha', 'v_beta']),
  view('panel_periodic_report', '정기보고서 재무 패널', ['v_alpha', 'v_delta']),
  view('panel_audit', '외부감사·KAM·내부회계', ['v_gamma']),
  view('panel_mdna', 'MD&A 정량 일관성', ['v_beta', 'v_gamma']),
];

const ENTITIES = Array.from({ length: 12 }, (_, at) => `E${String(at + 1).padStart(3, '0')}`);
const PERIODS = ['2021', '2022', '2023'];

interface Kept {
  method: string;
  path: string;
  authorization: string;
  body: unknown;
}

async function read(request: IncomingMessage): Promise<string> {
  const chunks: Buffer[] = [];
  for await (const chunk of request) chunks.push(chunk as Buffer);
  return Buffer.concat(chunks).toString('utf8');
}

function answerJson(response: ServerResponse, status: number, body: unknown): void {
  response.writeHead(status, { 'content-type': 'application/json' });
  response.end(JSON.stringify(body));
}

const refuse = (response: ServerResponse, status: number, error: string): void => {
  answerJson(response, status, { error, detail: `synthetic refusal: ${error}` });
};

/** The variables a request asks for: of its `spec`, or read from its `specToml`. */
function asked(body: Record<string, unknown>): string[] | undefined {
  const spec = body.spec;
  const toml = body.specToml;
  if ((spec === undefined) === (toml === undefined)) return undefined;
  if (typeof toml === 'string') {
    const list = /variables\s*=\s*\[([^\]]*)\]/.exec(toml)?.[1] ?? '';
    return [...list.matchAll(/"([^"]*)"/g)].map((match) => match[1] ?? '');
  }
  const variables = (spec as { variables?: unknown } | null)?.variables;
  return Array.isArray(variables) ? variables.map(String) : undefined;
}

/** The rows of the synthetic panel with `names`, each value made from where it is. */
function rowsOf(names: string[]): Record<string, string | number | null>[] {
  return ENTITIES.flatMap((entity, at) =>
    PERIODS.map((period, step) => {
      const row: Record<string, string | number | null> = { entity, period, basis: 'synthetic' };
      names.forEach((name, column) => {
        const seed = (at + 1) * 37 + step * 11 + column * 5;
        row[name] = name === 'v_gamma' && seed % 7 === 0 ? null : (seed % 997) / 10;
      });
      row.obs_id = `obs-${entity}-${period}`;
      row.status = names.some((name) => row[name] === null) ? 'missing' : 'ok';
      return row;
    }),
  );
}

function columnsOf(names: string[]) {
  const known = new Map(VARIABLES.map((one) => [one.name, one]));
  return [
    { name: 'entity', role: 'spine' },
    { name: 'period', role: 'spine' },
    { name: 'basis', role: 'policy' },
    ...names.map((name) => ({
      name,
      role: 'variable',
      variable: name,
      labelKo: known.get(name)?.labelKo,
      unit: known.get(name)?.unit,
    })),
    { name: 'obs_id', role: 'provenance', joinUnit: 'observation', variable: names[0] },
    { name: 'status', role: 'status' },
  ];
}

/** The variables `body` asks for, once they are all known and allowed; otherwise refused. */
function checked(response: ServerResponse, body: Record<string, unknown>): string[] | undefined {
  const names = asked(body);
  if (!names || names.length === 0) {
    refuse(response, 422, 'invalid_spec');
    return undefined;
  }
  const known = new Map(VARIABLES.map((one) => [one.name, one]));
  if (names.some((name) => !known.has(name))) {
    refuse(response, 422, 'invalid_spec');
    return undefined;
  }
  const licensed = names.some((name) => known.get(name)?.licenseClass !== 'public_demo');
  if (licensed && body.allowLicensed !== true) {
    refuse(response, 403, 'licensed_data');
    return undefined;
  }
  return names;
}

function preview(response: ServerResponse, body: Record<string, unknown>): void {
  const names = checked(response, body);
  if (!names) return;
  const limit = typeof body.limit === 'number' ? body.limit : 50;
  if (!Number.isInteger(limit) || limit < 1 || limit > 500) {
    refuse(response, 422, 'invalid_spec');
    return;
  }
  const rows = rowsOf(names);
  const licensed = names.includes('v_licensed');
  const columns = columnsOf(names);
  answerJson(response, 200, {
    releaseId: RELEASE_ID,
    licenseClass: licensed ? 'mixed' : 'public_demo',
    licenseClasses: {
      obs_public: 'public_demo',
      ...(licensed ? { obs_licensed: 'licensed_demo' } : {}),
    },
    specSha256: SPEC_SHA256,
    canonicalSpecToml: `variables = [${names.map((name) => JSON.stringify(name)).join(', ')}]\n`,
    curatedView: 'panel_entity_period',
    grain: ['entity', 'period'],
    pointInTime: false,
    selectionPolicy: 'synthetic_primary',
    missingPolicy: 'keep_with_status',
    dictionaryVersion: DICTIONARY_VERSION,
    tables: { obs_public: 'build-public-1', ...(licensed ? { obs_licensed: 'build-l-1' } : {}) },
    columns: columns.map((column) => column.name),
    columnInfo: columns,
    provenanceColumns: ['obs_id'],
    totalMatchedRows: rows.length,
    rows: rows.slice(0, limit),
  });
}

function exported(response: ServerResponse, body: Record<string, unknown>): void {
  const names = checked(response, body);
  if (!names) return;
  const rows = rowsOf(names);
  const parquet = body.format === 'parquet';
  const header = ['entity', 'period', 'basis', ...names, 'obs_id', 'status'];
  const csv = [
    header.join(','),
    ...rows.map((row) => header.map((name) => String(row[name] ?? '')).join(',')),
  ].join('\n');
  const bytes = parquet
    ? Buffer.concat([Buffer.from('PAR1'), Buffer.from(csv), Buffer.from('PAR1')])
    : Buffer.from(`\ufeff${csv}\n`, 'utf8');
  const extension = parquet ? 'parquet' : 'csv';
  response.writeHead(200, {
    'content-type': parquet ? 'application/vnd.apache.parquet' : 'text/csv; charset=utf-8',
    'content-disposition': `attachment; filename="extract-${SPEC_SHA256.slice(0, 12)}.${extension}"`,
    'x-accounting-release-id': RELEASE_ID,
    'x-accounting-license-class': 'public_demo',
    'x-accounting-spec-sha256': SPEC_SHA256,
    'x-accounting-rows': String(rows.length),
  });
  response.end(bytes);
}

function lineage(response: ServerResponse, body: Record<string, unknown>): void {
  const { table, obsId } = body;
  if (typeof table !== 'string' || typeof obsId !== 'string') {
    refuse(response, 422, 'invalid_raw_id');
    return;
  }
  if (table !== 'obs_public' && table !== 'obs_licensed') {
    refuse(response, 404, 'unknown_table');
    return;
  }
  const snippet = `합성 원문 발췌: ${obsId}의 값은 이 문단에 적혀 있습니다.`;
  answerJson(response, 200, {
    table,
    obsId,
    rawId: `raw:synthetic/${obsId}`,
    locator: 'section-2/paragraph-3',
    resolver: 'synthetic_text',
    licenseClass: 'public_demo',
    snippet,
    snippetBytes: Buffer.byteLength(snippet),
    truncated: false,
    maxSnippetBytes: 8192,
  });
}

function documents(path: string): unknown {
  if (path === '/v1/health') {
    return {
      status: 'ok',
      latestReleaseId: RELEASE_ID,
      snapshotCount: 1,
      tableCount: 2,
      licenseClasses: ['public_demo', 'licensed_demo'],
      dictionaryVersion: DICTIONARY_VERSION,
    };
  }
  if (path === '/v1/releases/current') {
    return {
      releaseId: RELEASE_ID,
      parent: null,
      createdAt: '2026-01-01T00:00:00Z',
      note: '합성 테스트 릴리스',
      licenseClass: 'mixed',
      tables: [
        { table: 'obs_public', buildId: 'build-public-1', rows: 36, licenseClass: 'public_demo' },
        { table: 'obs_licensed', buildId: 'build-l-1', rows: 36, licenseClass: 'licensed_demo' },
      ].map((table) => ({ ...table, contentHash: 'c0'.repeat(32) })),
      curatedViews: VIEWS.map((one) => one.name),
      dictionaryVersion: DICTIONARY_VERSION,
    };
  }
  if (path === '/v1/dictionary') {
    return {
      dictionaryVersion: DICTIONARY_VERSION,
      dictionarySha256: 'd1'.repeat(32),
      variables: VARIABLES.map((one) => ({
        ...one,
        column: one.name.slice(2),
        filter: {},
        definitionKo: `${one.labelKo}: 테스트용으로 만든 값`,
        provenanceColumns: ['obs_id'],
      })),
      curatedViews: VIEWS,
      sources: {
        obs_public: {
          alias: 'p',
          labelKo: '합성 공개 표',
          grain: ['entity', 'period'],
          licenseClass: 'public_demo',
        },
        obs_licensed: {
          alias: 'l',
          labelKo: '합성 라이선스 표',
          grain: ['entity', 'period'],
          licenseClass: 'licensed_demo',
        },
      },
    };
  }
  return undefined;
}

const POSTS: Record<string, (response: ServerResponse, body: Record<string, unknown>) => void> = {
  '/v1/extract/preview': preview,
  '/v1/extract/export': exported,
  '/v1/lineage/resolve': lineage,
};

/** Starts the fake; its address (`http://127.0.0.1:<port>`), and how to stop it. */
export async function startFakeAccounting(): Promise<{ url: string; close: () => void }> {
  const kept: Kept[] = [];
  const server = createServer((request, response) => {
    void (async () => {
      const path = new URL(request.url ?? '/', 'http://fake').pathname;
      if (request.method === 'GET' && path === '/_fake/requests') {
        answerJson(response, 200, kept);
        return;
      }
      const text = await read(request);
      let body: unknown;
      try {
        body = text === '' ? null : JSON.parse(text);
      } catch {
        body = text;
      }
      const authorization = request.headers.authorization ?? '';
      kept.push({
        method: request.method ?? '',
        path,
        authorization: authorization.split(' ')[0] ?? '',
        body,
      });
      if (request.method !== 'GET' && request.method !== 'POST') {
        refuse(response, 405, 'method_not_allowed');
      } else if (authorization !== `Bearer ${FAKE_ACCOUNTING_TOKEN}`) {
        refuse(response, 401, 'unauthorized');
      } else if (request.method === 'GET' && documents(path) !== undefined) {
        answerJson(response, 200, documents(path));
      } else if (request.method === 'POST' && POSTS[path] && typeof body === 'object' && body) {
        POSTS[path](response, body as Record<string, unknown>);
      } else {
        refuse(response, 404, 'not_found');
      }
    })();
  });
  await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve));
  const address = server.address();
  if (address === null || typeof address === 'string') throw new Error('the fake has no port');
  return {
    url: `http://127.0.0.1:${String(address.port)}`,
    close: () => {
      server.close();
      server.closeAllConnections();
    },
  };
}
