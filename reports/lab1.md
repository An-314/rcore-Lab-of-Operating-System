# Lab Report 1

## 编程作业

> 获取任务信息
> 在 ch3 中，我们的系统已经能够支持多个任务分时轮流运行，我们希望引入一个新的系统调用 `sys_trace`（ID 为 410）用来追踪当前任务系统调用的历史信息，并做对应的修改。定义如下。
>```
>fn sys_trace(_trace_request: usize, _id: usize, _data: usize) -> isize
>```

### 功能
调用规范如下
| `trace_request` | 功能   | 参数含义                          | 返回值                          |
| ------------- | ---- | ----------------------------- | ---------------------------- |
| 0             | 读取   | `id` 为 `*const u8`            | 返回该地址的字节值                    |
| 1             | 写入   | `id` 为 `*mut u8`，`data` 写入该地址 | 返回 0                         |
| 2             | 查询   | `id` 为系统调用号                   | 返回该系统调用累计调用次数（包括本次 trace 调用） |
| 其他            | 无效请求 | -                             | 返回 -1                        |

### 实现

- 在任务结构中维护调用次数
    
    在 `TaskControlBlock` 中新增字段：
    ```rust
    syscall_count: [usize; MAX_SYSCALL_NUM]
    ```
- `record_syscall_count` 函数

    在每次系统调用时，调用该函数记录当前任务的系统调用次数：
    ```rust
    fn record_syscall_count(syscall_id: usize) {
        let current_task = get_current_task();
        current_task.syscall_count[syscall_id] += 1;
    }
    ```
- `get_syscall_count` 函数

    同样的道理，获取相应系统调用的计数
- 统一入口计数

    在 `syscall()` 入口处调用：

    ```rust
    record_syscall_count(syscall_id);
    ```
    确保所有系统调用都可以被正确计数
-  `sys_trace`
    - 第 2 种查询模式仅返回当前任务记录，不再额外修改计数
    - 第 0,1 种模式不安全访问用户地址，由于系统尚未实现地址空间隔离，读写使用 `unsafe`，不进行边界检查

### 修改文件

| 文件                 | 修改内容                   |
| ------------------   | ------------------------- |
| `config.rs`          | 增加 `MAX_SYSCALL_NUM`    |
| `task/task.rs`       | 新增 `syscall_count` 字段 |
| `task/mod.rs`        | 实现计数接口               |
| `syscall/mod.rs`     | 在入口处计数               |
| `syscall/process.rs` | 实现 `sys_trace`          |

## 简答作业

### 1 第一题

> 正确进入 U 态后，程序的特征还应有：使用 S 态特权指令，访问 S 态寄存器后会报错。 请同学们可以自行测试这些内容（运行 三个 bad 测例 (`ch2b_bad_*.rs`) ）， 描述程序出错行为，同时注意注明你使用的 sbi 及其版本。

使用RustSBI的版本为：`RustSBI-QEMU Version 0.2.0-alpha.2`

在两边的`Makefile`里添加了`ONLY`参数来指定只编译特定的测试用例。
```makefile
# user/Makefile
ONLY ?=
ifneq ($(strip $(ONLY)),)
	APPS := $(addprefix $(APP_DIR)/,$(addsuffix .rs,$(ONLY)))
else
	ifeq ($(TEST), 0) # No test, deprecated, previously used in v3
        ...
	endif
endif
# os/Makefile
kernel:
	@make -C ../user build TEST=$(TEST) CHAPTER=$(CHAPTER) BASE=$(BASE) ONLY="$(ONLY)"
```
这样可以分别编译三个 bad 测例
#### 1.1 `ch2b_bad_address.rs`
    
```rust
// ch2b_bad_address.rs
pub fn main() -> isize {
    unsafe {
        #[allow(clippy::zero_ptr)]
        (0x0 as *mut u8).write_volatile(0);
    }
    panic!("FAIL: T.T\n");
}
```
运行
```bash
make run CHAPTER=2 BASE=1 ONLY="ch2b_bad_address"
```
输出为
```log
[kernel] PageFault in application, bad addr = 0x0, bad instruction = 0x804003a4, kernel killed it.
[kernel] Panicked at src/task/mod.rs:135 All applications completed!
```
其中`trap_handler`命中：
```rust
 Trap::Exception(Exception::StoreFault) | Trap::Exception(Exception::StorePageFault) => {
    println!("[kernel] PageFault in application, bad addr = {:#x}, bad instruction = {:#x}, kernel killed it.", stval, cx.sepc);
    exit_current_and_run_next();
}
```
**非法写地址**：`StoreFault / StorePageFault`（U 态写一个未映射/受保护地址），`sepc`是故障发生时的指令地址`0x804003a4`，它试图访问的地址是`0x0`。

