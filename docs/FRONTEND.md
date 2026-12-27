# Frontend

`web/` is a Vue 3 + Vite single-page app: vue-router in history mode, Pinia for state, Tailwind v4 for styling, Biome for lint and format, and a fetch wrapper in `src/utils/api.ts`. It is client-rendered end to end — every page is a component that fetches from the Rust API on mount. The release build embeds `web/dist` into the binary (see Serving).

## Libraries

| Package | Used for |
|---|---|
| `vue-router` ^5 | routing, `createWebHistory` |
| `pinia` ^4 | the 5 stores |
| `vue-chartjs` ^5 + `chart.js` ^4 | `UsageChart` (over time) and `UsageBarChart` (by provider or model) |
| `@xyflow/vue` ^2 | `ProviderTopology` |
| `vue-draggable-plus` ^0.6 | `ComboFormModal` |
| `@lucide/vue` ^1 | inline SVG icons |
| `marked` ^18 | the lexer behind Markdown in chat replies |

## Library notes

- **vue-chartjs.** Chart.js runs `responsive: true` / `maintainAspectRatio: false`, so the canvas fills its container.
- **`@xyflow/vue`** draws the provider graph in `ProviderTopology.vue`. Nodes stay fixed. A `Panel` hosts the zoom and fit controls. Keep the graph stylesheet import and the `.vue-flow-controls-custom` styles in `src/style.css` together.
- **`vue-draggable-plus`.** One file (`ComboFormModal.vue`): a vertical sortable with a drag handle.
- **`marked`.** Only its lexer is used. `views/chat/markdown.ts` turns the tokens into Vue nodes, never into
  HTML, so a reply cannot add markup or scripts to the dashboard. Keep these limits when you update it:
  tags show as text, only `http`, `https` and `mailto` addresses become links, and an image becomes a link.
  Loading the image would tell its site about the reply, and its address can carry text from the chat.

`TranslatorPage.vue` uses a plain text area for JSON. Bundle editor code locally so the authenticated dashboard needs no third-party scripts.

## Scaffold

**`vite.config.ts`** maps `@` to `src` and forwards `/api` and `/v1` to
`http://localhost:20129` during development. Production serves the build and API from the same server.

**`index.html`** is the app shell. Its `<noscript>` section provides the API base
path and links to server health, version and setup instructions. Interactive dashboard pages require JavaScript.

The same-origin `theme-init.js` script applies the theme before first paint. It
reads the Pinia theme store's `{state:{theme}}` envelope and falls back to the
browser preference when storage is unavailable. While system mode is active, the app
listens for colour scheme changes once. The store exposes the effective dark mode to
the theme button and canvas charts.

**`src/style.css`** holds the global stylesheet. `@import "tailwindcss" source("../")` sets the Tailwind scan base to `web/`. Getting this wrong produces an empty utility sheet and a completely unstyled app **that still builds successfully**. Silent failure, high blast radius.

**`main.ts`**: initialises the theme and mounts the app with Pinia and the router. The first dashboard
navigation loads the registry and checks the session in parallel. Public pages can render immediately.

**`npm run build`** runs the frontend type checks, `biome check`, and `vite build`. The type check
uses one TypeScript 7.1.2 compiler for the Vue application and Vite config.
`@vue/content-mapper` maps Vue scripts and templates to TypeScript diagnostics.
`--runExternalCode` enables the pinned mapper. The mapper is still released as
an alpha and provides template checking with TypeScript 7.
Biome checks source formatting without rewriting files.

Colour utilities resolve only through the tokens declared in `@theme inline` in `src/style.css`: `bg-surface`, `bg-surface-2`, `bg-surface-3`. A class naming a token that does not exist (`bg-bg-base`, `bg-bg-subtle`, `bg-background`) compiles to nothing and the element falls through to whatever sits behind it — a silent failure, not a build error.

