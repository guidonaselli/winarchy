; ============================================================================
; winarchy.ahk — único dueño de hotkeys globales de Winarchy (AHK v2)
; Esquema SUPER estilo Omarchy → despacha a komorebic / la shell / Terminal / winarchy
; ============================================================================
#Requires AutoHotkey v2.0
#SingleInstance Force
ProcessSetPriority "High"   ; el dispatcher debe responder siempre, costo ~0

; Limpia flags de sub-sesión de Claude Code heredados
EnvSet('CLAUDE_CODE_CHILD_SESSION')
EnvSet('CLAUDECODE')
EnvSet('NO_COLOR')

; --- Rutas (el script vive en <repo>\config\ahk) -----------------------------
RepoRoot := RegExReplace(A_ScriptDir, "\\config\\ahk$")
StateDir := RepoRoot "\state"
AhkStarted := false
OnError(LogAhkError)
sessionId := 0
ShellStatusFile := DllCall('ProcessIdToSessionId', 'uint', DllCall('GetCurrentProcessId'), 'uint*', &sessionId, 'int') ? StateDir "\shell-session-" sessionId : ""
ShellSessionMarker := sessionId ? StateDir "\session-shell-" sessionId : ""
ShellLogonIdentity := ''
try ShellLogonIdentity := GetShellLogonIdentity()   ; un fallo acá no puede dejar sin registrar timers y menús
catch as identityError
    LogAhkError(identityError, 'Exit')
GameFlag := StateDir "\game-mode.flag"
MenuFlag := StateDir "\show-menu.flag"
StartFlag := StateDir "\show-start.flag"
QuickFlag := StateDir "\show-quick-settings.flag"
NotifFlag := StateDir "\show-notifications.flag"
AwakeFlag := StateDir "\stay-awake.flag"
NoticeFile := StateDir "\notice.txt"
GamesTomls := [RepoRoot "\games.toml", RepoRoot "\games.user.toml"]
WinarchyPs1 := RepoRoot "\bin\winarchy.ps1"
WinarchyExe := RepoRoot "\bin\winarchy.exe"
PickerFlag := StateDir "\show-picker.flag"
WindowFlag := StateDir "\window-menu.flag"
DirCreate(StateDir)
WinarchyLocale := ReadLocale()
try FileDelete(AwakeFlag)   ; the execution state dies with this process, so a surviving flag would lie
for flag in [PickerFlag, MenuFlag, WindowFlag]   ; un pedido hecho con AHK caído no debe abrir nada al arrancar
    try FileDelete(flag)
try if Trim(FileRead(GameFlag), ' `t`r`n') = 'auto'
    FileDelete(GameFlag)

; Define WinarchyUserMenu con entradas propias del menu y del tray.
#Include *i %A_ScriptDir%\user-menu.ahk

; PID propio para que `winarchy doctor` nos detecte sin depender de WMI/CIM
try FileOpen(StateDir "\ahk.pid", "w").Write(DllCall("GetCurrentProcessId"))

; --- Watchdog de modificadores ------------------------------------------------
; Evita que Win/Alt/Ctrl queden trabados lógicamente si un cambio de foco, una
; ventana con privilegios o un hook sintético tragan el evento key-up.
InstallKeybdHook()
SetTimer(ReconcileModifiers, 200)

ReconcileModifiers() {
    toRelease := ''
    if GetKeyState('LWin') && !GetKeyState('LWin', 'P')
        toRelease .= '{LWin up}'
    if GetKeyState('RWin') && !GetKeyState('RWin', 'P')
        toRelease .= '{RWin up}'
    if GetKeyState('LAlt') && !GetKeyState('LAlt', 'P')
        toRelease .= '{LAlt up}'
    if GetKeyState('RAlt') && !GetKeyState('RAlt', 'P')
        toRelease .= '{RAlt up}'
    if GetKeyState('LCtrl') && !GetKeyState('LCtrl', 'P')
        toRelease .= '{LCtrl up}'
    if GetKeyState('RCtrl') && !GetKeyState('RCtrl', 'P')
        toRelease .= '{RCtrl up}'
    if (toRelease != '')
        Send('{Blind}{vkE8}' toRelease)   ; vkE8 enmascara: un Win/Alt-up a secas abre Inicio o la barra de menú
    ReconcileWinWatch()
}

; Un juego puede engancharse delante y Windows descartar el gancho sin avisar: Alt+Tab y Win quedaban muertos hasta reiniciar.
SetTimer(RehookKeyboard, 3000)

RehookKeyboard(isDown := vk => DllCall('GetAsyncKeyState', 'int', vk, 'short') & 0x8000) {
    global AltTabOpened
    if AltTabOpened
        return
    for vk in [0x10, 0x11, 0x12, 0x5B, 0x5C]   ; con Shift, Ctrl, Alt o Win apretadas se perdería la combinación en curso
        if isDown(vk)
            return
    InstallKeybdHook(true, true)
}

; Fallback instantáneo: presionar Escape limpia modificadores fantasma
~*Esc::{
    ReconcileModifiers()
    ShellIsland('dock.tray.dismiss')
}

; --- Config de usuario ---------------------------------------------------------
; true  = Win sola abre el menú Inicio (comportamiento nativo de Windows)
; false = Win sola es solo modificador (no abre nada)
WinAloneOpensStart := true

; Win apretada se autorrepite después de un clic o la rueda: A_PriorKey no alcanza para saber que hubo combinación
WinChord := false
MarkWinChord(*) {
    global WinChord := GetKeyState('LWin', 'P')
    Send('{Blind}{vkE8}')
}

; GetAsyncKeyState no depende de lo que AHK haya llegado a ver
LWinDown() => DllCall('GetAsyncKeyState', 'int', 0x5B, 'short') & 0x8000

; solo mientras Win está apretada y sin tragar la entrada: así cualquier clic o rueda cuenta como combinación
WinWatching := false
WatchMouseWithWin(state) {
    global WinWatching
    if WinWatching = (state = 'On')
        return
    HotIf()   ; mismas variantes desde el timer que desde ~LWin: si no, el Off no apaga las prendidas
    for key in ['LButton', 'RButton', 'MButton', 'XButton1', 'XButton2', 'WheelUp', 'WheelDown', 'WheelLeft', 'WheelRight']
        Hotkey('~*' key, MouseWithWin, state)
    WinWatching := state = 'On'
}
MouseWithWin(*) {
    if LWinDown()
        MarkWinChord()
}

; una ventana elevada se traga el key-up; dos vueltas seguidas para no ganarle al ~LWin up de una suelta normal
ReconcileWinWatch() {
    global WinChord
    static missed := 0
    if !WinWatching || LWinDown() {
        missed := 0
        return
    }
    if ++missed < 2
        return
    missed := 0
    WinChord := false
    WatchMouseWithWin('Off')
}

WinPressed() {
    WatchMouseWithWin('On')
    ; suelta el confinamiento del mouse que fija un juego, para pasar el cursor a otro monitor antes de que el launcher tome el foco
    DllCall('ClipCursor', 'ptr', 0)
}

#HotIf !WinAloneOpensStart
~LWin::Send('{Blind}{vkE8}')    ; traga el key-up de Win sola sin afectar combos
#HotIf

; Sin Explorer no existe el menú Inicio de Windows: Win sola abre el de la shell, y sin ella el lanzador de respaldo.
SessionShellActive() {
    global ShellSessionMarker, ShellLogonIdentity
    try return ShellSessionMarker && FileExist(ShellSessionMarker) && Trim(FileRead(ShellSessionMarker)) = ShellLogonIdentity
    catch
        return false
}
#HotIf SessionShellActive()
#d::ShellIsland('desktop.toggle')   ; sin Explorer nadie atiende Win+D
#NumpadAdd::RunTool('magnify.exe')  ; magnifier; con Explorer, Windows ya hace lanzar y acercar
Volume_Up::StepVolume('+2')               ; sin Explorer nadie atiende las teclas de volumen; el OSD sale solo al cambiar el nivel
Volume_Down::StepVolume('-2')
Volume_Mute::SoundSetMute(-1)
#n::OpenNotifications()   ; sin Explorer nadie atiende Win+N: lo abre el panel de la shell
~LWin up:: {
    global WinChord
    WatchMouseWithWin('Off')
    if A_PriorKey = 'LWin' && !WinChord && WinAloneOpensStart
        OpenStart()
    WinChord := false
}
~LWin::WinPressed()
; Sin Explorer no hay conmutador de Alt+Tab: recorre las ventanas de la usada más recientemente a la más vieja, como Windows; la shell lo dibuja.
!Tab::AltTabStep(1)
!+Tab::AltTabStep(-1)
#HotIf AltTabOpened && SessionShellActive()
*!Left::AltTabStep(-1)   ; con * también andan mientras Shift sigue apretado
*!Right::AltTabStep(1)
*!Esc::AltTabStep(0, true)   ; cancela: la ventana activa no cambia
#HotIf
AltTabOpened := false
; EVENT_SYSTEM_FOREGROUND: se anota recién a los 200 ms, así el foco de paso de un cambio de workspace no cuenta como uso
if !DllCall('user32\SetWinEventHook', 'uint', 3, 'uint', 3, 'ptr', 0, 'ptr', CallbackCreate((*) => SetTimer(AltTabRemember, -200), , 7), 'uint', 0, 'uint', 0, 'uint', 2, 'ptr')
    WLog('ERROR Alt+Tab: sin aviso de foco, el orden de uso solo aprende al abrirlo')

OnMessage(0x8000 + 23, (hwnd, *) => SetTimer(AltTabStep.Bind(0, false, hwnd), -1))   ; clic en el conmutador

AltTabStep(dir, cancel := false, pick := 0) {
    global AltTabOpened
    ; Sin Critical, un Tab o la suelta de Alt interrumpen al paso que espera a komorebi y el conmutador queda abierto.
    Critical
    static list := [], idx := -1, shown := false   ; idx -1: no hay conmutador abierto
    if !dir {
        if pick {
            found := 0
            for i, hwnd in list
                if hwnd = pick
                    found := i
            if idx < 0 || !found   ; ya se cerró, o es de una lista vieja
                return
            idx := found - 1
        }
        SetTimer(AltTabRelease, 0)
        if shown
            ShellIsland('switcher.hide')
        chosen := idx >= 0 && !cancel ? list[idx + 1] : 0
        shown := false
        idx := -1
        AltTabOpened := false
        if chosen   ; con el estado ya limpio: si activar falla, no quedan teclas capturadas
            AltTabActivate(chosen)
        return
    }
    if idx < 0 {
        AltTabOpened := true   ; antes de armar la lista: un Esc o una flecha temprana no se escapa a la app
        built := false
        try {
            list := []
            AltTabRemember()
            active := AltTabActive()
            list := OpenWindows(active)
            if list.Length > 64   ; tope que acepta la shell
                list.Length := 64
            ; sin ventana activa en la lista, el primer Tab no saltea la primera
            current := list.Length && AltTabRoot(list[1]) = active
            if list.Length < (current ? 2 : 1) {
                return
            }
            idx := current || dir < 0 ? 0 : -1   ; -1 vale: el primer paso lo lleva a 0
            built := true
        } finally {
            if !built   ; un error o una lista corta no dejan flechas y Esc capturados
                AltTabOpened := false
        }
    }
    idx := Mod(idx + dir + list.Length, list.Length)
    ids := ''
    for hwnd in list
        ids .= (ids ? ',' : '') hwnd
    SetTimer(AltTabRelease, 30)   ; antes de dibujar: si la shell falla, soltar Alt cierra igual
    shown := ShellIsland('switcher.show', ',"params":{"windows":[' ids '],"index":' idx '}')
}

; hwnds de la usada más recientemente a la más vieja
AltTabHistory() {
    static history := []
    return history
}

; El historial y la lista se ordenan por la dueña raíz: formularios y diálogos de una app son una sola entrada.
AltTabRoot(hwnd) {
    while owner := DllCall('user32\GetWindow', 'ptr', hwnd, 'uint', 4, 'ptr')
        hwnd := owner
    return hwnd
}

AltTabActive() {
    return AltTabRoot(WinExist('A'))
}

; La ventana que se muestra y se activa. Delphi y Lazarus ponen de raíz una ventana sin área: va el último formulario usado.
AltTabEntry(root, managed) {
    try {
        WinGetPos(, , &w, &h, root)
        popup := DllCall('user32\GetLastActivePopup', 'ptr', root, 'ptr')
        if popup != root && (!w || !h || !(DllCall('user32\IsWindowVisible', 'ptr', root) || managed.Has(root)))
            && (DllCall('user32\IsWindowVisible', 'ptr', popup) || managed.Has(popup))
            && AltTabCandidate(popup, managed.Has(popup))
            return popup
    }
    return root
}

AltTabRemember() {
    hwnd := AltTabActive()
    if !hwnd
        return
    history := AltTabHistory()
    for i, known in history
        if known = hwnd {
            history.RemoveAt(i)
            break
        }
    history.InsertAt(1, hwnd)
    if history.Length > 128
        history.Pop()
}

; Primero las usadas, en orden de uso; las que nunca tuvieron el foco quedan después en el orden en que llegaron.
AltTabOrder(candidates, history) {
    left := Map(), ordered := []
    for hwnd in candidates
        left[hwnd] := true
    for list in [history, candidates]
        for hwnd in list
            if left.Has(hwnd)
                ordered.Push(hwnd), left.Delete(hwnd)
    return ordered
}

; Alt se consulta en vez de esperar su key-up: un juego o una ventana protegida se lo traga y el conmutador queda abierto.
AltTabRelease() {
    if !(DllCall('user32\GetAsyncKeyState', 'int', 0x12, 'short') & 0x8000)
        AltTabStep(0)
}

; Una ventana oculta la trae la shell: se va a su workspace y recién ahí la enfoca.
AltTabActivate(hwnd) {
    if !DllCall('user32\IsWindow', 'ptr', hwnd)   ; se cerró con Alt apretado
        return
    if !DllCall('user32\IsWindowVisible', 'ptr', hwnd) {
        if (pid := GetShellPid())
            LetForeground(pid)
        ShellIsland('window.focus', ',"params":{"hwnd":' hwnd '}')
        return
    }
    try WinActivate(hwnd)
}

; Ventanas abiertas, incluidas las de otros workspaces de komorebi, de la usada más recientemente a la más vieja.
OpenWindows(active) {
    managed := KomorebiWindows()
    prev := A_DetectHiddenWindows
    DetectHiddenWindows(true)
    list := [], away := [], entries := Map()
    for hwnd in WinGetList() {
        visible := DllCall('user32\IsWindowVisible', 'ptr', hwnd)
        ; las ocultas solo cuentan si son de otro workspace de komorebi
        if hwnd = active || ((visible || managed.Has(hwnd)) && AltTabCandidate(hwnd, managed.Has(hwnd)) && !DllCall('user32\GetWindow', 'ptr', hwnd, 'uint', 4, 'ptr')) {
            entries[hwnd] := AltTabEntry(hwnd, managed)
            (DllCall('user32\IsWindowVisible', 'ptr', entries[hwnd]) ? list : away).Push(hwnd)
        }
    }
    DetectHiddenWindows(prev)
    list.Push(away*)
    ordered := []
    for hwnd in AltTabOrder(list, AltTabHistory())
        ordered.Push(entries[hwnd])
    return ordered
}

; hwnds que komorebi gestiona en cualquier workspace; vacío si no contesta.
KomorebiWindows() {
    global KomorebicExe
    found := Map()
    try {
        if !(json := KomorebiSocket(KomorebiMessage('state'), 1)) {
            tmp := A_Temp '\winarchy-alttab.json'
            if !RunBounded(A_ComSpec ' /c ""' KomorebicExe '" state > "' tmp '""', 1)
                return found
            json := FileRead(tmp)
        }
        pos := 1
        while pos := RegExMatch(json, '"hwnd":\s*(\d+)', &m, pos)
            found[Integer(m[1])] := true, pos += m.Len
    }
    return found
}

; cloaked: las que komorebi oculta así en otro workspace también se listan.
AltTabCandidate(hwnd, cloakedToo := false) {
    try {   ; la ventana puede cerrarse mientras se arma la lista
        if WinGetTitle(hwnd) = '' || (WinGetExStyle(hwnd) & 0x80) && !(WinGetExStyle(hwnd) & 0x40000)
            return false
        DllCall('dwmapi\DwmGetWindowAttribute', 'ptr', hwnd, 'uint', 14, 'int*', &cloaked := 0, 'uint', 4)
        return (cloakedToo || !cloaked) && ProcessNameOf(hwnd) != 'winarchy-shell.exe'
    }
    return false
}

; Una ventana protegida (anti-cheat, otro usuario) niega el nombre de su proceso: nunca es de Winarchy.
ProcessNameOf(hwnd) {
    try return WinGetProcessName(hwnd)
    return ''
}

; --- Helpers -----------------------------------------------------------------
; Ruta completa: no depender del PATH heredado (puede ser anterior a la instalación)
KomorebicExe := FileExist(A_ProgramFiles "\komorebi\bin\komorebic.exe")
    ? A_ProgramFiles "\komorebi\bin\komorebic.exe"
    : "komorebic.exe"

WeztermExe := FileExist(StateDir "\bin\wezterm\wezterm-gui.exe")
    ? StateDir "\bin\wezterm\wezterm-gui.exe"
    : FileExist(A_ProgramFiles "\WezTerm\wezterm-gui.exe")
    ? A_ProgramFiles "\WezTerm\wezterm-gui.exe"
    : "wezterm-gui.exe"
; --config-file explicito: WEZTERM_CONFIG_FILE puede faltar en el entorno heredado (AHK
; arrancado antes de instalar WezTerm) y ahi WezTerm cae a sus defaults, sin theme ni pwsh.
Wezterm(args := '') {
    global WeztermExe, RepoRoot
    ; El hook se traga el Enter y WinActivate puede inyectar Alt: sin otra tecla, Windows toma el Win-up como Win solo y abre Inicio.
    Send('{Blind}{vkE8}')
    DllCall('user32\AllowSetForegroundWindow', 'int', -1)
    Run('"' WeztermExe '" --config-file "' RepoRoot '\config\wezterm\wezterm.lua"' (args ? ' ' args : ''), , , &pid)
    if (pid && hwnd := WinWait('ahk_pid ' pid, , 2)) {
        loop 10 {
            if WinActive('ahk_id ' hwnd) || !WinExist('ahk_id ' hwnd)
                break
            try WinActivate('ahk_id ' hwnd)
            Sleep(30)
        }
    }
}

; false: venció el plazo y se mató el árbol; un komorebi colgado no puede congelar un atajo
RunBounded(command, seconds) {
    Run(command, , 'Hide', &pid)
    if !ProcessWaitClose(pid, seconds)
        return true
    Run('taskkill /T /F /PID ' pid, , 'Hide')   ; con /T cae también el komorebic que sigue esperando
    return false
}

Komorebic(cmd) {
    message := KomorebiMessage(cmd)
    if !(message && KomorebiSocket(message))
        Run('"' KomorebicExe '" ' cmd, , 'Hide')
}

; Los comandos en orden; false si komorebic no terminó a tiempo. Con `wait` vuelve cuando komorebi los atendió.
KomorebiRun(commands, seconds := 2, wait := false) {
    batch := ''
    for cmd in commands {
        if !(message := KomorebiMessage(cmd)) {
            batch := ''
            break
        }
        batch .= message '`n'
    }
    if (batch && (KomorebiSocket(batch, wait ? seconds : 0, , &sent) || sent))   ; ya enviados no se repiten, aunque no conteste
        return true
    for cmd in commands
        if !RunBounded('"' KomorebicExe '" ' cmd, seconds)
            return false
    return true
}

; Lo que komorebic manda por el socket para ese comando; vacío si no está en la tabla.
KomorebiMessage(cmd) {
    static types := Map(
        'cycle-focus', 'CycleFocusWindow', 'cycle-monitor', 'CycleFocusMonitor', 'cycle-move', 'CycleMoveWindow',
        'cycle-move-to-monitor', 'CycleMoveContainerToMonitor', 'cycle-move-workspace-to-monitor', 'CycleMoveWorkspaceToMonitor',
        'cycle-send-to-monitor', 'CycleSendContainerToMonitor', 'cycle-stack', 'CycleStack', 'cycle-workspace', 'CycleFocusWorkspace',
        'flip-layout', 'FlipLayout', 'focus', 'FocusWindow', 'focus-last-workspace', 'FocusLastWorkspace', 'focus-monitor', 'FocusMonitorNumber',
        'focus-monitor-at-cursor', 'FocusMonitorAtCursor', 'focus-stack-window', 'FocusStackWindow', 'focus-workspace', 'FocusWorkspaceNumber',
        'minimize', 'Minimize', 'move', 'MoveWindow', 'move-to-monitor', 'MoveContainerToMonitorNumber',
        'move-to-workspace', 'MoveContainerToWorkspaceNumber', 'move-workspace-to-monitor', 'MoveWorkspaceToMonitorNumber',
        'promote', 'Promote', 'promote-focus', 'PromoteFocus', 'quick-load-resize', 'QuickLoad', 'quick-save-resize', 'QuickSave',
        'resize-axis', 'ResizeWindowAxis', 'resize-delta', 'ResizeDelta', 'resize-edge', 'ResizeWindowEdge', 'retile', 'Retile',
        'send-to-workspace', 'SendContainerToWorkspaceNumber', 'stack', 'StackWindow', 'stack-all', 'StackAll', 'state', 'State',
        'toggle-float', 'ToggleFloat', 'toggle-lock', 'ToggleLock', 'toggle-maximize', 'ToggleMaximize', 'toggle-monocle', 'ToggleMonocle',
        'toggle-mouse-follows-focus', 'ToggleMouseFollowsFocus', 'toggle-pause', 'TogglePause', 'toggle-transparency', 'ToggleTransparency',
        'toggle-window-container-behaviour', 'ToggleWindowContainerBehaviour', 'toggle-workspace-layer', 'ToggleWorkspaceLayer',
        'unstack', 'UnstackWindow', 'unstack-all', 'UnstackAll', 'workspace-layout', 'WorkspaceLayout', 'workspace-tiling', 'WorkspaceTiling')
    words := StrSplit(cmd, ' ')
    if !types.Has(words[1])
        return ''
    content := ''
    Loop words.Length - 1 {
        word := words[A_Index + 1]
        content .= (A_Index > 1 ? ',' : '') (IsInteger(word) ? word : word = 'enable' ? 'true' : word = 'disable' ? 'false'
            : word = 'bsp' ? '"BSP"' : '"' StrReplace(StrTitle(StrReplace(word, '-', ' ')), ' ') '"')
    }
    if words.Length > 2
        content := '[' content ']'
    return '{"type":"' types[words[1]] '"' (words.Length > 1 ? ',"content":' content : '') '}'
}

