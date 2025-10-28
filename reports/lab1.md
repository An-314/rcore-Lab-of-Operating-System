# Lab Report 2

## 编程作业

> ### 重写 sys_get_time 和 sys_trace
> 引入虚存机制后，原来内核的 sys_get_time 和 sys_trace 函数实现就无效了。请你重写这两个系统调用的代码，恢复其正常功能。
> 此外，由于本章我们有了地址空间作为隔离机制，所以 sys_trace 需要考虑一些额外的情况：
> - 在读取（trace_request 为 0）时，如果对应地址用户不可见或不可读，则返回值应为 -1（isize 格式的 -1，而非 u8）
> - 在写入（trace_request 为 1）时，如果对应地址用户不可见或不可写，则返回值应为 -1（isize 格式的 -1，而非 u8）



> ### mmap 和 munmap 匿名映射
> `mmap` 在 Linux 中主要用于在内存中映射文件，本次实验简化它的功能，仅用于申请内存。
> 请实现 `mmap` 和 `munmap` 系统调用，`mmap` 定义如下：
> ```rust
> fn sys_mmap(start: usize, len: usize, prot: usize) -> isize
> ```
> - syscall ID：222
> - 申请长度为 `len` 字节的物理内存（不要求实际物理内存位置，可以随便找一块），将其> 映射到 `start` 开始的虚存，内存页属性为 `prot`
> - 参数：
>     - `start` 需要映射的虚存起始地址，要求按页对齐
>     - `len` 映射字节长度，可以为 0
>     - `prot`：第 0 位表示是否可读，第 1 位表示是否可写，第 2 位表示是否可执行。其他位无效且必须为 0
> - 返回值：执行成功则返回 0，错误返回 -1
> - 说明：
>     - 为了简单，目标虚存区间要求按页对齐，`len` 可直接按页向上取整，不考虑分配失败时的页回收。
> - 可能的错误：
>     - `start` 没有按页大小对齐
>     - `prot & !0x7 != 0` (`prot` 其余位必须为0)
>     - `prot & 0x7 = 0` (这样的内存无意义)
>     - `[start, start + len)` 中存在已经被映射的页
>     - 物理内存不足
> 
> `munmap` 定义如下：
> ```rust
> fn sys_munmap(start: usize, len: usize) -> isize
> ```
> - syscall ID：215
> - 取消到 `[start, start + len)` 虚存的映射
> - 参数和返回值请参考 `mmap`
> - 说明：
>     - 为了简单，参数错误时不考虑内存的恢复和回收。
> - 可能的错误：
>     - `[start, start + len)` 中存在未被映射的虚存。

### 大体思路

思路概述：

- 参数校验：检查 `start` 是否按页对齐，`len` 向上取整，`prot` 转为内部权限
- mmap：
    - 计算起止虚页号（`start_vpn`、`end_vpn`）
    - 通过 `is_mapped_vpn` 检查区间内每页都未被映射，若有已映射则失败
    - 调用 `insert_framed_area` 分配帧并建立映射，保持 `MemorySet` 内部记录一致
- munmap：
    - 计算区间并用 `range_mapped` 确认整个区间已映射，若存在未映射页则失败
    - 调用 `unmap_framed_area` 清除对应页表项（不回收帧），保持 MemorySet 与页表同步
- 返回约定：成功返回 0，失败返回 -1

### 最初的错误尝试

最早实现中，`sys_mmap` 与 `sys_munmap` 直接操作页表：
```rust
if ms.translate(vpn).is_some() {
    return false;
}
self.page_table.unmap(vpn);
```
此方式存在两个问题：
- 误判映射状态
    - `translate()` 只要页表层次存在条目就返回 `Some(pte)`，即使叶子页项 `V=0`（无效）
    导致：
    - `mmap` 把“无效叶子 PTE”当成“已映射”，拒绝新映射
    - `munmap` 在叶子无效时仍执行 `unmap`
- MemorySet 与 PageTable 状态不同步
    - 手动修改页表可能绕过了 `MemorySet` 的内部记录（`areas` 与 `frames`），导致后续映射冲突或重复释放

### 辅助函数设计

