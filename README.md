<p align="center"><img src="assets/app-icon.png" width="140" alt="Kit app icon"></p>
<p align="center"><img src="assets/wordmark.svg" width="360" alt="Kit"></p>

# Kit

*Kotlin · index · TypeScript*

**Een snelle, native code-browser om agent-werk te lezen, te navigeren en te reviewen.** Voor Kotlin/Java, C#, TypeScript/Vue en HTML/CSS, zonder JVM en zonder Electron.

> Status: spike. Onderzoek: [docs/research.md](docs/research.md) · beslissingen: [docs/decisions.md](docs/decisions.md) · eerste meting: [docs/spike-01-index.md](docs/spike-01-index.md).

## Waarom

AI-agents (Claude Code, Codex, T3 Code) schrijven steeds meer van onze code. Wat we nog nodig hebben is een snelle manier om die code te *lezen*: overzicht over de hele codebase, doorklikken zoals in IntelliJ (classes, implementaties, usages) en opmerkingen terugsturen naar de agent. IntelliJ is daarvoor te zwaar (2–4 GB). Zed is snel, maar zijn Kotlin-ondersteuning draait weer op een JVM-language server.

## Requirements

1. Weinig geheugen, snel
2. Zeer snelle, responsieve UI
3. Kotlin/Java, C#, TypeScript/Vue, HTML/CSS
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

### macOS

```sh
scripts/install.sh --t3 trae   # /Applications/Kit.app + `kit` (en `trae`, zie hieronder)
kit ~/projects/marcando-platform            # een map
kit src/main/kotlin/Foo.kt:42               # een bestand op een regel (ook --goto pad:regel:kolom)
```

Er draait één geïnstalleerde Kit, met een venster per project. Een volgende `kit …` geeft het bestand
door aan dat venster: aan het open project dat het bevat, anders aan een geconfigureerde workspace
of aan de git-repo van het bestand.

### Ontwikkelen naast de geïnstalleerde Kit

```sh
scripts/dev.sh                              # opent de ingestelde opstartworkspace, of vraagt om een map
scripts/dev.sh .                            # opent expliciet de huidige map
scripts/dev.sh ~/projects/marcando-platform  # opent een ander project
```

Dit bouwt de actuele broncode in debug-modus en start `target/debug/Kit Dev.app`, met een eigen
app-identiteit en gebruikersgegevens in `~/Library/Application Support/Kit Dev/`. De geïnstalleerde
`/Applications/Kit.app` kan gewoon openblijven. Kit Dev heeft geen productie-socket en controleert
niet echt op updates. Gebruik Help → Controleren op updates om de update-UI te simuleren. T3-berichten zijn standaard
uitgeschakeld; geef expliciet `KIT_T3=<pad>` mee als je
de echte integratie wilt testen. Sluit Kit Dev af met ⌘Q en start `scripts/dev.sh` opnieuw om nieuwe
code te laden. `scripts/kit` blijft een alias voor deze ontwikkellauncher. Een lokale ontwikkelbuild
wijzigt de versie in `Cargo.toml` niet en maakt geen release.

**T3 Code "Open in".** T3 heeft een vaste lijst editors en toont er een als zijn commando op de PATH
staat. `install.sh --t3 trae` zet een `trae`-commando dat Kit opent, dus Kit staat in T3 als
"Trae". T3 roept het aan als `trae --goto pad:regel:kolom` of `trae --new-window map`.

### Windows

Vanuit de broncode heb je Rust (MSVC), de Visual Studio C++ Build Tools en de Windows SDK met `fxc.exe` nodig. Voer in PowerShell vanuit de projectmap uit:

```powershell
powershell.exe -NoProfile -ExecutionPolicy RemoteSigned -File .\scripts\install.ps1
```

Open **Kit** vanuit Start en kies een map in Verkenner. Het programma staat in `%LOCALAPPDATA%\Programs\Kit\kit.exe`. Je kunt de gebouwde `target\release\kit.exe` ook rechtstreeks starten. Voor ontwikkeling opent `cargo run --locked -p kit-app -- .` de huidige map.

### Projecten en navigatie

In **Instellingen → Projecten → Map toevoegen…** kies je een repository of een bovenliggende map. De gevonden repositories zijn daarna beschikbaar bij **Nieuwe workspace**. Met **Open bij opstarten** opent Kit die workspace vanuit Finder, het Dock of het Windows-Startmenu. Zonder standaardworkspace toont Kit de mapkiezer. Vanuit de macOS-terminal opent `kit` de huidige map.

Kit toont ook C#-bestanden uit .NET- en Unity-projecten. Je kunt `.cs`-bestanden openen, naar een klasse of methode zoeken en vanuit de code naar een geïndexeerde definitie springen.