; Un mensaje por línea y todos en una conexión: komorebi atiende cada conexión en su propio hilo y entre dos no hay orden.
; Sin `seconds` devuelve si salieron; con `seconds`, la respuesta. Vacío = no se pudo, y se usa komorebic.exe.
KomorebiSocket(text, seconds := 0, path := '', &sent := false) {
    sent := false
    static ready := DllCall('LoadLibrary', 'str', 'ws2_32', 'ptr') && !DllCall('ws2_32\WSAStartup', 'ushort', 0x202, 'ptr', Buffer(512))
    if !ready || (s := DllCall('ws2_32\socket', 'int', 1, 'int', 1, 'int', 0, 'ptr')) = -1   ; AF_UNIX, SOCK_STREAM
        return ''
    try {
        address := Buffer(110, 0), NumPut('ushort', 1, address)
        StrPut(path || EnvGet('LOCALAPPDATA') '\komorebi\komorebi.sock', address.Ptr + 2, 108, 'UTF-8')
        if DllCall('ws2_32\connect', 'ptr', s, 'ptr', address, 'int', address.Size)
            return ''
        size := StrPut(text, 'UTF-8') - 1, data := Buffer(size + 1), StrPut(text, data, 'UTF-8')
        if DllCall('ws2_32\send', 'ptr', s, 'ptr', data, 'int', size, 'int', 0) != size
            return ''
        sent := true
        DllCall('ws2_32\shutdown', 'ptr', s, 'int', 1)
        if !seconds
            return true
        reply := Buffer(1 << 20), used := 0, deadline := A_TickCount + seconds * 1000
        poll := Buffer(16, 0), NumPut('ptr', s, 'short', 0x100, poll)   ; POLLRDNORM
        loop {
            if !DllCall('ws2_32\WSAPoll', 'ptr', poll, 'uint', 1, 'int', 15) {
                if A_TickCount > deadline
                    return ''
                Sleep(-1)   ; las demás teclas no esperan a komorebi
                continue
            }
            if used = reply.Size
                reply.Size *= 2
            got := DllCall('ws2_32\recv', 'ptr', s, 'ptr', reply.Ptr + used, 'int', reply.Size - used, 'int', 0)
            if got < 0
                return ''
            if !got
                return StrGet(reply, used, 'UTF-8')
            used += got
        }
    } finally DllCall('ws2_32\closesocket', 'ptr', s)
}

; komorebi no sigue al mouse en un escritorio vacío: sin esto SUPER+N cae en el monitor del
; último foco y no en el que se está mirando.
FocusWorkspace(index) {
    KomorebiRun(['focus-monitor-at-cursor', 'focus-workspace ' index], 1)
}

; Estado vivo de komorebi como objeto JS; `first` es un comando de komorebic a correr antes.
KomorebiState(first := '') {
    global KomorebicExe
    static calls := 0
    ask := first ? KomorebiMessage(first) : ''
    if (!first || ask) && (json := KomorebiSocket((ask ? ask '`n' : '') KomorebiMessage('state'), 2))   ; en pausa komorebi corta antes del estado
        return ParseJson(json)
    tmp := A_Temp '\winarchy-state-' (++calls) '.json'   ; un atajo puede interrumpir a otro que está leyendo
    try {
        if !RunBounded(A_ComSpec ' /c "' (first ? '"' KomorebicExe '" ' first ' & ' : '') '"' KomorebicExe '" state > "' tmp '""', 2)
            throw Error('komorebi did not answer')
        return ParseJson(FileRead(tmp))
    } finally {
        try FileDelete(tmp)
    }
}

ParseJson(text) {
    doc := ComObject('htmlfile')
    doc.write('<meta http-equiv="X-UA-Compatible" content="IE=edge">')
    return doc.parentWindow.JSON.parse(text)
}

; Como Hyprland `l/r/u/d`: corre `cmd <índice>` sobre el monitor más cercano de ese lado del
; enfocado; si de ese lado no hay ninguno, no hace nada.
MonitorToward(dir, cmd) {
    try {
        mons := KomorebiState().monitors
        cur := mons.elements.%mons.focused%.size   ; right/bottom son ancho/alto
        cx := cur.left + cur.right / 2, cy := cur.top + cur.bottom / 2
        best := -1, bestDist := 0
        Loop mons.elements.length {
            i := A_Index - 1
            if (i = mons.focused)
                continue
            s := mons.elements.%i%.size
            dx := s.left + s.right / 2 - cx, dy := s.top + s.bottom / 2 - cy
            along := dir = 'l' ? -dx : dir = 'r' ? dx : dir = 'u' ? -dy : dy
            across := (dir = 'l' || dir = 'r') ? Abs(dy) : Abs(dx)
            if (along <= 0 || across > along)   ; fuera del cono de 45° de esa dirección
                continue
            if (best < 0 || along < bestDist)
                best := i, bestDist := along
        }
        if (best >= 0)
            Komorebic(cmd ' ' best)
    }
}

; komorebi solo tiene un paso de resize global (50): se cambia para este resize y se restaura.
ResizeStep(args, delta) {
    KomorebiRun(['resize-delta ' delta, 'resize-axis ' args], , true)
    KomorebiRun(['resize-delta 50'])   ; aparte: komorebi corta la conexión en el primer comando que falla
}

; Como Hyprland `e+1`: salta los workspaces vacios. wrap=false (la rueda) se detiene en los extremos.
CycleOccupied(dir, wrap := true) {
    static last := 0
    if (A_TickCount - last < 120)   ; una rueda libre manda varios eventos por gesto
        return
    last := A_TickCount
    try {
        state := KomorebiState('focus-monitor-at-cursor')
        wss := state.monitors.elements.%state.monitors.focused%.workspaces
        n := wss.elements.length, cur := wss.focused
        Loop n - 1 {
            i := cur + dir * A_Index
            if (wrap)
                i := Mod(i + n, n)
            else if (i < 0 || i >= n)
                return
            w := wss.elements.%i%
            if (w.containers.elements.length || w.floating_windows.elements.length || IsObject(w.monocle_container) || IsObject(w.maximized_window)) {
                Komorebic('focus-workspace ' i)
                return
            }
        }
    } catch {
        Komorebic('cycle-workspace ' (dir > 0 ? 'next' : 'previous'))   ; sin estado legible, el ciclo plano
    }
}

; Un workspace con `tile` apagado no se reacomoda: es el floating de Windows. El ciclo va
; tiling, scrolling, floating como Omarchy, y el modo se guarda para sobrevivir un reinicio.
WorkspaceModeOf(ws) {
    if !ws.tile
        return 'floating'
    try return ws.layout.Default = 'Scrolling' ? 'scrolling' : 'tiling'
    return 'tiling'
}

; monitor: índice de komorebi; vacío = el que está bajo el cursor
CycleWorkspaceMode(dir := 1, monitor := '') {
    static last := 0, modes := ['tiling', 'scrolling', 'floating']
    if (A_TickCount - last < 150)
        return
    last := A_TickCount
    try {
        cur := WorkspaceModeOf(FocusedWorkspace(&m, &w, true, monitor))
        at := 1
        for i, name in modes {
            if (name = cur)
                at := i
        }
        SetWorkspaceMode(modes[Mod(at - 1 + dir + 3, 3) + 1], , m, w)
    }
}

; Estado del workspace enfocado del monitor bajo el cursor; m y w salen por referencia.
FocusedWorkspace(&m, &w, atCursor := true, monitor := '') {
    state := KomorebiState(monitor != '' ? 'focus-monitor ' monitor : atCursor ? 'focus-monitor-at-cursor' : '')
    m := state.monitors.focused
    wss := state.monitors.elements.%m%.workspaces
    w := wss.focused
    return wss.elements.%w%
}

; En un workspace deslizante (scrolling) izquierda/derecha recorre las columnas del propio workspace: komorebi, al llegar al borde, saltaría al monitor vecino.
; Se lee el workspace del foco real (no el del cursor) y, ante cualquier fallo, se cae al comando espacial de siempre.
HorizontalNav(verb, dir) {
    try {
        if (WorkspaceModeOf(FocusedWorkspace(&m, &w, false)) = 'scrolling') {
            Komorebic('cycle-' verb ' ' (dir = 'left' ? 'previous' : 'next'))
            return
        }
    }
    Komorebic(verb ' ' dir)
}

; layout vacío = BSP. Sin w actúa sobre el workspace enfocado de m, o del monitor bajo el cursor.
SetWorkspaceMode(mode, layout := '', m := '', w := '') {
    if (w = '')
        FocusedWorkspace(&m, &w, true, m)
    ApplyMode(m, w, mode = 'floating' ? ['workspace-tiling ' m ' ' w ' disable']
        : ['workspace-layout ' m ' ' w ' ' (layout ? layout : mode = 'scrolling' ? 'scrolling' : 'bsp'), 'workspace-tiling ' m ' ' w ' enable', 'retile'])
}

ApplyMode(m, w, commands, again := true) {
    static repeats := Map()
    at := A_Now
    if (again && repeats.Has(m ' ' w))
        SetTimer(repeats[m ' ' w], 0)
    if !KomorebiRun(commands)
        return WLog('komorebi did not answer: ' commands[1])
    SetTimer(PersistWorkspaceModes, -600)   ; una ráfaga de ciclos guarda una sola vez
    if !again
        return
    SetTimer(repeats[m ' ' w] := RepeatMode.Bind(m, w, commands, at), -4000)
}

; komorebi relee komorebi.json ~2 s después de escrito y pisa el modo elegido en el medio: si se escribió alrededor de esa elección, se repite.
; shortcut: un `winarchy layout apply` a mano dentro de los 10 s de la elección también se pisa; distinguirlo si alguien lo usa así
RepeatMode(m, w, commands, at) {
    try {
        written := FileGetTime(RepoRoot '\config\komorebi\komorebi.json')
        if (DateDiff(A_Now, written, 'Seconds') < 3)
            SetTimer(, -3000)   ; recién escrito: komorebi todavía no lo releyó
        else if (DateDiff(written, at, 'Seconds') >= -3)
            ApplyMode(m, w, commands, false)
        else if (DateDiff(A_Now, at, 'Seconds') < 10)
            SetTimer(, -3000)   ; un comando lento puede haber leído el modo anterior y escribir después
    }
}

; al reactivar no se pasa layout: el workspace conserva el que tenía
ToggleWorkspaceTiling() {
    try {
        if FocusedWorkspace(&m, &w, false).tile
            return SetWorkspaceMode('floating', , m, w)
        ApplyMode(m, w, ['workspace-tiling ' m ' ' w ' enable', 'retile'])
    }
}

PersistWorkspaceModes() {
    Winarchy('mode save', false)
}

; WM_CLOSE to the active window, never to the desktop or taskbar.
CloseWindow() {
    if !(hwnd := WinExist('A'))
        return
    try {
        if WinGetClass(hwnd) ~= '^(Progman|WorkerW|Shell_TrayWnd|Shell_SecondaryTrayWnd)$'
            || ProcessNameOf(hwnd) ~= '^(yasb|winarchy-shell)\.exe$'
            return
        ; WezTerm tarda 2-4 s en cerrar (apaga los procesos del pane); oculta primero para que
        ; el tiling reaccione al instante. Seguro: window_close_confirmation = NeverPrompt.
        if ProcessNameOf(hwnd) = 'wezterm-gui.exe'
            WinHide(hwnd)
        PostMessage(0x0010, 0, 0, , hwnd)
    }
}

