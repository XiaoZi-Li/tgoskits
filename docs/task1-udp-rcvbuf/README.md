# 任务一：让 UDP 接收缓冲区按套接字生效

本文件是任务一的复现记录和实现说明，代码与回归测试位于本分支 `fix/udp-rcvbuf`。

## 结论

已完成。`SO_RCVBUF` 现在按 socket 生效，读回规则与 Linux 对齐（申请值翻倍、最小 2304、上限 262144），缩容不会丢弃已排队报文。

## 提交

- 代码与回归测试（本仓库）：https://github.com/XiaoZi-Li/tgoskits/commit/751ec2ee838ad0ade381b2bd139482bdb820a9d5
- 依赖改动已 vendored 到本仓库 `vendor/smoltcp`，随分支提交，无需访问外部仓库。
- 上游改动参考（可选）：https://github.com/XiaoZi-Li/smoltcp/commit/ad6b3a9fe584cdc672aa37f5c093c4d5db878f0f
- `Cargo.toml` 的 `[patch.crates-io]` 指向 `vendor/smoltcp`，`Cargo.lock` 已更新，`cargo test --locked` 不需要联网拉取 smoltcp。

## 环境

WSL2 Ubuntu 22.04 / Linux 6.6.87.2-microsoft-standard-WSL2 / Rust nightly-2026-11-13 / 基线 tgoskits `ee5248cdf`。

## 复现命令

```bash
cargo test --locked -p ax-net --features host-test --lib
```

Linux 对照脚本和完整测试日志在记录仓库：https://github.com/XiaoZi-Li/starryos-ros2-port/tree/main/task1-udp-rcvbuf

## Linux 对照

| 请求 SO_RCVBUF | Linux 读回 | 说明 |
|---|---|---|
| 8192 | 16384 | 翻倍 |
| 131072 | 262144 | 翻倍，未触及 rmem_max |
| 1024 | 2304 | 最小缓冲 2048 + 256 |

`net.core.rmem_max = 8388608`；改一个 socket 的容量不影响另一个。

## ChenlongOS 修改前后

测试方法：内存网卡，两个接收端，发送 100 条 1000 字节带序号报文，发送结束后开始读取。

| 场景 | 请求 | 修改前读回 | 修改后读回 | 修改前实收 | 修改后实收 |
|---|---|---|---|---|---|
| 8 KiB | 8192 | 65536 | 16384 | 65 条 / 65000 B | 16 条 / 16000 B |
| 128 KiB | 131072 | 65536 | 262144 | 65 条 / 65000 B | 100 条 / 100000 B |
| 1 KiB | 1024 | 65536（常量） | 2304 | 未测 | 未测 |

缩容用例：大档先排队 40 条（40000 B），缩到 8 KiB（生效 16384）后 40 条全部按原序读出；再发 100 条，只收下 16 条 / 16000 B。

## 全量宿主单测

```
cargo test --locked -p ax-net --features host-test --lib
test result: ok. 172 passed; 0 failed
```

完整输出见记录仓库的 `axnet-172-after.log`。

## 实现说明

### 原先哪段代码让设置返回成功

`net/ax-net/src/udp.rs` 的 `set_option_inner` 没有处理 `ReceiveBuffer`，调用落到 `net/ax-net/src/general.rs` 的：

```rust
O::SendBuffer(_) | O::ReceiveBuffer(_) => {
    // TODO(mivik): implement buffer size options
}
```

该分支直接返回 `Ok(true)`，所以 `setsockopt` 永远成功但什么也没改。`get_option_inner` 则直接返回常量 `UDP_RX_BUF_LEN`（64 KiB）。同时，每个 UDP socket 的 smoltcp `PacketBuffer` 在创建时固定分配 64 KiB payload 和 256 个 metadata 槽，没有 resize 接口。

### 新实现如何限制每个套接字的用量

smoltcp 的 `PacketBuffer` 增加了一个逻辑 `payload_limit`；`enqueue` 在入队前检查 `payload_bytes_count() + size > payload_limit`，超限拒绝。`set_payload_limit` 只改预算，不动物理队列。`udp::Socket` 暴露 `set_recv_limit` / `recv_limit`。

ax-net 的 UDP socket 物理接收区改为 256 KiB、metadata 槽 512，默认预算保持 64 KiB；`SO_RCVBUF` 在 `set_option_inner` 中先于 `GeneralOptions` 处理，按 Linux 规则计算生效值（申请值乘二、最小 2304、最大 262144）并写入 smoltcp，`get_option_inner` 返回生效值。

内存口径：每个 UDP socket 固定预留 256 KiB 物理接收区，逻辑预算才是每 socket 的排队上限；我们按 payload 字节记账，Linux 的 `SO_RCVBUF` 还会把 `sk_buff` 开销算进去，因此读回语义一致，但队列可容纳的有效载荷会比 Linux 同值略多。metadata 槽为 512，极小报文会先撞 metadata 上限。

### 缩容时如何处理已排队报文

缩容只降低 `payload_limit`，不重建或缩小物理队列；已经排队的报文继续保留，应用可以按原序读完。新报文在“已排队字节 + 新包大小 > 新预算”时被拒绝，直到队列被读空到预算以下。

## 回归测试覆盖

- 两个 socket 分别申请 8 KiB 和 128 KiB，读回 16384 / 262144，改一个不影响另一个。
- 100 条 1000 字节报文发送结束后再读：小档收 16 条、16000 字节；大档收 100 条、100000 字节，超过原来的 64 KiB。
- 大档排队 40 条后缩到小档：40 条旧报文完整保留；再发一批只收下 16 条、16000 字节。
