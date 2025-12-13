# Lab Report 3

## 编程作业

### 之前的 syscall

> 关于之前的 syscall
> 你仍需要迁移上一章的 `sys_get_time` `sys_mmap` `sys_munmap` 以适应新的进程结构。不过，从本章节开始，不再要求维护 ``sys_trace`` 这一系统调用。

先用git cherry-pick把`ch4`的相关commit作用到当前分支上
```bash
git cherry-pick "6c20ad0^..8f6961b"
```
在合并时解决冲突并继续
```bash
git cherry-pick --continue
```
由此完成了对`sys_get_time` `sys_mmap` `sys_munmap`的迁移，为了方便后续迁移，可以用rebase将这些commit整理到一起
```bash
git rebase -i HEAD~10
```
将相关commit的pick改为squash即可
```bash
pick 6c20ad0 ...
squash xxxxxxx ...
squash xxxxxxx ...
...
```
这样就完成了对之前syscall的迁移工作。

先删去`sys_trace`相关代码，再迁移`sys_get_time` `sys_mmap` `sys_munmap`到新的进程结构中。其中在迁移过程中，注意到：
- `ch5` 引入了完整进程抽象与新的 TCB 结构，原 ch4 中部分系统调用访问地址空间的方式已不再适用。例如，ch4 里我定义过一个辅助函数 `with_current_memory_set_mut()`，用于提供对当前任务 `MemorySet` 的安全可变访问；但在 ch5 中，用户地址空间给出了访问方式统一使用：
    ```rust
    current_task().unwrap().inner_exclusive_access().memory_set
    ```
    因此可以直接拿出`MemorySet` 进行操作，无需再定义类似的辅助函数。

### spawn 系统调用实现

> 进程创建
> 大家一定好奇过为啥进程创建要用 fork + exec 这么一个奇怪的系统调用，就不能直接搞一个新进程吗？ 思而不学则殆，我们就来试一试！这章的编程练习请大家实现一个完全 DIY 的系统调用 spawn，用以创建一个新进程。
> spawn 系统调用定义( 标准spawn看这里 )：
> ```rs
> fn sys_spawn(path: *const u8) -> isize
> ```
> - syscall ID: 400
> - 功能：新建子进程，使其执行目标程序。
> - 说明：成功返回子进程id，否则返回 -1。
> - 可能的错误：
>     - 无效的文件名。
>> 小心
>> 虽然测例很简单，但提醒读者 spawn 不必 像 fork 一样复制父进程的地址空间。

#### `spawn` 系统调用目标

`spawn` 系统调用用于创建一个新进程，使其执行目标 ELF 程序：
- 不复制父进程地址空间
- 创建一个全新的地址空间
- 新进程会被挂入调度队列
- 返回新进程`pid`，失败返回`-1`

#### `spawn` 系统调用实现思路

- 从当前进程地址空间读出用户传入的字符串路径（使用 `translated_str`）
- 用该路径在内核 app 数据区查找 ELF 映像（`get_app_data_by_name`）
- 创建新的TCB：`Arc::new(TaskControlBlock::new(data))`
- 设置父子关系：
    - 设置 `child.parent = Some(Weak::new(parent)) `
    - 将 `child` 挂入 `parent.children`
- 把 `child` 放入调度队列：`add_task(child)`
- 返回 `child` 的 `pid`

#### `spawn` 修改文件与修改内容 

| 文件路径                        | 修改内容                      |
| --------------------------- | ------------------------- |
| `os/src/syscall/process.rs` | 新增函数 `sys_spawn`          |

### stride 调度算法实现

> stride 调度算法
> ch3 中我们实现的调度算法十分简单。现在我们要为我们的 os 实现一种带优先级的调度算法：stride 调度算法。
> 算法描述如下:
> 1. 为每个进程设置一个当前 stride，表示该进程当前已经运行的“长度”。另外设置其对应的 pass 值（只与进程的优先权有关系），表示对应进程在调度后，stride 需要进行的累加值。
> 2. 每次需要调度时，从当前 runnable 态的进程中选择 stride 最小的进程调度。对于获得调度的进程 P，将对应的 stride 加上其对应的步长 pass。
> 3. 一个时间片后，回到上一步骤，重新调度当前 stride 最小的进程。
> 可以证明，如果令 P.pass = BigStride / P.priority 其中 P.priority 表示进程的优先权（大于 1），而 BigStride 表示一个预先定义的大常数，则该调度方案为每个进程分配的时间将与其优先级成正比。证明过程我们在这里略去，有兴趣的同学可以在网上查找相关资料。
> 其他实验细节：
> - stride 调度要求进程优先级 $>=2$，所以设定进程优先级 $<=1$ 会导致错误。
> - 进程初始 stride 设置为 0 即可。
> - 进程初始优先级设置为 16。
> 为了实现该调度算法，内核还要增加 `set_prio` 系统调用
> ```rs
> // syscall ID：140
> // 设置当前进程优先级为 prio
> // 参数：prio 进程优先级，要求 prio >= 2
> // 返回值：如果输入合法则返回 prio，否则返回 -1
> fn sys_set_priority(prio: isize) -> isize;
> ```
>> 提示
>> - 你可以在TCB加入新的字段来支持优先级等。
>> - 为了减少整数除的误差，BIG_STRIDE 一般需要很大，但为了不至于发生反转现象（详见问答作业），或许选择一个适中的数即可，当然能进行溢出处理就更好了。
>> - stride 算法要找到 stride 最小的进程，使用优先级队列是效率不错的办法，但是我们的实验测例很简单，所以效率完全不是问题。事实上，很推荐使用暴力扫一遍的办法找最小值。
>> - 注意设置进程的初始优先级。

