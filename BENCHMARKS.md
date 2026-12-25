# NEXUS / Estudio de rendimiento

## 1. Banco de pruebas

- CPU: Intel Core i7-14700; GPU: RTX 3060 12 GB; RAM: 24 GB DDR4 2666 MT/s (XMP off).
- Windows 11 Pro x64; controlador NVIDIA 621.47, informado por el registro.
- Perfil de mundo interactivo **Nexus-W1**: 1080p de salida, perfil de consola de menor carga, resolución interna 1280 × 720 y DLSS Calidad (preset K).
- FG 4× y Reflex activado en las sesiones de referencia del 24 de diciembre de 2026.
- Cachés existentes conservadas; no se comparan arranque frío y caliente como si fueran equivalentes.

No publicar archivos de juego, guardados, volcado de memoria, rutas locales, claves o registros sin anonimizar.

## 2. Medición observacional

Base 0.9.2, revisión de origen `91e3fde53d93`, anterior a la candidata NEXUS `1cfdce8`. Las sesiones no recorrieron exactamente la misma ruta ni tuvieron idéntica duración.

| Indicador | Sesión A | Sesión B |
|---|---:|---:|
| FPS base, mediana en ventanas ≥ 5.000 draws/frame | 22,7 (150 ventanas) | 21,8 (97 ventanas) |
| FPS base, mediana en ventanas ≥ 7.500 draws/frame | 20,0 (35 ventanas) | 21,5 (9 ventanas) |
| Intervalos lentos ≥ 100 ms | 25 | 54 |
| Intervalos ≥ 1 segundo | 2 | 1 |
| Peor intervalo | 2.856,2 ms | 1.885,2 ms |
| VRAM máxima registrada | 7.256 MiB | 7.758 MiB |
| RAM física libre mínima | 663 MiB | 541 MiB |
| RAM residente máxima del proceso | 12.061 MiB | 11.850 MiB |
| Memoria comprometida máxima indicada | 20.695 MiB | 21.594 MiB |

La sesión B registró 276 ventanas, cinco intervalos ≥250 ms y tres ≥500 ms. El peor intervalo coincidió con actividad de lectura de almacenamiento y espera de preparación de comandos; hubo 581,7 ms de espera Thin y 162,7 ms de preparación. No había pipelines pendientes en ese instante. Otros intervalos sí coincidieron con disponibilidad tardía de estados de pipeline y esperas GPU. La superposición de métricas impide sumarlas como si fueran etapas independientes.

El presupuesto de VRAM informado en la sesión B era 11.340 MiB. No se registraron rechazos por ese presupuesto; la presión de RAM física, por el contrario, merece atención. Esto no prueba una fuga de memoria.

### Resultados de la revisión candidata

| Revisión | Compilación Windows | Sesión A/B controlada | FPS | Hitches |
|---|---|---|---|---|
| 1cfdce8 | Compilación y lanzamiento verificados | Pendiente | 21,3 FPS en alta carga | Señal de regresión en intervalos largos |

Comparación exploratoria del 24/12/2026. Se utilizaron el mismo equipo, perfil de salida 1080p, escalado de calidad y FG 4×. No se reprodujo la misma ruta ni duración; el ajuste guardado de Reflex también difirió, aunque Streamline informó modo On en ambas sesiones. La ventana analizada abarca desde la primera creación de la función DLSS hasta el comienzo del cierre del título, incluyendo la entrada al mundo; no equivale a una ruta controlada de juego activo.

| Indicador | Base, sesión B | Candidata, sesión C |
|---|---:|---:|
| Duración de ventana (min) | 21,30 | 12,79 |
| FPS base, mediana ≥5.000 draws/frame | 21,8 (97 ventanas) | 21,3 (112 ventanas) |
| FPS base, mediana ≥7.500 draws/frame | 21,5 (9 ventanas) | 20,5 (61 ventanas) |
| Intervalos ≥100 ms (cantidad; por minuto) | 53; 2,49 | 35; 2,74 |
| Intervalos ≥250 ms (cantidad; por minuto) | 4; 0,19 | 12; 0,94 |
| Intervalos ≥500 ms (cantidad; por minuto) | 2; 0,094 | 7; 0,547 |
| Intervalos ≥1000 ms | 1 | 2 |
| Peor intervalo | 1885,2 ms | 1927,9 ms |
| VRAM máxima registrada | 7758 MiB | 7652 MiB |
| RAM física libre mínima (resumen de memoria gráfica) | 541 MiB | 5716 MiB |

La frecuencia de intervalos ≥500 ms aumentó unas 5,8 veces en esta muestra; el número de eventos es pequeño y las condiciones no están igualadas. Los dos mayores intervalos de C se produjeron cerca del final, con tiempos bajos de preparación y presentación y sin compilaciones pendientes. El diagnóstico de congelamiento indicó una espera en la fase DiskRead de 903 ms; eso no demuestra por sí solo la latencia física del dispositivo ni que esa espera explique todo el intervalo. El conjunto residente también cayó de 11549 a 2626 MiB mientras el compromiso subió de 20281 a 20506 MiB, compatible con un recorte de residencia, sin causa confirmada. No se atribuye la regresión a una modificación individual sin una prueba de aislamiento.

