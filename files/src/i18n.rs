use std::sync::atomic::{AtomicU8, Ordering};

const ES: &[(&str, &str)] = &[
    ("Up", "Subir"),
    ("Address", "Dirección"),
    ("New folder name", "Nombre de la carpeta nueva"),
    ("Create folder", "Crear carpeta"),
    ("New name for one selected item", "Nuevo nombre para el elemento seleccionado"),
    ("Rename selected", "Renombrar"),
    ("Delete to Recycle Bin", "Enviar a la Papelera"),
    ("Copy", "Copiar"),
    ("Cut", "Cortar"),
    ("Paste here", "Pegar aquí"),
    ("Destination folder", "Carpeta de destino"),
    ("Filter by name", "Filtrar por nombre"),
    ("Name", "Nombre"),
    ("Size", "Tamaño"),
    ("Modified", "Modificado"),
    ("Show hidden items", "Mostrar elementos ocultos"),
    ("Hidden: shown", "Ocultos: visibles"),
    ("Hidden: off", "Ocultos: no"),
    ("Search subfolders", "Buscar en subcarpetas"),
    ("Subfolders: on", "Subcarpetas: sí"),
    ("Subfolders: off", "Subcarpetas: no"),
    ("New window", "Nueva ventana"),
    ("Copy here", "Copiar aquí"),
    ("Select", "Seleccionar"),
    ("Select all", "Seleccionar todo"),
    ("Home", "Inicio"),
    ("Desktop", "Escritorio"),
    ("Documents", "Documentos"),
    ("Downloads", "Descargas"),
    ("Pictures", "Imágenes"),
    ("Music", "Música"),
    ("Videos", "Vídeos"),
    ("Folder", "Carpeta"),
    ("File", "Archivo"),
    ("Language: auto", "Idioma: automático"),
    ("Language: Spanish", "Idioma: español"),
    ("Language: English", "Idioma: inglés"),
    ("Change language", "Cambiar idioma"),
    ("New tab", "Nueva pestaña"),
    ("Close tab", "Cerrar pestaña"),
    ("Tab", "Pestaña"),
    ("Back", "Atrás"),
    ("Forward", "Adelante"),
    ("Create file", "Crear archivo"),
    ("New folder or file name", "Nombre de carpeta o archivo nuevo"),
    ("Enter a single file name", "Escribí un solo nombre de archivo"),
    ("Could not create file", "No se pudo crear el archivo"),
    ("Copy path", "Copiar ruta"),
    ("Path copied", "Ruta copiada"),
    ("Terminal here", "Terminal aquí"),
    ("Could not open terminal", "No se pudo abrir la terminal"),
    ("Duplicate tab", "Duplicar pestaña"),
    ("Reopen closed tab", "Reabrir pestaña cerrada"),
    ("Close other tabs", "Cerrar las demás pestañas"),
    ("Delete permanently", "Eliminar definitivamente"),
    ("Deleting permanently…", "Eliminando definitivamente…"),
    ("Copy path with quotes", "Copiar ruta con comillas"),
    ("Show in folder", "Mostrar en su carpeta"),
    ("Open in new tab", "Abrir en pestaña nueva"),
    ("Open with…", "Abrir con…"),
    ("Open with ▸", "Abrir con ▸"),
    ("Convert ▸", "Convertir ▸"),
    ("Convert to JPG", "Convertir a JPG"),
    ("Convert to PNG", "Convertir a PNG"),
    ("Smaller picture", "Imagen más liviana"),
    ("Convert to MP3", "Convertir a MP3"),
    ("Convert to MP4", "Convertir a MP4"),
    ("Smaller video", "Video más liviano"),
    ("Converting…", "Convirtiendo…"),
    ("Conversion canceled", "Conversión cancelada"),
    ("Still converting. Close again to cancel and exit.", "Todavía convirtiendo. Cerrá otra vez para cancelar y salir."),
    ("Archive work and a conversion are still running.", "Todavía hay archivos comprimidos y una conversión en curso."),
    ("It has no sound", "No tiene sonido"),
    ("It could not be checked for HDR in time", "No se pudo comprobar a tiempo si es HDR"),
    ("A conversion is still running.", "Todavía hay una conversión en curso."),
    ("ffmpeg stopped without saying why", "ffmpeg se cortó sin decir por qué"),
    ("ffmpeg is not installed", "ffmpeg no está instalado"),
    ("It has no picture", "No tiene imagen"),
    ("It is HDR video, which would come out washed out", "Es un video HDR y saldría lavado"),
    ("Choose another app…", "Elegir otra app…"),
    ("Shortcut", "Acceso directo"),
    ("Create shortcut", "Crear acceso directo"),
    ("Could not create shortcut", "No se pudo crear el acceso directo"),
    ("Reset column widths", "Restablecer ancho de columnas"),
    ("Sort by name", "Ordenar por nombre"),
    ("Sort by name ▲", "Ordenar por nombre ▲"),
    ("Sort by name ▼", "Ordenar por nombre ▼"),
    ("Sort by size", "Ordenar por tamaño"),
    ("Sort by size ▲", "Ordenar por tamaño ▲"),
    ("Sort by size ▼", "Ordenar por tamaño ▼"),
    ("Sort by date", "Ordenar por fecha"),
    ("Sort by date ▲", "Ordenar por fecha ▲"),
    ("Sort by date ▼", "Ordenar por fecha ▼"),
    ("Share", "Compartir"),
    ("Subfolders included: click to search only this folder", "Subcarpetas incluidas: clic para buscar solo en esta carpeta"),
    ("Click to include subfolders in the list and the filter", "Clic para incluir subcarpetas en la lista y el filtro"),
    ("Searching…", "Buscando…"),
    ("hidden", "ocultos"),
    ("hidden|one", "oculto"), ("Size unknown", "Tamaño desconocido"),
    ("only the first matches", "solo las primeras coincidencias"),
    ("from the Windows index, which may not cover this folder", "del índice de Windows, que puede no cubrir esta carpeta"),
    ("limited to the first", "limitado a los primeros"),
    ("Show more options", "Mostrar más opciones"),
    ("Favorites", "Favoritos"),
    ("Devices", "Dispositivos"),
    ("Local Disk", "Disco local"),
    ("Removable Disk", "Disco extraíble"),
    ("CD/DVD Drive", "Unidad de CD/DVD"),
    ("Network Drive", "Unidad de red"),
    ("Eject", "Expulsar"),
    ("Could not eject", "No se pudo expulsar"),
    ("Add to favorites", "Agregar a favoritos"),
    ("Remove from favorites", "Quitar de favoritos"),
    ("This folder is empty", "Esta carpeta está vacía"),
    ("All items here are hidden", "Todos los elementos están ocultos"),
    ("No items match the filter", "Ningún elemento coincide con el filtro"),
    ("Subfolders", "Subcarpetas"),
    ("Settings file", "Archivo de configuración"),
    ("New", "Nuevo"),
    ("Sort", "Ordenar"),
    ("More", "Más"),
    ("Details", "Detalles"),
    ("Preview pane", "Panel de vista previa"),
    ("Refresh", "Actualizar"),
    ("Sort by", "Ordenar por"),
    ("New file name", "Nombre del archivo nuevo"),
    ("New name", "Nombre nuevo"),
    ("Tags, separated by commas", "Etiquetas, separadas por comas"),
    ("Repository URL", "URL del repositorio"),
    ("Copy to this folder", "Copiar a esta carpeta"),
    ("Move to this folder", "Mover a esta carpeta"),
    ("OK", "Aceptar"),
    ("Cancel", "Cancelar"),
    ("Edit address", "Editar dirección"),
    ("Add tags", "Agregar etiquetas"),
    ("Git clone", "Git: clonar"),
    ("Copy to…", "Copiar a…"),
    ("Move to…", "Mover a…"),
    ("Type at least one tag", "Escribí al menos una etiqueta"),
    ("Type the repository URL", "Escribí la URL del repositorio"),
    ("Preview pane: on", "Panel de vista previa: sí"),
    ("Preview pane: off", "Panel de vista previa: no"),
    ("Sidebar places: list", "Lugares del panel: lista"),
    ("Sidebar places: icons", "Lugares del panel: íconos"),
    ("Clear tags", "Quitar etiquetas"),
    ("Tags", "Etiquetas"),
    ("Select files to share", "Seleccioná archivos para compartir"),
    ("Could not share", "No se pudo compartir"),
    ("Select none", "Quitar selección"),
    ("Invert selection", "Invertir selección"),
    ("Extensions: shown", "Extensiones: visibles"),
    ("Extensions: hidden", "Extensiones: ocultas"),
    ("Fast copy: on", "Copia rápida: activada"),
    ("Fast copy: off", "Copia rápida: desactivada"),
    ("Archives opened from other apps: show inside", "Comprimidos abiertos desde otras apps: ver adentro"),
    ("Archives opened from other apps: extract there", "Comprimidos abiertos desde otras apps: extraer ahí"),
    ("Use Files for archives", "Usar Files para comprimidos"),
    ("Compressed archive", "Archivo comprimido"),
    ("Files and archives", "Archivos y comprimidos"),
    ("Files is in the list of Open with. To make it the default, choose it in Settings > Default apps from a session with Explorer", "Files ya está en «Abrir con». Para que sea la predeterminada, elegila en Configuración > Aplicaciones predeterminadas desde una sesión con Explorer"),
    ("Copying files", "Copiando archivos"),
    ("Show file extensions", "Mostrar extensiones de archivo"),
    ("Compress to zip", "Comprimir a zip"),
    ("Extract here", "Extraer aquí"),
    ("Edit in Notepad", "Editar en Bloc de notas"),
    ("Properties", "Propiedades"),
    ("Terminal as administrator", "Terminal como administrador"),
    ("Open Recycle Bin", "Abrir la Papelera (restaurar elementos)"),
    ("Empty Recycle Bin", "Vaciar la Papelera"),
    ("Recycle Bin", "Papelera de reciclaje"),
    ("Recent", "Recientes"),
    ("This PC", "Este equipo"),
    ("Restore", "Restaurar"),
    ("Restored", "Restaurado"),
    ("Restore all", "Restaurar todo"),
    ("Delete", "Eliminar"),
    ("Empty|bin", "Vaciar"),
    ("Original location", "Ubicación original"),
    ("Deleted", "Eliminado"),
    ("This cannot be undone.", "No se puede deshacer."),
    ("Empty the Recycle Bin?", "¿Vaciar la Papelera?"),
    ("Every item on all drives will be erased", "Se van a borrar todos los elementos de todos los discos"),
    ("Confirm permanent delete", "Confirmar eliminación definitiva"),
    ("Confirm emptying", "Confirmar vaciado"),
    ("Restore the items first", "Primero hay que restaurar los elementos"),
    ("View ▸", "Ver ▸"),
    ("All commands…", "Todos los comandos…"),
    ("Organize ▸", "Organizar ▸"),
    ("Search in this folder and its subfolders", "Buscar en esta carpeta y sus subcarpetas"),
    ("Search results", "Resultados de búsqueda"),
    ("Run command", "Ejecutar comando"),
    ("No matching command", "Ningún comando coincide"),
    ("Choose a folder on the drive the item was deleted from", "Elegí una carpeta en el mismo disco desde el que se eliminó"),
    ("Copy SHA-256", "Copiar SHA-256"),
    ("Folder size", "Tamaño de la carpeta"),
    ("Calculating SHA-256…", "Calculando SHA-256…"),
    ("Calculating folder size…", "Calculando el tamaño de la carpeta…"),
    ("file", "archivo"),
    ("The Windows index did not answer; use the filter with subfolders instead", "El índice de Windows no respondió; usá el filtro con subcarpetas"),
    ("files", "archivos"),
    ("Delete permanently?", "¿Eliminar definitivamente?"),
    ("Layout: details", "Diseño: detalles"),
    ("Layout: list", "Diseño: lista"),
    ("Layout: tiles", "Diseño: mosaicos"),
    ("Layout: grid", "Diseño: cuadrícula"),
    ("Pin to sidebar", "Anclar a la barra lateral"),
    ("Unpin from sidebar", "Quitar de la barra lateral"),
    ("Open in editor", "Abrir en el editor (VS Code)"),
    ("Storage settings", "Configuración de almacenamiento"),
    ("Group: none", "Agrupar: no"),
    ("Group: type", "Agrupar: tipo"),
    ("Group: date", "Agrupar: fecha"),
    ("Group: size", "Agrupar: tamaño"),
    ("Folders", "Carpetas"),
    ("No extension", "Sin extensión"),
    ("Today", "Hoy"),
    ("Yesterday", "Ayer"),
    ("Last 7 days", "Últimos 7 días"),
    ("Last 30 days", "Últimos 30 días"),
    ("Last year", "Último año"),
    ("Older", "Anteriores"),
    ("Empty", "Vacíos"),
    ("Under 1 MB", "Menos de 1 MB"),
    ("1 to 100 MB", "De 1 a 100 MB"),
    ("Over 100 MB", "Más de 100 MB"),
    ("Paste as shortcut", "Pegar como acceso directo"),
    ("Git init", "Git: inicializar repositorio"),
    ("Git fetch", "Git: fetch"),
    ("Git pull", "Git: pull"),
    ("Git push", "Git: push"),
    ("Archive failed", "Falló el archivo comprimido"),
    ("Archive already exists", "El archivo comprimido ya existe"),
    ("Could not run", "No se pudo ejecutar"),
    ("item", "elemento"),
    ("items", "elementos"),
    ("selected|one", "seleccionado"),
    ("selected", "seleccionados"),
    ("of", "de"),
    ("cut", "cortados"),
    ("copied", "copiados"),
    ("Loading folder…", "Cargando carpeta…"),
    ("Copying dropped items…", "Copiando los elementos soltados…"),
    ("Redone", "Rehecho"),
    ("Undone", "Deshecho"),
    ("Undo canceled", "Deshacer cancelado"),
    ("Nothing to undo", "No hay nada que deshacer"),
    ("Nothing to redo", "No hay nada que rehacer"),
    ("Pasting…", "Pegando…"),
    ("Undoing…", "Deshaciendo…"),
    ("Redoing…", "Rehaciendo…"),
    ("Deleting to Recycle Bin…", "Enviando a la Papelera…"),
    ("Enter a destination folder path", "Ingrese la ruta de la carpeta de destino"),
    ("Moving selected items…", "Moviendo los elementos seleccionados…"),
    ("Copying selected items…", "Copiando los elementos seleccionados…"),
    ("Move completed", "Movimiento completado"),
    ("Copy completed", "Copia completada"),
    ("Operation canceled; some items may have transferred", "Operación cancelada; es posible que algunos elementos ya se hayan transferido"),
    ("Select one item to rename", "Seleccione un elemento para renombrar"),
    ("Enter a single item name", "Ingrese un único nombre de elemento"),
    ("Cannot rename this item", "No se puede renombrar este elemento"),
    ("Renaming…", "Renombrando…"),
    ("Enter a single folder name", "Ingrese un único nombre de carpeta"),
    ("Creating folder…", "Creando carpeta…"),
    ("Winarchy theme file is missing", "Falta el archivo de tema de Winarchy"),
    ("Clipboard failed", "Falló el portapapeles"),
    ("Undo failed", "Falló deshacer"),
    ("New window failed", "Falló abrir la ventana nueva"),
    ("Delete failed", "Falló el borrado"),
    ("File operation failed", "Falló la operación de archivos"),
    ("Rename failed", "Falló renombrar"),
    ("Theme watch failed", "Falló la vigilancia del tema"),
    ("Winarchy theme could not be loaded", "No se pudo cargar el tema de Winarchy"),
    ("Keyboard shortcuts unavailable", "Atajos de teclado no disponibles"),
    ("Opened in a new window", "Abierto en una ventana nueva"),
    ("Path", "Ruta"),
    ("Created", "Creado"),
    ("Attributes", "Atributos"),
    ("None", "Ninguno"),
    ("Read-only", "Solo lectura"),
    ("Hidden", "Oculto"),
    ("System", "Sistema"),
    ("Archive", "Archivar"),
    ("No longer there", "Ya no está"),
    ("The Recycle Bin does not take this kind of path", "La Papelera no admite este tipo de ruta"),
    ("Windows could not complete the operation", "Windows no pudo completar la operación"),
    ("Select at least one item", "Seleccioná al menos un elemento"),
    ("The destination folder cannot be opened", "No se puede abrir la carpeta de destino"),
    ("Not in the Recycle Bin", "No está en la Papelera"),
    ("The clipboard is busy", "El portapapeles está ocupado"),
    ("Drag failed", "No se pudo arrastrar"),
    ("Settings could not be saved", "No se pudieron guardar los ajustes"),
    ("Open", "Abrir"),
    ("Undo", "Deshacer"),
    ("Extract into folder", "Extraer en una carpeta"),
    ("Extract to…", "Extraer en…"),
    ("Test archive", "Probar el archivo"),
    ("Compress…", "Comprimir…"),
    ("Forget saved passwords", "Olvidar claves guardadas"),
    ("Archive work is still running.", "Todavía hay trabajo con archivos comprimidos."),
    ("Cancel and close", "Cancelar y cerrar"),
    ("Canceled", "Cancelado"),
    ("Cannot be done with this archive", "No se puede con este archivo"),
    ("Close Files?", "¿Cerrar Files?"),
    ("Close", "Cerrar"),
    ("Compress", "Comprimir"),
    ("Compressing", "Comprimiendo"),
    ("Continue", "Continuar"),
    ("Counting…", "Contando…"),
    ("Decide one by one", "Elegir uno por uno"),
    ("Automatic names", "Nombres automáticos"),
    ("Language of the names", "Idioma de los nombres"),
    ("Compressed file", "Archivo comprimido"),
    ("With password", "Con clave"),
    ("not shown: links or unusable names", "sin mostrar: enlaces o nombres que Windows no admite"),
    ("Open as archive", "Abrir como comprimido"),
    ("Opening", "Abriendo"),
    ("Copied:", "Copiado:"),
    ("There is nothing in here", "Acá no hay nada"),
    ("That cannot be done inside an archive; extract it first", "Eso no se puede hacer dentro de un comprimido; extraelo primero"),
    ("The changed copy stays in:", "La copia modificada queda en:"),
    ("Several items here have that name: open the folder of the one you want", "Hay varios elementos con ese nombre: abrí la carpeta del que querés"),
    ("That cannot be dragged straight out of the archive: use Copy and paste it there", "Eso no se puede arrastrar directo desde el comprimido: usá Copiar y pegalo ahí"),
    ("A program usually needs the files that came with it.", "Un programa suele necesitar los archivos que vienen con él."),
    ("Open a program from the archive", "Abrir un programa del comprimido"),
    ("Only this file", "Solo este archivo"),
    ("Extract all and open", "Extraer todo y abrir"),
    ("Extract anyway", "Extraer igual"),
    ("Extract to", "Extraer en"),
    ("Extract what can be read", "Extraer lo que se pueda"),
    ("Extract", "Extraer"),
    ("Extracted", "Extraído:"),
    ("Extracting", "Extrayendo"),
    ("Finish in the background", "Terminar en segundo plano"),
    ("Format", "Formato"),
    ("Go back", "Volver"),
    ("Hide the file names too", "Ocultar también los nombres"),
    ("In a folder of its own", "En una carpeta propia"),
    ("It expands far more than usual; extract only if you trust it.", "Ocupa muchísimo más de lo normal; extraelo solo si confiás en su origen."),
    ("Keep both", "Conservar ambos"),
    ("Level", "Nivel"),
    ("Fast", "Rápido"),
    ("Normal", "Normal"),
    ("Maximum", "Máximo"),
    ("Store without compressing", "Guardar sin comprimir"),
    ("More options", "Más opciones"),
    ("Names already taken", "Nombres repetidos"),
    ("One archive per item", "Un archivo por elemento"),
    ("Open the folder when done", "Abrir la carpeta al terminar"),
    ("Password (optional)", "Clave (opcional)"),
    ("Password needed", "Hace falta la clave"),
    ("Password", "Clave"),
    ("Paused", "En pausa"),
    ("Pause", "Pausar"),
    ("Resume", "Reanudar"),
    ("Start now", "Empezar ya"),
    ("Show details", "Ver detalle"),
    ("Remember it on this PC", "Recordar en esta PC"),
    ("Repeat the password", "Repetí la clave"),
    ("Replace", "Reemplazar"),
    ("Skip", "Omitir"),
    ("Saved passwords forgotten", "Claves guardadas olvidadas"),
    ("The saved passwords were not deleted", "Las claves guardadas no se borraron"),
    ("Send the archive to the Recycle Bin if nothing fails", "Enviar el archivo a la Papelera si nada falla"),
    ("Send the originals to the Recycle Bin once checked", "Enviar los originales a la Papelera tras verificar"),
    ("Show the password", "Mostrar la clave"),
    ("Testing", "Probando"),
    ("That destination cannot be used", "Ese destino no sirve"),
    ("That name cannot be used", "Ese nombre no sirve"),
    ("The archive is damaged", "El archivo está dañado"),
    ("In one file", "En un solo archivo"),
    ("Split in parts", "Dividir en partes"),
    ("4 GB (FAT32)", "4 GB (FAT32)"),
    ("a part is missing", "falta una parte"),
    ("this zip is split in .z01 parts, which only WinRAR and 7-Zip join", "este zip está dividido en partes .z01, que solo unen WinRAR y 7-Zip"),
    ("this file is not a known archive", "no es un comprimido conocido"),
    ("it expands far more than usual", "se expande mucho más de lo normal"),
    ("the archive ends early", "termina antes de tiempo"),
    ("an entry is shorter than declared", "una entrada es más corta de lo que dice"),
    ("too many entries to list", "tiene demasiadas entradas para mostrarlas"),
    ("the reader of this archive stopped", "el lector de este formato se detuvo"),
    ("The password was not saved", "La clave no se guardó"),
    ("The passwords differ", "Las claves no coinciden"),
    ("The test found errors", "La prueba encontró errores"),
    ("There is not enough space on the disk", "No hay espacio suficiente en el disco"),
    ("This disk (FAT32) does not take files over 4 GB", "Este disco (FAT32) no acepta archivos de más de 4 GB"),
    ("Very large contents", "Contenido muy grande"),
    ("An archive cannot go inside itself", "Un comprimido no puede ir adentro de sí mismo"),
    ("Change the archive?", "¿Cambiar el comprimido?"),
    ("It can take a while.", "Puede tardar un rato."),
    ("It was opened from", "Se abrió desde"),
    ("Add to the one that is already there", "Agregar al que ya está"),
    ("Not now", "Ahora no"),
    ("Save a copy apart", "Guardar una copia aparte"),
    ("Saved:", "Guardado:"),
    ("That archive is no longer there.", "Ese comprimido ya no está."),
    ("The copy was not saved", "No se guardó la copia"),
    ("The file was changed", "El archivo cambió"),
    ("This archive can only be read", "Este comprimido solo se puede leer"),
    ("Update in the archive", "Actualizar en el comprimido"),
    ("Updated", "Actualizado"),
    ("Nothing changed", "No cambió nada"),
    ("Updating", "Actualizando"),
    ("being added:", "el que agregás:"),
    ("this means packing again", "esto vuelve a comprimir"),
    ("that name is already in the archive", "ese nombre ya está en el comprimido"),
    ("Windows does not accept that name", "Windows no acepta ese nombre"),
    ("another program changed the archive meanwhile", "otro programa cambió el comprimido mientras tanto"),
    ("the archive is read-only or another program is using it", "el comprimido es de solo lectura o lo está usando otro programa"),
    ("it is no longer in the archive", "ya no está en el comprimido"),
    ("it is split in parts", "está dividido en partes"),
    ("it has several files with the same name", "tiene varios archivos con el mismo nombre"),
    ("it is a program", "es un programa"),
    ("something else comes before it in the file", "el archivo tiene otra cosa antes"),
    ("only zip and 7z can be changed", "solo se pueden cambiar los zip y los 7z"),
    ("Windows keeps it encrypted", "Windows lo tiene cifrado"),
    ("an archive inside another can only be read", "un comprimido adentro de otro solo se puede leer"),
    ("Waiting for another window", "Esperando a otra ventana"),
    ("What was left out", "Lo que quedó afuera"),
    ("Windows Explorer cannot open a zip with this password; Files, 7-Zip and WinRAR can", "El Explorador de Windows no abre un zip con esta clave; Files, 7-Zip y WinRAR sí"),
    ("Wrong password", "Clave incorrecta"),
    ("changed since, left in place", "cambiaron desde entonces y quedaron donde estaban"),
    ("checked, no errors", "verificados sin errores"),
    ("could not be read", "no se pudo leer"),
    ("in the archive:", "en el comprimido:"),
    ("incomplete", "incompleto"),
    ("kept", "se conserva"),
    ("links are not extracted", "los enlaces no se extraen"),
    ("links are not followed", "los enlaces no se siguen"),
    ("more", "más"),
    ("name is already taken in that folder", "nombre ya existe en esa carpeta"),
    ("names are already taken in that folder", "nombres ya existen en esa carpeta"),
    ("not a file or a folder", "no es un archivo ni una carpeta"),
    ("points outside the folder", "apunta fuera de la carpeta"),
    ("replaced", "reemplazados"),
    ("the originals stay, the archive could not be confirmed", "los originales quedan, no se pudo confirmar el archivo"),
    ("the originals stay where they were", "los originales quedan donde estaban"),
    ("there now:", "hay ahora:"),
    ("waiting", "en espera"),
    ("skipped", "omitidos"),
    ("with problems", "con problemas"),
    ("sent to the Recycle Bin", "a la Papelera"),
];