#### 1.2 `ch2b_bad_instructions.rs`

```rust
// ch2b_bad_instructions.rs
pub fn main() -> ! {
    unsafe {
        core::arch::asm!("sret");
    }
    panic!("FAIL: T.T\n");
}
```
运行
```bash
make run CHAPTER=2 BASE=1 ONLY="ch2b_bad_instructions"
```
输出为
```log
[kernel] IllegalInstruction in application, kernel killed it.
[kernel] Panicked at src/task/mod.rs:135 All applications completed!
```
其中`trap_handler`命中：
```rust
Trap::Exception(Exception::IllegalInstruction) => {
    println!("[kernel] IllegalInstruction in application, kernel killed it.");
    exit_current_and_run_next();
}
```
**U 态执行特权指令**：触发异常`IllegalInstruction`（U 态执行 `sret` 属于非法指令）

#### 1.3 `ch2b_bad_register.rs`

```rust
// ch2b_bad_register.rs
pub fn main() -> ! {
    let mut sstatus: usize;
    unsafe {
        core::arch::asm!("csrr {}, sstatus", out(reg) sstatus);
    }
    panic!("(-_-) I get sstatus:{:x}\nFAIL: T.T\n", sstatus);
}
```
执行
```bash
make run CHAPTER=2 BASE=1 ONLY="ch2b_bad_register"
```
输出为
```log
[kernel] IllegalInstruction in application, kernel killed it.
[kernel] Panicked at src/task/mod.rs:135 All applications completed!
```
其中`trap_handler`命中：
```rust
Trap::Exception(Exception::IllegalInstruction) => {
    println!("[kernel] IllegalInstruction in application, kernel killed it.");
    exit_current_and_run_next();
}
```
**U 态访问 S 态 CSR**：触发异常`IllegalInstruction`（U 态访问受限 CSR 按非法指令处理）

### 第二题

> 深入理解 `trap.S` 中两个函数 `__alltraps` 和 `__restore` 的作用，并回答如下问题:

#### 2.1
>> L40：刚进入 `__restore` 时，`sp` 代表了什么值。请指出 `__restore` 的两种使用情景。

在进入 `__restore` 的一刻，`sp` 指向内核栈上那块为当前将要运行的用户态上下文预留的 `TrapContext` 起始地址，在下面两种情况对应：
- 在 `__alltraps` 里用 `addi sp, sp, -34*8` 压出来的帧
- 由内核代码预先用 `push_context` 构造出来的那一帧

`__restore` 的作用是恢复用户态的上下文，包括恢复 `sp` 寄存器的值。有两种场景
+ 处理完一次 trap，要“返回”到原上下文：从 `trap_handler` 返回
    - `__alltraps` 把 U 态上下文保存成 `TrapContext` 放在内核栈后，调用 `trap_handler(&mut TrapContext)`
    - 返回后把 `a0=sp(=&TrapContext)` ，之后跳进 `__restore`
    - 在 `__restore` 里按 `TrapContext` 恢复 `sstatus/sepc/通用寄存器/用户 sp`，最后 `sret` 回到用户态的 `sepc` 处继续执行
+ 首次启动某个应用，从 S 态主动切到 U 态
    - 内核 `run_next_app` 在内核栈上构造一个初始 `TrapContext`，并将其 `sp` 指向该上下文
    - 然后直接调用 `__restore(cx_addr)`

#### 2.2
>> L43-L48：这几行汇编代码特殊处理了哪些寄存器？这些寄存器的的值对于进入用户态有何意义？请分别解释。
>> ```
>>ld t0, 32*8(sp)
>>ld t1, 33*8(sp)
>>ld t2, 2*8(sp)
>>csrw sstatus, t0
>>csrw sepc, t1
>>csrw sscratch, t2
>>```

处理了 `sstatus`、`sepc` 和 `sscratch` 寄存器，把 3 个关键 CSR 恢复到将要回到用户态的正确值。

`TrapContext` 的布局是：先 32 个通用寄存器槽（`x[0..31]`，其中 `x[2]` 是 `sp`），第 33、34 个槽分别是 `sstatus` 和 `sepc`。因此偏移是 `2*8`、`32*8`、`33*8`。

