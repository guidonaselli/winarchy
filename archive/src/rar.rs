//! RAR: a third-party decoder reads it inside an AppContainer that only holds the archive's handles and
//! two pipes, so it has no disk, network or child processes. This side writes what it sends back.

use crate::{Damage, Entry, Error, Result, Skip, Target, zip::decode};
use serde::{Deserialize, Serialize};
use std::{
    cell::RefCell,
    collections::HashSet,
    fs::File,
    io::{self, BufReader, BufWriter, Read, Write},
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Mutex, OnceLock, PoisonError,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, UNIX_EPOCH},
};
use windows_sys::Win32::{
    Foundation::{DUPLICATE_SAME_ACCESS, DuplicateHandle, HANDLE, HANDLE_FLAG_INHERIT, LocalFree, SetHandleInformation},
    Security::{
        ACL,
        Authorization::{EXPLICIT_ACCESS_W, GRANT_ACCESS, GetNamedSecurityInfoW, SE_FILE_OBJECT, SetEntriesInAclW, SetNamedSecurityInfoW, TRUSTEE_IS_SID, TRUSTEE_W},
        DACL_SECURITY_INFORMATION, FreeSid,
        Isolation::{CreateAppContainerProfile, DeriveAppContainerSidFromAppContainerName},
        NO_INHERITANCE, PSECURITY_DESCRIPTOR, PSID, SECURITY_CAPABILITIES,
    },
    Storage::FileSystem::{FILE_GENERIC_EXECUTE, FILE_GENERIC_READ},
    System::{
        Diagnostics::Debug::{GetErrorMode, SEM_FAILCRITICALERRORS, SetErrorMode},
        JobObjects::{
            CreateJobObjectW, JOB_OBJECT_LIMIT_ACTIVE_PROCESS, JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOB_OBJECT_LIMIT_PROCESS_MEMORY,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation, SetInformationJobObject, TerminateJobObject,
        },
        Pipes::CreatePipe,
        Threading::{
            CREATE_NO_WINDOW, CREATE_SUSPENDED, CreateProcessW, DeleteProcThreadAttributeList, GetCurrentProcess, EXTENDED_STARTUPINFO_PRESENT, InitializeProcThreadAttributeList,
            LPPROC_THREAD_ATTRIBUTE_LIST, PROC_THREAD_ATTRIBUTE_HANDLE_LIST, PROC_THREAD_ATTRIBUTE_JOB_LIST, PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, PROCESS_INFORMATION, ResumeThread,
            WaitForSingleObject,
            STARTF_USESTDHANDLES, STARTUPINFOEXW, UpdateProcThreadAttribute,
        },
    },
};

/// The argument that turns a program into the reader.
pub const WORKER_ARGUMENT: &str = "--rar-worker";
const PROFILE: &str = "winarchy.files.rar";
/// Files up to this size are written in parallel.
const SMALL: u64 = 1 << 20;

static WORKER: OnceLock<PathBuf> = OnceLock::new();

/// The program that runs `worker` when it gets `WORKER_ARGUMENT`; this one unless said otherwise.
pub fn set_worker(path: PathBuf) {
    let _ = WORKER.set(path);
}

#[derive(Serialize, Deserialize)]
struct Ask {
    /// Handles of the volumes, valid inside the reader.
    #[serde(default)]
    volumes: Vec<usize>,
    extract: Option<Vec<usize>>,
    password: Option<String>,
}

#[derive(Serialize, Deserialize, Clone)]
struct Member {
    name: String,
    dir: bool,
    size: u64,
    packed: u64,
    modified: Option<(i64, u32)>,
    attributes: u32,
    encrypted: bool,
    link: bool,
}

#[derive(Serialize, Deserialize, Debug)]
enum Failure {
    NeedPassword,
    WrongPassword,
    Unsupported(String),
    Damaged { name: Option<String>, why: String },
}

