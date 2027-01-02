# AGENTS.md — Winarchy

Capa de integración estilo Omarchy para Windows 11: komorebi (tiling) + YASB (barra) +
AutoHotkey v2 (único dueño de hotkeys) + theme engine + CLI `winarchy`.

## Invariantes
- AHK v2 es el ÚNICO dueño de hotkeys globales. Nunca habilitar whkd ni hotkeys de Seelen.
- komorebi NUNCA se corre elevado.
- Nunca cerrar Explorer, la shell, komorebi ni terminales en el escritorio del usuario para medir o probar (p. ej. `PostMessage 0x5B4` a `Shell_TrayWnd`): se cae su sesión, WezTerm incluido. Una prueba sin Explorer se pregunta antes y la corre el usuario, o va en Windows Sandbox.
- Los archivos generados llevan header "managed by winarchy" y NO se editan a mano:
  se regeneran desde `templates/*.tpl` con `winarchy theme set`.
- Personalización del usuario va en archivos override, no en los generados.
- El estilo (`winarchy style`, `state/style`) es aparte de la paleta: llega por `computed.style` a la shell, WezTerm y Files. Una superficie nueva de la shell pasa su fondo por `skin::Skin` (`alpha` al pintarlo, `finish` después).
- `winarchy theme set`, `theme next` y los cambios de barra, dock y taskbar no reinician la shell ni AHK si ya corren: los toman solos de `config/shell/theme.json` y `theme.ini`. `winarchy reload`, `bar use` y el instalador sí los reinician.
- `install.ps1` es tambien la migracion de `winarchy update --self`: SIEMPRE re-renderiza
  los configs desde `templates/`, si no un cambio de template nunca llega a quien ya
  tenia un theme aplicado.
- Los `exec_options` de YASB corren en loop para siempre: nunca `powershell.exe` ahi
  (~435 ms de arranque por tick). `cmd /c` para chequeos triviales; en PowerShell,
  nada de modulos CIM/CDXML (`Get-NetAdapter` tarda ~1 s) — usar .NET.
- El reconciliador de slots (`scripts/Start-WindowSlots.ps1`) es lo único que reordena
  containers solo: corrige cuando aparece una ventana y aprende cuando la movés vos. No
  registra hotkeys ni tray propio.
- komorebi puede perder un monitor cuando una pantalla se apaga y se prende (queda uno duplicado
  y falta el real); solo un reinicio lo recupera. `winarchy heal-monitors` lo detecta y reinicia:
  AHK lo corre ante `WM_DISPLAYCHANGE` (nunca por polling, y lo pospone con un juego en primer
  plano) y `winarchy reload` lo incluye. Nunca matar komorebi a la fuerza: deja ventanas ocultas.
- Al reiniciarse Explorer (`TaskbarCreated`) AHK le manda a la ventana `komorebi-hidden` un `WM_SETTINGCHANGE` con `SPI_SETWORKAREA`: es lo único que le hace releer el área útil. Va con `SendMessageTimeout`; Windows no deja encolarlo.
- komorebi.json se recarga solo: komorebi vigila el archivo y aplica una recarga estática, que pisa layout, flip,
  paddings y tiling de cada workspace, y el modo apilar/mosaico de ventanas nuevas, con lo que diga el archivo.
  Todo render escribe adentro la vista viva (`Set-WinarchyConfigLiveView`); `layout apply` omite la de los
  workspaces. Si komorebi corre y no da su estado, no se escribe komorebi.json. La vista viva queda en el archivo, así que
  también sobrevive a un reinicio de komorebi. La relectura llega ~2 s después de escribirlo y deshace lo elegido en el medio: `mode save`
  no lo toca (deja `komorebi.next.json`, que se publica antes de lanzar komorebi) y AHK repite el layout o mosaico elegido si hubo una escritura cerca. Nunca `komorebic replace-configuration`: reconstruye
  el WM y pierde las flotantes de workspaces ocultos. Con komorebi en pausa la recarga se descarta.
- `config/windows.toml` (ubicación de ventanas) es dato de la máquina, no del producto:
  gitignored y nunca con apps hardcodeadas en el repo. Sus reglas se inyectan DENTRO del
  komorebi.json generado; no usar `komorebic workspace-rule` por runtime, que un reload
  limpia en un momento indeterminado posterior.