#### stride 调度要求

每个进程具有：
- `priority`：优先级，越大表示越重要
- `pass = BIG_STRIDE / priority`：每次获得 CPU 后 stride 的增加步长
- `stride`：累计调度长度；调度器总是选择 stride 最小的进程调度
调度过程：
- 找出 stride 最小的进程
- 调度它运行一个时间片
- 时间片结束时，该进程的 `stride += pass`
- 重复上述过程

#### stride 调度实现思路

**在 TCB 中新增字段**
- 添加在 `TaskControlBlockInner`：
    - `stride: isize`
    - `priority: isize`
    - `pass: isize`
- 并提供：
    - `set_priority(prio)`：检查合法性、计算新`pass`
    - `charge_stride()`：时间片结束时调用，用 `pass` 累加 `stride`

**在 `new / fork` 中初始化字段**
- `new()`：设置
    - `stride = 0`
    - `priority = 16`
    - `pass = BIG_STRIDE / 16`
- `fork()`：子进程继承父进程的优先级/pass/stride
**调度器修改**
- 在 `TaskManager` 中，`ready_queue` 由 `VecDeque` 改为 `Vec`
- `TaskManager` 的 `fetch()` 函数由“FIFO”改为“遍历就绪队列，选 stride 最小者”
- 采用简单的线性扫描即可满足测试
**在时间片结束时累加 stride**
- 在 `suspend_current_and_run_next()` 中：
    ```rust
    task_inner.charge_stride();
    task_inner.task_status = Ready;
    ```

#### stride 调度修改文件与修改内容

| 文件路径                        | 修改内容                                                                     |
| --------------------------- | ------------------------------------------------------------------------ |
| `os/src/config.rs`          | 增加 `BIG_STRIDE`、`DEFAULT_PRIO`、`MIN_PRIO`                                |
| `os/src/task/task.rs`       | 新增字段 stride/priority/pass；新增方法 set_priority / charge_stride；new/fork 初始化 |
| `os/src/task/manager.rs`    | `fetch()` 改为挑选 stride 最小进程；ready_queue 改成 Vec/VecDeque                   |
| `os/src/task/mod.rs`        | 在 `suspend_current_and_run_next()` 调用 charge_stride                      |
| `os/src/syscall/process.rs` | 增加 `sys_set_priority`                                                    |

## 问答作业

> stride 算法深入
> stride 算法原理非常简单，但是有一个比较大的问题。例如两个 `pass = 10` 的进程，使用 8bit 无符号整形储存 `stride`， `p1.stride = 255`, `p2.stride = 250`，在 `p2` 执行一个时间片后，理论上下一次应该 `p1` 执行。
> - 实际情况是轮到 `p1` 执行吗？为什么？

`p2` 获得一次时间片后，`p2.stride = (250 + 10) mod 256 = 4`。如果用普通无符号比较，`min(255, 4) = 4`，调度器会继续选 `p2`

原因：`stride` 在模数下环绕，简单的数值大小关系不再代表“先后”

> 我们之前要求进程优先级 `>= 2` 其实就是为了解决这个问题。可以证明，在不考虑溢出的情况下，在进程优先级全部 `>= 2` 的情况下，如果严格按照算法执行，那么 `STRIDE_MAX – STRIDE_MIN <= BigStride / 2`。
> - 为什么？尝试简单说明（不要求严格证明）。
> - 已知以上结论，考虑溢出的情况下，可以为 Stride 设计特别的比较器，让 `BinaryHeap<Stride>` 的 `pop` 方法能返回真正最小的 Stride。补全下列代码中的 `partial_cmp` 函数，假设两个 Stride 永远不会相等。
> ```rust
> use core::cmp::Ordering;
> 
> struct Stride(u64);
> 
> impl PartialOrd for Stride {
>     fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
>         // ...
>     }
> }
> 
> impl PartialEq for Stride {
>     fn eq(&self, other: &Self) -> bool {
>         false
>     }
> }
> ```
> TIPS: 使用 8 bits 存储 `stride`, `BigStride = 255`, 则: `(125 < 255) == false, (129 < 255) == true`.

在进程优先级全部 `>= 2` 的情况下，`pass <= BigStride / 2`。因此任意两个进程的 `stride` 差值在每次调度后最多增加 `BigStride / 2`，不会超过 `STRIDE_MAX - STRIDE_MIN` 的一半，从而保证了环绕时的相对顺序不变。只要两个值的真差距永远不超过半个模数，就能用“半圈判定法”正确比较先后。

```rust
use core::cmp::Ordering;

const BIG_STRIDE: u64 = 255;        // 8 bits
const MOD: u64 = BIG_STRIDE + 1;    // mod
const HALF: u64 = MOD / 2;

struct Stride(u64);

impl PartialOrd for Stride {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        // 相等时不比较
        if self.0 == other.0 {
            return None;
        }
        // 在 MOD 下的差值 a - b
        let diff = (self.0 + MOD - other.0) % MOD;

        if diff > HALF {
            Some(Ordering::Greater)
        } else {
            Some(Ordering::Less)
        }
    }
}

impl PartialEq for Stride {
    fn eq(&self, _other: &Self) -> bool {
        false
    }
}
```