# Valk — onderzoek & architectuurvoorstel

*Status: onderzoek, 4 december 2026. Gebaseerd op eigen research + een onafhankelijke second opinion van GPT-6.2 Astra (xhigh), daarna geverifieerd op GitHub.*

## TL;DR

| Beslissing | Keuze | Waarom |
|---|---|---|
| Taal | **Rust** | Alle bouwstenen (tree-sitter, GPUI, ripgrep-libs, nucleo, imara-diff) zijn Rust-native. Geen GC, voorspelbaar geheugen. |
| UI | **GPUI + GPUI Kit (Longbridge)** | Metal-rendering op macOS, bewezen in Zed. GPUI Kit heeft al een gevirtualiseerde code-editor (getest op 200k regels, tree-sitter) **én** een diff-component met review-decoraties. Dat scheelt maanden. |
| Plan B UI | SwiftUI + AppKit/TextKit 2 | Als macOS het enige doelplatform blijft en GPUI te instabiel blijkt. |
| Navigatie | **Twee lagen**: tree-sitter + eigen resolver (altijd, direct) → optionele **SCIP-index** (precies, gemaakt in CI) | Geen JVM lokaal. Heuristische resolutie dekt het overgrote deel van de klikken in Kotlin/Java omdat imports + packages expliciet zijn. |
| TS/Vue precies | `tsgo --lsp` (TypeScript 7, Go-native) on demand | Geen Node, ~10× sneller dan tsserver. Alleen starten als heuristiek tekortschiet. |
| Index-opslag | In-memory symbol tables + **SQLite (WAL)** als persistente cache | Snel opstarten van een warme index; geen Tantivy tenzij nodig. |
| Zoeken | `ignore` + `nucleo` (fuzzy) + `grep-searcher` (full text) | Dezelfde libs als ripgrep / Helix. |
| Git | `git` CLI (porcelain, async) eerst, `gix` waar het meetbaar sneller is | Worktrees, status, log en diff zijn met porcelain triviaal en altijd correct. |
| Diff | `imara-diff` + GPUI Kit diff-view | Snelste Rust diff (Histogram/Myers). |
| Agent-integratie | Copy-as-Markdown → `t3 thread send` → lokale MCP-server `get_review()` | Werkt meteen met Claude Code, Codex en T3. |

**Doelbudget** (ontwerpdoel, te meten): 100–180 MiB voor een warme viewer op een repo van 500k LOC, max ~300 MiB tijdens indexering. Ter vergelijking: IntelliJ 2–4 GB, kotlin-lsp standaard 2 GB heap.

---

## 1. Waarom er geen bestaand antwoord is

- **IntelliJ**: perfecte navigatie, maar JVM, 2–4 GB, trage startup, en de UI is gebouwd rond *editing*, niet rond *reviewen van agent-output*.
- **Zed**: snel en mooi, maar Kotlin loopt via het officiële **JetBrains kotlin-lsp** (pre-alpha, gebouwd op IntelliJ, JVM, standaard 2 GB heap). Dat is exact het probleem dat we willen vermijden.
- **VS Code / Cursor**: Electron.
- **Fleet**: JVM-backend, dus hetzelfde geheugenprobleem.

Het gat: *een read-only code-browser die snel is, Kotlin/Vue goed genoeg begrijpt om door te klikken, en gemaakt is om agent-werk te reviewen en annotaties terug te sturen.* Dat is een veel kleinere scope dan een IDE, en daarom haalbaar.

## 2. UI-stack

> Volledige vergelijking van 16 opties met scores: [ui-alternatives.md](ui-alternatives.md)

| Stack | Oordeel |
|---|---|
| **GPUI + GPUI Kit** ✅ | Zed's framework: GPU (Metal) rendering, native tekstvorming via CoreText, 120 fps. GPUI Kit (ex-"gpui-component", Longbridge, ~22k ★, Apache-2.0) v0.12.0 (30 nov 2026) levert 75+ componenten waaronder een **code-editor** (rope, tree-sitter highlighting, display map, folding, decorations) en een **diff-component** (split/unified, parser, review-decoraties, copy). Risico: pre-1.0, breaking changes per minor release, `gpui` op crates.io loopt achter (0.2.2) en Kit pint zijn eigen snapshot (`gpui-pre`). → Eén versie pinnen, bewust upgraden. |
| SwiftUI + AppKit | Beste platformintegratie, TextKit 2 viewport-layout is goed. Maar: alleen macOS, en tree-sitter/indexering moet dan via een Rust-core met FFI (uniffi). Diff-view, gekoppeld scrollen en gutter-annotaties zelf bouwen. Prima plan B. |
| Floem (Lapce) | Sterkste editor-referentie buiten Zed, maar crate staat op 0.2 en de community is klein. |
| Iced 0.14 | Helder Elm-model, goede docs, maar geen code-/diffview: alles zelf bouwen. Tekstrendering voelt minder snel. |
| Slint 1.19 | Volwassen, maar DSL-gedreven en niet gemaakt voor grote virtuele tekstviews. |
| egui 0.38 | Immediate mode, ideaal voor prototypes; tekstkwaliteit en grote documenten minder goed. |
| Makepad | Eigen GPU-renderer, indrukwekkend, maar zwakke docs en eigen ecosysteem. |
| Xilem/Masonry 0.5 | Veelbelovend (Vello), maar expliciet experimenteel. |
| Dioxus Native / Blitz | Rendert HTML/CSS zelf (geen webview), maar een documentmodel voegt hier niets toe. |

