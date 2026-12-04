# Spike 01 — JVM-loze index (`valk-index`)

*4 december 2026. Corpus: een lokale multi-repo-map met Kotlin/Spring, Java, Vue 3 en TypeScript. Release-build, Apple Silicon.*

## Wat er gebouwd is

- `crates/valk-index`: walk (`ignore`, parallel) → tree-sitter parse + extractie (rayon) → declaraties, imports, supertypes, woordindex → resolver.
- `crates/valk-probe`: CLI om te meten (`stats`, `class`, `file`, `symbol`, `impls`, `def`, `usages`, `bench-def`), plus een REPL voor warme queries.
- `crates/kotlin-grammar-check`: vergelijkt de twee Kotlin-grammars (aparte binary vanwege de symboolclash).

## Resultaten

| | |
|---|---|
| Bestanden / regels | 9.895 bestanden, ~1,1 M regels (5.484 Kotlin, 1.264 Java, 1.899 TS, 1.248 Vue) |
| Koude index | **0,46 s** (walk 90 ms, parse 291 ms, link 74 ms) |
| Declaraties | 127k |
| Geheugen | piek 228 MB RSS tijdens parallel parsen (12,8k bestanden), index zelf ~48 MB |
| Parsefouten | Kotlin 0,18 %, TS 0,21 %, Vue 0,32 %, Java 0 % van de bestanden |
| Go to Class (fuzzy) | ~1 ms |
| Implementaties | ~17 µs |
| Find usages (interface, 195 hits) | ~17 ms |
| Go to definition | ~0,11 ms per klik |

### Resultaat van go-to-definition (7.342 willekeurige identifiers)

| Uitkomst | Aandeel | Betekenis |
|---|---:|---|
| exact: declaratie | 28 % | direct springen (import / zelfde package / scope / type van ontvanger) |
| exact: local | 21 % | parameter of lokale variabele |
| extern | 34 % | JDK / stdlib / Spring / npm: niet in de index |
| ambigu | 12 % | meerdere kandidaten: keuzelijst |
| waarschijnlijk | 2 % | één kandidaat via wildcard of naam |
| niet gevonden | 2 % | meestal library-API's met een naam die ook in de eigen code voorkomt |

**Belangrijk:** dit meet *dekking*, niet *juistheid*. Een "exact" kan nog fout zijn. Volgende stap: een klikset van ~100 echte klikken met IntelliJ als referentie.

## Wat de resolver al kan

- Imports (incl. `as`-alias), zelfde package, wildcard-imports, geneste types, typealiassen
- `receiver.member` via het gedeclareerde type van parameters, properties, constructor-properties, `val x = Foo()`, `val x = repo.find()` (returntype), `this`
- Members via supertypes en companion objects
- Extension functions (zichtbaar via import / package / wildcard)
- Kotlin named arguments → property van de geconstrueerde class
- `it` → de lambda; parameters/locals → hun declaratie
- TS/Vue: imports via relatieve paden en `@/`-alias naar het bronbestand, `.vue` default-imports → component
- Implementaties: transitief, plus overrides van methodes
- Find usages: woordindex → alleen kandidaatbestanden parsen → elke treffer resolven → *zeker / waarschijnlijk / mogelijk*, plus Vue-templatetags (ook in kebab-case)

## Bekende gaten

- Getters/setters ↔ Kotlin-properties (Java-interop)
- Generics (`List<Order>` → `Order`), scope-functies (`apply`/`with` veranderen `this`), smart casts
- Overload-resolutie (alle overloads worden kandidaten)
- Vue-templateexpressies (props, emits) worden nog niet geresolved
- Library-bronnen (JDK/Spring) tonen we niet: "extern"
