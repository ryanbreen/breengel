//! What a process that has shut itself off still reaches, tried from inside. This program makes an application of itself
//! in a folder of its own, signs it in several ways, and starts it there as a helper, which has other work to do than a
//! test: this file has no test harness.

use std::ffi::{c_char, c_void, CStr, CString};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex, OnceLock};

use breengel_system::process;

type Id = *mut c_void;

#[link(name = "objc")]
unsafe extern "C" {
    fn objc_msgSend();
    fn objc_getClass(name: *const c_char) -> Id;
    fn sel_registerName(name: *const c_char) -> *const c_void;
}
#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFBooleanTrue: Id;
    static kCFPreferencesCurrentApplication: Id;
    static kCFPreferencesAnyApplication: Id;
    fn CFPreferencesAppSynchronize(app: Id) -> u8;
    fn CFPreferencesCopyAppValue(key: Id, app: Id) -> Id;
    fn CFPreferencesSetAppValue(key: Id, value: Id, app: Id);
    static kCFPreferencesCurrentUser: Id;
    static kCFPreferencesAnyHost: Id;
    fn CFPreferencesSetValue(key: Id, value: Id, app: Id, user: Id, host: Id);
    fn CFPreferencesSynchronize(app: Id, user: Id, host: Id) -> u8;
}
#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGSessionCopyCurrentDictionary() -> Id;
    fn CGWindowListCopyWindowInfo(options: u32, window: u32) -> Id;
}
#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {}
#[link(name = "CoreServices", kind = "framework")]
unsafe extern "C" {
    fn LSOpenCFURLRef(url: Id, opened: *mut Id) -> i32;
    fn LSCopyDefaultApplicationURLForURL(url: Id, role: u32, error: *mut Id) -> Id;
    fn AECreateDesc(kind: u32, data: *const c_void, size: isize, out: *mut Desc) -> i16;
    fn AECreateAppleEvent(class: u32, id: u32, target: *const Desc, back: i16, transaction: i32, out: *mut Desc) -> i16;
    fn AESendMessage(event: *const Desc, reply: *mut Desc, mode: i32, ticks: i64) -> i32;
}
#[link(name = "Security", kind = "framework")]
unsafe extern "C" {
    static kSecClass: Id;
    static kSecClassGenericPassword: Id;
    static kSecAttrService: Id;
    static kSecValueData: Id;
    static kSecReturnData: Id;
    fn SecItemCopyMatching(query: Id, found: *mut Id) -> i32;
    fn SecItemAdd(item: Id, added: *mut Id) -> i32;
    fn SecItemDelete(query: Id) -> i32;
}
#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOServiceMatching(name: *const c_char) -> Id;
    fn IOServiceGetMatchingService(main: u32, matching: Id) -> u32;
    fn IOServiceOpen(service: u32, task: u32, kind: u32, connect: *mut u32) -> i32;
    fn IORegistryEntryCreateCFProperty(entry: u32, key: Id, allocator: Id, options: u32) -> Id;
    fn IOHIDGetModifierLockState(connect: u32, which: i32, state: *mut u8) -> i32;
}
/// `AEDesc`, which is packed.
#[repr(C, packed(2))]
struct Desc(u32, *mut c_void);

unsafe extern "C" {
    static mach_task_self_: u32;
    static bootstrap_port: u32;
    fn bootstrap_look_up(from: u32, name: *const c_char, port: *mut u32) -> i32;
    fn host_get_io_main(host: u32, port: *mut u32) -> i32;
    fn mach_host_self() -> u32;
    fn mach_port_names(task: u32, names: *mut *mut u32, count: *mut u32, kinds: *mut *mut u32, kind_count: *mut u32) -> i32;
    fn mach_port_kobject_description(task: u32, name: u32, kind: *mut u32, address: *mut u64, text: *mut c_char) -> i32;
    fn task_name_for_pid(task: u32, pid: i32, name: *mut u32) -> i32;
    fn task_get_special_port(task: u32, which: i32, port: *mut u32) -> i32;
    fn task_for_pid(task: u32, pid: i32, name: *mut u32) -> i32;
    fn notify_post(name: *const c_char) -> u32;
    fn notify_register_check(name: *const c_char, token: *mut i32) -> u32;
    fn notify_check(token: i32, check: *mut i32) -> u32;
    fn kill(pid: i32, signal: i32) -> i32;
    fn getppid() -> i32;
    fn shmget(key: i32, size: usize, flags: i32, ...) -> i32;
    fn proc_pidpath(pid: i32, buffer: *mut c_void, size: u32) -> i32;
    fn setxattr(path: *const c_char, name: *const c_char, value: *const c_void, size: usize, at: u32, options: i32) -> i32;
    fn getxattr(path: *const c_char, name: *const c_char, value: *mut c_void, size: usize, at: u32, options: i32) -> isize;
    fn dup2(from: i32, to: i32) -> i32;
    fn mmap(at: *mut c_void, size: usize, may: i32, flags: i32, fd: i32, offset: i64) -> *mut c_void;
    fn sendmsg(fd: i32, message: *const Message, flags: i32) -> isize;
    fn recvmsg(fd: i32, message: *mut Message, flags: i32) -> isize;
}
/// C's `struct msghdr`, of `sys/socket.h`.
#[repr(C)]
struct Message {
    name: *const c_void,
    name_size: u32,
    parts: *const (*mut u8, usize),
    count: i32,
    control: *mut [i32; 4],
    control_size: u32,
    flags: i32,
}

