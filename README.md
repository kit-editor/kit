<p align="center"><img src="assets/app-icon.png" width="140" alt="Kit app icon"></p>
<p align="center"><img src="assets/wordmark.svg" width="360" alt="Kit"></p>

# Kit

*Kotlin · index · TypeScript*

**Een snelle, native code-browser om agent-werk te lezen, te navigeren en te reviewen.** Voor Kotlin/Java, TypeScript/Vue en HTML/CSS, zonder JVM en zonder Electron.

> Status: spike. Onderzoek: [docs/research.md](docs/research.md) · beslissingen: [docs/decisions.md](docs/decisions.md) · eerste meting: [docs/spike-01-index.md](docs/spike-01-index.md).

## Waarom

AI-agents (Claude Code, Codex, T3 Code) schrijven steeds meer van onze code. Wat we nog nodig hebben is een snelle manier om die code te *lezen*: overzicht over de hele codebase, doorklikken zoals in IntelliJ (classes, implementaties, usages) en opmerkingen terugsturen naar de agent. IntelliJ is daarvoor te zwaar (2–4 GB). Zed is snel, maar zijn Kotlin-ondersteuning draait weer op een JVM-language server.

## Requirements

1. Weinig geheugen, snel
2. Zeer snelle, responsieve UI
3. Kotlin/Java, TypeScript/Vue, HTML/CSS
4. Syntax highlighting voor die talen
5. Doorklikken: classes, functies, interface → implementaties
6. Editing niet nodig (read-only)
7. Code annoteren → naar een agent-harness sturen of kopiëren
8. Geen JVM-proces als het kan; build-fouten tonen hoeft niet
9. Snelle file search
10. Find usages
11. Basis-git: worktrees bekijken
12. ~~Diff-viewer~~ (geschrapt voor v1, zie decisions.md)

## Voorgestelde stack

Rust · GPUI + GPUI Kit · tree-sitter + eigen resolver · optionele SCIP-index (CI) · tsgo voor TS · nucleo / ripgrep-libs · git CLI/gix · lokale MCP-server voor agents.

## Kit starten

```sh
scripts/install.sh --t3 trae   # /Applications/Kit.app + `kit` (en `trae`, zie hieronder)
kit ~/projects/marcando-platform            # een map
kit src/main/kotlin/Foo.kt:42               # een bestand op een regel (ook --goto pad:regel:kolom)
```

Er draait één Kit, met een venster per project. Een volgende `kit …` geeft het bestand door aan
dat venster: aan het project dat het bevat (open vensters eerst, dan recente projecten), anders aan
de git-repo van het bestand. Ontwikkelen zonder installeren: `scripts/bundle.sh` en `scripts/kit`.

**T3 Code "Open in".** T3 heeft een vaste lijst editors en toont er een als zijn commando op de PATH
staat. `install.sh --t3 trae` zet een `trae`-commando dat Kit opent, dus Kit staat in T3 als
"Trae". T3 roept het aan als `trae --goto pad:regel:kolom` of `trae --new-window map`.

Kies **Instellingen → Projecten → Workspaces → Open bij opstarten** om je workspace vanuit Finder of het Dock te openen. Zonder standaardworkspace vraagt Kit om een map. Vanuit de terminal opent `kit` de huidige map en `kit <pad>` het opgegeven pad.

Elk bestand opent in een tab (max. 10, zoals IntelliJ; de langst niet bekeken tab sluit eerst). Per tab blijven scrollpositie en cursor bewaard. Imports staan standaard ingeklapt (klik op › of `…` om ze te openen).

| Toets | Actie |
|---|---|
| ⌘O / ⌘N | ga naar class |
| ⌘⇧O / ⌘⇧N | ga naar bestand |
| ⌥⌘O | ga naar symbool |
| ⌘E / ⌘⇧E | recente bestanden |
| ⌘-klik / ⌘B | ga naar definitie (op een declaratie: usages) |
| ⌥⌘B | implementaties / overrides |
| ⌥F7 | find usages |
| ⌘[ / ⌘] (of ⌥⌘← / ⌥⌘→, of de terug/vooruit-knoppen van je muis) | terug / vooruit |
| ⌘W / middelklik | tab sluiten |
| ⌘⇧] / ⌘⇧[ (of ⌃→ / ⌃←) | volgende / vorige tab |
| ⌘S | zijbalk aan/uit (aanpasbaar bij Instellingen → Sneltoetsen) |
| ⌘3 | resultatenpaneel aan/uit |
| ⌘⇧A (of de knop bij een selectie, of rechtsklik → Opmerking) | opmerking op de regel of selectie |
| ⌘4 | reviewpaneel aan/uit |
| ⌘, (of het tandwiel linksonder) | instellingen |
| esc | instellingen of resultatenpaneel sluiten |

Kit bewaart gebruikersgegevens in `~/Library/Application Support/Kit/`. In `settings.json` staan instellingen en workspaces, in `recent-projects.json` de recente projectmappen, in `recent-files.json` de laatste 200 bestandspaden en in `reviews/` per project de opmerkingen en wat je ervan naar T3 stuurde. ⌘E toont de recente bestanden uit de huidige projectindex.

`KIT_DEBUG=1` logt navigatie naar stderr; `KIT_OPEN=pad:regel[,pad:regel…]` opent na het indexeren meteen die bestanden in tabs; `KIT_SETTINGS=bestand` gebruikt een ander settings-bestand; `KIT_PAGE=settings|shortcuts` start op die instellingenpagina.

Iconen: JetBrains IntelliJ "New UI"-iconen (Apache-2.0), vastgepind op één intellij-community-commit via `scripts/fetch_icons.sh`.

## Probe uitproberen

```sh
cargo build --release -p kit-probe
target/release/kit-probe <repo> stats
target/release/kit-probe <repo>            # REPL: class Foo · file foo · impls Foo · usages Foo · def path:line:col
```
