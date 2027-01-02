//! Shut this process off from files, the network, and other programs, for good: a filter of system calls, as
//! seccomp(2) takes it, and `no_new_privs` of prctl(2). `ALLOWED` is all that is left. Every other call ends with
//! `EPERM` and does nothing, among them each call that a later kernel gains.

use libbreenix::errno::Errno;
use libbreenix::error::Error;
use libbreenix::process::{getpid, PR_SET_NO_NEW_PRIVS};
use libbreenix::syscall::{nr, raw};

use crate::shared::open::Open;

/// What is asked of a call's arguments, which are numbered from 0. All of it has to hold.
#[derive(Clone, Copy)]
enum If {
    /// The argument is one of these numbers.
    Is(usize, &'static [u32]),
    /// The argument has none of these bits.
    Without(usize, u32),
    /// The argument has all of these bits.
    With(usize, u32),
    /// The argument is a pointer to nothing.
    Null(usize),
    /// The argument is this process's number.
    Own(usize),
}
use If::{Is, Null, Own, With, Without};

const PROT_EXEC: u32 = 4;

/// clone(2)'s flags: those that a thread has, and those that it may have besides. None is a process, a namespace, a
/// descriptor, or a tracer.
const THREAD: u32 = 0x100 | 0x800 | 0x1_0000; // CLONE_VM, CLONE_SIGHAND, CLONE_THREAD
const OF_THREADS: u32 = THREAD | 0x200 | 0x400 | 0x4_0000 | 0x8_0000 | 0x10_0000 | 0x20_0000 | 0x100_0000;

/// The clocks that are everybody's or the caller's own: CLOCK_REALTIME (0) to CLOCK_BOOTTIME_ALARM (9), and CLOCK_TAI.
/// Every other number is made from that of a process or a thread, whose processor time it would give. The kernel reads
/// 32 bits of it.
const CLOCKS: &[u32] = &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 11];
/// What the thread library, the allocator, and the clock of windows ask of futex(2), by the 32 bits that the kernel reads:
/// FUTEX_WAIT, FUTEX_WAKE, and FUTEX_WAIT_BITSET, each also with FUTEX_PRIVATE_FLAG (128), and the last with
/// FUTEX_CLOCK_REALTIME (256) too. Not among them: the operations with priority inheritance, which say whether the thread
/// lives whose number is in the lock. So a PTHREAD_PRIO_INHERIT mutex that is contended does not work here.
const LOCKS: &[u32] = &[128, 129, 137, 0, 1, 9, 265, 393];
/// F_DUPFD, F_GETFD, F_SETFD, F_GETFL, F_SETFL, and F_DUPFD_CLOEXEC. Not among them: locks, leases, and who gets the
/// signals of a descriptor.
const DESCRIPTOR: &[u32] = &[0, 1, 2, 3, 4, 1030];
/// FIONBIO and FIONREAD.
const OF_A_LINE: &[u32] = &[0x5421, 0x541B];
/// PR_SET_NAME, PR_GET_NAME, PR_GET_SECCOMP, and PR_GET_NO_NEW_PRIVS.
const OF_A_THREAD: &[u32] = &[15, 16, 21, 39];

// Numbers that libbreenix has no name for (the crate libc's).
pub const CLOCK_GETRES: u64 = of(229, 114);
pub const CLOCK_NANOSLEEP: u64 = of(230, 115);
const GETTIMEOFDAY: u64 = of(96, 169);
pub const SCHED_GETAFFINITY: u64 = of(204, 123);
const RESTART_SYSCALL: u64 = of(219, 128);
const PREADV: u64 = of(295, 69);
const PWRITEV: u64 = of(296, 70);
const RSEQ: u64 = of(334, 293);
const fn of(x86_64: u64, aarch64: u64) -> u64 {
    if cfg!(target_arch = "x86_64") { x86_64 } else { aarch64 }
}