Er draait één Kit per installatie, met een venster per project. Een volgende aanroep met een bestand opent het in het bijbehorende projectvenster. Kit kijkt eerst naar open vensters, dan naar geconfigureerde workspaces en daarna naar de git-repo van het bestand.

Gewone bestanden en Git-diffs openen in dezelfde tabstrip (max. 10 van elk; de langst niet bekeken tab van die soort sluit eerst). Een Git-diff heet `Change: bestandsnaam`. Wisselen tussen Workspace en Versiebeheer verandert alleen de zijbalk, niet het actieve bestand of de open tabs. Per tab blijven scrollpositie en cursor bewaard. Imports staan standaard ingeklapt (klik op › of `…` om ze te openen).

| Actie | macOS | Windows |
|---|---|---|
| Ga naar class | ⌘O / ⌘N | Ctrl+O / Ctrl+N |
| Ga naar bestand | ⌘⇧O / ⌘⇧N | Ctrl+Shift+O / Ctrl+Shift+N |
| Ga naar symbool | ⌥⌘O | Ctrl+Alt+O |
| Recente bestanden | ⌘E / ⌘⇧E | Ctrl+E / Ctrl+Shift+E |
| Ga naar definitie (op een declaratie: usages); de klik werkt ook in een diff van Versiebeheer, aan beide kanten | ⌘-klik / ⌘B | Ctrl-klik / Ctrl+B |
| Implementaties / overrides | ⌥⌘B | Ctrl+Alt+B |
| Find usages | ⌥F7 | Alt+F7 |
| Terug / vooruit | ⌘[ / ⌘] of ⌥⌘← / ⌥⌘→ | Alt+← / Alt+→ of Ctrl+[ / Ctrl+] |
| Tab sluiten | ⌘W / middelklik | Ctrl+W / middelklik |
| Volgende / vorige tab | ⌘⇧] / ⌘⇧[ of ⌃→ / ⌃← | Ctrl+Tab / Ctrl+Shift+Tab |
| Zijbalk aan/uit (aanpasbaar bij Instellingen → Sneltoetsen) | ⌘S | Ctrl+S |
| Resultatenpaneel aan/uit | ⌘3 | Ctrl+3 |
| Opmerking op regel of selectie (ook via de selectieknop of rechtsklik), ook in een diff van Versiebeheer | ⌘⇧A | Ctrl+Shift+A |
| Reviewpaneel aan/uit | ⌘4 | Ctrl+4 |
| Instellingen | ⌘, | Ctrl+, |
| Instellingen of resultatenpaneel sluiten | Esc | Esc |

Rechtsklik op een tab om die, andere tabs, alle tabs of tabs links of rechts te sluiten; sleep een tab om de volgorde te wijzigen. De muisknoppen voor terug en vooruit werken op beide platforms. Kit bewaart gebruikersgegevens op macOS in `~/Library/Application Support/Kit` en op Windows in `%APPDATA%\Kit`. In `settings.json` staan instellingen en workspaces, in `recent-files.json` de laatste 200 bestandspaden en in `reviews/` per project de opmerkingen en wat je ervan naar T3 stuurde. **Recente bestanden** toont de bestanden uit de huidige projectindex.

Open **Processes** in het onderpaneel voor de lokale, luisterende TCP-processen van de workspace. Kit koppelt de werkdirectory aan de repo en checkout (ook gelinkte Git-worktrees) en toont de poorten, PID en agentherkomst. Herkenbare services zoals Vite-modules, Java-applicaties en Gradle-processen krijgen een eigen naam. Je kunt filteren op repo, branch, runtime, poort, PID of threadnaam, en groeperen per repository (standaard) of agentthread. De inklapbare groepen tonen het aantal processen en hun opgetelde geheugengebruik. Per proces toont Kit de actuele fysieke geheugenfootprint in KB/MB/GB, zoals macOS Activity Monitor (— als de meting niet beschikbaar is). De lijst ververst automatisch zolang de tab openstaat. Een groene indicator bevestigt de projectkoppeling, niet de applicatiegezondheid; oranje betekent een mogelijke koppeling. Een herkende T3-thread is klikbaar, ook als die bij een ander project hoort of al klaar is. Voor een herkende zelfstandige Codex-sessie opent de thread-ID de Codex-app; je kunt de ID ook kopiëren.

**Stop process…** vraagt bevestiging en stuurt alleen een stopsignaal naar het geselecteerde, bevestigde proces (PID, starttijd, werkdirectory en listener worden opnieuw gecontroleerd). Alleen als het daarna nog luistert kun je een geforceerde stop aanvragen. Kit inspecteert lokale processen; Docker-containers zonder herkenbare host-werkdirectory en externe runtimes vallen buiten deze detectie.

Kit indexeert de repos van de workspace bij het openen en houdt de index daarna bij met een file watcher (FSEvents): na het opslaan van een bronbestand bouwt Kit de index op de achtergrond opnieuw op (de hele workspace duurt ongeveer een halve seconde), en open tabs en de geschiedenis blijven gewoon werken. Een gelinkte worktree is een andere checkout en krijgt zijn eigen index zodra je er een diff van opent. ⌘-klik in die diff zoekt in die worktree: een doel in een bestand dat de worktree wijzigt opent de diff van dat bestand, de rest opent in de codeview met de branch op de tab.

In Versiebeheer verdeel je de gewijzigde bestanden over je eigen groepen, onder Instellingen → Versiebeheer. Een bestand komt in de eerste groep met een regel die past; wat nergens past komt onder Overig. Een patroon zonder `/` past op de bestandsnaam (`*Controller.kt`), een patroon met `/` op het pad in de repo (`knowledge-base/graphql/schema.graphql`). Met `contains` moet ook de inhoud op een regex passen (`*.kt contains @GraphType`). Testcode (standaard `**/src/test/**`, `*Test.kt`, `*IT.kt`, `*.spec.ts` en dergelijke) blijft verborgen tot je de testknop naast Wijzigingen aanzet. Onderaan zie je hoeveel testbestanden verborgen zijn.

Onder de keuze van worktree kies je waarmee Versiebeheer vergelijkt. Standaard is dat wat niet gecommit is. Kies je de standaardbranch (wat `origin/HEAD` aanwijst, anders `main` of `master`) of een andere branch, dan zie je alles wat de branch van de worktree veranderde sinds hij van die branch vertrok, gecommit of niet, zoals een pull request het toont. Kit vergelijkt met de merge base, dus wat later op `main` bijkwam telt niet mee. De keuze geldt voor elke repo en worktree; met de standaardbranch vergelijkt elke repo met zijn eigen `main` of `master`.

Kit is standaard Engelstalig; onder Settings → Appearance → Language kies je Nederlands. Nieuwe tekst in de code is Engels en gaat via `t("…")` of `tf!("…", naam = waarde)`; de Nederlandse vertaling staat in `crates/kit-app/src/i18n.rs`, en een test faalt als er een ontbreekt.

Kit bewaart gebruikersgegevens in `~/Library/Application Support/Kit/`. In `settings.json` staan instellingen en workspaces, in `recent-files.json` de laatste 200 bestandspaden en in `reviews/` per project de opmerkingen en wat je ervan naar T3 stuurde. ⌘E toont de recente bestanden uit de huidige projectindex.

Kit start met zijn eigen thema's: Kit Night Drive in donkere modus en Kit Day Drive in lichte modus, elk met een eigen achtergrond (dezelfde weg, 's nachts en overdag). De thema's staan in `crates/kit-app/themes/kit/night-drive.json`, de afbeeldingen ernaast. Onder Instellingen → Weergave kies je een ander thema, of verwijder of vervang je de achtergrond.

