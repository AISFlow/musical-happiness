/**
 * The four exports of a three-line table: Markdown that the body's reader
 * makes a table of, LaTeX with booktabs and every reserved character
 * escaped, a Word package that is well-formed and ruled three times, and a
 * Hangul package that rhwp (the app's own HWP engine) opens and draws.
 */
import { HwpDocument } from '@rhwp/core';
import { SaxesParser } from 'saxes';
import { describe, expect, it } from 'vitest';

import { readMarkdown } from '../../../src/lib/editor/markdown-paste.ts';
import { tablesDocx } from '../../../src/lib/features/academic/export/docx.ts';
import { tablesHwpx } from '../../../src/lib/features/academic/export/hwpx.ts';
import { escapeTex, tableLatex } from '../../../src/lib/features/academic/export/latex.ts';
import {
  escapeMarkdown,
  tableMarkdown,
} from '../../../src/lib/features/academic/export/markdown.ts';
import { escapeXml } from '../../../src/lib/features/academic/export/xml.ts';
import { cell, type AcademicTable } from '../../../src/lib/features/academic/table/model.ts';
import { listZipMembers, readZipMember } from '../../../tools/zip.ts';
import { startRhwp } from '../../support/hwp-files.ts';

const TABLE: AcademicTable = {
  caption: 'Table 2. OLS of ROA_t on R&D 100% & 기업규모',
  head: [
    [cell(''), cell('(1)'), cell('(2)')],
    [cell('Dependent variable'), cell('ROA'), cell('ROE')],
  ],
  body: [
    [cell('Size_{t-1}'), cell('0.123', '***'), cell('-0.050', '*')],
    [cell(''), cell('(4.12)'), cell('(-1.70)')],
    [cell('Industry FE'), cell('Yes'), cell('No')],
    [cell('N'), cell('1,234'), cell('1,230')],
  ],
  align: ['left', 'center', 'center'],
  notes: [
    't-statistics in parentheses; $ in KRW # and ^ kept.',
    '*** p<0.01, ** p<0.05, * p<0.10.',
  ],
};

/** Parses `xml`, failing on anything not well-formed; gives the names of its elements. */
function elements(xml: string): string[] {
  const names: string[] = [];
  const parser = new SaxesParser({ xmlns: false });
  parser.on('opentag', (tag) => names.push(tag.name));
  parser.on('error', (error) => {
    throw error;
  });
  parser.write(xml).close();
  return names;
}

describe('Markdown', () => {
  it('escapes stars and pipes, and reads back as a table with its notes', () => {
    expect(escapeMarkdown('a|b *c* _d_ [e] <f>')).toBe('a\\|b \\*c\\* \\_d\\_ \\[e\\] \\<f\\>');
    const markdown = tableMarkdown(TABLE);
    expect(markdown).toContain('| Dependent variable | (1) ROA | (2) ROE |');
    expect(markdown).toContain('0.123\\*\\*\\*');
    const { content } = readMarkdown(markdown);
    const table = content.find((node) => node.type === 'table');
    expect(table?.content).toHaveLength(5);
    const text = JSON.stringify(table);
    expect(text).toContain('0.123***');
    expect(text).toContain('Size_{t-1}');
    expect(content.filter((node) => node.type === 'paragraph')).toHaveLength(3);
  });
});

describe('LaTeX', () => {
  it('escapes what TeX reserves', () => {
    expect(escapeTex('100% & R_D #1 $5 ^ ~ {x} \\')).toBe(
      '100\\% \\& R\\_D \\#1 \\$5 \\textasciicircum{} \\textasciitilde{} \\{x\\} \\textbackslash{}',
    );
  });

  it('is a booktabs table with raised stars, three rules and kotex for Hangul', () => {
    const tex = tableLatex(TABLE);
    expect(tex).toContain('\\begin{tabular}{lcc}');
    expect(tex.match(/\\toprule|\\midrule|\\bottomrule/g)).toEqual([
      '\\toprule',
      '\\midrule',
      '\\bottomrule',
    ]);
    expect(tex).toContain('0.123$^{***}$');
    expect(tex).toContain('Size\\_\\{t-1\\}');
    expect(tex).toContain('R\\&D 100\\% \\& 기업규모');
    expect(tex).toContain('% \\usepackage{kotex}');
    expect(tex).not.toMatch(/\|/);
    const lines = tex.split('\n');
    const rows = lines.slice(lines.indexOf('\\toprule'), lines.indexOf('\\bottomrule'));
    expect(rows.filter((line) => line.endsWith('\\\\'))).toHaveLength(6);
    expect(rows.every((line) => line.startsWith('\\') || line.split(' & ').length === 3)).toBe(
      true,
    );
  });
});

describe('XML text', () => {
  it('escapes markup and drops what XML 1.0 forbids', () => {
    expect(escapeXml('a<b>&"\'\u0001\u0009z\ud800')).toBe('a&lt;b&gt;&amp;&quot;&apos;\tz');
  });
});

