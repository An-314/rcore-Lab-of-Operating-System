# Lab Report 5

## 编程作业：死锁检测

> 目前的 mutex 和 semaphore 相关的系统调用不会分析资源的依赖情况，用户程序可能出现死锁。 我们希望在系统中加入死锁检测机制，当发现可能发生死锁时拒绝对应的资源获取请求。 一种检测死锁的算法如下：
> 定义如下三个数据结构：
> - 可利用资源向量 Available ：含有 m 个元素的一维数组，每个元素代表可利用的某一类资源的数目， 其初值是该类资源的全部可用数目，其值随该类资源的分配和回收而动态地改变。 Available[j] = k，表示第 j 类资源的可用数量为 k。
> - 分配矩阵 Allocation：n * m 矩阵，表示每类资源已分配给每个线程的资源数。 Allocation[i,j] = g，则表示线程 i 当前己分得第 j 类资源的数量为 g。
> - 需求矩阵 Need：n * m 的矩阵，表示每个线程还需要的各类资源数量。 Need[i,j] = d，则表示线程 i 还需要第 j 类资源的数量为 d 。
> 算法运行过程如下：
> 1. 设置两个向量: 工作向量 Work，表示操作系统可提供给线程继续运行所需的各类资源数目，它含有 m 个元素。初始时，Work = Available ；结束向量 Finish，表示系统是否有足够的资源分配给线程， 使之运行完成。初始时 Finish[0..n-1] = false，表示所有线程都没结束；当有足够资源分配给线程时， 设置 Finish[i] = true。
> 2. 从线程集合中找到一个能满足下述条件的线程
> ```rust
> Finish[i] == false;
> Need[i,j] <= Work[j];
> ```
> 若找到，执行步骤 3，否则执行步骤 4。
> 
> 3. 当线程 thr[i] 获得资源后，可顺利执行，直至完成，并释放出分配给它的资源，故应执行:
> ```rust
> Work[j] = Work[j] + Allocation[i, j];
> Finish[i] = true;
> ```
> 跳转回步骤2
> 
> 4. 如果 Finish[0..n-1] 都为 true，则表示系统处于安全状态；否则表示系统处于不安全状态，即出现死锁。
> 
> 出于兼容性和灵活性考虑，我们允许进程按需开启或关闭死锁检测功能。为此我们将实现一个新的系统调用： `sys_enable_deadlock_detect` 。
>
> __enable_deadlock_detect：__
> - syscall ID: 469
> - 功能：为当前进程启用或禁用死锁检测功能。
> - C 接口： `int enable_deadlock_detect(int is_enable)`
> - Rust 接口： `fn enable_deadlock_detect(is_enable: i32) -> i32`
> - 参数：
>   - is_enable: 为 1 表示启用死锁检测， 0 表示禁用死锁检测。
> - 说明：
>   - 开启死锁检测功能后， `mutex_lock` 和 `semaphore_down` 如果检测到死锁， 应拒绝相应操作并返回 -0xDEAD (十六进制值)。
>   - 简便起见可对 mutex 和 semaphore 分别进行检测，无需考虑二者 (以及 waittid 等) 混合使用导致的死锁。
> -返回值：如果出现了错误则返回 -1，否则返回 0。
> - 可能的错误
>   - 参数不合法
>   - 死锁检测开启失败

### 实现思路

#### 核心思想：在“可能阻塞”之前做安全性检测

`MutexBlocking::lock()` / `Semaphore::down()` 可能触发 `block_current_and_run_next()`，因此死锁检测必须发生在真正进入等待之前：
- 若资源当前可立即获得
    - 直接执行 lock / down
    - 在 syscall 返回前更新 Allocation
    - 无需进行死锁检测
- 若资源当前不可用（会进入等待）
    - 记录 Need（线程正在等待的资源）
    - 将线程加入对应 wait_queue（仅对阻塞型资源）
    - 若启用死锁检测，运行安全性检测算法
        - 安全：允许进入阻塞（真正调用 lock/down）
        - 不安全：撤销 Need / wait_queue 修改，直接返回 -0xDEAD

#### Available / Allocation / Need

用更简洁的数据结构完成等价表达：
- **Need**
    - mutex：`mutex_waiting[tid] = Some(mutex_id)`：线程 tid 正在等待某 mutex
    - semaphore：`sem_waiting[tid] = Some(sem_id)`：线程 tid 正在等待某 semaphore
- **Allocation**
  - mutex：`mutex_owner[mutex_id] = Some(tid)` 表示该 mutex 当前持有者（互斥资源数量为 1）
  - semaphore：`sem_allocation[tid][sem_id]` 表示线程 tid 持有的信号量单位数
- **Available**
  - mutex：`owner == None` 时为 1，否则 0
  - semaphore：`sem_total[sem_id] - Σ_i sem_allocation[i][sem_id]`

#### 按进程管理

死锁检测是 进程级可选功能，同步原语对象本身也按进程管理，因此所有检测状态统一放入 `ProcessControlBlockInner`：

- 开关：
    - `deadlock_detect_enabled: bool`
- mutex 追踪：
    - `mutex_owner`
    - `mutex_is_blocking`
    - `mutex_wait_queue`
    - `mutex_waiting`
- semaphore 追踪：
    - `sem_total`（仅用于资源类型数量与对齐，不参与 Available 计算）
    - `sem_allocation`
    - `sem_wait_queue`
    - `sem_waiting`

### 安全性检查（Work / Finish）

