//! English and Dutch. The code holds the English text; `t` gives the Dutch when the user
//! picked Dutch (Settings › Appearance › Language). Text with values in it goes through
//! `tf!`, with named placeholders: `tf!("{n} files", n = count)`.
//!
//! A test checks that every `t("…")`, `n("…")` and `tf!("…")` in the source has a Dutch
//! entry below, and that every entry is still used.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    #[default]
    En,
    Nl,
}

impl Language {
    pub const ALL: [(Language, &'static str); 2] = [(Language::En, "English"), (Language::Nl, "Nederlands")];
}

static LANGUAGE: AtomicU8 = AtomicU8::new(0);

pub fn set(language: Language) {
    LANGUAGE.store(language as u8, Ordering::Relaxed);
}

fn dutch() -> bool {
    LANGUAGE.load(Ordering::Relaxed) == Language::Nl as u8
}

/// `en` in the user's language.
pub fn t(en: &'static str) -> &'static str {
    if dutch() { NL_MAP.get(en).copied().unwrap_or(en) } else { en }
}

/// Marks English text in a table for translation; `t` translates it where it is shown.
pub const fn n(en: &'static str) -> &'static str {
    en
}

/// `template` with each `{name}` replaced by its value.
pub fn fill(template: &str, args: &[(&str, &dyn std::fmt::Display)]) -> String {
    let mut out = template.to_string();
    for (name, value) in args {
        out = out.replace(&format!("{{{name}}}"), &value.to_string());
    }
    out
}

/// `tf!("{n} files", n = count)`: translated, then filled in.
macro_rules! tf {
    ($text:literal $(, $name:ident = $value:expr)* $(,)?) => {
        $crate::i18n::fill($crate::i18n::t($text), &[$((stringify!($name), &$value as &dyn std::fmt::Display)),*])
    };
}

static NL_MAP: LazyLock<HashMap<&'static str, &'static str>> = LazyLock::new(|| NL.iter().copied().collect());

static NL: &[(&str, &str)] = &[
    // Workspace process inspector
    ("Processes", "Processen"),
    ("Group by: {mode}", "Groepeer op: {mode}"),
    ("Group processes", "Processen groeperen"),
    ("No thread detected", "Geen thread gedetecteerd"),
    ("Physical memory footprint", "Fysiek geheugengebruik (macOS)"),
    ("Combined process memory", "Opgeteld geheugengebruik van de processen"),
    ("Memory", "Geheugen"),
    ("Open thread", "Thread openen"),
    ("Gradle daemon", "Gradle-daemon"),
    ("Gradle wrapper", "Gradle-wrapper"),
    ("Gradle worker", "Gradle-worker"),
    ("Kotlin compiler", "Kotlin-compiler"),
    ("Filter processes…", "Processen filteren…"),
    ("No matching processes.", "Geen overeenkomende processen."),
    ("{n} of {total} processes", "{n} van {total} processen"),
    ("{n} processes", "{n} processen"),
    ("Process is not stoppable", "Proces kan niet worden gestopt"),
    ("Process has already exited", "Proces is al gestopt"),
    ("Process identity changed; refresh the list", "Procesidentiteit is veranderd; vernieuw de lijst"),
    ("Process listener changed; refresh the list", "De luisterende poort is veranderd; vernieuw de lijst"),
    ("Process detection is available on macOS", "Procesdetectie is beschikbaar op macOS"),
    ("Force stop process?", "Proces geforceerd stoppen?"),
    ("Stop process?", "Proces stoppen?"),
    ("Stop {repo} ({checkout}), PID {pid}, listening on {ports}? Dependent services may be affected.", "{repo} ({checkout}) stoppen, PID {pid}, luistert op {ports}? Afhankelijke services kunnen worden beïnvloed."),
    ("Force stop", "Geforceerd stoppen"),
    ("Stop process", "Proces stoppen"),
    ("Stop requested", "Stop aangevraagd"),
    ("Could not stop process: {error}", "Proces kon niet worden gestopt: {error}"),
    ("Live", "Live"),
    ("No listening processes found in this workspace.", "Geen luisterende processen gevonden in deze workspace."),
    ("Detecting workspace processes…", "Workspaceprocessen detecteren…"),
    ("Could not detect processes: {error}", "Processen konden niet worden gedetecteerd: {error}"),
    ("{n} confirmed", "{n} bevestigd"),
    ("{n} possible", "{n} mogelijk"),
    ("Confirmed", "Bevestigd"),
    ("Possible match", "Mogelijke koppeling"),
    ("Address", "Adres"),
    ("Repository", "Repository"),
    ("Checkout", "Checkout"),
    ("Process", "Proces"),
    ("Matched by", "Gekoppeld via"),
    ("Working directory", "Werkdirectory"),
    ("Parent working directory", "Werkdirectory van bovenliggend proces"),
    ("Directory", "Map"),
    ("Started by", "Gestart door"),
    ("(possible)", "(mogelijk)"),
    ("Thread", "Thread"),
    ("Copy thread ID", "Kopieer thread-ID"),
    ("Unknown", "Onbekend"),
    ("Open in browser", "Openen in browser"),
    ("Copy URL", "Kopieer URL"),
    ("Force stop…", "Geforceerd stoppen…"),
    ("Stopping…", "Stoppen…"),
    ("Stop process…", "Proces stoppen…"),
    ("Stop all processes…", "Alle processen stoppen…"),
    ("Stop {n} processes…", "{n} processen stoppen…"),
    ("Stop group processes?", "Processen van de groep stoppen?"),
    ("Group: {group}\nShown processes to stop: {n}\nDependent services may be affected.", "Groep: {group}\nGetoonde processen om te stoppen: {n}\nAfhankelijke services kunnen worden beïnvloed."),
    ("Unconfirmed or already stopping processes skipped: {n}.", "Overgeslagen onbevestigde processen of processen die al worden gestopt: {n}."),
    ("Stop processes", "Processen stoppen"),
    ("Stop requests sent: {n}", "Stopverzoeken verstuurd: {n}"),
    ("Stop requests sent: {n}; failed: {failed} — {error}", "Stopverzoeken verstuurd: {n}; mislukt: {failed} — {error}"),
    // Navigation and the empty editor
    ("Open in Kit", "Open in Kit"),
    ("File", "Bestand"),
    ("Open…", "Openen…"),
    ("Exit", "Afsluiten"),
    ("Quit Kit", "Stop Kit"),
    ("Help", "Help"),
    ("About", "Over"),
    ("About Kit", "Over Kit"),
    ("Check for updates", "Controleren op updates"),
    ("Updates are disabled in Kit Dev", "Updates zijn uitgeschakeld in Kit Dev"),
    ("Update simulation complete", "Updatesimulatie voltooid"),
    ("Simulated download: {percent}%", "Gesimuleerde download: {percent}%"),
    ("Simulating verification…", "Verificatie simuleren…"),
    ("Checking for updates…", "Controleren op updates…"),
    ("Kit is up to date", "Kit is up-to-date"),
    ("Could not check for updates", "Kon niet controleren op updates"),
    ("Update available", "Update beschikbaar"),
    ("Kit {version} is available.", "Kit {version} is beschikbaar."),
    ("Download", "Downloaden"),
    ("Later", "Later"),
    ("OK", "OK"),
    ("Download Kit {version}", "Kit {version} downloaden"),
    ("Downloading Kit {version}: {percent}%", "Kit {version} downloaden: {percent}%"),
    ("Verifying update…", "Update verifiëren…"),
    ("Could not download update", "Update kon niet worden gedownload"),
    ("Open releases", "Releases openen"),
    ("Kit {version} is ready to install.", "Kit {version} is klaar voor installatie."),
    ("Restart to update", "Herstarten om bij te werken"),
    ("Restart", "Herstarten"),
    ("Installing update…", "Update installeren…"),
    ("Could not install update", "Update kon niet worden geïnstalleerd"),
    ("Update failed: {error}", "Update mislukt: {error}"),
    ("Go to class", "Ga naar class"),
    ("Go to file", "Ga naar bestand"),
    ("Go to symbol", "Ga naar symbool"),
    ("Recent files", "Recente bestanden"),
    ("Go to definition", "Ga naar definitie"),
    ("⌘-click", "⌘-klik"),
    ("Ctrl-click", "Ctrl-klik"),
    ("Implementations", "Implementaties"),
    ("Find usages", "Find usages"),
    ("mouse back button", "muisknop terug"),
    ("mouse forward button", "muisknop vooruit"),
    ("Close tab", "Tab sluiten"),
    ("middle click", "middelklik"),
    ("Next tab", "Volgende tab"),
    ("Previous tab", "Vorige tab"),
    ("Results panel", "Resultatenpaneel"),
    ("Close panel or settings", "Paneel of instellingen sluiten"),
    ("Add comment", "Opmerking toevoegen"),
    ("Git blame", "Git blame"),
    ("Today", "Vandaag"),
    ("Loading Git blame…", "Git blame laden…"),
    ("Not committed", "Niet gecommit"),
    ("Could not load Git blame: {error}", "Git blame kon niet worden geladen: {error}"),
    ("Review", "Review"),
    ("Jump to source", "Ga naar broncode"),
    ("Workspace", "Workspace"),
    ("Packages", "Packages"),
    ("Tests", "Tests"),
    ("All Changed Files", "Alle gewijzigde bestanden"),
    ("1 changed file", "1 gewijzigd bestand"),
    ("{n} changed files", "{n} gewijzigde bestanden"),
    ("{n} new", "{n} nieuw"),
    ("{n} changed", "{n} gewijzigd"),
    ("{n} removed", "{n} verwijderd"),
    ("{name}, contains changes", "{name}, bevat wijzigingen"),
    ("Select opened file", "Selecteer geopend bestand"),
    ("Expand selected", "Selectie uitklappen"),
    ("Collapse all", "Alles inklappen"),
    ("Default package", "Standaardpackage"),
    ("Project root", "Projectmap"),
    ("No files found", "Geen bestanden gevonden"),
    ("No test files found", "Geen testbestanden gevonden"),
    ("No changed files found", "Geen gewijzigde bestanden gevonden"),
    ("The opened file is not in the project tree", "Het geopende bestand staat niet in de projectboom"),
    ("Settings", "Instellingen"),
    ("{files} files · {decls} declarations · indexed in {secs} s", "{files} bestanden · {decls} declaraties · geïndexeerd in {secs} s"),
    ("indexing…", "indexeren…"),
    ("indexing failed: {e}", "indexeren mislukt: {e}"),
    ("still indexing…", "nog aan het indexeren…"),
    ("{name} is not in the project index", "{name} zit niet in de projectindex"),
    ("no symbol under the cursor", "geen symbool onder de cursor"),
    ("‘{name}’ comes from outside the code (library / JDK)", "‘{name}’ komt van buiten de code (bibliotheek / JDK)"),
    ("‘{name}’ not found", "‘{name}’ niet gevonden"),
    ("local · line {line}", "lokaal · regel {line}"),
    ("Definitions of ‘{name}’ (ambiguous)", "Definities van ‘{name}’ (ambigu)"),
    ("‘{name}’ is not a declaration from the index", "‘{name}’ is geen declaratie uit de index"),
    ("no implementations of ‘{name}’", "geen implementaties van ‘{name}’"),
    ("Implementations of ‘{name}’ — {n}", "Implementaties van ‘{name}’ — {n}"),
    ("Usages of ‘{name}’ — searching…", "Usages van ‘{name}’ — zoeken…"),
    ("Usages of ‘{name}’ — {n}", "Usages van ‘{name}’ — {n}"),
    ("cannot read {path}: {e}", "kan {path} niet lezen: {e}"),
    ("No results yet — {implementations} implementations, {usages} usages", "Nog geen resultaten — {implementations} implementaties, {usages} usages"),
    // Toolbar, sidebar and tree
    ("Sidebar", "Zijbalk"),
    ("Back", "Terug"),
    ("Forward", "Vooruit"),
    ("Bottom panel", "Onderpaneel"),
    ("Hide", "Verbergen"),
    ("Hide parent folder", "Bovenliggende map verbergen"),
    ("Copy Path/Reference", "Kopieer pad/referentie"),
    ("Copy absolute path", "Kopieer absoluut pad"),
    ("Absolute Path", "Absoluut pad"),
    ("File Name", "Bestandsnaam"),
    ("Open in Finder", "Open in Finder"),
    ("Delete file?", "Bestand verwijderen?"),
    ("Permanently delete this file from disk?\n\n{path}", "Dit bestand definitief van schijf verwijderen?\n\n{path}"),
    ("Revert", "Terugzetten"),
    ("Revert file?", "Bestand terugzetten?"),
    ("Restore the last committed version in both the working tree and the Git index.", "Zet de laatst gecommitte versie terug in zowel de working tree als de Git-index."),
    ("Restore the version from the comparison base with {branch} in both the working tree and the Git index. This may stage a change against HEAD.", "Zet de versie uit de gemeenschappelijke basis met {branch} terug in zowel de working tree als de Git-index. Hierdoor kan een wijziging tegenover HEAD gestaged worden."),
    ("Staged and unstaged changes to these paths will be discarded. Files that did not exist in that version will be deleted.", "Gestagede en niet-gestagede wijzigingen aan deze paden gaan verloren. Bestanden die in die versie niet bestonden, worden verwijderd."),
    ("The file's parent folder has changed. Refresh and try again.", "De bovenliggende map van het bestand is gewijzigd. Vernieuw en probeer opnieuw."),
    ("Only files can be deleted here.", "Hier kunnen alleen bestanden worden verwijderd."),
    ("This is not a file in the worktree.", "Dit is geen bestand in de worktree."),
    ("Unversioned files cannot be reverted.", "Niet-geversioneerde bestanden kunnen niet worden teruggezet."),
    ("This change is no longer in the list. Refresh and try again.", "Deze wijziging staat niet meer in de lijst. Vernieuw en probeer opnieuw."),
    ("Cannot revert a directory or submodule as a file.", "Een map of submodule kan niet als bestand worden teruggezet."),
    ("Cannot overwrite unversioned file {path}.", "Kan niet-geversioneerd bestand {path} niet overschrijven."),
    ("File deleted", "Bestand verwijderd"),
    ("File reverted", "Bestand teruggezet"),
    ("File action failed: {error}", "Bestandsactie mislukt: {error}"),
    ("Ungrouped", "Zonder groep"),
    ("Section options", "Sectieopties"),
    ("Organize sidebar…", "Zijbalk organiseren…"),
    ("Sort repositories by", "Sorteer repositories op"),
    ("Manual order", "Handmatige volgorde"),
    ("Alphabetical", "Alfabetisch"),
    ("Last updated", "Laatst bijgewerkt"),
    ("Use a path from the project folder, for example **/build.", "Gebruik een pad vanaf de projectmap, bijvoorbeeld **/build."),
    ("Invalid pattern. Use for example **/build or modules/*/cache.", "Ongeldig patroon. Gebruik bijvoorbeeld **/build of modules/*/cache."),
    // Tabs and the bottom panel
    ("Close", "Sluiten"),
    ("Close other tabs", "Andere tabs sluiten"),
    ("Close all tabs", "Alle tabs sluiten"),
    ("Close tabs to the left", "Tabs links sluiten"),
    ("Close tabs to the right", "Tabs rechts sluiten"),
    ("Results", "Resultaten"),
    ("No tabs open. Open one via ▾.", "Geen tabbladen open. Open er een via ▾."),
    ("Open tab", "Tabblad openen"),
    // Review notes
    ("Comment on selection…", "Opmerking bij selectie…"),
    ("Comment on lines {lines}…", "Opmerking bij regels {lines}…"),
    ("Comment on line {line}…", "Opmerking bij regel {line}…"),
    ("open a file first", "open eerst een bestand"),
    ("Comment for the agent…", "Opmerking voor de agent…"),
    ("Comment", "Opmerking"),
    ("{key} is not in the index (anymore)", "{key} staat niet (meer) in de index"),
    ("{save} saves, esc cancels", "{save} bewaart, esc annuleert"),
    ("Cancel", "Annuleer"),
    ("Save", "Bewaar"),
    ("Edit", "Bewerk"),
    ("Delete", "Verwijder"),
    ("Another comment", "Nog een opmerking"),
    ("{notes} copied as Markdown", "{notes} gekopieerd als Markdown"),
    ("Sending {notes} to ‘{thread}’…", "{notes} naar ‘{thread}’ sturen…"),
    ("Sent {notes} to ‘{thread}’", "{notes} naar ‘{thread}’ gestuurd"),
    ("sending failed: {e}", "versturen mislukt: {e}"),
    ("Sent once", "1 keer verstuurd"),
    ("Sent {n} times", "{n} keer verstuurd"),
    ("{t} of {total} selected", "{t} van {total} geselecteerd"),
    ("selection", "selectie"),
    ("all", "alles"),
    ("Copy {scope} as Markdown", "Kopieer {scope} als Markdown"),
    ("Clear the history", "Wis de geschiedenis"),
    ("Clear {scope}", "Wis {scope}"),
    ("Send {scope} to an agent in T3", "Stuur {scope} naar een agent in T3"),
    ("Send {notes} to…", "Stuur {notes} naar…"),
    ("updating…", "bijwerken…"),
    ("Fetching threads…", "Threads ophalen…"),
    ("No open threads in T3 for your projects.", "Geen open threads in T3 voor je projecten."),
    ("No comments yet. Select code and click Comment, or press {key}.", "Nog geen opmerkingen. Selecteer code en klik op Opmerking, of druk {key}."),
    ("Nothing sent yet.", "Nog niets verstuurd."),
    ("1 comment", "1 opmerking"),
    ("{n} comments", "{n} opmerkingen"),
    ("{location} (old)", "{location} (oud)"),
    ("select text or lines in the diff", "selecteer tekst of regels in de diff"),
    ("Code review from Kit, {count}. Paths are relative to `{root}`.", "Code review vanuit Kit, {count}. Paden zijn relatief aan `{root}`."),
    (" (lines from before the change, as in `HEAD`)", " (regels van vóór de wijziging, zoals in `HEAD`)"),
    ("Selection", "Selectie"),
    ("just now", "net"),
    ("{n} h", "{n} u"),
    // T3
    ("t3 got stuck", "t3 liep vast"),
    ("unexpected output from t3: {e}", "onverwachte uitvoer van t3: {e}"),
    ("t3 not found: is T3 Code installed?", "t3 niet gevonden: is T3 Code geïnstalleerd?"),
    ("cannot start t3: {e}", "kan t3 niet starten: {e}"),
    ("cannot write to t3: {e}", "kan niet naar t3 schrijven: {e}"),
    ("t3 failed: {e}", "t3 faalde: {e}"),
    ("t3 failed ({status})", "t3 faalde ({status})"),
    // Version control
    ("Modified", "Gewijzigd"),
    ("New", "Nieuw"),
    ("Deleted", "Verwijderd"),
    ("Renamed", "Hernoemd"),
    ("Unversioned", "Niet-geversioneerd"),
    ("Conflict", "Conflict"),
    ("An untracked folder: git shows the files in it once they are tracked.", "Een niet-gevolgde map: git toont de bestanden erin pas als ze gevolgd worden."),
    ("The diff is too large to show ({mb} MB)", "De diff is te groot om te tonen ({mb} MB)"),
    ("No changes against HEAD anymore", "Geen wijzigingen meer t.o.v. HEAD"),
    ("Binary file", "Binair bestand"),
    ("No change in content (only permissions or whitespace)", "Geen inhoudelijke wijziging (alleen rechten of witruimte)"),
    ("Cannot read the diff: {e}", "Kan de diff niet lezen: {e}"),
    ("Loading…", "Laden…"),
    ("No repository", "Geen repository"),
    ("Repository (changed files, all worktrees together)", "Repository (gewijzigde bestanden, alle worktrees samen)"),
    ("{label}  (main folder)", "{label}  (hoofdmap)"),
    ("No git repositories in this project.", "Geen git-repositories in dit project."),
    ("Nothing to commit", "Niets te committen"),
    ("No changes since {branch}", "Geen wijzigingen sinds {branch}"),
    ("No changes since {branch} anymore", "Geen wijzigingen meer sinds {branch}"),
    ("Since {branch}", "Sinds {branch}"),
    ("Since {branch} (default branch)", "Sinds {branch} (standaardbranch)"),
    ("Since branch", "Sinds branch"),
    ("Uncommitted changes", "Niet-gecommitte wijzigingen"),
    ("the default branch", "de standaardbranch"),
    ("Compare with: what is not committed, or everything this branch changed since it left another one, as in a pull request", "Vergelijk met: wat niet gecommit is, of alles wat deze branch veranderde sinds hij van een andere vertrok, zoals in een pull request"),
    ("This repository has no main or master branch.", "Deze repository heeft geen main- of master-branch."),
    ("This repository has no branch {branch}.", "Deze repository heeft geen branch {branch}."),
    ("This branch has no history in common with {branch}.", "Deze branch heeft geen gemeenschappelijke geschiedenis met {branch}."),
    ("Other", "Overig"),
    ("{n} test file hidden", "{n} testbestand verborgen"),
    ("{n} test files hidden", "{n} testbestanden verborgen"),
    ("show", "tonen"),
    ("{n} file", "{n} bestand"),
    ("{n} files", "{n} bestanden"),
    ("Refresh", "Vernieuwen"),
    ("Hide test code", "Testcode verbergen"),
    ("Show test code", "Testcode tonen"),
    ("… and {n} more files", "… en nog {n} bestanden"),
    ("Change: {name}", "Wijziging: {name}"),
    ("Open this file in the code view ({click} on a symbol goes to its definition, elsewhere on a line to that line)", "Open dit bestand in de codeview ({click} op een symbool gaat naar de definitie, elders op een regel naar die regel)"),
    ("Invalid regex: {regex}", "Ongeldige regex: {regex}"),
    ("Empty pattern", "Leeg patroon"),
    ("Invalid pattern: {pattern}", "Ongeldig patroon: {pattern}"),
    // Settings
    ("Version control", "Versiebeheer"),
    ("Appearance", "Weergave"),
    ("Projects", "Projecten"),
    ("Shortcuts", "Sneltoetsen"),
    ("System", "Systeem"),
    ("Light", "Licht"),
    ("Dark", "Donker"),
    ("Theme, colors, background, fonts and language", "Thema, kleuren, achtergrond, lettertypes en taal"),
    ("Style", "Stijl"),
    ("Color mode", "Kleurmodus"),
    ("Light or dark, or follow your system setting", "Licht of donker, of volg je systeeminstelling"),
    ("Fonts", "Lettertypes"),
    ("Interface font", "Lettertype interface"),
    ("Everything outside the code", "Alles buiten de code"),
    ("Code font", "Lettertype code"),
    ("Code, diffs and file paths", "Code, diffs en bestandspaden"),
    ("Default", "Standaard"),
    ("Monospace", "Monospace"),
    ("Other fonts", "Andere lettertypes"),
    ("Language", "Taal"),
    ("The language of Kit's labels and messages", "De taal van Kits labels en meldingen"),
    ("Restore defaults", "Standaard herstellen"),
    ("Use ⌘, ⌃ or ⌥ in your combination.", "Gebruik ⌘, ⌃ of ⌥ in je combinatie."),
    ("Use Ctrl or Alt in your combination.", "Gebruik Ctrl of Alt in je combinatie."),
    ("This combination is already in use.", "Deze combinatie is al in gebruik."),
    ("Press a combination…", "Druk een combinatie…"),
    ("Esc to cancel", "Esc om te annuleren"),
    ("Click to change the combination", "Klik om de combinatie te wijzigen"),
    ("Navigate, search and switch tabs", "Navigeren, zoeken en wisselen tussen tabs"),
    ("Choose image", "Kies afbeelding"),
    ("Image not loaded: {e}", "Afbeelding niet geladen: {e}"),
    ("Import", "Importeer"),
    ("Imported: {names}", "Geïmporteerd: {names}"),
    ("Not imported: {names}", "Niet geïmporteerd: {names}"),
    ("Themes", "Thema's"),
    ("Switch to dark mode", "Schakel naar donkere modus"),
    ("Switch to light mode", "Schakel naar lichte modus"),
    ("Dark themes can be customized while dark mode is on", "Donkere thema's pas je aan terwijl de donkere modus aan staat"),
    ("Light themes can be customized while light mode is on", "Lichte thema's pas je aan terwijl de lichte modus aan staat"),
    ("Reset", "Herstel"),
    ("Remove image", "Verwijder afbeelding"),
    ("Other…", "Andere…"),
    ("Choose image…", "Kies afbeelding…"),
    ("Customize", "Aanpassen"),
    ("Only for {name}", "Alleen voor {name}"),
    ("Code background", "Code-achtergrond"),
    ("Color behind the code", "Kleur achter de code"),
    ("Accent color", "Accentkleur"),
    ("Selection, cursor, links and buttons", "Selectie, cursor, links en knoppen"),
    ("Background image", "Achtergrondafbeelding"),
    ("Dimmed behind the code, blurred behind the sidebar", "Achter de code gedimd, achter de zijbalk vervaagd"),
    ("Visible behind code", "Zichtbaar achter code"),
    ("Keep it low so the code stays readable", "Laag houden zodat de code leesbaar blijft"),
    ("Visible behind sidebar", "Zichtbaar achter zijbalk"),
    ("Open folder", "Open map"),
    ("Import…", "Importeer…"),
    ("Theme files", "Themabestanden"),
    ("Import theme", "Thema importeren"),
    ("GPUI Kit or Zed theme (.json); Kit puts it in your themes folder", "GPUI Kit- of Zed-thema (.json); Kit zet het in je themamap"),
    ("Not loaded: {e}", "Niet geladen: {e}"),
    ("no home folder", "geen home-map"),
    ("no file name", "geen bestandsnaam"),
    ("contains no themes", "bevat geen themes"),
    ("Group name", "Groepsnaam"),
    ("Add", "Voeg toe"),
    ("Name, e.g. Marcando", "Naam, bv. Marcando"),
    ("Groups in the sidebar", "Groepen in de zijbalk"),
    ("New group", "Nieuwe groep"),
    ("Group {n}", "Groep {n}"),
    ("Ungroup", "Groep opheffen"),
    ("No group", "Geen groep"),
    ("Remove from workspace", "Verwijder uit workspace"),
    ("Folders with repos, and workspaces that index repos together", "Mappen met repos, en workspaces die repos samen indexeren"),
    ("Hidden folders", "Verborgen mappen"),
    ("Hide folders in the project tree. **/build hides every folder named build.", "Verberg mappen in de projectboom. **/build verbergt elke map met de naam build."),
    ("Folder", "Map"),
    ("Pattern", "Patroon"),
    ("Remove rule", "Regel verwijderen"),
    ("Add pattern", "Patroon toevoegen"),
    ("Project folders", "Projectmappen"),
    ("Pick a repository or a folder of repositories", "Kies een repository of een map met repositories"),
    ("Could not choose a folder: {error}", "Map kiezen mislukt: {error}"),
    ("Open all", "Open alles"),
    ("All repos in this folder as one workspace", "Alle repos in deze map als één workspace"),
    ("Remove from the list (the folder itself stays)", "Verwijder uit de lijst (de map zelf blijft)"),
    ("Add folder…", "Map toevoegen…"),
    ("Repos indexed together: navigation works across repos", "Repos die samen geïndexeerd worden: navigatie werkt over repos heen"),
    ("Open on startup", "Open bij opstarten"),
    ("Remove workspace", "Verwijder workspace"),
    ("New workspace", "Nieuwe workspace"),
    ("Other folders", "Andere mappen"),
    ("Add a project folder first; its repos then show up here.", "Voeg eerst een projectmap toe; hier verschijnen dan de repos erin."),
    ("None", "Geen"),
    ("All", "Alles"),
    ("Give each group its own name.", "Geef elke groep een eigen naam."),
    ("The workspace was changed elsewhere. Cancel and open the editor again.", "De workspace is elders gewijzigd. Annuleer en open de editor opnieuw."),
    ("{count} repo chosen", "{count} repo gekozen"),
    ("{count} repos chosen", "{count} repos gekozen"),
    ("Name, e.g. Controllers", "Naam, bv. Controllers"),
    ("Give the group a name", "Geef de groep een naam"),
    ("How the list of changes is grouped", "Hoe de lijst met wijzigingen is ingedeeld"),
    ("Test code", "Testcode"),
    ("What matches here is hidden in the list behind the test button. One pattern per line.", "Wat hier past, staat in de lijst verborgen achter de testknop. Eén patroon per regel."),
    ("Groups", "Groepen"),
    (
        "A file goes to the first group with a rule that matches; the rest to Other. One rule per line. A pattern without / matches the file name (*Controller.kt), one with / the path in the repo (knowledge-base/graphql/schema.graphql, **/db/migration/**). With \"contains\" the file's text must match a regex as well: **/*.kt contains @GraphType.",
        "Een bestand komt in de eerste groep met een regel die past; de rest onder Overig. Eén regel per lijn. Een patroon zonder / past op de bestandsnaam (*Controller.kt), met / op het pad in de repo (knowledge-base/graphql/schema.graphql, **/db/migration/**). Met \"contains\" moet ook de inhoud op een regex passen: **/*.kt contains @GraphType.",
    ),
    ("Higher: takes precedence", "Hoger: gaat voor"),
    ("Lower", "Lager"),
    ("Delete group", "Groep verwijderen"),
    ("Add group", "Groep toevoegen"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_text_has_a_dutch_entry_and_every_entry_is_used() {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let call = regex::Regex::new(r#"(?:\bt|\bn|\btf!)\(\s*"((?:[^"\\]|\\.)*)""#).unwrap();
        let mut used = std::collections::BTreeSet::new();
        let mut stack = vec![src];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                } else if path.extension().is_some_and(|e| e == "rs") && !path.ends_with("i18n.rs") {
                    let text = std::fs::read_to_string(&path).unwrap();
                    for c in call.captures_iter(&text) {
                        used.insert(c[1].replace("\\\"", "\"").replace("\\n", "\n").replace("\\\\", "\\"));
                    }
                }
            }
        }
        let missing: Vec<_> = used.iter().filter(|k| !NL_MAP.contains_key(k.as_str())).collect();
        assert!(missing.is_empty(), "no Dutch for: {missing:#?}");
        let unused: Vec<_> = NL.iter().map(|(k, _)| *k).filter(|k| !used.contains(*k)).collect();
        assert!(unused.is_empty(), "Dutch for text no longer used: {unused:#?}");
        assert_eq!(NL_MAP.len(), NL.len(), "a key twice");
    }

    #[test]
    fn placeholders_are_filled_in_either_language() {
        assert_eq!(fill("{n} files · {n}", &[("n", &3)]), "3 files · 3");
        for (en, nl) in NL {
            let names = |s: &str| regex::Regex::new(r"\{(\w+)\}").unwrap().captures_iter(s).map(|c| c[1].to_string()).collect::<std::collections::BTreeSet<_>>();
            assert_eq!(names(en), names(nl), "same placeholders in {en:?}");
        }
    }
}