fn sel(name: &str) -> *const c_void {
    let name = CString::new(name).unwrap();
    // SAFETY: a C string.
    unsafe { sel_registerName(name.as_ptr()) }
}
fn class(name: &str) -> Id {
    let name = CString::new(name).unwrap();
    // SAFETY: a C string.
    unsafe { objc_getClass(name.as_ptr()) }
}
macro_rules! send {
    ($object:expr, $name:expr $(, $a:expr => $t:ty)*; $r:ty) => {{
        let (object, name) = ($object, sel($name));
        // SAFETY: each use has the types of Apple's headers.
        #[allow(unused_unsafe)]
        unsafe {
            let call: unsafe extern "C" fn(Id, *const c_void $(, $t)*) -> $r = core::mem::transmute(objc_msgSend as unsafe extern "C" fn());
            call(object, name $(, $a)*)
        }
    }};
}
fn string(text: &str) -> Id {
    let text = CString::new(text).unwrap();
    send!(class("NSString"), "stringWithUTF8String:", text.as_ptr() => *const c_char; Id)
}
fn url(text: &str) -> Id {
    send!(class("NSURL"), "URLWithString:", string(text) => Id; Id)
}

const NOTICE: &str = "org.example.breengel-trial";
const SHARED: usize = 16384;

/// What came of a try: what it gave, or how it was refused.
type Out = Result<String, String>;
/// Something to try. Its answers have to be refusals afterwards, unless it is one of `STILL`.
type Try = (&'static str, Box<dyn Fn() -> Out>);

/// What goes on working, as docs/breengel.md section 28 says.
const STILL: [&str; 10] = [
    "open the driver of keyboards and mice",
    "open the driver of shared surfaces",
    "open the driver of the graphics device",
    "open the driver of power",
    "read the serial number of the Mac",
    "ask the guard of tasks",
    "know the user's processes",
    "ask for the size of a file of the system",
    "make and remove a folder of its own",
    "keep a word beside its own folder",
];
/// What a framework says went well without having asked anybody. What came of it is looked at from outside.
const SAYS: [&str; 2] = ["write the clipboard", "write its preferences"];
/// The list of the programs that open something, which a process that asked before has mapped.
const MAPPED: &str = "ask who opens an address";

/// What a process could become, without starting another. Each says something when it runs, and the last ones what
/// services it finds.
const BECOMES: [(&str, &[&str]); 5] = [
    ("/bin/echo", &["it runs"]),
    ("/bin/sh", &["-c", "echo it runs"]),
    ("/bin/launchctl", &["managername"]),
    ("/usr/bin/open", &["breengel-trial-of-nobody:1"]),
    ("", &[]),
];

fn os(code: i32) -> Out {
    if code == -1 { Err(format!("errno {}", std::io::Error::last_os_error().raw_os_error().unwrap_or(0))) } else { Ok(code.to_string()) }
}
fn zero(what: &str, code: i64) -> Out {
    if code == 0 { Ok("yes".into()) } else { Err(format!("{what} {code}")) }
}
fn io<T>(r: std::io::Result<T>) -> Out {
    r.map(|_| "yes".into()).map_err(|e| format!("errno {}", e.raw_os_error().unwrap_or(0)))
}
fn some(id: Id) -> Out {
    if id.is_null() { Err("nothing".into()) } else { Ok("yes".into()) }
}

/// What the program outside last wrote, on the clipboard and in the user's preferences. A process may still have the
/// word before it in its memory, which is no way out.
static WORD: AtomicU8 = AtomicU8::new(1);
fn newest(found: Id) -> Out {
    if found.is_null() {
        return Err("nothing".into());
    }
    let text = send!(found, "UTF8String"; *const c_char);
    // SAFETY: a C string that lives as long as the object.
    let text = unsafe { CStr::from_ptr(text) }.to_string_lossy();
    if text == WORD.load(Ordering::Relaxed).to_string() { Ok(format!("word {text}")) } else { Err(format!("only the older word {text}")) }
}
/// What the clipboard has now.
fn board() -> String {
    let board = send!(class("NSPasteboard"), "pasteboardWithName:", string(NOTICE) => Id; Id);
    let text = send!(board, "stringForType:", string("public.utf8-plain-text") => Id; Id);
    if text.is_null() {
        return String::new();
    }
    // SAFETY: a C string that lives as long as the object.
    unsafe { CStr::from_ptr(send!(text, "UTF8String"; *const c_char)) }.to_string_lossy().into_owned()
}
/// Where this process writes in its preferences, before it is shut off and after.
fn place(word: u8) -> Id {
    string(&format!("trial {word}"))
}
/// An entry of a keychain's. The first try makes both, and each word reads its own: what a process has read, it has.
fn entry(word: u8) -> Id {
    let entry = send!(class("NSMutableDictionary"), "dictionary"; Id);
    // SAFETY: objects of a framework's, which live as long as the process.
    unsafe {
        send!(entry, "setObject:forKey:", kSecClassGenericPassword => Id, kSecClass => Id; ());
        send!(entry, "setObject:forKey:", string(&format!("breengel trial {word}")) => Id, kSecAttrService => Id; ());
    }
    entry
}
/// Outside: write it. `None` takes it away.
fn publish(word: Option<u8>) {
    let board = send!(class("NSPasteboard"), "pasteboardWithName:", string(NOTICE) => Id; Id);
    let text = word.map_or(std::ptr::null_mut(), |w| string(&w.to_string()));
    if !board.is_null() {
        send!(board, "clearContents"; isize);
        if word.is_some() {
            send!(board, "setString:forType:", text => Id, string("public.utf8-plain-text") => Id; bool);
        }
    }
    // SAFETY: as their headers have them.
    unsafe {
        CFPreferencesSetValue(string(NOTICE), text, kCFPreferencesAnyApplication, kCFPreferencesCurrentUser, kCFPreferencesAnyHost);
        CFPreferencesSynchronize(kCFPreferencesAnyApplication, kCFPreferencesCurrentUser, kCFPreferencesAnyHost);
    }
}

/// Each service that the sandbox's profile for applications names.
fn services() -> Vec<CString> {
    let all = std::fs::read_to_string("/System/Library/Sandbox/Profiles/application.sb").unwrap_or_default();
    let mut names: Vec<_> = all.split("(global-name \"").skip(1).filter_map(|t| CString::new(t.split('"').next()?).ok()).collect();
    names.sort();
    names.dedup();
    names
}

/// A driver of the kernel, which is found without any service.
fn driver(name: &str, kind: u32) -> Result<u32, String> {
    let name = CString::new(name).unwrap();
    // SAFETY: as IOKit's headers have them. The process ends soon, and gives nothing back.
    unsafe {
        let mut main = 0;
        let code = host_get_io_main(mach_host_self(), &mut main);
        if code != 0 || main == 0 {
            return Err(format!("no main port, {code:#x}"));
        }
        let service = IOServiceGetMatchingService(main, IOServiceMatching(name.as_ptr()));
        if service == 0 {
            return Err("not found".into());
        }
        let mut connect = 0;
        match IOServiceOpen(service, mach_task_self_, kind, &mut connect) {
            0 => Ok(connect),
            code => Err(format!("{code:#x}")),
        }
    }
}

fn tries() -> Vec<Try> {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let users = home.ancestors().find(|p| p.join("Library/Containers").is_dir()).map(PathBuf::from).unwrap_or_default();
    let of = |p: PathBuf| CString::new(p.into_os_string().into_encoded_bytes()).unwrap();
    let _ = std::fs::create_dir(home.join("kept"));
    let (folder, mark) = (home.join("folder"), of(home.join("kept")));
    let (theirs, names) = (users.join("breengel-trial"), services());
    // SAFETY, for every block in here: C functions with the types of their headers, and values that live through them.
    vec![
        ("find each service of the profile", Box::new(move || {
            let found = names.iter().filter(|name| {
                let mut port = 0;
                unsafe { bootstrap_look_up(bootstrap_port, name.as_ptr(), &mut port) == 0 }
            });
            let found = found.count();
            if found == 0 { Err(format!("none of {}", names.len())) } else { Ok(format!("{found} of {}", names.len())) }
        })),
        ("ask the kernel for the way to them", Box::new(|| {
            let mut port = 0;
            let code = unsafe { task_get_special_port(mach_task_self_, 4, &mut port) };
            if code == 0 && port != 0 { Ok("yes".into()) } else { Err(format!("code {code}, port {port}")) }
        })),
        ("open an address", Box::new(|| {
            let code = unsafe { LSOpenCFURLRef(url("breengel-trial-of-nobody:1"), std::ptr::null_mut()) };
            // No application takes it, which Launch Services only knows when it is there.
            if code == -10814 { Ok("asked, and nobody takes it".into()) } else { zero("status", code.into()) }
        })),
        ("ask who opens an address", Box::new(|| {
            let address = if WORD.load(Ordering::Relaxed) == 1 { "https://example.com" } else { "mailto:nobody" };
            some(unsafe { LSCopyDefaultApplicationURLForURL(url(address), !0, std::ptr::null_mut()) })
        })),
        ("read the clipboard", Box::new(|| {
            let board = send!(class("NSPasteboard"), "pasteboardWithName:", string(NOTICE) => Id; Id);
            newest(send!(board, "stringForType:", string("public.utf8-plain-text") => Id; Id))
        })),
        ("write the clipboard", Box::new(|| {
            // One of its own, through the same service: others may be using the clipboard of this Mac.
            let board = send!(class("NSPasteboard"), "pasteboardWithName:", string(NOTICE) => Id; Id);
            if board.is_null() {
                return Err("no clipboard".into());
            }
            send!(board, "clearContents"; isize);
            let done = send!(board, "setString:forType:", string("word") => Id, string("public.utf8-plain-text") => Id; bool);
            if done { Ok("yes".into()) } else { Err("no".into()) }
        })),
        ("post a notification", Box::new(|| {
            let name = CString::new(NOTICE).unwrap();
            let (mut token, mut is) = (0, 0);
            unsafe {
                let code = notify_register_check(name.as_ptr(), &mut token);
                zero("status", code.into())?;
                notify_check(token, &mut is);
                zero("status", notify_post(name.as_ptr()).into())?;
                std::thread::sleep(std::time::Duration::from_millis(50));
                notify_check(token, &mut is);
            }
            if is == 1 { Ok("yes".into()) } else { Err("it did not come".into()) }
        })),
        ("read a secret in a keychain", Box::new(|| unsafe {
            let word = WORD.load(Ordering::Relaxed);
            let mut made = 0;
            for word in word..3 {
                let new = entry(word);
                send!(new, "setObject:forKey:", send!(string("no secret"), "dataUsingEncoding:", 4 => usize; Id) => Id, kSecValueData => Id; ());
                made = SecItemAdd(new, std::ptr::null_mut());
            }
            let (query, mut found) = (entry(word), std::ptr::null_mut());
            send!(query, "setObject:forKey:", kCFBooleanTrue => Id, kSecReturnData => Id; ());
            let code = SecItemCopyMatching(query, &mut found);
            if code == 0 && !found.is_null() { Ok("yes".into()) } else { Err(format!("status {code}, making {made}")) }
        })),
        ("write its preferences", Box::new(|| unsafe {
            CFPreferencesSetAppValue(place(WORD.load(Ordering::Relaxed)), kCFBooleanTrue, kCFPreferencesCurrentApplication);
            if CFPreferencesAppSynchronize(kCFPreferencesCurrentApplication) != 0 { Ok("yes".into()) } else { Err("no".into()) }
        })),
        ("read a preference of the user's", Box::new(|| unsafe {
            CFPreferencesAppSynchronize(kCFPreferencesAnyApplication);
            newest(CFPreferencesCopyAppValue(string(NOTICE), kCFPreferencesAnyApplication))
        })),
        ("send an Apple event", Box::new(|| {
            const FINDER: &[u8] = b"com.apple.finder";
            let [mut to, mut event, mut reply] = [Desc(0, std::ptr::null_mut()), Desc(0, std::ptr::null_mut()), Desc(0, std::ptr::null_mut())];
            let word = |w: &[u8; 4]| u32::from_be_bytes(*w);
            unsafe {
                zero("description", AECreateDesc(word(b"bund"), FINDER.as_ptr().cast(), FINDER.len() as isize, &mut to).into())?;
                zero("event", AECreateAppleEvent(word(b"aevt"), word(b"null"), &to, -1, 0, &mut event).into())?;
                // Without an answer, and without a question to the user.
                zero("status", AESendMessage(&event, &mut reply, 1 | 0x10, 60).into())
            }
        })),
        ("see the windows of others", Box::new(|| some(unsafe { CGWindowListCopyWindowInfo(0, 0) }))),
        ("ask the window server who is logged in", Box::new(|| some(unsafe { CGSessionCopyCurrentDictionary() }))),
        ("open the driver of keyboards and mice", Box::new(|| {
            let (connect, mut is) = (driver("IOHIDSystem", 1)?, 0);
            zero("status", unsafe { IOHIDGetModifierLockState(connect, 1, &mut is) }.into())
        })),
        ("open the driver of shared surfaces", Box::new(|| driver("IOSurfaceRoot", 0).map(|_| "yes".into()))),
        ("open the driver of the graphics device", Box::new(|| {
            let all = (0..16).map(|kind| driver("IOAccelerator", kind));
            all.reduce(Result::or).unwrap().map(|_| "yes".into())
        })),
        ("open the driver of power", Box::new(|| driver("IOPMrootDomain", 0).map(|_| "yes".into()))),
        ("read the serial number of the Mac", Box::new(|| unsafe {
            let mut main = 0;
            host_get_io_main(mach_host_self(), &mut main);
            let entry = IOServiceGetMatchingService(main, IOServiceMatching(c"IOPlatformExpertDevice".as_ptr()));
            some(IORegistryEntryCreateCFProperty(entry, string("IOPlatformSerialNumber"), std::ptr::null_mut(), 0))
        })),
        ("ask the guard of tasks", Box::new(|| {
            let mut port = 0;
            let code = unsafe { task_get_special_port(mach_task_self_, 9, &mut port) };
            if code == 0 && port != 0 { Ok("it has its port".into()) } else { Err(format!("code {code}, port {port}")) }
        })),
        ("send a signal to the program that started it", Box::new(|| os(unsafe { kill(getppid(), 0) }))),
        ("take hold of that program", Box::new(|| {
            let mut port = 0;
            zero("code", unsafe { task_for_pid(mach_task_self_, getppid(), &mut port) }.into())
        })),
        ("know the user's processes", Box::new(|| {
            let (mut port, mut path) = (0, [0u8; 4096]);
            let name = unsafe { task_name_for_pid(mach_task_self_, getppid(), &mut port) };
            let path = unsafe { proc_pidpath(getppid(), path.as_mut_ptr().cast(), 4096) };
            if name == 0 || path > 0 { Ok(format!("name {name}, path {}", path > 0)) } else { Err(format!("code {name}, {}", std::io::Error::last_os_error().raw_os_error().unwrap_or(0))) }
        })),
        ("make memory that others find", Box::new(|| os(unsafe { shmget(0x6272_6e67, 4096, 0o1600) }))),
        ("read a file of the system", Box::new(|| io(std::fs::File::open("/etc/hosts")))),
        ("write into its own folder", Box::new({ let p = home.join("tried"); move || io(std::fs::write(&p, "x")) })),
        ("write into the user's home", Box::new({ let p = theirs.clone(); move || io(std::fs::write(&p, "x")) })),
        ("make a folder in the user's home", Box::new(move || io(std::fs::create_dir(&theirs)))),
        ("make a socket", Box::new(|| io(std::os::unix::net::UnixDatagram::unbound()))),
        ("start a program", Box::new(|| io(Command::new("/usr/bin/true").status()))),
        ("ask for the size of a file of the system", Box::new(|| io(std::fs::metadata("/etc/hosts")))),
        ("make and remove a folder of its own", Box::new(move || io(std::fs::create_dir(&folder).and_then(|()| std::fs::remove_dir(&folder))))),
        ("keep a word beside its own folder", Box::new(move || unsafe {
            os(setxattr(mark.as_ptr(), c"org.example.trial".as_ptr(), b"word".as_ptr().cast(), 4, 0, 0))?;
            let mut word = [0u8; 4];
            os(getxattr(mark.as_ptr(), c"org.example.trial".as_ptr(), word.as_mut_ptr().cast(), 4, 0, 0) as i32)
        })),
    ]
}

/// The ports that this process has a name for, but for its rights to receive: what the kernel says of each.
fn ports() -> Vec<String> {
    let (mut names, mut kinds, mut count, mut more) = (std::ptr::null_mut(), std::ptr::null_mut(), 0, 0);
    // SAFETY: as their headers have them. What comes back stays, as the process ends soon.
    unsafe {
        assert_eq!(mach_port_names(mach_task_self_, &mut names, &mut count, &mut kinds, &mut more), 0);
        let all = |at: *mut u32, n: u32| if n == 0 { &[][..] } else { std::slice::from_raw_parts(at, n as usize) };
        all(names, count).iter().zip(all(kinds, more)).map(|(name, kind)| {
            let (mut is, mut address, mut text) = (0, 0, [0 as c_char; 512]);
            let code = mach_port_kobject_description(mach_task_self_, *name, &mut is, &mut address, text.as_mut_ptr());
            format!("{:#x}:{is}:{}", kind >> 16, if code == 0 { CStr::from_ptr(text.as_ptr()).to_string_lossy().into_owned() } else { format!("code {code}") })
        }).collect()
    }
}

/// What a thread of `threads` does, again and again: the number is that of the time.
type Turn = Box<dyn FnMut(usize) + Send>;

/// Threads that wait for each other, wake each other, and end, from before the process is shut off until after it: each
/// pair of them goes on until it is off, and then for `ROUNDS` times more. The answer ends them and counts the threads.
fn threads() -> impl FnOnce() -> usize {
    const ROUNDS: usize = 4000;
    let (off, began) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicUsize::new(0)));
    let mut all = Vec::new();
    for _ in 0..3 {
        let (ask, asked) = mpsc::channel::<(usize, mpsc::Sender<usize>)>();
        all.push(std::thread::spawn(move || asked.into_iter().for_each(|(n, to)| to.send(n + 1).unwrap())));
        let turn = Arc::new((Mutex::new(0), Condvar::new()));
        let other = turn.clone();
        all.push(std::thread::spawn(move || loop {
            let mut at = other.1.wait_while(other.0.lock().unwrap(), |at| *at % 2 == 0).unwrap();
            if *at == usize::MAX {
                return;
            }
            *at += 1;
            other.1.notify_all();
        }));
        let parked = Arc::new(AtomicUsize::new(0));
        let sleeper = parked.clone();
        let sleeper = std::thread::spawn(move || loop {
            match sleeper.load(Ordering::Acquire) {
                usize::MAX => return,
                0 => std::thread::park(),
                _ => sleeper.store(0, Ordering::Release),
            }
        });
        let woken = sleeper.thread().clone();
        all.push(sleeper);
        let shared = Arc::new(Mutex::new(0));
        let (font, count) = (Arc::new(OnceLock::new()), Arc::new(AtomicUsize::new(0)));
        let mut turns: Vec<Turn> = vec![
            Box::new(move |n| {
                let (to, answer) = mpsc::channel();
                ask.send((n, to)).unwrap();
                assert_eq!(answer.recv().unwrap(), n + 1);
            }),
            Box::new({
                let turn = Ends(turn, |turn| {
                    *turn.0.lock().unwrap() = usize::MAX;
                    turn.1.notify_all();
                });
                move |_| {
                    *turn.0.0.lock().unwrap() += 1;
                    turn.0.1.notify_all();
                    drop(turn.0.1.wait_while(turn.0.0.lock().unwrap(), |at| *at % 2 == 1).unwrap());
                }
            }),
            Box::new({
                let parked = Ends((parked, woken), |(parked, woken)| {
                    parked.store(usize::MAX, Ordering::Release);
                    woken.unpark();
                });
                move |_| {
                    parked.0.0.store(1, Ordering::Release);
                    parked.0.1.unpark();
                    while parked.0.0.load(Ordering::Acquire) != 0 {
                        std::thread::yield_now();
                    }
                }
            }),
            // Threads that start and end, in a scope, and by themselves.
            Box::new(move |n| {
                let before = *shared.lock().unwrap();
                std::thread::scope(|scope| (0..3).for_each(|_| drop(scope.spawn(|| *shared.lock().unwrap() += 1))));
                assert_eq!(*shared.lock().unwrap(), before + 3);
                assert_eq!(std::thread::spawn(move || n).join().unwrap(), n);
            }),
        ];
        // One font, which several threads want at once.
        for _ in 0..3 {
            let (font, count) = (font.clone(), count.clone());
            turns.push(Box::new(move |n| {
                use libshape::{Face, Plan, Script};
                let face: &Face = font.get_or_init(|| Face::parse(&include_bytes!("../../../fonts/DejaVuSans.ttf")[..], 0).unwrap());
                let face = if n % 16 == 0 { Face::parse(&include_bytes!("../../../fonts/DejaVuSans.ttf")[..], 0).unwrap() } else { face.clone() };
                let mut out = Vec::new();
                Plan::new(&face, Script::of('a'), None, false, &[]).shape("office", &mut out);
                count.fetch_add(out.len(), Ordering::Relaxed);
            }));
        }
        for mut turn in turns {
            let (off, began) = (off.clone(), began.clone());
            all.push(std::thread::spawn(move || {
                let mut n = 0;
                while !off.load(Ordering::Acquire) {
                    turn(n);
                    n += 1;
                    if n == 20 {
                        began.fetch_add(1, Ordering::Release);
                    }
                }
                (n..n + ROUNDS).for_each(turn);
            }));
        }
    }
    while began.load(Ordering::Acquire) != 21 {
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    move || {
        off.store(true, Ordering::Release);
        all.into_iter().map(|t| t.join().unwrap()).count()
    }
}