**`biome.json`**: `html.experimentalFullSupportEnabled: true` (Biome keeps full Vue support behind this flag) and `css.parser.tailwindDirectives: true` for the Tailwind directives in `style.css`. Tab indent and double quotes match the scaffold, and `assist.actions.source.organizeImports: "on"` covers import ordering. The `recommended` preset enables `useVueMultiWordComponentNames`, which reads the *filename*, not `defineOptions({ name })`, so a new `Button.vue` fires the rule while `UiButton.vue` does not. Vue-specific lint gaps (v-for keys, prop mutation) have no Biome equivalent; accept the gap rather than bolting on ESLint.

## API client (`src/utils/api.ts`)

The wrapper provides shared GETs, request timeouts and consistent error handling. Wrap a change in
`attempt` (`src/utils/attempt.ts`), which shows a toast with the server's reason when it fails, and ask
before destructive ones with `confirmAction` (`src/utils/confirm.ts`).

- **A 30 s default timeout** via an `AbortController` (overridable per request). The router guard
  awaits a probe on every `/dashboard/*` navigation, so a backend that accepts the socket and stalls
  would otherwise blank the SPA with no error and no recovery. A timeout is reported as an error,
  while a cancelled request stays silent.
- **The body is read as text and then parsed.** A non-JSON body (an HTML error page from a proxy)
  becomes `{ error: text }` rather than throwing inside `response.json()`.
- **Plain GETs share one in-flight request** per URL. Requests with their own options, including an
  `AbortSignal`, are independent. The timeout and caller cancellation both release the fetch.
- **The browser revalidates the static registry using an ETag.** Pinia holds one raw registry snapshot
  for dashboard pages in the current document. The session endpoint uses `no-store`.

## Requests and background work

The endpoint view creates a Default Key only when the initial key request returns a valid,
empty list. A failed request shows Retry. Retrying only reads the list. The model picker
loads on demand and cancels its lookups on close.

`usePageVisible` tracks document visibility. Usage Overview and Console Log close their
event streams when hidden or unmounted. On return, the usage stream supplies a current
snapshot. Overview retains the live fields separately from the selected period's totals.
The timestamp clock runs only while recent requests are visible. The topology uses Vue Flow 2 and loads when
there are providers to display, and activity changes reuse the layout.

The Logs tab polls only while enabled and visible. `GET /api/usage/request-logs` sends one object per
request, because an account name is free text and can contain any separator. `GET /api/usage/logs` keeps
9router's text lines, which are for reading only. Quota Tracker uses one minute-long
refresh interval while visible and enabled. Changing the page or filters cancels the old
page's requests. Only the refresh preference needs browser storage for this feature.
OAuth poll timers, ports and listeners follow the open modal.

## Overlay stack (`src/utils/overlayStack.ts`)

`UiModal` and drawers register on a module-level stack instead of toggling
`document.body.style.overflow` directly. Body scroll is hidden only while the stack is non-empty,
Escape routes to the topmost overlay only, and Tab is trapped within the topmost container. Without
the stack a nested modal restores scrolling underneath its still-open parent and one Escape closes
both.

## Routes (vue-router, `createWebHistory`)

```
/                                        → redirect /dashboard
/landing, /login, /callback
/dashboard                               (EndpointPageClient)
/dashboard/endpoint
/dashboard/providers, /dashboard/providers/new, /dashboard/providers/:id
/dashboard/combos
/dashboard/usage
/dashboard/quota
/dashboard/token-saver
/dashboard/cli-tools, /dashboard/cli-tools/:toolId
/dashboard/console-log
/dashboard/translator
/dashboard/proxy-pools
/dashboard/skills
/dashboard/media-providers/web
/dashboard/media-providers/:kind, /dashboard/media-providers/:kind/:id
/dashboard/media-providers/combo/:id
/dashboard/profile
/dashboard/basic-chat
/dashboard/settings/pricing
```

A catch-all `/:pathMatch(.*)*` renders the not-found view.

