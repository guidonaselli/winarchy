# Winarchy — diseño

Winarchy tiene que sentirse **otra cosa** que Windows de fábrica: una sola superficie oscura y silenciosa, tipografía mono, un único acento y movimiento corto que explica en vez de decorar. Este archivo documenta lo que ya existe en la shell nativa (`shell/`) y las reglas para lo que se agregue. La app Files tiene el suyo en `files/DESIGN.md`; ambos comparten theme.

## Principios
1. **Un theme manda.** Color, fuente y acento salen de `themes/<nombre>/theme.toml` → `config/shell/theme.json`. Ningún color en código. Una superficie nueva lee `Theme`, no define paleta propia: a lo sumo deriva tonos de él.
2. **Nada de controles de sistema a la vista.** Menús, deslizadores y paneles se dibujan con el theme. Un `TrackPopupMenu` o un control común en una captura es un defecto.
3. **Densidad baja, información alta.** Una línea por dato, mono, sin íconos decorativos ni emoji (salvo como contenido: el selector de emoji). El estado se lee de un vistazo (hora, app de origen, porcentaje).
4. **Movimiento que explica.** Entrar, salir o cambiar de estado se anima; lo demás no. Todo respeta «efectos de animación» de Windows (`dock::motion_enabled`).
5. **Cero sorpresa del sistema.** Lo que Windows hacía y Winarchy reemplaza (menús, OSD, notificaciones, Inicio, bandeja) no puede degradarse a una versión sin theme ni quedar a medias.

## Tokens
- **Color** (`shell/src/theme.rs`): `background`, `foreground`, `accent`, `urgent`, `muted`, más `opacity`. `warning` es opcional (sale de `color3`); un `theme.json` sin esa clave usa ámbar. Derivados en el motor de themes: `accent_ui`, `urgent_ui`, `on_accent`, y para texto `ui.muted` y `ui.accent` (4.5:1 sobre `background` y `color0`), que usan AHK, Flow y las demás plantillas. El resaltado de una fila sale de `theme::highlight`: acento hasta el 30 %, menos si el texto dejaría de llegar a 4.5:1. 34 themes en `themes/`. Al cargar el theme, la shell acerca `muted` a blanco o negro hasta 4.5:1 sobre `background`; un `muted` puesto en `user.json` queda tal cual.
- **Fuente:** `font_family` del theme (por defecto `JetBrainsMono NF`) para todo el texto, peso `text::BOLD` en etiquetas del dock y menús, `text::REGULAR` en texto corrido. Íconos: `Segoe Fluent Icons` en el dock, el cluster y los paneles de notificaciones (el del reloj) y de noticias; la bandeja, Inicio, el menú general, la isla y los toasts siguen en `Segoe MDL2 Assets`.
- **Radios (DIP):** isla 14, menús y paneles 12, celdas y filas 8–10, riel de deslizador 3. El dock usa `dock_radius` (16, rango 0–24).
- **Espaciado (DIP):** relleno de panel 6, relleno horizontal de fila 14, fila de menú 32, ancho de menú 150 a 360 (lo que no entra termina en «…»), celda de dock 42 (ícono por defecto 28), separación de dock 4 (0–12), ancho de panel de la isla 300. Constantes en `layout.rs`, `dock.rs`, `start.rs`, `tray_flyout.rs`, `weather_flyout.rs`, `menu.rs`.
- **Borde del dock y del cluster:** hairline `mix(foreground, background, 0.14)`, sin sombra. Es decorativo y queda exento del 3:1 de contornos: la superficie se identifica por su relleno.
- **Escala:** todo pasa por `layout::px(dip, scale)`; nada de píxeles sueltos.
- **Ajustes del usuario** (`config/shell/user.json`, `shell/src/tune.rs`): `ui_density`, `ui_radius` y `ui_motion` son factores sobre las medidas de arriba. Una fila o separación nueva pasa por `tune::space`, un radio por `fill_round_a`, `tune::corner` o, si la forma no es una pastilla, `tune::radius`, y una duración por `dock::approach` o `tune::ms`.

