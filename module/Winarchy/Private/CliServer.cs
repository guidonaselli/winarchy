// Atiende los comandos cortos de la CLI en un pwsh que ya tiene el módulo cargado; el cliente es cli/src/main.rs.
using System;
using System.Collections;
using System.Collections.Generic;
using System.Collections.ObjectModel;
using System.Diagnostics;
using System.Globalization;
using System.IO;
using System.IO.Pipes;
using System.Linq;
using System.Management.Automation;
using System.Management.Automation.Host;
using System.Management.Automation.Runspaces;
using System.Runtime.InteropServices;
using System.Security;
using System.Security.AccessControl;
using System.Security.Principal;
using System.Text;
using System.Text.RegularExpressions;
using System.Threading;
using System.Threading.Tasks;

namespace Winarchy
{
    public sealed class CliServer
    {
        // sube junto con PROTOCOL de cli/src/main.rs
        const byte Protocol = 1;
        const byte Refused = 0, Output = 1, Accepted = 2, Exit = 3;
        const int RequestLimit = 4 << 20;

        // null: todos sus subcomandos. Lo que no está acá reinicia componentes, instala, pide permisos o usa la red, y corre en un proceso propio.
        static readonly Dictionary<string, string[]> Served = new Dictionary<string, string[]>
        {
            [""] = null, ["help"] = null, ["-?"] = null, ["--help"] = null,
            ["theme"] = new[] { "", "set", "next", "list", "gallery" },
            ["background"] = new[] { "", "list", "gallery", "set", "next" },
            ["accent"] = null, ["mode"] = null, ["layout"] = null, ["window"] = null, ["taskbar"] = null, ["lang"] = null, ["style"] = null,
            ["agent"] = null, ["screenshot"] = null, ["menu"] = null, ["wezterm"] = null, ["doctor"] = null, ["logs"] = null,
            ["bar"] = new[] { "", "position", "transparent", "dock", "cluster", "island" },
            ["game-mode"] = null,
            ["rules"] = new[] { "", "add", "remove", "explain", "collisions" },
            ["webapp"] = new[] { "", "list" },
            ["index"] = new[] { "", "status" },
        };

        // pwsh las arma al arrancar: con las del cliente no encontraría sus propios módulos
        static readonly string[] OwnVariables = { "PSModulePath", "PSExecutionPolicyPreference" };

        readonly string root, moduleDir, log;
        readonly CliHost host = new CliHost();
        Runspace runspace;
        long loadedStamp;

        CliServer(string root, string log)
        {
            this.root = root;
            this.log = log;
            moduleDir = Path.Combine(root, "module", "Winarchy");
        }

        public static string PipeName { get { return "winarchy-cli-" + Process.GetCurrentProcess().SessionId; } }

        public static bool Serves(string[] args)
        {
            if (args.Contains("--pause") || args.Contains("--delay")) return false;
            var words = args.Where(a => a != "--notify").Select(a => a.ToLowerInvariant()).ToArray();
            string[] subcommands;
            if (!Served.TryGetValue(words.Length > 0 ? words[0] : "", out subcommands)) return false;
            return subcommands == null || subcommands.Contains(words.Length > 1 ? words[1] : "");
        }

        [StructLayout(LayoutKind.Sequential)]
        struct Throttling { public uint Version, ControlMask, StateMask; }

        [DllImport("kernel32.dll")]
        static extern bool SetProcessInformation(IntPtr process, int kind, ref Throttling state, int size);

        // Windows corre un proceso sin ventana a velocidad de ahorro: los comandos tardan cerca de un 20 % más
        static void FullSpeed()
        {
            const int PowerThrottling = 4;
            const uint ExecutionSpeed = 1;
            var state = new Throttling { Version = 1, ControlMask = ExecutionSpeed };
            using (var me = Process.GetCurrentProcess()) SetProcessInformation(me.Handle, PowerThrottling, ref state, Marshal.SizeOf(state));
        }

