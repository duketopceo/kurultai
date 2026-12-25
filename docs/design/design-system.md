# Design system

**Date:** 2026-12-25. Applies to `website/src/next` (served at `/ui/`) and, through aliases, the legacy `brain.html` shell.

Source of truth: [`website/src/next/tokens.css`](../../website/src/next/tokens.css). Where this page and the CSS differ, the CSS wins. It replaces the colour and type definitions in [`ui-definitions.md`](ui-definitions.md) section 1.

## Rules

1. Sheets use tokens. No hex or `rgb()` colour in a surface sheet, except black shadows. Tints are `color-mix(in srgb, var(--token) N%, transparent)`.
2. No local palettes (`--ws-*`, `--k-*` and the like are gone). Add a token to `tokens.css` if a role is missing, with a light value.
3. No third-party font, style or script requests.
4. Never remove a focus outline without replacing it with one that reaches 3:1.

## Type

Self-hosted, SIL OFL 1.1 ([licence](../../website/src/assets/fonts/OFL-ibm-plex.txt)), `font-display: swap`, latin and latin-ext, weights 400/500/600. Faces are declared in `website/src/next/fonts.css`.

| Token | Family | Use |
|---|---|---|
| `--font-display` | IBM Plex Sans | headings |
| `--font-prose` | IBM Plex Sans | body text, controls, answers |
| `--font-mono` | IBM Plex Mono | data, code, labels, brain canvas text |

IBM Plex was drawn for technical products: the two cuts share proportions, and `0/O` and `1/l/I` stay distinct at 11px. It replaces Orbitron, which was hard to read below display sizes. Pixelify Sans is used only in 32-bit mode.

| Size token | px | Use |
|---|---|---|
| `--fs-hud` | 10 | uppercase micro-labels |
| `--fs-xs` | 11 | badges |
| `--fs-sm` | 12 | metadata, buttons |
| `--fs-base` | 13 | chrome and tables |
| `--fs-prose` | 15 | prose blocks |
| `--fs-lg` / `--fs-xl` / `--fs-2xl` | 16 / 20 / 24 | headings |
| `--fs-hero` | 32 to 48 | hero numerals |

## Colour roles

| Role | Token | Dark | Light |
|---|---|---|---|
| Page | `--canvas-0` | `#0c0d11` | `#f5f5f2` |
| Well | `--canvas-1` | `#090a0d` | `#ebebe6` |
| Panel | `--canvas-2` | `#111318` | `#fbfbf9` |
| Raised | `--canvas-3` | `#15171d` | `#ffffff` |
| Text | `--text-1` / `-2` / `-3` | `#ece8df` / `#bdb8ac` / `#9a968c` | `#121210` / `#35342f` / `#56544d` |
| Disabled, placeholder | `--text-4` | `#6b685f` | `#7a776e` |
| Accent fill | `--accent` | `#e8a33d` | `#e8a33d` |
| Accent text | `--accent-strong` | `#f2b95f` | `#855000` |
| Text on accent fill | `--accent-contrast` | `#0c0d11` | `#0c0d11` |
| Success | `--ok` | `#7fd4a8` | `#17693f` |
| Warning | `--warn` | `#f0b45a` | `#855400` |
| Danger | `--danger` | `#ff6b8a` | `#a91f3a` |

`--ok`, `--warn` and `--danger` each have `-bg` and `-border` variants. Borders: `--border`, `--border-subtle`, `--border-hover`, `--border-strong`, `--line` (opaque control edge), `--line-strong`, `--line-accent`, `--line-accent-strong`, `--hairline`. Surfaces: `--surface-glass-1..4`, `--surface-inset`, `--scrim`.

The light theme is a second set of values under `:root[data-theme="light"]`. The theme menu (light, dark, system) sets that attribute. There is no colour filter.

## Spacing, radius, elevation, motion, focus

| Group | Tokens |
|---|---|
| Spacing (4px base) | `--space-1..10`: 2, 4, 8, 12, 16, 20, 24, 32, 48, 64 |
| Radius | `--radius-xs` 3, `--radius-sm` 4, `--radius-panel` 6, `--radius-pill` |
| Elevation | `--shadow-1`, `--shadow-2`, `--shadow-3` |
| Motion | `--dur-fast` 120ms, `--dur-base` 160ms, `--dur-slow` 220ms, `--ease-out`; all zero under reduced motion |
| Focus | 2px solid `--focus-ring-color` (accent text colour) with 2px offset; `--focus-shadow` where an outline would be clipped |

## Components

From [`website/src/ui`](../../website/src/ui/index.tsx).

| Component | Use |
|---|---|
| `Button` | `variant`: default, `primary`, `ghost`, `danger`; defaults to `type="button"` |
| `Input`, `Select`, `Toggle` | form controls |
| `Card` | titled section |
| `Badge` | `tone`: neutral, accent, ok, warn, danger |
| `Tabs` | `<Tabs label value options onChange />` |
| `Toast` | `<Toast toast={{ ok, text }} onDismiss />`; errors use `role="alert"` |
| `Dialog` | modal; Escape and scrim close it, focus returns to the opener |
| `Loading`, `Empty`, `ErrorState` | the three non-data states; `ErrorState` takes `onRetry` |
| `CopyBlock` | labelled text with copy, says so when the clipboard fails |
| `TokenReveal` | a secret shown once; pass more `CopyBlock`s as children |
| `ConfirmButton`, `useConfirm` | destructive actions: first press arms, a second press after 0.4s fires (double clicks and key repeat do not), the arm expires after 4s or on blur |

```tsx
<ConfirmButton label="remove" confirmLabel="confirm remove" onConfirm={remove} />
```

The logic behind arming is `createConfirm` in `website/src/ui/confirm.ts`.
