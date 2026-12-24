// winarchy.exe contra el CliServer.cs real, con un módulo de mentira.
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const MODULE: &str = r#"
$script:State = 'fresh'
function Invoke-Winarchy { Write-Host 'warm up' }
function Invoke-WinarchyCommand {
    param([Parameter(ValueFromRemainingArguments)][string[]]$Arguments)
    switch ($Arguments[1]) {
        'state' { Write-Host "$script:State|$script:Extra|$env:PROBE|$env:LEFT|$($PWD.ProviderPath)|$([Environment]::CurrentDirectory)"; $script:State = 'used'; $script:Extra = 1; $env:LEFT = 'x' }
        'echo' { Write-Host "$($Arguments.Count) $($Arguments -join '/')" -ForegroundColor Green }
        'long' { 1..2000 | ForEach-Object { Write-Host "line $_" } }
        'exit' { exit 3 }
        'throw' { throw 'boom' }
        'slow' { Set-Content "$env:PROBE\started" 1; Start-Sleep 3; Set-Content "$env:PROBE\done" 1; Write-Host 'slow end' }
        'die' { [Environment]::Exit(1) }
        'version' { Write-Host 'one' }
    }
}
Export-ModuleMember -Function *
"#;

struct Server {
    root: PathBuf,
    pipe: String,
    process: Child,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

// None como administrador (así corre el CI): ahí ni el cliente ni el servidor usan la tubería
fn start(name: &str) -> Option<Server> {
    if Command::new("fltmc").stdout(Stdio::null()).stderr(Stdio::null()).status().unwrap().success() {
        eprintln!("skipped: elevated");
        return None;
    }
    let pipe = format!("winarchy-cli-test-{}-{name}", std::process::id());
    let root = std::env::temp_dir().join(&pipe);
    let module = root.join(r"module\Winarchy");
    std::fs::create_dir_all(&module).unwrap();
    std::fs::create_dir_all(root.join("bin")).unwrap();
    std::fs::copy(env!("CARGO_BIN_EXE_winarchy"), root.join(r"bin\winarchy.exe")).unwrap();
    std::fs::write(root.join(r"bin\winarchy.ps1"), "Write-Host \"classic $args\"; exit 7").unwrap();
    std::fs::write(module.join("Winarchy.psm1"), MODULE).unwrap();
    std::fs::write(module.join("Winarchy.psd1"), "@{ RootModule = 'Winarchy.psm1'; ModuleVersion = '1.0'; FunctionsToExport = '*' }").unwrap();
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join(r"..\module\Winarchy\Private\CliServer.cs");
    let script = format!(
        "Add-Type -Path '{}'; [Winarchy.CliServer]::Run('{}', '{}', '{pipe}')",
        source.display(),
        root.display(),
        root.join("log.txt").display()
    );
    let process = Command::new("pwsh").args(["-NoProfile", "-Command", &script]).creation_flags(0x0800_0000).spawn().unwrap();
    let server = Server { root, pipe, process };
    server.until("the server to listen", || {
        std::fs::read_dir(r"\\.\pipe\").unwrap().flatten().any(|e| e.file_name().to_string_lossy() == server.pipe)
    });
    Some(server)
}

impl Server {
    fn until(&self, what: &str, ready: impl Fn() -> bool) {
        let start = Instant::now();
        while !ready() {
            assert!(start.elapsed() < Duration::from_secs(30), "waited too long for {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(self.root.join(r"bin\winarchy.exe"));
        c.args(args).env("WINARCHY_TEST_PIPE", &self.pipe).env("PROBE", &self.root).stdout(Stdio::piped()).stderr(Stdio::piped());
        c
    }

    fn run(&self, args: &[&str]) -> (i32, String) {
        said(self.command(args))
    }
}

fn said(mut command: Command) -> (i32, String) {
    let out = command.output().unwrap();
    (out.status.code().unwrap(), String::from_utf8_lossy(&out.stdout).trim_end().into())
}

#[test]
fn commands_do_not_see_what_the_previous_one_left() {
    let Some(s) = start("state") else { return };
    let probe = s.root.display().to_string();
    for _ in 0..2 {
        let mut c = s.command(&["lang", "state"]);
        c.current_dir(r"C:\Windows");
        assert_eq!(said(c), (0, format!(r"fresh||{probe}||C:\Windows|C:\Windows")));
    }
    assert_eq!(s.run(&["lang", "echo", "two words", ""]), (0, "4 lang/echo/two words/".into()));
    assert_eq!(s.run(&["lang", "exit"]).0, 3);
    assert_eq!(s.run(&["lang", "throw"]).0, 1);
    assert_eq!(s.run(&["lang", "echo"]), (0, "2 lang/echo".into()));
}

#[test]
fn what_the_server_cannot_take_runs_the_usual_way() {
    let Some(s) = start("fallback") else { return };
    assert_eq!(s.run(&["update", "--self"]), (7, "classic update --self".into()));
    assert_eq!(s.run(&["lang", "echo", "--pause"]), (7, "classic lang echo --pause".into()));

    let slow = s.command(&["lang", "slow"]).spawn().unwrap();
    s.until("the slow command", || s.root.join("started").exists());
    assert_eq!(s.run(&["lang", "echo"]), (7, "classic lang echo".into()));
    let slow = slow.wait_with_output().unwrap();
    assert_eq!((slow.status.code(), String::from_utf8_lossy(&slow.stdout).trim_end()), (Some(0), "slow end"));

    let module = s.root.join(r"module\Winarchy\Winarchy.psm1");
    // que termine de mirar las fechas después del comando anterior
    std::thread::sleep(Duration::from_millis(300));
    std::fs::write(&module, MODULE.replace("'one'", "'two!'")).unwrap();
    assert_eq!(s.run(&["lang", "version"]), (7, "classic lang version".into()));
    s.until("the new module", || s.run(&["lang", "version"]) == (0, "two!".into()));

    std::fs::write(&module, "this does { not parse").unwrap();
    assert_eq!(s.run(&["lang", "version"]).0, 7);
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(s.run(&["lang", "version"]).0, 7);
    std::fs::write(&module, MODULE).unwrap();
    s.until("the repaired module", || s.run(&["lang", "version"]) == (0, "one".into()));
}

#[test]
fn a_slow_reader_gets_everything_and_a_held_lock_refuses() {
    let Some(s) = start("reader") else { return };
    let slow = s.command(&["lang", "long"]).spawn().unwrap();
    std::thread::sleep(Duration::from_millis(3500));
    let out = slow.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&out.stdout).lines().last(), Some("line 2000"));

    let hold = format!("$m = [Threading.Mutex]::new($false, '{}'); $null = $m.WaitOne(); 'held'; $null = [Console]::In.ReadLine(); $m.ReleaseMutex()", s.pipe);
    let mut holder = Command::new("pwsh").args(["-NoProfile", "-Command", &hold]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    std::io::Read::read_exact(holder.stdout.as_mut().unwrap(), &mut [0; 4]).unwrap();
    assert_eq!(s.run(&["lang", "echo"]), (7, "classic lang echo".into()));
    drop(holder.stdin.take());
    holder.wait().unwrap();
    assert_eq!(s.run(&["lang", "echo"]), (0, "2 lang/echo".into()));
}

#[test]
fn a_closed_client_stops_its_command_and_a_dead_server_does_not_repeat_it() {
    let Some(s) = start("cut") else { return };
    let mut slow = s.command(&["lang", "slow"]).spawn().unwrap();
    s.until("the slow command", || s.root.join("started").exists());
    slow.kill().unwrap();
    slow.wait().unwrap();
    s.until("the server to be free", || s.run(&["lang", "echo"]).0 == 0);
    std::thread::sleep(Duration::from_secs(3));
    assert!(!s.root.join("done").exists());

    let (code, out) = s.run(&["lang", "die"]);
    assert_eq!((code, out.as_str()), (1, ""));
    assert_eq!(s.run(&["lang", "echo"]), (7, "classic lang echo".into()));
}
