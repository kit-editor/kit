# Klikset 01 — nulmeting (2026-12-04)

`target/release/kit-probe ~/projects/marcando-platform klikset bench/klikset-marcando.txt`

44 klikken met ground truth uit code lezen + grep (nog niet in IntelliJ nagekeken: kolom `ij`).
OK = 1, KIEZER/DEELS = ½ (juist doel tussen andere kandidaten), FOUT/MIS = 0.

| Groep | Score | Mix |
|---|---|---|
| Kotlin | 16 / 20 | OK 15 · KIEZER 2 · FOUT 1 · MIS 2 |
| Java / Kotlin→Java | 8 / 11 | OK 7 · KIEZER 2 · FOUT 2 |
| Vue | 1,5 / 7 | OK 1 · KIEZER 1 · MIS 5 |
| TypeScript | 1 / 2 | OK 1 · FOUT 1 |
| Implementaties | 4 / 4 | OK 4 |
| **Totaal** | **30,5 / 44 (69%)** | 0,2–1,7 ms per klik |

## Gaten, gerangschikt op winst

1. **tsconfig `paths`** (`#platform/*`, `@/*` per tsconfig) — v01, v03, v04 en indirect v02: Kit kent alleen een hardgecodeerde `@/`.
2. **Vue-templates** — v05, v06: de template wordt weggemaskeerd; componenten en handlers in de template resolven niet.
3. **Fout geraden doel bij onbekende ontvanger** — j10: ontvanger is een Groovy-klasse (niet geïndexeerd), Kit valt terug op een globale naam en springt naar een willekeurige `component`. Moet `External` worden.
4. **Kotlin-property → Java-getter** — j07: `x.parentArticle` → `getParentArticle()`.
5. **Member-extensies en extensie-properties** — k17 (`private fun LineItem.x()` in de klasse), k16 (`val IndexProductBase.allCategoryIds`).
6. **TS-scope** — t01: een klasseveld staat niet in de lexicale scope; de aanroep zonder `this.` hoort bij de import.
7. **Named argument → parameter** — k12: Kit landt op de functie, een regel boven de parameter.
8. **Overloads** (k05, j08, j09) en **generics in lambda's** (k10) geven nu een kiezer i.p.v. een sprong.
