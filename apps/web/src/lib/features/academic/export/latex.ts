/**
 * A table as LaTeX with `booktabs`: `\toprule` over the header, `\midrule`
 * under it, `\bottomrule` under the body, no vertical rules; the caption
 * above, the notes in a footnote-sized block below. Stars are raised
 * (`$^{***}$`), every character TeX reserves is escaped, and a table with
 * Hangul says that it needs `kotex`.
 */
import { widthOf, type AcademicTable, type Align, type TableCell } from '../table/model.ts';

const TEX_ESCAPES: Record<string, string> = {
  '\\': '\\textbackslash{}',
  '&': '\\&',
  '%': '\\%',
  $: '\\$',
  '#': '\\#',
  _: '\\_',
  '{': '\\{',
  '}': '\\}',
  '~': '\\textasciitilde{}',
  '^': '\\textasciicircum{}',
};

/** `text` with every character TeX reserves written as text. */
export function escapeTex(text: string): string {
  return text
    .replace(/[\\&%$#_{}~^]/g, (char) => TEX_ESCAPES[char] ?? char)
    .replace(/\s*\n\s*/g, ' ');
}

const HANGUL = /[\u1100-\u11ff\u3130-\u318f\uac00-\ud7af]/;

const texCell = (value: TableCell | undefined): string => {
  if (!value) return '';
  const stars = value.stars ? `$^{${value.stars}}$` : '';
  return `${escapeTex(value.text)}${stars}`;
};

const COLUMN: Record<Align, string> = { left: 'l', center: 'c', right: 'r' };

/** A label for `\label`, from the caption: letters and digits, hyphens between. */
export function texLabel(caption: string): string {
  const words = caption
    .normalize('NFKD')
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-|-$/g, '');
  return `tab:${words || 'table'}`;
}

export function tableLatex(table: AcademicTable): string {
  const width = widthOf(table);
  const row = (cells: readonly TableCell[]): string =>
    `${Array.from({ length: width }, (_, column) => texCell(cells[column])).join(' & ')} \\\\`;
  const everything = [
    table.caption,
    ...table.notes,
    ...[...table.head, ...table.body].flat().map((c) => c.text),
  ];
  const korean = everything.some((text) => HANGUL.test(text));
  return [
    '% \\usepackage{booktabs}',
    ...(korean ? ['% \\usepackage{kotex}'] : []),
    '\\begin{table}[htbp]',
    '\\centering',
    `\\caption{${escapeTex(table.caption)}}`,
    `\\label{${texLabel(table.caption)}}`,
    `\\begin{tabular}{${table.align.map((align) => COLUMN[align]).join('')}}`,
    '\\toprule',
    ...table.head.map(row),
    '\\midrule',
    ...table.body.map(row),
    '\\bottomrule',
    '\\end{tabular}',
    ...(table.notes.length > 0
      ? [
          '\\par\\medskip',
          '\\begin{minipage}{0.95\\linewidth}\\footnotesize',
          table.notes.map(escapeTex).join(' \\\\\n'),
          '\\end{minipage}',
        ]
      : []),
    '\\end{table}',
    '',
  ].join('\n');
}
