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
dat venster: aan het open project dat het bevat, anders aan een geconfigureerde workspace of aan
de git-repo van het bestand. Ontwikkelen zonder installeren: `scripts/bundle.sh` en `scripts/kit`.

**T3 Code "Open in".** T3 heeft een vaste lijst editors en toont er een als zijn commando op de PATH
staat. `install.sh --t3 trae` zet een `trae`-commando dat Kit opent, dus Kit staat in T3 als
"Trae". T3 roept het aan als `trae --goto pad:regel:kolom` of `trae --new-window map`.

Kies **Instellingen → Projecten → Workspaces → Open bij opstarten** om je workspace vanuit Finder of het Dock te openen. Zonder standaardworkspace vraagt Kit om een map. Vanuit de terminal opent `kit` de huidige map en `kit <pad>` het opgegeven pad.

Gewone bestanden en Git-diffs openen in dezelfde tabstrip (max. 10 van elk; de langst niet bekeken tab van die soort sluit eerst). Een Git-diff heet `Change: bestandsnaam`. Wisselen tussen Workspace en Versiebeheer verandert alleen de zijbalk, niet het actieve bestand of de open tabs. Per tab blijven scrollpositie en cursor bewaard. Imports staan standaard ingeklapt (klik op › of `…` om ze te openen).

| Toets | Actie |
|---|---|
| ⌘O / ⌘N | ga naar class |
| ⌘⇧O / ⌘⇧N | ga naar bestand |
| ⌥⌘O | ga naar symbool |
| ⌘E / ⌘⇧E | recente bestanden |
| ⌘-klik / ⌘B | ga naar definitie (op een declaratie: usages); ⌘-klik werkt ook in een diff van Versiebeheer, aan beide kanten |
| ⌥⌘B | implementaties / overrides |
| ⌥F7 | find usages |
| ⌘[ / ⌘] (of ⌥⌘← / ⌥⌘→, of de terug/vooruit-knoppen van je muis) | terug / vooruit |
| ⌘W / middelklik | tab sluiten |
| rechtsklik op een tab | sluiten, andere tabs, alle tabs, tabs links of rechts sluiten (sleep een tab om de volgorde te wijzigen) |
| ⌘⇧] / ⌘⇧[ (of ⌃→ / ⌃←) | volgende / vorige tab |
| ⌘S | zijbalk aan/uit (aanpasbaar bij Instellingen → Sneltoetsen) |
| ⌘3 | resultatenpaneel aan/uit |
| ⌘⇧A (of de knop bij een selectie, of rechtsklik → Opmerking) | opmerking op de regel of selectie, ook in een diff van Versiebeheer |
| ⌘4 | reviewpaneel aan/uit |
| ⌘, (of het tandwiel linksonder) | instellingen |
| esc | instellingen of resultatenpaneel sluiten |

Kit indexeert de repos van de workspace bij het openen en houdt de index daarna bij met een file watcher (FSEvents): na het opslaan van een bronbestand bouwt Kit de index op de achtergrond opnieuw op (de hele workspace duurt ongeveer een halve seconde), en open tabs en de geschiedenis blijven gewoon werken. Een gelinkte worktree is een andere checkout en krijgt zijn eigen index zodra je er een diff van opent. ⌘-klik in die diff zoekt in die worktree: een doel in een bestand dat de worktree wijzigt opent de diff van dat bestand, de rest opent in de codeview met de branch op de tab.

In Versiebeheer verdeel je de gewijzigde bestanden over je eigen groepen, onder Instellingen → Versiebeheer. Een bestand komt in de eerste groep met een regel die past; wat nergens past komt onder Overig. Een patroon zonder `/` past op de bestandsnaam (`*Controller.kt`), een patroon met `/` op het pad in de repo (`knowledge-base/graphql/schema.graphql`). Met `contains` moet ook de inhoud op een regex passen (`*.kt contains @GraphType`). Testcode (standaard `**/src/test/**`, `*Test.kt`, `*IT.kt`, `*.spec.ts` en dergelijke) blijft verborgen tot je de testknop naast Wijzigingen aanzet. Onderaan zie je hoeveel testbestanden verborgen zijn.

Onder de keuze van worktree kies je waarmee Versiebeheer vergelijkt. Standaard is dat wat niet gecommit is. Kies je de standaardbranch (wat `origin/HEAD` aanwijst, anders `main` of `master`) of een andere branch, dan zie je alles wat de branch van de worktree veranderde sinds hij van die branch vertrok, gecommit of niet, zoals een pull request het toont. Kit vergelijkt met de merge base, dus wat later op `main` bijkwam telt niet mee. De keuze geldt voor elke repo en worktree; met de standaardbranch vergelijkt elke repo met zijn eigen `main` of `master`.

Kit is standaard Engelstalig; onder Settings → Appearance → Language kies je Nederlands. Nieuwe tekst in de code is Engels en gaat via `t("…")` of `tf!("…", naam = waarde)`; de Nederlandse vertaling staat in `crates/kit-app/src/i18n.rs`, en een test faalt als er een ontbreekt.

Kit bewaart gebruikersgegevens in `~/Library/Application Support/Kit/`. In `settings.json` staan instellingen en workspaces, in `recent-files.json` de laatste 200 bestandspaden en in `reviews/` per project de opmerkingen en wat je ervan naar T3 stuurde. ⌘E toont de recente bestanden uit de huidige projectindex.

Kit start met zijn eigen thema's: Kit Night Drive in donkere modus en Kit Day Drive in lichte modus, elk met een eigen achtergrond (dezelfde weg, 's nachts en overdag). De thema's staan in `crates/kit-app/themes/kit/night-drive.json`, de afbeeldingen ernaast. Onder Instellingen → Weergave kies je een ander thema, of verwijder of vervang je de achtergrond.

`KIT_DEBUG=1` logt navigatie naar stderr; `KIT_OPEN=pad:regel[,pad:regel…]` opent na het indexeren meteen die bestanden in tabs; `KIT_SETTINGS=bestand` gebruikt een ander settings-bestand; `KIT_PAGE=settings|projects|vcs|shortcuts` start op die instellingenpagina, `KIT_PAGE=git` in Versiebeheer.

Iconen: JetBrains IntelliJ "New UI"-iconen (Apache-2.0), vastgepind op één intellij-community-commit via `scripts/fetch_icons.sh`.

## Probe uitproberen

```sh
cargo build --release -p kit-probe
target/release/kit-probe <repo> stats
target/release/kit-probe <repo>            # REPL: class Foo · file foo · impls Foo · usages Foo · def path:line:col
```