`DashboardLayout` shares one sidebar between desktop navigation and the mobile drawer.
Navigation returns scroll and focus to the main content. Basic Chat fills the available
height and scrolls its messages independently. Other dashboard pages use a centred,
width-limited content area with responsive padding. Public pages have a bare layout.

The media-providers tree serves the four kinds in `MEDIA_PROVIDER_KINDS`: `embedding` and `systemone` have their own listing pages, `webSearch` and `webFetch` share the combined `/web` page, and every kind has a detail page and a combo editor. The `agent skills` markdown is served by the app at `GET /api/skills/{id}/SKILL.md` (`routes/skills.rs`), and the copy link is built from `window.location.origin`.

## Large data sets

- `groupUsage.ts` sorts the complete set by group totals before `UsageTable.vue` filters
  group names and paginates them in sets of 50. Expanded detail rows stay with their group.
  The cost columns sort by the amounts displayed. Component costs are estimates based on
  token shares. The total cost comes from the API.

- `BasicChatPage.vue` reads streaming replies through `src/utils/chatStream.ts` and keeps its
  conversations in the browser (`views/chat/chatSessions.ts`). It saves when a send starts and
  finishes, including a stop or page exit. If the history no longer fits in storage it is saved
  without images. It sends the first usable API key, preferring one without a budget or a model list.
  Failed and empty replies are not sent back to the model. A failed reply keeps its reason in `note`,
  apart from its text. Retry and Edit apply to the last exchange and replace its reply.
- `views/chat/ChatHistory.vue` lists the chats: a panel from 80rem, a drawer below that. A new chat is saved
  with its first message, so the list has no empty ones.
- The message box is a sticky child of the scrolling message area. That keeps it in line with the messages
  whether or not the scrollbar takes space. The page follows a growing reply until the reader scrolls up.
- The chat offers combos, not single models. With Web on, `views/chat/chatReply.ts` gives the model
  `web_search` and `web_fetch`, and `webTools.ts` runs them through `/api/v1/search` and
  `/api/v1/web/fetch` with the chosen `webSearch` and `webFetch` combos. Keep these limits:
  - One reply makes at most eight web calls. After that it must answer (`tool_choice: "none"`).
  - `web_fetch` opens only addresses from the user or from web results. Without this check a page could
    make the model open an address that carries the conversation.
  - A combo that refuses tools (400, 404 or 422) is asked again without them.
  - A chat stores the links of a reply, not the page text. The links go back to the model with the reply.
- `PricingPage.vue` edits rates in place and saves only the changed rows.
- `ProxyPoolsPage.vue` delegates selection to `src/utils/proxyPoolSelection.ts` so bulk
  actions only affect visible pools.

## Client-side constants coupling

The dashboard guard loads `GET /api/registry` into `useRegistryStore` before dashboard components
mount. The payload contains the provider categories, media kinds, usage provider IDs, model tables,
aliases and `modelListProviders`, the providers that publish their own model list. `src/constants/providers.ts` and `src/constants/models.ts` read these tables synchronously
from the store.

`ProvidersPage` renders the custom providers, then one section per category that has entries: OAuth,
Free Tier and API Key. A category the page does not render is a provider no user can reach, so a new category needs a
section here before a provider can use it.

**A saved model list goes ahead of the shipped table.** `GET /api/providers?include=models` adds
`liveModels`, the saved list of every active provider, so a picker needs one request instead of one
per account. `ModelSelectModal` falls back to the registry table for a provider without
one. The provider page reads `GET /api/providers/{id}/models` and shows when the list was synced.
Its Refresh button sends a `POST` to the same path to fetch again. A failed fetch keeps the old
list and returns a `warning`. `src/utils/liveModels.ts` reads capabilities off a list row for models
`/api/models` does not know.

`sortProviderCards` (`src/utils/providerCards.ts`) orders each provider section: providers that can
serve a request now, then registry priority, then name.

Model capabilities (vision / reasoning / context window) come from a separate `GET /api/models` fetch shared by every `useModelCaps` instance (`src/hooks/useModelCaps.ts`). Custom models change at runtime, so that fetch drops its cache and refetches on the `customModelChanged` event.

