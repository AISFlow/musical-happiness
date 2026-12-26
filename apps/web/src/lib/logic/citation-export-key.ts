/**
 * The key a paper is cited by (`kim2026attention`), as the server makes one
 * (`Citekey` in `crates/model/src/paper/citekey.rs`): the key the paper has, or else one
 * of its first author, its year and the first word of its title that says something, so
 * that what is written here names a paper as the server's own `.bib` does. Hangul is
 * written in the Revised Romanization, a common family name as its bearers write it.
 */

/** What a key is made of. */
export interface KeyedPaper {
  readonly citekey?: string | null | undefined;
  readonly authors?: readonly PaperAuthor[] | null | undefined;
  readonly year?: number | null | undefined;
  readonly title?: string | null | undefined;
}

export interface PaperAuthor {
  readonly family?: string | null | undefined;
  readonly given?: string | null | undefined;
  /** A name written whole: a body's, or a person's of one part. */
  readonly literal?: string | null | undefined;
}

const KEY_MAX = 100;
const FAMILY_MAX = 30;
const WORD_MAX = 20;
/** The last suffix tried for a key that is taken: `-zz`. */
const LAST_ATTEMPT = 701;

/** ASCII letters, digits and `_`, with `:` `.` `+` `-` inside but never first or last. */
const KEY = /^\w(?:[\w:.+-]{0,98}\w)?$/;

const STOP_WORDS = new Set(
  (
    'a an and are as at by for from how in is of on or the to toward towards via what when ' +
    'why with'
  ).split(' '),
);

/** The initial consonants, vowels and final consonants of a syllable, in Unicode's order. */
const INITIALS = 'g kk n d tt r m b pp s ss  j jj ch k t p h'.split(' ');
const VOWELS = 'a ae ya yae eo e yeo ye o wa wae oe yo u wo we wi yu eu ui i'.split(' ');
const FINALS = ' k k k n n n t l k m l l l p l m p p t t ng t t k t p t'.split(' ');

/** Family names as their bearers write them, where the romanization differs or is a choice. */
const SURNAMES = new Map(
  (
    '김 kim 이 lee 박 park 최 choi 정 jung 강 kang 조 cho 윤 yoon 장 jang 임 lim 한 han 오 oh ' +
    '서 seo 신 shin 권 kwon 황 hwang 안 ahn 송 song 류 ryu 유 yoo 전 jeon 홍 hong 고 ko 문 moon ' +
    '양 yang 손 son 배 bae 백 baek 허 heo 남 nam 심 shim 노 noh 하 ha 곽 kwak 성 sung 차 cha ' +
    '주 joo 우 woo 구 koo 민 min 진 jin 나 na 지 ji 엄 eom 채 chae 원 won 천 cheon 방 bang ' +
    '공 kong 현 hyun 함 ham 변 byun 염 yeom 여 yeo 추 choo 도 do 소 so 석 seok 선 sun 설 seol ' +
    '마 ma 길 gil 연 yeon 위 wi 표 pyo 명 myung 기 ki 반 ban 왕 wang 금 keum 옥 ok 육 yook 인 in ' +
    '맹 maeng 제 je 모 mo 탁 tak 국 kook 어 eo 은 eun 편 pyeon 용 yong 남궁 namgoong ' +
    '황보 hwangbo 제갈 jegal 선우 sunwoo 독고 dokgo 사공 sagong'
  )
    .match(/\S+ \S+/g)
    ?.map((pair): [string, string] => {
      const [hangul = '', latin = ''] = pair.split(' ');
      return [hangul, latin];
    }),
);

const FIRST_SYLLABLE = 0xac00;
const SYLLABLES = 11_172;

/** `text` with every Hangul syllable in Latin letters, and everything else as it is. */
function romanized(text: string): string {
  return Array.from(text, (letter) => {
    const index = (letter.codePointAt(0) ?? 0) - FIRST_SYLLABLE;
    if (index < 0 || index >= SYLLABLES) return letter;
    const initial = INITIALS[Math.floor(index / 588)] ?? '';
    const vowel = VOWELS[Math.floor((index % 588) / 28)] ?? '';
    return initial + vowel + (FINALS[index % 28] ?? '');
  }).join('');
}

/** `text` in lower case ASCII letters and digits, at most `most`: accents go, the rest is dropped. */
const asciiWord = (text: string, most: number): string =>
  text
    .normalize('NFKD')
    .replace(/[^A-Za-z0-9]/g, '')
    .toLowerCase()
    .slice(0, most);