static CHOICE: AtomicU8 = AtomicU8::new(0);

pub fn choices() -> [&'static str; 3] {
    ["auto", "es", "en"]
}

pub fn set_choice(name: &str) {
    let index = choices().iter().position(|choice| *choice == name).unwrap_or(0);
    CHOICE.store(index as u8, Ordering::Relaxed);
}

pub fn choice() -> &'static str {
    choices()[CHOICE.load(Ordering::Relaxed) as usize]
}

// The environment variable wins so scripts and tests stay deterministic.
fn spanish() -> bool {
    match std::env::var("WINARCHY_FILES_LANG") {
        Ok(lang) => lang.to_lowercase().starts_with("es"),
        Err(_) => match choice() {
            "es" => true,
            "en" => false,
            _ => *AUTO.get_or_init(|| {
                let env = std::env::var("WINARCHY_LANG").ok();
                let saved = crate::theme::Theme::stack_root().and_then(|root| std::fs::read_to_string(root.join("state/lang")).ok());
                auto_is_spanish(env.as_deref(), saved.as_deref(), unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() })
            }),
        },
    }
}

// "auto" follows the stack: `WINARCHY_LANG`, then `winarchy lang`, then the display language. Read once per run.
static AUTO: std::sync::OnceLock<bool> = std::sync::OnceLock::new();

