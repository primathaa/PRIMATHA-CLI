---
name: astryx-design-system
description: Build, style, and scaffold web applications with the Astryx Design System (@astryxdesign/core from Meta). Use when building projects with Astryx, styling with Astryx components, applying Astryx design tokens and themes, or using the astryx CLI.
---

# Astryx Design System Skill

Astryx (`@astryxdesign/core`) is Meta's modern, accessible, theme-driven React design system built on top of StyleX tokens and semantic primitives. It requires React 19+.

## Quick Start & Installation

```bash
# Core package and peer dependencies
npm install @astryxdesign/core @stylexjs/stylex @astryxdesign/theme-neutral @astryxdesign/cli

# Initialize agent documentation and config in project
npx @astryxdesign/cli init --features agents
# or globally installed:
astryx init --features agents
```

---

## The 8 Core Principles

1. **Components over primitives:** Always use Astryx components before reaching for raw HTML (`<Button>`, `<TextInput>`, `<Badge>`, etc.).
2. **Frame-first page layout:** Decide the shell and budget regions in pixels (side nav 240-280px, detail panel 340-420px) before writing content. Avoid wrapping everything in standalone `Card` containers.
3. **Dense data as rows:** Use `Table` or `List`/`Item` edge-to-edge with dividers. `Card` is reserved for discrete widgets, galleries, or self-contained summaries.
4. **Semantic tokens, not hardcoded values:** Use semantic color, spacing, and elevation tokens rather than raw hex/pixel values so themes and dark mode work seamlessly.
5. **Theme-agnostic code:** Never hardcode brand colors; rely on `<Theme>` context and tokens.
6. **Open internals & composability:** Leverage compound component sub-parts (`Modal.Header`, `List.Item`, etc.).
7. **Type-safe styling:** Style with `xstyle`, Tailwind bridge, or `stylex.create()`.
8. **Accessible by default:** ARIA roles, keyboard navigation, and focus rings are built into every primitive.

---

## Styling Approaches

Astryx supports three official styling setups without compiling package source:

### 1. Plain CSS (Fastest, zero-build step)
```css
/* globals.css */
@import "@astryxdesign/core/reset.css";
@import "@astryxdesign/core/astryx.css";
@import "@astryxdesign/theme-neutral/theme.css";
```
Components can be customized using `className`, `style`, or `xstyle`.

### 2. Tailwind CSS v4
Load the Astryx CSS bridge to map Tailwind utility classes directly to Astryx semantic design tokens:
```css
@import "tailwindcss";
@import "@astryxdesign/core/reset.css";
@import "@astryxdesign/core/astryx.css";
@import "@astryxdesign/theme-neutral/theme.css";
```

### 3. StyleX (Component-scoped, compile-time)
For deep customization, use `@stylexjs/stylex`:
```tsx
import * as stylex from '@stylexjs/stylex';
import { Button } from '@astryxdesign/core';

const styles = stylex.create({
  custom: {
    padding: 16,
  },
});

<Button xstyle={styles.custom}>Click</Button>
```

---

## Theming & Themes

Astryx supports prebuilt themes and custom extensions:
- List themes: `astryx theme list`
- Install & add theme:
  ```bash
  npm install @astryxdesign/theme-<name>
  astryx theme add <name>
  ```
- Wrap your root application with `<Theme>`:
```tsx
import { Theme } from '@astryxdesign/core';
import { theme as neutralTheme } from '@astryxdesign/theme-neutral';

export default function App({ children }) {
  return (
    <Theme theme={neutralTheme}>
      {children}
    </Theme>
  );
}
```

---

## CLI Reference (`astryx`)

The `astryx` CLI is installed globally and locally.
- `astryx init [options]`: Initialize Astryx in a repository (generates `AGENTS.md` / context files).
- `astryx component [name]`: List available components or display props, types, and usage for a component.
- `astryx docs [topic]`: Print reference documentation for `color`, `elevation`, `spacing`, `typography`, `layout`, `styling`, etc.
- `astryx template [name] [path]`: Inject standard page layouts (dashboard, settings, auth, explorer).
- `astryx swizzle [component]`: Eject component source into your project for local modification.
- `astryx layout`: Generate XDS layout scaffolding from layout expressions.
