//! The filter of `process::shut_off`, run here as the kernel runs it: for the number of every system call that there
//! may be, and for the arguments that decide.
use breengel_system::confine::{allowed, filter, Step, AND, ANSWER, ARCH, END, EQUAL, LOAD, NO, YES};
use breengel_system::confine::{CLOCK_GETRES, CLOCK_NANOSLEEP, SCHED_GETAFFINITY};
use libbreenix::syscall::nr;

const PID: u32 = 4711;
const EPERM: u32 = NO | 1;
const ENOSYS: u32 = NO | 38;

/// The answer to a call, by seccomp(2): the filter reads the words of `struct seccomp_data`.
fn answer(filter: &[Step], arch: u32, number: u64, args: [u64; 6]) -> u32 {
    let mut data = [0u32; 16];
    (data[0], data[1]) = (number as u32, arch);
    for (i, arg) in args.iter().enumerate() {
        (data[4 + 2 * i], data[5 + 2 * i]) = (*arg as u32, (*arg >> 32) as u32);
    }
    let (mut at, mut a) = (0, 0);
    loop {
        let step = filter[at];
        at += 1;
        match step.code {
            LOAD => a = data[step.k as usize / 4],
            AND => a &= step.k,
            EQUAL => at += usize::from(if a == step.k { step.yes } else { step.no }),
            ANSWER => return step.k,
            code => panic!("the filter has no step {code:#x}"),
        }
    }
}
fn ask(number: u64, args: [u64; 6]) -> u32 {
    answer(&filter(PID), ARCH, number, args)
}

#[test]
fn every_call_that_is_not_listed_is_refused() {
    let (filter, listed) = (filter(PID), allowed().collect::<Vec<_>>());
    assert!(filter.len() < 4096, "seccomp(2) takes no more");
    for number in (0..4096).chain([0x4000_0000, 0x7fff_ffff, 0xffff_ffff]) {
        for args in [[0; 6], [u64::MAX; 6], [1; 6], [u64::from(PID); 6]] {
            let answer = answer(&filter, ARCH, number, args);
            if number == nr::CLONE3 {
                assert_eq!(answer, ENOSYS);
            } else if !listed.contains(&number) {
                assert_eq!(answer, EPERM, "call {number} with {args:x?}");
            }
        }
    }
    for number in [nr::OPENAT, nr::SOCKET, nr::CONNECT, nr::KILL, nr::EXEC, nr::SPAWN, nr::SECCOMP, nr::SENDMSG, 416] {
        assert!(!listed.contains(&number), "{number}");
    }
    // The numbers of another table, as a program of 32 bits has them.
    assert_eq!(answer(&filter, ARCH ^ 1, nr::READ, [0; 6]), END);
}

#[test]
fn an_argument_decides_where_a_call_does_several_things() {
    let with = |arg: usize, value: u64| {
        let mut args = [0; 6];
        args[arg] = value;
        args
    };
    // mmap and mprotect: reading and writing, and not running.
    for call in [nr::MMAP, nr::MPROTECT] {
        for (prot, expected) in [(0, YES), (1, YES), (3, YES), (4, EPERM), (5, EPERM), (7, EPERM), (1 << 32 | 4, EPERM)] {
            assert_eq!(ask(call, with(2, prot)), expected, "{call} with {prot:#x}");
        }
    }
    // clone: a thread, as the C library makes it, with one flag less or more. fork is SIGCHLD alone.
    let thread = 0x100 | 0x200 | 0x400 | 0x800 | 0x1_0000 | 0x4_0000 | 0x8_0000 | 0x20_0000 | 0x100_0000;
    assert_eq!(ask(nr::CLONE, with(0, thread)), YES);
    for bit in (0..32).map(|bit| 1u64 << bit) {
        let needed = bit & (0x100 | 0x800 | 0x1_0000) != 0;
        let free = bit & (thread | 0x10_0000) != 0;
        assert_eq!(ask(nr::CLONE, with(0, thread ^ bit)), if free && !needed { YES } else { EPERM }, "clone without or with {bit:#x}");
    }
    assert_eq!(ask(nr::CLONE, with(0, 17)), EPERM);
    // sendto: on a line, and to no address.
    assert_eq!(ask(nr::SENDTO, with(4, 0)), YES);
    assert_eq!(ask(nr::SENDTO, with(4, 0x7000)), EPERM);
    assert_eq!(ask(nr::SENDTO, with(4, 1 << 32)), EPERM);
    // Signals: to its own threads. Not to another process, nor to all.
    assert_eq!(ask(nr::TGKILL, with(0, PID.into())), YES);
    for pid in [0, 1, u64::from(PID) + 1, u64::MAX] {
        assert_eq!(ask(nr::TGKILL, with(0, pid)), EPERM);
    }
    // Requests by number.
    let some = |call, arg: usize, good: &[u64]| {
        for value in (0..0x6000).chain([1024, 1025, 1026, 1030, 1033, u64::from(u32::MAX)]) {
            assert_eq!(ask(call, with(arg, value)), if good.contains(&value) { YES } else { EPERM }, "{call} with {value:#x}");
        }
    };
    some(nr::FCNTL, 1, &[0, 1, 2, 3, 4, 1030]);
    some(nr::IOCTL, 1, &[0x5421, 0x541b]);
    some(nr::PRCTL, 0, &[15, 16, 21, 39]);
    some(SCHED_GETAFFINITY, 0, &[0]);
    // futex: to wait and to wake. Not those that look for the thread whose number is in the word: 6, 7, 8, and 13.
    some(nr::FUTEX, 1, &[0, 1, 9, 128, 129, 137, 265, 393]);
    // The clocks that are everybody's or the caller's own. The number of any other is made from that of a process or a
    // thread, and is negative in the 32 bits that the kernel reads, whatever the other 32 are.
    for call in [nr::CLOCK_GETTIME, CLOCK_GETRES, CLOCK_NANOSLEEP] {
        some(call, 0, &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 11]);
        for clock in [0, 1, PID, PID + 1, 0x3f_ffff].into_iter().flat_map(|of| (0..8).map(move |kind| !of << 3 | kind)) {
            for argument in [u64::from(clock), clock as i32 as u64, 1 << 32 | u64::from(clock)] {
                assert_eq!(ask(call, with(0, argument)), EPERM, "{call} with {argument:#x}");
            }
        }
    }
}
