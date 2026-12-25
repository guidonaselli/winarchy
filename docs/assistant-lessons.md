# Asistente de voz: lo aprendido

Se quitó del producto el 24/12/2026: la prueba de un día con voz real nunca se hizo, costaba 4,2 GB de disco,
un crate, un job de CI y un binario por Release, y ejecutaba PowerShell con todos los permisos del usuario sin
confirmación técnica, junto a una herramienta que leía la pantalla (un texto en pantalla podía inducir comandos).

El último commit que lo incluye es `fd28c596209413a089928bdf3becf97d8c236a02`; el último Release, `v3.6.0`.

## Qué se buscaba

Un bot que responda hablando sobre lo que se ve en pantalla y haga acciones del escritorio. Se quedó corto.

## Qué se usó

- Voz a texto local: faster-whisper `large-v3-turbo`, float16, beam 1 (`small` transcribía peor).
- Texto a voz: voces Edge en la nube, con Piper local de respaldo (`es_AR-daniela-high`, `en_US-lessac-high`).
  `piper-tts` es GPL-3.0-or-later: usarlo como proceso aparte, nunca enlazado.
- Modelo: `gpt-6-luna` por Sign in with ChatGPT (PKCE y loopback), con herramientas e instrucciones.
- Pulsar para hablar desde AHK; el estado se dibujaba en la isla.

## Latencias medidas (RTX 5070 Ti)

| Tramo | Medido | Meta |
|---|---|---|
| Voz a texto, clip de 2 s | 0,12 s (0,61 s con 5 s de voz real) | 0,7 s |
| Primera inferencia tras arrancar | 21 s (hay que calentar) | |
| Primer audio de Piper | 0,25 s | 0,3 s |
| Primera respuesta del modelo (`luna`, effort low) | 1,3 a 4,3 s | 1,0 s |
| Soltar la tecla hasta oír | 2,5 a 3,7 s | p50 1,5 s, p90 2,5 s |

`reasoning.effort` acepta `low` y `none`; `minimal` devuelve 400. Cortar la primera oración en la primera coma
bajó el arranque de unos 7 s a 2,2 s.

## Qué faltó

- La prueba de uso real y medir precisión con la voz propia.
- Latencia: nunca llegó a la meta de p50.
- Confirmación técnica antes de ejecutar comandos, separada de lo que el modelo lee en pantalla.
