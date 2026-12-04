# Beslissingen

## 2026-12-04 — UI-stack: GPUI + GPUI Kit

Gekozen na de alternatievenmatrix ([ui-alternatives.md](ui-alternatives.md)) en twee onafhankelijke reviews (Claude + Astra).
Terugvaloptie: SwiftUI + AppKit. Vangnet: de eigen index als LSP in Zed.

## 2026-12-04 — Prioriteit: overzicht en navigatie, niet diffs

Diffs bekijkt het team in Claude Code, Codex en T3. Kit is er om **de hele codebase te lezen en snel te navigeren**, zoals in IntelliJ:

| Must-have (v1) | Shortcut (IntelliJ-preset, configureerbaar) |
|---|---|
| Go to Class | ⌘O (ook ⌘N in de klassieke keymap) |
| Go to File | ⌘⇧O / ⌘⇧N |
| Go to Symbol | ⌥⌘O |
| Go to Definition / ⌘-klik | ⌘B, ⌘-klik |
| Implementaties van een class/interface/methode | ⌥⌘B |
| Find Usages | ⌥F7 |
| Type-hiërarchie | ⌃H |
| File structure | ⌘F12 |
| Terug / vooruit | ⌘[ / ⌘] |
| Recente bestanden | ⌘E |
| Search everywhere | ⇧⇧ |

Diff-viewer: geschrapt uit v1. Git beperkt zich tot het wisselen van worktree/branch en het tonen van gewijzigde bestanden in de boom.

## 2026-12-04 — Kotlin-grammar: fwcd-lijn (`tree-sitter-kotlin-sg`)

Gemeten op 8.213 echte `.kt`-bestanden: de fwcd-lijn faalt op **0,18 %** van de bestanden, `tree-sitter-kotlin-ng` op 0,89 %. Zed gebruikt ook de fwcd-lijn.
Let op: beide crates exporteren hetzelfde C-symbool `tree_sitter_kotlin`, dus ze kunnen niet samen in één binary.

## 2026-12-04 — Eén worktree per index

Linked git-worktrees (een `.git`-*bestand*) worden nooit in de index van een andere checkout gemengd. Anders verschijnt elke class dubbel en springt navigatie naar de verkeerde checkout. Wisselen van worktree = wisselen van index (gedeelde parse-cache op content-hash komt later).

## 2026-12-04 — Naam: Kit

**Kit**, te lezen als **K**otlin · **i**ndex · **T**ypeScript, met een knipoog naar de pratende auto uit de jaren 80.
Logo: een K opgebouwd uit horizontale lichtsegmenten (coderegels / LED's) in de Kotlin-gradient (paars → magenta → oranje), een rode scanner-lightbar en een synthwave-raster (`assets/logo.svg`, woordmerk `assets/wordmark.svg`).
Bewust níet gebruikt: de naam KITT, de auto, het Knight Rider-lettertype of -logo, en het Kotlin-logo zelf (alleen de kleuren).
Bekend nadeel: verwarring met de UI-library "GPUI Kit".
Verworpen concepten: `assets/concepts/`. Werknaam "Valk": `assets/archive/`.