**Conclusie:** GPUI Kit. De editor- en diffcomponenten zijn de twee duurste onderdelen van deze app en die bestaan al. Onze eigen energie gaat dan naar het onderdeel dat niemand levert: **Kotlin-navigatie zonder JVM**.

## 3. Code-intelligentie zonder JVM

### 3.1 Laag 1 — tree-sitter + eigen resolver (altijd aan)

**Parsers**
- Kotlin: `fwcd/tree-sitter-kotlin` (die pint Zed) vs `tree-sitter-grammars/tree-sitter-kotlin`. Beide hebben bekende parsefouten (o.a. anonieme objecten met meerdere supertypes, `fun interface`). → **Eerste spike: beide grammars op onze eigen codebase draaien en het aandeel ERROR-nodes meten.**
- Java: `tree-sitter-java` (stabiel).
- TypeScript/TSX: `tree-sitter-typescript`.
- Vue: `tree-sitter-vue` voor de SFC-structuur, en dan per blok de juiste grammar (TS in `<script setup lang="ts">`, CSS/SCSS in `<style>`, template-expressies als TS-fragment).
- HTML/CSS: `tree-sitter-html`, `tree-sitter-css`.

Highlighting komt met tree-sitter queries (`highlights.scm`, `injections.scm`). Die van Zed/Helix kunnen we hergebruiken.

**Index (per bestand, incrementeel)**
Uit elke parse halen we:
- `package`, `imports` (incl. `as`-aliases en wildcards)
- declaraties: class/interface/object/enum/typealias/fun/val/var met FQN, kind, range, modifiers (`private`, `internal`, `override`, `companion`)
- supertypes per class (→ *go to implementations* en de type-hiërarchie, beide richtingen geïndexeerd)
- referenties: identifiers + call sites met hun "receiver-hint" (`foo.bar()`, `Foo.bar`, `bar()`)

**Resolutie (Kotlin/Java)**, in volgorde van zekerheid:
1. Lokale scope (parameters, locals, `this`-members)
2. Expliciete import (incl. alias)
3. Zelfde package (alle bestanden, ook over modules heen)
4. Default imports (`kotlin.*`, `java.lang.*` …) → als "extern" tonen
5. Wildcard-imports
6. Members via de bekende type van de receiver, als die *syntactisch* bekend is (declaratie met expliciet type, constructor-call, `Foo.` statische toegang, companion)
7. Extension functions: kandidaten op naam + import, gefilterd op receivertype als dat bekend is

**Regel:** spring direct als er precies één kandidaat is, anders een kandidaten-popup (zoals IntelliJ bij meerdere implementaties). *Find usages* toont "zeker" en "mogelijk" apart. Dat is eerlijker dan een vals-precieze lijst.

Realistische verwachting: in een typische Spring/Kotlin-codebase zijn de meeste klikken op types, constructors, injected services en eigen functies. Die worden met regels 1–6 eenduidig opgelost. De zwakke plekken zijn afgeleide types (`val x = foo().bar()` → `.baz()`), scope-functies (`let`/`apply`/`with`), generics en overloads. → **Meten met een klikset van ~100 echte klikken met IntelliJ als referentie** (zie MVP stap 1).

Java ↔ Kotlin interop werkt in dezelfde index: beide talen schrijven FQN's in dezelfde symbol table. Getters/setters ↔ properties mappen we expliciet.

### 3.2 Laag 2 — SCIP-index (optioneel, precies)

