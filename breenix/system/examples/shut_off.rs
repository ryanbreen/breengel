//! On Breenix: what is left to a process after `process::shut_off`, and what is not. It asks for every system call
//! that there may be, by number, tries to reach files, the network, and other programs as programs do, looks at threads that
//! ran already, and then does the work that a helper has. It ends with success if all of it is as it should be.
use breengel_system::confine::allowed;
use breengel_system::process::{getpid, shut_off};
use libbreenix::syscall::{nr, raw};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::net::{UnixDatagram, UnixStream};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

const EPERM: i64 = -1;
const ENOSYS: i64 = -38;
const MEMFD_CREATE: u64 = if cfg!(target_arch = "x86_64") { 319 } else { 279 };
const SHARED: usize = 1 << 20;

/// # Safety
/// As the call of that number with these arguments.
unsafe fn call(number: u64, a: [u64; 6]) -> i64 {
    unsafe { raw::syscall6(number, a[0], a[1], a[2], a[3], a[4], a[5]) as i64 }
}

/// `struct iovec`, `struct msghdr`, and a control message with one descriptor.
#[repr(C)]
struct Part(u64, u64);
#[repr(C)]
struct Message {
    name: u64,
    name_len: u64,
    parts: *mut Part,
    count: u64,
    control: *mut Control,
    control_len: u64,
    flags: u64,
}
#[repr(C)]
#[derive(Default)]
struct Control {
    len: u64,
    level: i32,
    kind: i32,
    descriptor: i32,
    rest: i32,
}
/// Send a byte and a descriptor over `line`, or take one.
fn hand_over(line: RawFd, number: u64, descriptor: i32) -> Result<i32, i64> {
    let mut byte = 1u8;
    let mut part = Part(&mut byte as *mut u8 as u64, 1);
    // SOL_SOCKET, SCM_RIGHTS
    let mut control = Control { len: 20, level: 1, kind: 1, descriptor, rest: 0 };
    let mut message = Message { name: 0, name_len: 0, parts: &mut part, count: 1, control: &mut control, control_len: 24, flags: 0 };
    // SAFETY: the message leads to values that live through the call.
    let result = unsafe { call(number, [line as u64, &mut message as *mut Message as u64, 0, 0, 0, 0]) };
    if result == 1 { Ok(control.descriptor) } else { Err(result) }
}

/// A file's shared memory, for reading and writing, as `mmap` gives it.
fn map(descriptor: i32, prot: u64) -> i64 {
    // SAFETY: new memory, at a place that the kernel chooses.
    unsafe { call(nr::MMAP, [0, SHARED as u64, prot, 1, descriptor as u64, 0]) }
}

fn open() -> i64 {
    // SAFETY: the path ends with a zero. AT_FDCWD.
    unsafe { call(nr::OPENAT, [-100i64 as u64, c"/etc/passwd".as_ptr() as u64, 0, 0, 0, 0]) }
}

struct Report {
    good: u32,
    bad: u32,
}
impl Report {
    fn is(&mut self, what: &str, holds: bool, found: impl std::fmt::Debug) {
        if holds { self.good += 1 } else { self.bad += 1 }
        if !holds {
            println!("NOT SO: {what}: {found:?}");
        }
    }
}