describe('Word', () => {
  const docx = Buffer.from(tablesDocx([TABLE, TABLE]));

  it('is an OPC package of well-formed parts', () => {
    expect(listZipMembers(docx)).toEqual([
      '[Content_Types].xml',
      '_rels/.rels',
      'word/document.xml',
      'word/_rels/document.xml.rels',
      'word/styles.xml',
    ]);
    for (const name of listZipMembers(docx)) elements(readZipMember(docx, name).toString('utf8'));
  });

  it('rules each table three times and nowhere else', () => {
    const xml = readZipMember(docx, 'word/document.xml').toString('utf8');
    expect(elements(xml).filter((name) => name === 'w:tbl')).toHaveLength(2);
    const borders = /<w:tblBorders>.*?<\/w:tblBorders>/.exec(xml)?.[0] ?? '';
    expect(borders).toContain('<w:top w:val="single" w:sz="12"');
    expect(borders).toContain('<w:bottom w:val="single" w:sz="12"');
    for (const side of ['left', 'right', 'insideH', 'insideV']) {
      expect(borders).toContain(`<w:${side} w:val="nil"/>`);
    }
    // The rule under the header: the three cells of the last header row of each table.
    expect(xml.match(/<w:tcBorders><w:bottom w:val="single" w:sz="6"/g)).toHaveLength(6);
    expect(xml.match(/<w:tblHeader\/>/g)).toHaveLength(4);
    expect(xml).toContain('<w:vertAlign w:val="superscript"/></w:rPr><w:t>***</w:t>');
    expect(xml).toContain('R&amp;D 100% &amp; 기업규모');
  });
});

describe('Hangul', () => {
  const hwpx = tablesHwpx([TABLE]);

  it('is an OCF package, `mimetype` first and stored, of well-formed parts', () => {
    const archive = Buffer.from(hwpx);
    const names = listZipMembers(archive);
    expect(names[0]).toBe('mimetype');
    expect(readZipMember(archive, 'mimetype').toString('utf8')).toBe('application/hwp+zip');
    for (const name of names.slice(1)) elements(readZipMember(archive, name).toString('utf8'));
    const section = readZipMember(archive, 'Contents/section0.xml').toString('utf8');
    expect(section.match(/<hp:tc /g)).toHaveLength(18);
    expect(section).toContain('repeatHeader="1"');
  });

  it('opens in rhwp with its table, its cells and its text drawn', () => {
    startRhwp();
    const document = new HwpDocument(hwpx);
    try {
      expect(document.pageCount()).toBe(1);
      const text = document.getPageText(0);
      expect(text).toContain('Table 2. OLS of ROA_t on R&D 100% & 기업규모');
      expect(text).toContain('t-statistics in parentheses');
      const cellText = document.getTextInCell(0, 1, 0, 6, 0, 0, 20);
      expect(cellText).toContain('Size_{t-1}');
      expect(document.getTextInCell(0, 1, 0, 7, 0, 0, 20)).toContain('0.123');
      // Drawn: three horizontal rules across the table, thick, thin, thick, and nothing upright.
      const lines = [
        ...document
          .renderPageSvg(0)
          .matchAll(
            /<line x1="([\d.]+)" y1="([\d.]+)" x2="([\d.]+)" y2="([\d.]+)"[^>]*stroke-width="([\d.]+)"/g,
          ),
      ];
      expect(lines).toHaveLength(3);
      expect(lines.every((line) => line[2] === line[4] && line[1] !== line[3])).toBe(true);
      const [top, under, bottom] = lines.map((line) => Number(line[5]));
      expect(top).toBeGreaterThan(under ?? 0);
      expect(bottom).toBe(top);
    } finally {
      document.free();
    }
  });

  it('borders the first header row on top, the last header row thin below, the body thick below', () => {
    const header = readZipMember(Buffer.from(hwpx), 'Contents/header.xml').toString('utf8');
    const fill = (id: number): string =>
      new RegExp(`<hh:borderFill id="${id}".*?</hh:borderFill>`).exec(header)?.[0] ?? '';
    const section = readZipMember(Buffer.from(hwpx), 'Contents/section0.xml').toString('utf8');
    const ids = [...section.matchAll(/<hp:tc [^>]*borderFillIDRef="(\d+)"/g)].map((m) =>
      Number(m[1]),
    );
    expect(
      ids.slice(0, 3).every((id) => fill(id).includes('<hh:topBorder type="SOLID" width="0.4 mm"')),
    ).toBe(true);
    expect(
      ids
        .slice(3, 6)
        .every((id) => fill(id).includes('<hh:bottomBorder type="SOLID" width="0.12 mm"')),
    ).toBe(true);
    expect(
      ids
        .slice(15)
        .every((id) => fill(id).includes('<hh:bottomBorder type="SOLID" width="0.4 mm"')),
    ).toBe(true);
    expect(ids.slice(6, 15).every((id) => fill(id).includes('<hh:bottomBorder type="NONE"'))).toBe(
      true,
    );
    expect(ids.every((id) => fill(id).includes('<hh:leftBorder type="NONE"'))).toBe(true);
  });
});
