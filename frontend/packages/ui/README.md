# `@rumahl/ui`

The rumahl OS design system: React components, shell primitives, CSS materials,
theme tokens, icon packs and the German/English message catalogs.

```sh
npm install @rumahl/ui react react-dom
```

```tsx
import { Button, GroupContainer, GroupRow } from "@rumahl/ui/components";
import "@rumahl/ui/base.css";
import "@rumahl/ui/primitives.css";

export function Example() {
  return (
    <GroupContainer>
      <GroupRow><Button variant="primary">Continue</Button></GroupRow>
    </GroupContainer>
  );
}
```

React 19 or newer is a peer dependency. The package ships ESM JavaScript,
declarations and the CSS files as separate exports, so a bundler that supports
CSS imports (Vite, Next.js, etc.) is required. For Next.js add
`transpilePackages: ["@rumahl/ui"]` if your setup does not transpile package
JavaScript automatically.

Common entry points:

- `@rumahl/ui` — tokens, color, theme, slots and SDK helpers;
- `@rumahl/ui/components` — React components;
- `@rumahl/ui/icons` — the icon set;
- `@rumahl/ui/i18n` — message catalog provider;
- `@rumahl/ui/*.css` — base, materials, primitives and component styles.

## Build

```sh
pnpm --filter @rumahl/ui build
```

Requires Node.js 20 or newer.