/// How a read ended: what stopped all of it, and which members could not be read.
#[derive(Serialize, Deserialize, Debug, Default)]
struct Reply {
    stopped: Option<Failure>,
    failed: Vec<(usize, Failure)>,
    /// The last volume says that another one follows.
    more: bool,
    /// How many of the volumes given are of this archive.
    used: usize,
}

mod frame {
    pub const MEMBER: u8 = 1;
    pub const START: u8 = 2;
    pub const DATA: u8 = 3;
    pub const COMMIT: u8 = 4;
    pub const END: u8 = 5;
}

fn send(out: &mut impl Write, kind: u8, data: &[u8]) -> io::Result<()> {
    out.write_all(&[kind])?;
    out.write_all(&(data.len() as u32).to_le_bytes())?;
    out.write_all(data)
}

// ---- inside the AppContainer ----

type Out = Rc<RefCell<BufWriter<File>>>;

struct Frames(Out);

impl Write for Frames {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        send(&mut *self.0.borrow_mut(), frame::DATA, bytes)?;
        Ok(bytes.len())
    }

    // the decoder flushes a member once, after its checksum passed
    fn flush(&mut self) -> io::Result<()> {
        send(&mut *self.0.borrow_mut(), frame::COMMIT, &[])
    }
}

fn name_of(bytes: &[u8], unicode: bool) -> String {
    if unicode { String::from_utf8_lossy(bytes).into_owned() } else { decode(bytes) }
}

fn list(volumes: &[rars::Archive]) -> Vec<(Member, Vec<u8>)> {
    let mut all = Vec::new();
    for reference in volumes.iter().flat_map(|volume| volume.member_refs()) {
        if reference.is_split_before() {
            continue;
        }
        let meta = reference.to_owned().meta;
        let (mode, dos) = match meta.attr_source() {
            rars::AttrSource::Unix => (meta.file_attr, 0),
            rars::AttrSource::Dos => (0, meta.file_attr as u32 & 3),
            _ => (0, 0),
        };
        let member = Member {
            name: name_of(&meta.name, reference.name_is_unicode()),
            dir: meta.is_directory,
            size: meta.unpacked_size,
            packed: meta.packed_size,
            modified: meta.modification_time().map(|t| (t.unix_seconds(), t.nanoseconds())),
            attributes: dos,
            encrypted: meta.is_encrypted,
            link: meta.is_redirection || mode & 0o170000 == 0o120000,
        };
        all.push((member, meta.name));
    }
    all
}

fn told(error: &rars::Error, name: Option<String>, encrypted: bool) -> Failure {
    use rars::error::ErrorKind;
    match error.kind() {
        ErrorKind::PasswordRequired => Failure::NeedPassword,
        ErrorKind::BadPassword => Failure::WrongPassword,
        // old archives cannot tell a wrong password from bad data
        ErrorKind::ChecksumMismatch if encrypted => Failure::WrongPassword,
        ErrorKind::UnsupportedFeature | ErrorKind::UnsupportedFormat => Failure::Unsupported(error.to_string()),
        _ => Failure::Damaged { name, why: error.to_string() },
    }
}

/// Where the decoder is in the list: it names what it opens and what fails, never their position.
struct Cursor {
    next: usize,
    current: Option<usize>,
}

impl Cursor {
    fn find(&mut self, members: &[(Member, Vec<u8>)], name: &[u8]) -> Option<usize> {
        let index = (self.next..members.len()).find(|&i| !members[i].0.link && members[i].1 == name)?;
        self.next = index + 1;
        self.current = Some(index);
        Some(index)
    }
}