/// Every call that a process may still make, and with which arguments. Those that are made most come first.
///
/// None of them tells of another process or thread. Those that take the number of one are held to the process itself
/// (`tgkill`, `sched_getaffinity`, the clocks, and `futex`), or are not here: `kill`, `tkill`, `pidfd_open`,
/// `prlimit64`, `getpriority`, `get_robust_list`, `membarrier`, the rest of `sched_*`, and the like.
const ALLOWED: &[(u64, &[If])] = &[
    // What it has open: reading, writing, and waiting. `sendto` with an address, and `sendmsg`, which may have one
    // and may hand a descriptor on, are not here. A descriptor may come in, such as shared memory,
    // so whoever holds the other end sends only what this process may have.
    (nr::FUTEX, &[Is(1, LOCKS)]),
    (nr::READ, &[]),
    (nr::WRITE, &[]),
    (nr::PPOLL, &[]),
    (nr::RECVMSG, &[]),
    (nr::RECVFROM, &[]),
    (nr::SENDTO, &[Null(4)]),
    (nr::READV, &[]),
    (nr::WRITEV, &[]),
    (nr::PREAD64, &[]),
    (nr::PWRITE64, &[]),
    (PREADV, &[]),
    (PWRITEV, &[]),
    (nr::LSEEK, &[]),
    (nr::FSTAT, &[]),
    (nr::CLOSE, &[]),
    (nr::SHUTDOWN, &[]),
    (nr::DUP, &[]),
    (nr::DUP3, &[]),
    (nr::FCNTL, &[Is(1, DESCRIPTOR)]),
    (nr::IOCTL, &[Is(1, OF_A_LINE)]),
    (nr::PSELECT6, &[]),
    (nr::EPOLL_PWAIT, &[]),
    (nr::EPOLL_CTL, &[]),
    // Memory, none of which can become a program.
    (nr::MMAP, &[Without(2, PROT_EXEC)]),
    (nr::MPROTECT, &[Without(2, PROT_EXEC)]),
    (nr::MUNMAP, &[]),
    (nr::MREMAP, &[]),
    (nr::MADVISE, &[]),
    (nr::BRK, &[]),
    // Time, and random numbers.
    (nr::CLOCK_GETTIME, &[Is(0, CLOCKS)]),
    (CLOCK_GETRES, &[Is(0, CLOCKS)]),
    (GETTIMEOFDAY, &[]),
    (nr::NANOSLEEP, &[]),
    (CLOCK_NANOSLEEP, &[Is(0, CLOCKS)]),
    (nr::GETRANDOM, &[]),
    // Its own threads.
    (nr::CLONE, &[With(0, THREAD), Without(0, !OF_THREADS)]),
    (nr::SET_ROBUST_LIST, &[]),
    (nr::SET_TID_ADDRESS, &[]),
    (RSEQ, &[]),
    (nr::GETPID, &[]),
    (nr::GETTID, &[]),
    (nr::YIELD, &[]),
    (SCHED_GETAFFINITY, &[Is(0, &[0])]),
    (nr::PRCTL, &[Is(0, OF_A_THREAD)]),
    // Its own signals, and its end.
    (nr::SIGPROCMASK, &[]),
    (nr::SIGACTION, &[]),
    (nr::SIGRETURN, &[]),
    (nr::SIGALTSTACK, &[]),
    (RESTART_SYSCALL, &[]),
    (nr::TGKILL, &[Own(0)]),
    (nr::EXIT, &[]),
    (nr::EXIT_GROUP, &[]),
];

/// The older forms of some of these, which only x86-64 has.
#[cfg(target_arch = "x86_64")]
const OLDER: &[(u64, &[If])] = &[(nr::POLL, &[]), (nr::SELECT, &[]), (nr::DUP2, &[]), (nr::EPOLL_WAIT, &[])];
#[cfg(not(target_arch = "x86_64"))]
const OLDER: &[(u64, &[If])] = &[];

/// bpf(4)'s `struct bpf_insn`, which is seccomp(2)'s `struct sock_filter`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Step {
    pub code: u16,
    pub yes: u8,
    pub no: u8,
    pub k: u32,
}
/// Take a word of `struct seccomp_data`, the steps to take after a comparison, and the answer.
pub const LOAD: u16 = 0x20;
pub const AND: u16 = 0x54;
pub const EQUAL: u16 = 0x15;
pub const ANSWER: u16 = 0x06;
/// SECCOMP_RET_ALLOW, SECCOMP_RET_ERRNO, and SECCOMP_RET_KILL_PROCESS.
pub const YES: u32 = 0x7fff_0000;
pub const NO: u32 = 0x0005_0000;
pub const END: u32 = 0x8000_0000;
/// AUDIT_ARCH_X86_64 and AUDIT_ARCH_AARCH64.
pub const ARCH: u32 = if cfg!(target_arch = "x86_64") { 0xc000_003e } else { 0xc000_00b7 };

const fn step(code: u16, k: u32) -> Step {
    Step { code, yes: 0, no: 0, k }
}