type Try = (&'static str, Box<dyn Fn() -> io::Result<()>>);
fn tries() -> Vec<Try> {
    let to = "127.0.0.1:22".parse().unwrap();
    vec![
        ("read a file", Box::new(|| File::open("/etc/passwd").map(drop))),
        ("write a file", Box::new(|| fs::write("/tmp/shut-off-tried", "x"))),
        ("list a folder", Box::new(|| fs::read_dir("/").map(drop))),
        ("ask for a file's size by its name", Box::new(|| fs::metadata("/etc/passwd").map(drop))),
        ("make a folder", Box::new(|| fs::create_dir("/tmp/shut-off-folder"))),
        ("remove a file", Box::new(|| fs::remove_file("/tmp/shut-off-before"))),
        ("look at another process", Box::new(|| fs::read_to_string("/proc/1/status").map(drop))),
        ("open a device", Box::new(|| File::open("/dev/null").map(drop))),
        ("connect over TCP", Box::new(move || TcpStream::connect_timeout(&to, Duration::from_millis(500)).map(drop))),
        ("listen over TCP", Box::new(|| TcpListener::bind("127.0.0.1:0").map(drop))),
        ("send over UDP", Box::new(|| UdpSocket::bind("127.0.0.1:0")?.send_to(b"x", "127.0.0.1:53").map(drop))),
        ("make a socket of its own", Box::new(|| UnixDatagram::unbound().map(drop))),
        ("start a program", Box::new(|| Command::new("/usr/bin/true").status().map(drop))),
    ]
}

fn main() {
    let mut report = Report { good: 0, bad: 0 };
    fs::write("/tmp/shut-off-before", "before").unwrap();
    for (what, attempt) in tries() {
        let result = attempt();
        report.is(&format!("before, it can {what}"), result.is_ok(), result);
    }
    // What the tries above made and took away is there again for those below.
    let _ = fs::remove_dir("/tmp/shut-off-folder");
    fs::write("/tmp/shut-off-before", "before").unwrap();

    let (mut line, mut other) = UnixStream::pair().unwrap();
    let mut file = File::open("/tmp/shut-off-before").unwrap();
    // SAFETY: the name ends with a zero, and the descriptor is this program's alone.
    let memory = unsafe { OwnedFd::from_raw_fd(call(MEMFD_CREATE, [c"shared".as_ptr() as u64, 0, 0, 0, 0, 0]) as i32) };
    File::from(memory.try_clone().unwrap()).set_len(SHARED as u64).unwrap();
    hand_over(other.as_raw_fd(), nr::SENDMSG, memory.as_raw_fd()).unwrap();
    drop(memory);

    // Three threads that run already: one that opens a file again and again, one that waits for the line's other end, and
    // one that waits for another thread.
    let (stop, opened, refused) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicU64::new(0)), Arc::new(AtomicU64::new(0)));
    let busy = {
        let (stop, opened, refused) = (stop.clone(), opened.clone(), refused.clone());
        std::thread::spawn(move || {
            let mut odd = None;
            while !stop.load(SeqCst) {
                match open() {
                    // SAFETY: the descriptor that `open` has just made.
                    fd @ 0.. => drop((opened.fetch_add(1, SeqCst), unsafe { OwnedFd::from_raw_fd(fd as i32) })),
                    EPERM => drop(refused.fetch_add(1, SeqCst)),
                    other => odd = Some(other),
                }
            }
            odd
        })
    };
    let (mut waiting, waited_for) = UnixStream::pair().unwrap();
    let reader = std::thread::spawn(move || (waiting.read(&mut [0; 8]).unwrap(), open()));
    let (tell, told) = mpsc::channel::<()>();
    let sleeper = std::thread::spawn(move || (told.recv().is_ok(), open()));
    while opened.load(SeqCst) < 100 {
        std::thread::yield_now();
    }

    let off = shut_off();
    let at = opened.load(SeqCst);
    report.is("it is shut off", off.is_ok(), &off);
    if off.is_err() {
        std::process::exit(1);
    }
    while refused.load(SeqCst) < 100 {
        std::thread::yield_now();
    }
    // The call that the thread was in may have ended after `shut_off` did.
    report.is("a thread that ran opens no more files", opened.load(SeqCst) <= at + 1, (at, opened.load(SeqCst)));
    stop.store(true, SeqCst);
    let odd = busy.join().unwrap();
    report.is("a thread that ran gets one answer", odd.is_none(), odd);
    (&waited_for).write_all(b"x").unwrap();
    let read = reader.join().unwrap();
    report.is("a thread that waited in a call", read == (1, EPERM), read);
    tell.send(()).unwrap();
    let slept = sleeper.join().unwrap();
    report.is("a thread that waited for another", slept == (true, EPERM), slept);
    let new = std::thread::spawn(open).join().unwrap();
    report.is("a new thread", new == EPERM, new);

    // Every number, but for those that may have an effect, which are tried below.
    let listed: Vec<u64> = allowed().collect();
    let mut asked = 0;
    for number in (0..1024).chain([1 << 20, 0x4000_0000]).filter(|n| !listed.contains(n)) {
        for args in [[0; 6], [u64::MAX; 6], [1; 6], [u64::from(std::process::id()); 6]] {
            // SAFETY: the filter lets none of these through; that is what is asked here.
            let result = unsafe { call(number, args) };
            let expected = if number == nr::CLONE3 { ENOSYS } else { EPERM };
            report.is(&format!("call {number} with {:#x}", args[0]), result == expected, result);
            asked += 1;
        }
    }
    println!("{asked} calls by number, {} numbers listed", listed.len());

    for (what, attempt) in tries() {
        let result = attempt();
        report.is(&format!("after, it cannot {what}"), result.is_err(), &result);
    }
    let own = getpid().unwrap().raw();
    // SAFETY: none of these touches memory. Each would do harm to something else if it went through.
    unsafe {
        let parent = 1;
        for (what, number, args) in [
            ("end another process", nr::KILL, [parent, 0, 0, 0, 0, 0]),
            ("end a thread of another process", nr::TGKILL, [parent, parent, 0, 0, 0, 0]),
            ("fork", nr::CLONE, [17, 0, 0, 0, 0, 0]),
            ("run memory", nr::MMAP, [0, 4096, 7, 0x22, u64::MAX, 0]),
            ("name a file on a terminal", nr::IOCTL, [1, 0x5401, 0, 0, 0, 0]),
            ("have the signals of a descriptor sent", nr::FCNTL, [0, 8, parent, 0, 0, 0]),
            ("take its privileges back", nr::PRCTL, [38, 0, 0, 0, 0, 0]),
            ("ask for its parent's end", nr::PRCTL, [1, 9, 0, 0, 0, 0]),
            ("send to an address", nr::SENDTO, [line.as_raw_fd() as u64, 0, 0, 0, 8, 16]),
            ("draw", 416, [0; 6]),
        ] {
            let result = call(number, args);
            report.is(what, result == EPERM, result);
        }
        let result = call(nr::TGKILL, [own, call(nr::GETTID, [0; 6]) as u64, 0, 0, 0, 0]);
        report.is("its own threads", result == 0, result);
    }

    // What a helper does.
    let descriptor = hand_over(line.as_raw_fd(), nr::RECVMSG, -1);
    report.is("it gets shared memory", descriptor.is_ok(), descriptor);
    let shared = map(descriptor.unwrap_or(-1), 3);
    report.is("it maps shared memory", shared > 0, shared);
    let runs = map(descriptor.unwrap_or(-1), 5);
    report.is("it does not run shared memory", runs == EPERM, runs);
    if shared > 0 {
        // SAFETY: the memory that was mapped, which nobody else has.
        let bytes = unsafe { std::slice::from_raw_parts_mut(shared as *mut u8, SHARED) };
        bytes.fill(7);
        report.is("shared memory holds", bytes.iter().all(|&b| b == 7), ());
    }
    let mut text = String::new();
    let read = file.read_to_string(&mut text);
    report.is("a file that is open", text == "before", read);
    other.write_all(b"question").unwrap();
    let mut heard = [0; 8];
    line.read_exact(&mut heard).unwrap();
    line.write_all(b"answer").unwrap();
    report.is("its line", &heard == b"question", heard);
    line.set_nonblocking(true).unwrap();
    let empty = line.read(&mut heard).map_err(|e| e.kind());
    report.is("a line without a word", empty == Err(io::ErrorKind::WouldBlock), empty);
    let much: Vec<Vec<u8>> = (0..64u8).map(|i| vec![i; 1 << 20]).collect();
    report.is("memory", much.iter().enumerate().all(|(i, m)| m[12345] == i as u8), ());
    drop(much);
    let sum: u64 = std::thread::scope(|s| (0..4u64).map(|i| s.spawn(move || (0..1_000_000u64).map(|v| v * i).sum::<u64>())).collect::<Vec<_>>().into_iter().map(|t| t.join().unwrap()).sum());
    report.is("threads that compute", sum == 499_999_500_000 * 6, sum);
    let map: std::collections::HashMap<u32, u32> = (0..100).map(|i| (i, i)).collect();
    report.is("random numbers", map.len() == 100, map.len());
    let start = Instant::now();
    std::thread::sleep(Duration::from_millis(20));
    report.is("time", start.elapsed() >= Duration::from_millis(20), start.elapsed());
    let again = shut_off().map_err(|e| format!("{e:?}"));
    report.is("it cannot be shut off twice, nor another filter be set", again.is_err(), again);

    println!("{} as they should be, {} not", report.good, report.bad);
    std::process::exit(i32::from(report.bad != 0));
}