fn serve(volumes: Vec<File>, ask: Ask, out: &Out) -> std::result::Result<Reply, Failure> {
    let password = ask.password.as_deref().map(str::as_bytes);
    let cursor = Mutex::new(Cursor { next: 0, current: None });
    let members: OnceLock<Vec<(Member, Vec<u8>)>> = OnceLock::new();
    let failed: Mutex<Vec<(usize, Failure)>> = Mutex::default();
    // one unreadable member does not take the others with it
    let carry_on = |member: &rars::ArchiveMember, error: &rars::Error| {
        use rars::error::ErrorKind;
        if matches!(error.kind(), ErrorKind::Io | ErrorKind::Cancelled) {
            return Ok(rars::ExtractionErrorAction::Abort);
        }
        if let Some(members) = members.get() {
            let mut cursor = cursor.lock().unwrap();
            let opened = cursor.current.filter(|&i| members[i].1 == member.meta.name);
            if let Some(index) = opened.or_else(|| cursor.find(members, &member.meta.name)) {
                let name = members[index].0.name.clone();
                failed.lock().unwrap().push((index, told(error, Some(name), members[index].0.encrypted)));
            }
            cursor.current = None;
        }
        Ok(rars::ExtractionErrorAction::Continue)
    };
    // with a handler set, a file cut short is read up to the cut
    let mut options = rars::ArchiveReadOptions::with_optional_password(password).with_member_error_handler(&carry_on);
    let mut parsed = Vec::new();
    for file in volumes {
        parsed.push(rars::ArchiveReader::read_reader_with_options(file, options).map_err(|e| told(&e, None, false))?);
        // what an older set left beside a whole archive is not part of it
        if parsed.last().and_then(rars::Archive::has_next_volume) == Some(false) {
            break;
        }
    }
    let members = members.get_or_init(|| list(&parsed));
    let broken = |e: io::Error| Failure::Damaged { name: None, why: e.to_string() };
    let Some(wanted) = ask.extract else {
        for (member, _) in members {
            let json = serde_json::to_vec(member).map_err(|e| broken(e.into()))?;
            send(&mut *out.borrow_mut(), frame::MEMBER, &json).map_err(broken)?;
        }
        return Ok(Reply { more: parsed.last().and_then(rars::Archive::has_next_volume) == Some(true), used: parsed.len(), ..Reply::default() });
    };
    let wanted: HashSet<usize> = wanted.into_iter().collect();
    // shortcut: what is not wanted is decoded anyway, `extract_with_control` could skip it when not solid
    let open = |meta: &rars::ExtractedEntryMeta| -> rars::Result<Box<dyn Write>> {
        let index = cursor.lock().unwrap().find(members, &meta.name).ok_or(rars::Error::InvalidHeader("entries out of order"))?;
        if !wanted.contains(&index) {
            return Ok(Box::new(io::sink()));
        }
        send(&mut *out.borrow_mut(), frame::START, &(index as u32).to_le_bytes())?;
        Ok(if meta.is_directory { Box::new(io::sink()) } else { Box::new(Frames(out.clone())) })
    };
    // the handler is for reading members, the options above already parsed with it
    options.password = password;
    let done = if parsed.len() == 1 { parsed[0].extract_to_with_options(options, open) } else { rars::extract_volumes_to_with_options(&parsed, options, open) };
    done.map_err(|e| {
        let current = cursor.lock().unwrap().current;
        told(&e, current.map(|i| members[i].0.name.clone()), current.is_some_and(|i| members[i].0.encrypted))
    })?;
    let failed = std::mem::take(&mut *failed.lock().unwrap());
    let cut = parsed.iter().filter_map(rars::Archive::truncation).find(|cut| !cut.members_complete);
    if let Some(cut) = cut {
        let name = match &cut.block {
            rars::TruncatedBlock::Member(name) => Some(String::from_utf8_lossy(name).into_owned()),
            _ => None,
        };
        return Err(Failure::Damaged { name, why: "the archive is cut short".into() });
    }
    Ok(Reply { failed, ..Reply::default() })
}

/// The reader's whole life: what to do, and the handles of the volumes, arrive by standard input.
pub fn worker() {
    let mut asked = Vec::new();
    let Ok(_) = io::stdin().read_to_end(&mut asked) else { return };
    let Ok(ask) = serde_json::from_slice::<Ask>(&asked) else { return };
    let volumes = ask.volumes.iter().map(|&h| unsafe { File::from_raw_handle(h as _) }).collect();
    let out: Out = Rc::new(RefCell::new(BufWriter::with_capacity(1 << 20, unsafe { File::from_raw_handle(io::stdout().as_raw_handle()) })));
    let reply = match serve(volumes, ask, &out) {
        Ok(reply) => reply,
        Err(stopped) => Reply { stopped: Some(stopped), ..Reply::default() },
    };
    let mut out = out.borrow_mut();
    let _ = send(&mut *out, frame::END, &serde_json::to_vec(&reply).unwrap_or_default());
    let _ = out.flush();
}

