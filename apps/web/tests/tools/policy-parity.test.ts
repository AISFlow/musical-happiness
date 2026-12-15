/**
 * The content security policy is written in three places: the server sends it
 * (`crates/server/src/web/csp.rs`), the tools that serve a build to the browser tests send
 * it (`tools/build/inline-scripts.ts`), and each frame carries its own in its document.
 * The server's source is read as text here, so that one cannot change without the other.
 *
 * @vitest-environment jsdom
 */
import { readFileSync } from 'node:fs';
import path from 'node:path';

import { describe, expect, it } from 'vitest';

import { contentSecurityPolicy, staticHeaders } from '../../tools/build/inline-scripts.ts';

const read = (file: string): string =>
  readFileSync(path.resolve(import.meta.dirname, '../../../..', file), 'utf8');

/** The directives a text names between double quotes, each once, in order of their names. */
function directivesIn(source: string): string[] {
  const found = new Set<string>();
  for (const [, literal = ''] of source.matchAll(/"([^"\n]*)"/g)) {
    for (const directive of literal.split('; ')) {
      // One written with a place to fill (`{origin}`) is the same directive made wider at run time.
      if (/^[a-z]+(-[a-z]+)+ [^{}]+$/.test(directive)) found.add(directive);
    }
  }
  return [...found].sort();
}

/** The policy a document carries in its own `<meta http-equiv>`. */
const metaPolicy = (html: string): string =>
  new DOMParser()
    .parseFromString(html, 'text/html')
    .querySelector('meta[http-equiv="Content-Security-Policy" i]')
    ?.getAttribute('content') ?? '';

describe('the content security policy, wherever it is written', () => {
  it('is the same from the server and from the tools that serve a build', () => {
    const server = read('crates/server/src/web/csp.rs');
    const strict = server.slice(
      server.indexOf('fn strict_index_csp'),
      server.indexOf('#[cfg(test)]'),
    );
    expect(directivesIn(strict)).toEqual(contentSecurityPolicy([]).split('; ').sort());
    // The hashes of `csp.json` go after 'self', in script-src: the server's header is held to it in
    // its own tests (`crates/server/tests/web.rs`), the tools' here.
    expect(contentSecurityPolicy(["'sha256-abc='"])).toContain("script-src 'self' 'sha256-abc='");
  });

  it('sandboxes a document under static/ the same way from both', () => {
    const [, policy] =
      /const STATIC_DOCUMENT_POLICY: &str = "([^"]+)";/.exec(read('crates/server/src/web.rs')) ??
      [];
    expect(policy).toBe("sandbox allow-scripts; frame-ancestors 'self'");
    for (const active of [
      'viewer-frame.html',
      'index.HTM',
      '/static/favicon.svg',
      'ICON.SVG',
      'doc.xhtml',
      'feed.xml',
    ]) {
      expect(staticHeaders(active)['Content-Security-Policy'], active).toBe(policy);
    }
    expect(staticHeaders('app.js')['Content-Security-Policy']).toBeUndefined();
    expect(staticHeaders('/static/logo.png')['Content-Security-Policy']).toBeUndefined();
  });

  it('is one policy in both frames, which may start workers from blobs and reach no network', () => {
    const viewer = metaPolicy(read('apps/web/static/viewer-frame.html'));
    expect(viewer).toBe(metaPolicy(read('apps/web/static/editor-frame.html')));
    const directives = viewer.split('; ');
    expect(directives).toContain("default-src 'none'");
    expect(directives).toContain("connect-src 'none'");
    expect(directives).toContain('worker-src blob:');
    expect(directives).toContain("script-src 'self' 'wasm-unsafe-eval'");
    // The page that holds the frames lets its own workers start the same way, and frames nothing else.
    const page = contentSecurityPolicy([]).split('; ');
    expect(page).toContain("worker-src 'self' blob:");
    expect(page).toContain("default-src 'self'");
    expect(page.some((directive) => /^(frame|child)-src /.test(directive))).toBe(false);
  });
});