; Super+drag, driven by komorebi commands: AHK swallows the click, so the system
; move/size loops (and komorebi's own drag handling) never see the button held.
; Move: the window follows the cursor, then swaps with the tile it was dropped on.
; Resize: grab near an edge or corner, the drop distance becomes a resize-edge.
WindowDrag(move, held := 0) {
    global DragReleased
    DragReleased := false   ; antes de todo: una suelta temprana tiene que quedar anotada
    MarkWinChord()
    ; AHK loses the Win key-up while an elevated or anti-cheat window has focus; without this
    ; every click stays swallowed as Super+drag.
    if !GetKeyState('LWin', 'P') && !GetKeyState('RWin', 'P') {
        button := move ? 'LButton' : 'RButton'
        ; ya soltado: un down solo dejaría el botón apretado hasta el próximo clic
        Send('{Blind}{vkE8}{LWin up}{RWin up}' (DragReleased ? '{' button '}' : '{' button ' down}'))
        return
    }
    CoordMode('Mouse', 'Screen')
    MouseGetPos(&x, &y, &under)
    hwnd := DllCall('user32\GetAncestor', 'ptr', under, 'uint', 2, 'ptr')
    t0 := A_TickCount
    held := held || (() => !DragReleased && A_TickCount - t0 < 30000)
    if !hwnd || WinGetMinMax(hwnd) = 1 || !DragTarget(hwnd) {
        while held()
            Sleep(10)
        return
    }
    try WinActivate(hwnd), WinWaitActive(hwnd, , 0.5)
    if !WinExist(hwnd) {                          ; closed between the click and the drag
        while held()
            Sleep(10)
        return
    }
    move ? DragMove(hwnd, x, y, held) : DragResize(hwnd, x, y, held)
}

; AHK swallows the click, so the release is read from pass-through hotkeys instead of key state.
DragReleased := true
*~LButton Up::DragRelease()
*~RButton Up::DragRelease()
DragRelease() {
    global DragReleased := true
}

; A real, visible app window: not the desktop, taskbar, bar or a tool window.
DragTarget(hwnd) {
    return (WinGetStyle(hwnd) & 0x10000000) && !(WinGetExStyle(hwnd) & 0x80)
        && WinGetMinMax(hwnd) != -1
        && !(WinGetClass(hwnd) ~= '^(Progman|WorkerW|Shell_TrayWnd|Shell_SecondaryTrayWnd)$')
        && !(ProcessNameOf(hwnd) ~= '^(yasb|winarchy-shell)\.exe$')
}

; Floating workspace (tile off) or a floating window: there is no tile to swap with or snap back
; to, so the window keeps where it was dropped. Unreadable state falls back to the tiled path.
DragIsFree(hwnd) {
    try {
        ws := FocusedWorkspace(&m, &w)
        if !ws.tile
            return true
        floats := ws.floating_windows.elements
        Loop floats.length {
            if (floats.%A_Index - 1%.hwnd = hwnd)
                return true
        }
    }
    return false
}

DragMove(hwnd, x0, y0, held) {
    WinGetPos(&wx, &wy, &ww, &wh, hwnd)
    SetWinDelay(-1)
    DllCall('winmm\timeBeginPeriod', 'uint', 1)    ; Sleep(1) otherwise rounds up to ~15 ms
    px := x0, py := y0
    try while held() {
        MouseGetPos(&x, &y)
        if (x != px || y != py) {
            px := x, py := y
            DllCall('user32\SetWindowPos', 'ptr', hwnd, 'ptr', 0, 'int', wx + x - x0, 'int', wy + y - y0, 'int', 0, 'int', 0, 'uint', 0x4015)   ; NOSIZE | NOZORDER | NOACTIVATE | ASYNCWINDOWPOS
        }
        Sleep(1)
    } finally DllCall('winmm\timeEndPeriod', 'uint', 1)
    if DragIsFree(hwnd)
        return
    DllCall('user32\SetWindowPos', 'ptr', hwnd, 'ptr', 0, 'int', wx, 'int', wy, 'int', 0, 'int', 0, 'uint', 0x4015)
    back := A_TickCount + 500   ; es asíncrono: sin esperar, la propia ventana sigue bajo el cursor y no hay intercambio
    loop {
        Sleep(10)
        WinGetPos(&cx, &cy, , , hwnd)
    } until (cx = wx && cy = wy) || A_TickCount > back
    MouseGetPos(&x, &y, &under)                  ; what is visible under the cursor once the window is back
    t := DllCall('user32\GetAncestor', 'ptr', under, 'uint', 2, 'ptr')
    while t && ProcessNameOf(t) = 'komorebi.exe' {   ; focus borders overhang the tile; look through them
        loop {
            t := DllCall('user32\GetWindow', 'ptr', t, 'uint', 2, 'ptr')   ; GW_HWNDNEXT
            if !t
                break
            WinGetPos(&tx, &ty, &tw, &th, t)
            if (WinGetStyle(t) & 0x10000000) && x >= tx && x < tx + tw && y >= ty && y < ty + th
                break
        }
    }
    if !t || t = hwnd || !DragTarget(t)
        return                                   ; dropped on itself: stay put
    WinGetPos(&tx, &ty, &tw, &th, t)
    dx := tx + tw // 2 - (wx + ww // 2), dy := ty + th // 2 - (wy + wh // 2)
    Komorebic('move ' (Abs(dx) >= Abs(dy) ? (dx < 0 ? 'left' : 'right') : (dy < 0 ? 'up' : 'down')))
}

DragResize(hwnd, x0, y0, held) {
    WinGetPos(&wx, &wy, &ww, &wh, hwnd)
    col := Min(Max((x0 - wx) * 3 // ww, 0), 2), row := Min(Max((y0 - wy) * 3 // wh, 0), 2)
    skipX := col = 1 && row != 1, skipY := row = 1 && col != 1
    DllCall('winmm\timeBeginPeriod', 'uint', 1)
    px := x0, py := y0
    try while held() {                              ; live preview: the window follows the grabbed edge
        MouseGetPos(&x, &y)
        if (x != px || y != py) {
            px := x, py := y
            dx := skipX ? 0 : x - x0, dy := skipY ? 0 : y - y0
            nx := col = 0 ? wx + dx : wx, nw := Max(col = 0 ? ww - dx : ww + dx, 200)
            ny := row = 0 ? wy + dy : wy, nh := Max(row = 0 ? wh - dy : wh + dy, 150)
            DllCall('user32\SetWindowPos', 'ptr', hwnd, 'ptr', 0, 'int', nx, 'int', ny, 'int', nw, 'int', nh, 'uint', 0x4014)   ; NOZORDER | NOACTIVATE | ASYNCWINDOWPOS
        }
        Sleep(1)
    } finally DllCall('winmm\timeEndPeriod', 'uint', 1)
    if DragIsFree(hwnd)
        return
    MouseGetPos(&x, &y)
    dx := x - x0, dy := y - y0
    resized := false
    for axis in [[dx, col = 0 ? 'left' : 'right', skipX], [dy, row = 0 ? 'up' : 'down', skipY]] {
        d := axis[1], edge := axis[2]
        if axis[3] || Abs(d) < 20
            continue
        grows := (edge = 'left' || edge = 'up') ? d < 0 : d > 0
        resized := true, KomorebiRun(['resize-delta ' Abs(d) * 2, 'resize-edge ' edge (grows ? ' increase' : ' decrease')], , true)   ; komorebi moves the shared edge by half the delta
    }
    if resized
        KomorebiRun(['resize-delta 50'])
    else
        DllCall('user32\SetWindowPos', 'ptr', hwnd, 'ptr', 0, 'int', wx, 'int', wy, 'int', ww, 'int', wh, 'uint', 0x4014)
}

; ShareX directo: como Komorebic(), evita el spawn de pwsh + Import-Module completo del
; módulo (24 archivos) que paga `winarchy screenshot` por cada hotkey de captura.
ShareXExe := FileExist(A_ProgramFiles "\ShareX\ShareX.exe")
    ? A_ProgramFiles "\ShareX\ShareX.exe"
    : (FileExist(EnvGet('ProgramFiles(x86)') "\ShareX\ShareX.exe") ? EnvGet('ProgramFiles(x86)') "\ShareX\ShareX.exe" : "")

Sharex(action) {
    global ShareXExe
    if !ShareXExe {
        Notice(WinarchyText('ShareX is not installed') ' (winget install ShareX.ShareX)')
        return
    }
    Run('"' ShareXExe '" -' action, , 'Hide')
}

Winarchy(args, notify := true) {
    DllCall('user32\AllowSetForegroundWindow', 'int', -1)
    cli := FileExist(WinarchyExe) ? '"' WinarchyExe '" ' : 'pwsh.exe -NoLogo -NoProfile -ExecutionPolicy Bypass -File "' WinarchyPs1 '" '
    Run(cli args (notify ? ' --notify' : ''), , 'Hide')
}

WinarchyTerminal(args) {
    Wezterm('start -- pwsh.exe -NoLogo -NoProfile -ExecutionPolicy Bypass -File "' WinarchyPs1 '" ' args ' --pause')
}

FlowWindow := 'Flow.Launcher ahk_exe Flow.Launcher.exe'

WLog(text) {
    path := StateDir '\winarchy.log'
    try if FileGetSize(path) > 524288
        FileMove(path, path '.1', true)
    try FileAppend(FormatTime(, 'yyyy-MM-dd HH:mm:ss') '.' A_MSec ' ahk ' text '`n', path, 'UTF-8-RAW')
}

; sin diálogo, que deja trabado el atajo o el timer; durante el arranque se sigue, o quedarían sin registrar timers y menús
LogAhkError(err, mode) {
    try WLog('ERROR ' (IsObject(err) ? err.Message ' ' err.Extra ' @ ' err.File ':' err.Line : String(err)))
    return mode = 'ExitApp' ? 0 : mode = 'Return' && !AhkStarted ? -1 : 1
}

; Dónde quedó el lanzador y dónde estaba el mouse: para diagnosticar una ventana fuera de la vista.
LogFlowPlacement(hwnd) {
    try {
        WinGetPos(&x, &y, &w, &h, 'ahk_id ' hwnd)
        CoordMode('Mouse', 'Screen')
        MouseGetPos(&mx, &my)
        WLog('flow shown at ' x ',' y ' ' w 'x' h ' mouse ' mx ',' my ' minmax ' WinGetMinMax('ahk_id ' hwnd))
    }
}

; con borde redimensionable es una app maximizada, no un juego
FullscreenInFront() {
    try return CoversMonitor(front := WinExist('A')) && !(WinGetStyle(front) & 0x40000)
    return false
}

ToggleFlow(*) {
    ; Reusa el hotkey nativo de Flow (Alt+Space) para mostrar/ocultar su ventana ya
    ; existente, en vez de relanzar el exe.
    global FlowWindow
    flow := EnvGet('LOCALAPPDATA') '\FlowLauncher\Flow.Launcher.exe'
    if !FileExist(flow)
        return 0
    ; no se abre sobre un juego o video a pantalla completa; si ya está abierto, sí se puede cerrar
    if !WinExist(FlowWindow) && FullscreenInFront() {
        WLog('flow skipped: fullscreen window in front')
        return 0
    }
    if ProcessExist('Flow.Launcher.exe') {
        hwnd := WinExist(FlowWindow)
        if !hwnd || WinActive('ahk_id ' hwnd) {
            Send('!{Space}')   ; sin {Blind}: un Win-up crudo con Win apretada abre el menú Inicio
            if hwnd
                return 0
            hwnd := WinWait(FlowWindow, , 2)
        }
        if !hwnd {
            WLog('flow did not show after Alt+Space')
            return 0
        }
        if WinGetMinMax('ahk_id ' hwnd) = -1
            WinRestore('ahk_id ' hwnd)
        SetTimer(LogFlowPlacement.Bind(hwnd), -300)
        loop 10 {
            if !DllCall('user32\IsWindow', 'ptr', hwnd)
                return 0
            try WinActivate('ahk_id ' hwnd)
            if WinActive('ahk_id ' hwnd)
                return hwnd
            Sleep(30)
        }
        WLog('flow did not take the foreground after Alt+Space')
        return 0
    }
    ; Cold start: todavía no hay proceso corriendo (recién logueado), así que tampoco
    ; hay hotkey de Flow registrado — acá sí hace falta lanzar el exe.
    Run('"' flow '"')
    ; Tras el logon Flow sigue indexando programas y tarda bastante más que los 2 s que
    ; esperábamos antes: se vencía el WinWait, no se activaba nada y la primera pulsación
    ; del día se sentía muerta.
    hwnd := WinWait(FlowWindow, , 5)
    if !hwnd {
        WLog('flow did not show after cold start')
        return 0
    }
    SetTimer(LogFlowPlacement.Bind(hwnd), -300)
    ; La instancia en background no siempre puede tomar el foreground (lock de Windows):
    ; reintentar la activación hasta que el foco quede realmente en el query box.
    loop 10 {
        if !WinExist('ahk_id ' hwnd)
            return 0
        try WinActivate('ahk_id ' hwnd)
        if WinActive('ahk_id ' hwnd)
            return hwnd
        Sleep(30)
    }
    return 0
}

; Flow with a plugin keyword preloaded ("f " files).
ToggleFlowScoped(prefix) {
    if !ToggleFlow()
        return
    Sleep(50)
    Send('^a')
    SendText(prefix)
}

; Sin la shell: Flow si el usuario lo tiene, o la paleta.
FallbackLauncher(prefix := '', *) {
    if FileExist(EnvGet('LOCALAPPDATA') '\FlowLauncher\Flow.Launcher.exe')
        return prefix = '' ? ToggleFlow() : ToggleFlowScoped(prefix)
    mode := prefix = '' ? 'all' : 'files'
    if !PalClosed(mode) && !FullscreenInFront()
        OpenPalette(WindowTarget(), false, mode)
}

DefaultBrowser() {
    try {
        progId := RegRead('HKCU\Software\Microsoft\Windows\Shell\Associations\UrlAssociations\http\UserChoice', 'ProgId')
        cmd := RegRead('HKCR\' progId '\shell\open\command')
        exe := RegExReplace(cmd, '^"([^"]+)".*$', '$1')
        if FileExist(exe)
            return exe
    }
    return 'msedge.exe'
}

; terminals keep Ctrl+C / Ctrl+V for the shell: their clipboard is on Ctrl+Shift
InTerminal() {
    return WinActive('ahk_exe wezterm-gui.exe') || WinActive('ahk_exe WindowsTerminal.exe')
}

WebApp(url) {
    ; ventana propia sin chrome de browser (--app=, Chromium); Firefox abre pestaña
    Run('"' DefaultBrowser() '" --app=' url)
}

LaunchMusic() {
    spotify := EnvGet('APPDATA') '\Spotify\Spotify.exe'
    if FileExist(spotify)
        Run('"' spotify '"')
    else
        WebApp('https://music.youtube.com')
}

LaunchObsidian() {
    exe := EnvGet('LOCALAPPDATA') '\Obsidian\Obsidian.exe'
    if FileExist(exe)
        Run('"' exe '"')
    else
        Notice(WinarchyText('Obsidian is not installed'))
}

; --- System / power actions (SUPER+Esc) --------------------------------------------
LockWorkstation() {
    Run('rundll32.exe user32.dll,LockWorkStation', , 'Hide')
}

SleepSystem() {
    ; rundll32 no pasa los tres argumentos y con hibernación activa terminaba hibernando
    DllCall('powrprof\SetSuspendState', 'char', 0, 'char', 0, 'char', 0)
}

HibernateSystem() {
    Run('shutdown.exe /h', , 'Hide')
}

SwitchUserSystem() {
    ; desconecta la sesión sin cerrarla: la pantalla de inicio de sesión permite entrar con otra cuenta
    DllCall('wtsapi32\WTSDisconnectSession', 'ptr', 0, 'uint', 0xFFFFFFFF, 'int', 0)
}

; DisplaySwitch.exe no abre su panel sin Explorer: SetDisplayConfig cambia la topología directo
ProjectDisplay(topology) {
    if code := DllCall('user32\SetDisplayConfig', 'uint', 0, 'ptr', 0, 'uint', 0, 'ptr', 0, 'uint', 0x80 | topology, 'int')
        WLog('projection ' topology ' error ' code)
}

ProjectItems() {
    return [
        {text:'PC screen only',     action:(*)=>ProjectDisplay(1)},
        {text:'Duplicate',          action:(*)=>ProjectDisplay(2)},
        {text:'Extend',             action:(*)=>ProjectDisplay(4)},
        {text:'Second screen only', action:(*)=>ProjectDisplay(8)} ]
}

SignOutSystem() {
    Run('shutdown.exe /l', , 'Hide')
}

RestartSystem() {
    PowerOff(0x4, '/r')
}

ShutdownSystem() {
    PowerOff(0x8, '/s')
}
; como el menú de Windows: ARSO (0x2000) inicia la sesión bloqueada al prender; las apps solo se reabren (0x80) si el usuario lo pidió
PowerOff(flags, fallback) {
    flags |= 0x2000
    try {
        if RegRead('HKCU\Software\Microsoft\Windows NT\CurrentVersion\Winlogon', 'RestartApps') = 1
            flags |= 0x80
    }
    EnableShutdownPrivilege()
    code := DllCall('advapi32\InitiateShutdownW', 'ptr', 0, 'ptr', 0, 'uint', 0, 'uint', flags, 'uint', 0x80000000, 'uint')
    if !code
        return
    WLog('shutdown refused: InitiateShutdownW=' code)
    ; con otra sesión abierta (1191) o un apagado programado (1190), shutdown.exe fallaría igual sin avisar
    if (code = 1190 || code = 1191)
        Notice(WinarchyText('Windows refused: another user is signed in or a shutdown is pending'))
    else
        Run('shutdown.exe ' fallback ' /t 0', , 'Hide')
}
EnableShutdownPrivilege() {
    if !DllCall('advapi32\OpenProcessToken', 'ptr', DllCall('GetCurrentProcess', 'ptr'), 'uint', 0x28, 'ptr*', &token := 0)
        return false
    DllCall('advapi32\LookupPrivilegeValueW', 'ptr', 0, 'str', 'SeShutdownPrivilege', 'int64*', &luid := 0)
    privileges := Buffer(16, 0)
    NumPut('uint', 1, privileges, 0), NumPut('int64', luid, privileges, 4), NumPut('uint', 2, privileges, 12)
    enabled := DllCall('advapi32\AdjustTokenPrivileges', 'ptr', token, 'int', 0, 'ptr', privileges, 'uint', 0, 'ptr', 0, 'ptr', 0) && !A_LastError
    DllCall('CloseHandle', 'ptr', token)
    return enabled
}

ScreensaverPath() {
    try {
        scr := RegRead('HKCU\Control Panel\Desktop', 'SCRNSAVE.EXE')
        if FileExist(scr)
            return scr
    }
    return ''
}

LaunchScreensaver() {
    if scr := ScreensaverPath()
        Run('"' scr '" /s')
}

; --- Tray ------------------------------------------------------------------------
; Right click and double click open the Winarchy menu; the native tray menu never shows.
if FileExist(RepoRoot "\assets\logo\winarchy.ico")
    try TraySetIcon(RepoRoot "\assets\logo\winarchy.ico")
A_IconTip := "Winarchy"
OnMessage(0x404, TrayNotify)

TrayNotify(wParam, lParam, *) {
    if lParam = 0x203 || lParam = 0x205 {   ; WM_LBUTTONDBLCLK, WM_RBUTTONUP
        SetTimer(ShowMainMenu, -1)
        return 1
    }
}

; --- Menu watcher (puente para el botón de la barra YASB) ----------------------
; YASB (proceso separado) no puede llamar funciones de AHK directamente: el click
; en el widget de la barra toca este flag (mismo patrón que GameFlag) y este
; watcher lo levanta y muestra el menú. Poll rápido porque es una acción de click,
; no algo ocioso de fondo.
SetTimer(MenuWatch, 150)
SetTimer(LanguageWatch, 1000)

; Sin Explorer un TrayTip no se ve: con la shell viva el aviso sale en la isla.
Notice(text) {
    json := JsonText(SubStr(text, 1, 120))
    if GetShellPid() && ShellIsland('island.present', ',"params":{"title":"Winarchy","detail":"' json '","ttl_ms":6000}')
        SetTimer(DismissNotice, -7000)
    else
        TrayTip(text, 'Winarchy')
}

; shortcut: respaldo para una shell que siga corriendo sin ttl_ms tras actualizar; quita la isla que haya, sacarlo una release después
DismissNotice() {
    ShellIsland('island.dismiss')
}

MenuWatch() {
    global MenuFlag, StartFlag, QuickFlag, NotifFlag, NoticeFile, PickerFlag, WindowFlag
    if FileExist(NoticeFile) {
        try {
            text := Trim(FileRead(NoticeFile, 'UTF-8'), ' `t`r`n')
            FileDelete(NoticeFile)
            if text != ''
                Notice(text)
        }
    }
    ; Win+A y Win+N nativos: lo que manda AHK no dispara los hotkeys propios (#a es Ctrl+A) y abre y cierra el panel como la taskbar.
    if FileExist(QuickFlag) {
        try FileDelete(QuickFlag)
        catch
            return
        Send('#a')
    }
    if FileExist(NotifFlag) {
        try FileDelete(NotifFlag)
        catch
            return
        Send('#n')
    }
    if FileExist(StartFlag) {
        try FileDelete(StartFlag)
        catch
            return
        if SessionShellActive()
            FallbackLauncher()
        else
            Send('{LWin}')
    }
    if FileExist(MenuFlag) {
        try FileDelete(MenuFlag)
        catch
            return   ; flag aún tomado por YASB: sin borrarlo, cada tick alternaría abrir/cerrar el menú
        ShowMainMenu()
    }
    if FileExist(PickerFlag) {
        try {
            kind := Trim(FileRead(PickerFlag), ' `t`r`n')
            FileDelete(PickerFlag)
        } catch
            return
        if (kind = 'theme' || kind = 'background')
            OpenPicker(kind)
    }
    if FileExist(WindowFlag) {
        try {
            asked := StrSplit(Trim(FileRead(WindowFlag), ' `t`r`n'), ' ')
            FileDelete(WindowFlag)
        } catch
            return
        info := asked.Length = 2 && IsInteger(asked[1]) ? WindowInfo(Integer(asked[1])) : ''
        if info && info.pid = asked[2]
            OpenMainMenu(info, true)
        else
            Notice(WinarchyText('That window has no options'))
    }
}

; --- Stay awake ---------------------------------------------------------------
ToggleStayAwake() {
    global AwakeFlag
    if FileExist(AwakeFlag) {
        DllCall('SetThreadExecutionState', 'UInt', 0x80000000)   ; ES_CONTINUOUS
        FileDelete(AwakeFlag)
        Notice(WinarchyText('Stay awake') ': ' WinarchyText('Off'))
    } else {
        ; ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED
        DllCall('SetThreadExecutionState', 'UInt', 0x80000003)
        FileAppend('', AwakeFlag)
        Notice(WinarchyText('Stay awake') ': ' WinarchyText('On'))
    }
}

ShowTaskbars() {
    ; una shell matada a la fuerza no devuelve la taskbar que ocultó
    prev := A_DetectHiddenWindows
    DetectHiddenWindows(true)
    for class in ['Shell_TrayWnd', 'Shell_SecondaryTrayWnd']
        for hwnd in WinGetList('ahk_class ' class)
            DllCall('ShowWindow', 'Ptr', hwnd, 'Int', 8)
    DetectHiddenWindows(prev)
}

RunShellRecoveryBridge(timeoutMs := 60000) {
    global RepoRoot, ShellRecoveryBridgeHandle, ShellRecoveryBridgeBusy
    if ShellRecoveryBridgeBusy
        return false
    ShellRecoveryBridgeBusy := true
    try {
        if ShellRecoveryBridgeHandle {
            state := DllCall('WaitForSingleObject', 'ptr', ShellRecoveryBridgeHandle, 'uint', 0, 'uint')
            if state = 0 || state != 0x102 {
                DllCall('CloseHandle', 'ptr', ShellRecoveryBridgeHandle)
                ShellRecoveryBridgeHandle := 0
            }
            return false
        }

        bridge := RepoRoot '\\scripts\\Stop-WinarchySessionShell.ps1'
        command := 'pwsh.exe -NoLogo -NoProfile -ExecutionPolicy Bypass -File "' bridge '" -Root "' RepoRoot '"'
        startup := Buffer(A_PtrSize = 8 ? 104 : 68, 0)
        NumPut('uint', startup.Size, startup)
        processInfo := Buffer(A_PtrSize * 2 + 8, 0)
        commandBuffer := Buffer((StrLen(command) + 1) * 2, 0)
        StrPut(command, commandBuffer, 'UTF-16')
        if !DllCall('CreateProcessW', 'ptr', 0, 'ptr', commandBuffer.Ptr, 'ptr', 0, 'ptr', 0, 'int', false, 'uint', 0x08000000, 'ptr', 0, 'ptr', 0, 'ptr', startup.Ptr, 'ptr', processInfo.Ptr, 'int')
            return false

        handle := NumGet(processInfo, 0, 'ptr')
        DllCall('CloseHandle', 'ptr', NumGet(processInfo, A_PtrSize, 'ptr'))
        ShellRecoveryBridgeHandle := handle
        started := DllCall('GetTickCount64', 'uint64')
        loop {
            state := DllCall('WaitForSingleObject', 'ptr', handle, 'uint', 0, 'uint')
            if state = 0 {
                exitCode := 1
                succeeded := DllCall('GetExitCodeProcess', 'ptr', handle, 'uint*', &exitCode, 'int')
                DllCall('CloseHandle', 'ptr', handle)
                ShellRecoveryBridgeHandle := 0
                return succeeded && exitCode = 0
            }
            if state != 0x102 {
                DllCall('CloseHandle', 'ptr', handle)
                ShellRecoveryBridgeHandle := 0
                return false
            }
            if DllCall('GetTickCount64', 'uint64') - started >= timeoutMs
                return false
            Sleep(25)
        }
    } finally {
        ShellRecoveryBridgeBusy := false
    }
}

QuitStack() {
    global ShellSessionMarker, ShellStatusFile, ShellLogonIdentity, ShellLifecycleStopping, ShellWatchBusy, RepoRoot
    sessionShell := false
    statusValid := false
    if ShellStatusFile && FileExist(ShellStatusFile) {
        try status := StrSplit(Trim(FileRead(ShellStatusFile)), '|')
        catch
            status := []
        if status.Length = 3 && RegExMatch(status[1], '^\d+$') && status[3] = ShellLogonIdentity && status[2] ~= '^[01]$' {
            statusValid := true
            sessionShell := status[2] = '1'
        }
    }
    if !statusValid && ShellSessionMarker && FileExist(ShellSessionMarker) {
        try sessionShell := Trim(FileRead(ShellSessionMarker)) = ShellLogonIdentity
        catch
            sessionShell := false
    }
    shellPid := GetShellPid()
    if sessionShell {
        if ShellLifecycleStopping
            return
        ShellLifecycleStopping := true
        ShellWatchBusy := true
        SetTimer(ShellWatch, 0)
        result := false
        try result := RunShellRecoveryBridge()
        catch as bridgeError
            LogAhkError(bridgeError, 'Exit')
        ShellWatchBusy := false
        if !result {
            ShellLifecycleStopping := false
            SetTimer(ShellWatch, 5000)
            Notice(WinarchyText('Explorer recovery did not finish; Winarchy services are still running.'))
            return
        }
    }
    ; parada ordenada y NO elevada: el shell personalizado entrega el escritorio antes del teardown
    SetTimer(YasbWatch, 0)
    SetTimer(ShellWatch, 0)
    try FileOpen(StateDir '\komorebi-stop', 'w').Close()   ; la shell no lo trata como muerte
    try Komorebic('stop')
    try RunWait('taskkill /IM yasb.exe /F', , 'Hide')
    if !sessionShell {
        ShellIsland('quit')
        if shellPid && ProcessWaitClose(shellPid, 1.5) && GetShellPid() = shellPid {
            try ProcessClose(shellPid)
            ShowTaskbars()
        }
    }
    ExitApp()
}

; --- YASB watchdog --------------------------------------------------------------
; Relaunches YASB after two missed checks; paused while winget runs; gives up after 3 relaunches in 5 min.
YasbcExe := FileExist(A_ProgramFiles "\YASB\yasbc.exe") ? A_ProgramFiles "\YASB\yasbc.exe" : ""
YasbMisses := 0
YasbRelaunches := []
YasbCooldown := 0
BarFile := StateDir "\bar"
if YasbcExe
    SetTimer(YasbWatch, 5000)

YasbWatch() {
    global YasbMisses, YasbRelaunches, YasbCooldown, BarFile
    if FileExist(BarFile) && Trim(FileRead(BarFile)) = 'native'
        return
    if A_TickCount < YasbCooldown
        return
    if ProcessExist('yasb.exe') || ProcessExist('winget.exe') {
        YasbMisses := 0
        return
    }
    if (++YasbMisses < 2)
        return
    YasbMisses := 0
    while YasbRelaunches.Length && A_TickCount - YasbRelaunches[1] > 300000
        YasbRelaunches.RemoveAt(1)
    if (YasbRelaunches.Length >= 3) {
        YasbCooldown := A_TickCount + 600000   ; pausa 10 min y reintenta: una caída pasajera no deja la barra muerta hasta reiniciar AHK
        TrayTip(WinarchyText('The bar keeps crashing; pausing relaunches for 10 min. Run: winarchy doctor'), 'Winarchy')
        return
    }
    YasbRelaunches.Push(A_TickCount)
    EnvSet('YASB_CONFIG_HOME', RepoRoot '\config\yasb')
    Run('"' YasbcExe '" start', , 'Hide')
}
GetShellLogonIdentity() {
    token := 0
    if !DllCall('advapi32\OpenProcessToken', 'ptr', DllCall('GetCurrentProcess', 'ptr'), 'uint', 8, 'ptr*', &token, 'int')
        throw OSError()
    stats := Buffer(56, 0), returned := 0
    ok := DllCall('advapi32\GetTokenInformation', 'ptr', token, 'uint', 10, 'ptr', stats, 'uint', stats.Size, 'uint*', &returned, 'int')
    DllCall('CloseHandle', 'ptr', token)
    if !ok || returned < stats.Size
        throw OSError()
    luid := Buffer(8, 0)
    low := NumGet(stats, 8, 'uint'), high := NumGet(stats, 12, 'uint')
    NumPut('uint', low, luid, 0), NumPut('uint', high, luid, 4)
    data := 0
    if DllCall('secur32\LsaGetLogonSessionData', 'ptr', luid, 'ptr*', &data, 'int') || !data
        throw Error('Could not read the current Windows logon identity.')
    logonTime := NumGet(data, A_PtrSize = 8 ? 80 : 60, 'int64')
    DllCall('secur32\LsaFreeReturnBuffer', 'ptr', data, 'int')
    if logonTime <= 0
        throw Error('The current Windows logon identity is invalid.')
    return Format('{:08x}{:08x}-{:016x}', high, low, logonTime)
}

; Segundos desde el inicio de sesión; sin identidad cuenta como sesión vieja.
SignInAge() {
    global ShellLogonIdentity
    if !ShellLogonIdentity
        return 86400
    DllCall('GetSystemTimeAsFileTime', 'int64*', &now := 0)
    return (now - Integer('0x' StrSplit(ShellLogonIdentity, '-')[2])) // 10000000
}


; --- Native shell watchdog ----------------------------------------------------------
; Same policy as YasbWatch: two missed checks (a reload restarts it within seconds), at most 3 relaunches in 5 min.
; A check is "missing" (no process) or "hung" (a visible window of it does not answer WM_NULL within 2 s).
ShellMisses := SignInAge() < 60 ? -10 : 0   ; recién iniciada la sesión AHK llega antes que la shell: 50 s más antes de darla por muerta
ShellWatchBusy := false
ShellLifecycleStopping := false
ShellRecoveryAttempted := false
ShellRecoveryBridgeHandle := 0
ShellRecoveryBridgeBusy := false
ShellRelaunches := []
ShellBootUntil := 0
SetTimer(ShellWatch, 5000)
; Sin Explorer nadie ejecuta Run/RunOnce ni Startup: la shell de sesión lo delega acá, una vez por inicio de sesión.
SessionAutostartTries := 0
SetTimer(SessionAutostart, 500)
SessionAutostart() {
    global ShellSessionMarker, ShellLogonIdentity, RepoRoot, SessionAutostartTries
    if ++SessionAutostartTries > 120 {
        SetTimer(SessionAutostart, 0)
        return
    }
    try active := ShellSessionMarker && FileExist(ShellSessionMarker) && Trim(FileRead(ShellSessionMarker)) = ShellLogonIdentity
    catch
        return
    if !active
        return
    SetTimer(SessionAutostart, 0)
    try StartKomorebiEarly()
    catch as komorebiError
        LogAhkError(komorebiError, 'Exit')
    Run('powershell.exe -NoProfile -ExecutionPolicy Bypass -File "' RepoRoot '\scripts\Start-SessionAutostart.ps1" -Identity "' ShellLogonIdentity '"', , 'Hide')
}

; PowerShell tarda más de 10 s en arrancar con el inicio de sesión: komorebi sale de acá y Start-Komorebi.ps1 lo controla y reintenta cuando llega.
StartKomorebiEarly() {
    global RepoRoot, StateDir
    exe := A_ProgramFiles '\komorebi\bin\komorebi.exe', logs := EnvGet('LOCALAPPDATA') '\komorebi', config := RepoRoot '\config\komorebi'
    if SignInAge() > 120 || !FileExist(exe) || !DirExist(logs) || FileExist(config '\komorebi.next.json')
        return
    handle := DllCall('CreateMutexW', 'ptr', 0, 'int', 0, 'str', 'Local\WinarchyKomorebiStart', 'ptr')
    if !handle
        return
    wait := DllCall('WaitForSingleObject', 'ptr', handle, 'uint', 0, 'uint')
    try {
        if wait != 0 && wait != 0x80 || ProcessExist('komorebi.exe')
            return
        for stale in [logs '\komorebi.sock', logs '\komorebi.hwnd.json', StateDir '\game-mode.flag', StateDir '\game-mode-floated']
            try FileDelete(stale)
        out := logs '\komorebi.out.log', err := logs '\komorebi.err.log'
        for file in [out, err]
            try if FileGetSize(file)
                FileMove(file, file '.1', true)
        EnvSet('KOMOREBI_CONFIG_HOME', config)
        ; sin esto Windows le niega el permiso de primer plano y komorebi se cierra
        DllCall('SystemParametersInfoW', 'uint', 0x2001, 'uint', 0, 'ptr', 0, 'uint', 3)
        DllCall('keybd_event', 'uchar', 0x12, 'uchar', 0, 'uint', 0, 'uptr', 0)
        DllCall('keybd_event', 'uchar', 0x12, 'uchar', 0, 'uint', 2, 'uptr', 0)
        RunWait(A_ComSpec ' /c start "" /b "' exe '" --log-level warn > "' out '" 2> "' err '"', , 'Hide')
        WLog('komorebi started ' SignInAge() ' s after sign-in')
    } finally {
        if wait = 0 || wait = 0x80
            DllCall('ReleaseMutex', 'ptr', handle)
        DllCall('CloseHandle', 'ptr', handle)
    }
}

AcquireShellLifecycleMutex() {
    global sessionId
    handle := DllCall('CreateMutexW', 'ptr', 0, 'int', 0, 'str', 'Local\WinarchyShellLifecycle-' sessionId, 'ptr')
    if !handle
        return 0
    wait := DllCall('WaitForSingleObject', 'ptr', handle, 'uint', 0, 'uint')
    if wait != 0 && wait != 0x80 {
        DllCall('CloseHandle', 'ptr', handle)
        return 0
    }
    return handle
}

ReleaseShellLifecycleMutex(handle) {
    if handle {
        DllCall('ReleaseMutex', 'ptr', handle)
        DllCall('CloseHandle', 'ptr', handle)
    }
}

ShellRelaunchInhibited() {
    global StateDir, sessionId, ShellLogonIdentity
    path := StateDir '\shell-relaunch-inhibit-' sessionId
    if !FileExist(path)
        return false
    try return Trim(FileRead(path)) = ShellLogonIdentity
    catch
        return true
}


ReapShellRecoveryBridge() {
    global ShellRecoveryBridgeHandle, ShellRecoveryBridgeBusy
    if !ShellRecoveryBridgeHandle || ShellRecoveryBridgeBusy
        return
    state := DllCall('WaitForSingleObject', 'ptr', ShellRecoveryBridgeHandle, 'uint', 0, 'uint')
    if state != 0x102 {
        DllCall('CloseHandle', 'ptr', ShellRecoveryBridgeHandle)
        ShellRecoveryBridgeHandle := 0
    }
}

ShellWatch() {
    global ShellMisses, ShellRelaunches, ShellBootUntil, ShellStatusFile, ShellSessionMarker, ShellLogonIdentity, sessionId, BarFile, YasbcExe, RepoRoot, ShellWatchBusy, ShellLifecycleStopping, ShellRecoveryAttempted
    ReapShellRecoveryBridge()
    if ShellLifecycleStopping
        return
    try native := FileExist(BarFile) ? Trim(FileRead(BarFile)) = 'native' : !YasbcExe
    catch
        return   ; state\bar is being atomically replaced; check again in 5 s
    if !native {
        ShellMisses := 0
        return
    }
    if ShellRelaunchInhibited() {
        ShellMisses := 0
        ShellBootUntil := 0
        return
    }
    sessionShell := false
    if ShellSessionMarker && FileExist(ShellSessionMarker) {
        try sessionShell := Trim(FileRead(ShellSessionMarker)) = ShellLogonIdentity
        catch
            sessionShell := false
    }
    hadShellState := sessionShell || ShellStatusFile && FileExist(ShellStatusFile)
    pid := 0, statusValid := false, reportedSessionShell := false
    if ShellStatusFile && FileExist(ShellStatusFile) {
        try status := StrSplit(Trim(FileRead(ShellStatusFile)), '|')
        catch
            status := []
        if status.Length = 3 && RegExMatch(status[1], '^\d+$') && status[3] = ShellLogonIdentity && status[2] ~= '^[01]$' {
            statusValid := true
            reportedSessionShell := status[2] = '1'
            try candidate := Integer(status[1])
            catch
                candidate := 0
            candidateSession := 0
            if candidate >= 1 && candidate <= 4294967295 && ProcessExist(candidate) && DllCall('ProcessIdToSessionId', 'uint', candidate, 'uint*', &candidateSession, 'int') && candidateSession = sessionId {
                try if StrLower(ProcessGetName(candidate)) = 'winarchy-shell.exe'
                    pid := candidate
            }
        }
    } else if pid := GetShellPid() {
        ShellMisses := 0
        return
    }
    modeMismatch := sessionShell ? (!statusValid || !reportedSessionShell) : statusValid && reportedSessionShell != sessionShell
    static watchedPid := 0
    if pid != watchedPid {
        watchedPid := pid
        ShellMisses := 0
    }
    if pid {
        if ShellBootUntil = 0
            ShellBootUntil := A_TickCount + 20000
        if !modeMismatch && ShellResponsive(pid) {
            ShellMisses := 0
            ShellBootUntil := 0
            ShellRecoveryAttempted := false
            return
        }
        if !modeMismatch && !WinGetList('ahk_class WinarchyShellPill ahk_pid ' pid).Length && A_TickCount < ShellBootUntil
            return
    }
    ; la shell de sesión colgada se aborta sola en ~40 s y Windows la relanza; Explorer es solo el respaldo
    limit := pid && reportedSessionShell ? 12 : 2
    if (++ShellMisses < limit) || ShellWatchBusy
        return
    ShellWatchBusy := true
    handle := DllCall('CreateMutexW', 'ptr', 0, 'int', 0, 'str', 'Local\WinarchyShellLifecycle-' sessionId, 'ptr')
    if !handle {
        ShellWatchBusy := false
        return
    }
    wait := DllCall('WaitForSingleObject', 'ptr', handle, 'uint', 0, 'uint')
    if wait != 0 && wait != 0x80 {
        DllCall('CloseHandle', 'ptr', handle)
        ShellWatchBusy := false
        return
    }
    recoverSessionShell := false
    try {
        if ShellRelaunchInhibited() {
            ShellMisses := 0
            ShellBootUntil := 0
            return
        }
        sessionShell := false
        if ShellSessionMarker && FileExist(ShellSessionMarker) {
            try sessionShell := Trim(FileRead(ShellSessionMarker)) = ShellLogonIdentity
            catch
                sessionShell := false
        }
        statusValid := false, reportedSessionShell := false
        if ShellStatusFile && FileExist(ShellStatusFile) {
            try status := StrSplit(Trim(FileRead(ShellStatusFile)), '|')
            catch
                status := []
            if status.Length = 3 && RegExMatch(status[1], '^\d+$') && status[3] = ShellLogonIdentity && status[2] ~= '^[01]$' {
                statusValid := true
                reportedSessionShell := status[2] = '1'
            }
        }
        if statusValid && reportedSessionShell
            sessionShell := true
        modeMismatch := sessionShell ? (!statusValid || !reportedSessionShell) : statusValid && reportedSessionShell != sessionShell
        pid := GetShellPid()
        if pid && !modeMismatch && ShellResponsive(pid) {
            ShellMisses := 0
            ShellBootUntil := 0
            ShellRecoveryAttempted := false
            return
        }
        hadShellState := sessionShell || ShellStatusFile && FileExist(ShellStatusFile)
        ShellMisses := 0
        ShellBootUntil := 0
        exe := ''
        for p in [RepoRoot '\state\bin\winarchy-shell.exe', RepoRoot '\shell\target\release\winarchy-shell.exe']
            if FileExist(p) {
                exe := p
                break
            }
        while ShellRelaunches.Length && A_TickCount - ShellRelaunches[1] > 300000
            ShellRelaunches.RemoveAt(1)
        ; una shell de sesión viva pero sin responder no se cierra ni se reemplaza; solo una muerta se relanza
        if sessionShell && (pid || !exe || ShellRelaunches.Length >= 3) {
            if !ShellRecoveryAttempted
                recoverSessionShell := true
        } else if !exe || ShellRelaunches.Length >= 3 {
            static pauseTip := -300000
            if ShellRelaunches.Length >= 3 && A_TickCount - pauseTip >= 300000 {
                pauseTip := A_TickCount
                WLog('shell watch: relaunch paused, the shell keeps crashing')
                TrayTip(WinarchyText('The shell keeps crashing; relaunch paused. Run: winarchy doctor'), 'Winarchy')
            }
        } else {
            if pid {
                try ProcessClose(pid)
                if ProcessExist(pid) {
                    if hadShellState
                        ShowTaskbars()
                    WLog('shell watch: hung shell pid ' pid ' could not be stopped')
                    TrayTip(WinarchyText('The shell is hung and could not be stopped; relaunch paused. Run: winarchy doctor'), 'Winarchy')
                    return
                }
            }
            if !recoverSessionShell {
                if hadShellState && !sessionShell
                    ShowTaskbars()
                ShellRelaunches.Push(A_TickCount)
                WLog('shell watch: relaunch ' ShellRelaunches.Length ' in 5 min (previous pid ' pid ', session shell ' sessionShell ')')
                Run('"' exe '" --root "' RepoRoot '"' (sessionShell ? ' --session-shell' : ''), , 'Hide')
            }
        }
    } finally {
        DllCall('ReleaseMutex', 'ptr', handle)
        DllCall('CloseHandle', 'ptr', handle)
        ShellWatchBusy := recoverSessionShell
    }
    if recoverSessionShell {
        ShellRecoveryAttempted := true
        WLog('shell watch: session shell unresponsive, restoring Explorer')
        ShellLifecycleStopping := true
        ShellWatchBusy := true
        SetTimer(ShellWatch, 0)
        result := false
        try result := RunShellRecoveryBridge()
        catch as bridgeError   ; sin esto el vigilante queda apagado
            LogAhkError(bridgeError, 'Exit')
        ShellLifecycleStopping := false
        ShellWatchBusy := false
        SetTimer(ShellWatch, 5000)
        if !result {
            SetTimer(RetryShellRecovery, -300000)
            Notice(WinarchyText('Automatic Explorer recovery did not finish; retrying in 5 minutes.'))
        }
    }
}

RetryShellRecovery() {
    global ShellRecoveryAttempted
    ShellRecoveryAttempted := false
}

FindSessionProcessPid(exeName, paths) {
    global sessionId
    capacity := 1024
    loop {
        pids := Buffer(capacity * 4, 0), bytes := 0
        if !DllCall('Psapi.dll\EnumProcesses', 'ptr', pids, 'uint', pids.Size, 'uint*', &bytes, 'int')
            return 0
        if bytes < pids.Size
            break
        if capacity >= 262144
            return 0
        capacity *= 2
    }
    ; ProcessExist only returns one match and may select another RDP session.
    Loop (bytes // 4) {
        pid := NumGet(pids, (A_Index - 1) * 4, 'uint')
        candidateSession := 0
        if pid < 1 || !DllCall('ProcessIdToSessionId', 'uint', pid, 'uint*', &candidateSession, 'int') || candidateSession != sessionId
            continue
        try {
            if StrLower(ProcessGetName(pid)) != exeName
                continue
            path := StrLower(ProcessGetPath(pid))
            matchesPath := false
            for candidatePath in paths
                if path = StrLower(candidatePath) {
                    matchesPath := true
                    break
                }
            if !matchesPath
                continue
            return pid
        } catch {
            continue
        }
    }
    return 0
}

GetShellPid() {
    global ShellStatusFile, ShellLogonIdentity, sessionId, RepoRoot
    if !ShellStatusFile || !FileExist(ShellStatusFile)
        return FindSessionProcessPid('winarchy-shell.exe', [RepoRoot '\state\bin\winarchy-shell.exe', RepoRoot '\shell\target\release\winarchy-shell.exe'])
    try status := StrSplit(Trim(FileRead(ShellStatusFile)), '|')
    catch
        return 0
    if status.Length != 3 || !RegExMatch(status[1], '^\d+$') || !(status[2] ~= '^[01]$') || status[3] != ShellLogonIdentity
        return 0
    try pid := Integer(status[1])
    catch
        return 0
    candidateSession := 0
    if pid < 1 || pid > 4294967295 || !ProcessExist(pid) || !DllCall('ProcessIdToSessionId', 'uint', pid, 'uint*', &candidateSession, 'int') || candidateSession != sessionId
        return 0
    try if StrLower(ProcessGetName(pid)) = 'winarchy-shell.exe'
        return pid
    return 0
}

ShellResponsive(pid) {
    prev := A_DetectHiddenWindows
    DetectHiddenWindows(true)
    try {
        for hwnd in WinGetList('ahk_class WinarchyShellPill ahk_pid ' pid) {
            result := 0
            if DllCall('user32\SendMessageTimeoutW', 'ptr', hwnd, 'uint', 0, 'uptr', 0, 'ptr', 0, 'uint', 2, 'uint', 2000, 'ptr*', &result, 'uptr')
                return true
        }
    } finally {
        DetectHiddenWindows(prev)
    }
    return false
}

; --- Monitor watchdog -------------------------------------------------------------
; komorebi can lose a monitor when a display powers off and on, and only a restart brings it
; back. No polling: WM_DISPLAYCHANGE, checked once komorebi had time to reconcile the burst.
OnMessage(0x7E, (*) => (PalClosed('layout'), SetTimer(HealMonitors, -20000)))   ; el menú de layouts guarda un índice de monitor que puede cambiar
; Explorer reiniciado (ocultar o mostrar la taskbar) cambia el área útil sin avisarle a komorebi: WM_SETTINGCHANGE con SPI_SETWORKAREA hace que la relea.
OnMessage(DllCall('RegisterWindowMessage', 'str', 'TaskbarCreated', 'uint'), (*) => SetTimer(RefreshWorkArea, -3000))
OnMessage(0x8000 + 21, (wParam, *) => CycleWorkspaceMode(1, wParam ? wParam - 1 : ''))   ; clic en el modo o en el workspace enfocado de la Isla
OnMessage(0x8000 + 22, (wParam, *) => SetTimer(ShowLayoutMenu.Bind(wParam ? wParam - 1 : ''), -1))   ; clic derecho en la Isla
OnMessage(0x8000 + 26, (*) => SetTimer(ShowIslandMenu, -1))

RefreshWorkArea() {
    if hidden := DllCall('FindWindow', 'str', 'komorebi-hidden', 'ptr', 0, 'ptr')
        DllCall('SendMessageTimeout', 'ptr', hidden, 'uint', 0x1A, 'ptr', 0x2F, 'ptr', 0, 'uint', 2, 'uint', 1000, 'ptr*', 0)   ; Windows no deja encolar este mensaje
}

HealMonitors() {
    global GameModeActive, GameFlag, WinarchyPs1
    if GameModeActive || FileExist(GameFlag) {   ; restarting the tiler under a running game steals its focus
        SetTimer(HealMonitors, -60000)
        return
    }
    code := RunWait('pwsh.exe -NoLogo -NoProfile -ExecutionPolicy Bypass -File "' WinarchyPs1 '" heal-monitors', , 'Hide')
    if (code = 3)
        Notice(WinarchyText('komorebi lost track of a monitor and was restarted; windows were regrouped.'))
    else if (code != 0)
        Notice(WinarchyText('komorebi lost track of a monitor and could not be restarted. Run: winarchy doctor'))
}

; --- Language -------------------------------------------------------------------
; idioma de pantalla, no el formato regional; 0x0A es español
DisplayLocale() => (DllCall('GetUserDefaultUILanguage', 'UShort') & 0x3FF) = 0x0A ? 'es' : 'en'

; `winarchy lang` es el único que escribe state\lang; ausente = automático.
SavedLanguage() {
    saved := ''
    try saved := Trim(FileRead(StateDir '\lang'), ' `t`r`n')
    return saved = 'es' || saved = 'en' ? saved : 'auto'
}

ReadLocale() {
    locale := StrLower(EnvGet('WINARCHY_LANG'))
    if (locale = '')
        locale := SavedLanguage()
    return locale = 'auto' ? DisplayLocale() : locale
}

LanguageWatch() {
    global WinarchyLocale
    locale := ReadLocale()
    if (locale = WinarchyLocale)
        return
    WinarchyLocale := locale
}

WinarchyLanguageItems() {
    saved := SavedLanguage()
    items := [
        {text:WinarchyText('Automatic') ' (' (DisplayLocale() = 'es' ? 'Español' : 'English') ')', action:(*)=>Winarchy('lang auto')},
        {text:'Español', action:(*)=>Winarchy('lang es')},
        {text:'English', action:(*)=>Winarchy('lang en')} ]
    active := items[saved = 'es' ? 2 : saved = 'en' ? 3 : 1]
    active.current := true, active.hint := 'Active'
    return items
}

; --- Menu items (palette menu and tray share them) ---------------------------------
WinarchyText(text) {
    global WinarchyLocale
    static es := Map(
        'The bar keeps crashing; pausing relaunches for 10 min. Run: winarchy doctor', 'La barra se cierra una y otra vez; no se relanza por 10 minutos. Ejecutá: winarchy doctor', 'The shell keeps crashing; relaunch paused. Run: winarchy doctor', 'La shell se cierra una y otra vez; no se relanza más. Ejecutá: winarchy doctor', 'The shell is hung and could not be stopped; relaunch paused. Run: winarchy doctor', 'La shell se colgó y no se pudo cerrar; no se relanza. Ejecutá: winarchy doctor',
        'News', 'Noticias', 'news panel (native shell)', 'Panel de noticias (shell nativa)', 'News needs the native bar', 'Las noticias necesitan la barra nativa',
        'System tray', 'Bandeja del sistema', 'Apps', 'Aplicaciones', 'Files', 'Archivos', 'Themes', 'Temas', 'Appearance', 'Apariencia', 'Style', 'Estilo',
        'Capture', 'Capturas', 'Tiling', 'Mosaico', 'Bar', 'Barra', 'Coding agent', 'Agente de código',
        'Keybindings', 'Atajos de teclado', 'Reload stack', 'Recargar entorno',
        'Stay awake', 'Mantener activo', 'On', 'Activado', 'Off', 'Desactivado', 'Doctor', 'Diagnóstico',
        'Update', 'Actualizar', 'Update Winarchy', 'Actualizar Winarchy', 'Explorer recovery did not finish; Winarchy services are still running.', 'La vuelta a Explorer no terminó; los servicios de Winarchy siguen activos.', 'Automatic Explorer recovery did not finish; retrying in 5 minutes.', 'La vuelta automática a Explorer no terminó; reintento en 5 minutos.', 'komorebi lost track of a monitor and was restarted; windows were regrouped.', 'komorebi perdió un monitor y se reinició; las ventanas se reagruparon.', 'komorebi lost track of a monitor and could not be restarted. Run: winarchy doctor', 'komorebi perdió un monitor y no se pudo reiniciar. Ejecutá: winarchy doctor', 'Files if installed, else Explorer', 'Files si está instalado; si no, el Explorador', 'move window', 'Mover ventana', 'next theme', 'Siguiente tema', 'open or focus dock app N', 'Abrir o enfocar la app N del dock', 'Run dialog (Win+R is retile)', 'Ejecutar (Win+R es reaplicar mosaico)', 'available', 'disponible', 'ShareX is not installed', 'ShareX no está instalado', 'Obsidian is not installed', 'Obsidian no está instalado', 'System', 'Sistema', 'Quit Winarchy', 'Cerrar Winarchy', 'Windows refused: another user is signed in or a shutdown is pending', 'Windows lo rechazó: hay otro usuario con sesión o un apagado pendiente',
        'Choose theme', 'Elegir tema', 'Choose wallpaper', 'Elegir fondo', 'Active', 'Activo', 'Choose a theme first', 'Primero elegí un tema', 'Set the wallpaper in your own app', 'El fondo se elige en tu app', 'This theme has no wallpapers', 'Este tema no incluye fondos', 'Preparing preview', 'Preparando la vista previa', 'No preview', 'Sin vista previa',
        'Smileys & Emotion', 'Caras y emociones', 'People & Body', 'Personas y cuerpo', 'Animals & Nature', 'Animales y naturaleza', 'Food & Drink', 'Comida y bebida', 'Travel & Places', 'Viajes y lugares', 'Activities', 'Actividades', 'Objects', 'Objetos', 'Symbols', 'Símbolos', 'Flags', 'Banderas',
        'Another window is in front; nothing was written', 'Hay otra ventana al frente; no se escribió nada', 'Winarchy cannot write in a window that runs as administrator', 'Winarchy no puede escribir en una ventana que corre como administrador',
        'Language', 'Idioma', 'Automatic', 'Automático', 'Español', 'Español', 'English', 'English',
        'Layout', 'Distribución', 'Stop tiling this workspace', 'Desactivar mosaico en este escritorio',
        'New windows: stack / tile', 'Nuevas ventanas: apilar / mosaico',
        'Mouse follows focus', 'El mouse sigue el foco',
        'BSP', 'BSP', 'split in halves', 'dividir en mitades', 'Grid', 'Cuadrícula', 'even 2×2 grid', 'cuadrícula 2 × 2',
        'Columns', 'Columnas', 'side by side', 'lado a lado', 'Rows', 'Filas', 'stacked rows', 'filas apiladas',
        'Vertical stack', 'Pila vertical', 'main left', 'principal a la izquierda',
        'Right main stack', 'Pila con principal derecha', 'main right', 'principal a la derecha',
        'Horizontal stack', 'Pila horizontal', 'main on top', 'principal arriba',
        'Ultrawide stack', 'Pila ultrapanorámica', 'main in centre', 'principal al centro',
        'Scrolling', 'Desplazamiento', 'scrolling strip', 'tira desplazable', 'Next mode', 'Modo siguiente', 'Floating', 'Flotante', 'windows stay where you put them', 'Las ventanas quedan donde las pongas',
        'Move to top', 'Mover arriba', 'Move to bottom', 'Mover abajo', 'Toggle transparency', 'Alternar transparencia', 'Dynamic island', 'Isla dinámica', 'Fixed island', 'Isla fija',
        'Lock', 'Bloquear', 'Screensaver', 'Protector de pantalla', 'Sleep', 'Suspender', 'Hibernate', 'Hibernar',
        'Switch user', 'Cambiar de usuario', 'Project', 'Proyectar', 'Sign out', 'Cerrar sesión', 'Restart', 'Reiniciar', 'Shut down', 'Apagar', 'Settings', 'Configuración',
        'Region', 'Región', 'Window', 'Ventana', 'Full screen', 'Pantalla completa',
        'Repeat last region', 'Repetir última región', 'Scrolling capture', 'Captura con desplazamiento',
        'Record screen', 'Grabar pantalla', 'Record as GIF', 'Grabar como GIF', 'Stop recording', 'Detener grabación',
        'Text from screen (OCR)', 'Texto de pantalla (OCR)', 'Scan QR code', 'Escanear código QR',
        'Color picker', 'Selector de color', 'Pin to screen', 'Fijar en pantalla', 'Ruler', 'Regla', 'No matches', 'Sin coincidencias',
        'Search', 'Buscar', 'Filter by key or action', 'Filtrar por tecla o acción',
        'move', 'mover', 'select', 'seleccionar', 'back', 'volver', 'scroll', 'desplazarse', 'close', 'cerrar',
        'binding', 'atajo', 'bindings', 'atajos', 'result', 'resultado', 'results', 'resultados',
        'Menus', 'Menús', 'Webapps', 'Aplicaciones web', 'Clipboard', 'Portapapeles', 'Windows', 'Ventanas',
        'Mouse', 'Mouse', 'Focus', 'Foco', 'Move window', 'Mover ventana', 'Stacks', 'Pilas', 'Resize', 'Redimensionar',
        'Workspaces', 'Espacios de trabajo', 'Monitors', 'Monitores', 'System settings', 'Configuración del sistema',
        'terminal', 'Terminal', 'launcher', 'Lanzador', 'Enter again', 'Enter otra vez', 'search files', 'Buscar archivos', 'Turn on file search', 'Activar la búsqueda de archivos',
        'browser', 'Navegador', 'file explorer', 'Explorador de archivos', 'music (Spotify / YT Music)', 'Música (Spotify / YT Music)',
        'Obsidian', 'Obsidian', 'calculator', 'Calculadora', 'coding agent', 'Agente de código', 'Winarchy menu', 'Menú de Winarchy',
        'system / power menu', 'Menú del sistema y energía', 'this keybindings list', 'Esta lista de atajos de teclado',
        'native shell: expand the island', 'Expandir la isla nativa',
        'focus the dock', 'Enfocar el dock',
        'ChatGPT', 'ChatGPT', 'Claude', 'Claude', 'YouTube', 'YouTube', 'X', 'X', 'Google Calendar', 'Google Calendar', 'WhatsApp', 'WhatsApp',
        'select all', 'Seleccionar todo', 'copy', 'Copiar', 'cut', 'Cortar', 'clipboard history', 'Historial del portapapeles',
        'close window', 'Cerrar ventana', 'monocle (fill the workspace)', 'Monocle (ocupar el espacio de trabajo)',
        'maximize', 'Maximizar', 'minimize', 'Minimizar', 'float / tile', 'Flotar / mosaico', 'pause tiling', 'Pausar mosaico',
        'retile', 'Reaplicar mosaico', 'reload the whole stack', 'Recargar todo el entorno', 'promote to the largest tile', 'Promover al mosaico más grande',
        'next mode (tiling, scrolling, floating)', 'Modo siguiente (mosaico, desplazamiento, flotante)', 'previous mode', 'Modo anterior',
        'next occupied workspace', 'Espacio de trabajo ocupado siguiente', 'previous occupied workspace', 'Espacio de trabajo ocupado anterior',
        'back to the workspace you came from', 'Volver al espacio de trabajo anterior',
        'scroll down = previous occupied workspace', 'Desplazarse hacia abajo: espacio ocupado anterior',
        'scroll up = next occupied workspace', 'Desplazarse hacia arriba: espacio ocupado siguiente',
        'focus the largest tile', 'Enfocar el mosaico más grande', 'mirror layout left / right', 'Invertir distribución izquierda / derecha',
        'mirror layout up / down', 'Invertir distribución arriba / abajo', 'stop tiling this workspace', 'Dejar de organizar este espacio de trabajo',
        'save tile sizes', 'Guardar tamaños de mosaico', 'restore tile sizes', 'Restaurar tamaños de mosaico',
        'dim unfocused windows', 'Atenuar ventanas sin foco', 'stay awake', 'Mantener activo',
        'emoji picker (Win+. is the monitor hotkey here)', 'Selector de emojis (Win+. es la tecla del monitor aquí)',
        'switch tiling / floating layer', 'Cambiar entre mosaico y ventanas flotantes', 'lock the tile in place', 'Bloquear el mosaico en su lugar',
        'lock the session', 'Bloquear la sesión', 'drag to move the window under the cursor', 'Arrastrar para mover la ventana bajo el cursor',
        'drag to resize it (grab the nearest edge or corner)', 'Arrastrar para cambiar el tamaño desde el borde o esquina más cercana',
        'move focus', 'Mover el foco', 'move left', 'Mover a la izquierda', 'move right', 'Mover a la derecha',
        'move up', 'Mover arriba', 'move down', 'Mover abajo', 'stack with the neighbour', 'Apilar con la ventana vecina',
        'take the window out of the stack', 'Sacar la ventana de la pila', 'stack the whole workspace', 'Apilar todo el espacio de trabajo',
        'unstack the whole container', 'Separar toda la pila', 'previous tab', 'Pestaña anterior', 'next tab', 'Pestaña siguiente',
        'go to tab N of the stack', 'Ir a la pestaña N de la pila', 'wider', 'Más ancho', 'narrower', 'Más estrecho',
        'taller', 'Más alto', 'shorter', 'Más bajo', 'wider, a little', 'Un poco más ancho', 'narrower, a little', 'Un poco más estrecho',
        'taller, a little', 'Un poco más alto', 'shorter, a little', 'Un poco más bajo', 'wider, a lot', 'Mucho más ancho',
        'narrower, a lot', 'Mucho más estrecho', 'taller, a lot', 'Mucho más alto', 'shorter, a lot', 'Mucho más bajo',
        'go to workspace N of the monitor under the cursor', 'Ir al espacio N del monitor bajo el cursor',
        'move window to workspace', 'Mover la ventana al espacio de trabajo', 'send window to workspace, stay here', 'Enviar la ventana al espacio de trabajo y quedarse aquí',
        'focus previous monitor', 'Enfocar el monitor anterior', 'focus next monitor', 'Enfocar el monitor siguiente',
        'move window to previous monitor', 'Mover la ventana al monitor anterior', 'move window to next monitor', 'Mover la ventana al monitor siguiente',
        'send window to previous monitor, stay here', 'Enviar la ventana al monitor anterior y quedarse aquí',
        'send window to next monitor, stay here', 'Enviar la ventana al monitor siguiente y quedarse aquí',
        'move workspace to previous monitor', 'Mover el espacio de trabajo al monitor anterior',
        'move workspace to next monitor', 'Mover el espacio de trabajo al monitor siguiente',
        'move window to the monitor on that side', 'Mover la ventana al monitor de ese lado',
        'move workspace to the monitor on that side', 'Mover el espacio de trabajo al monitor de ese lado',
        'region', 'Región', 'active window', 'Ventana activa', 'full screen', 'Pantalla completa',
        'record screen', 'Grabar la pantalla', 'record as GIF', 'Grabar como GIF', 'stop recording', 'Detener la grabación',
        'text from screen (OCR)', 'Texto de pantalla (OCR)', 'color picker', 'Selector de color', 'scan QR code', 'Escanear código QR',
        'choose theme', 'Elegir tema', 'choose wallpaper', 'Elegir fondo', 'next background', 'Siguiente fondo', 'sound', 'Sonido', 'bluetooth', 'Bluetooth',
        'network', 'Red', 'display', 'Pantalla', 'power & sleep', 'Energía y suspensión', 'magnifier', 'Lupa',
        'Windows tools', 'Herramientas de Windows', 'Device manager', 'Administrador de dispositivos',
        'Disk management', 'Administración de discos', 'Task manager', 'Administrador de tareas',
        'Network connections', 'Conexiones de red', 'Power options', 'Opciones de energía', 'Event viewer', 'Visor de eventos',
        'Terminal (admin)', 'Terminal (administrador)', 'Magnifier', 'Lupa', 'On-screen keyboard', 'Teclado en pantalla',
        'PC screen only', 'Solo pantalla de PC', 'Duplicate', 'Duplicar', 'Extend', 'Extender', 'Second screen only', 'Solo segunda pantalla',
        'This setting needs Explorer', 'Este ajuste necesita Explorer',
        'This window', 'Esta ventana', 'Runs as administrator: Winarchy cannot move it', 'Corre como administrador: Winarchy no puede moverla',
        'change', 'cambiar', 'Open windows', 'Ventanas abiertas', 'That window has no options', 'Esa ventana no tiene opciones', 'Game launcher', 'Lanzador de juegos', 'komorebi does not handle this window', 'komorebi no gestiona esta ventana', 'your When it opens choice still wins', 'tu elección en Al abrirse sigue mandando', 'Float now', 'Flotar ahora', 'Tile now', 'Poner en mosaico', 'applies fully after komorebi restarts', 'se aplica del todo cuando komorebi se reinicie', 'When it opens', 'Al abrirse', 'Tile', 'En mosaico', 'Float', 'Flotante', 'Leave alone', 'No tocar',
        'community', 'comunidad', 'Game from the Winarchy catalog', 'Juego del catálogo de Winarchy', 'This is a game', 'Es un juego', 'yes', 'sí', 'no', 'no',
        'Always open on this workspace', 'Abrir siempre en este workspace', 'Stop opening it on a fixed workspace', 'Dejar de abrirla en un workspace fijo', 'tiled', 'en mosaico', 'floating', 'flotante',
        'could not bring the window to the front; nothing changed', 'no pude traer la ventana al frente; no cambié nada',
        'registered as a game', 'registrada como juego', 'no longer a game', 'ya no es un juego', 'PowerToys restarts to apply it', 'PowerToys se reinicia para aplicarlo',
        'saving where it is now', 'guardando dónde está', 'forgetting its saved place', 'olvidando su lugar guardado'
    )
    return (SubStr(WinarchyLocale, 1, 2) = 'es' && es.Has(text)) ? es[text] : text
}

WinarchyLocalize(items) {
    for it in items {
        it.text := WinarchyText(it.text)
        if it.HasOwnProp('hint')
            it.hint := WinarchyText(it.hint)
        if it.HasOwnProp('sub')
            WinarchyLocalize(it.sub)
    }
    return items
}

OnOff(flag) => WinarchyText(FileExist(flag) ? 'On' : 'Off')

WinarchyMenuItems() {
    global AwakeFlag
    own := [
        {text:'Coding agent',  hint:'SUPER+Ctrl+Shift+A', action:(*)=>Winarchy('agent launch')},
        {text:'Keybindings',   hint:'SUPER+K',            action:(*)=>ToggleKeyOverlay()},
        {text:'Reload stack',  hint:'SUPER+Shift+R',      action:(*)=>Winarchy('reload')},
        {text:WinarchyText('Stay awake') ' · ' OnOff(AwakeFlag), hint:'SUPER+Ctrl+I', action:(*)=>ToggleStayAwake()},
        {text:'Language',                                 sub: WinarchyLanguageItems()},
        {text:'Doctor',                                   action:(*)=>WinarchyTerminal('doctor')},
        {text:'Quit Winarchy', danger: true,              action:(*)=>QuitStack()} ]
    ; sin shell viva o sin dock no hay bandeja que abrir
    if GetShellPid() && FileExist(StateDir '\bar-dock')
        own.InsertAt(1, {text:'System tray', action:(*)=>ShellIsland('dock.tray')})
    items := [
        {text:'Appearance',    icon: 0xE790,              sub: WinarchyAppearanceItems()},
        {text:'Capture',       icon: 0xE722,              sub: WinarchyCaptureItems()},
        {text:'Tiling',        icon: 0xECA5,              sub: WinarchyTilingItems()},
        {text:'Bar',           icon: 0xE90E,              sub: WinarchyBarItems()},
        {text:'Winarchy',      icon: 0xE756,              sub: own},
        {text:'News',          icon: 0xE8A1, hint:'SUPER+Shift+N', action:(*)=>OpenNews()},
        {text:'Windows tools', icon: 0xE90F,              sub: WinarchyToolItems()},
        {text:'Update',        icon: 0xE895,              sub: WinarchyUpdateItems()},
        {text:'System',        icon: 0xE7E8, hint:'SUPER+Esc', sub: WinarchySysItems()} ]
    return items
}

WinarchyUpdateItems() {
    items := [
        {text:'Apps',            danger: true, action:(*)=>WinarchyTerminal('update')},
        {text:'Update Winarchy', danger: true, action:(*)=>WinarchyTerminal('update --self')} ]
    try items[2].hint := Trim(FileRead(StateDir '\update-available.flag', 'UTF-8'), ' `t`r`n') ' ' WinarchyText('available')
    return items
}

WinarchyMenuItemsWithUser() {
    items := WinarchyLocalize(WinarchyMenuItems())
    if IsSet(WinarchyUserMenu) && WinarchyUserMenu is Array {
        for entry in WinarchyUserMenu
            items.InsertAt(items.Length, entry)     ; antes de Sistema, que cierra la lista
    }
    return items
}

WinarchyAppearanceItems() {
    return [
        {text:'Choose theme',     hint:'SUPER+Ctrl+T', sub: ThemeItems()},
        {text:'Choose wallpaper', hint:'SUPER+Ctrl+W', sub: WallpaperItems()},
        {text:'Style', sub: StyleItems()} ]
}

; --- Menu: theme and wallpaper pickers ------------------------------------------
CurrentThemeName() {
    try return Trim(FileRead(StateDir '\current-theme', 'UTF-8'), ' `t`r`n')
    return ''
}

; make: comando que genera la vista previa cuando falta.
PickerItem(name, current, pic, make, command, source := '') {
    return {text: name, hint: current ? 'Active' : '', current: current, pic: pic, make: make, source: source, action: (*) => Winarchy(command)}
}

StyleItems() {
    current := 'island', items := []
    try current := Trim(FileRead(StateDir '\style', 'UTF-8'), ' `t`r`n')
    for pair in [['island', 'Island'], ['terminal', 'Terminal'], ['glass', 'Glass'], ['liquid-glass', 'Liquid Glass'], ['retro', 'Retro']]
        items.Push({text: pair[2], hint: pair[1] = current ? 'Active' : '', current: pair[1] = current, action: ((cmd, *) => Winarchy(cmd)).Bind('style ' pair[1])})
    return items
}

ThemeItems() {
    current := CurrentThemeName(), items := []
    loop files RepoRoot '\themes\*', 'D'
        if FileExist(A_LoopFileFullPath '\theme.toml')
            items.Push(PickerItem(A_LoopFileName, A_LoopFileName = current, A_LoopFileFullPath '\preview.png',
                'theme preview "' A_LoopFileName '"', 'theme set "' A_LoopFileName '"'))
    return items
}

WallpaperItems() {
    theme := CurrentThemeName()
    if (theme = '')
        return [{header: true, text: 'Choose a theme first'}]
    chosen := '', names := [], items := [], found := false
    try if RegExMatch(FileRead(StateDir '\backgrounds.toml', 'UTF-8'), 'm)^"?\Q' theme '\E"?\s*=\s*"([^"]*)"', &m)
        chosen := m[1]
    loop files RepoRoot '\themes\' theme '\backgrounds\*'
        if RegExMatch(A_LoopFileExt, 'i)^(jpe?g|png|bmp)$')
            InsertSorted(names, A_LoopFileName)
    for name in names {
        found |= (name = chosen)
        items.Push(PickerItem(name, name = chosen, StateDir '\thumbs\' theme '\' name '.png',
            'background thumbs "' theme '"', 'background set "' name '"', RepoRoot '\themes\' theme '\backgrounds\' name))
    }
    if !items.Length {
        dynamic := false
        try dynamic := RegExMatch(FileRead(RepoRoot '\themes\' theme '\theme.toml', 'UTF-8'), 'm)^\s*dynamic_accent\s*=\s*true')
        return [{header: true, text: dynamic ? 'Set the wallpaper in your own app' : 'This theme has no wallpapers'}]
    }
    if !found
        items[1].current := true, items[1].hint := 'Active'
    return items
}

InsertSorted(names, name) {
    at := 1
    while (at <= names.Length && StrCompare(StrLower(names[at]), StrLower(name), true) < 0)
        at++
    names.InsertAt(at, name)
}

; un segundo clic derecho no cierra el menú abierto; uno que ya perdió el foco está por cerrarse y se reemplaza
ShowLayoutMenu(monitor := '') {
    global Pal
    if (IsObject(Pal) && Pal.mode = 'layout') {
        if PalActive()
            return
        PalClose()
    }
    OpenPicker('layout', monitor)
}

OpenPicker(kind, monitor := '', *) {
    if PalClosed(kind)
        return
    items := WinarchyLocalize(kind = 'theme' ? ThemeItems() : kind = 'layout' ? WinarchyLayoutItems(monitor) : WallpaperItems())
    PalOpen(kind, items, WinarchyText(kind = 'theme' ? 'Choose theme' : kind = 'layout' ? 'Layout' : 'Choose wallpaper'))
}

WinarchyTilingItems() {
    return [
        {text:'Layout',                              hint:'SUPER+Shift+L',  sub: WinarchyLayoutItems()},
        {text:'Stop tiling this workspace', hint:'SUPER+Shift+Z',  action:(*)=>ToggleWorkspaceTiling()},
        {text:'New windows: stack / tile',                         action:(*)=>Komorebic('toggle-window-container-behaviour')},
        {text:'Mouse follows focus',                               action:(*)=>Komorebic('toggle-mouse-follows-focus')} ]
}

WinarchyLayoutItems(monitor := '') {
    L := (name, glyph, what, cmd) => {text: name, hint: glyph '  ' WinarchyText(what), layout: cmd, action: (*) => SetWorkspaceMode(cmd = 'scrolling' ? 'scrolling' : 'tiling', cmd, monitor)}
    return [
        L('BSP', Chr(0x25E9), 'split in halves', 'bsp'),
        L('Grid', Chr(0x25A6), 'even 2' Chr(0xD7) '2 grid', 'grid'),
        L('Columns', Chr(0x25A5), 'side by side', 'columns'),
        L('Rows', Chr(0x25A4), 'stacked rows', 'rows'),
        L('Vertical stack', Chr(0x25E7), 'main left', 'vertical-stack'),
        L('Right main stack', Chr(0x25E8), 'main right', 'right-main-vertical-stack'),
        L('Horizontal stack', Chr(0x2B13), 'main on top', 'horizontal-stack'),
        L('Ultrawide stack', Chr(0x25EB), 'main in centre', 'ultrawide-vertical-stack'),
        L('Scrolling', Chr(0x25A3), 'scrolling strip', 'scrolling'),
        {text: 'Floating', hint: Chr(0x25B3) '  ' WinarchyText('windows stay where you put them'), layout: 'floating', action: (*) => SetWorkspaceMode('floating', , monitor)},
        {text: 'Next mode', hint: 'SUPER+Shift+L', action: (*) => CycleWorkspaceMode(1, monitor)} ]
}

WinarchyCaptureItems() {
    return [
        {text:'Region',                 hint:'SUPER+Shift+S', action:(*)=>Winarchy('screenshot region')},
        {text:'Window',                 hint:'SUPER+Shift+W', action:(*)=>Winarchy('screenshot window')},
        {text:'Full screen',            hint:'SUPER+Shift+P', action:(*)=>Winarchy('screenshot full')},
        {text:'Repeat last region',                           action:(*)=>Winarchy('screenshot last')},
        {text:'Scrolling capture',                            action:(*)=>Winarchy('screenshot scrolling')},
        {text:'Record screen',          hint:'SUPER+Shift+V', action:(*)=>Winarchy('screenshot record')},
        {text:'Record as GIF',          hint:'SUPER+Shift+G', action:(*)=>Winarchy('screenshot record-gif')},
        {text:'Stop recording',         hint:'SUPER+Ctrl+Shift+V', action:(*)=>Winarchy('screenshot stop')},
        {text:'Text from screen (OCR)', hint:'SUPER+Ctrl+O',  action:(*)=>Winarchy('screenshot ocr')},
        {text:'Scan QR code',           hint:'SUPER+Ctrl+Q',  action:(*)=>Winarchy('screenshot qr')},
        {text:'Color picker',                                 action:(*)=>Winarchy('screenshot color')},
        {text:'Pin to screen',                                action:(*)=>Winarchy('screenshot pin')},
        {text:'Ruler',                                        action:(*)=>Winarchy('screenshot ruler')} ]
}

WinarchyBarItems() {
    return [
        {text:'Move to top',          action:(*)=>Winarchy('bar position top')},
        {text:'Move to bottom',       action:(*)=>Winarchy('bar position bottom')},
        {text:'Toggle transparency',  action:(*)=>Winarchy('bar transparent')},
        {text:'Dynamic island',       action:(*)=>Winarchy('bar island dynamic')},
        {text:'Fixed island',         action:(*)=>Winarchy('bar island fixed')} ]
}

; clic derecho en el reloj o la superficie de la isla
ShowIslandMenu() {
    fixed := false
    try fixed := Trim(FileRead(StateDir "\island"), " `t`r`n") = 'fixed'
    dynamicText := WinarchyText('Dynamic island'), fixedText := WinarchyText('Fixed island')
    m := Menu()
    m.Add(dynamicText, (*) => Winarchy('bar island dynamic'))
    m.Add(fixedText, (*) => Winarchy('bar island fixed'))
    m.Check(fixed ? fixedText : dynamicText)
    m.Show()
}

WinarchyToolItems() {
    return [
        {text:'Device manager',                              action:(*)=>RunTool('devmgmt.msc')},
        {text:'Disk management',                             action:(*)=>RunTool('diskmgmt.msc')},
        {text:'Task manager',        hint:'Ctrl+Shift+Esc', action:(*)=>TaskManager()},
        {text:'Network connections',                         action:(*)=>RunTool('control.exe ncpa.cpl')},
        {text:'Power options',                               action:(*)=>RunTool('control.exe powercfg.cpl')},
        {text:'Event viewer',                                action:(*)=>RunTool('eventvwr.msc')},
        {text:'Terminal (admin)',                            action:(*)=>AdminTerminal()},
        {text:'Magnifier',          hint:'SUPER+NumpadAdd',  action:(*)=>RunTool('magnify.exe')},
        {text:'On-screen keyboard',                          action:(*)=>RunTool('osk.exe')} ]
}

; ms-settings: solo abre si la ventana de shell es de Explorer o del helper UWP; si no, mismos applets que SETTINGS_FALLBACK de la shell
SettingsFallback := Map(
    'ms-settings:sound', 'control.exe mmsys.cpl',
    'ms-settings:network', 'control.exe ncpa.cpl',
    'ms-settings:powersleep', 'control.exe powercfg.cpl')

OpenSettings(uri) {
    global SettingsFallback
    if SettingsLinksOpen()
        return RunTool(uri)
    if SettingsFallback.Has(uri)
        return RunTool(SettingsFallback[uri])
    WLog('settings ' uri ' needs Explorer')
    ToolTip(WinarchyText('This setting needs Explorer'))
    SetTimer(() => ToolTip(), -4000)
}

SettingsLinksOpen() {
    shell := DllCall('GetShellWindow', 'ptr')
    ; el helper toma la ventana de shell antes de poder presentar apps: vale recién cuando informa que está listo
    try return WinGetClass(shell) = 'Progman' || (WinGetProcessName(shell) = 'winarchy-uwphost.exe' && InStr(FileRead(StateDir '\uwphost.status'), '|ready|'))
    return false
}

; Argus reemplaza al administrador de tareas si está instalado (winget Ray-lea.Argus); si no, el de Windows
TaskManager() {
    argus := A_ProgramFiles '\Argus\argus.exe'
    RunTool(FileExist(argus) ? '"' argus '"' : 'taskmgr.exe')
}

; cancelar el UAC lanza un error: queda en el log, no en un cartel
RunTool(command) {
    try Run(command)
    catch Error as err
        WLog('tool ' command ' ' err.Message)
}

StepVolume(step) {
    SoundSetMute(0)      ; como Windows: mover el volumen quita el silencio
    SoundSetVolume(step)
}

; elevada sin perfil ni config del usuario: nada editable sin privilegios corre como administrador
AdminTerminal() {
    RunTool('*RunAs "' A_WinDir '\System32\WindowsPowerShell\v1.0\powershell.exe" -NoProfile')
}

WinarchySysItems() {
    items := [
        {text:'Lock',            action:(*)=>LockWorkstation()},
        {text:'Sleep',           action:(*)=>SleepSystem()},
        {text:'Switch user',     action:(*)=>SwitchUserSystem()},
        {text:'Sign out',        danger: true, action:(*)=>SignOutSystem()},
        {text:'Restart',         danger: true, action:(*)=>RestartSystem()},
        {text:'Shut down',       danger: true, action:(*)=>ShutdownSystem()},
        {text:'Project',         sub: ProjectItems()},
        {text:'Settings',        action:(*)=>OpenSettings('ms-settings:')} ]
    if DllCall('powrprof\IsPwrHibernateAllowed', 'uchar')
        items.InsertAt(3, {text:'Hibernate', action:(*)=>HibernateSystem()})
    if ScreensaverPath()
        items.InsertAt(2, {text:'Screensaver', action:(*)=>LaunchScreensaver()})
    return items
}

; Lanzador: el menú completo de la shell; sin ella, el de respaldo.
ShowLauncher(*) {
    if WinExist(FlowWindow) || (FullscreenInFront() && !PalActive())
        return ToggleFlow()
    if !PalClosed('all')
        OpenMainMenu(WindowTarget(), , 'all')
}

ShowFileSearch(*) {
    if WinExist(FlowWindow) || (FullscreenInFront() && !PalActive())
        return ToggleFlowScoped('f ')
    if !PalClosed('files')
        OpenMainMenu(WindowTarget(), , 'files')
}

ShowMainMenu(*) {
    if !PalClosed('menu')
        OpenMainMenu(WindowTarget())
}

ShowSystemMenu(*) {
    if !PalClosed('system')
        OpenMainMenu(WindowTarget(), , 'system')
}

; inside: abrir ya dentro de «This window», después de elegir otra ventana.
OpenMainMenu(target, inside := false, mode := 'menu', *) {
    static fallbacks := Map('all', FallbackLauncher, 'files', FallbackLauncher.Bind('f '), 'system', OpenSystemPalette)
    fallback := fallbacks.Has(mode) ? fallbacks[mode] : OpenPalette.Bind(target, inside)
    if !GetShellPid()
        return fallback()
    items := WinarchyMenuItemsWithUser(), path := []
    if mode = 'system'
        path := [items.Length - 1 + (target ? 1 : 0)]
    if mode = 'all' || mode = 'files' {
        items.InsertAt(1, {text: WinarchyText('Apps'), icon: 0xE71D, sub: [], late: 'apps'})
        ; la shell solo muestra la acción si el índice no contesta
        items.InsertAt(2, {text: WinarchyText('Files'), icon: 0xE8B7, late: 'files',
            sub: [{text: WinarchyText('Turn on file search'), danger: true, action:(*)=>Winarchy('index on')}]})
    }
    if mode = 'files'
        path := [target ? 2 : 1]
    if target {
        window := {text: WinarchyText('This window'), hint: RegExReplace(target.exe, 'i)\.exe$'), icon: 0xE737, sub: [], build: WindowRows.Bind(target), late: 'window'}
        if inside
            window.sub := WindowRows(target), window.DeleteProp('late'), path := [0]
        items.InsertAt(1, window)
    }
    OpenShellMenu(mode, items, path, fallback)
}

WindowRows(target) {
    rows := WindowItems(target)
    if target.kind != 'elevated'
        ShowWindowState(rows, WindowStateNow(target.hwnd))
    return rows
}

OpenPalette(target, inside, mode := 'menu', *) {
    items := WinarchyMenuItemsWithUser()
    ; las filas se arman antes de dibujar, para que ninguna se mueva bajo el cursor (~50 ms)
    if target
        items.InsertAt(1, {text: WinarchyText('This window'), hint: WindowLabel(target), labelW: 140, sub: WindowRows(target)})
    PalOpen(mode, items, 'Winarchy')
    if inside {
        Pal.sel := 1
        PalEnter()
    }
}

OpenSystemPalette(*) {
    PalOpen('system', WinarchyLocalize(WinarchySysItems()), WinarchyText('System'))
}

; --- Menú de la shell -----------------------------------------------------------
; Ella dibuja y busca; acá quedan las acciones. Contesta con el número de apertura y la posición de lo elegido.
MenuOpening := ''
OnMessage(0x8000 + 24, MenuShown)
OnMessage(0x8000 + 25, MenuRun)
OnMessage(0x8000 + 27, (wParam, hwnd, *) => SetTimer(RaiseShellWindow.Bind(hwnd), -1))

OpenShellMenu(mode, items, path, fallback) {
    global MenuOpening
    FrontBehindMenu()
    turn := Random(1, 0x7FFFFFFF)
    opening := {turn: turn, actions: [], late: [], make: Map(), shown: false, fallback: fallback}
    rows := MenuJson(items, opening)
    LetForeground(GetShellPid())
    MenuOpening := opening
    held := MenuHeld ? GetKeyVK(MenuHeld) : 0
    sent := ShellIsland('menu.open', ',"params":{"turn":' turn ',"until":' (A_TickCount + 300) ',"held":' held ',"mode":"' mode '","path":[' (path.Length ? path[1] : '') '],"items":' rows '}')
    ; la shell descarta un pedido con más de 300 ms: lo que sobra es para que su aviso llegue
    SetTimer(MenuFallback.Bind(turn), sent ? -450 : -1)
}

MenuFallback(turn) {
    global MenuOpening
    if !IsObject(MenuOpening) || MenuOpening.turn != turn || MenuOpening.shown
        return
    fallback := MenuOpening.fallback
    MenuOpening := ''
    WLog('shell menu did not open; using the fallback')
    fallback()
}

MenuShown(wParam, turn, *) {
    global MenuOpening
    if !IsObject(MenuOpening) || MenuOpening.turn != turn
        return
    MenuOpening.shown := true
    if wParam
        SetTimer(MenuFill.Bind(MenuOpening), -1)
    else
        MenuOpening := ''
}

; Lo que cuesta averiguar llega con el menú ya abierto; cada tanda puede traer otro submenú pendiente.
MenuFill(opening) {
    MakePreviews(opening.make)
    while opening.late.Length {
        it := opening.late.RemoveAt(1)
        rows := MenuJson(it.build.Call(), opening, it.icon)
        if opening != MenuOpening
            return
        fill := (list) => ShellIsland('menu.fill', ',"params":{"turn":' opening.turn ',"id":"' it.id '","items":' list '}')
        if !fill(rows)
            fill('[]')
    }
}

; Las vistas que faltan o quedaron viejas se generan mientras el menú está abierto; una que falla no se repite en cada apertura.
MakePreviews(commands) {
    static tried := Map()
    for command in commands
        if !tried.Has(command) || A_TickCount - tried[command] > 600000 {
            tried[command] := A_TickCount
            try Winarchy(command, false)
            catch Error as err
                WLog('previews: ' err.Message)
        }
}

MenuRun(wParam, turn, *) {
    global MenuOpening
    opening := MenuOpening
    if !IsObject(opening) || opening.turn != turn || (wParam >> 1) >= opening.actions.Length
        return WLog('menu: ignored a choice from another opening')
    it := opening.actions[(wParam >> 1) + 1]
    if MenuHas(it, 'danger') && !(wParam & 1)
        return WLog('menu: ignored an unconfirmed ' it.text)
    MenuOpening := ''
    SetTimer(it.action, -1)
}

MenuHas(it, name) {
    return it.HasOwnProp(name) && it.%name%
}

MenuJson(items, opening, icon := 0) {
    rows := ''
    for it in items {
        ic := MenuHas(it, 'icon') ? it.icon : icon
        row := '{"text":"' JsonText(it.text) '"'
        if MenuHas(it, 'header')
            row .= ',"header":true'
        else {
            row .= ',"ic":' ic (MenuHas(it, 'emoji') ? ',"emoji":"' JsonText(it.emoji) '"' : '')
            if MenuHas(it, 'current')
                row .= ',"current":true'
            if MenuHas(it, 'hint') && !(MenuHas(it, 'current') && it.hint = WinarchyText('Active'))
                row .= ',"hint":"' JsonText(it.hint) '"'
            if it.HasOwnProp('sub') {
                row .= ',"kids":' MenuJson(it.sub, opening, ic)
                if MenuHas(it, 'late') {
                    row .= ',"late":"' it.late '"'
                    if MenuHas(it, 'build')
                        opening.late.Push({id: it.late, build: it.build, icon: ic})
                }
            } else {
                opening.actions.Push(it)
                if MenuHas(it, 'pic') {
                    row .= ',"pic":"' JsonText(it.pic) '"'
                    if PickerPreviewStale(it.source, it.pic)
                        opening.make[it.make] := true
                }
                row .= ',"run":' (opening.actions.Length - 1) (MenuHas(it, 'danger') ? ',"danger":true' : '')
            }
        }
        rows .= (rows = '' ? '' : ',') row '}'
    }
    return '[' rows ']'
}

JsonText(text) {
    text := StrReplace(StrReplace(text, '\', '\\'), '"', '\"')
    return RegExReplace(text, '[\x00-\x1F]+', ' ')
}

; Mantener la tecla no repite la apertura, y la shell ignora su repetición hasta que se suelta.
MenuHeld := ''
MenuKey(key, show) {
    global MenuHeld
    MenuHeld := key
    try show()
    finally MenuHeld := ''
    KeyWait(key)
    if IsObject(MenuOpening)
        ShellIsland('menu.release')
}

; --- Emoji y portapapeles --------------------------------------------------------
; Los de Windows no abren sin Explorer: en la shell de sesión son dos menús más.
ShowEmoji(*) {
    if !SessionShellActive() || !GetShellPid()
        return Send('#;')
    OpenShellMenu('emoji', EmojiItems(FrontBehindMenu()), [], (*) => Send('#;'))
}

; Lo copiado no pasa por acá: la shell lo lista, repone lo elegido en el portapapeles y recién ahí pide pegar.
ShowClipboard(*) {
    if !SessionShellActive() || !GetShellPid()
        return Send('#v')
    paste := (*) => Send(InTerminal() ? '^+v' : '^v')
    OpenShellMenu('clipboard', [{text: '', action: IntoWindow.Bind(FrontBehindMenu(), paste)}], [], (*) => Send('#v'))
}

; Con un menú de la shell abierto la ventana al frente es él: la shell le devuelve el foco a la que estaba antes.
FrontBehindMenu() {
    static front := 0
    if !WinActive('ahk_class WinarchyShellMenu')
        front := WinExist('A')
    return front
}

; Un submenú por grupo: la lista entera no entra en un solo mensaje a la shell.
EmojiItems(into) {
    static groups := []
    if !groups.Length
        loop parse FileRead(RepoRoot '\assets\emoji.tsv', 'UTF-8'), '`n', '`r' {
            if A_LoopField = ''
                continue
            row := StrSplit(A_LoopField, '`t')
            if !groups.Length || groups[-1].name != row[2]
                groups.Push({name: row[2], rows: []})
            groups[-1].rows.Push(row)
        }
    items := []
    for group in groups
        items.Push({text: WinarchyText(group.name), emoji: group.rows[1][1], sub: [], late: 'emoji' A_Index, build: EmojiRows.Bind(group.rows, into)})
    return items
}

EmojiRows(group, into) {
    items := [], name := SubStr(WinarchyLocale, 1, 2) = 'es' ? 4 : 3
    for row in group
        items.Push({text: row[name], emoji: row[1], action: IntoWindow.Bind(into, SendText.Bind(row[1]))})
    return items
}

; Lo elegido va solo a la ventana que estaba al frente al abrir.
IntoWindow(hwnd, write) {
    if !hwnd || !WinWaitActive(hwnd, , 1)
        return Notice(WinarchyText('Another window is in front; nothing was written'))
    if !A_IsAdmin && WindowElevated(WinGetPID(hwnd))
        return Notice(WinarchyText('Winarchy cannot write in a window that runs as administrator'))
    write()
}

; --- Menu: actions on the window in front --------------------------------------
; Se captura antes de abrir la paleta, que le saca el foco.
WindowTarget() {
    candidates := [WinExist('A')]
    for root in AltTabHistory()
        candidates.Push(AltTabEntry(root, Map()))
    for hwnd in candidates {
        try {
            WinGetPos(, , &w, &h, hwnd)   ; sin área: la raíz vacía de una app con sus formularios en otro workspace
            if w && h && DllCall('user32\IsWindowVisible', 'ptr', hwnd) && AltTabCandidate(hwnd) && WinGetMinMax(hwnd) != -1
                && (info := WindowInfo(hwnd))
                return info
        }
    }
    return ''
}

; '' si no es una ventana sobre la que el menú pueda actuar; sirve también para las de otro workspace.
WindowInfo(hwnd) {
    prev := A_DetectHiddenWindows
    DetectHiddenWindows(true)
    info := ''
    try {
        pid := WinGetPID(hwnd)
        exe := ProcessNameOf(hwnd)
        kind := WindowTargetKind(exe, WinGetClass(hwnd), WindowElevated(pid))
        if pid != ProcessExist() && kind != 'none'
            info := {hwnd: hwnd, pid: pid, exe: exe, title: WinGetTitle(hwnd), kind: kind}
    }
    DetectHiddenWindows(prev)
    return info
}

OtherWindows(target) {
    rows := []
    for hwnd in OpenWindows(0)
        if hwnd != target.hwnd && (info := WindowInfo(hwnd))
            rows.Push({text: WindowLabel(info, 56), labelW: 520, action: OpenMainMenu.Bind(info, true)})
    return rows
}

; none: escritorio o partes de la shell. uwp: el exe es el marco de todas las apps de la Store, una regla las alcanzaría a todas.
WindowTargetKind(exe, class, elevated) {
    if exe = '' || class ~= '^(Progman|WorkerW|Shell_TrayWnd|Shell_SecondaryTrayWnd)$|^WinarchyShell'
        || exe ~= 'i)^(winarchy-shell|Flow\.Launcher|komorebi|yasb|SearchHost|StartMenuExperienceHost|ShellExperienceHost)\.exe$'
        return 'none'
    if elevated   ; komorebi nunca corre elevado: no la puede mover
        return 'elevated'
    return exe ~= 'i)^(ApplicationFrameHost|winarchy-uwphost)\.exe$' ? 'uwp' : 'app'
}

; Un token que no se abre con el proceso abierto es el caso típico de uno elevado.
WindowElevated(pid) {
    if !(process := DllCall('OpenProcess', 'uint', 0x1000, 'int', 0, 'uint', pid, 'ptr'))
        return false
    elevated := 1, token := 0
    if DllCall('advapi32\OpenProcessToken', 'ptr', process, 'uint', 8, 'ptr*', &token) {
        DllCall('advapi32\GetTokenInformation', 'ptr', token, 'int', 20, 'uint*', &elevated, 'uint', 4, 'uint*', &size := 0)
        DllCall('CloseHandle', 'ptr', token)
    }
    DllCall('CloseHandle', 'ptr', process)
    return elevated != 0
}

; Elección del usuario ('' si no tiene) y la que rige sin ella, según el índice que escribe el módulo.
WindowPlacementOf(exe, path) {
    found := {user: '', inherited: 'tile', layer: ''}
    rank := Map('tile', 1, 'float', 2, 'ignore', 3), best := Map()
    text := ''
    try text := FileRead(path, 'UTF-8')
    for line in StrSplit(text, '`n', '`r') {
        part := StrSplit(line, '`t')
        if part.Length < 3 || StrLower(part[1]) != StrLower(exe)
            continue
        choice := part[2] = 'floating' ? 'float' : part[2] = 'ignore' ? 'ignore' : 'tile'
        mine := part[3] = 'user'
        if best.Has(mine) && rank[best[mine]] >= rank[choice]
            continue
        best[mine] := choice
        if mine
            found.user := choice
        else
            found.inherited := choice, found.layer := part[3]
    }
    return found
}

GameOrigin(exe) {
    global GameExes
    for name in [StrLower(exe), RegExReplace(StrLower(exe), '\.exe$')]
        if GameExes.Has(name)
            return GameExes[name]
    return ''
}

PlaceSaved(exe) {
    global RepoRoot
    try return RegExMatch(FileRead(RepoRoot '\config\windows.toml', 'UTF-8'), 'im)^\s*exe\s*=\s*"\Q' exe '\E"') > 0
    return false
}

; Qué ventana va a tocar el submenú: app y título.
WindowLabel(target, max := 38) {
    label := RegExReplace(target.exe, 'i)\.exe$') (target.title = '' ? '' : ' ' Chr(0xB7) ' ' target.title)
    return StrLen(label) > max ? SubStr(label, 1, max - 1) Chr(0x2026) : label
}

WindowItems(target) {
    global StateDir
    ; la lista se arma recién al entrar: consultar komorebi no demora abrir el menú
    items := [{text: WindowLabel(target), hint: WinarchyText('change'), labelW: 420, sub: [], build: OtherWindows.Bind(target), late: 'windows', crumb: WinarchyText('Open windows')}]
    if target.kind = 'elevated' {
        items.Push({header: true, text: WinarchyText('Runs as administrator: Winarchy cannot move it')})
        return items
    }
    items.Push({text: WinarchyText('Float now'), hint: '', windowState: true, action: (*) => WindowToggleFloat(target)})
    if target.kind != 'app'
        return items
    now := WindowPlacementOf(target.exe, StateDir '\placement-index.tsv')
    current := now.user ? now.user : now.inherited
    choices := []
    for option in [['tile', 'Tile'], ['float', 'Float'], ['ignore', 'Leave alone']] {
        marked := option[1] = current
        by := marked && !now.user && now.layer ? (now.layer = 'asc' ? WinarchyText('community') : 'Winarchy') : ''
        choices.Push({text: WinarchyText(option[2]), hint: by, current: marked, action: WindowChoose.Bind(target, option[1], now.inherited, current)})
    }
    items.Push({text: WinarchyText('When it opens'), sub: choices})
    origin := GameOrigin(target.exe)
    if origin = 'catalog' || origin = 'launcher'
        items.Push({header: true, text: WinarchyText(origin = 'catalog' ? 'Game from the Winarchy catalog' : 'Game launcher')})
    else
        items.Push({text: WinarchyText('This is a game'), hint: WinarchyText(origin ? 'yes' : 'no'), action: (*) => WindowToggleGame(target, origin != '')})
    if PlaceSaved(target.exe)
        items.Push({text: WinarchyText('Stop opening it on a fixed workspace'), action: (*) => WindowForgetPlace(target)})
    ; las mismas que `layout save` nunca guarda
    else if !origin && !(target.exe ~= 'i)^(explorer|WindowsTerminal|wezterm-gui|conhost)\.exe$')
        items.Push({text: WinarchyText('Always open on this workspace'), windowState: true, action: (*) => WindowRememberPlace(target)})
    return items
}

; 'floating', 'tiled' o 'unmanaged'.
WindowStateIn(state, hwnd) {
    monitors := state.monitors.elements
    loop monitors.length {
        spaces := monitors.%A_Index - 1%.workspaces.elements
        loop spaces.length {
            space := spaces.%A_Index - 1%
            floating := space.floating_windows.elements
            loop floating.length
                if floating.%A_Index - 1%.hwnd = hwnd
                    return 'floating'
            containers := space.containers.elements
            loop containers.length
                if HasHwnd(containers.%A_Index - 1%.windows.elements, hwnd)
                    return 'tiled'
            try if HasHwnd(space.monocle_container.windows.elements, hwnd)
                return 'tiled'
            try if space.maximized_window.hwnd = hwnd
                return 'tiled'
        }
    }
    return 'unmanaged'
}

HasHwnd(windows, hwnd) {
    loop windows.length
        if windows.%A_Index - 1%.hwnd = hwnd
            return true
    return false
}

; Sin gestionar (o sin komorebi) no se puede flotar; el lugar solo se guarda de una ventana en mosaico.
ShowWindowState(items, state) {
    i := items.Length
    while i {
        if items[i].HasOwnProp('windowState') {
            if state != 'tiled' && !(state = 'floating' && items[i].HasOwnProp('hint'))
                items.RemoveAt(i)
            else if items[i].HasOwnProp('hint') {
                items[i].text := WinarchyText(state = 'floating' ? 'Tile now' : 'Float now')
                items[i].hint := WinarchyText(state) ' ' Chr(0xB7) ' SUPER+T'
            }
        }
        i--
    }
}

WindowToggleFloat(target) {
    state := WindowStateNow(target.hwnd)
    if state = 'tiled' || state = 'floating'
        WindowApply(target, ['toggle-float'])
    else
        Notice(target.exe ': ' WinarchyText('komorebi does not handle this window'))
}

; komorebi solo actúa sobre la ventana enfocada: si no se la puede traer al frente no se toca ninguna otra.
WindowApply(target, commands) {
    try {
        DllCall('user32\GetWindowThreadProcessId', 'ptr', target.hwnd, 'uint*', &pid := 0)
        if pid = target.pid {
            AltTabActivate(target.hwnd)   ; también trae las de otro workspace
            if WinWaitActive(target.hwnd, , 1) && !WaitCloaked(target.hwnd) {
                done := 0
                for command in commands {
                    ; shortcut: komorebi no dice qué hwnd tiene enfocado; si alguna vez actúa sobre otra, compararlo contra su estado
                    Sleep(150)
                    if !KomorebiRun([command])
                        break
                    done++
                }
                if done = commands.Length
                    return true
            }
        }
    }
    Notice(target.exe ': ' WinarchyText('could not bring the window to the front; nothing changed'))
    return false
}

; true si sigue oculta (otro workspace que no cambió): komorebi actuaría sobre la que se ve.
WaitCloaked(hwnd) {
    loop 10 {
        if DllCall('dwmapi\DwmGetWindowAttribute', 'ptr', hwnd, 'uint', 14, 'int*', &cloaked := 0, 'uint', 4) || !cloaked
            return false
        Sleep(50)
    }
    return true
}

WindowStateNow(hwnd) {
    try return WindowStateIn(KomorebiState(), hwnd)
    return ''
}

WindowChoose(target, choice, inherited, current, *) {
    now := WindowStateNow(target.hwnd)
    if now = 'unmanaged' && choice != 'ignore' {
        if !WindowApply(target, ['manage'])
            return
        ; si no la tomó, un toggle-float caería sobre otra ventana
        Sleep(300)
        now := WindowStateNow(target.hwnd)
    }
    commands := []
    if (choice = 'float' && now = 'tiled') || (choice = 'tile' && now = 'floating')
        commands.Push('toggle-float')
    else if choice = 'ignore' && (now = 'tiled' || now = 'floating')
        commands.Push('unmanage')
    if commands.Length && !WindowApply(target, commands)
        return
    Winarchy('window place "' target.exe '" ' (choice = inherited ? 'default' : choice))
    ; komorebi solo suma reglas al recargar: las que se quitan siguen vigentes hasta que reinicia
    if (current = 'ignore' && choice != 'ignore') || (current = 'float' && choice = 'tile')
        Notice(target.exe ': ' WinarchyText('applies fully after komorebi restarts'))
}

WindowToggleGame(target, registered) {
    global StateDir
    now := WindowStateNow(target.hwnd)
    commands := registered ? (now = 'unmanaged' ? ['manage'] : []) : (now = 'tiled' || now = 'floating' ? ['unmanage'] : [])
    if commands.Length && !WindowApply(target, commands)
        return
    text := target.exe ': ' WinarchyText(registered ? 'no longer a game' : 'registered as a game')
    if registered
        text .= ' ' Chr(0xB7) ' ' WinarchyText('applies fully after komorebi restarts')
    else if WindowPlacementOf(target.exe, StateDir '\placement-index.tsv').user ~= '^(tile|float)$'
        text .= ' ' Chr(0xB7) ' ' WinarchyText('your When it opens choice still wins')
    if FileExist(EnvGet('LOCALAPPDATA') '\Microsoft\PowerToys\QuickAccent\settings.json')
        text .= ' ' Chr(0xB7) ' ' WinarchyText('PowerToys restarts to apply it')
    Notice(text)
    Winarchy('game-mode ' (registered ? 'remove "' : 'add "') target.exe '"')
}

WindowRememberPlace(target) {
    Notice(target.exe ': ' WinarchyText('saving where it is now'))
    Winarchy('layout save "' target.exe '" --hwnd=' target.hwnd)
}

WindowForgetPlace(target) {
    Notice(target.exe ': ' WinarchyText('forgetting its saved place'))
    Winarchy('layout forget "' target.exe '"')
}

RunDialog() {
    ; shell32 ordinal 61 = RunFileDlg: no depende de Explorer
    DllCall(DllCall('GetProcAddress', 'ptr', DllCall('GetModuleHandle', 'str', 'shell32', 'ptr'), 'ptr', 61, 'ptr'), 'ptr', 0, 'ptr', 0, 'ptr', 0, 'ptr', 0, 'ptr', 0, 'uint', 0)
}

; Windows solo deja ceder el primer plano a quien mandó la última entrada: un atajo tragado por el hook no alcanza.
LetForeground(pid) {
    Send('{Blind}{vkE8}')
    DllCall('user32\AllowSetForegroundWindow', 'uint', pid)
}

; La shell no manda teclas: si Windows le negó el frente, lo toma AHK, que sí puede generar entrada propia.
RaiseShellWindow(hwnd) {
    try {
        ; pudo cerrarse mientras llegaba el pedido
        if WinGetClass(hwnd) ~= '^WinarchyShell' && WinGetStyle(hwnd) & 0x10000000 {
            LetForeground(WinGetPID(hwnd))
            WinActivate(hwnd)
        }
    }
}

ShellIsland(cmd, extra := '') {
    global sessionId
    pipeName := '\\.\pipe\winarchy-shell-' sessionId
    pipe := -1
    loop 3 {   ; otro cliente puede ganar el turno entre la espera y la apertura
        if !DllCall('WaitNamedPipeW', 'str', pipeName, 'uint', 250, 'int')
            return false
        pipe := DllCall('CreateFileW', 'str', pipeName, 'uint', 0x40000000, 'uint', 0, 'ptr', 0, 'uint', 3, 'uint', 0, 'ptr', 0, 'ptr')
        if pipe != -1
            break
    }
    if pipe = -1
        return false
    ; PIPE_NOWAIT: con el proceso de la shell suspendido, escribir esperaría para siempre y se llevaría los atajos
    DllCall('SetNamedPipeHandleState', 'ptr', pipe, 'uint*', 1, 'ptr', 0, 'ptr', 0)
    try {
        payload := '{"v":1,"id":1,"cmd":"' cmd '"' extra '}' Chr(10)
        byteCount := StrPut(payload, 'UTF-8') - 1
        if byteCount > 0x10000               ; la shell corta ahí
            return false
        data := Buffer(byteCount + 1)
        StrPut(payload, data, 'UTF-8')
        written := 0
        return DllCall('WriteFile', 'ptr', pipe, 'ptr', data, 'uint', byteCount, 'uint*', &written, 'ptr', 0, 'int') && written = byteCount
    } finally {
        DllCall('CloseHandle', 'ptr', pipe)
    }
}


DockPin(n) {
    ShellIsland('dock.pin', ',"params":{"n":' n '}')
}

; Win abre el Inicio propio de la shell; sin shell que responda queda el lanzador de respaldo.
OpenStart() {
    if (pid := GetShellPid()) {
        LetForeground(pid)
        if ShellIsland('start.toggle')
            return
    }
    FallbackLauncher()
}

OpenNotifications() {
    if (pid := GetShellPid()) {
        LetForeground(pid)
        ShellIsland('notifications.recent')
    }
}

OpenNews() {
    if (pid := GetShellPid()) {
        LetForeground(pid)
        if ShellIsland('news.toggle')
            return
    }
    Notice(WinarchyText('News needs the native bar'))
}

FocusDock() {
    if (pid := GetShellPid()) {
        LetForeground(pid)
        ShellIsland('dock.focus')
    }
}

ToggleKeyOverlay(*) {
    if PalClosed('keys')
        return
    sections := ParseKeymap(A_ScriptFullPath, '', '; HOTKEYS')
    if FileExist(A_ScriptDir '\user.ahk')
        for s in ParseKeymap(A_ScriptDir '\user.ahk', 'User')
            sections.Push(s)
    PalOpen('keys', sections, WinarchyText('Keybindings'))
}

; Sections come from the "; --- Title ---" headers; descriptions from the inline comment.
ParseKeymap(path, defaultTitle := '', startAt := '') {
    sections := [], cur := '', on := (startAt = '')
    if (defaultTitle != '') {
        cur := {title: defaultTitle, items: []}
        sections.Push(cur)
    }
    for line in StrSplit(FileRead(path, 'UTF-8'), '`n') {
        line := RTrim(line, '`r')
        if !on {
            on := InStr(line, startAt) = 1
            continue
        }
        if RegExMatch(line, '^; --- (.+?) -{2,}', &m) {
            title := RegExReplace(Trim(m[1]), '\s*\(.*\)$')
            cur := {title: startAt != '' ? WinarchyText(title) : title, items: []}
            sections.Push(cur)
            continue
        }
        if !IsObject(cur) || !RegExMatch(line, '^#([+^!]*)([^:\s]+)::(.*)$', &m)
            continue
        mods := m[1], key := m[2], rest := m[3]
        ; 1..0 and the four arrows are listed once
        if RegExMatch(key, '^[02-9]$') || key = 'Right' || key = 'Up' || key = 'Down'
            continue
        if (key = '1')
            key := '1' Chr(0x2026) '0'
        else if (key = 'Left')
            key := Chr(0x2190) ' ' Chr(0x2191) ' ' Chr(0x2192) ' ' Chr(0x2193)
        else if (key = 'Enter')
            key := 'Return'
        else if (key = 'LButton' || key = 'RButton')
            key := (key = 'LButton' ? 'Left' : 'Right') ' drag'
        else
            key := StrUpper(SubStr(key, 1, 1)) SubStr(key, 2)
        commented := RegExMatch(rest, '\s;\s*(.+)$', &md)
        ; un atajo propio sin comentario es un alias de otro: no se lista como código
        if !commented && startAt != ''
            continue
        desc := commented ? Trim(md[1]) : Trim(rest)
        if (startAt != '')
            desc := WinarchyText(desc)
        cur.items.Push({
            keys: 'SUPER' (InStr(mods, '!') ? '+Alt' : '') (InStr(mods, '^') ? '+Ctrl' : '') (InStr(mods, '+') ? '+Shift' : '') '+' key,
            desc: StrUpper(SubStr(desc, 1, 1)) SubStr(desc, 2)})
    }
    return sections
}

; --- Palette: themed, searchable popup list (menu, system menu, SUPER+K) -----------
Pal := ''

ThemeColors() {
    c := {bg:'1a1b26', fg:'c0caf5', ac:'7aa2f7', mut:'8089b3', font:'JetBrainsMono NF'}
    ini := A_ScriptDir '\theme.ini'
    if FileExist(ini) {
        c.bg  := LTrim(IniRead(ini, 'colors', 'background', c.bg), '#')
        c.fg  := LTrim(IniRead(ini, 'colors', 'foreground', c.fg), '#')
        c.ac  := LTrim(IniRead(ini, 'colors', 'accent', c.ac), '#')
        c.mut := LTrim(IniRead(ini, 'colors', 'muted', c.mut), '#')
        c.font := IniRead(ini, 'font', 'family', c.font)
    }
    c.act := c.ac, c.on := c.bg          ; a theme.ini from before these two keys
    if FileExist(ini) {
        c.act := LTrim(IniRead(ini, 'colors', 'accent_text', c.act), '#')
        c.on  := LTrim(IniRead(ini, 'colors', 'on_accent', c.on), '#')
    }
    c.line := MixColors(c.fg, c.bg, 0.2)
    return c
}

MixColors(top, base, share) {
    mixed := ''
    for at in [1, 3, 5]
        mixed .= Format('{:02x}', Round(('0x' SubStr(top, at, 2)) * share + ('0x' SubStr(base, at, 2)) * (1 - share)))
    return mixed
}

; Closes any open palette; true when it was showing `mode` (the hotkey toggles it).
PalClosed(mode) {
    global Pal
    if !IsObject(Pal)
        return false
    same := (Pal.mode = mode)
    PalClose()
    return same
}

PalOpen(mode, items, title) {
    global Pal
    c := ThemeColors()
    keys := (mode = 'keys')
    pad := 20, rowH := keys ? 28 : 32
    labelW := keys ? 250 : 330, hintW := keys ? 470 : 190
    w := pad * 2 + labelW + hintW
    WorkAreaUnderMouse(&wl, &wt, &wr, &wb)
    workAreaDipH := Floor((wb - wt) * 96 / A_ScreenDPI)
    n := keys ? 18 : Min(Max(items.Length, 8), 18)
    n := PickerVisibleRows(workAreaDipH, rowH, n)

    g := Gui('-Caption +AlwaysOnTop +ToolWindow', 'WinarchyPalette')
    g.BackColor := c.bg
    g.MarginX := 0, g.MarginY := 0

    PalSetFont(g, 's10 bold', c.font)
    crumb := g.Add('Text', Format('x{} y{} w{} h20 c{} 0x4280', pad, pad, w - pad * 2, c.act), '')
    g.SetFont('s12 norm', 'Segoe MDL2 Assets')
    g.SetFont(, 'Segoe Fluent Icons')
    g.Add('Text', Format('x{} y{} w24 h30 c{} 0x200', pad, pad + 30, c.mut), Chr(0xE721))
    PalSetFont(g, 's12 norm', c.font)
    ; created before the box so it stays on top of it; a click goes through to the box
    cue := g.Add('Text', Format('x{} y{} w{} h24 c{} Background{}', pad + 34, pad + 34, w - pad * 2 - 34, c.mut, c.bg), WinarchyText(keys ? 'Filter by key or action' : 'Search'))
    ed := g.Add('Edit', Format('x{} y{} w{} h30 -E0x200 0x4000000 -Multi Background{} c{}', pad + 28, pad + 34, w - pad * 2 - 28, c.bg, c.fg))
    g.Add('Text', Format('x{} y{} w{} h1 Background{}', pad, pad + 68, w - pad * 2, c.line))

    y0 := pad + 80
    PalSetFont(g, 's11 norm', c.font)
    rows := []
    loop n {
        y := y0 + (A_Index - 1) * rowH
        lbl := g.Add('Text', Format('x{} y{} w{} h{} c{} Background{} 0x4280', pad - 8, y, labelW + 8, rowH, c.fg, c.bg), '')
        hnt := g.Add('Text', Format('x{} y{} w{} h{} c{} Background{} 0x4280 {}', pad + labelW, y, hintW + 8, rowH, c.mut, c.bg, keys ? '' : 'Right'), '')
        rows.Push({label: lbl, hint: hnt, y: y, on: false, split: labelW})
    }
    fy := y0 + n * rowH + 10
    PalSetFont(g, 's9 norm', c.font)
    arrows := Chr(0x2191) Chr(0x2193)
    help := keys ? arrows ' ' WinarchyText('scroll') '    esc ' WinarchyText('close') : arrows ' ' WinarchyText('move') '    ' Chr(0x21B5) ' ' WinarchyText('select') '    esc ' WinarchyText('back')
    g.Add('Text', Format('x{} y{} w{} h20 c{}', pad, fy, labelW, c.fg), help)
    count := g.Add('Text', Format('x{} y{} w{} h20 c{} Right', pad + labelW, fy, hintW, c.fg), '')
    h := fy + 20 + pad - 4

    boxes := []
    loop 4
        boxes.Push(g.Add('Text', 'x0 y0 w1 h1 Hidden Background' c.mut))
    workAreaDipW := Floor((wr - wl) * 96 / A_ScreenDPI)
    panelW := PickerPreviewWidth(workAreaDipW, w), panelH := Min(Round(panelW * 9 / 16), Max(1, workAreaDipH - 148))
    h := Max(h, y0 + panelH + pad)
    pic := g.Add('Picture', Format('x{} y{} w{} h{} Hidden', w, y0, Max(1, panelW), Max(1, panelH)))
    note := g.Add('Text', Format('x{} y{} w{} h{} Hidden Center 0x200 c{}', w, y0, Max(1, panelW), Max(1, panelH), c.mut), '')
    pv := {boxes: boxes, pic: pic, note: note, path: '', mtime: '', made: Map(), panelW: panelW, panelH: panelH, w0: w, h: h, extra: 0, left: wl, right: wr, shown: false}
    Pal := {gui: g, mode: mode, colors: c, labelW: labelW, hintW: hintW, pad: pad, pv: pv, items: items, title: title, stack: [], list: [],
        sel: 0, top: 1, rows: rows, rowH: rowH, y0: y0, x0: pad - 8, x1: pad + labelW + hintW + 8,
        edit: ed, cue: cue, crumb: crumb, count: count, mouse: CursorPoint(), armed: 0, pressed: 0}
    ed.OnEvent('Change', (*) => PalRefresh())
    g.OnEvent('Close', (*) => PalClose())
    PalRefresh()

    full := w + pv.extra
    g.Show(Format('x{} y{} w{} h{}', wl + Max(0, wr - wl - full * A_ScreenDPI // 96) // 2, wt + (wb - wt - h * A_ScreenDPI // 96) // 2, full, h))
    DllCall('dwmapi\DwmSetWindowAttribute', 'ptr', g.Hwnd, 'int', 33, 'int*', 2, 'int', 4)  ; rounded corners
    pv.shown := true
    ed.Focus()
    OnMessage(0x200, PalMouseMove)       ; WM_MOUSEMOVE
    OnMessage(0x201, PalPress)           ; WM_LBUTTONDOWN
    OnMessage(0x202, PalClick)           ; WM_LBUTTONUP
    OnMessage(0x20A, PalWheel)           ; WM_MOUSEWHEEL
    SetTimer(PalWatch, 250)              ; closes when it loses focus
}

; Fallback JetBrainsMono (Nerd Fonts v3 or v2 name); the theme's font wins when installed.
PalSetFont(g, opts, font) {
    g.SetFont(opts, 'JetBrainsMono Nerd Font')
    g.SetFont(opts, 'JetBrainsMono NF')
    g.SetFont(opts, font)
}

PalClose() {
    global Pal
    SetTimer(PalWatch, 0)
    SetTimer(PalPreview, 0)
    OnMessage(0x200, PalMouseMove, 0)
    OnMessage(0x201, PalPress, 0)
    OnMessage(0x202, PalClick, 0)
    OnMessage(0x20A, PalWheel, 0)
    if IsObject(Pal)
        try Pal.gui.Destroy()
    Pal := ''
}

PalWatch() {
    try {
        if IsObject(Pal) && !WinActive('ahk_id ' Pal.gui.Hwnd)
            PalClose()
    } catch
        PalClose()
}

PalActive() => IsObject(Pal) && WinActive('ahk_id ' Pal.gui.Hwnd)

PalMatch(q, hay) {
    for word in StrSplit(q, ' ')
        if (word != '' && !InStr(hay, word))
            return false
    return true
}

PalHint(it) => (it.HasOwnProp('hint') ? it.hint : '') (it.HasOwnProp('sub') ? (it.HasOwnProp('hint') ? '  ' : '') Chr(0x203A) : '')

; Leaves of the tree whose path matches, e.g. "Capture › Region".
PalFlatten(items, path, q, list) {
    for it in items {
        if it.HasOwnProp('header')
            continue
        name := (path = '') ? it.text : path ' ' Chr(0x203A) ' ' it.text
        if it.HasOwnProp('sub')
            PalFlatten(it.sub, name, q, list)
        else if PalMatch(q, name ' ' PalHint(it))
            list.Push({text: name, hint: PalHint(it), item: it})
    }
}

PalRefresh(sel := 0) {
    Pal.cue.Visible := Pal.edit.Value = ''
    q := Trim(Pal.edit.Value)
    list := []
    if (Pal.mode = 'keys') {
        for s in Pal.items {
            hits := []
            for it in s.items
                if PalMatch(q, it.keys ' ' it.desc ' ' s.title)
                    hits.Push({text: it.keys, hint: it.desc})
            if hits.Length {
                list.Push({text: StrUpper(s.title), hint: '', header: true})
                for e in hits
                    list.Push(e)
            }
        }
    } else if (q = '') {
        for it in Pal.items
            list.Push(it.HasOwnProp('header') ? {text: it.text, hint: '', header: true} : {text: it.text, hint: PalHint(it), item: it})
    } else
        PalFlatten(Pal.items, '', q, list)
    Pal.list := list, Pal.armed := 0
    Pal.top := 1
    Pal.sel := 0
    for i, e in list
        if !e.HasOwnProp('header') && (!Pal.sel || i = sel) {
            Pal.sel := i
            if !sel
                break
        }
    if (!sel && q = '')
        for i, e in list
            if e.HasOwnProp('item') && e.item.HasOwnProp('current') && e.item.current
                Pal.sel := i
    crumb := ''
    for lvl in Pal.stack
        crumb .= StrUpper(lvl.title) ' ' Chr(0x203A) ' '
    crumb .= StrUpper(Pal.title)
    Pal.crumb.Text := crumb
    found := 0
    for e in list
        found += !e.HasOwnProp('header')
    Pal.count.Text := (Pal.mode = 'keys') ? found ' ' WinarchyText(found = 1 ? 'binding' : 'bindings') : (q = '' ? '' : found ' ' WinarchyText(found = 1 ? 'result' : 'results'))
    PalDraw()
}

PalDraw() {
    keys := Pal.mode = 'keys'
    c := Pal.colors, n := Pal.rows.Length, len := Pal.list.Length
    if Pal.armed != Pal.sel
        Pal.armed := 0
    if Pal.sel {
        if (Pal.sel < Pal.top)
            Pal.top := Pal.sel
        else if (Pal.sel > Pal.top + n - 1)
            Pal.top := Pal.sel - n + 1
        if (Pal.top = Pal.sel && Pal.sel > 1 && Pal.list[Pal.sel - 1].HasOwnProp('header'))
            Pal.top -= 1                 ; keep the section title above its first row
    }
    Pal.top := Max(1, Min(Pal.top, len - n + 1))
    for k, r in Pal.rows {
        i := Pal.top + k - 1
        e := (i <= len) ? Pal.list[i] : {text: (k = 1 && !len) ? WinarchyText('No matches') : '', hint: '', empty: true}
        head := e.HasOwnProp('header'), on := (i = Pal.sel)
        split := head ? Pal.labelW + Pal.hintW : (e.HasOwnProp('item') && e.item.HasOwnProp('labelW')) ? e.item.labelW : Pal.labelW
        if (split != r.split) {
            r.split := split
            r.label.Move(, , split + 8)
            r.hint.Move(Pal.pad + split, , Pal.labelW + Pal.hintW - split + 8)
            r.hint.Visible := split < Pal.labelW + Pal.hintW
            r.label.Redraw(), r.hint.Redraw()
        }
        if (on != r.on) {
            r.on := on
            r.label.Opt('Background' (on ? c.ac : c.bg))
            r.hint.Opt('Background' (on ? c.ac : c.bg))
        }
        r.label.SetFont((head ? 'bold' : 'norm') ' c' (on ? c.on : head ? c.act : e.HasOwnProp('empty') ? c.mut : c.fg))
        r.hint.SetFont('c' (on ? c.on : keys ? c.fg : c.mut))
        r.label.Text := (e.HasOwnProp('item') && e.item.HasOwnProp('current') && e.item.current ? Chr(0x25CF) : '') ' ' e.text
        r.hint.Text := (on && Pal.armed ? WinarchyText('Enter again') : e.hint) ' '
    }
    PalPreview()
}

; Side panel: layout items draw four windows tiled that way, picker items show a picture.
PalPreview() {
    pv := Pal.pv
    e := Pal.sel ? Pal.list[Pal.sel] : ''
    item := (IsObject(e) && e.HasOwnProp('item')) ? e.item : ''
    lay := (IsObject(item) && item.HasOwnProp('layout')) ? item.layout : ''
    pictured := IsObject(item) && item.HasOwnProp('pic')
    extra := (lay != '') ? 260 : (pictured && pv.panelW) ? pv.panelW + 20 : 0
    if (extra != pv.extra) {
        pv.extra := extra
        if pv.shown {
            Pal.gui.Move(, , pv.w0 + extra, pv.h)
            WinGetPos(&x, , &width, , Pal.gui.Hwnd)
            if (x + width > pv.right)
                WinMove(Max(pv.left, pv.right - width), , , , Pal.gui.Hwnd)
        }
    }
    for b in pv.boxes
        b.Visible := false
    if pictured
        PalPicture(item)
    else
        pv.pic.Visible := false, pv.note.Visible := false
    if (lay = '')
        return
    px := pv.w0 + 20, py := Pal.y0 + 6, pw := 220, ph := 150
    for i, b in pv.boxes {
        r := LayoutRects(lay)[i]
        b.Opt('Background' (i = 1 ? Pal.colors.ac : Pal.colors.mut))
        b.Move(px + Round(r[1] * pw) + 2, py + Round(r[2] * ph) + 2, Round(r[3] * pw) - 4, Round(r[4] * ph) - 4)
        b.Visible := true
    }
}

; WIN32_FILE_ATTRIBUTE_DATA stores ftLastWriteTime at byte 20.
FileMtime(path) {
    info := Buffer(36, 0)
    if !DllCall('GetFileAttributesExW', 'ptr', StrPtr(path), 'int', 0, 'ptr', info)
        return 0
    return NumGet(info, 20, 'uint64')
}

; Nunca decodifica el original; la CLI genera las vistas que faltan o quedaron viejas.
PickerPreviewWidth(workAreaDip, paletteDip) {
    return Max(0, Min(440, workAreaDip - paletteDip - 20))
}

PickerVisibleRows(workAreaDip, rowHeight, requested) {
    return Max(1, Min(requested, Floor((workAreaDip - 194) / rowHeight)))
}

PickerPreviewStale(source, pic) {
    if !FileExist(pic)
        return true
    if (source = '' || !FileExist(source))
        return false
    sourceTime := FileMtime(source), picTime := FileMtime(pic)
    return !picTime || !sourceTime || picTime < sourceTime
}

PalPicture(item) {
    pv := Pal.pv
    if !PickerPreviewStale(item.source, item.pic) {
        mtime := FileMtime(item.pic)
        if (pv.path != item.pic || pv.mtime != mtime)
            try {
                pv.pic.Value := Format('*w{} *h{} {}', pv.panelW * A_ScreenDPI // 96, pv.panelH * A_ScreenDPI // 96, item.pic)
                pv.path := item.pic, pv.mtime := mtime
            } catch
                pv.path := ''
        shown := (pv.path = item.pic)
        pv.note.Text := WinarchyText('No preview')
        pv.note.Visible := !shown
        pv.pic.Visible := shown
        return
    }
    if !pv.made.Has(item.make) {
        pv.made[item.make] := A_TickCount
        Winarchy(item.make, false)
    }
    waiting := A_TickCount - pv.made[item.make] < 15000
    pv.pic.Visible := false
    pv.note.Text := WinarchyText(waiting ? 'Preparing preview' : 'No preview')
    pv.note.Visible := true
    if waiting
        SetTimer(PalPreview, -300)
}

; Four windows as [x, y, w, h] fractions; the first is the main one.
LayoutRects(name) {
    switch name {
        case 'bsp': return [[0, 0, .5, 1], [.5, 0, .5, .5], [.5, .5, .25, .5], [.75, .5, .25, .5]]
        case 'grid': return [[0, 0, .5, .5], [.5, 0, .5, .5], [0, .5, .5, .5], [.5, .5, .5, .5]]
        case 'columns': return [[0, 0, .25, 1], [.25, 0, .25, 1], [.5, 0, .25, 1], [.75, 0, .25, 1]]
        case 'rows': return [[0, 0, 1, .25], [0, .25, 1, .25], [0, .5, 1, .25], [0, .75, 1, .25]]
        case 'vertical-stack': return [[0, 0, .5, 1], [.5, 0, .5, 1 / 3], [.5, 1 / 3, .5, 1 / 3], [.5, 2 / 3, .5, 1 / 3]]
        case 'right-main-vertical-stack': return [[.5, 0, .5, 1], [0, 0, .5, 1 / 3], [0, 1 / 3, .5, 1 / 3], [0, 2 / 3, .5, 1 / 3]]
        case 'horizontal-stack': return [[0, 0, 1, .5], [0, .5, 1 / 3, .5], [1 / 3, .5, 1 / 3, .5], [2 / 3, .5, 1 / 3, .5]]
        case 'ultrawide-vertical-stack': return [[.25, 0, .5, 1], [0, 0, .25, 1], [.75, 0, .25, .5], [.75, .5, .25, .5]]
        case 'scrolling': return [[0, 0, .4, 1], [.4, 0, .4, 1], [.8, 0, .2, 1], [0, 0, 0, 0]]
        case 'floating': return [[.04, .06, .5, .55], [.34, .18, .5, .55], [.16, .36, .5, .55], [.46, .4, .5, .55]]
    }
    return [[0, 0, 1, 1], [0, 0, 0, 0], [0, 0, 0, 0], [0, 0, 0, 0]]
}

PalMove(d) {
    if !Pal.sel
        return
    len := Pal.list.Length, i := Pal.sel, step := (d > 0) ? 1 : -1
    loop Abs(d) {
        j := i
        loop {
            j += step
            if (j < 1 || j > len) {
                if (Abs(d) > 1)          ; page / wheel: stop at the ends
                    break 2
                j := (j < 1) ? len : 1
            }
            if !Pal.list[j].HasOwnProp('header')
                break
        }
        i := j
    }
    Pal.sel := i
    PalDraw()
}

; Al soltar: si cerrara al apretar, la repetición de la tecla caería en la ventana de atrás.
PalOnRelease(key, act) {
    KeyWait(key)
    if PalActive()
        act()
}

PalEnter() {
    if !Pal.sel || !Pal.list[Pal.sel].HasOwnProp('item')
        return
    it := Pal.list[Pal.sel].item
    if it.HasOwnProp('sub') {
        if it.HasOwnProp('build')
            it.sub := it.build.Call()
        Pal.stack.Push({items: Pal.items, title: Pal.title, sel: Pal.sel})
        Pal.items := it.sub, Pal.title := it.HasOwnProp('crumb') ? it.crumb : it.text
        Pal.edit.Value := ''
        PalRefresh()
        return
    }
    if MenuHas(it, 'danger') {
        if Pal.armed != Pal.sel {
            Pal.armed := Pal.sel, Pal.armedAt := A_TickCount
            PalDraw()
            return
        }
        if A_TickCount - Pal.armedAt < DllCall('GetDoubleClickTime')    ; un doble clic no es la confirmación
            return
    }
    PalClose()
    it.action.Call()
}

PalBack() {
    if !Pal.stack.Length
        return
    prev := Pal.stack.Pop()
    Pal.items := prev.items, Pal.title := prev.title
    PalRefresh(prev.sel)
}

PalEscape() {
    if (Pal.edit.Value != '') {
        Pal.edit.Value := ''
        PalRefresh()
    } else if Pal.stack.Length
        PalBack()
    else
        PalClose()
}

; List index under the cursor, or 0.
PalIndexAtCursor(hwnd) {
    if !IsObject(Pal) || DllCall('GetAncestor', 'ptr', hwnd, 'uint', 2, 'ptr') != Pal.gui.Hwnd
        return 0
    pt := Buffer(8)
    DllCall('GetCursorPos', 'ptr', pt)
    DllCall('ScreenToClient', 'ptr', Pal.gui.Hwnd, 'ptr', pt)
    x := NumGet(pt, 0, 'int') * 96 / A_ScreenDPI, y := NumGet(pt, 4, 'int') * 96 / A_ScreenDPI
    k := Floor((y - Pal.y0) / Pal.rowH) + 1
    if (x < Pal.x0 || x > Pal.x1 || k < 1 || k > Pal.rows.Length)
        return 0
    i := Pal.top + k - 1
    return (i <= Pal.list.Length && !Pal.list[i].HasOwnProp('header')) ? i : 0
}

CursorPoint() {
    point := 0
    DllCall('GetCursorPos', 'int64*', &point)
    return point
}

PalMouseMove(wParam, lParam, msg, hwnd) {
    if !IsObject(Pal) || (point := CursorPoint()) = Pal.mouse    ; ignore moves where the pointer stayed put
        return
    Pal.mouse := point
    if (i := PalIndexAtCursor(hwnd)) && (i != Pal.sel) {
        Pal.sel := i
        PalDraw()
    }
}

PalPress(wParam, lParam, msg, hwnd) {
    if IsObject(Pal)
        Pal.pressed := PalIndexAtCursor(hwnd)
}

; Vale solo si se apretó y se soltó sobre la misma fila.
PalClick(wParam, lParam, msg, hwnd) {
    if (i := PalIndexAtCursor(hwnd)) && i = Pal.pressed {
        Pal.sel := i
        PalDraw()
        PalEnter()
    }
}

PalWheel(wParam, lParam, msg, hwnd) {
    if !IsObject(Pal) || DllCall('GetAncestor', 'ptr', hwnd, 'uint', 2, 'ptr') != Pal.gui.Hwnd
        return
    delta := (wParam >> 16) & 0xFFFF
    PalMove(delta > 0x7FFF ? 3 : -3)
    return 0
}

#HotIf PalActive()
Up::PalMove(-1)
Down::PalMove(1)
Tab::PalMove(1)
+Tab::PalMove(-1)
PgUp::PalMove(-Pal.rows.Length)
PgDn::PalMove(Pal.rows.Length)
Enter::PalOnRelease('Enter', PalEnter)
NumpadEnter::PalOnRelease('NumpadEnter', PalEnter)
Esc::PalOnRelease('Esc', PalEscape)
#HotIf PalActive() && Pal.edit.Value = ''
Backspace::PalBack()
NumpadHome::
+Home::
^Home::
Home::PalMove(-Pal.list.Length)
NumpadEnd::
+End::
^End::
End::PalMove(Pal.list.Length)
#HotIf

WorkAreaUnderMouse(&wl, &wt, &wr, &wb) {
    CoordMode('Mouse', 'Screen')
    MouseGetPos(&mx, &my)
    wl := 0, wt := 0, wr := A_ScreenWidth, wb := A_ScreenHeight
    loop MonitorGetCount() {
        MonitorGet(A_Index, &l, &t, &r, &b)
        if (mx >= l && mx < r && my >= t && my < b) {
            MonitorGetWorkArea(A_Index, &wl, &wt, &wr, &wb)
            return
        }
    }
}

; --- Lista de juegos (games.toml + games.user.toml: exe = "...") ---------------
GameExes := Map()
LoadGames() {
    global GameExes, GamesTomls
    GameExes := Map()
    for index, file in GamesTomls {
        if !FileExist(file)
            continue
        text := ''
        try text := FileRead(file, 'UTF-8')
        launcher := false
        for line in StrSplit(text, '`n') {
            if RegExMatch(line, '^\s*\[\[(\w+)\]\]', &section)
                launcher := section[1] = 'launchers'
            else if RegExMatch(line, 'i)^\s*exe\s*=\s*"([^"]+)"', &m) {
                exe := StrLower(m[1])
                if !InStr(exe, '*') && !GameExes.Has(exe)   ; los placeholders con * se ignoran
                    GameExes[exe] := launcher ? 'launcher' : index = 1 ? 'catalog' : 'user'
            }
        }
    }
}
LoadGames()

GamesStamp() {
    s := ''
    for f in GamesTomls
        try s .= FileGetTime(f) ';'
    return s
}
GamesSeen := GamesStamp()

; sin WS_CAPTION y del tamaño de su monitor; el escritorio y la shell no cuentan
CoversMonitor(hwnd) {
    try {
        if WinGetStyle(hwnd) & 0xC00000
            return false
        exe := StrLower(WinGetProcessName(hwnd))
        if exe = 'explorer.exe' || exe = 'searchhost.exe' || exe = 'yasb.exe' || exe = 'winarchy-shell.exe'
            return false
        WinGetPos(&x, &y, &w, &h, hwnd)
        loop MonitorGetCount() {
            MonitorGet(A_Index, &l, &t, &r, &b)
            if (x <= l && y <= t && x + w >= r && y + h >= b)
                return true
        }
    }
    return false
}

; --- Game-mode watcher (≥1 s, costo CPU despreciable) --------------------------
; El flag que leen la barra y la shell se escribe solo al entrar y salir, y nunca pisa uno manual.
SyncGameFlag(registered, path) {
    static was := false
    if registered = was
        return
    was := registered
    try {
        if registered {
            if !FileExist(path)
                FileAppend('auto', path)
        } else if FileExist(path) && Trim(FileRead(path), ' `t`r`n') = 'auto'
            FileDelete(path)
    }
}
GameModeActive := false
SetTimer(GameWatch, 1000)

GameWatch() {
    global GameModeActive, GamesSeen
    active := false

    ; altas en caliente (`game-mode add`): recargar solo si cambió algún toml
    if ((now := GamesStamp()) != GamesSeen) {
        GamesSeen := now
        LoadGames()
    }

    ; 1) Proceso en primer plano listado en games.toml; un video a pantalla completa no cuenta como juego
    origin := ''
    try origin := GameOrigin(WinGetProcessName('A'))
    registered := origin != ''
    SyncGameFlag(registered && origin != 'launcher', GameFlag)

    ; 2) Flag: el de arriba o el manual de `winarchy game-mode on`
    active := registered || FileExist(GameFlag)

    ; 3) Red de seguridad: fullscreen-exclusive
    if !active
        active := CoversMonitor(WinExist('A'))

    ; NO se suspenden los hotkeys en game-mode: igual que la tecla Windows, siguen
    ; vivos durante el juego. game-mode NO pausa komorebi (solo flota la ventana del
    ; juego vía ignore-rule), así que el tiling y SUPER+1/2 siguen funcionando; los
    ; combos de geometría aplican al resto de ventanas tileadas. game-mode solo
    ; trackea estado. Animaciones ya apagadas siempre (config).
    if (active && !GameModeActive) {
        GameModeActive := true
    } else if (!active && GameModeActive) {
        GameModeActive := false
    }
}

; --- Accent watcher (theme dinámico auto-accent) -------------------------------
; Solo activo si existe state\dynamic-accent (lo escribe `winarchy theme set` de un
; theme con dynamic_accent = true). Tick ocioso = 1 FileExist; con marker, 1 RegRead.
AccentMarker := StateDir "\dynamic-accent"
AccentPending := ''            ; debounce: 2 lecturas iguales antes de sincronizar
AccentLastSynced := ''         ; guard anti-loop si el sync falla
AccentSyncTick := 0
SetTimer(AccentWatch, 5000)

AccentWatch() {
    global AccentPending, AccentLastSynced, AccentSyncTick
    if !FileExist(AccentMarker) || GameModeActive   ; inerte sin theme dinámico o en juego
        return
    try v := RegRead('HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Explorer\Accent', 'AccentColorMenu')
    catch
        return
    hex := Format('#{:02x}{:02x}{:02x}', v & 0xFF, (v >> 8) & 0xFF, (v >> 16) & 0xFF)
    try cur := Trim(FileRead(AccentMarker, 'UTF-8'))
    catch
        return   ; theme set lo está reescribiendo; el próximo tick lo lee
    if (hex = cur) {
        AccentPending := ''
        return
    }
    ; Windows escribe el accent en varias pasadas al cambiar wallpaper: confirmar
    ; el valor en dos ticks seguidos antes de disparar nada
    if (hex != AccentPending) {
        AccentPending := hex
        return
    }
    ; si el sync no actualizó el marker (falló), no spawnear pwsh cada 5 s
    if (hex = AccentLastSynced && A_TickCount - AccentSyncTick < 60000)
        return
    AccentLastSynced := hex
    AccentSyncTick := A_TickCount
    Winarchy('accent sync', false)
}

; ============================================================================
; HOTKEYS — SUPER scheme (still live in game mode, like the Windows key).
; SUPER+K lists them: "; --- Title ---" is a section, the inline comment the action.
; ============================================================================

; --- Apps ---------------------------------------------------------------------
#Enter::Wezterm()                                ; terminal
#Space::MenuKey('Space', ShowLauncher)           ; launcher
#s::MenuKey('s', ShowFileSearch)                 ; search files
#+Enter::Run(DefaultBrowser())                   ; browser
#+b::Run(DefaultBrowser())
#+f::OpenFiles()                                 ; file explorer
#e::OpenFiles()                                   ; Files if installed, else Explorer
; Win+N stays with Windows (notification center; the YASB bell mirrors it)
#+n::OpenNews()                                  ; news panel (native shell)
#+m::LaunchMusic()                               ; music (Spotify / YT Music)
#+o::LaunchObsidian()                            ; Obsidian
#!r::RunDialog()                                 ; Run dialog (Win+R is retile)
#+q::Run('calc.exe')                             ; calculator
#^+a::Winarchy('agent launch')                   ; coding agent

; --- Menus ----------------------------------------------------------------------
#!Space::MenuKey('Space', ShowMainMenu)          ; Winarchy menu
#Esc::MenuKey('Esc', ShowSystemMenu)             ; system / power menu
^+Esc::TaskManager()                             ; task manager (Argus when installed)
#k::ToggleKeyOverlay()                           ; this keybindings list
#i::ShellIsland('island.expand')                 ; native shell: expand the island
#!t::FocusDock()                                 ; focus the dock
; --- Webapps --------------------------------------------------------------------
#+a::WebApp('https://chatgpt.com')               ; ChatGPT
#+!a::WebApp('https://claude.ai')                ; Claude
#+y::WebApp('https://youtube.com')               ; YouTube
#+x::WebApp('https://x.com')                     ; X
#+c::WebApp('https://calendar.google.com')       ; Google Calendar
#+!g::WebApp('https://web.whatsapp.com')         ; WhatsApp

; --- Clipboard ------------------------------------------------------------------
#a::Send('^a')                                   ; select all
#c::Send(InTerminal() ? '^+c' : '^c')            ; copy
$#v::Send(InTerminal() ? '^+v' : '^v')           ; paste ($: SUPER+Ctrl+V sends Win+V and must not land here)
#x::Send('^x')                                   ; cut
#^v::MenuKey('v', ShowClipboard)                 ; clipboard history

; --- Windows -------------------------------------------------------------------
#w::CloseWindow()                                ; close window
#q::CloseWindow()
#f::Komorebic('toggle-monocle')                  ; monocle (fill the workspace)
#!f::Komorebic('toggle-maximize')                ; maximize
#m::Komorebic('minimize')                        ; minimize
#t::Komorebic('toggle-float')                    ; float / tile
#p::Komorebic('toggle-pause')                    ; pause tiling
#r::Komorebic('retile')                          ; retile
#+r::Winarchy('reload')                          ; reload the whole stack
#^+Enter::Komorebic('promote')                   ; promote to the largest tile
#+l::CycleWorkspaceMode(1)                       ; next mode (tiling, scrolling, floating)
#!+l::CycleWorkspaceMode(-1)                      ; previous mode
#Tab::CycleOccupied(1)                           ; next occupied workspace
#+Tab::CycleOccupied(-1)                         ; previous occupied workspace
#^Tab::Komorebic('focus-last-workspace')         ; back to the workspace you came from
#WheelDown::MarkWinChord(), CycleOccupied(-1, false)             ; scroll down = previous occupied workspace
#WheelUp::MarkWinChord(), CycleOccupied(1, false)                ; scroll up = next occupied workspace
#^Enter::Komorebic('promote-focus')              ; focus the largest tile
#+h::Komorebic('flip-layout horizontal')         ; mirror layout left / right
#+j::Komorebic('flip-layout vertical')           ; mirror layout up / down
#+z::ToggleWorkspaceTiling()                     ; stop tiling this workspace
#!Home::Komorebic('quick-save-resize')           ; save tile sizes
#Home::Komorebic('quick-load-resize')            ; restore tile sizes
#+d::Komorebic('toggle-transparency')            ; dim unfocused windows
#^i::ToggleStayAwake()                           ; stay awake
#^e::MenuKey('e', ShowEmoji)                     ; emoji picker (Win+. is the monitor hotkey here)
#^f::Komorebic('toggle-workspace-layer')         ; switch tiling / floating layer
#^+l::Komorebic('toggle-lock')                   ; lock the tile in place
#^l::DllCall('LockWorkStation')                  ; lock the session

; --- Mouse ---------------------------------------------------------------------
#LButton::WindowDrag(true)                       ; drag to move the window under the cursor
#RButton::WindowDrag(false)                      ; drag to resize it (grab the nearest edge or corner)

; --- Focus ---------------------------------------------------------------------
#Left::HorizontalNav('focus', 'left')            ; move focus
#Right::HorizontalNav('focus', 'right')
#Up::Komorebic('focus up')
#Down::Komorebic('focus down')

; --- Move window ---------------------------------------------------------------
#+Left::HorizontalNav('move', 'left')            ; move window
#+Right::HorizontalNav('move', 'right')
#+Up::Komorebic('move up')
#+Down::Komorebic('move down')

; --- Stacks (tabs in komorebi's stackbar) ---------------------------------------
#!Left::Komorebic('stack left')                  ; stack with the neighbour
#!Right::Komorebic('stack right')
#!Up::Komorebic('stack up')
#!Down::Komorebic('stack down')
#!u::Komorebic('unstack')                        ; take the window out of the stack
#^s::Komorebic('stack-all')                      ; stack the whole workspace
#^u::Komorebic('unstack-all')                    ; unstack the whole container
#!g::Komorebic('unstack')
#!,::Komorebic('cycle-stack previous')           ; previous tab
#!.::Komorebic('cycle-stack next')               ; next tab
#!+Tab::Komorebic('cycle-stack previous')
#!Tab::Komorebic('cycle-stack next')
#^Left::Komorebic('cycle-stack previous')
#^Right::Komorebic('cycle-stack next')
#!WheelUp::MarkWinChord(), Komorebic('cycle-stack previous')
#!WheelDown::MarkWinChord(), Komorebic('cycle-stack next')
#!1::Komorebic('focus-stack-window 0')           ; go to tab N of the stack
#!2::Komorebic('focus-stack-window 1')
#!3::Komorebic('focus-stack-window 2')
#!4::Komorebic('focus-stack-window 3')
#!5::Komorebic('focus-stack-window 4')

; --- Resize --------------------------------------------------------------------
#=::Komorebic('resize-axis horizontal increase') ; wider
#-::Komorebic('resize-axis horizontal decrease') ; narrower
#+=::Komorebic('resize-axis vertical increase')  ; taller
#+-::Komorebic('resize-axis vertical decrease')  ; shorter
#!=::ResizeStep('horizontal increase', 15)       ; wider, a little
#!-::ResizeStep('horizontal decrease', 15)       ; narrower, a little
#!+=::ResizeStep('vertical increase', 15)        ; taller, a little
#!+-::ResizeStep('vertical decrease', 15)        ; shorter, a little
#^=::ResizeStep('horizontal increase', 150)      ; wider, a lot
#^-::ResizeStep('horizontal decrease', 150)      ; narrower, a lot
#^+=::ResizeStep('vertical increase', 150)       ; taller, a lot
#^+-::ResizeStep('vertical decrease', 150)       ; shorter, a lot

; --- Workspaces (komorebi, not Windows virtual desktops) -------------------------
#1::FocusWorkspace(0)                            ; go to workspace N of the monitor under the cursor
#2::FocusWorkspace(1)
#3::FocusWorkspace(2)
#4::FocusWorkspace(3)
#5::FocusWorkspace(4)
#6::FocusWorkspace(5)
#7::FocusWorkspace(6)
#8::FocusWorkspace(7)
#9::FocusWorkspace(8)
#0::FocusWorkspace(9)

#^+1::DockPin(1)                                  ; open or focus dock app N
#^+2::DockPin(2)
#^+3::DockPin(3)
#^+4::DockPin(4)
#^+5::DockPin(5)
#^+6::DockPin(6)
#^+7::DockPin(7)
#^+8::DockPin(8)
#^+9::DockPin(9)
#+1::Komorebic('move-to-workspace 0')            ; move window to workspace
#+2::Komorebic('move-to-workspace 1')
#+3::Komorebic('move-to-workspace 2')
#+4::Komorebic('move-to-workspace 3')
#+5::Komorebic('move-to-workspace 4')
#+6::Komorebic('move-to-workspace 5')
#+7::Komorebic('move-to-workspace 6')
#+8::Komorebic('move-to-workspace 7')
#+9::Komorebic('move-to-workspace 8')
#+0::Komorebic('move-to-workspace 9')

#^1::Komorebic('send-to-workspace 0')            ; send window to workspace, stay here
#^2::Komorebic('send-to-workspace 1')
#^3::Komorebic('send-to-workspace 2')
#^4::Komorebic('send-to-workspace 3')
#^5::Komorebic('send-to-workspace 4')
#^6::Komorebic('send-to-workspace 5')
#^7::Komorebic('send-to-workspace 6')
#^8::Komorebic('send-to-workspace 7')
#^9::Komorebic('send-to-workspace 8')
#^0::Komorebic('send-to-workspace 9')

#+!1::Komorebic('send-to-workspace 0')
#+!2::Komorebic('send-to-workspace 1')
#+!3::Komorebic('send-to-workspace 2')
#+!4::Komorebic('send-to-workspace 3')
#+!5::Komorebic('send-to-workspace 4')
#+!6::Komorebic('send-to-workspace 5')
#+!7::Komorebic('send-to-workspace 6')
#+!8::Komorebic('send-to-workspace 7')
#+!9::Komorebic('send-to-workspace 8')
#+!0::Komorebic('send-to-workspace 9')

; --- Monitors ------------------------------------------------------------------
#,::Komorebic('cycle-monitor previous')    ; focus previous monitor
#.::Komorebic('cycle-monitor next')        ; focus next monitor
#+,::Komorebic('cycle-move-to-monitor previous')    ; move window to previous monitor
#+.::Komorebic('cycle-move-to-monitor next')        ; move window to next monitor
#^,::Komorebic('cycle-send-to-monitor previous') ; send window to previous monitor, stay here
#^.::Komorebic('cycle-send-to-monitor next')     ; send window to next monitor, stay here
#!+,::Komorebic('cycle-move-workspace-to-monitor previous')  ; move workspace to previous monitor
#!+.::Komorebic('cycle-move-workspace-to-monitor next')      ; move workspace to next monitor
#+^Left::MonitorToward('l', 'move-to-monitor')               ; move window to the monitor on that side
#+^Right::MonitorToward('r', 'move-to-monitor')
#+^Up::MonitorToward('u', 'move-to-monitor')
#+^Down::MonitorToward('d', 'move-to-monitor')
#+!Left::MonitorToward('l', 'move-workspace-to-monitor')     ; move workspace to the monitor on that side
#+!Right::MonitorToward('r', 'move-workspace-to-monitor')
#+!Up::MonitorToward('u', 'move-workspace-to-monitor')
#+!Down::MonitorToward('d', 'move-workspace-to-monitor')
^!Tab::Komorebic('cycle-monitor next')                       ; focus next monitor
^!+Tab::Komorebic('cycle-monitor previous')                  ; focus previous monitor

; --- Capture (ShareX) ------------------------------------------------------------
#+s::Sharex('RectangleRegion')                   ; region
#+w::Sharex('ActiveWindow')                      ; active window
#+p::Sharex('PrintScreen')                       ; full screen
#+v::Sharex('ScreenRecorder')                    ; record screen
#+g::Sharex('ScreenRecorderGIF')                 ; record as GIF
#^+v::Sharex('StopScreenRecording')              ; stop recording
#^o::Sharex('OCR')                               ; text from screen (OCR)
#^PrintScreen::Sharex('OCR')
#PrintScreen::Sharex('ScreenColorPicker')        ; color picker
#^q::Sharex('QRCodeScanRegion')                  ; scan QR code

; --- Themes --------------------------------------------------------------------
#+t::Winarchy('theme next')                      ; next theme
#^t::OpenPicker('theme')                         ; choose theme
#^w::OpenPicker('background')                    ; choose wallpaper
#^Space::Winarchy('background next')             ; next background

; --- System settings -------------------------------------------------------------
#^a::OpenSettings('ms-settings:sound')       ; sound
#^b::OpenSettings('ms-settings:bluetooth')   ; bluetooth
#^n::OpenSettings('ms-settings:network')     ; network
#^d::OpenSettings('ms-settings:display')     ; display
#^p::OpenSettings('ms-settings:powersleep')  ; power & sleep

; User overrides: config\ahk\user.ahk (untracked). Its hotkeys show in SUPER+K under
; "User", or under their own "; --- Title ---" headers.
#HotIf
#Include *i %A_ScriptDir%\user.ahk

OpenFiles() {
    ; la copia de `--install` trae su theme y sus ajustes: no se le pisan
    installed := EnvGet('LOCALAPPDATA') '\Programs\winarchy-files\winarchy-files.exe'
    if FileExist(installed) {
        Run('"' installed '"')
        return
    }
    for exe in [StateDir '\bin\winarchy-files.exe', RepoRoot '\files\target\release\winarchy-files.exe'] {
        if FileExist(exe) {
            EnvSet('WINARCHY_FILES_THEME', RepoRoot '\config\files\theme.json')
            EnvSet('WINARCHY_FILES_SETTINGS', StateDir '\files-settings.json')
            Run('"' exe '"')
            EnvSet('WINARCHY_FILES_THEME')
            EnvSet('WINARCHY_FILES_SETTINGS')
            return
        }
    }
    Run('explorer.exe')
}

AhkStarted := true   ; fin del arranque