// ---- outside ----

fn wide(text: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain([0]).collect()
}

fn check(ok: i32) -> io::Result<()> {
    if ok == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

fn win32(code: u32) -> io::Result<()> {
    if code == 0 { Ok(()) } else { Err(io::Error::from_raw_os_error(code as i32)) }
}

/// The container's identity, allowed to read and run the worker's program and nothing else.
fn container(program: &Path) -> io::Result<PSID> {
    static DONE: Mutex<Option<usize>> = Mutex::new(None);
    let mut done = DONE.lock().unwrap();
    if let Some(sid) = *done {
        return Ok(sid as PSID);
    }
    let name = wide(PROFILE);
    let mut sid: PSID = std::ptr::null_mut();
    unsafe {
        if CreateAppContainerProfile(name.as_ptr(), name.as_ptr(), name.as_ptr(), std::ptr::null(), 0, &mut sid) != 0 {
            let code = DeriveAppContainerSidFromAppContainerName(name.as_ptr(), &mut sid);
            if code != 0 {
                return Err(io::Error::from_raw_os_error(code));
            }
        }
        let path = wide(program);
        let mut old: *mut ACL = std::ptr::null_mut();
        let mut new: *mut ACL = std::ptr::null_mut();
        let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        win32(GetNamedSecurityInfoW(path.as_ptr(), SE_FILE_OBJECT, DACL_SECURITY_INFORMATION, std::ptr::null_mut(), std::ptr::null_mut(), &mut old, std::ptr::null_mut(), &mut descriptor))?;
        let access = EXPLICIT_ACCESS_W {
            grfAccessPermissions: FILE_GENERIC_READ | FILE_GENERIC_EXECUTE,
            grfAccessMode: GRANT_ACCESS,
            grfInheritance: NO_INHERITANCE,
            Trustee: TRUSTEE_W { TrusteeForm: TRUSTEE_IS_SID, ptstrName: sid.cast(), ..std::mem::zeroed() },
        };
        let granted = win32(SetEntriesInAclW(1, &access, old, &mut new))
            .and_then(|()| win32(SetNamedSecurityInfoW(path.as_ptr(), SE_FILE_OBJECT, DACL_SECURITY_INFORMATION, std::ptr::null_mut(), std::ptr::null_mut(), new, std::ptr::null_mut())));
        LocalFree(new.cast());
        LocalFree(descriptor);
        // under Program Files every container reads the program already, and its permissions are not ours to change
        if let Err(error) = granted && error.kind() != io::ErrorKind::PermissionDenied {
            FreeSid(sid);
            return Err(error);
        }
    }
    *done = Some(sid as usize);
    Ok(sid)
}

fn pipe() -> io::Result<(File, File)> {
    let (mut read, mut write) = (std::ptr::null_mut(), std::ptr::null_mut());
    check(unsafe { CreatePipe(&mut read, &mut write, std::ptr::null(), 1 << 20) })?;
    Ok(unsafe { (File::from_raw_handle(read), File::from_raw_handle(write)) })
}

// shortcut: a process another thread starts without a handle list in this instant inherits these too
fn inheritable(file: &File) -> io::Result<HANDLE> {
    let handle = file.as_raw_handle() as HANDLE;
    check(unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) })?;
    Ok(handle)
}

type Receiving<'t> = (usize, Vec<u8>, Option<Box<dyn crate::Output + 't>>);

struct Reader {
    job: OwnedHandle,
    out: BufReader<File>,
    process: OwnedHandle,
}