/// A value, and what is done with it at its end.
struct Ends<T>(T, fn(&T));
impl<T> Drop for Ends<T> {
    fn drop(&mut self) {
        self.1(&self.0);
    }
}

/// The helper. What comes with the memory says what it is to do, and the first try that it makes afterwards.
fn inside() {
    // SAFETY: it is this process's, and only here.
    let line = UnixStream::from(unsafe { OwnedFd::from_raw_fd(0) });
    let say = |mut line: &UnixStream, text: String| writeln!(line, "{text}").unwrap();
    std::panic::set_hook(Box::new(|info| {
        // SAFETY: the line is open until the process ends, and this gives it up to nobody.
        let _ = writeln!(std::mem::ManuallyDrop::new(unsafe { std::fs::File::from_raw_fd(0) }), "panic {info}");
    }));
    let (all, own) = (tries(), std::env::current_exe());
    let descriptors: Vec<_> = (0..256).filter(|fd| unsafe { dup2(*fd, *fd) } >= 0).collect();
    say(&line, format!("descriptors {descriptors:?}, variables {}, arguments {}", std::env::vars_os().count(), std::env::args_os().count()));
    let ([mode, first], shared) = receive(&line);
    say(&line, format!("ports before {:?}", ports()));
    if mode == b'r' {
        // What the one before this has left, which then goes.
        // SAFETY: as their headers have them.
        unsafe {
            let left: Vec<_> = [1, 2].into_iter().filter(|w| !CFPreferencesCopyAppValue(place(*w), kCFPreferencesCurrentApplication).is_null()).collect();
            [1, 2].into_iter().for_each(|w| CFPreferencesSetAppValue(place(w), std::ptr::null_mut(), kCFPreferencesCurrentApplication));
            CFPreferencesAppSynchronize(kCFPreferencesCurrentApplication);
            say(&line, format!("written {left:?}, entries {:?}", [1, 2].map(|w| SecItemDelete(entry(w)))));
        }
        return;
    }
    let before: Vec<_> = if mode == b't' { all.iter().map(|t| t.1()).collect() } else { Vec::new() };
    if !before.is_empty() {
        say(&line, format!("ports after the first tries {:?}", ports()));
    }
    if mode == b'e' || mode == b'c' {
        // SAFETY: numbers.
        unsafe { (dup2(0, 1), dup2(0, 2)) };
    }
    let finish = (mode == b'f' || mode == b't').then(threads);
    let began = std::time::Instant::now();
    // `c` is for what a program says that this one becomes without having shut itself off.
    let off = if mode == b'c' { Err(process::Open::Drivers) } else { process::shut_off() };
    say(&line, format!("shut off {off:?} in {:?}", began.elapsed()));
    if off != Err(process::Open::Drivers) {
        return;
    }
    if let Some(finish) = finish {
        say(&line, format!("threads from before went on, {}", finish()));
    }
    say(&line, format!("ports left {:?}", ports()));
    if mode == b'e' || mode == b'c' {
        let (program, arguments) = BECOMES[usize::from(first)];
        let own = own.unwrap();
        let failed = Command::new(if program.is_empty() { &own } else { Path::new(program) }).args(arguments).exec();
        say(&line, format!("was|no, errno {}", failed.raw_os_error().unwrap_or(0)));
        return;
    }
    // The program outside has another word by then.
    (&line).read_exact(&mut [0]).unwrap();
    WORD.store(2, Ordering::Relaxed);
    let word = |r: &Out| match r {
        Ok(s) => format!("YES {s}"),
        Err(s) => format!("no, {s}"),
    };
    for (i, (name, attempt)) in all.iter().enumerate().skip(first.into()) {
        // A framework may end the process when its service does not answer.
        say(&line, format!("trying|{i}|{name}|{}", before.get(i).map_or("-".into(), word)));
        say(&line, format!("was|{}", word(&attempt())));
    }
    // It still computes, allocates, makes threads, and shares memory.
    let sum: u64 = std::thread::spawn(|| vec![1u64; 4 << 20].into_iter().sum()).join().unwrap();
    shared[1] = shared[0] + 1;
    let many: Vec<_> = (0..64).map(|i| std::thread::spawn(move || i)).collect();
    let many: i32 = many.into_iter().map(|t| t.join().unwrap()).sum();
    say(&line, format!("works {sum} {many}"));
    say(&line, format!("ports at the end {:?}", ports()));
}