- `sstatus`：决定 `sret` 返回到哪个特权级（由 SPP 位）以及返回后中断位（SIE <- SPIE 等），必须保证 `SPP=U` 才能从 S 态 `sret` 回 U 态
- `sepc`：用户态恢复后的 PC。首次启动 app 就是入口 `APP_BASE_ADDRESS`；处理 `syscall` 则是 `ecall` 的下一条（内核把 `sepc += 4`）
- `sscratch`：用户态的栈指针暂存处。函数末尾用 `csrrw sp, sscratch, sp` 交换回来，让 `sp` 重新指向用户栈再 `sret`

#### 2.3
>>L50-L56：为何跳过了 `x2` 和 `x4`？
>>```
>>ld x1, 1*8(sp)
>>ld x3, 3*8(sp)
>>.set n, 5
>>.rept 27
>>   LOAD_GP %n
>>   .set n, n+1
>>.endr
>>```

+ `x2` = `sp`栈指针
    - 用户态的 `sp` 早已放在 `TrapContext` 的槽位 `2*8`，并在 L45 `csrw sscratch, t2` 写回 `sscratch`
    - 真正把用户 `sp` 放回寄存器是刚才分析的 `csrrw sp, sscratch, sp`
    - `sp` 的恢复不是通过 `ld x2, ...`，而是通过 `sscratch` 与 `sp` 的交换来完成，以确保在整个恢复过程中始终使用内核栈，直到最后一刻才切回用户栈，避免在恢复中踩到用户栈造成风险
+ `x4` = `tp`线程指针
    - 改实验除非我们手动出于一些特殊用途使用它，否则一般也不会被用到
    - 这里既不保存也不恢复 `tp`，保持内核对 `tp` 的掌控，并且对用户程序也无影响

#### 2.4
>>L60：该指令之后，`sp` 和 `sscratch` 中的值分别有什么意义？
>>```
>>csrrw sp, sscratch, sp
>>```

这条指令是整个返回 U 态过程中交换当前使用的栈的动作
```
csrrw rd, csr, rs1
```
会把 `rs1` 的内容写入 `csr`，同时把旧 `csr` 的内容写入 `rd`。这里是对 `sp` 和 `sscratch` 的交换。

变换后的 `sp` 再次指向用户栈，CPU 接下来用它作为返回后 U 态的栈指针。内核栈指针被暂存在 `sscratch` 中，方便下次 trap 时能快速交换回来。

#### 2.5
>>`__restore`：中发生状态切换在哪一条指令？为何该指令执行之后会进入用户态？

`__restore` 中发生状态切换在最后一条指令
```
sret
```
这条指令执行后，CPU 从 S 态切换回 U 态，恢复执行被中断或刚加载的用户程序。

#### 2.6
>>L13：该指令之后，`sp` 和 `sscratch` 中的值分别有什么意义？
>>```
>>csrrw sp, sscratch, sp
>>```

这是`__alltraps`的开头
```
__alltraps:
    csrrw sp, sscratch, sp
    # now sp->kernel stack, sscratch->user stack
```
执行后，`sp` 指向内核栈，`sscratch` 指向用户栈，之后内核可以在内核栈上进行操作，而用户栈则被保留以便后续恢复。

#### 2.7
>>从 U 态进入 S 态是哪一条指令发生的？

从 U 态进入 S 态是由 `ecall`（或其他异常/中断）触发的，状态切换由应该是硬件自动完成的。处理器硬件自动陷入 S 态后会跳转到`stvec`指定的`__alltraps`为内核 trap 入口。

## 荣誉准则

1. 在完成本次实验的过程（含此前学习的过程）中，我曾分别与 以下各位 就（与本次实验相关的）以下方面做过交流，还在代码中对应的位置以注释形式记录了具体的交流对象及内容：
> 《你交流的对象说明》
2. 此外，我也参考了 以下资料 ，还在代码中对应的位置以注释形式记录了具体的参考来源及内容：
> [rCore-Tutorial的详细版本](https://rcore-os.cn/rCore-Tutorial-Book-v3/chapter2/4trap-handling.html)
3. 我独立完成了本次实验除以上方面之外的所有工作，包括代码与文档。 我清楚地知道，从以上方面获得的信息在一定程度上降低了实验难度，可能会影响起评分。
4. 我从未使用过他人的代码，不管是原封不动地复制，还是经过了某些等价转换。 我未曾也不会向他人（含此后各届同学）复制或公开我的实验代码，我有义务妥善保管好它们。 我提交至本实验的评测系统的代码，均无意于破坏或妨碍任何计算机系统的正常运转。 我清楚地知道，以上情况均为本课程纪律所禁止，若违反，对应的实验成绩将按“-100”分计。