        public static void Run(string root, string log, string pipeName)
        {
            FullSpeed();
            var server = new CliServer(root, log);
            // elevado, cualquier programa del usuario le haría correr comandos como administrador
            if (new WindowsPrincipal(WindowsIdentity.GetCurrent()).IsInRole(WindowsBuiltInRole.Administrator)) { server.Log("not served: elevated"); return; }
            // Stop-WinarchyWindowSlots lo pide antes de matar este proceso, para no cortar un comando por la mitad
            using (var busy = new Mutex(false, pipeName))
                while (true)
                {
                    try { server.Listen(pipeName, busy); }
                    catch (Exception e) { server.Log(e.Message); }
                    Thread.Sleep(5000);
                }
        }

        void Listen(string pipeName, Mutex busy)
        {
            Refresh();
            // una sola instancia permanente: mientras corre un comando los demás clientes la ven ocupada y usan el camino de siempre
            using (var pipe = NamedPipeServerStreamAcl.Create(pipeName, PipeDirection.InOut, 1, PipeTransmissionMode.Byte, PipeOptions.Asynchronous, 65536, 65536, OnlyThisUser()))
                while (true)
                {
                    pipe.WaitForConnection();
                    try { Answer(pipe, busy); }
                    catch (Exception e) { Log(e.Message); }
                    pipe.Disconnect();
                    Refresh();
                }
        }

        // un pedido trae su propio PATH: aceptarlo por red sería ejecutar código a distancia
        static PipeSecurity OnlyThisUser()
        {
            var user = WindowsIdentity.GetCurrent().User;
            var security = new PipeSecurity();
            security.SetOwner(user);
            security.AddAccessRule(new PipeAccessRule(new SecurityIdentifier(WellKnownSidType.NetworkSid, null), PipeAccessRights.FullControl, AccessControlType.Deny));
            security.AddAccessRule(new PipeAccessRule(user, PipeAccessRights.FullControl, AccessControlType.Allow));
            return security;
        }

        void Refresh()
        {
            if (Stamp() != loadedStamp || runspace == null || runspace.RunspaceStateInfo.State != RunspaceState.Opened) Load();
        }

        static bool Take(Mutex busy)
        {
            try { return busy.WaitOne(0); }
            catch (AbandonedMutexException) { return true; }
        }

        void Log(string message)
        {
            try { File.AppendAllText(log, DateTime.Now.ToString("yyyy-MM-dd HH:mm:ss", CultureInfo.InvariantCulture) + " cli: " + message + Environment.NewLine); }
            catch (IOException) { }
        }

        long Stamp()
        {
            long stamp = 17;
            foreach (var file in new DirectoryInfo(moduleDir).EnumerateFiles("*", SearchOption.AllDirectories))
                stamp = unchecked(stamp * 31 + file.LastWriteTimeUtc.Ticks + file.Length);
            return stamp;
        }