- Las reglas por app de la comunidad (`vendor/asc/`) se COMPILAN dentro del komorebi.json
  generado; nunca `app_specific_configuration_path` (la precedencia la define Winarchy).
  Capas, de menor a mayor: ASC -> template -> games.toml + games.user.toml -> `config/komorebi/rules.toml`.
  `games.toml` es el catálogo versionado; lo que el usuario registra con `game-mode add` va
  a `games.user.toml` (gitignored) para que `update --self` nunca vea el árbol sucio.
  Ubicacion (ignore/manage/floating) es excluyente y la capa alta reemplaza; los atributos
  se unen. `rules.toml` es del usuario y gitignored: ningun update lo toca.
- WezTerm es el terminal por defecto (SUPER+Return y agentes). Su config
  se genera ENTERA en `config/wezterm/wezterm.lua`; la personalización del usuario va en
  `config/wezterm/user.lua` (gitignored), que ningún theme set ni update toca. Un WezTerm en `state\bin\wezterm` (override de la máquina) gana al instalado. Windows
  Terminal se conserva y se sigue tematizando, pero Winarchy no lo abre.
- `settings.json` de Windows Terminal se modifica solo por merge quirúrgico del scheme "Winarchy".
- Componentes core (komorebi, YASB, WezTerm) fijados en `versions.lock.toml`; solo `winarchy update --core` los toca.
- Winarchy es el ÚNICO canal de updates: los auto-updaters de terceros (YASB `update_check`)
  quedan apagados y no se reactivan. Tres ejes: `update` (terceros),
  `update --core` (komorebi/YASB pinneados), `update --self` (Winarchy mismo vía git rama
  `release` + migración `install.ps1`). Versión = `ModuleVersion` del `.psd1`, en sync con el
  tag/Release (ver `docs/RELEASING.md`).
- Identidad unificada: un solo tray icon (host `winarchy.ahk`, `assets/logo/winarchy.ico`);
  los tray propios de YASB/ShareX/Everything quedan ocultos. No reintroducir un segundo tray.
- Barra: la shell nativa (`shell/`, Rust + Win32, `winarchy-shell.exe`, "Winarchy Island") es el default; YASB es
  opcional (`install.ps1 -WithYasb` o `winarchy bar use yasb`, que lo instala pinneado si falta) y una máquina que ya
  tenía YASB lo conserva (`state/bar` ausente + `yasbc` presente = yasb). AHK la vigila (`ShellWatch`: dos chequeos fallidos de 5 s, máximo 3 relanzamientos en 5 min) y la relanza si muere. Una shell con el hilo de interfaz colgado se aborta sola (~40 s) y la relanzan Windows (shell de sesión) o AHK; por eso AHK da 12 chequeos a una shell de sesión viva antes de recuperar Explorer. Tras dos abortos en 5 min la shell deja de abortarse, para que esa recuperación llegue. El hilo de interfaz de la shell no hace llamadas síncronas a ventanas ajenas (`ShowWindowAsync`, `SWP_ASYNCWINDOWPOS`). En la shell de sesión, un proceso en modo de ahorro (prioridad Idle y velocidad limitada por EcoQoS) con una ventana colgada o al frente vuelve a prioridad normal (`shell/src/rescue.rs`); en otro caso su prioridad no se toca y solo se la consulta. La shell nunca registra hotkeys ni hooks de teclado
  (AHK es el dueño), no corre elevada, lee komorebi desde un hilo dedicado (un suscriptor sin leer
  degrada a komorebi) y toma sus colores de `config/shell/theme.json`, generado desde
  `templates/shell-theme.json.tpl`. El binario sale como asset del Release con SHA256 en `[shell]`
  de `versions.lock.toml` y el instalador lo verifica.
