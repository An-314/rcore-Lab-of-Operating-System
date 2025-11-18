//! Process management syscalls
//!
use crate::config::PAGE_SIZE;
use alloc::sync::Arc;

use crate::{
    fs::{open_file, OpenFlags},
    mm::{
        translated_refmut, translated_str,
        {translated_byte_buffer, MapPermission, VirtAddr, VirtPageNum},
    },
    task::{
        add_task, current_task, current_user_token, exit_current_and_run_next,
        suspend_current_and_run_next, TaskControlBlock,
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

pub fn sys_exit(exit_code: i32) -> ! {
    trace!("kernel:pid[{}] sys_exit", current_task().unwrap().pid.0);
    exit_current_and_run_next(exit_code);
    panic!("Unreachable in sys_exit!");
}

pub fn sys_yield() -> isize {
    //trace!("kernel: sys_yield");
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
    if let Some(app_inode) = open_file(path.as_str(), OpenFlags::RDONLY) {
        let all_data = app_inode.read_all();
        let task = current_task().unwrap();
        task.exec(all_data.as_slice());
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

    // get memory set of current task
    let task = current_task().unwrap();
    let mut inner = task.inner_exclusive_access();
    let ms = &mut inner.memory_set;

    // check whether the area is already mapped
    let start_vpn = VirtAddr::from(start).floor();
    let end_vpn = VirtAddr::from(start + len_rounded).floor();
    for vpn in (start_vpn.0..end_vpn.0).map(VirtPageNum) {
        if ms.is_mapped_vpn(vpn) {
            return -1;
        }
    }

    // map framed area
    ms.insert_framed_area(
        VirtAddr::from(start),
        VirtAddr::from(start + len_rounded),
        perm,
    );
    0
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

    // get memory set of current task
    let task = current_task().unwrap();
    let mut inner = task.inner_exclusive_access();
    let ms = &mut inner.memory_set;

    // check whether the area is mapped
    if !ms.range_mapped(VirtAddr::from(start), VirtAddr::from(start + len_rounded)) {
        return -1;
    }

    // remove area
    ms.unmap_framed_area(VirtAddr::from(start), VirtAddr::from(start + len_rounded));
    0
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
pub fn sys_spawn(path: *const u8) -> isize {
    trace!("kernel:pid[{}] sys_spawn", current_task().unwrap().pid.0);

    // read path from user space
    let token = crate::task::current_user_token();
    let path = translated_str(token, path);

    // find app data by name
    let app_inode = match open_file(path.as_str(), OpenFlags::RDONLY) {
        Some(inode) => inode,
        None => {
            return -1;
        }
    };
    let data = app_inode.read_all();

    // create new task control block
    let child = Arc::new(TaskControlBlock::new(data.as_slice()));
    let new_pid = child.getpid();

    // set parent-child relationship
    {
        let parent = current_task().unwrap();
        {
            child.inner_exclusive_access().parent = Some(Arc::downgrade(&parent));
        }
        parent.inner_exclusive_access().children.push(child.clone());
    }

    // add task to scheduler
    add_task(child);

    new_pid as isize
}

// YOUR JOB: Set task priority.
pub fn sys_set_priority(prio: isize) -> isize {
    trace!(
        "kernel:pid[{}] sys_set_priority prio={}",
        current_task().unwrap().pid.0,
        prio
    );
    // parameter check
    if prio < crate::config::MIN_PRIO {
        return -1;
    }
    let task = current_task().unwrap();
    let mut inner = task.inner_exclusive_access();
    // set priority
    match inner.set_priority(prio) {
        Some(p) => p,
        None => -1,
    }
}
