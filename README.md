# 红石信号（redstone_signal）

NCLR / Horizon 客户端模组：把红石线画成电缆，并在每一段线上显示 0～15 的信号强度。

原版红石线是一张平铺贴图，通电只是整条换个颜色，看不出某一段到底是几级。本模组在方块
上自绘一层电缆，并直接写出信号数字。

## 做了什么

- **电缆**：每格红石线铺一层四边形。深红包边（0.30 格宽）在外、亮红线芯（0.17 格宽）
  在内，中心一个方接头，四个方向各铺半格到方块边缘；`north/east/south/west` 为 `up`
  时再补一段竖起来的线。
- **信号数字**：每格线上写它的 `power` 属性（0～15），用游戏自带字体、面向镜头，带原版
  名牌那种深色底；`scale_with_distance` 让数字离远了也不会缩成一点。
- **亮度**：`power=0` 压成暗红，1～15 越亮越红，哪段没电一眼就能看出来。
- **不改世界、不问服务端**：全部读客户端自己的区块副本，单人、局域网、别人的服都能用。

## 数据怎么来的

- `ClientHost::client_block_states`：一次批量读一片立方区域的方块状态 id（半径 8/12/16
  格，上下各 8 格，默认 12 格）。
- 每个 id 只解析一次：`block_state_from_id` → `block_state_string`，取出 `power` 与四个
  连接方向，缓存成 `id -> 解析结果`。
- 节奏：玩家挪动超过 2 格、换半径、或每过 1 秒做一次全量重扫；已经找到的红石线每 0.1 秒
  单独重读一遍，接线和信号变化立刻反映到画面上。
- 绘制在 `submit_custom_geometry` 里，用 `WorldQuad` 画电缆、`WorldText` 写数字。每帧最
  多画最近 200 格电缆、80 个数字，避开引擎每视图 4096 个四边形的容量上限。

## 设置项（设置 > 模组设置 > 红石信号）

| 键 | 名称 | 默认 | 说明 |
| --- | --- | --- | --- |
| `enabled` | 显示红石电缆 | 开 | 总开关，关掉就完全恢复原版红石线 |
| `numbers` | 显示信号数字 | 开 | 关掉只留电缆 |
| `size` | 数字大小 | 中 | 小 / 中 / 大 |
| `range` | 显示半径 | 12 格 | 8 / 12 / 16 格 |
| `depth` | 遮挡方式 | 被方块挡住 | 穿墙可见便于排查线路 |

## 构建

需要在 Horizon 引擎树内（`Cargo.toml` 依赖树内的 `crates/horizon-mod-api`）：

```
cargo horizon-mod build --wasm
cargo horizon-mod check target/horizon-mod/redstone_signal.hmod
```

产物：`target/horizon-mod/redstone_signal.hmod`。