`BaseUrlSelect.vue` and `cliEndpointPresets.ts` use `localEndpoint()` in `src/constants/config.ts`. A dashboard opened at a numeric IPv4 or IPv6 address uses that origin. For DNS names the local preset uses `127.0.0.1` and the page port, defaulting to 20129. `src/utils/knownEndpoint.ts` checks the parsed loopback host or the current dashboard origin.

## Branding and functional identifiers

User-visible strings read "NineRustRouter": the page title, the sidebar/login/landing wordmarks, the update dialog and the CLI-tool copy. Functional identifiers stay on `9router`, because changing them breaks something real: the `~/.9router` data directory, the `sk_9router` default key, the `9router.cliTool*` localStorage keys, the `model_provider = "9router"` / `model_providers.9router` TOML keys written for Codex, and the served agent skills, whose ids (`9router`, `9router-chat`, `9router-embeddings`, `9router-web-search`, `9router-web-fetch`) and `/api/skills/9router*` URLs external clients fetch.

## i18n

**English-only.** There is no i18n layer, no locale switcher and no runtime string translator; UI copy is written inline. Most dates follow the browser locale; the usage totals and quota times use `en-US`.

## Auth boundary

The Rust backend owns the authorization decision. The Vue guard mirrors it using
`GET /api/auth/status`, which supplies both the login requirement and the session state for each
dashboard navigation. Disabling login applies only to local requests.
Profile can establish a session from the backup password prompt when login
is optional. After login the app returns to the page in `?redirect=`, which must be a dashboard path.
An empty provider selection disables confirmation by mouse and
keyboard. The browser saves the response as a blob without parsing the backup.

## Static assets

`web/public/` holds `favicon.svg`, `icons/` (logo files), `fonts/` (self-hosted Geist and JetBrains Mono) and a `providers/` tree of PNGs — one per shipped provider, plus the shared refs `claude`, `codex`, `hermes` and the compatibility badges `oai-r`, `oai-cc`, `anthropic-m`. A provider with no PNG is not a bug: `providerIcon.ts` caches the 404 and `ProviderIcon.vue` renders an initial badge, so a provider added later still renders.

**The logo is four files and they are not interchangeable.** `src/assets/logo.svg` is the master mark (512 box, transparent, gradient). `icons/icon-192.svg` and `icon-512.svg` carry the same geometry on a `#0a0a0a` badge. `favicon.svg` is a deliberate small-size variant: the terminal dots are dropped and the stroke thickened, because at 16px the dots fill the fork's counters and the mark renders as a solid blob. `components/BrandMark.vue` is the inline, `currentColor` copy used by the sidebar, the landing page and the how-it-works step, so it takes the colour of whatever tile it sits in. There is no `<text>` in any of them — a font glyph renders differently per platform. Do not "sync" the favicon to the master; that re-breaks the 16px render.

`src/utils/providerIcon.ts` resolves `/providers/{id}.png` from a normalised provider id and remembers a 404 for the rest of the session, so a missing icon does not re-request on every mount. `ProviderIcon.vue` calls it and renders a text fallback when the file is absent.

## Serving

`vite build` produces `dist/`, which the Rust binary embeds and serves on 20129. Frontend routes
fall back to `index.html`, and missing bundles under `assets/` return 404. Hashed assets are
immutable and most unhashed files get a day. The shell and its theme script
revalidate with an ETag. Embedded file responses share the binary's static bytes.
The shell serves a Content Security Policy that limits scripts, fonts, and API
requests to the same origin. It blocks base URL overrides and inline script handlers.
The style policy permits local stylesheets and inline CSS for Vue and chart layout.
No CSS hashes are required. The shell also sends `Referrer-Policy: no-referrer`. Images come from the
same origin or a data URL, so nothing on a page can call another site through an image. Vite's development server has its own
headers and does not enforce the production policy.