// The process holds the archive open: wait for it to be gone so the file can be moved or deleted.
impl Drop for Reader {
    fn drop(&mut self) {
        unsafe {
            TerminateJobObject(self.job.as_raw_handle(), 0);
            WaitForSingleObject(self.process.as_raw_handle(), 5000);
        }
    }
}

impl Reader {
    fn start(volumes: &[PathBuf], mut ask: Ask) -> io::Result<Self> {
        let program = match WORKER.get() {
            Some(path) => path.clone(),
            None => std::env::current_exe()?,
        };
        let sid = container(&program)?;
        let files = volumes.iter().map(crate::source::open_shared).collect::<io::Result<Vec<File>>>()?;
        let ((child_in, mut to_child), (from_child, child_out)) = (pipe()?, pipe()?);
        let inherit = [inheritable(&child_in)?, inheritable(&child_out)?];
        let mut command = wide(format!("\"{}\" {WORKER_ARGUMENT}", program.display()));
        let program = wide(&program);
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            check(!job.is_null() as i32)?;
            let job = OwnedHandle::from_raw_handle(job);
            let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION | JOB_OBJECT_LIMIT_PROCESS_MEMORY | JOB_OBJECT_LIMIT_ACTIVE_PROCESS | JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            limits.BasicLimitInformation.ActiveProcessLimit = 1;
            limits.ProcessMemoryLimit = crate::sevenz::memory_budget().max(512 << 20) as usize;
            check(SetInformationJobObject(job.as_raw_handle(), JobObjectExtendedLimitInformation, (&raw const limits).cast(), size_of_val(&limits) as u32))?;

            let mut size = 0;
            InitializeProcThreadAttributeList(std::ptr::null_mut(), 3, 0, &mut size);
            let mut list = vec![0u64; size.div_ceil(8)];
            let attributes = list.as_mut_ptr() as LPPROC_THREAD_ATTRIBUTE_LIST;
            check(InitializeProcThreadAttributeList(attributes, 3, 0, &mut size))?;
            let capabilities = SECURITY_CAPABILITIES { AppContainerSid: sid, Capabilities: std::ptr::null_mut(), CapabilityCount: 0, Reserved: 0 };
            let set = |name: u32, value: *const core::ffi::c_void, length: usize| {
                check(UpdateProcThreadAttribute(attributes, 0, name as usize, value, length, std::ptr::null_mut(), std::ptr::null()))
            };
            set(PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, (&raw const capabilities).cast(), size_of_val(&capabilities))?;
            // born in its job: put there later, a crash of ours in between would leave it suspended for ever
            let jobs = [job.as_raw_handle() as HANDLE];
            set(PROC_THREAD_ATTRIBUTE_JOB_LIST, jobs.as_ptr().cast(), size_of_val(&jobs))?;
            set(PROC_THREAD_ATTRIBUTE_HANDLE_LIST, inherit.as_ptr().cast(), inherit.len() * size_of::<HANDLE>())?;

            let mut startup: STARTUPINFOEXW = std::mem::zeroed();
            startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
            startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
            startup.StartupInfo.hStdInput = child_in.as_raw_handle() as HANDLE;
            startup.StartupInfo.hStdOutput = child_out.as_raw_handle() as HANDLE;
            startup.lpAttributeList = attributes;
            let mut process: PROCESS_INFORMATION = std::mem::zeroed();
            // inherited: a reader that cannot start is an error to report, not a system box on the screen
            static MODE: Mutex<()> = Mutex::new(());
            let turn = MODE.lock().unwrap_or_else(PoisonError::into_inner);
            let mode = GetErrorMode();
            SetErrorMode(mode | SEM_FAILCRITICALERRORS);
            let created = check(CreateProcessW(
                program.as_ptr(),
                command.as_mut_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                1,
                EXTENDED_STARTUPINFO_PRESENT | CREATE_SUSPENDED | CREATE_NO_WINDOW,
                std::ptr::null(),
                std::ptr::null(),
                &startup.StartupInfo,
                &mut process,
            ));
            SetErrorMode(mode);
            drop(turn);
            DeleteProcThreadAttributeList(attributes);
            created?;
            let handle = OwnedHandle::from_raw_handle(process.hProcess);
            let thread = OwnedHandle::from_raw_handle(process.hThread);
            // duplicated into the suspended reader, so the volumes are never inheritable here
            for file in &files {
                let mut there = std::ptr::null_mut();
                // on an error the job closes, and the reader goes with it
                check(DuplicateHandle(GetCurrentProcess(), file.as_raw_handle() as HANDLE, process.hProcess, &mut there, 0, 0, DUPLICATE_SAME_ACCESS))?;
                ask.volumes.push(there as usize);
            }
            ResumeThread(thread.as_raw_handle());
            drop((child_in, child_out));
            to_child.write_all(&serde_json::to_vec(&ask)?)?;
            Ok(Self { job, out: BufReader::with_capacity(1 << 20, from_child), process: handle })
        }
    }

    fn next(&mut self, data: &mut Vec<u8>) -> Result<u8> {
        let gone = |_| Error::Damaged("the reader of this archive stopped".into());
        let mut head = [0; 5];
        self.out.read_exact(&mut head).map_err(gone)?;
        let length = u32::from_le_bytes([head[1], head[2], head[3], head[4]]) as usize;
        if length > 64 << 20 {
            return Err(Error::Damaged("the reader of this archive sent nonsense".into()));
        }
        data.resize(length, 0);
        self.out.read_exact(data).map_err(gone)?;
        Ok(head[0])
    }

    /// Runs `work` while killing the reader as soon as `cancel` says so, even if it is busy and silent.
    fn watched<T>(&mut self, cancel: &(dyn Fn() -> Result<()> + Sync), work: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        let job = self.job.as_raw_handle() as usize;
        let over = AtomicBool::new(false);
        std::thread::scope(|scope| {
            let watcher = scope.spawn(|| {
                while !over.load(Ordering::Relaxed) {
                    if cancel().is_err() {
                        unsafe { TerminateJobObject(job as HANDLE, 1) };
                        return;
                    }
                    std::thread::park_timeout(Duration::from_millis(50));
                }
            });
            // also on a panic, or the scope would wait for the watcher forever
            let _done = Over(&over, watcher.thread().clone());
            let result = work(self);
            cancel().and(result)
        })
    }
}