## Estilos
`winarchy style <nombre>` (`state/style`) es independiente de la paleta: cualquier theme se combina con cualquier estilo. En la shell pasa por `skin::Skin`, que toma cada superficie después de pintar su fondo.

| Estilo | Shell | Terminal y Files |
|---|---|---|
| `island` (default) | Plano, radios de arriba y hairline | Casi opaco |
| `terminal` | Radios 0, opaco, marco de 2 px en acento | Files: radios 0 y marco en acento |
| `glass` | Esmerilado teñido; la densidad sube hasta que el texto llega a contraste | WezTerm y Files con Acrylic |
| `liquid-glass` | Isla, dock y cluster claros (refracción, brillo, tinta según lo de atrás); menús y paneles esmerilados | Ídem, más translúcido |
| `retro` | Radios 0, opaco, bisel y franja de acento; nombre y dibujo propios | Files: radios 0 y marco |

El fondo del vidrio es una foto de lo que va a tapar, tomada con la superficie oculta (menús, paneles, dock y cluster que se esconden); la isla y las barras siempre visibles usan el wallpaper: no hay captura continua. El conmutador de ventanas y la miniatura del dock llevan solo el marco del estilo, porque las miniaturas DWM piden una ventana opaca. Los controles de WinUI de Files conservan sus esquinas.

## Superficies
| Superficie | Qué es | Archivo |
|---|---|---|
| Isla | Píldora superior con hora, workspaces, medios y OSD; se expande en panel (calendario, agenda, medios con carátula, clima en una fila, volumen; sin CPU/RAM/GPU, eso vive en el administrador de tareas) | `main.rs`, `layout.rs` |
| Clima | Clic en la temperatura o en la fila de la isla: ahora, veredicto de lluvia, seis bloques de 4 horas y 7 días con barra de rango; pliega la isla y no toma el foco. Lluvia y veredicto en `accent`, lo demás en `text`/`dim`. Íconos: glifos monocromos de `Segoe UI Symbol` | `weather_flyout.rs` |
| Dock | Barra 48 con celdas de 42, hover escala 1.14, miniatura DWM, lugares anclables | `dock.rs`, `dock_menu.rs` |
| Cluster | Píldora derecha del dock: Noticias (periódico, sin contador) y chevron de bandeja en celdas de 36, pines de bandeja de 28, red/volumen/batería en un bloque relleno, reloj con fecha corta («vie 25 dic», según la región de Windows), escritorio | `cluster.rs` |
| Panel de estado | Clic izquierdo en red/volumen/batería: estado, o salidas de audio y un deslizador general y por app, sobre los ajustes. Una fila con nivel mide 46: glifo y nombre arriba, riel abajo; silenciada va en `muted` y con el glifo tachado | `cluster.rs`, `menu.rs` |
| Menú propio | Modal, tematizado, teclado y mouse; reemplaza todo `TrackPopupMenu` | `menu.rs` |
| Inicio | Búsqueda, pines, grilla, lugares, energía | `start.rs`, `start_model.rs` |
| Bandeja | Flyout de 6 columnas con íconos reales | `tray_flyout.rs` |
| Toast | Aviso con franja de acento, clic abre la app; con el panel de notificaciones abierto no aparece (un globo de bandeja espera) | `tray_notifications.rs` |
| Panel de notificaciones | Lateral derecho flotante: secciones por momento, chips por app, pilas (más de 3 por app y sección), fila elegida con texto completo y acciones | `center.rs`, `center_model.rs`, `center_view.rs`, `center_paint.rs` |
| Noticias | `SUPER+Shift+N`: lateral derecho como el de notificaciones, ancho 400 a 960. Chips de lugar y tema, nota destacada, filas o tarjetas con foto y punto de no leída, elegida con resumen y acciones | `news.rs`, `news_model.rs`, `news_view.rs`, `news_fetch.rs`, `news_images.rs` |
| Menú general | `SUPER+Space`: columna con búsqueda, carpetas que se abren en el lugar y doble Enter para lo peligroso; velo del 40 % sobre el monitor. Ancho 360, o 600 si una fila no entra; fila 40, cabecera 44, hasta 12 filas. Aparece de una, sin animar: solo se anima el cambio de ancho. Un submenú con vistas previas (temas, fondos) parte el ancho: lista de 268 e imagen de 304×171 a la derecha | `launcher.rs`, `launcher_model.rs` |
| Switcher | Alt+Tab con miniaturas | `switcher.rs` |

