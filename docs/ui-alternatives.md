# UI-stack: alternatievenmatrix

*4 december 2026. Versies, sterren en datums opgehaald via de GitHub API. De scores zijn een oordeel (1 = zwak, 5 = sterk), geen benchmark. Pas gerust de gewichten aan.*

## 1. Feiten

| # | Optie | Taal | Rendering | Laatste release | Licentie | ★ | Code-view kant-en-klaar | Diff-view kant-en-klaar |
|---|---|---|---|---|---|---|---|---|
| A | **GPUI + GPUI Kit** (Longbridge) | Rust | Metal, CoreText | Kit v0.12.0 (30-11-2026) | Apache-2.0 | 22k | ✅ editor (rope, tree-sitter, folding, decorations) | ✅ split/unified + review-decoraties |
| B | **Zed forken** en strippen | Rust | GPUI (Metal) | Zed v1.31.0 (02-12-2026) | GPL-3 (editor), Apache (gpui) | 96k | ✅ volledige editor | ✅ git diff + review |
| C | **Zed gebruiken** + eigen Kotlin-LSP (geen eigen UI) | Rust (alleen LSP) | – | – | – | – | ✅ | ✅ |
| D | **Rune** (anomalyco, team van opencode) | Rust | wgpu, eigen renderer, parley | geen release, git-only (repo sinds 22-10-2026) | MIT | 9.5k | ✅ `CodeEditor` met read-only (sinds 02-12-2026) | ✅ split diff in rune-kit |
| E | **Floem** (Lapce) | Rust | wgpu/vello | v0.2.0 (11-2024) | MIT | 4.4k | ✅ editor-view (uit Lapce) | ❌ |
| F | **Iced** | Rust | wgpu, cosmic-text | 0.14.0 (12-2025) | MIT | 32k | ⚠️ `text_editor` + syntect, basic | ❌ |
| G | **Slint** | Rust + .slint DSL | Skia / FemtoVG | v1.19.1 (24-11-2026) | GPL / royalty-free / commercieel | 25k | ❌ | ❌ |
| H | **egui** | Rust (immediate mode) | wgpu/glow | 0.38.0 (01-12-2026) | Apache/MIT | 33k | ⚠️ TextEdit + syntect-layouter | ❌ |
| I | **Makepad** | Rust + eigen DSL | Metal, SDF-tekst | geen GitHub-release | MIT | 7.6k | ⚠️ code-editor uit Makepad Studio | ❌ |
| J | **Xilem / Masonry** | Rust | Vello, parley | v0.5.0 (03-12-2026), "experimenteel" | Apache-2.0 | 5.6k | ❌ | ❌ |
| K | **Freya** | Rust (Dioxus-stijl) | Skia | v0.5.4 (22-11-2026) | MIT | 3.5k | ⚠️ editor-crate (zie Valin-editor) | ❌ |
| L | **SwiftUI + AppKit** (+ Rust-core via uniffi) | Swift | AppKit, TextKit 2 | macOS 27 SDK | – | – | ✅ CodeEditSourceEditor (tree-sitter, MIT) of STTextView (GPL/commercieel) | ❌ zelf bouwen |
| M | **Qt 6** (C++/QML, of Rust via cxx-qt) | C++ / Rust | eigen + CoreText | Qt 6.x, cxx-qt v0.10 | LGPL-3 / commercieel | – | ✅ QPlainTextEdit + KSyntaxHighlighting (bewezen door Qt Creator) | ⚠️ zelf (patroon in Qt Creator) |
| N | **Avalonia** + AvaloniaEdit | C# (.NET, NativeAOT) | Skia | 12.2.1 (01-12-2026) | MIT | 32k | ✅ AvaloniaEdit 12 + TextMate-grammars | ⚠️ DiffPlex als engine, view zelf |
| O | **Compose Multiplatform Desktop** | Kotlin (JVM) | Skia (Skiko) | v1.13.0 (01-12-2026) | Apache-2.0 | 20k | ⚠️ BasicTextField, community-editors | ❌ |
| P | **Flutter desktop** + re_editor | Dart | Impeller/Skia | stable 3.x | BSD | 182k | ✅ re_editor (Dart, MIT) | ❌ |

**Bewust uitgesloten:** Electron en Tauri (webview), Dioxus Desktop (webview), Blitz (een HTML/CSS-engine voegt hier niets toe), Vizia (klein, geen tekstcomponenten).