- La shell de sesión oculta las minimizadas como Explorer: hacen falta `ARW_HIDE` y una ventana de tareas registrada (`SetTaskmanWindow`), que suelta antes de lanzar Explorer.
- Dock (`winarchy bar dock on|float|hide|auto|off`, `state/bar-dock`): hay uno por monitor; clic izquierdo en el logo abre Inicio (soltar carpetas o archivos sobre el logo los ancla como "lugares" en una franja bajo la grilla; clic derecho o Shift+F10 sobre un pin lo desancla o abre la carpeta donde está; `state/start-pins.json` sigue siendo un array de strings; arrastrar una app sobre otra arma un grupo, `group:<nombre>`, con sus apps en `state/start-groups.json`; los `.lnk` van a la grilla y bajan a la franja de lugares si está llena; sin mouse, `Ctrl`+←/→ reordena y el menú agrupa con el anterior), clic derecho abre el menú Winarchy y el botón de bandeja abre Explorer. Sobre una celda, el hover suma una miniatura DWM en vivo de la ventana (ventana propia sin layered) y soltar archivos los abre con esa app (`IDropTarget` por dock; solo anclas exe/.lnk sin argumentos propios). El clic derecho antepone hasta 5 recientes de la app (`IApplicationDocumentLists` por AppUserModelID; solo apps con ID explícito, como Explorer). `hide` se revela al llevar el mouse al borde; `auto` es `hide` salvo en un workspace floating, donde se ve; `hide`, `auto` y `float` reservan 0 con la taskbar completamente oculta y conservan una franja de 2 px con auto-hide nativo. La shell puede usar un observador temporal de mouse y WinEvent, pero nunca hooks de teclado, hotkeys ni `SHAppBarMessage`. La reserva de komorebi sale de `computed.work_top/bottom` (espeja `BAR_DIP`+`MARGIN_DIP` de `shell/src/dock.rs`). El cluster del sistema (píldora derecha del dock: Quick Settings, reloj con contador de notificaciones y, al extremo, una franja que muestra el escritorio y lo restaura con los comandos de `Shell_TrayWnd`; `winarchy bar cluster primary|off|N`, `state/bar-cluster`) abre los paneles nativos de Windows con `Win+A`/`Win+N` que AHK envía al ver un flag en `state/`; la shell no manda teclas. En la shell de sesión el reloj y `Win+N` abren el panel de notificaciones propio (descartes en `state/notifications-dismissed.json`, que no tocan los de Windows; No molestar en `state/notifications-quiet`). La bandeja se ve en el dock: el botón de bandeja abre un flyout propio con los íconos reales (hasta 4 se fijan a la píldora derecha, `state/tray-pins.json`), que llegan por la `YASBTrayHook.dll` del YASB pinneado (MIT, firmada; la shell la carga en explorer con un hook `WH_GETMESSAGE` y es dueña del pipe `yasb_systray_monitor` y del mutex `Global\YASBTrayHookAlive`, que la DLL vigila para descargarse); sin la DLL o con YASB corriendo el botón abre la bandeja nativa y `winarchy doctor` lo avisa. Es la única excepción a "la shell no registra hooks" y no cubre teclado. La taskbar nativa sigue existiendo oculta; `winarchy taskbar hide` (opt-in, con dock) la oculta con `ShowWindow` y la shell la restaura al cerrarse, al apagar el dock o ante un panic.
- Menú (`SUPER+Space`, `SUPER+S` para archivos, `SUPER+Alt+Space`, `SUPER+Esc`; `shell/src/launcher*.rs`): AHK tiene el catálogo y las acciones y manda el árbol por la tubería (`menu.open`, con número de apertura y vencimiento; `menu.fill` para lo que tarda); la shell dibuja, busca y contesta apertura+índice por mensaje, nunca un comando. AHK ignora una respuesta de otra apertura y una acción `danger` sin confirmar. Los archivos salen del índice propio (`file_search.rs`, hilo propio): la respuesta a un texto que ya cambió se descarta, y un clic solo vale si la fila sigue siendo la que se apretó. `Ctrl+Enter` lista lo que se puede hacer con un resultado; el uso (`state/launcher-uses.json`) solo desempata. Las vistas previas de temas y fondos las genera el CLI a pedido de AHK; la shell las lee. En la shell de sesión, `SUPER+Ctrl+E` (emoji, `assets/emoji.tsv`, generado por `scripts/Update-EmojiList.ps1`) y `SUPER+Ctrl+V` (historial del portapapeles de Windows) son otros dos menús: lo copiado lo lee y lo repone la shell, y nunca va a la tubería, a un archivo ni a un log; AHK escribe solo en la ventana que estaba al frente. Sin shell, o si no contesta en 450 ms, abre Flow si está instalado (Winarchy ya no lo instala, actualiza ni configura, salvo su tema) o la paleta de AHK. La tubería de la shell es una sola instancia permanente: recrearla pierde pedidos. AHK llama `LetForeground` antes de pedirle a la shell una ventana con foco; ese permiso vence con la siguiente entrada de la persona, así que la shell toma el frente con `take_front`, que si Windows se lo niega le pide a AHK que la traiga.
- Clic: una superficie de la shell solo recibe la suelta de un botón que se apretó sobre ella (`shell/src/press.rs`, en los dos bucles de mensajes); una ventana nueva con bucle propio tiene que pasar por ahí.
- Isla: fija en el monitor principal. Modo `dynamic` (default: píldora, o línea si hay una ventana debajo) o `fixed` (`state/island`; komorebi reserva la franja en el offset global, con YASB no); la shell lo relee sola y mira la ventana de abajo sin mandar mensajes (`shell/src/island.rs`). A pantalla completa se esconde con la misma regla que el dock, salvo el aviso de reunión. Calendarios: enlaces ICS cifrados con DPAPI en `state/calendars.dat`; la URL nunca va a un log. Clima y noticias abren paneles propios de la shell; las noticias muestran fotos que se bajan junto con los titulares (nunca al mirar; solo HTTPS, JPEG y PNG, con tope) y se guardan achicadas en `state/news-images`; el panel se ensancha arrastrando su borde izquierdo o con `Ctrl`+←/→ (`state/news-width`). Las opciones por ventana del dock las pide la shell con `state/window-menu.flag` y las arma AHK.
- Tiempos de arranque, terminal y CLI: `scripts/Measure-LoadTimes.ps1` (antes y después de tocar un lanzador o el perfil; `-Theme` y `-Keys` suman el tema y el atajo del menú). Los procesos quedan en su prioridad: medido bajo carga, subirla no ayuda; el servicio del índice y el PowerShell residente solo le piden a Windows no entrar en el modo de ahorro (EcoQoS), que los frena por no tener ventana. Al iniciar sesión, komorebi lo lanza AHK (`StartKomorebiEarly`), sin esperar a PowerShell; `Start-Komorebi.ps1` lo controla y reintenta, y los dos se turnan con el mutex `Local\WinarchyKomorebiStart`.
- CLI: `bin\winarchy.exe` (`cli/`) le pasa el comando a un PowerShell residente, dentro del proceso de slots (`CliServer.cs`, tubería `winarchy-cli-<sesión>`), y si no puede atenderlo corre `bin\winarchy.ps1` como siempre; un comando ya aceptado nunca se repite. Solo se atienden los de la lista `Served`: uno nuevo que reinicie slots o la shell, pida elevación, pregunte o tarde minutos queda afuera. Entre comandos se restauran entorno, carpeta y variables `$script:` del módulo; un cambio en sus archivos lo recarga. Detener slots espera el comando en curso (mutex con el nombre de la tubería). En PowerShell el perfil apunta `winarchy` al `.exe`, porque si no gana el `.ps1`. `CliServer.cs` se toma recién al reiniciar slots (`winarchy reload`).
- Índice de archivos (`index/`, servicio `WinarchyIndex`; `winarchy index on|off`, `state/index`): lee la tabla de archivos y el diario de cambios de los discos NTFS internos como LocalSystem, sin escribir en ellos salvo encender ese diario en un disco que no lo tenga, y contesta por una tubería que solo acepta al usuario que lo instaló. Menú y Files preguntan con `index/client` y nunca esperan en su hilo de interfaz; si no contesta, el menú ofrece activarlo y Files usa el índice de Windows y lo avisa. Se instala en `%ProgramFiles%\Winarchy\Index` verificando el SHA256 de la copia; una actualización que no arranca vuelve a la anterior. `index/vendor/` es find-my-files (Apache-2.0): cada cambio se anota en `index/vendor/CHANGES.md`. Everything es opcional y Winarchy no lo usa, salvo Flow si está.
- Comprimidos (`archive/` es el motor, sin pantalla; `files/src/{archive_view,inside,jobs}.rs` lo usa): nada se escribe en el destino hasta que está completo y verificado, y nunca pisa un original sin preguntar. RAR solo se lee, en un proceso aparte dentro de un AppContainer. Un lugar dentro de un comprimido no es una carpeta: cada comando nuevo de Files pasa por `Explorer::allows`. Un conjunto en partes (`x.7z.001`, `x.partN.rar`, `x.rar` + `x.r00`) es un solo comprimido: lo que se manda a la Papelera sale de `Archive::parts()`, no de los nombres. Cambiar un zip o 7z arma otro al lado y lo cambia en un solo paso, después de comprobar que nadie lo tocó. Una copia temporal modificada nunca se borra sola. Files se registra solo en HKCU y a pedido, sin elegirse como predeterminada.
- Idioma: `state/lang` (`es` o `en`; sin archivo sigue el idioma de pantalla) lo escribe solo `winarchy lang`, y shell, AHK y Files lo leen solos: no hay comando de recarga. `WINARCHY_LANG` le gana.
- Host UWP (`uwphost/`, `winarchy-uwphost.exe`; `winarchy shell activate` lo enciende, `winarchy uwphost off` lo apaga, `state/uwphost.enabled`): proceso propio, solo en la shell de sesión, sin hotkeys, sin hooks de teclado y sin `Cloak` de ventanas ajenas a las que presenta. Usa interfaces privadas: nunca llama una dirección que no verificó contra los símbolos del build instalado, y falla cerrado. Él registra la ventana de shell (la shell no), así que la shell vuelve a bajar su escritorio ante cada cambio de orden Z. La shell lo vigila (job object, latido, backoff 1/5/30 s, 3 relanzamientos en 5 min) y al rendirse registra su escritorio y avisa. El host recuerda las apps que presentó (`state/uwphost.apps`) y el siguiente las cierra, porque Windows ya no las deja activar; Explorer sigue siendo el respaldo de la shell. El binario del host solo se ejecuta en Windows Sandbox mientras se desarrolla. El código portado de nickel-uwu lleva su aviso MIT y figura en `THIRD_PARTY_NOTICES.md`.
- Fuera de alcance: novideo_srgb, Twinkle Tray (dependen del hardware de la máquina).
- Antes de cambios de sistema (registry, autostart): snapshot en `backups/<timestamp>/`.

