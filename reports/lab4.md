
## 编程作业：硬链接支持

### 任务描述

本节要求为 EasyFS 添加对“硬链接”机制的支持，使多个文件路径指向同一个 inode，从而共享同一份数据。需要实现：
| 系统调用           | 功能                     |
| -------------- | ---------------------- |
| `sys_linkat`   | 创建硬链接                  |
| `sys_unlinkat` | 删除硬链接；必要时删除 inode 与数据块 |
| `sys_fstat`    | 返回文件状态（stat 信息）        |
系统调用均需在 ch6 的进程抽象下运行，因此 File trait / OSInode / root inode 均需适配。

> linkat：
> - syscall ID: 37
> - 功能：创建一个文件的一个硬链接， linkat标准接口 。
> - Ｃ接口： `int linkat(int olddirfd, char* oldpath, int newdirfd, char* newpath, unsigned int flags)`
> - Rust 接口： `fn linkat(olddirfd: i32, oldpath: *const u8, newdirfd: i32, newpath: *const u8, flags: u32) -> i32`
> - 参数：
>     - `olddirfd，newdirfd`: 仅为了兼容性考虑，本次实验中始终为 AT_FDCWD (-100)，可以忽略。
>     - `flags`: 仅为了兼容性考虑，本次实验中始终为 0，可以忽略。
>     - `oldpath`: 原有文件路径
>     - `newpath`: 新的链接文件路径。
> - 说明：
>     - 为了方便，不考虑新文件路径已经存在的情况（属于未定义行为）。除非出现新旧名字一致的情况，此时需要返回-1。
>     - 返回值：如果出现了错误则返回 -1，否则返回 0。
> - 可能的错误
>     - 链接同名文件。

> unlinkat:
> - syscall ID: 35
> - 功能：取消一个文件路径到文件的链接, unlinkat标准接口 。
> - Ｃ接口： `int unlinkat(int dirfd, char* path, unsigned int flags)`
> - Rust 接口： `fn unlinkat(dirfd: i32, path: *const u8, flags: u32) -> i32`
> - 参数：
>     - dirfd: 仅为了兼容性考虑，本次实验中始终为 AT_FDCWD (-100)，可以忽略。
>     - flags: 仅为了兼容性考虑，本次实验中始终为 0，可以忽略。
>     - path：文件路径。
> - 说明：
>     - 注意考虑使用 unlink 彻底删除文件的情况，此时需要回收inode以及它对应的数据块。
>     - 返回值：如果出现了错误则返回 -1，否则返回 0。
> - 可能的错误
>     - 文件不存在。

> fstat:
> - syscall ID: 80
> - 功能：获取文件状态。
> - Ｃ接口： `int fstat(int fd, struct Stat* st)`
> - Rust 接口： `fn fstat(fd: i32, st: *mut Stat) -> i32`
> - 参数：
>     - fd: 文件描述符
>     - st: 文件状态结构体

### 实现思路

**文件系统层：对 EasyFS 的扩展**
- EasyFS 本身已提供内部 inode / dirent 管理，但未实现 linkat / unlinkat，需要补充：
- `Inode::linkat(old, new)` —— 创建硬链接
    - 禁止 old == new
    - old 必须存在；new 必须不存在
    - 执行两步：
        - old 对应 inode 的 nlink += 1
        - 在同目录添加 new 对应的 DirEntry，其 inode 号与 old 相同
- `Inode::unlinkat(name)` —— 删除硬链接
    - name 必须存在，否则 -1
    - 从目录中删除该项（逻辑上 shift 剩下的 dirent）保证目录紧凑
    - 获取 inode，执行：
        - nlink -= 1
        - 如果变为 0：
            - 清空该 inode 的所有数据块
            - 回收 inode 本身
- `Inode::metadata() → (ino, type, nlink)`
    - 配合 fstat 使用。
**文件层：扩展 File trait + OSInode 实现 get_stat**
- 在 File trait 中加入：
    ```rs
    fn get_stat(&self, _stat: &mut Stat) -> isize { -1 }
    ```
- 然后在 OSInode 覆盖：
    - inode 号
    - 文件类型：FILE / DIR
    - 链接计数
    - ev = 0

### 修改内容汇总

- `os/fs/inode.rs`
    | 修改 | 内容                                      |
    | -- | --------------------------------------- |
    | 新增 | `impl File for OSInode { fn get_stat }` |
    | 新增 | `fn list_apps()` 调整                     |
    | 适配 | open_file 新增读取 inode stat               |
- `easy-fs/src/lib.rs`
    | 修改   | 内容                       |
    | ---- | ------------------------ |
    | 新增函数 | `Inode::metadata()`      |
    | 新增函数 | `Inode::linkat()`        |
    | 新增函数 | `Inode::unlinkat()`      |
    | 适配   | inode clear + dealloc 行为 |
- `os/src/fs/mod.rs`
    | 修改            | 内容                                |
    | ------------- | --------------------------------- |
    | 修改 File trait | 添加 get_stat                       |
    | 导出            | open_file, unlink_file, link_file |

## 问答作业

### easy-fs 的 root inode

> 在我们的 easy-fs 中，root inode 起着什么作用？

在 easy-fs 中，root inode（即根目录 inode）是整个文件系统的入口与核心元数据项，其作用包括：
- 文件系统目录树的根节点
- 保存“顶层目录结构”的元数据
    - 根目录的大小
    - 根目录的数据块列表
    - 根目录包含的文件（DirEntry）
    - 每个目录项包含 `(filename, inode_id)` 映射
- 引导其它 inode 的唯一途径

> 如果 root inode 中的内容损坏了，会发生什么？

如果 root inode 损坏，几乎导致整个文件系统不可访问
- 文件系统无法列出或找到任何文件
- 无法定位其它inode
- 用户程序全部无法运行

### 进程间通信

> 举出使用 pipe 的一个实际应用的例子

统计某个文件的行数
```bash
cat file.txt | wc -l
```
这里：
- `cat file.txt` 负责把文件内容输出到标准输出 stdout
- `wc -l` 从 stdin 读取内容，统计行数
- 两者之间由一个 pipe 相连：
  ```
  cat --stdout--> pipe --stdin--> wc -l
  ```

> 如果需要在多个进程间互相通信，则需要为每一对进程建立一个管道，非常繁琐，请设计一个更易用的多进程通信机制。

可以考虑基于命名管道/FIFO的多进程通信机制
- 多个进程通过共享一个名字的通信端点进行读写
- 创建一个通信节点，任意进程都可以：
    - 往这个节点 write() —— 广播消息
    - 从这个节点 read() —— 读取消息（可以是广播，也可以根据协议定向）
- 这样就
  - 不再需要为每一对进程创建 pipe
  - 类似订阅、发布机制