### Agenda de la isla
- Reunión a 15 min o menos (o empezada hace hasta 10): bloque grande arriba con «in N min» en `accent`, título, horario y Unirse. Con el panel abierto la barra no repite ese aviso.
- Filas de 22: hora en columna de 46, título que se corta donde empieza Unirse (píldora de 18). La siguiente lleva marca `accent` y negrita, salvo con el bloque grande arriba; lo pasado va en `muted` y sin Unirse.
- Entran 3; si faltan lugares, lo pasado y lo de todo el día ceden antes que lo que viene.
- Un divisor separa bloque grande, agenda y medios. Sin calendarios, el panel termina en «Add a calendar».

## Movimiento
- Resorte críticamente amortiguado para la isla (`OMEGA` 30, dt ≤ 50 ms); easing cúbico para lo demás, con tres duraciones en `tune.rs`: `HOVER_MS` 120 responde al puntero, `OPEN_MS` 160 abre, cierra o reacomoda y `ENTRY_MS` 220 mete un ícono nuevo en el dock; entrada con desplazamiento corto (8–16 px) más fundido.
- Panel de la isla: el contenido aparece en cascada de la barra hacia el borde (fundido 260 ms con un desfase de 0,7 entre la primera y la última fila).
- El resaltado de fila cambia por fundido.
- Los temporizadores se apagan al asentarse: nada de repintar en reposo.
- Switcher instantáneo para que Alt+Tab siga al teclado; el OSD suaviza progreso. La isla, el OSD, Inicio, la bandeja, el clima, el panel de notificaciones y el de noticias respetan «efectos de animación» de Windows (`dock::motion_enabled`).

## Menús y paneles
- Un solo componente (`menu::pick` / `pick_with`): fila de 32, ↑/↓/Inicio/Fin, Enter o Espacio, Esc, cierra al perder foco o clic afuera. El del dock (`dock_menu.rs`) tiene filas con botón de cierre propio y comparte medidas y resaltado.
- Una fila deshabilitada va en `muted`, no se elige con mouse ni teclado y se publica así en accesibilidad. Una línea separa grupos. Apretada, la fila baja su resaltado al 60 %.
- Un clic cuenta si se aprieta y se suelta sobre lo mismo. `press::genuine` descarta en el bucle de mensajes un botón soltado que no se apretó en esa ventana, y el segundo clic del doble clic que abrió un menú no elige nada.
- Cabecera opcional: línea de estado. Cualquier fila puede llevar deslizador (clic, arrastre, rueda de ±2 %, ←/→; Enter silencia); en silencio el nivel queda visible en `muted`.
- Los menús del shell de Windows (menú de ícono de escritorio, ícono de bandeja de terceros) son del sistema por diseño y no se tematizan.