`KIT_DEBUG=1` logt navigatie naar stderr; `KIT_OPEN=pad:regel[,pad:regel…]` opent na het indexeren meteen die bestanden in tabs; `KIT_SETTINGS=bestand` gebruikt een ander settings-bestand; `KIT_PAGE=settings|projects|vcs|shortcuts` start op die instellingenpagina, `KIT_PAGE=git` in Versiebeheer en `KIT_PAGE=processes` opent de processentab (in Kit Dev kan `KIT_PROCESS_FILTER=28081` die alvast filteren).

Iconen: JetBrains IntelliJ "New UI"-iconen (Apache-2.0), vastgepind op één intellij-community-commit via `scripts/fetch_icons.sh`.

## Probe uitproberen

```sh
cargo build --release -p kit-probe
target/release/kit-probe <repo> stats
target/release/kit-probe <repo>            # REPL: class Foo · file foo · impls Foo · usages Foo · def path:line:col
```

## Builds, releases en updates (macOS)

De workflow [Build Kit](.github/workflows/build.yml) test en bundelt Kit op GitHub Actions voor
Apple Silicon (`arm64`). Gewone pushes naar `main` starten geen workflow.
Een stabiele tag `vX.Y.Z` op `main` maakt pas na succesvolle tests, Developer ID-signing en
Apple-notarisatie een GitHub Release met `Kit-macos-arm64.dmg` (installatie) en
`Kit-macos-arm64.zip` (automatische updates).
Een ontwikkelbuild kan handmatig via Actions worden gestart en wordt niet als update aangeboden.