struct Over<'a>(&'a AtomicBool, std::thread::Thread);

impl Drop for Over<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
        self.1.unpark();
    }
}

fn reply(data: &[u8]) -> Result<Reply> {
    Ok(serde_json::from_slice(data).map_err(io::Error::from)?)
}

/// What a failure means to the job: a damaged member to report, or the end of this attempt.
fn judged(failure: Failure) -> Result<Damage> {
    match failure {
        Failure::NeedPassword => Err(Error::NeedPassword),
        Failure::WrongPassword => Err(Error::WrongPassword),
        Failure::Unsupported(what) => Err(Error::Unsupported(what)),
        Failure::Damaged { name, why } => Ok(Damage { name: name.map_or_else(String::new, |n| crate::names::shown(&n)), why }),
    }
}

pub struct Rar {
    pub(crate) volumes: Vec<PathBuf>,
    pub entries: Vec<Entry>,
    /// The volume that should come after the last one there is.
    missing: Option<String>,
}

impl Rar {
    pub fn open(path: &Path, passwords: &[String], cancel: &(dyn Fn() -> Result<()> + Sync)) -> Result<Self> {
        let mut volumes = crate::source::parts(path);
        let mut tries: Vec<Option<String>> = passwords.iter().cloned().map(Some).collect();
        if tries.is_empty() {
            tries.push(None);
        }
        let mut last = Error::NeedPassword;
        for password in tries {
            match Self::list(&volumes, password, cancel) {
                Ok((entries, more, used)) => {
                    volumes.truncate(used.max(1));
                    return Ok(Self { volumes, entries, missing: more.then(|| crate::source::following(path)).flatten() });
                }
                Err(error @ (Error::NeedPassword | Error::WrongPassword)) => last = error,
                Err(error) => return Err(error),
            }
        }
        Err(last)
    }