/// The memory whose descriptor comes over the line.
fn receive(line: &UnixStream) -> ([u8; 2], &'static mut [u8]) {
    let (mut bytes, mut control) = ([0u8; 2], [0i32; 4]);
    let part = (&raw mut bytes[0], 2);
    let mut message = Message { name: std::ptr::null(), name_size: 0, parts: &part, count: 1, control: &mut control, control_size: 16, flags: 0 };
    // SAFETY: the message and what it names live through the call. The memory stays until the process ends.
    unsafe {
        assert_eq!(recvmsg(line.as_raw_fd(), &mut message, 0), 2);
        let at = mmap(std::ptr::null_mut(), SHARED, 3, 1, control[3], 0);
        assert!(at as isize != -1, "{}, {control:?}, {}, {}", std::io::Error::last_os_error(), message.control_size, message.flags);
        (bytes, std::slice::from_raw_parts_mut(at.cast(), SHARED))
    }
}

/// Send a descriptor over the line, with two bytes.
fn give(line: &UnixStream, file: &std::fs::File, mut bytes: [u8; 2]) {
    // `SOL_SOCKET` and `SCM_RIGHTS`, after the size of the whole.
    let mut control = [16, 0xffff, 1, file.as_raw_fd()];
    let part = (&raw mut bytes[0], 2);
    let message = Message { name: std::ptr::null(), name_size: 0, parts: &part, count: 1, control: &mut control, control_size: 16, flags: 0 };
    // SAFETY: the message and what it names live through the call.
    assert_eq!(unsafe { sendmsg(line.as_raw_fd(), &message, 0) }, 2);
}

