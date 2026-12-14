# 공용 UI (shadcn-svelte 생성물)

이 폴더는 shadcn-svelte CLI가 만든 **가져온 코드**다(Bits UI, `@lucide/svelte`, 프리셋 `nova`, 기본색 `neutral`). `$lib/hooks/is-mobile.svelte.ts`와 `$lib/utils.ts`도 같은 CLI의 산출물이다. 앱 고유 컴포넌트는 여기가 아니라 `src/lib/components/`나 `src/lib/features/<기능>/`에 둔다.

## 생성 명령 (shadcn-svelte 1.8.0)

```bash
# apps/web 에서. 초기화: components.json, src/lib/utils.ts, src/styles/app.css 의 변수
pnpm dlx shadcn-svelte@1.8.0 init --preset nova --no-deps-install --base-color neutral \
  --css src/styles/app.css --components-alias '$lib' --lib-alias '$lib' \
  --utils-alias '$lib/utils' --hooks-alias '$lib/hooks' --ui-alias '$lib/ui'

# 컴포넌트 20종
pnpm dlx shadcn-svelte@1.8.0 add button input textarea checkbox switch label dialog \
  alert-dialog dropdown-menu popover tooltip sheet sidebar tabs separator badge \
  skeleton calendar range-calendar command --yes --no-deps-install
```

`command`의 레지스트리 의존성으로 `input-group`이 함께 들어와 폴더는 21개다. `select`·`collapsible`·`sonner`는 앱이 쓰지 않아 지웠다.

- `init`은 `--preset`이 없으면 대화형 질문에서 멈춘다(프리셋: `nova`, `vega`, `maia`, `lyra`, `mira`). `init`과 `add`의 확인 질문은 표준 입력이 닫혀 있으면 아무것도 쓰지 않고 끝나니, 자동화할 때는 Enter를 몇 초 간격으로 넣는다.
- `init`이 넣는 `@fontsource-variable/geist`와 `--font-sans: 'Geist Variable'`은 지운다(글꼴은 Noto Sans와 D2Coding).
- `--no-deps-install`이어도 CLI는 `package.json`의 판을 범위로 고쳐 쓰고 `mode-watcher`·`@fontsource-variable/geist`를 더한다: 생성 뒤 `package.json`과 `pnpm-lock.yaml`을 고정 판으로 되돌리고 그 둘을 지운다.

## 손댄 곳

손댄 파일은 첫 줄의 `<!-- fvoci: … -->` 주석이 무엇을 왜 바꿨는지 말한다(`rg -l '<!-- fvoci:' src/lib/ui`). 다시 생성하면 그 주석을 따라 같은 수정을 되풀이한다. 주석이 없는 것 하나: `sheet/sheet-overlay.svelte`, `dialog/dialog-overlay.svelte`, `alert-dialog/alert-dialog-overlay.svelte`의 `bg-black/10 supports-backdrop-filter:backdrop-blur-xs` → `scrim`(뒤를 가리는 층의 어둡기와 흐림은 토큰 `--scrim`, `--scrim-blur`가 정하고 "투명도 줄이기"에서는 흐림이 꺼진다).

## 규칙

- 수정은 최소로, 디자인 변경은 `src/styles/app.css`의 토큰으로 한다(UI 기본 글자 `--text-sm` 0.9375rem, 대비는 `tests/tokens/contrast.test.ts`).
- 새 컴포넌트는 같은 CLI로 추가하고 위의 명령에 덧붙인다.
- 이 폴더와 `hooks/`, `utils.ts`는 Prettier 대상에서 뺐다(생성기의 서식을 지켜야 다시 생성한 파일과 견줄 수 있다). ESLint는 서식·취향 규칙을 끈 채 적용한다(`eslint.config.js`의 `GENERATED_UI`).

## 선택 기준 (UI Pattern Atlas v1.3.0)

- **`Switch` vs `Checkbox`**: 누르는 즉시 반영되는 설정은 `Switch`, 저장·제출 버튼으로 반영하거나 다중 선택·동의는 `Checkbox`.
- **`Dialog` vs `AlertDialog` vs `Sheet`**: 일반 작업·짧은 입력은 `Dialog`, 파괴적·되돌리기 어려운 확인과 경고는 `AlertDialog`(초기 포커스는 대화상자 자체에 두고 Tab 첫 항목이 취소), 좁은 화면의 빠른 선택·명령 목록은 `BottomSheet`(`Sheet`). 셋 모두 `provideDialogFocus` / `useDialogFocus`로 닫힐 때 트리거로 포커스를 되돌린다.
- **`Popover` vs `Tooltip` vs `DropdownMenu`**: 링크·입력·설정이 들어가는 작은 패널은 `Popover`, 상호작용 없는 짧은 보조 설명은 `Tooltip`, 고르면 즉시 실행되는 명령 목록은 `DropdownMenu`(`ActionMenu`).
- **`Button` 위계**: 한 영역에 주요 행동(`default`)은 최대 하나, 툴바·보조 동작은 `quiet` 또는 `ghost`/`outline`.
- **`Tabs`**: 한 줄 `whitespace-nowrap` 유지, 넘치면 첫 탭이 잘리지 않도록 `justify-start overflow-x-auto`로 가로 스크롤.
- **`Skeleton`**: 기본 `aria-hidden="true"` + `motion-reduce:animate-none`; 읽히는 상태 안내(`role="status"`)는 바깥 컨테이너가 한 번 제공한다.