对 mutex/semaphore 分别实现一个 `is_safe(pi: &ProcessControlBlockInner) -> bool`：
- 初始化：
  - `Work = Available`
  - `Finish[i] = true` 若线程不存在（`tasks[i].is_none()`），否则 false
- 循环推进：
  - 找到某线程 i 满足：`Finish[i]==false && Need[i] <= Work`
  - 则认为其可完成并释放资源：`Work += Allocation[i]`，`Finish[i]=true`
  - 直到无法再推进
- 若存在某活线程 Finish 仍为 false，则系统不安全 → 判定死锁风险
Need/Allocation/Available 均由 PCB 中的轻量结构动态计算或映射得到。

### 修改内容汇总

#### `os/src/task/process.rs`

| 修改  | 内容                                                                            |
| --- | ----------------------------------------------------------------------------- |
| 新增  | `deadlock_detect_enabled: bool`                                               |
| 新增  | mutex 追踪：`mutex_owner / mutex_is_blocking / mutex_wait_queue / mutex_waiting` |
| 新增  | semaphore 追踪：`sem_total / sem_allocation / sem_wait_queue / sem_waiting`      |
| 初始化 | 在 `ProcessControlBlock::new` / `fork` 中对上述结构进行对齐初始化                           |

#### `os/src/syscall/thread.rs`

| 修改 | 内容                                                                          |
| -- | --------------------------------------------------------------------------- |
| 适配 | `sys_thread_create`：新线程创建后扩展 `sem_allocation / sem_waiting / mutex_waiting` |
| 适配 | `sys_waittid`：线程回收前清理该 tid 的 waiting / allocation，避免影响后续检测                  |

#### `os/src/syscall/sync.rs`

| 修改 | 内容                                                               |
| -- | ---------------------------------------------------------------- |
| 实现 | `sys_enable_deadlock_detect`：参数检查并设置进程级检测开关             |
| 新增 | `mutex_is_safe` / `sem_is_safe` 两套安全性检测函数                        |
| 修改 | `sys_mutex_lock`：资源不可用时写 Need → 检测 → 不安全返回 `-0xDEAD`             |
| 修改 | `sys_mutex_unlock`：blocking mutex 使用 wait_queue + handoff        |
| 修改 | `sys_semaphore_down`：仅在真实会阻塞时记录 Need 并检测                         |
| 修改 | `sys_semaphore_up`：使用 wait_queue 做 handoff，保持 Allocation 与真实状态一致 |

## 问答作业

### 进程退出时的资源回收

> 在我们的多线程实现中，当主线程 (即 0 号线程) 退出时，视为整个进程退出，此时需要结束该进程管理的所有线程并回收其资源。
> - 需要回收的资源有哪些？
> - 其他线程的 TaskControlBlock 可能在哪些位置被引用，分别是否需要回收，为什么？

- 需要回收的资源有哪些
    - 线程级资源：用户栈、Trap Context 页面、tid
    - 进程级资源：地址空间（MemorySet 中的数据页）、fd_table、mutex / semaphore / condvar、pid、PCB
    - 调度相关资源：调度队列中的线程
- 其他线程的 TaskControlBlock 可能被哪些地方引用？是否需要回收？为什么？
    - `ProcessControlBlockInner.tasks: Vec<Option<Arc<TCB>>>`：需要回收，否则 PCB 无法完全释放
    - `TaskManager.ready_queue: VecDeque<Arc<TCB>>`：需要回收，否则调度器会继续调度已退出线程
    - `Processor.current: Option<Arc<TCB>>`：需要回收，否则 CPU 可能继续运行已退出线程
    - 同步原语等待队列中的 `Arc<TCB>`：不需要单独逐个回收，同步原语本身被回收、队列随之 drop

### Mutex 实现对比

> 对比以下两种 `Mutex` 中的实现，二者有什么区别？这些区别可能会导致什么问题？
>
> ```rust
> impl Mutex for Mutex1 {
>     fn lock(&self) {
>         loop {
>             let mut mutex_inner = self.inner.exclusive_access();
>             if mutex_inner.locked {
>                 mutex_inner.wait_queue.push_back(current_task().unwrap());
>                 drop(mutex_inner);
>                 block_current_and_run_next();
>             } else {
>                 mutex_inner.locked = true;
>                 break;
>             }
>         }
>     }
> 
>     fn unlock(&self) {
>         let mut mutex_inner = self.inner.exclusive_access();
>         assert!(mutex_inner.locked);
>         mutex_inner.locked = false;
>         if let Some(waking_task) = mutex_inner.wait_queue.pop_front() {
>             add_task(waking_task);
>         }
>     }
> }
> 
> impl Mutex for Mutex2 {
>     fn lock(&self) {
>         let mut mutex_inner = self.inner.exclusive_access();
>         if mutex_inner.locked {
>             mutex_inner.wait_queue.push_back(current_task().unwrap());
>             drop(mutex_inner);
>             block_current_and_run_next();
>         } else {
>             mutex_inner.locked = true;
>         }
>     }
> 
>     fn unlock(&self) {
>         let mut mutex_inner = self.inner.exclusive_access();
>         assert!(mutex_inner.locked);
>         if let Some(waking_task) = mutex_inner.wait_queue.pop_front() {
>             add_task(waking_task);
>         } else {
>             mutex_inner.locked = false;
>         }
>     }
> }
> ```

Mutex1：
- 释放锁 -> 唤醒等待者
- 被唤醒线程需重新竞争
- 可能插队、不公平、效率低
Mutex2：
- 有等待者时直接交接锁
- 被唤醒线程必然获得锁
- 公平、高效、语义更强