### Panel de notificaciones
- Paleta derivada de `background`, `foreground` y `accent` (% sobre `background`): `raised` 6 (fg), `lifted` 11 (fg), `selected` 16 (accent), bordes de pila 16 y 10 (fg). No usa `muted`: en varios themes es un gris de texto y deja ilegible lo que se escriba encima.
- Pisos: ≥ 4.5:1 para texto y `dim` (fg 72 %) sobre `bg`/`raised`/`lifted`/`selected`, encabezados de sección sobre `bg` y texto sobre acento; ≥ 3:1 para relleno de acento y contorno (`bg`) y aro de fila elegida (`bg`, `selected`). Deshabilitado (fg 45 %) sin piso. Fondo con la opacidad del dock (los pisos se calculan contra el color opaco).
- Medidas (DIP): ancho 340, separación 10 del borde, sin tapar el dock; radios: panel 12, fila 9, botones, pila e imagen 8, ✕ 6, chips píldora.
- Fila elegida: fondo `selected` y aro de 1, texto pleno y completo, imagen de 96, Abrir (acento) y Descartar. Hover (120 ms): `raised` (`lifted` si está apilada) y ✕ en lugar de la hora. Foco: aro `text` de 1.5, separado 2, en botones, chips y pilas.
- Pilas: encabezado con app y «+N más» / «ver menos»; cerrada muestra 3 filas y dos bordes que asoman 10. Con filtro no se apila; ←/→ cierra y abre.
- Pie (solo con avisos): divisor de 1 y dos líneas `dim` de atajos.
- Movimiento (cúbico): abrir/cerrar con desliz de 16 y fundido; en la lista, cada elemento interpola arriba y alto recortado a su franja y lo nuevo se despliega donde termina lo anterior. Si los elementos se cruzarían, la rueda o un cambio de filtro: salta.
- Vacío: ícono (campana, o luna con No molestar), «Sin notificaciones» y nota («Las nuevas aparecen acá» / «No molestar está activado»); sin chips ni pie, «Borrar todo» deshabilitado.

### Panel de noticias
- Comparte paleta, pisos de contraste, radios, foco, lista y movimiento con el de notificaciones (`center_view.rs`); solo cambia lo que sigue.
- Fila: punto `accent` si no se leyó, fuente y edad en `dim`, título de hasta 2 líneas. Leída: sin punto y título en `dim`. Elegida: título y resumen completos, Abrir (acento) y Marcar leída.
- Ancho 400 a 960 DIP, recordado: se arrastra el borde izquierdo (asa a media altura, `accent` al pasar el puntero), Ctrl+←/→ o la acción accesible «Cambiar el ancho del panel».
- Menos de 600: destacada y lista con miniaturas de 88. Desde 600: destacada con foto a la izquierda y tarjetas en 2 columnas (3 desde 900), cada una en la más corta; ↑/↓ se mueven dentro de la columna. En columnas la lista no interpola: cada tarjeta aparece donde va.
- Fotos 16:9, radio 8, `raised` mientras no están. Se bajan junto con los titulares, nunca al mirar, y solo las del filtro elegido: HTTPS, solo JPEG o PNG y con tope de tamaño. Se guardan achicadas en `state/news-images` (las 200 más nuevas); en memoria quedan solo las que están a la vista o por asomar, se sueltan al cerrar y se decodifican fuera del hilo de interfaz.
- Las noticias que llegan no mueven lo que se está leyendo: se conserva la fila elegida o, sin elegida, la primera visible; arriba de todo se ve lo nuevo.
- Estados: primera carga con filas fantasma quietas, «Sin conexión» con R para reintentar, «Todo leído» con U para ver todas; un fallo parcial se cuenta en el encabezado.

## Accesibilidad
- Las ventanas con acciones publican su árbol por `accessibility`.
- Contraste ≥ 4.5:1 en los themes incluidos, con test: `foreground`, `muted` y el texto sobre una fila resaltada (`theme.rs`), `ui.*` y `on_accent` (Pester) y la paleta del panel de notificaciones (`center_paint.rs`).

## Rendimiento (reglas)
- Nada de `powershell.exe` en bucles; sondeos del cluster y de la isla a ≤ 1 s, el volumen a 4 Hz.
- No crear fuente ni DIB por cuadro: las ventanas layered toman su cuadro de `surface` y el texto sale de `text.rs`, que conserva sus fuentes. La isla y el dock, que cambian de tamaño al animarse, usan `growing_frame` y dibujan con el ancho de fila de la superficie. Toda ventana suelta la suya antes de destruirse; Inicio, la bandeja, el clima y las noticias, que son grandes y se abren poco, también al ocultarse.
- Al asentarse una animación, matar su temporizador.

## Deuda de diseño conocida
- Un ícono de app blanco no se distingue en un theme claro.
- La clave de una red Wi-Fi (nueva, o guardada que ya no conecta) se pide con el diálogo de credenciales de Windows.
- Brillo sin control propio: solo el enlace a Configuración en el menú del estado.
