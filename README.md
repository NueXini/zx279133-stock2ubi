# ZX279133-Stock2UBI

Back up the stock MTD partitions of a Skyworth SK-D840N (ZTE ZX279133) over a
Web page before touching the flash. Read-only: the tool never writes to MTD and
never loads a kernel module.

在原厂系统里通过网页备份 SK-D840N（中兴 ZX279133）的 MTD 分区。**只读**：不写闪存，
也不加载内核模块。

This is a port of the partition-backup half of
[pbs05/an758x-stock2ubi](https://github.com/pbs05/an758x-stock2ubi) to the
ZX279133 stock system (Linux `4.19.136+`, Skyworth buildroot).

## What changed from the AN758x original / 与原版的差异

- Kept: `/proc/mtd` discovery, partition table page, streaming `/backup/{index}`
  download, size formatting.
  保留：`/proc/mtd` 解析、分区表网页、`/backup/{index}` 流式下载、容量格式化。
- Removed: FIP/UBI/bootstrap image building, BL2 first-block flashing,
  `/api/flash`, the `an758x_mtd_rw.ko` write-unlock module, the `5.4.55`
  kernel-release check and the automatic reboot. Those depend on AN758x
  boot-chain and MTD driver details that do not exist on this SoC, and a wrong
  write path bricks the device.
  删除：FIP/UBI/bootstrap 构造、BL2 首块刷写、`/api/flash`、
  `an758x_mtd_rw.ko` 写保护解锁、`5.4.55` 内核校验、刷完自动重启。
- Physical offsets: the stock `4.19.136+` kernel does not export
  `/sys/class/mtd/mtdN/offset`, so `src/mtd.rs` carries the factory SK-D840N
  partition table (taken from the vendor `mtdparts` variable,
  `spi-nand0:262144k@0x0`) and uses it **only when the reported partition size
  matches** the recorded one. A missing/unknown offset is displayed as `—` and
  does not affect the backup bytes, which always come from `/proc/mtd` sizes.
  物理偏移：原厂内核不导出 `offset` 属性，因此内置 SK-D840N 厂商分区表（来自原厂
  `mtdparts`），且**仅当 `/proc/mtd` 报出的大小与表内大小一致时**才采用；未知时
  显示 `—`，不影响备份内容。
- Device node falls back to `/dev/mtdblockN` when `/dev/mtdN` is missing.
  缺少 `/dev/mtdN` 时回退到 `/dev/mtdblockN`。
- New: `GET /api/partitions` returns the table as JSON, for scripted backups.
  新增 `GET /api/partitions`，返回 JSON 分区表，便于脚本批量备份。

## Use / 使用

1. Upload `zx279133-stock2ubi` to `/tmp` on the device.<br>
   把 `zx279133-stock2ubi` 上传到设备的 `/tmp`。
2. Make it executable:<br>
   添加执行权限：

   ```sh
   chmod +x /tmp/zx279133-stock2ubi
   ```

3. Run it as root:<br>
   以 root 身份运行：

   ```sh
   /tmp/zx279133-stock2ubi
   ```

4. Open `http://<device-ip>:3333/` and download every partition you want to
   keep. The default port is `3333`; use `--listen IP:PORT` to change it.<br>
   打开 `http://<设备IP>:3333/` 下载需要保留的分区。默认端口 `3333`，可用
   `--listen IP:PORT` 修改。

Scripted backup / 脚本备份:

```sh
curl -s http://127.0.0.1:3333/api/partitions
curl -o mtd0-boot.bin http://127.0.0.1:3333/backup/0
```

Telnet sessions may time out while the page is open; keep the session alive or
use the CLI above. / Telnet 会话可能超时，可保持会话活跃或直接用上面的命令行方式。

## Cross-build / 交叉编译

```sh
rustup target add aarch64-unknown-linux-musl
cargo build --release --target aarch64-unknown-linux-musl
```

Output / 产物：`target/aarch64-unknown-linux-musl/release/zx279133-stock2ubi`

GitHub Actions builds and uploads the same binary as the
`zx279133-stock2ubi-aarch64` artifact; tags named `v*` publish a release.