/** The family name of `author`: its family part, or the last word of a name written whole. */
function familyOf(author: PaperAuthor | undefined): string {
  const family = author?.family?.trim();
  if (family) return family;
  return author?.literal?.trim().split(/\s+/).at(-1) ?? '';
}

/** The key made of `paper` itself, whatever key it has. */
export function generatedCitekey(paper: KeyedPaper): string {
  const name = familyOf(paper.authors?.[0]).normalize('NFC');
  const family = asciiWord(SURNAMES.get(name) ?? romanized(name), FAMILY_MAX) || 'anon';
  const { year } = paper;
  const dated = typeof year === 'number' && year >= 0 && year <= 9999 ? String(year) : 'nd';
  const word = (paper.title ?? '')
    .split(/[\s\-/]/)
    .map((each) => asciiWord(romanized(each.normalize('NFC')), WORD_MAX))
    .find((each) => each !== '' && !STOP_WORDS.has(each));
  return family + dated + (word ?? '');
}

/** Whether `paper` has a key of its own, by which the workspace knows it. */
export function hasCitekey(paper: KeyedPaper): boolean {
  return KEY.test(paper.citekey ?? '');
}

/** The key `paper` is cited by: its own, or one made of it. */
export function citekeyOf(paper: KeyedPaper): string {
  return paper.citekey && hasCitekey(paper) ? paper.citekey : generatedCitekey(paper);
}

const letter = (at: number): string => String.fromCharCode(97 + (at % 26));

/** The `attempt`-th key tried where `key` is taken: with `-b` to `-z`, then `-aa` to `-zz`. */
export function keyCandidate(key: string, attempt: number): string {
  if (attempt === 0) return key;
  const suffix =
    attempt < 26 ? letter(attempt) : letter(Math.floor((attempt - 26) / 26)) + letter(attempt - 26);
  return `${key.slice(0, KEY_MAX - suffix.length - 1).replace(/[:.+-]+$/, '')}-${suffix}`;
}

/** What tells which paper a key names where several have it. */
export interface LibraryPaper extends KeyedPaper {
  readonly ownerId: string;
  readonly libraryId: string;
  readonly itemKey: string;
  readonly visibility: 'owner' | 'workspace';
  readonly createdAt: number;
}

const compared = (first: string, second: string): number =>
  first === second ? 0 : first < second ? -1 : 1;

/**
 * Of papers with one key, the one a page's `[@key]` names comes first, as the server
 * resolves it (`resolve_citekeys` in `crates/store/src/paper/citekeys.rs`): a paper shared
 * with the workspace, then the one added first. A paper without a key comes after all.
 */
function byClaim(first: LibraryPaper, second: LibraryPaper): number {
  return (
    Number(hasCitekey(second)) - Number(hasCitekey(first)) ||
    Number(second.visibility === 'workspace') - Number(first.visibility === 'workspace') ||
    first.createdAt - second.createdAt ||
    compared(first.ownerId, second.ownerId) ||
    compared(first.libraryId, second.libraryId) ||
    compared(first.itemKey, second.itemKey)
  );
}

/**
 * The key of each of `papers` in one file, whatever their order: its own, or one with a
 * suffix where another paper has the better claim to it. BibTeX takes two keys that differ
 * in case alone for one, and so does this. No suffix makes a key that is another paper's own,
 * and a paper whose candidates are all taken is omitted rather than given a duplicate.
 */
export function distinctCitekeys<P extends LibraryPaper>(
  papers: readonly P[],
): ReadonlyMap<P, string> {
  const own = new Set(papers.filter(hasCitekey).map((paper) => citekeyOf(paper).toLowerCase()));
  const taken = new Set<string>();
  const keys = new Map<P, string>();
  for (const paper of [...papers].sort(byClaim)) {
    const wanted = citekeyOf(paper);
    const isFree = (key: string): boolean => {
      const folded = key.toLowerCase();
      return !taken.has(folded) && (!own.has(folded) || (key === wanted && hasCitekey(paper)));
    };
    let key = wanted;
    for (let attempt = 1; !isFree(key) && attempt <= LAST_ATTEMPT; attempt += 1) {
      key = keyCandidate(wanted, attempt);
    }
    if (!isFree(key)) continue;
    taken.add(key.toLowerCase());
    keys.set(paper, key);
  }
  return keys;
}
