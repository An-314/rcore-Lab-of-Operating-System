use crate::sync::{Condvar, Mutex, MutexBlocking, MutexSpin, Semaphore};
use crate::task::{
    block_current_and_run_next, current_process, current_task, ProcessControlBlockInner,
};
use crate::timer::{add_timer, get_time_ms};
use alloc::collections::VecDeque;
use alloc::sync::Arc;
use alloc::vec;

const EDEAD: isize = -(0xDEAD as isize);

fn current_tid() -> usize {
    let task = current_task().unwrap();
    let tid = {
        let inner = task.inner_exclusive_access();
        inner.res.as_ref().unwrap().tid
    };
    tid
}
/// sleep syscall
pub fn sys_sleep(ms: usize) -> isize {
    trace!(
        "kernel:pid[{}] tid[{}] sys_sleep",
        current_task().unwrap().process.upgrade().unwrap().getpid(),
        current_task()
            .unwrap()
            .inner_exclusive_access()
            .res
            .as_ref()
            .unwrap()
            .tid
    );
    let expire_ms = get_time_ms() + ms;
    let task = current_task().unwrap();
    add_timer(expire_ms, task);
    block_current_and_run_next();
    0
}
/// mutex create syscall
pub fn sys_mutex_create(blocking: bool) -> isize {
    trace!(
        "kernel:pid[{}] tid[{}] sys_mutex_create",
        current_task().unwrap().process.upgrade().unwrap().getpid(),
        current_task()
            .unwrap()
            .inner_exclusive_access()
            .res
            .as_ref()
            .unwrap()
            .tid
    );
    let process = current_process();
    let mutex: Option<Arc<dyn Mutex>> = if !blocking {
        Some(Arc::new(MutexSpin::new()))
    } else {
        Some(Arc::new(MutexBlocking::new()))
    };
    let mut process_inner = process.inner_exclusive_access();
    if let Some(id) = process_inner
        .mutex_list
        .iter()
        .enumerate()
        .find(|(_, item)| item.is_none())
        .map(|(id, _)| id)
    {
        process_inner.mutex_list[id] = mutex;
        while process_inner.mutex_owner.len() <= id {
            process_inner.mutex_owner.push(None);
            process_inner.mutex_is_blocking.push(false);
            process_inner.mutex_wait_queue.push(VecDeque::new());
        }
        process_inner.mutex_is_blocking[id] = blocking;
        process_inner.mutex_owner[id] = None;
        process_inner.mutex_wait_queue[id].clear();
        id as isize
    } else {
        process_inner.mutex_list.push(mutex);
        process_inner.mutex_list.len() as isize - 1
    }
}
/// mutex lock syscall
pub fn sys_mutex_lock(mutex_id: usize) -> isize {
    trace!(
        "kernel:pid[{}] tid[{}] sys_mutex_lock",
        current_task().unwrap().process.upgrade().unwrap().getpid(),
        current_task()
            .unwrap()
            .inner_exclusive_access()
            .res
            .as_ref()
            .unwrap()
            .tid
    );
    let tid = current_tid();
    let process = current_process();

    let (mutex, _blocking, _need_check, _already_free) = {
        let mut pi = process.inner_exclusive_access();
        if mutex_id >= pi.mutex_list.len() || pi.mutex_list[mutex_id].is_none() {
            return -1;
        }
        while pi.mutex_waiting.len() <= tid {
            pi.mutex_waiting.push(None);
        }
        while pi.mutex_owner.len() <= mutex_id {
            pi.mutex_owner.push(None);
            pi.mutex_is_blocking.push(false);
            pi.mutex_wait_queue.push(VecDeque::new());
        }
        let mutex = Arc::clone(pi.mutex_list[mutex_id].as_ref().unwrap());
        let blocking = pi.mutex_is_blocking[mutex_id];
        let already_free = pi.mutex_owner[mutex_id].is_none();
        let need_check = pi.deadlock_detect_enabled && !already_free;
        if already_free {
            pi.mutex_owner[mutex_id] = Some(tid);
        } else {
            // will wait -> Need
            pi.mutex_waiting[tid] = Some(mutex_id);
            if blocking {
                pi.mutex_wait_queue[mutex_id].push_back(tid);
            }
            if need_check && !mutex_is_safe(&pi) {
                // rollback
                pi.mutex_waiting[tid] = None;
                if blocking {
                    let _ = pi.mutex_wait_queue[mutex_id].pop_back();
                }
                return EDEAD;
            }
        }
        (mutex, blocking, need_check, already_free)
    };
    mutex.lock();
    let mut pi = process.inner_exclusive_access();
    if tid < pi.mutex_waiting.len() {
        pi.mutex_waiting[tid] = None;
    }
    pi.mutex_owner[mutex_id] = Some(tid);
    0
}
/// mutex unlock syscall
pub fn sys_mutex_unlock(mutex_id: usize) -> isize {
    trace!(
        "kernel:pid[{}] tid[{}] sys_mutex_unlock",
        current_task().unwrap().process.upgrade().unwrap().getpid(),
        current_task()
            .unwrap()
            .inner_exclusive_access()
            .res
            .as_ref()
            .unwrap()
            .tid
    );
    let _tid = current_tid();
    let process = current_process();
    let (mutex, _blocking) = {
        let mut pi = process.inner_exclusive_access();
        if mutex_id >= pi.mutex_list.len() || pi.mutex_list[mutex_id].is_none() {
            return -1;
        }
        while pi.mutex_owner.len() <= mutex_id {
            pi.mutex_owner.push(None);
            pi.mutex_is_blocking.push(false);
            pi.mutex_wait_queue.push(VecDeque::new());
        }
        let mutex = Arc::clone(pi.mutex_list[mutex_id].as_ref().unwrap());
        let blocking = pi.mutex_is_blocking[mutex_id];
        if blocking {
            if let Some(next) = pi.mutex_wait_queue[mutex_id].pop_front() {
                pi.mutex_owner[mutex_id] = Some(next);
                if next < pi.mutex_waiting.len() {
                    pi.mutex_waiting[next] = None;
                }
            } else {
                pi.mutex_owner[mutex_id] = None;
            }
        } else {
            pi.mutex_owner[mutex_id] = None;
        }
        (mutex, blocking)
    };
    mutex.unlock();
    0
}
/// semaphore create syscall
pub fn sys_semaphore_create(res_count: usize) -> isize {
    trace!(
        "kernel:pid[{}] tid[{}] sys_semaphore_create",
        current_task().unwrap().process.upgrade().unwrap().getpid(),
        current_task()
            .unwrap()
            .inner_exclusive_access()
            .res
            .as_ref()
            .unwrap()
            .tid
    );
    let process = current_process();
    let mut process_inner = process.inner_exclusive_access();
    let id = if let Some(id) = process_inner
        .semaphore_list
        .iter()
        .enumerate()
        .find(|(_, item)| item.is_none())
        .map(|(id, _)| id)
    {
        process_inner.semaphore_list[id] = Some(Arc::new(Semaphore::new(res_count)));
        id
    } else {
        process_inner
            .semaphore_list
            .push(Some(Arc::new(Semaphore::new(res_count))));
        process_inner.semaphore_list.len() - 1
    };
    while process_inner.sem_total.len() <= id {
        process_inner.sem_total.push(0);
        process_inner.sem_wait_queue.push(VecDeque::new());
        for row in process_inner.sem_allocation.iter_mut() {
            row.push(0);
        }
    }
    process_inner.sem_total[id] = res_count;
    process_inner.sem_wait_queue[id].clear();
    for row in process_inner.sem_allocation.iter_mut() {
        row[id] = 0;
    }
    id as isize
}
/// semaphore up syscall
pub fn sys_semaphore_up(sem_id: usize) -> isize {
    trace!(
        "kernel:pid[{}] tid[{}] sys_semaphore_up",
        current_task().unwrap().process.upgrade().unwrap().getpid(),
        current_task()
            .unwrap()
            .inner_exclusive_access()
            .res
            .as_ref()
            .unwrap()
            .tid
    );
    let tid = current_tid();
    let process = current_process();
    let sem = {
        let mut pi = process.inner_exclusive_access();
        if sem_id >= pi.semaphore_list.len() || pi.semaphore_list[sem_id].is_none() {
            return -1;
        }
        let sem_len = pi.sem_total.len();
        while pi.sem_allocation.len() <= tid {
            pi.sem_allocation.push(vec![0; sem_len]);
        }
        if pi.sem_allocation[tid].len() < sem_len {
            pi.sem_allocation[tid].resize(sem_len, 0);
        }

        if pi.sem_allocation[tid][sem_id] > 0 {
            pi.sem_allocation[tid][sem_id] -= 1;
        }
        if sem_id < pi.sem_wait_queue.len() {
            if let Some(wtid) = pi.sem_wait_queue[sem_id].pop_front() {
                if wtid < pi.sem_waiting.len() {
                    pi.sem_waiting[wtid] = None;
                }
                let sem_len = pi.sem_total.len();
                while pi.sem_allocation.len() <= wtid {
                    pi.sem_allocation.push(vec![0; sem_len]);
                }
                if pi.sem_allocation[wtid].len() < sem_len {
                    pi.sem_allocation[wtid].resize(sem_len, 0);
                }
                pi.sem_allocation[wtid][sem_id] += 1;
            }
        }

        Arc::clone(pi.semaphore_list[sem_id].as_ref().unwrap())
    };
    sem.up();
    0
}
/// semaphore down syscall
pub fn sys_semaphore_down(sem_id: usize) -> isize {
    trace!(
        "kernel:pid[{}] tid[{}] sys_semaphore_down",
        current_task().unwrap().process.upgrade().unwrap().getpid(),
        current_task()
            .unwrap()
            .inner_exclusive_access()
            .res
            .as_ref()
            .unwrap()
            .tid
    );
    let tid = current_tid();
    let process = current_process();
    let sem = {
        let mut pi = process.inner_exclusive_access();
        if sem_id >= pi.semaphore_list.len() || pi.semaphore_list[sem_id].is_none() {
            return -1;
        }
        while pi.sem_waiting.len() <= tid {
            pi.sem_waiting.push(None);
        }
        let sem_len = pi.sem_total.len();
        if pi.sem_allocation.len() <= tid {
            pi.sem_allocation.resize_with(tid + 1, || vec![0; sem_len]);
        }
        if pi.sem_allocation[tid].len() < sem_len {
            pi.sem_allocation[tid].resize(sem_len, 0);
        }
        let sem = Arc::clone(pi.semaphore_list[sem_id].as_ref().unwrap());
        let avail = sem_available(&pi, sem_id);
        if avail > 0 {
            pi.sem_allocation[tid][sem_id] += 1;
        } else {
            pi.sem_waiting[tid] = Some(sem_id);
            if sem_id >= pi.sem_wait_queue.len() {
                while pi.sem_total.len() <= sem_id {
                    pi.sem_total.push(0);
                    pi.sem_wait_queue.push(VecDeque::new());
                    for row in pi.sem_allocation.iter_mut() {
                        row.push(0);
                    }
                }
            }
            pi.sem_wait_queue[sem_id].push_back(tid);

            if pi.deadlock_detect_enabled && !sem_is_safe(&pi) {
                // rollback
                pi.sem_waiting[tid] = None;
                let _ = pi.sem_wait_queue[sem_id].pop_back();
                return EDEAD;
            }
        }
        sem
    };
    sem.down();
    let mut pi = process.inner_exclusive_access();
    if tid < pi.sem_waiting.len() {
        pi.sem_waiting[tid] = None;
    }
    0
}
/// condvar create syscall
pub fn sys_condvar_create() -> isize {
    trace!(
        "kernel:pid[{}] tid[{}] sys_condvar_create",
        current_task().unwrap().process.upgrade().unwrap().getpid(),
        current_task()
            .unwrap()
            .inner_exclusive_access()
            .res
            .as_ref()
            .unwrap()
            .tid
    );
    let process = current_process();
    let mut process_inner = process.inner_exclusive_access();
    let id = if let Some(id) = process_inner
        .condvar_list
        .iter()
        .enumerate()
        .find(|(_, item)| item.is_none())
        .map(|(id, _)| id)
    {
        process_inner.condvar_list[id] = Some(Arc::new(Condvar::new()));
        id
    } else {
        process_inner
            .condvar_list
            .push(Some(Arc::new(Condvar::new())));
        process_inner.condvar_list.len() - 1
    };
    id as isize
}
/// condvar signal syscall
pub fn sys_condvar_signal(condvar_id: usize) -> isize {
    trace!(
        "kernel:pid[{}] tid[{}] sys_condvar_signal",
        current_task().unwrap().process.upgrade().unwrap().getpid(),
        current_task()
            .unwrap()
            .inner_exclusive_access()
            .res
            .as_ref()
            .unwrap()
            .tid
    );
    let process = current_process();
    let process_inner = process.inner_exclusive_access();
    let condvar = Arc::clone(process_inner.condvar_list[condvar_id].as_ref().unwrap());
    drop(process_inner);
    condvar.signal();
    0
}
/// condvar wait syscall
pub fn sys_condvar_wait(condvar_id: usize, mutex_id: usize) -> isize {
    trace!(
        "kernel:pid[{}] tid[{}] sys_condvar_wait",
        current_task().unwrap().process.upgrade().unwrap().getpid(),
        current_task()
            .unwrap()
            .inner_exclusive_access()
            .res
            .as_ref()
            .unwrap()
            .tid
    );
    let process = current_process();
    let process_inner = process.inner_exclusive_access();
    let condvar = Arc::clone(process_inner.condvar_list[condvar_id].as_ref().unwrap());
    let mutex = Arc::clone(process_inner.mutex_list[mutex_id].as_ref().unwrap());
    drop(process_inner);
    condvar.wait(mutex);
    0
}
/// enable deadlock detection syscall
fn mutex_is_safe(pi: &ProcessControlBlockInner) -> bool {
    let m = pi.mutex_owner.len();
    let n = pi.tasks.len();
    let mut work = vec![0usize; m];
    for j in 0..m {
        work[j] = if pi.mutex_owner[j].is_none() { 1 } else { 0 };
    }
    let mut finish = vec![true; n];
    for i in 0..n {
        if pi.tasks[i].is_some() {
            finish[i] = false;
        }
    }
    loop {
        let mut progressed = false;
        for i in 0..n {
            if finish[i] {
                continue;
            }
            let need = pi.mutex_waiting.get(i).copied().flatten();
            let can_run = match need {
                None => true,
                Some(mid) => work.get(mid).copied().unwrap_or(0) >= 1,
            };
            if can_run {
                for j in 0..m {
                    if pi.mutex_owner[j] == Some(i) {
                        work[j] += 1;
                    }
                }
                finish[i] = true;
                progressed = true;
            }
        }
        if !progressed {
            break;
        }
    }
    for i in 0..n {
        if pi.tasks[i].is_some() && !finish[i] {
            return false;
        }
    }
    true
}