        void Load()
        {
            // antes de importar: si algo cambia en el medio, el próximo pedido lo vuelve a cargar
            loadedStamp = Stamp();
            if (runspace != null) runspace.Dispose();
            runspace = null;
            var environment = Snapshot();
            var state = InitialSessionState.CreateDefault2();
            state.ExecutionPolicy = Microsoft.PowerShell.ExecutionPolicy.Bypass;
            var fresh = RunspaceFactory.CreateRunspace(host, state);
            try
            {
                fresh.Open();
                using (var shell = PowerShell.Create())
                {
                    shell.Runspace = fresh;
                    // el theme list de prueba deja compilado lo que usa casi todo comando
                    shell.AddScript(@"param($module)
$ErrorActionPreference = 'Stop'
$PSStyle.OutputRendering = 'Ansi'
$winarchyModule = Import-Module $module -PassThru
$winarchyFresh = & $winarchyModule { $all = @{}; Get-Variable -Scope Script | ForEach-Object { $all[$_.Name] = $_.Value }; $all }
Invoke-Winarchy theme list
$ErrorActionPreference = 'Continue'").AddArgument(Path.Combine(moduleDir, "Winarchy.psd1")).Invoke();
                }
                runspace = fresh;
                Reset();
                Log("ready");
            }
            catch (Exception e)
            {
                runspace = null;
                fresh.Dispose();
                Log("module not loaded: " + e.Message);
            }
            Restore(environment);
        }

        // cada comando arranca con las variables del módulo como recién importado
        void Reset()
        {
            using (var shell = PowerShell.Create())
            {
                shell.Runspace = runspace;
                shell.AddScript(@"$Error.Clear(); $global:LASTEXITCODE = 0
& $winarchyModule {
    param($fresh)
    foreach ($variable in Get-Variable -Scope Script) {
        if (-not $fresh.ContainsKey($variable.Name)) { Remove-Variable $variable.Name -Scope Script -Force -ErrorAction Ignore }
        elseif (-not [object]::ReferenceEquals($variable.Value, $fresh[$variable.Name])) { Set-Variable $variable.Name $fresh[$variable.Name] -Scope Script -ErrorAction Ignore }
    }
} $winarchyFresh").Invoke();
            }
        }

        void Answer(NamedPipeServerStream pipe, Mutex busy)
        {
            string cwd;
            string[] args;
            var variables = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
            bool usable, color;
            int width;
            Encoding encoding;
            using (var limit = new CancellationTokenSource(2000))
            using (var request = new BinaryReader(new MemoryStream(Read(pipe, BitConverter.ToInt32(Read(pipe, 4, limit.Token), 0), limit.Token))))
            {
                Func<string> text = () => Encoding.UTF8.GetString(request.ReadBytes(request.ReadInt32()));
                if (request.ReadByte() != Protocol) { Refuse(pipe); return; }
                color = request.ReadByte() == 1;
                width = request.ReadInt32();
                int codePage = request.ReadInt32();
                encoding = CodePagesEncodingProvider.Instance.GetEncoding(codePage) ?? Encoding.GetEncoding(codePage);
                usable = string.Equals(text(), root, StringComparison.OrdinalIgnoreCase);
                cwd = text();
                args = new string[request.ReadInt32()];
                for (int i = 0; i < args.Length; i++) args[i] = text();
                for (int i = request.ReadInt32(); i > 0; i--) { var name = text(); variables[name] = text(); }
            }
            if (!usable || runspace == null || !Serves(args) || !Directory.Exists(cwd) || Stamp() != loadedStamp || !Take(busy)) { Refuse(pipe); return; }

            foreach (var name in OwnVariables) variables[name] = Environment.GetEnvironmentVariable(name);
            var environment = Snapshot();
            var directory = Environment.CurrentDirectory;
            // el entorno es de todo el proceso: con un PATH recortado los slots no encontrarían komorebic
            string path;
            variables["PATH"] = (variables.TryGetValue("PATH", out path) && path != environment["PATH"] ? path + ";" : "") + environment["PATH"];
            int code = 1;
            try
            {
                host.Attach(pipe, encoding, color, width);
                Restore(variables);
                Environment.CurrentDirectory = cwd;
                Send(pipe, Accepted, new byte[0]);
                code = Invoke(pipe, cwd, args);
            }
            finally
            {
                host.Detach();
                Environment.CurrentDirectory = directory;
                Restore(environment);
                busy.ReleaseMutex();
                if (runspace.RunspaceStateInfo.State == RunspaceState.Opened) Reset();
            }
            Send(pipe, Exit, BitConverter.GetBytes(code));
            // sin límite: cortar antes tira lo que el cliente todavía no leyó
            WaitForClose(pipe, Timeout.Infinite);
        }

        int Invoke(NamedPipeServerStream pipe, string cwd, string[] args)
        {
            using (var closed = new CancellationTokenSource())
            using (var shell = PowerShell.Create())
            {
                shell.Runspace = runspace;
                shell.AddScript("param($cwd, $a) Set-Location -LiteralPath $cwd; Invoke-WinarchyCommand @a 2>&1 | Out-Host").AddArgument(cwd).AddArgument(args);
                // el cliente no manda nada más: si esta lectura termina antes que el comando, lo cerraron o apretaron Ctrl+C
                var gone = pipe.ReadAsync(new byte[1], 0, 1, closed.Token);
                var watch = gone.ContinueWith(t => { if (!t.IsCanceled) shell.Stop(); }, TaskScheduler.Default);
                try { shell.Invoke(); }
                catch (PipelineStoppedException) { Log("stopped by its client: " + string.Join(" ", args)); }
                catch (Exception e) { host.UI.WriteErrorLine("  [XX] " + e.Message); host.ExitCode = 1; }
                closed.Cancel();
                try { watch.Wait(); } catch (AggregateException) { }
                return host.ExitCode;
            }
        }

        static void Refuse(NamedPipeServerStream pipe)
        {
            Send(pipe, Refused, new byte[0]);
            WaitForClose(pipe, 2000);
        }

        static void WaitForClose(NamedPipeServerStream pipe, int milliseconds)
        {
            using (var limit = new CancellationTokenSource(milliseconds))
                try { pipe.ReadAsync(new byte[1], 0, 1, limit.Token).GetAwaiter().GetResult(); }
                catch (OperationCanceledException) { }
                catch (IOException) { }
        }

        static byte[] Read(NamedPipeServerStream pipe, int length, CancellationToken limit)
        {
            if (length < 0 || length > RequestLimit) throw new InvalidDataException("request of " + length + " bytes");
            var data = new byte[length];
            for (int done = 0; done < length;)
            {
                int n = pipe.ReadAsync(data, done, length - done, limit).GetAwaiter().GetResult();
                if (n == 0) throw new EndOfStreamException("the client left before asking");
                done += n;
            }
            return data;
        }

        internal static void Send(Stream pipe, byte tag, byte[] data)
        {
            var frame = new byte[5 + data.Length];
            frame[0] = tag;
            BitConverter.GetBytes(data.Length).CopyTo(frame, 1);
            data.CopyTo(frame, 5);
            pipe.Write(frame, 0, frame.Length);
        }

        static Dictionary<string, string> Snapshot()
        {
            return Environment.GetEnvironmentVariables().Cast<DictionaryEntry>()
                .GroupBy(e => (string)e.Key, StringComparer.OrdinalIgnoreCase)
                .ToDictionary(g => g.Key, g => (string)g.First().Value, StringComparer.OrdinalIgnoreCase);
        }

        static void Restore(Dictionary<string, string> wanted)
        {
            var current = Snapshot();
            foreach (var name in current.Keys)
                if (!wanted.ContainsKey(name)) Environment.SetEnvironmentVariable(name, null);
            string now;
            foreach (var pair in wanted)
                if (!current.TryGetValue(pair.Key, out now) || now != pair.Value) Environment.SetEnvironmentVariable(pair.Key, pair.Value);
        }
    }

    sealed class CliHost : PSHost
    {
        readonly Guid id = Guid.NewGuid();
        readonly CliUI ui = new CliUI();
        public int ExitCode;

        public void Attach(Stream client, Encoding encoding, bool color, int width)
        {
            ExitCode = 0;
            ui.Client = client;
            ui.Encoding = encoding;
            ui.Color = color;
            ui.Screen.BufferSize = new Size(width, 50);
        }

        public void Detach() { ui.Client = null; }

        public override string Name { get { return "Winarchy"; } }
        public override Version Version { get { return new Version(1, 0); } }
        public override Guid InstanceId { get { return id; } }
        public override PSHostUserInterface UI { get { return ui; } }
        public override CultureInfo CurrentCulture { get { return CultureInfo.CurrentCulture; } }
        public override CultureInfo CurrentUICulture { get { return CultureInfo.CurrentUICulture; } }
        public override void EnterNestedPrompt() { throw new NotSupportedException(); }
        public override void ExitNestedPrompt() { throw new NotSupportedException(); }
        public override void NotifyBeginApplication() { }
        public override void NotifyEndApplication() { }
        public override void SetShouldExit(int exitCode) { ExitCode = exitCode; }
    }

    sealed class CliUI : PSHostUserInterface
    {
        static readonly Regex Ansi = new Regex("\x1b\\[[0-9;]*m");
        // en el orden de ConsoleColor
        static readonly int[] Codes = { 30, 34, 32, 36, 31, 35, 33, 37, 90, 94, 92, 96, 91, 95, 93, 97 };
        public readonly CliScreen Screen = new CliScreen();
        public volatile Stream Client;
        public Encoding Encoding = Encoding.UTF8;
        public bool Color;

        public override PSHostRawUserInterface RawUI { get { return Screen; } }

        void Emit(string text, ConsoleColor? color)
        {
            var client = Client;
            if (client == null || string.IsNullOrEmpty(text)) return;
            if (!Color) text = Ansi.Replace(text, "");
            else if (color.HasValue && color.Value >= 0) text = "\x1b[" + Codes[(int)color.Value] + "m" + text + "\x1b[0m";
            // el cliente pudo irse: el aviso para frenar el comando llega por la lectura de la tubería
            try { lock (Screen) CliServer.Send(client, 1, Encoding.GetBytes(text)); }
            catch (IOException) { }
        }

        public override void Write(string value) { Emit(value, null); }
        public override void Write(ConsoleColor foreground, ConsoleColor background, string value) { Emit(value, foreground); }
        public override void WriteLine(string value) { Emit(value + "\r\n", null); }
        public override void WriteLine(ConsoleColor foreground, ConsoleColor background, string value) { Emit(value, foreground); Emit("\r\n", null); }
        public override void WriteErrorLine(string value) { Emit(value, ConsoleColor.Red); Emit("\r\n", null); }
        public override void WriteWarningLine(string message) { Emit("WARNING: " + message, ConsoleColor.Yellow); Emit("\r\n", null); }
        public override void WriteVerboseLine(string message) { WriteLine("VERBOSE: " + message); }
        public override void WriteDebugLine(string message) { WriteLine("DEBUG: " + message); }
        public override void WriteProgress(long sourceId, ProgressRecord record) { }

        static Exception NoInput() { return new NotSupportedException("This command cannot ask for input here."); }
        public override string ReadLine() { throw NoInput(); }
        public override SecureString ReadLineAsSecureString() { throw NoInput(); }
        public override Dictionary<string, PSObject> Prompt(string caption, string message, Collection<FieldDescription> descriptions) { throw NoInput(); }
        public override PSCredential PromptForCredential(string caption, string message, string userName, string targetName) { throw NoInput(); }
        public override PSCredential PromptForCredential(string caption, string message, string userName, string targetName, PSCredentialTypes types, PSCredentialUIOptions options) { throw NoInput(); }
        public override int PromptForChoice(string caption, string message, Collection<ChoiceDescription> choices, int defaultChoice) { throw NoInput(); }
    }

    sealed class CliScreen : PSHostRawUserInterface
    {
        public CliScreen() { ForegroundColor = BackgroundColor = (ConsoleColor)(-1); BufferSize = new Size(120, 50); }
        public override ConsoleColor ForegroundColor { get; set; }
        public override ConsoleColor BackgroundColor { get; set; }
        public override Size BufferSize { get; set; }
        public override Size WindowSize { get { return BufferSize; } set { } }
        public override Size MaxWindowSize { get { return BufferSize; } }
        public override Size MaxPhysicalWindowSize { get { return BufferSize; } }
        public override Coordinates CursorPosition { get; set; }
        public override Coordinates WindowPosition { get; set; }
        public override int CursorSize { get; set; }
        public override string WindowTitle { get; set; }
        public override bool KeyAvailable { get { return false; } }
        public override void FlushInputBuffer() { }
        public override KeyInfo ReadKey(ReadKeyOptions options) { throw new NotSupportedException(); }
        public override BufferCell[,] GetBufferContents(Rectangle rectangle) { throw new NotSupportedException(); }
        public override void SetBufferContents(Coordinates origin, BufferCell[,] contents) { }
        public override void SetBufferContents(Rectangle rectangle, BufferCell fill) { }
        public override void ScrollBufferContents(Rectangle source, Coordinates destination, Rectangle clip, BufferCell fill) { }
    }
}