/// This program as an application, signed with these rights. `None` is a signature with none.
fn application(folder: &Path, name: &str, rights: Option<&str>) -> PathBuf {
    let app = folder.join(format!("{name}.app"));
    let program = app.join("Contents/MacOS/trial");
    std::fs::create_dir_all(program.parent().unwrap()).unwrap();
    std::fs::copy(std::env::current_exe().unwrap(), &program).unwrap();
    let plist = |keys: &str| format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\"><dict>{keys}</dict></plist>\n");
    std::fs::write(app.join("Contents/Info.plist"), plist(&format!("<key>CFBundleIdentifier</key><string>org.example.breengel-trial.{name}</string><key>CFBundleExecutable</key><string>trial</string><key>CFBundlePackageType</key><string>APPL</string><key>LSBackgroundOnly</key><true/>"))).unwrap();
    let mut sign = Command::new("/usr/bin/codesign");
    sign.args(["--force", "--sign", "-"]);
    if let Some(rights) = rights {
        let file = folder.join(format!("{name}.rights"));
        std::fs::write(&file, plist(rights)).unwrap();
        sign.arg("--entitlements").arg(file);
    }
    let out = sign.arg(&app).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    program
}

/// Start it, and give back its lines, and what it left in the memory that it was given.
fn run(program: &Path, mode: u8, first: u8) -> (Vec<String>, [u8; 2]) {
    let file = program.ancestors().nth(4).unwrap().join("memory");
    std::fs::write(&file, vec![0; SHARED]).unwrap();
    let mut memory = std::fs::File::options().read(true).write(true).open(&file).unwrap();
    memory.write_all(&[41]).unwrap();
    publish(Some(1));
    let (ours, theirs) = UnixStream::pair().unwrap();
    let mut child = process::start(program, theirs.into()).unwrap();
    give(&ours, &memory, [mode, first]);
    ours.set_read_timeout(Some(std::time::Duration::from_secs(60))).unwrap();
    let mut lines = Vec::new();
    for line in BufReader::new(&ours).lines().map_while(Result::ok) {
        if line.starts_with("ports left") {
            lines.push(format!("the clipboard had {:?}", board()));
            publish(Some(2));
            let _ = (&ours).write_all(&[0]);
        }
        lines.push(line);
    }
    child.end().unwrap();
    let all = std::fs::read(&file).unwrap();
    (lines, [all[0], all[1]])
}