    fn list(volumes: &[PathBuf], password: Option<String>, cancel: &(dyn Fn() -> Result<()> + Sync)) -> Result<(Vec<Entry>, bool, usize)> {
        Reader::start(volumes, Ask { volumes: Vec::new(), extract: None, password })?.watched(cancel, |reader| {
            let (mut entries, mut data) = (Vec::new(), Vec::new());
            loop {
                match reader.next(&mut data)? {
                    frame::MEMBER => {
                        let member: Member = serde_json::from_slice(&data).map_err(io::Error::from)?;
                        let mut entry = Entry::new(&member.name, member.dir, if member.dir { 0 } else { member.size });
                        entry.packed = member.packed;
                        entry.attributes = member.attributes;
                        entry.encrypted = member.encrypted;
                        entry.modified = member.modified.and_then(|(s, n)| UNIX_EPOCH.checked_add(Duration::new(u64::try_from(s).ok()?, n)));
                        if member.link {
                            entry.skip = Some(Skip::Link);
                        }
                        entries.push(entry);
                    }
                    frame::END => {
                        let reply = reply(&data)?;
                        return match reply.stopped {
                            Some(failure) => Err(Error::Damaged(judged(failure)?.why)),
                            None => Ok((entries, reply.more, reply.used)),
                        };
                    }
                    _ => return Err(Error::Damaged("the reader of this archive sent nonsense".into())),
                }
            }
        })
    }

    pub fn extract(&self, wanted: &(dyn Fn(usize) -> bool + Sync), passwords: &[String], target: &dyn Target) -> Result<Vec<Damage>> {
        let mut left: HashSet<usize> = (0..self.entries.len()).filter(|&i| wanted(i) && self.entries[i].skip.is_none()).collect();
        let mut tries: Vec<Option<String>> = passwords.iter().cloned().map(Some).collect();
        if tries.is_empty() {
            tries.push(None);
        }
        let mut damaged = Vec::new();
        let mut last = None;
        for password in tries {
            // what an earlier password opened is not asked for again
            let poured = self.pour(&mut left, password, target, &mut damaged);
            if let Some(missing) = &self.missing {
                damaged.iter_mut().for_each(|damage| damage.why = Error::Missing(missing.clone()).to_string());
                if matches!(poured, Err(Error::Damaged(_))) {
                    return Err(Error::Missing(missing.clone()));
                }
            }
            match poured {
                Ok(()) => {
                    // the cut can fall between two files, and then nothing else tells
                    if let Some(missing) = self.missing.as_ref().filter(|_| damaged.is_empty() && (0..self.entries.len()).all(wanted)) {
                        damaged.push(Damage { name: String::new(), why: Error::Missing(missing.clone()).to_string() });
                    }
                    return Ok(damaged);
                }
                Err(error @ (Error::NeedPassword | Error::WrongPassword)) => last = Some(error),
                Err(error) => return Err(error),
            }
        }
        Err(last.unwrap_or(Error::NeedPassword))
    }