The dashboard asks crawlers to stay out. `public/robots.txt` requests that
crawlers skip the site, and the shell sends `noindex, nofollow` to crawlers that
read it. Dashboard authentication controls access to a deployment.

Use `vite dev` with `server.proxy` during development; the Rust rebuild loop is far slower than HMR.

## Spacing and controls

The shared components in `src/components/ui` set these sizes. Use them instead of styling a control on
the page.

| Rule | Value |
|---|---|
| Related controls | 8 px apart (`gap-2`) |
| Groups of controls | 16 px apart (`gap-4`), or a border between them |
| Cards on a page | 24 px apart (`gap-6`); 12 to 16 px in a grid or list of small cards |
| Button height | `UiButton`: 32 px `sm`, 36 px `md`, 44 px `lg` |
| Icon-only button | `UiIconButton`: 32 px `sm`, 36 px `md`. `xs` is only for stacked reorder arrows |
| Field height | 36 px. Give a plain `<input>` or `<select>` the `form-field` class |
| Touch screens | `pointer-coarse:` raises buttons and fields to 40 or 44 px and enlarges the tap area of icon buttons and switches |
| Corners | `rounded-lg` for controls, `rounded-xl` for cards and dialogs |
| Text | 12 px (`text-xs`) at least |

- In a row, put the actions first, then the switch, then delete. Keep extra space before delete, and use
  `danger-ghost` or the `danger` icon variant for it.
- Dialog actions go in the `#footer` slot of `UiModal`: Cancel (`outline`), then the main action. A submit
  button there needs the `form` attribute, because the footer is outside the form.
- `cn()` joins classes and does not resolve Tailwind conflicts. Choose a `variant`, `size` or `padding`,
  or set `active`, instead of overriding a class.
- `UiInput` and `UiSelect` pass `class` to the inner element. Use `class-name` to size the whole field, for
  example `class-name="flex-1"` beside a button.
- Charts take their colours from `useChartColors()` in `views/usage/components/chartStyle.ts`.

## Icons

`AppIcon` renders inline Lucide SVGs and maps the names used by UI components and the provider
registry. Import new glyphs by name in `src/components/ui/AppIcon.ts` to keep the bundle scoped to
the icons the app uses. The SVG is decorative and uses the caller's text color and size.
Give icon-only buttons and links accessible names. The Lucide and Feather licenses ship in
`public/LICENSE-lucide.txt`.

## Accessibility

`style.css` honours `prefers-reduced-motion`, and icon-only controls carry an `aria-label`. `UiModal` sets `role="dialog"` and `aria-modal`, names the dialog from its title, and restores focus to the element that was focused before it opened. `UiTooltip` reveals on `focus-within`, not hover alone, so a keyboard user can read it. Toasts are announced through `DashboardLayout`'s `aria-live` region — `role="alert"` for errors, polite for the rest. Row and card checkboxes carry an accessible name.
When a button shows text, its `aria-label` contains that text.

Colour status text with `text-danger`, `text-success` and `text-warning`. These tokens keep a contrast of
4.5:1 in both themes, which Tailwind's `red-500`, `green-500` and `amber-600` do not. A scroll area without
controls inside needs `tabindex="0"` and a name, as in `RequestLogger.vue`.

## Search syntax (model picker)

`ModelSelectModal` parses the query once and drives both the model and combo sections from it:
`/regex/` and a live-typed `/pattern` are regular expressions, `!term` excludes, and a bare term
matches models and combos; a hit on a provider name surfaces that provider's models. Multi-select
callers get Select All / Deselect All over the currently visible rows.

## OAuth callback relay

`views/CallbackPage.vue` posts OAuth codes to an allowlist (`window.location.origin` + `http://localhost:1455` for Codex) via `postMessage`, `BroadcastChannel 'oauth_callback'`, and a `localStorage` fallback, then auto-closes. If the backend's port or the Codex integration changes, this relay silently stops working with no error; the popup just closes. Re-verify the Codex callback end-to-end.
