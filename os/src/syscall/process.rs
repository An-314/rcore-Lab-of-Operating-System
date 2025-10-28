//! Process management syscalls
use crate::mm::{translated_byte_buffer, PTEFlags, PageTable, VirtAddr};
use crate::task::{
    change_program_brk, current_user_token, exit_current_and_run_next, get_syscall_count,
    suspend_current_and_run_next,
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
pub fn sys_mmap(_start: usize, _len: usize, _port: usize) -> isize {
    trace!("kernel: sys_mmap NOT IMPLEMENTED YET!");
    -1
}

// YOUR JOB: Implement munmap.
pub fn sys_munmap(_start: usize, _len: usize) -> isize {
    trace!("kernel: sys_munmap NOT IMPLEMENTED YET!");
    -1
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