    fn pour(&self, left: &mut HashSet<usize>, password: Option<String>, target: &dyn Target, damaged: &mut Vec<Damage>) -> Result<()> {
        let ask = Ask { volumes: Vec::new(), extract: Some(left.iter().copied().collect()), password };
        let mut reader = Reader::start(&self.volumes, ask)?;
        let workers = std::thread::available_parallelism().map_or(4, usize::from);
        let (small, queue) = mpsc::sync_channel::<(usize, Vec<u8>)>(workers);
        let queue = Mutex::new(queue);
        let broken: Mutex<(Vec<Damage>, Option<Error>)> = Mutex::default();
        let write = |index: usize, bytes: &[u8]| -> Result<()> {
            let mut output = target.file(&self.entries[index])?;
            output.write_all(bytes)?;
            output.finish()
        };
        let note = |index: usize, result: Result<()>| {
            let mut broken = broken.lock().unwrap();
            match result {
                Ok(()) => {}
                Err(error @ (Error::Damaged(_) | Error::Unsupported(_))) => broken.0.push(Damage { name: self.entries[index].shown.clone(), why: error.to_string() }),
                Err(error) => {
                    broken.1.get_or_insert(error);
                }
            }
        };
        let read = std::thread::scope(|scope| {
            for _ in 0..workers {
                scope.spawn(|| {
                    loop {
                        let Ok((index, bytes)) = queue.lock().unwrap().recv() else { break };
                        note(index, write(index, &bytes));
                    }
                });
            }
            let small = small;
            reader.watched(&|| target.check(), |reader| {
                let mut data = Vec::new();
                // the file being received: held in memory while small, on disk once it is not
                let mut current: Option<Receiving> = None;
                loop {
                    let kind = reader.next(&mut data)?;
                    if let Some(error) = broken.lock().unwrap().1.take() {
                        return Err(error);
                    }
                    match (kind, &mut current) {
                        (frame::START, _) => {
                            let index = data.as_slice().try_into().map(u32::from_le_bytes).ok().map(|i| i as usize).filter(|i| left.contains(i));
                            let index = index.ok_or_else(|| Error::Damaged("the reader of this archive sent nonsense".into()))?;
                            if self.entries[index].dir {
                                target.directory(&self.entries[index])?;
                                left.remove(&index);
                                current = None;
                            } else {
                                let output = if self.entries[index].size > SMALL { Some(target.file(&self.entries[index])?) } else { None };
                                current = Some((index, Vec::new(), output));
                            }
                        }
                        (frame::DATA, Some((index, held, output))) => match output {
                            Some(output) => output.write_all(&data)?,
                            None if held.len() + data.len() <= SMALL as usize => held.extend_from_slice(&data),
                            None => {
                                // it said it was small and it is not: the writer enforces its size
                                let mut big = target.file(&self.entries[*index])?;
                                big.write_all(held)?;
                                big.write_all(&data)?;
                                *output = Some(big);
                            }
                        },
                        (frame::COMMIT, _) => {
                            let Some((index, held, output)) = current.take() else {
                                return Err(Error::Damaged("the reader of this archive sent nonsense".into()));
                            };
                            left.remove(&index);
                            match output {
                                Some(output) => note(index, output.finish()),
                                None => {
                                    let _ = small.send((index, held));
                                }
                            }
                        }
                        (frame::END, _) => return reply(&data),
                        _ => return Err(Error::Damaged("the reader of this archive sent nonsense".into())),
                    }
                }
            })
        });
        let (mut written, stopped) = broken.into_inner().unwrap();
        damaged.append(&mut written);
        let end = read?;
        if let Some(error) = stopped {
            return Err(error);
        }
        let mut locked = None;
        for (index, failure) in end.failed {
            if !left.contains(&index) {
                continue;
            }
            match judged(failure) {
                Ok(damage) => {
                    left.remove(&index);
                    damaged.push(damage);
                }
                // kept in `left` for the next password
                Err(error @ (Error::NeedPassword | Error::WrongPassword)) => locked = Some(error),
                Err(Error::Unsupported(why)) => {
                    left.remove(&index);
                    damaged.push(Damage { name: self.entries[index].shown.clone(), why });
                }
                Err(error) => return Err(error),
            }
        }
        if let Some(failure) = end.stopped {
            damaged.push(judged(failure)?);
        } else if let Some(error) = locked {
            return Err(error);
        }
        // never say an extraction is whole when something asked for did not arrive
        let mut missing: Vec<usize> = left.iter().copied().filter(|&i| !self.entries[i].dir).collect();
        missing.sort_unstable();
        let mut told: std::collections::HashSet<String> = damaged.iter().map(|d| d.name.clone()).collect();
        for index in missing {
            let name = &self.entries[index].shown;
            if told.insert(name.clone()) {
                damaged.push(Damage { name: name.clone(), why: "it could not be read".into() });
            }
        }
        Ok(())
    }
}