La prueba con Reflex Boost carece aún de registro final analizado. La candidata se conserva como revisión experimental, no como versión recomendada o mejora de rendimiento confirmada. Próximo paso: aislar la planificación de almacenamiento y recuperación de memoria respecto de la base, y verificar cada cambio con datos comparables.

## 3. Qué hardware puede rendir mejor o peor

Los siguientes perfiles son **hipótesis de planificación**, no benchmarks ni predicciones numéricas verificadas.

| Perfil | CPU / GPU / RAM orientativos | Efecto esperado y límites |
|---|---|---|
| Recursos ajustados | 6 núcleos modernos / RTX 2060–3060 de 6–8 GB / 16 GB | Mayor riesgo de presión de memoria, paginación y menor rendimiento en escenas intensas. Compatibilidad sujeta a requisitos del renderizador; 6 GB queda por debajo de los 8 GB recomendados por el origen. |
| Referencia medida | i7-14700 / RTX 3060 12 GB / 24 GB | 21,8–22,7 FPS base de mediana en ventanas de alta carga observadas; no equivale al promedio general. |
| Más memoria | CPU y GPU de referencia / 32 GB o 48 GB en módulos compatibles | Más margen frente a presión física; puede mejorar estabilidad y percentiles bajos. No garantiza aumento de FPS si el cuello está en CPU/GPU. |
| Mayor GPU | CPU de referencia / RTX 4070 SUPER o GPU de capacidad superior / 32 GB | Potencial mejora cuando el render es GPU-bound; los bloqueos por streaming, CPU o sincronización pueden persistir. |
| Mayor CPU y GPU | CPU moderna de alto rendimiento / GPU de gama alta / 32–64 GB | Mejor margen para trabajo paralelo, resolución y calidad. Se requieren mediciones reales de la carga. |

En el equipo de referencia, ampliar la RAM compatible a 32 GB o más es una hipótesis razonable para reducir la presión física observada. Antes de comprar hardware, medir el cuello de botella. No recomendar reemplazar componentes basándose solamente en FPS generados ni asumir que más VRAM implica más FPS.

## 4. Objetivos y presupuesto temporal

| FPS base | Tiempo de cuadro |
|---:|---:|
| 20 | 50,00 ms |
| 25 | 40,00 ms |
| 30 | 33,33 ms |
| 45 | 22,22 ms |
| 60 | 16,67 ms |

Objetivo inicial: 30 FPS base sostenidos sin sacrificar calidad, reducir intervalos ≥100 ms por minuto y eliminar bloqueos prolongados. Objetivo ampliado: acercarse a 60 FPS base cuando la escena y el equipo lo permitan. Una mediana de FPS por sí sola no mide fluidez. Informar también p95/p99 de frametime, 1% low (con método definido), eventos ≥100/250/500/1000 ms y máximo. Medir FPS renderizados y FPS presentados por separado; no multiplicar mecánicamente por FG.

## 5. Protocolo de comparación A/B

1. Registrar commit y BUILD-ID. A y B deben utilizar pares de motor/launcher coherentes.
2. Conservar versión del título, guardado, perfil gráfico, resolución, driver, versión de runtimes, ajustes y mods.
3. Realizar un calentamiento equivalente sin borrar las cachés. No modificar el sistema mientras el juego se ejecuta.
4. Repetir la misma ruta de juego con zonas ligeras, tránsito denso, interiores y cambio de escena. Mantener duración, condiciones y orden comparables; separar arranque/carga inicial de juego activo.
5. Medir primero el perfil actual y luego FG desactivado como experimento independiente; nunca mezclar configuraciones en una misma comparación.
6. Repetir al menos tres veces por revisión. Reportar dispositivos, frecuencia, disponibilidad de RAM, uso/compromiso de VRAM, FPS base, percentiles y tasa de congelamientos.
7. Examinar los principales intervalos anómalos: Thin, relay/fence, almacenamiento, preparación, GPU y Present. Verificar los cambios visualmente y comprobar carga/guardado.
8. Marcar la reparación como validada solamente si no aparecen regresiones funcionales y las mediciones reproducibles muestran mejoría.

### Formato mínimo de informe

- Revisión / BUILD-ID:
- Hardware / Windows / driver:
- Resolución de salida / render interno / perfil / FG:
- Ruta y duración / repeticiones:
- FPS base mediano / 1% low / p95 / p99:
- Hitches ≥100/250/500/1000 ms (cantidad y por minuto):
- Máximo intervalo y etapa asociada:
- RAM física libre mínima / proceso / VRAM:
- Comparación visual / funciones y guardado:
- Resultado: mejora, sin cambio, regresión o evidencia insuficiente.