为解决上述问题，增加若干个辅助接口：
- 给`MemorySet`增添`is_mapped_vpn`, `range_mapped`方法
    ```rust
    pub fn is_mapped_vpn(&self, vpn: VirtPageNum) -> bool {
        self.page_table
            .translate(vpn)
            .map(|pte| pte.is_valid())
            .unwrap_or(false)
    }
    ```
    - 直接判断某虚页号/地址区间是否真正已映射且有效
    - 解决误判已映射的问题
- 给`MemorySet`增添与`map`对偶的`unmap_framed_area`方法
    ```rust
    pub fn unmap_framed_area(&mut self, start_va: VirtAddr, end_va: VirtAddr) {
        let start_vpn = start_va.floor();
        let end_vpn = end_va.floor();
        for vpn in start_vpn.0..end_vpn.0 {
            self.page_table.unmap(VirtPageNum(vpn));
        }
    }
    ```
    - 提供一个安全的范围取消映射接口，用于释放页表项但不回收帧
- 在`TaskManager`中暴露一个受控接口，来访问当前任务`MemorySet`，防止外部直接操作内部字段
    ```rust
    pub fn unmap_framed_area(&mut self, start_va: VirtAddr, end_va: VirtAddr) {
        let start_vpn = start_va.floor();
        let end_vpn = end_va.floor();
        for vpn in start_vpn.0..end_vpn.0 {
            self.page_table.unmap(VirtPageNum(vpn));
        }
    }
    ```

### 修改文件与修改内容总览

| 文件                       | 修改内容                                                      | 说明                                    |
| ------------------------ | --------------------------------------------------------- | ------------------------------------- |
| `src/syscall/process.rs` | 实现 `sys_mmap` / `sys_munmap`                              | 新增两个系统调用核心逻辑                          |
| `src/task/mod.rs`        | 新增 `with_current_memory_set_mut`                          | 提供对当前任务 `MemorySet` 的安全可变访问接口         |
| `src/mm/memory_set.rs`   | 新增辅助函数 `is_mapped_vpn`、`range_mapped`、`unmap_framed_area` | 支撑 `mmap`/`munmap` 操作页表的安全检查与范围取消映射   |

## 问答作业

### 页表项的组成

> 请列举 SV39 页表页表项的组成，描述其中的标志位有何作用？

### 缺页

> 缺页指的是进程访问页面时页面不在页表中或在页表中无效的现象，此时 MMU 将会返回一个中断，告知 os 进程内存访问出了问题。os 选择填补页表并重新执行异常指令或者杀死进程。
> - 请问哪些异常可能是缺页导致的？
> - 发生缺页时，描述相关重要寄存器的值，上次实验描述过的可以简略。
> 缺页有两个常见的原因，其一是 Lazy 策略，也就是直到内存页面被访问才实际进行页表操作。 比如，一个程序被执行时，进程的代码段理论上需要从磁盘加载到内存。但是 os 并不会马上这样做， 而是会保存 .text 段在磁盘的位置信息，在这些代码第一次被执行时才完成从磁盘的加载操作。
> - 这样做有哪些好处？
> 其实，我们的 mmap 也可以采取 Lazy 策略，比如：一个用户进程先后申请了 10G 的内存空间， 然后用了其中 1M 就直接退出了。按照现在的做法，我们显然亏大了，进行了很多没有意义的页表操作。
> - 处理 10G 连续的内存页面，对应的 SV39 页表大致占用多少内存 (估算数量级即可)？
> - 请简单思考如何才能实现 Lazy 策略，缺页时又如何处理？描述合理即可，不需要考虑实现。
> 缺页的另一个常见原因是 swap 策略，也就是内存页面可能被换到磁盘上了，导致对应页面失效。
> - 此时页面失效如何表现在页表项(PTE)上？

### 双页表与单页表

> 为了防范侧信道攻击，我们的 os 使用了双页表。但是传统的设计一直是单页表的，也就是说， 用户线程和对应的内核线程共用同一张页表，只不过内核对应的地址只允许在内核态访问。 (备注：这里的单/双的说法仅为自创的通俗说法，并无这个名词概念，详情见 KPTI )
> - 在单页表情况下，如何更换页表？
> - 单页表情况下，如何控制用户态无法访问内核页面？（tips:看看上一题最后一问）
> - 单页表有何优势？（回答合理即可）
> - 双页表实现下，何时需要更换页表？假设你写一个单页表操作系统，你会选择何时更换页表（回答合理即可）？