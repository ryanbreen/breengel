//! Whether bytes belong to the program itself: tables that are uploaded as built in must.

unsafe extern "C" {
    static mach_task_self_: u32;
    fn mach_vm_region(task: u32, address: *mut u64, size: *mut u64, flavor: i32, info: *mut i32, count: *mut u32, object: *mut u32) -> i32;
}

/// Whether nothing can write to `bytes`, as it is with a program's constants.
pub fn read_only(bytes: &[u8]) -> bool {
    const BASIC_INFO_64: i32 = 9;
    const WRITE: i32 = 2;
    let (mut at, end) = (bytes.as_ptr() as u64, bytes.as_ptr() as u64 + bytes.len() as u64);
    while at < end {
        // struct vm_region_basic_info_64: nine words, and the protection is the first.
        let (mut start, mut size, mut info, mut count, mut object) = (at, 0u64, [0i32; 9], 9u32, 0u32);
        // SAFETY: a question about this task's own memory, with room for the answer.
        let refused = unsafe {
            mach_vm_region(mach_task_self_, &mut start, &mut size, BASIC_INFO_64, info.as_mut_ptr(), &mut count, &mut object)
        };
        if refused != 0 || start > at || info[0] & WRITE != 0 {
            return false;
        }
        at = start + size;
    }
    true
}

/// As `read_only`, for the rows and for the list of them.
pub fn static_rows(rows: &[&[u8]]) -> bool {
    // SAFETY: the list's own memory, as bytes: a pointer and a length have no gaps.
    let list = unsafe { core::slice::from_raw_parts(rows.as_ptr().cast::<u8>(), size_of_val(rows)) };
    read_only(list) && rows.iter().all(|row| read_only(row))
}