/// The low and the high word of an argument. The kernel's calls take the numbers and the flags that `ALLOWED` asks about as 32
/// bits, or refuse what has more.
fn low(arg: usize) -> Step {
    step(LOAD, 16 + 8 * arg as u32)
}
fn high(arg: usize) -> Step {
    step(LOAD, 20 + 8 * arg as u32)
}

/// The steps that one condition takes. They go on behind the last one if it holds, and to an answer of `NO` if not.
fn steps(condition: If, pid: u32, out: &mut Vec<Step>) {
    let refuse = step(ANSWER, NO | Errno::EPERM as u32);
    let equal = |k: u32| [Step { code: EQUAL, yes: 1, no: 0, k }, refuse];
    match condition {
        Is(arg, numbers) => {
            out.push(low(arg));
            // Each number leads over the rest, and over the answer.
            out.extend(numbers.iter().enumerate().map(|(i, &k)| Step { code: EQUAL, yes: (numbers.len() - i) as u8, no: 0, k }));
            out.push(refuse);
        }
        Without(arg, bits) => {
            out.extend([low(arg), step(AND, bits)]);
            out.extend(equal(0));
        }
        With(arg, bits) => {
            out.extend([low(arg), step(AND, bits)]);
            out.extend(equal(bits));
        }
        Null(arg) => {
            for word in [low(arg), high(arg)] {
                out.push(word);
                out.extend(equal(0));
            }
        }
        Own(arg) => {
            out.push(low(arg));
            out.extend(equal(pid));
        }
    }
}

/// The filter for the process with that number.
pub fn filter(pid: u32) -> Vec<Step> {
    let mut all = vec![step(LOAD, 4), Step { code: EQUAL, yes: 1, no: 0, k: ARCH }, step(ANSWER, END), step(LOAD, 0)];
    for &(number, conditions) in ALLOWED.iter().chain(OLDER) {
        let mut own = Vec::new();
        for &condition in conditions {
            steps(condition, pid, &mut own);
        }
        own.push(step(ANSWER, YES));
        all.push(Step { code: EQUAL, yes: 0, no: own.len() as u8, k: number as u32 });
        all.extend(own);
    }
    // libbreenix takes this answer for a kernel without clone3, whose flags a filter cannot read, and makes the
    // thread with clone.
    all.extend([Step { code: EQUAL, yes: 0, no: 1, k: nr::CLONE3 as u32 }, step(ANSWER, NO | Errno::ENOSYS as u32)]);
    all.push(step(ANSWER, NO | Errno::EPERM as u32));
    all
}

/// The numbers of the calls that the filter lets through with some arguments.
pub fn allowed() -> impl Iterator<Item = u64> {
    ALLOWED.iter().chain(OLDER).map(|call| call.0)
}

/// seccomp(2)'s `struct sock_fprog`.
#[repr(C)]
struct Program {
    len: u16,
    steps: *const Step,
}

/// From here on this process, with all the threads that it has and will have, can compute, take memory, and use the
/// descriptors that it holds: read, write, and wait for them. It opens no file, no socket, and no device, starts no
/// program, reaches no other process, and cannot ask whether one is there. Nothing undoes it.
///
/// A descriptor that somebody sends over a socket that it holds is its own from then on, as shared memory is meant to
/// be. So whoever holds the other end must send only what this process may have.
///
/// A call that another thread is in when this is made goes on to its end.
///
/// It says `Ok` or `Open::All`. After the latter the process can do what it could before, but it gets no more
/// privileges from a program that it starts. The error is `ESRCH` for a thread that has a filter of its own, and
/// `EINVAL` from a kernel that cannot give the filter to threads that already run.
pub fn shut_off() -> Result<(), Open> {
    set().map_err(|Error::Os(e)| Open::All(e))
}

fn set() -> Result<(), Error> {
    const SET_MODE_FILTER: u64 = 1;
    /// All threads get the filter, or none does, and then the error is ESRCH.
    const TSYNC: u64 = 1 | 16;
    let steps = filter(getpid()?.raw() as u32);
    let program = Program { len: steps.len() as u16, steps: steps.as_ptr() };
    // SAFETY: this call takes numbers alone.
    let result = unsafe { raw::syscall5(nr::PRCTL, PR_SET_NO_NEW_PRIVS as u64, 1, 0, 0, 0) };
    Error::from_syscall(result as i64)?;
    // SAFETY: the kernel copies the steps, which live through the call.
    let result = unsafe { raw::syscall3(nr::SECCOMP, SET_MODE_FILTER, TSYNC, &program as *const Program as u64) };
    Error::from_syscall(result as i64).map(|_| ())
}
