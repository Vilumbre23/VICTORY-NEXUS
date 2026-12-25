# VICTORY-NEXUS

**Laboratorio de rendimiento gráfico, compatibilidad y estabilidad en Windows x64.**

Research fork · Direct3D 12 · Rust · GPU scheduling · Asset streaming · GPL-3.0-or-later

VICTORY-NEXUS estudia la ejecución de cargas gráficas interactivas complejas en hardware de escritorio. El objetivo es mejorar los FPS renderizados, minimizar los congelamientos y conservar la fidelidad visual, sin sustituir trabajo gráfico necesario por atajos.

Este es un fork independiente de código libre, no un producto oficial ni una nueva implementación desde cero. Se conservan los créditos, licencias e historial de sus proyectos de origen. El repositorio no necesita ni distribuye ejecutables del título evaluado, recursos del juego, partidas, credenciales ni cachés de los usuarios.

## Estado del proyecto

| Referencia | Estado |
|---|---|
| Base de compatibilidad | 0.9.2 |
| Candidata técnica | [`1cfdce8`](https://github.com/Vilumbre23/VICTORY-NEXUS/commit/1cfdce8eb64ab577fd12169b86d0feb7df68c230) |
| Rama de pruebas | [`nexus-playtest`](https://github.com/Vilumbre23/VICTORY-NEXUS/tree/nexus-playtest) |
| Reparaciones integradas | 6 módulos; 17 pruebas de regresión añadidas |
| Validación | Compilación y lanzamiento Windows verificados; señal de regresión en congelamientos largos. A/B controlada pendiente |

La rama `main` presenta la documentación del proyecto y la misma base técnica de la candidata. La rama de pruebas mantiene la revisión fija para que las mediciones sean reproducibles.

## Equipo de referencia

| Componente | Configuración |
|---|---|
| CPU | Intel Core i7-14700 |
| GPU | NVIDIA GeForce RTX 3060, 12 GB |
| RAM | 24 GB DDR4, 2666 MT/s, XMP desactivado |
| Sistema | Windows 11 Pro, x64 |
| API | Direct3D 12 |
| Salida de la prueba | 1920 × 1080 |
| Render interno observado | 1280 × 720, escalado DLSS Calidad |
| Generación de cuadros | 4× en las sesiones base; medir sin FG para comparar FPS reales |

Los resultados actuales son de una sola máquina. No representan una garantía de rendimiento en otros equipos.

## Resultados de referencia

Carga de mundo 3D con streaming, denominada **Nexus-W1** en los informes. Mediciones de dos sesiones de la base 0.9.2, antes de las reparaciones candidatas:

| Métrica | Sesión A | Sesión B |
|---|---:|---:|
| FPS base, mediana de ventanas con ≥ 5.000 draws/frame | 22,7 | 21,8 |
| Intervalos ≥ 100 ms | 25 | 54 |
| Peor intervalo de cuadro | 2.856,2 ms | 1.885,2 ms |
| Memoria física disponible mínima | 663 MiB | 541 MiB |
| VRAM máxima observada | 7.256 MiB | 7.758 MiB |

Las rutas y duración de las sesiones no fueron idénticas. Estos datos documentan las causas a investigar, no una comparación A/B controlada. Una prueba exploratoria de la candidata registró 7 intervalos ≥500 ms en 12,79 min desde la entrada al mundo, frente a 2 en 21,30 min de la sesión B. No se considera una mejora validada; consultar el [análisis](BENCHMARKS.md#resultados-de-la-revisión-candidata).

**Meta inicial:** 30 FPS base sostenidos a 1080p, con tiempos de cuadro cercanos a 33,33 ms y menos eventos de 100 ms. **Meta ampliada:** 60 FPS base (16,67 ms) donde el hardware y la complejidad de la escena lo permitan. No confundir cuadros generados con cuadros renderizados.

## Áreas de investigación

| Subsistema | Trabajo |
|---|---|
| Streaming | Equidad entre colas de lectura, reutilización de buffers y reducción de retenciones |
| Memoria | Recuperación segura bajo presión, seguimiento de RAM y VRAM |
| Texturas | Contabilidad correcta de cargas terminadas o canceladas |
| GPU y sincronización | Tiempos de espera, profundidad de colas, diagnóstico de bloqueos |
| Renderizado | Disponibilidad de estados de pipeline y validación de descriptores |
| Presentación | Cadencia estable y medición separada de FG |

No se considera una mejora si introduce objetos ausentes, texturas incorrectas, problemas de iluminación o pérdida de datos.

## Documentación

- [Metodología, perfiles de hardware y resultados](BENCHMARKS.md)
- [Registro de cambios de NEXUS](NEXUS-CHANGELOG.md)
- [Hoja de ruta y criterios de aceptación](ROADMAP.md)
- [Manual técnico original y créditos](UPSTREAM-README.md)
- [Guía de contribución](CONTRIBUTING.md)
- [Historial técnico de la base](CHANGELOG.md)
- [Licencia GPL-3.0-or-later](LICENSE)

## Compilación y validación

El código requiere Windows x64, una CPU compatible con x86-64-v3, el toolchain de Rust fijado en `rust-toolchain.toml`, MSVC/Windows SDK, DXC y las dependencias del frontend. Los requisitos de la capa y de las GPU se detallan en el manual técnico original.

Compilar siempre el motor y el launcher desde la misma revisión. Mantener las rutas y datos de una instalación existente; no vaciar las cachés para ocultar un problema de rendimiento. Verificar el identificador de compilación y respaldar los ejecutables anteriores antes de sustituirlos.

No hay binarios NEXUS validados publicados para esta candidata. Los informes deben indicar el commit ejecutado, el hardware, el perfil de imagen y si la generación de cuadros estaba activada.

## Licencia y atribución

Este trabajo deriva de proyectos GPL-3.0-or-later. Se conserva la documentación original completa en [UPSTREAM-README.md](UPSTREAM-README.md), junto con las licencias y avisos de copyright del código fuente y el historial de cambios. Las modificaciones propias se identifican en el [registro de cambios](NEXUS-CHANGELOG.md). No hay afiliación con fabricantes de hardware, desarrolladores ni distribuidores de los títulos estudiados.
