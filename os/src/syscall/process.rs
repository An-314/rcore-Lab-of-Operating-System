//! Process management syscalls
use crate::config::PAGE_SIZE;
use alloc::sync::Arc;

use crate::{
    loader::get_app_data_by_name,
    mm::{
        translated_refmut, translated_str,
        {translated_byte_buffer, MapPermission, PTEFlags, PageTable, VirtAddr, VirtPageNum},
    },
    task::{
        add_task, current_task, current_user_token, exit_current_and_run_next, get_syscall_count,
        suspend_current_and_run_next, with_current_memory_set_mut,
    },
    timer::get_time_us,
};
use core::mem;

#[repr(C)]
#[derive(Debug)]
pub struct TimeVal {
    pub sec: usize,
    pub usec: usize,
}

/// task exits and submit an exit code
pub fn sys_exit(exit_code: i32) -> ! {
    trace!("kernel:pid[{}] sys_exit", current_task().unwrap().pid.0);
    exit_current_and_run_next(exit_code);
    panic!("Unreachable in sys_exit!");
}

/// current task gives up resources for other tasks
pub fn sys_yield() -> isize {
    trace!("kernel:pid[{}] sys_yield", current_task().unwrap().pid.0);
    suspend_current_and_run_next();
    0
}

pub fn sys_getpid() -> isize {
    trace!("kernel: sys_getpid pid:{}", current_task().unwrap().pid.0);
    current_task().unwrap().pid.0 as isize
}

pub fn sys_fork() -> isize {
    trace!("kernel:pid[{}] sys_fork", current_task().unwrap().pid.0);
    let current_task = current_task().unwrap();
    let new_task = current_task.fork();
    let new_pid = new_task.pid.0;
    // modify trap context of new_task, because it returns immediately after switching
    let trap_cx = new_task.inner_exclusive_access().get_trap_cx();
    // we do not have to move to next instruction since we have done it before
    // for child process, fork returns 0
    trap_cx.x[10] = 0;
    // add new task to scheduler
    add_task(new_task);
    new_pid as isize
}

pub fn sys_exec(path: *const u8) -> isize {
    trace!("kernel:pid[{}] sys_exec", current_task().unwrap().pid.0);
    let token = current_user_token();
    let path = translated_str(token, path);
    if let Some(data) = get_app_data_by_name(path.as_str()) {
        let task = current_task().unwrap();
        task.exec(data);
        0
    } else {
        -1
    }
}

/// If there is not a child process whose pid is same as given, return -1.
/// Else if there is a child process but it is still running, return -2.
pub fn sys_waitpid(pid: isize, exit_code_ptr: *mut i32) -> isize {
    trace!(
        "kernel::pid[{}] sys_waitpid [{}]",
        current_task().unwrap().pid.0,
        pid
    );
    let task = current_task().unwrap();
    // find a child process

    // ---- access current PCB exclusively
    let mut inner = task.inner_exclusive_access();
    if !inner
        .children
        .iter()
        .any(|p| pid == -1 || pid as usize == p.getpid())
    {
        return -1;
        // ---- release current PCB
    }
    let pair = inner.children.iter().enumerate().find(|(_, p)| {
        // ++++ temporarily access child PCB exclusively
        p.inner_exclusive_access().is_zombie() && (pid == -1 || pid as usize == p.getpid())
        // ++++ release child PCB
    });
    if let Some((idx, _)) = pair {
        let child = inner.children.remove(idx);
        // confirm that child will be deallocated after being removed from children list
        assert_eq!(Arc::strong_count(&child), 1);
        let found_pid = child.getpid();
        // ++++ temporarily access child PCB exclusively
        let exit_code = child.inner_exclusive_access().exit_code;
        // ++++ release child PCB
        *translated_refmut(inner.memory_set.token(), exit_code_ptr) = exit_code;
        found_pid as isize
    } else {
        -2
    }
    // ---- release current PCB automatically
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
            if ms.is_mapped_vpn(vpn) {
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

    let ok = with_current_memory_set_mut(|ms| {
        // verify all pages are mapped
        if !ms.range_mapped(VirtAddr::from(start), VirtAddr::from(start + len_rounded)) {
            return false;
        }

        // unmap framed area
        ms.unmap_framed_area(VirtAddr::from(start), VirtAddr::from(start + len_rounded));
        true
    });

    if ok {
        0
    } else {
        -1
    }
}

/// change data segment size
pub fn sys_sbrk(size: i32) -> isize {
    trace!("kernel:pid[{}] sys_sbrk", current_task().unwrap().pid.0);
    if let Some(old_brk) = current_task().unwrap().change_program_brk(size) {
        old_brk as isize
    } else {
        -1
    }
}

/// YOUR JOB: Implement spawn.
/// HINT: fork + exec =/= spawn
pub fn sys_spawn(_path: *const u8) -> isize {
    trace!(
        "kernel:pid[{}] sys_spawn NOT IMPLEMENTED",
        current_task().unwrap().pid.0
    );
    -1
}

// YOUR JOB: Set task priority.
pub fn sys_set_priority(_prio: isize) -> isize {
    trace!(
        "kernel:pid[{}] sys_set_priority NOT IMPLEMENTED",
        current_task().unwrap().pid.0
    );
    -1
}