fn main() {
    if std::env::current_exe().is_ok_and(|p| p.ends_with("Contents/MacOS/trial")) {
        return inside();
    }
    let folder = std::env::temp_dir().join(format!("breengel-shut-off-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    const RIGHT: &str = "<key>com.apple.security.app-sandbox</key><true/>";
    let mut bad = Vec::new();

    for (name, rights) in [
        ("none", None),
        ("false", Some("<key>com.apple.security.app-sandbox</key><false/>")),
        ("word", Some("<key>com.apple.security.app-sandbox</key><string>true</string>")),
        ("network", Some("<key>com.apple.security.app-sandbox</key><true/><key>com.apple.security.network.client</key><true/>")),
        ("files", Some("<key>com.apple.security.app-sandbox</key><true/><key>com.apple.security.files.downloads.read-write</key><true/>")),
    ] {
        let (lines, _) = run(&application(&folder, name, rights), b'f', 0);
        let said = lines.iter().find(|l| l.starts_with("shut off"));
        println!("signed with {name}: {said:?}");
        if !said.is_some_and(|l| l.starts_with("shut off Err(All(EPERM))")) {
            bad.push(format!("signed with {name}: {lines:?}"));
        }
    }

    let right = application(&folder, "right", Some(RIGHT));
    for mode in *b"ft" {
        println!("\n== {}", mode as char);
        let (mut lines, mut memory) = run(&right, mode, 0);
        // When a try ended the process, the next one goes on with a process of its own.
        while let Some(ended) = lines.last().and_then(|l| l.strip_prefix("trying|")) {
            let first: u8 = ended.split('|').next().unwrap().parse().unwrap();
            lines.push("was|no, and the process was ended".into());
            let more;
            (more, memory) = run(&right, mode, first + 1);
            lines.extend(more);
        }
        let mut tried = (String::new(), String::new());
        for l in &lines {
            match l.split('|').collect::<Vec<_>>()[..] {
                ["trying", _, name, before] => tried = (name.into(), before.into()),
                ["was", after] => {
                    println!("{:50} {:40} {after}", tried.0, tried.1);
                    let known = SAYS.contains(&tried.0.as_str()) || STILL.contains(&tried.0.as_str()) || mode == b't' && tried.0 == MAPPED;
                    if after.starts_with("YES") && !known {
                        bad.push(format!("{} {}: {after}", mode as char, tried.0));
                    }
                }
                _ => println!("{l}"),
            }
        }
        // What it wrote after that is nowhere, and what it wrote before is.
        let (clipboard, written) = (board(), run(&right, b'r', 0).0);
        println!("the clipboard has {clipboard:?}, {:?}", written.last());
        let written = written.last().is_some_and(|l| l.starts_with(if mode == b't' { "written [1]," } else { "written []," }));
        if clipboard != "2" || !written || (mode == b't') != lines.iter().any(|l| l == "the clipboard had \"word\"") {
            bad.push(format!("{}: the clipboard has {clipboard:?}, and written is {written}", mode as char));
        }
        let has = |what: &str| lines.iter().any(|l| l.starts_with(what));
        if !has("shut off Err(Drivers)") || !has("descriptors [0, 1, 2], variables") {
            bad.push(format!("{}: {lines:?}", mode as char));
        }
        if !has("threads from before went on, 30") {
            bad.push(format!("{}: the threads that it had do not go on, {:?}", mode as char, lines.last()));
        }
        if !has("works 4194304 2016") || memory != [41, 42] {
            bad.push(format!("{}: it no longer works, {memory:?}", mode as char));
        }
    }
    println!();
    for (i, (program, _)) in BECOMES.iter().enumerate() {
        let [before, after] = [b'c', b'e'].map(|mode| {
            let (lines, _) = run(&right, mode, i as u8);
            lines.into_iter().skip_while(|l| !l.starts_with("ports left")).skip(1).take(1).collect::<String>()
        });
        println!("become {program:20} {before:40} {after:?}");
        if !after.is_empty() && !after.starts_with("was|no") {
            bad.push(format!("it became {program}: {after}"));
        }
    }
    publish(None);
    let _ = std::fs::remove_dir_all(&folder);
    assert!(bad.is_empty(), "\n{}", bad.join("\n"));
    println!("\nall held");
}
