# Registro de cambios de VICTORY-NEXUS

## Candidata NEXUS 0.9.2 — 2026-12-24

Código: [1cfdce8](https://github.com/Vilumbre23/VICTORY-NEXUS/commit/1cfdce8eb64ab577fd12169b86d0feb7df68c230). Base original 0.9.2 (`91e3fde53d937761497c1f7ceec9d54c5f6acbbf`).

Integración selectiva del trabajo de [ClemEsBot1 y colaboradores](https://git.gtahub.st/ClemEsBot1), revisión `0819258aeb3725b8c3b904a0566139cb2cf5229d`. Se preservan avisos de autoría y la licencia de los archivos.

| Archivo | Cambio |
|---|---|
| `crates/larp-hle/src/modules/dstorage.rs` | Equidad de colas de lectura; preservación de relojes de llegada y comprobación conservadora de escrituras pendientes. |
| `crates/larp-hle/src/modules/dstorage/scratch.rs` | Reutilización de buffers de descompresión con tope de retención. |
| `crates/larp-gpu/src/pager.rs` | Recuperación acotada de bloques de streaming devueltos, evitando memoria con escrituras pendientes. |
| `crates/larp-gpu/src/staging.rs` | Retiro de arena de subida cuando está inactiva, sin operaciones pendientes y bajo presión de memoria; alternativa de asignación exacta. |
| `crates/larp-gpu/src/texevents.rs` | Contabilización de presión de texturas por evento, incluida cancelación y descarte. |
| `crates/larp-gpu/src/host/cardwait.rs` | Diagnóstico de listas vacías agrupadas; no modifica el orden de fences. |

17 pruebas de regresión añadidas. El árbol publicado fue comprobado; estas pruebas no se han ejecutado en Windows. El launcher y las fuentes de shaders son idénticos a la base 0.9.2. La compilación y el lanzamiento en Windows se verificaron posteriormente. La prueba exploratoria mostró mayor frecuencia de congelamientos largos; la revisión sigue siendo experimental y no es una mejora validada. Véase [resultados](BENCHMARKS.md#resultados-de-la-revisión-candidata).

Las revisiones anteriores se mantienen en el historial Git. El [changelog original](CHANGELOG.md) se conserva íntegro.