fn auto_is_spanish(env: Option<&str>, saved: Option<&str>, langid: u16) -> bool {
    match env.filter(|lang| !lang.is_empty()).or(saved.map(str::trim).filter(|lang| matches!(*lang, "es" | "en"))) {
        Some(lang) => lang.to_lowercase().starts_with("es"),
        None => is_spanish(langid),
    }
}

// Display language, not the regional format; 0x0A is Spanish in the low 10 bits of a LANGID.
fn is_spanish(langid: u16) -> bool {
    langid & 0x3ff == 0x0a
}

// Unknown text falls back to the English original, so a missing entry is never blank.
// A `|suffix` only tells apart keys that read the same in English ("selected|one").
pub fn tr_dynamic(english: &str) -> String {
    let plain = english.split('|').next().unwrap_or(english);
    if !spanish() {
        return plain.to_owned();
    }
    ES.iter().find(|(key, _)| *key == english).map_or(plain, |(_, text)| text).to_owned()
}

pub fn tr(english: &'static str) -> &'static str {
    let plain = english.split('|').next().unwrap_or(english);
    if !spanish() {
        return plain;
    }
    ES.iter()
        .find(|(key, _)| *key == english)
        .map_or(plain, |(_, text)| text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_has_unique_non_empty_keys() {
        let mut keys: Vec<_> = ES.iter().map(|(key, text)| {
            assert!(!key.is_empty() && !text.is_empty());
            *key
        }).collect();
        keys.sort_unstable();
        let total = keys.len();
        keys.dedup();
        assert_eq!(keys.len(), total);
    }

    #[test]
    fn display_language_is_spanish_for_any_spanish_region() {
        assert!(is_spanish(0x2c0a) && is_spanish(0x0c0a));
        assert!(!is_spanish(0x0409));
    }

    #[test]
    fn auto_follows_the_variable_then_the_stack_then_windows() {
        assert!(!auto_is_spanish(Some("en"), Some("es"), 0x0c0a));
        assert!(auto_is_spanish(None, Some("es\r\n"), 0x0409));
        assert!(!auto_is_spanish(None, Some("auto"), 0x0409));
        assert!(auto_is_spanish(Some(""), None, 0x0c0a));
    }

    #[test]
    fn every_text_on_screen_has_its_spanish() {
        let sources = [include_str!("main.rs"), include_str!("shell.rs"), include_str!("directory.rs"), include_str!("clipboard.rs"), include_str!("group.rs"), include_str!("archive_view.rs"), include_str!("jobs.rs"), include_str!("edit.rs"), include_str!("media.rs")];
        let mut missing: Vec<_> = sources.iter()
            .flat_map(|source| source.match_indices("tr(\"").chain(source.match_indices("command(\"")).chain(source.match_indices("button(\"")).map(|(at, mark)| &source[at + mark.len()..]))
            .filter_map(|rest| rest.split('"').next())
            .filter(|key| !ES.iter().any(|(known, _)| known == key))
            .collect();
        let engine = include_str!("../../archive/src/edit.rs");
        let reasons = engine.split("fn read_only").nth(1).and_then(|rest| rest.split("\n    }").next()).unwrap();
        missing.extend(reasons.split("Some(\"").skip(1).filter_map(|rest| rest.split('"').next()).filter(|key| !ES.iter().any(|(known, _)| known == key)));
        missing.dedup();
        assert!(missing.is_empty(), "{missing:?}");
    }

    #[test]
    fn unknown_text_stays_english() {
        assert_eq!(tr("Not in the table"), "Not in the table");
    }
}