- **scip-java 0.14.x** (nov 2026) indexeert Kotlin nu via de **Kotlin Analysis API** in plaats van de oude compiler-plugin die op Kotlin 1.9 vastzat (PR [scip-code/scip-java#1044](https://github.com/scip-code/scip-java/pull/1044), gemerged 4 nov 2026; release v0.14.2 op 12 nov 2026). Daarmee is precieze Kotlin 2-navigatie mogelijk.
- Dat draait een JVM, maar **in CI of op aanvraag**, niet als permanent draaiend proces in de viewer. De viewer leest alleen `index.scip` (protobuf) in.
- Het SCIP-resultaat heeft voorrang als revisie + bestandshash overeenkomen. Bestanden die sindsdien gewijzigd zijn (bv. door een agent) vallen terug op laag 1 en worden als "stale" gemarkeerd.

### 3.3 TypeScript / Vue

- Laag 1: dezelfde tree-sitter-aanpak + `oxc_resolver` om importpaden (tsconfig `paths`, aliases als `@/`) naar bestanden op te lossen. Dat dekt componenten, composables, stores en types.
- Laag 2: **TypeScript 7 (`tsgo --lsp --stdio`)**, de Go-port, GA sinds juli 2026 (nu 7.0.2). Geen Node nodig, alleen starten als de gebruiker een precieze lookup vraagt of als heuristiek meerdere kandidaten geeft.
- Vue-templates → props/emits/componenten: Vue Language Tools werkt via TS-plugins (Node). Dat liever niet standaard. Eerst kijken hoe ver we met eigen SFC-mapping (`defineProps`, `components`, auto-imports) komen.

### 3.4 Wat we bewust níet doen

- Geen diagnostics / build errors (requirement 8).
- Geen permanent draaiende JVM (geen kotlin-lsp, geen IntelliJ-indexer).
- Geen stack-graphs: GitHub heeft het in september 2025 gearchiveerd, en het had geen Kotlin-regels.

## 4. Architectuur

```
valk/
├─ crates/
│  ├─ valk-app        GPUI-app: vensters, tabs, keymap, command palette
│  ├─ valk-viewer     read-only code view (op GPUI Kit editor), gutter, annotaties
│  ├─ valk-syntax     tree-sitter grammars + highlight/injection queries per taal
│  ├─ valk-index      symbol extraction, resolver, usages, hiërarchie, SQLite-cache
│  ├─ valk-scip       SCIP-import (laag 2)
│  ├─ valk-search     file walk (ignore), fuzzy (nucleo), full-text (grep-searcher)
│  ├─ valk-git        worktrees, status, log, branches, blobs (git CLI / gix)
│  ├─ valk-diff       imara-diff + mapping naar de diff-view
│  ├─ valk-review     annotaties-model, Markdown-export, T3/clipboard sink
│  └─ valk-mcp        stdio MCP-server: get_review, list_annotations, open_location
└─ docs/
```

**Strategische hedge:** `valk-index` krijgt ook een dunne **LSP-wrapper** (`valk-lsp`: definition, references, implementation, workspaceSymbol). Dan werkt onze JVM-loze Kotlin-navigatie ook in **Zed** (of Helix/Neovim). Lukt de eigen UI minder goed, dan is het lastigste werk toch niet verloren.

**Dataflow**
1. Openen van een map → `ignore`-walk (parallel) → file list naar nucleo (direct zoekbaar, < 100 ms).
2. Achtergrond: rayon-pool (N-2 cores) parseert bestanden, eerst de geopende/recente → schrijft per bestand een `FileIndex` (declaraties, refs, imports). Geen syntaxbomen bewaren behalve voor open bestanden.
3. Persistente cache in SQLite, gesleuteld op content-hash. Worktrees van dezelfde repo delen ongewijzigde bestanden. Een tweede worktree openen is dus bijna gratis.
4. `notify` file watcher → debounce → herindexeer gewijzigde bestanden → invalideer afhankelijke resoluties. Belangrijk, want agents schrijven continu.
5. UI vraagt `resolve(file, offset)` → resolver werkt op in-memory tabellen (FQN → decl, simple name → [FQN], type → subtypes).

## 5. Agent-integratie (requirement 7)

Annotatie-model: `{worktree, commit, path, side (old/new bij diff), line range, quoted snippet, content-hash, comment}`. Het snippet + de hash zorgen dat een agent een verschoven anker zelf terugvindt.

1. **Copy as prompt** (MVP): alle annotaties als één Markdown-blok op het klembord. Werkt meteen in Claude Code, Codex en T3.
2. **Send to T3 thread**: via de T3 CLI (`t3 thread send`) naar een gekozen thread.
3. **MCP-server** (`valk mcp`): agents halen zelf `get_review()` / `list_annotations()` op, en kunnen `open_location()` aanroepen om Valk naar een bestand te laten springen ("toon me wat je veranderd hebt").
4. Later: `valk://open?path=…&line=…` deep links, zodat agents klikbare referenties kunnen geven.

## 6. Risico's

| Risico | Mitigatie |
|---|---|
| Heuristische Kotlin-resolutie te vaak fout | Klikset-benchmark vanaf dag 1. Kandidaten-popup in plaats van fout springen. SCIP als precisielaag. |
| tree-sitter-kotlin parsefouten | Beide grammars meten, fixes upstream bijdragen, eventueel fork pinnen. |
| GPUI / GPUI Kit breaking changes | Pinnen op een tag, één upgrade per kwartaal. UI-laag dun houden, logica in UI-vrije crates. |
| Vue-template-navigatie | Eerst eigen SFC-heuristiek, Vue Language Tools pas als het moet. |
| Scope creep richting IDE | Read-only blijft read-only. Editen doet de agent. |

## 7. MVP-plan

| Fase | Inhoud | Exit-criterium |
|---|---|---|
| **0. Spikes** (1–2 wk) | (a) tree-sitter-kotlin ERROR-rate op eigen repos. (b) Prototype-resolver op 100 vastgelegde IntelliJ-klikken. (c) GPUI Kit editor: groot bestand + lange regel + split diff op 120 Hz. | ≥ 85 % correcte directe sprongen, 0 % stil foute sprongen (anders popup). 8,3 ms framebudget gehaald. |
| **1. Viewer** | Openen van een map, file tree, fuzzy file search, highlighting (Kotlin/Java/TS/Vue/HTML/CSS), tabs, terug/vooruit. | Cold start < 500 ms, bestand open < 50 ms. |
| **2. Navigatie** | Go to definition, implementations, find usages, symbol search, hiërarchie. SQLite-cache + watcher. | Klikset ≥ 90 %. |
| **3. Git & review** | Worktree-switcher, status, log, diff (working tree / branch / commit / worktree↔worktree), annotaties, copy-as-prompt. | Een agent-PR van begin tot eind reviewen zonder IntelliJ. |
| **4. Precisie & agents** | SCIP-import, tsgo on demand, T3-send, MCP-server, `valk-lsp` voor Zed. | |

## 8. Naam & logo

**Valk** (werknaam). Een valk ziet scherp en duikt in een rechte lijn naar zijn doel, net als *go to definition*. Kort, Nederlandstalig, en `valk .` typt makkelijk als CLI.
Logo: een vleugel van ingesprongen coderegels. De amberkleurige regel (de referentie die je volgt) loopt uit in een valkenkop met haaksnavel en de typische "traanstreep" onder het oog. Zie `assets/logo.svg`.

Alternatieven die nog openstaan: *Kestrel*, *Lijnvink* (Astra's favoriet: een vink uit coderegels), *Regelvalk*, *Glint*.

## Bronnen

- GPUI Kit: https://github.com/longbridge/gpui-kit · releases https://gpui-kit.com/releases/
- Zed GPUI rendering: https://zed.dev/blog/videogame
- GPUI standalone-release: https://alphasignal.ai/news/zed-breaks-gpui-out-of-its-editor-monorepo-into-a-standalone-rust-package
- Rust GUI survey 2026: https://blog.wybxc.cc/blog/rust-gui-survey-2026/
- TypeScript 7.0: https://devblogs.microsoft.com/typescript/announcing-typescript-7-0/ · VS Code ervaringen: https://code.visualstudio.com/blogs/2026/06/26/iterating-faster-with-ts-7
- JetBrains kotlin-lsp: https://github.com/Kotlin/kotlin-lsp · Zed Kotlin: https://zed.dev/docs/languages/kotlin.html
- tree-sitter-kotlin: https://github.com/fwcd/tree-sitter-kotlin · issues https://github.com/fwcd/tree-sitter-kotlin/issues/332 · https://github.com/tree-sitter-grammars/tree-sitter-kotlin/issues/26
- tree-sitter-vue: https://github.com/tree-sitter-grammars/tree-sitter-vue · Zed Vue: https://zed.dev/docs/languages/vue.html
- Tree-sitter code navigation: https://tree-sitter.github.io/tree-sitter/4-code-navigation.html
- stack-graphs (gearchiveerd): https://github.com/github/stack-graphs
- scip-java Kotlin Analysis API: https://github.com/scip-code/scip-java/pull/1044 · https://github.com/scip-code/scip-java/releases/tag/v0.14.2
- gitoxide: https://github.com/GitoxideLabs/gitoxide · imara-diff: https://github.com/pascalkuthe/imara-diff · nucleo: https://github.com/helix-editor/nucleo · ripgrep: https://github.com/BurntSushi/ripgrep · oxc-resolver: https://github.com/oxc-project/oxc-resolver
