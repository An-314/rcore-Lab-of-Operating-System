//! Process management syscalls
use crate::config::PAGE_SIZE;
use crate::mm::{
    translated_byte_buffer, MapPermission, PTEFlags, PageTable, VirtAddr, VirtPageNum,
};
use crate::task::{
    change_program_brk, current_user_token, exit_current_and_run_next, get_syscall_count,
    suspend_current_and_run_next, with_current_memory_set_mut,
};
use crate::timer::get_time_us;
use core::mem;

#[repr(C)]
#[derive(Debug)]
pub struct TimeVal {
    pub sec: usize,
    pub usec: usize,
}

/// task exits and submit an exit code
pub fn sys_exit(_exit_code: i32) -> ! {
    trace!("kernel: sys_exit");
    exit_current_and_run_next();
    panic!("Unreachable in sys_exit!");
}

/// current task gives up resources for other tasks
pub fn sys_yield() -> isize {
    trace!("kernel: sys_yield");
    suspend_current_and_run_next();
    0
}

/// YOUR JOB: get time with second and microsecond
/// HINT: You might reimplement it with virtual memory management.
/// HINT: What if [`TimeVal`] is splitted by two pages ?

fn copy_to_user(token: usize, dst: *mut u8, src: &[u8]) -> bool {
    // copy src to dst in user space
    let mut bufs = translated_byte_buffer(token, dst as *const u8, src.len());
    let mut copied = 0;
    for b in bufs.iter_mut() {
        let n = core::cmp::min(b.len(), src.len() - copied);
        b[..n].copy_from_slice(&src[copied..copied + n]);
        copied += n;
    }
    copied == src.len()
}

pub fn sys_get_time(ts: *mut TimeVal, _tz: usize) -> isize {
    trace!("kernel: sys_get_time");
    // get time in microseconds
    let us = get_time_us();
    let tv = TimeVal {
        sec: us / 1_000_000,
        usec: us % 1_000_000,
    };
    let tv_bytes = unsafe {
        core::slice::from_raw_parts(&tv as *const _ as *const u8, mem::size_of::<TimeVal>())
    };

    // write TimeVal to user space
    if copy_to_user(current_user_token(), ts as *mut u8, tv_bytes) {
        0
    } else {
        -1
    }
}

/// TODO: Finish sys_trace to pass testcases
/// HINT: You might reimplement it with virtual memory management.
pub fn sys_trace(trace_request: usize, id: usize, data: usize) -> isize {
    trace!("kernel: sys_trace");

    match trace_request {
        // read memory at `id` (as *const u8). Return the byte, or -1 on fault.
        0 => {
            let token = current_user_token();
            let va = VirtAddr::from(id);
            let vpn = va.floor();
            let page_offset = va.page_offset();

            // translate virtual address to physical address
            let pt = PageTable::from_token(token);
            if let Some(pte) = pt.translate(vpn) {
                let flags = pte.flags();
                // U and R
                if flags.contains(PTEFlags::U) && flags.contains(PTEFlags::R) {
                    let ppn = pte.ppn();
                    let byte = ppn.get_bytes_array()[page_offset];
                    byte as isize
                } else {
                    -1
                }
            } else {
                -1
            }
        }

        // write memory at `id` (as *mut u8). Write low 8 bits of `data`. Return 0, or -1 on fault.
        1 => {
            let token = current_user_token();
            let va = VirtAddr::from(id);
            let vpn = va.floor();
            let page_off = va.page_offset();

            // translate virtual address to physical address
            let pt = PageTable::from_token(token);
            if let Some(pte) = pt.translate(vpn) {
                let flags = pte.flags();
                // U and W
                if flags.contains(PTEFlags::U) && flags.contains(PTEFlags::W) {
                    let ppn = pte.ppn();
                    ppn.get_bytes_array()[page_off] = (data & 0xFF) as u8;
                    0
                } else {
                    -1
                }
            } else {
                -1
            }
        }

        // get syscall count for id
        2 => get_syscall_count(id) as isize,

        _ => -1,
    }
}

// YOUR JOB: Implement mmap.

fn prot_to_perm(prot: usize) -> Option<MapPermission> {
    if prot & !0x7 != 0 {
        return None;
    }
    if (prot & 0x7) == 0 {
        return None;
    }
    // add permissions U R W X
    let mut perm = MapPermission::U;
    if (prot & 0x1) != 0 {
        perm |= MapPermission::R;
    }
    if (prot & 0x2) != 0 {
        perm |= MapPermission::W;
    }
    if (prot & 0x4) != 0 {
        perm |= MapPermission::X;
    }
    Some(perm)
}

fn round_up_len(len: usize) -> usize {
    // round up len to page size
    if len == 0 {
        0
    } else {
        ((len + PAGE_SIZE - 1) / PAGE_SIZE) * PAGE_SIZE
    }
}

pub fn sys_mmap(start: usize, len: usize, prot: usize) -> isize {
    trace!(
        "kernel: sys_mmap start={:#x} len={} prot={:#x}",
        start,
        len,
        prot
    );

    // parameter check
    if start % PAGE_SIZE != 0 {
        return -1;
    }
    let len_rounded = round_up_len(len);
    if len_rounded == 0 {
        return 0;
    }
    let perm = match prot_to_perm(prot) {
        Some(p) => p,
        None => return -1,
    };

    // insert mapped area
    let ok = with_current_memory_set_mut(|ms| {
        // calculate start_vpn and end_vpn
        let start_vpn = VirtAddr::from(start).floor();
        let end_vpn = VirtAddr::from(start + len_rounded).floor();

        // verify all pages are unmapped
        for vpn in (start_vpn.0..end_vpn.0).map(VirtPageNum) {
            if ms.translate(vpn).is_some() {
                return false;
            }
        }

        // insert framed area
        ms.insert_framed_area(
            VirtAddr::from(start),
            VirtAddr::from(start + len_rounded),
            perm,
        );
        true
    });

    if ok {
        0
    } else {
        -1
    }
}

// YOUR JOB: Implement munmap.
pub fn sys_munmap(start: usize, len: usize) -> isize {
    trace!("kernel: sys_munmap start={:#x} len={}", start, len);

    // parameter check
    if start % PAGE_SIZE != 0 {
        return -1;
    }
    let len_rounded = round_up_len(len);
    if len_rounded == 0 {
        return 0;
    }

    // check all pages are mapped
    let token = current_user_token();
    let mut pt = PageTable::from_token(token);
    let start_vpn = VirtAddr::from(start).floor();
    let end_vpn = VirtAddr::from(start + len_rounded).floor();

    // verify all pages are mapped
    for vpn in (start_vpn.0..end_vpn.0).map(VirtPageNum) {
        if pt.translate(vpn).is_none() {
            return -1;
        }
    }

    // unmap pages
    for vpn in (start_vpn.0..end_vpn.0).map(VirtPageNum) {
        pt.unmap(vpn);
    }

    0
}
/// change data segment size
pub fn sys_sbrk(size: i32) -> isize {
    trace!("kernel: sys_sbrk");
    if let Some(old_brk) = change_program_brk(size) {
        old_brk as isize
    } else {
        -1
    }
}