### Installeren zonder broncode of ontwikkeltools

Open [de laatste release](https://github.com/kit-editor/kit/releases/latest) en download
`Kit-macos-arm64.dmg` (Apple Silicon, macOS 13 of nieuwer). De release is publiek beschikbaar.
Open de DMG, sleep Kit naar Applications en werp de
schijfkopie uit. Start Kit vanuit Applications; Rust, Git en een clone van de repository zijn
niet nodig voor de installatie. De app en de DMG zijn ondertekend en door Apple genotariseerd.
De ZIP blijft beschikbaar voor Kit's automatische updater en als alternatief voor handmatige
installatie. De optionele `kit`/`trae`-terminalcommando's worden niet door de DMG geïnstalleerd.

### Eenmalige configuratie door een repo-admin

In [Settings → Secrets and variables → Actions](https://github.com/kit-editor/kit/settings/secrets/actions)
van de repository `kit-editor/kit`:

| Type | Naam | Inhoud |
|---|---|---|
| Variable | `MACOS_TEAM_ID` | Apple Developer Team ID (10 tekens; wordt in Kit ingebakken als vertrouwde update-identity) |
| Variable | `MACOS_SIGNING_IDENTITY` | Volledige naam van het Developer ID Application-certificaat |
| Secret | `MACOS_CERTIFICATE_P12` | Base64 van de geëxporteerde Developer ID Application `.p12` met private key |
| Secret | `MACOS_CERTIFICATE_PASSWORD` | Wachtwoord van de `.p12` |
| Secret | `MACOS_NOTARY_KEY` | Base64 van de App Store Connect API `.p8`-key met notarisatietoegang |
| Secret | `MACOS_NOTARY_KEY_ID` | Key ID van de API-key |
| Secret | `MACOS_NOTARY_ISSUER_ID` | Issuer ID van de API-key |

Bescherm de release-tags en beperk wie de workflow of signingsecrets kan wijzigen. De runner maakt
voor signing een tijdelijke keychain; als credentials ontbreken of macOS de build weigert,
publiceert de workflow geen release. De API-key en certificaat mogen nooit in Git of de binary staan.

### Een release maken

1. Verhoog `version` onder `[workspace.package]` in `Cargo.toml` alleen voor een bewuste release
   (niet bij gewone wijzigingen of lokale installaties) en werk `Cargo.lock` bij
   (`cargo check -p kit-app`); commit en push de versie op `main`.
2. Maak een tag met exact die versie, bijvoorbeeld `git tag -a v0.1.2 -m 'Kit 0.1.2'`, en push
   die tag met `git push origin v0.1.2`.
3. Controleer [Actions](https://github.com/kit-editor/kit/actions) en [Releases](https://github.com/kit-editor/kit/releases).
   De eerste **ondertekende** Kit-versie moet handmatig eenmaal geïnstalleerd worden (DMG openen en
   `Kit.app` naar `/Applications` slepen). Lokale unsigned builds hebben geen vertrouwde team-ID
   en zullen een automatische installatie weigeren; de updatecontrole werkt wel.

### Hoe Kit updates vindt

Kit controleert bij het opstarten en daarna om de zes uur, of op verzoek via **Help → Check for
updates**. Kit biedt meteen de nieuwste stabiele release aan en slaat tussenversies over
(bijvoorbeeld 0.1.2 → 0.1.4). Links van Settings staat het downloadicoon: een stip betekent dat er een nieuwere
stabiele versie is, en de knop vult van links naar rechts volgens het werkelijke downloadpercentage. Na verificatie kiest de
gebruiker **Restart to update**; Kit verwisselt de twee appbundles atomair op hetzelfde volume en
start de nieuwe versie nadat het oude proces gestopt is. De instellingen, reviews, werkruimtes en
`kit`/`trae`-shims blijven ongemoeid. Het applicatiepad moet schrijfbaar zijn voor de gebruiker.

Kit gebruikt anonieme toegang tot de publieke GitHub-repository en valt indien nodig terug op de
bestaande Git-credentialhelper (op macOS doorgaans `osxkeychain`). Een eventueel afzonderlijk
read-only GitHub-token kan voor een opdracht via `KIT_UPDATE_TOKEN` worden aangeleverd; het wordt
niet in settings, URL's of logs opgeslagen. Er is geen token in de binary ingebakken.
Kit controleert versies, de SHA-256-digest van het GitHub-asset, het ZIP-formaat en de notarized
Developer ID-signature van de app tegen de vertrouwde Apple Team ID, vóór het vervangen van Kit.
`KIT_DISABLE_UPDATES=1` schakelt automatische checks voor lokale ontwikkelruns uit.