## 2. Scorematrix

Gewichten (×) volgen de requirements: snelheid, geheugen, code-view en vrijheid voor eigen UX wegen het zwaarst.

| Criterium | Gewicht | Wat het meet |
|---|---|---|
| **Perf**: scrollen en renderen van grote bestanden | ×3 | req. 1–2 |
| **Tekst**: kwaliteit van tekstrendering op macOS | ×2 | prettig lezen |
| **Code**: kant-en-klare code-view | ×3 | req. 4–5 |
| **Diff**: kant-en-klare diff-view | ×2 | req. 12 |
| **Mem**: geheugen in rust (baseline) | ×3 | req. 1, 8 |
| **Volw**: volwassenheid en API-stabiliteit | ×2 | onderhoudsrisico |
| **Docs**: documentatie en ecosysteem | ×1 | |
| **XPlat**: cross-platform | ×1 | macOS eerst |
| **Core**: integratie met de Rust-core (tree-sitter, index, search) | ×2 | geen FFI-gedoe |
| **Bouw**: bouwbaar door ons + agents (leercurve, bekendheid bij LLM's) | ×2 | |
| **UX**: vrijheid voor eigen UX (annotaties, worktrees, agent-flow) | ×3 | req. 7, 11 |

| Optie | Perf | Tekst | Code | Diff | Mem | Volw | Docs | XPlat | Core | Bouw | UX | **Totaal** |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| A. GPUI + GPUI Kit | 5 | 4 | 4 | 4 | 4 | 3 | 3 | 4 | 5 | 3 | 5 | **99 (82%)** |
| B. Zed-fork | 5 | 4 | 5 | 5 | 3 | 4 | 3 | 4 | 5 | 2 | 4 | **98 (82%)** |
| C. Zed + eigen Kotlin-LSP | 5 | 4 | 5 | 5 | 3 | 4 | 4 | 4 | 5 | 5 | 1 | **96 (80%)** |
| L. SwiftUI + AppKit | 4 | 5 | 4 | 2 | 4 | 5 | 5 | 1 | 3 | 4 | 5 | **95 (79%)** |
| M. Qt 6 | 4 | 4 | 4 | 2 | 4 | 5 | 5 | 5 | 2 | 2 | 5 | **91 (76%)** |
| F. Iced | 3 | 3 | 3 | 1 | 4 | 4 | 4 | 4 | 5 | 4 | 5 | **87 (72%)** |
| N. Avalonia | 3 | 3 | 5 | 2 | 3 | 5 | 4 | 5 | 2 | 3 | 5 | **87 (72%)** |
| D. Rune | 4 | 3 | 2 | 4 | 4 | 1 | 2 | 5 | 5 | 4 | 5 | **86 (72%)** |
| H. egui | 3 | 2 | 2 | 1 | 5 | 4 | 4 | 4 | 5 | 5 | 4 | **84 (70%)** |
| G. Slint | 3 | 3 | 1 | 1 | 5 | 5 | 5 | 5 | 4 | 4 | 4 | **83 (69%)** |
| P. Flutter desktop | 4 | 3 | 3 | 1 | 3 | 5 | 5 | 5 | 2 | 3 | 5 | **83 (69%)** |
| E. Floem | 4 | 3 | 4 | 1 | 4 | 2 | 2 | 4 | 5 | 2 | 5 | **83 (69%)** |
| I. Makepad | 5 | 3 | 3 | 1 | 5 | 2 | 1 | 4 | 4 | 1 | 5 | **81 (68%)** |
| K. Freya | 3 | 3 | 3 | 1 | 3 | 2 | 3 | 4 | 5 | 3 | 5 | **77 (64%)** |
| O. Compose Desktop | 3 | 3 | 2 | 1 | 1 | 4 | 4 | 5 | 2 | 5 | 5 | **72 (60%)** |
| J. Xilem / Masonry | 3 | 4 | 1 | 1 | 4 | 1 | 2 | 4 | 5 | 2 | 5 | **71 (59%)** |

Maximum = 120.

## 3. Hoe lees je dit

De top 4 ligt dicht bij elkaar. De keuze hangt vooral af van welke afweging je belangrijk vindt:

- **A. GPUI + GPUI Kit**: de beste balans. Code-view en diff zijn er al, alles zit in Rust, en we krijgen volledige UX-vrijheid. Risico: pre-1.0 met breaking changes per minor release.
- **B. Zed forken**: maximale featureset op dag één, maar je erft ~1M regels code, GPL, en een merge-last met upstream. Strippen is meer werk dan het lijkt. Alleen zinvol als je *bijna Zed* wilt.
- **C. Zed + eigen Kotlin-LSP**: de goedkoopste route naar requirement 5 en 10 (navigatie, usages). Annotaties naar agents (7) en eigen worktree-UX (11) zijn dan beperkt tot wat Zed toelaat. **Dit is geen of-of:** de index die we bouwen, kunnen we sowieso als LSP aanbieden.
- **L. SwiftUI + AppKit**: de mooiste tekst en de meest native feel, met stabiele API's. Nadelen: alleen macOS, de Rust-index zit achter FFI (uniffi), en de diff-view bouw je zelf. Kies dit als cross-platform er echt nooit toe doet.
- **M. Qt**: volwassen en bewezen voor IDE's (Qt Creator), maar C++ of cxx-qt is een stuk minder prettig dan pure Rust.
- **D. Rune**: interessant om te volgen. Het heeft een diff-component en is ontworpen om headless door agents getest te worden. Maar het is 6 weken oud en heeft geen release. Over een half jaar opnieuw bekijken.
- **O. Compose Desktop**: verleidelijk, want jullie kennen Kotlin. Maar de UI draait dan op een JVM, en dat is precies wat requirement 8 wil vermijden.

**Aanbeveling blijft A**, met C als parallelle hedge (de eigen index als LSP in Zed) en L als terugvaloptie als GPUI Kit in de prestatiespike tegenvalt.

## 4. Toevoeging: schoonheidsplafond + second opinion (Astra)

Nieuwe eis: de UI moet *zeer mooi* kunnen zijn. Astra (GPT-6.2, xhigh) kreeg de matrix en de requirements zonder onze aanbeveling, en voegde **Schoonheidsplafond ×4** toe (maximum 140).

| Rang | Stack | Basis /120 | Schoonheid /5 | Totaal /140 |
|---|---|---:|---:|---:|
| 1 | GPUI + GPUI Kit | 101 | 4 | **117** |
| 2 | SwiftUI + AppKit | 97 | 5 | **117** |
| 3 | Zed-fork | 96 | 4 | **112** |
| 4 | Zed + Rust-kern via LSP | 92 | 4 | **108** |
| 5 | Qt 6 | 91 | 4 | **107** |
| – | Rune | – | 4 | 103 |

Correcties die Astra vond (en die wij verifieerden):
- **Glas naast GPUI kán toch:** [Rhein-Industries/gpui-macos](https://github.com/Rhein-Industries/gpui-macos) zet echte `NSGlassEffectView`-sidebars, een AppKit-toolbar en SF Symbols rond GPUI Kit-inhoud. Wel klein (4 ★) en vastgepind op Kit 0.7.1, dus niet voor v1.
- **Rune heeft sinds 2-12-2026 een `CodeEditor`** met read-only-modus en highlighting.
- **GPUI Kit levert geen Vue-grammar mee.** Wij brengen tree-sitter-vue zelf mee.
- **De performance van SwiftUI-codeviews is onbewezen** bij grote bestanden. CodeEditSourceEditor noemt zichzelf nog niet productierijp, en STTextView had scrollhaperingen bij 30k regels.

**Consensus (Claude + Astra):** GPUI + GPUI Kit eerst, SwiftUI + AppKit als nummer twee, en Zed + onze index als LSP als vangnet.

**Beslissend experiment:** twee dagen per stack (GPUI Kit vs SwiftUI/AppKit), allebei voor hetzelfde reviewscherm met dezelfde Rust-data: één echte worktree, een bestand van 200k regels en een `.vue`-component. Daarin: zoeken, van Kotlin-interface naar Java-implementatie springen, usages openen en een diffselectie met context kopiëren. Gemeten in een release-build op een 120 Hz-Mac.
- **Grenzen:** < 1 % gemiste frames tijdens scrollen en p95 < 100 ms van bestandskeuze tot leesbare code.
- **Beslisregel:** halen beide de grenzen, dan wint GPUI Kit, tenzij het team in een blinde vergelijking consequent de SwiftUI-versie mooier vindt. Haalt geen van beide het, dan wordt het Zed + LSP.