## Estructura
- `module/Winarchy/` — módulo PowerShell (CLI). `bin/` — shim `winarchy`.
- `shell/`, `uwphost/`, `index/`, `files/`, `archive/`, `cli/` — shell nativa, host UWP, índice de archivos, Files, motor de comprimidos y cliente de la CLI (Rust).
- `themes/<nombre>/theme.toml` — drop-in: agregar theme = crear carpeta, cero código.
- `templates/*.tpl` — fuente de los configs generados (tokens `{{seccion.clave}}`).
- `config/` — configs (estáticos + generados). KOMOREBI_CONFIG_HOME y YASB_CONFIG_HOME apuntan acá.
- `state/`, `backups/` — runtime, gitignored.

## Verificación
- AutoHotkey se lanza desde PowerShell: Git Bash convierte `/ErrorStdOut` en una ruta y abre un diálogo "Script file not found".
- Cambio visible (barra YASB, theme, WezTerm) o de lógica: seguir `.claude/skills/verify-winarchy/SKILL.md` (doctor, chequeos, captura y vuelta al estado anterior) y su mapa de features.
- Probar en la PC real del usuario, no en sandbox, salvo que lo pida; "listo" es el caso reportado reproducido ahí, con captura o salida citada.
- No cerrar WezTerm ni otras ventanas o procesos del usuario para probar; si hace falta reiniciar algo, decirlo antes y reabrirlo después.

## Workflow
- Planning con lmd (`lmd/`, local y no versionado). Cambios no triviales: proposal primero; el `tasks.md` de cada change es el único registro de avance (`lmd status`).
- Antes de commitear: `.\tests\Invoke-WinarchyChecks.ps1` (parseo de todo el PowerShell + Pester, y clippy sin warnings + `cargo test` de cada crate; `-SkipRust` si el cambio no toca Rust).
  Lo mismo corre en CI (`.github/workflows/ci.yml`). Requiere Pester 5+.
- `bin\winarchy.cmd` debe quedar en CRLF (`.gitattributes` lo fuerza): con LF, cmd.exe no
  parsea los bloques `if (...) else (...)`.
