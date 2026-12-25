# Hoja de ruta

## Prioridad inmediata: estabilidad sin pérdida de calidad

| Prioridad | Área | Criterio de aceptación | Estado |
|---|---|---|---|
| P0 | Compilación de motor y launcher | Misma revisión y BUILD-ID, sin reemplazar una instalación si falla la compilación | Compilación, BUILD-ID y lanzamiento verificados |
| P0 | Congelamientos por streaming | Menos hitches largos por minuto en la misma ruta, sin pérdida de datos ni cargas | Señal de regresión; aislar cambios respecto de la base |
| P0 | Presión de RAM | Menos presión sostenida y paginación; no liberar memoria en uso | Recorte de residencia observado; aislar cambios y confirmar causa |
| P1 | Disponibilidad de pipelines | Diagnosticar variantes tardías y reducir esperas sin omitir gráficos | Investigación |
| P1 | Relay / GPU / fences | Identificar esperas críticas; conservar dependencias y orden | Diagnóstico mejorado; pendiente de datos |
| P1 | Descriptores / mallas indirectas | Confirmar límites, causas y corrección visual, sin ampliar ilegalmente capacidades físicas | Investigación |
| P1 | Frame pacing y FG | Menos discontinuidades; separar FPS base de presentados | Investigación |
| P2 | Compatibilidad de hardware | Resultados comparables en distintas CPU, GPU y capacidades de RAM | Sin mediciones adicionales |
| P2 | Calidad de imagen | Revisar texturas, iluminación, lluvia y estabilidad visual con protocolo reproducible | Validación continua |

## Política de cambios

- Preservar los datos del usuario y la compatibilidad de launcher, configuración, partidas, cachés y mods.
- No aplicar optimizaciones generales sin identificar su relación con el problema.
- No eliminar comandos gráficos necesarios ni alterar calidad de forma silenciosa.
- Conservar créditos y licencia cuando se adapta trabajo externo.
- No publicar información privada ni archivos de terceros que no correspondan al código libre.
- Etiquetar explícitamente las cifras medidas, hipótesis y objetivos.
- Mantener una revisión reproducible por prueba. La candidata no cambia mientras se está compilando.
