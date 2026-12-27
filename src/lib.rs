//! 红石信号：把红石线画成电缆，并在每一段线上显示 0～15 的信号强度。
//!
//! 原版的红石线是一张平铺的贴图，通电只是换了个颜色，看不出强弱。本包做两件事：
//!
//!   * 在每一格红石线的位置自绘一层"电缆"：中间一条亮芯、两侧深红包边，未通电
//!     （`power=0`）整条压成暗红，通电越高越亮；连接方向照方块状态的
//!     `north/east/south/west`（`none`/`side`/`up`）铺到方块边缘，`up` 再补一段
//!     竖起来的线；
//!   * 在每格线上用白色像素数字写出它的信号强度（`power` 属性，0～15）：字是平躺
//!     在电缆接头上的 5×7 点阵，方向固定在世界里、沿红石线走向摆正，不随镜头转。
//!
//! 数据全部来自客户端自己的区块副本：`client_block_states` 一次批量读一片立方区域的
//! 方块状态 id，再按 id 缓存解析出 `power` 与四个方向。渲染在
//! `submit_custom_geometry` 里用世界空间的四边形画，不写世界、不问服务端，
//! 所以单人、局域网、别人的服都能用。

mod draw;
mod wires;

use mod_api::{
    ClientBlockChangedEvent, ClientChunkLoadEvent, ClientChunkUnloadEvent, ClientHost,
    ClientTickPostEvent, Hooks, Registrar, RegistrationContext, SettingSpec,
    SubmitCustomGeometryEvent,
};

/// 模组 id，与 `horizon-mod.toml` 的 `id` 一致。
pub const MOD_ID: &str = "redstone_signal";

#[derive(Default)]
struct RedstoneSignal;

#[mod_api::horizon_mod]
impl Hooks for RedstoneSignal {
    fn register(&self, r: &mut dyn Registrar, _cx: &RegistrationContext) {
        let _ = r.register_setting(
            SettingSpec::toggle("enabled", "显示红石电缆", true).tooltip(
                "把红石线画成电缆：中间一条亮芯、两侧深红包边。未通电（0 级）整条压成暗红，通电越高越亮。关掉就什么都不画，原版红石线照旧。",
            ),
        );
        let _ = r.register_setting(
            SettingSpec::toggle("numbers", "显示信号数字", true).tooltip(
                "在每格红石线上画它的信号强度（0～15）：白色像素数字平躺、固定在方块中心的电缆接头上，朝向固定（沿红石线走向摆正、不随镜头转动）。关掉只留电缆。",
            ),
        );
        let _ = r.register_setting(
            SettingSpec::choice("size", "数字大小", ["小", "中", "大"], 1).tooltip(
                "信号数字的字号：小 0.55、中 0.7、大 0.9 个方块贴图像素（中号数字约 0.31 格高）。",
            ),
        );
        let _ = r.register_setting(
            SettingSpec::choice("range", "显示半径", ["12 格", "24 格", "32 格", "48 格"], 2).tooltip(
                "以自己为中心扫描红石线的半径（上下各 8 格）。超出半径的红石线看不到，会显示回原版红石；默认 32 格，站得远也能看到电缆。半径越大覆盖越广，读方块状态也越费一点。",
            ),
        );
        let _ = r.register_setting(
            SettingSpec::choice("depth", "遮挡方式", ["被方块挡住", "穿墙可见"], 0).tooltip(
                "被方块挡住：隔着墙看不见电缆和数字（和原版红石线一致）。穿墙可见：墙后、地下的红石线路也一直显示，排查线路时好用。",
            ),
        );
    }

    /// 每个客户端 tick：按玩家位置刷新那片区域里的红石线。
    fn client_tick_post(&self, host: &mut dyn ClientHost, _event: &mut ClientTickPostEvent) {
        wires::tick(host);
    }

    /// 红石线本身的状态一变（放下、拆掉、通电等级或连接方向改变），立刻置脏，
    /// 下一 tick 就重扫并刷新电缆：放下去的红石不会等 1 秒才变材质。
    fn client_block_changed(
        &self,
        host: &dyn ClientHost,
        event: &mut ClientBlockChangedEvent<'_>,
    ) {
        let wire = |state: mod_api::BlockState| {
            state.block().id(host) == "minecraft:redstone_wire"
        };
        if wire(event.old) || wire(event.new) {
            wires::mark_dirty();
        }
    }

    /// 区块载入 / 卸载：这一片可能多了或少了红石线，置脏让下一 tick 重扫。
    fn client_chunk_load(
        &self,
        _host: &mut dyn ClientHost,
        _event: &mut ClientChunkLoadEvent<'_>,
    ) {
        wires::mark_dirty();
    }

    fn client_chunk_unload(
        &self,
        _host: &mut dyn ClientHost,
        _event: &mut ClientChunkUnloadEvent<'_>,
    ) {
        wires::mark_dirty();
    }

    /// 每帧世界几何：把缓存的电缆与数字画出来。
    fn submit_custom_geometry(
        &self,
        host: &dyn ClientHost,
        event: &mut SubmitCustomGeometryEvent<'_>,
    ) {
        draw::draw(host, event);
    }
}
