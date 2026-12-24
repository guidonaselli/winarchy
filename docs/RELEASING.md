# Releasing Winarchy

Winarchy actualiza a sus usuarios vía `winarchy update --self`, que hace
`git fetch` + `git merge --ff-only FETCH_HEAD` en la rama `release` + migración idempotente. Para que eso funcione, cada
release tiene que dejar la rama `release` apuntando al tag estable y la `ModuleVersion` en
sync con el tag.

## Fuente de la versión

- **`ModuleVersion`** en `module/Winarchy/Winarchy.psd1` es la verdad de "qué versión está
  instalada" (la lee `Get-WinarchyVersion` y el chequeo de updates).
- El **tag git `vX.Y.Z`** y la **GitHub Release** definen "qué es la última versión".
- Los tres deben coincidir en cada release: `ModuleVersion = X.Y.Z`, tag `vX.Y.Z`,
  Release `vX.Y.Z`.

## Pasos para publicar una versión

El orden importa: `install.ps1`, `boot.ps1` y los comandos de cada componente bajan
`releases/download/vX.Y.Z/<exe>` (X.Y.Z = `ModuleVersion`), así que los assets tienen que
estar publicados antes de probar la instalación y antes de mover `release`.

1. **Binarios**: bajar los artefactos `winarchy-shell`, `winarchy-assistant`, `winarchy-uwphost`,
   `winarchy-files`, `winarchy-index` y `winarchy-cli` (`winarchy.exe`) de una corrida verde del CI. Cada release adjunta los seis, cambien o no.
   Los builds no son reproducibles: se suben exactamente los archivos cuyo hash se fijó, y sus
   fuentes no pueden haber cambiado entre esa corrida y el commit que se taggea.
2. **Bump** de `ModuleVersion` en `Winarchy.psd1` (semver: MAJOR.MINOR.PATCH) y
   `Get-FileHash -Algorithm SHA256` de cada binario en `[shell]`, `[assistant]`, `[uwphost]`,
   `[files]`, `[index]` y `[cli]` de `versions.lock.toml`. Commit en `main`.
3. **Checks en verde**: `.\tests\Invoke-WinarchyChecks.ps1` (parseo + Pester + clippy y tests de cada crate). Es lo mismo
   que corre CI; una release no sale con el gate en rojo.
4. **Tag**: `git tag -a vX.Y.Z -m "winarchy vX.Y.Z"` y `git push origin vX.Y.Z`.
5. **Pre-release** con los seis assets: `gh release create vX.Y.Z --prerelease
   --notes-file <notas> <los seis .exe>`. Los assets ya son públicos y `releases/latest`
   (la API del chequeo de updates) la ignora.
6. **Windows Sandbox** (feature `Containers-DisposableClientVM`) si la release toca
   `install.ps1`, `boot.ps1` o `versions.lock.toml`:
   `.\tests\sandbox\Start-WinarchySandbox.ps1 -Scenario install`, `-Scenario boot` y
   `-Scenario selfupdate`. Cada uno tarda unos minutos y termina en `PASS`; los resultados quedan en
   `%TEMP%\winarchy-sandbox\`.
7. **Fast-forward de `release`** al tag (es lo que traccionan los usuarios):
   ```bash
   git checkout release
   git merge --ff-only vX.Y.Z
   git push origin release
   git checkout main
   ```
   Si `release` no se puede fast-forwardear (divergió), es un error de proceso: `release`
   solo debe avanzar linealmente sobre tags estables.
8. **Promover**: `gh release edit vX.Y.Z --prerelease=false --latest`. Va después de mover `release`: si no, el chequeo de updates anuncia una
   versión que `update --self` todavía no trae.
9. **Verificar lo publicado**: `-Scenario published` corre el one-liner real contra GitHub.

`winarchy assistant on`, `winarchy uwphost on`, `winarchy index on` y `winarchy files` bajan su binario del Release
y lo verifican contra el hash. El de Files deja el anterior como `winarchy-files.exe.prev`;
`winarchy files --rollback` los intercambia. `winarchy.exe` lo baja `install.ps1` a `bin\`; si falta o no coincide, atiende `winarchy.cmd`.

## Notas

- El install oficial clona y trackea la rama `release` (no `main`), así los usuarios
  reciben solo versiones estampadas.
- El self-update corre `install.ps1 -SkipPackages` (sin `-Activate`) como migración: regenera
  configs desde templates y reaplica toggles sin cambiar el modo de operación vigente.
- Rollback de una release mala: el usuario hace `git checkout <tag-anterior>` + `install.ps1`.