fn sem_is_safe(pi: &ProcessControlBlockInner) -> bool {
    let m = pi.sem_total.len();
    let n = pi.tasks.len();
    let mut work = pi.sem_total.clone();
    for row in pi.sem_allocation.iter() {
        for j in 0..m {
            work[j] = work[j].saturating_sub(*row.get(j).unwrap_or(&0));
        }
    }
    let mut finish = vec![true; n];
    for i in 0..n {
        if pi.tasks[i].is_some() {
            finish[i] = false;
        }
    }
    loop {
        let mut progressed = false;
        for i in 0..n {
            if finish[i] {
                continue;
            }
            let need = pi.sem_waiting.get(i).copied().flatten();
            let can_run = match need {
                None => true,
                Some(sid) => work.get(sid).copied().unwrap_or(0) >= 1,
            };
            if can_run {
                if let Some(row) = pi.sem_allocation.get(i) {
                    for j in 0..m {
                        work[j] += row.get(j).copied().unwrap_or(0);
                    }
                }
                finish[i] = true;
                progressed = true;
            }
        }
        if !progressed {
            break;
        }
    }
    for i in 0..n {
        if pi.tasks[i].is_some() && !finish[i] {
            return false;
        }
    }
    true
}

fn sem_available(pi: &ProcessControlBlockInner, sem_id: usize) -> usize {
    let total = *pi.sem_total.get(sem_id).unwrap_or(&0);
    let mut used = 0usize;
    for row in pi.sem_allocation.iter() {
        used += *row.get(sem_id).unwrap_or(&0);
    }
    total.saturating_sub(used)
}

/// YOUR JOB: Implement deadlock detection, but might not all in this syscall
pub fn sys_enable_deadlock_detect(enabled: usize) -> isize {
    trace!("kernel: sys_enable_deadlock_detect {}", enabled);
    if enabled != 0 && enabled != 1 {
        return -1;
    }
    let process = current_process();
    let mut pi = process.inner_exclusive_access();
    pi.deadlock_detect_enabled = enabled == 1;
    0
}
