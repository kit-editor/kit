<p align="center"><img src="assets/logo.png" width="160" alt="Valk logo"></p>

# Valk

**Een snelle, native code-browser om agent-werk te lezen, te navigeren en te reviewen.** Voor Kotlin/Java, TypeScript/Vue en HTML/CSS, zonder JVM en zonder Electron.

> Status: onderzoeksfase. Zie [docs/research.md](docs/research.md).

## Waarom

AI-agents (Claude Code, Codex, T3 Code) schrijven steeds meer van onze code. Wat we nog nodig hebben is een snelle manier om die code te *lezen*: doorklikken zoals in IntelliJ, diffs bekijken over worktrees heen en opmerkingen terugsturen naar de agent. IntelliJ is daarvoor te zwaar (2–4 GB). Zed is snel, maar zijn Kotlin-ondersteuning draait weer op een JVM-language server.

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
12. Diff-viewer

## Voorgestelde stack

Rust · GPUI + GPUI Kit · tree-sitter + eigen resolver · optionele SCIP-index (CI) · tsgo voor TS · nucleo / ripgrep-libs · git CLI/gix · imara-diff · lokale MCP-server voor agents.
