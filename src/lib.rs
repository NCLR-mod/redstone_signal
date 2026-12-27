//! 红石信号：把红石线画成电缆，并在每一段线上显示 0～15 的信号强度。
//!
//! 原版的红石线是一张平铺的贴图，通电只是换了个颜色，看不出强弱。本包做两件事：
//!
//!   * 在每一格红石线的位置自绘一层"电缆"：中间一条亮芯、两侧深红包边，未通电
//!     （`power=0`）整条压成暗红，通电越高越亮；连接方向照方块状态的
//!     `north/east/south/west`（`none`/`side`/`up`）铺到方块边缘，`up` 再补一段
//!     竖起来的线；
//!   * 在每格线上用游戏字体写它的信号强度数字（`power` 属性，0～15），带原版
//!     名牌那种深色底，远看也读得出来。
//!
//! 数据全部来自客户端自己的区块副本：`client_block_states` 一次批量读一片立方区域的
//! 方块状态 id，再按 id 缓存解析出 `power` 与四个方向。渲染在
//! `submit_custom_geometry` 里用世界空间的四边形和文字画，不写世界、不问服务端，
//! 所以单人、局域网、别人的服都能用。

mod draw;
mod wires;

use mod_api::{
    ClientHost, ClientTickPostEvent, Hooks, Registrar, RegistrationContext, SettingSpec,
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
                "在每格红石线上写它的信号强度（0～15），字用游戏自带的字体、带原版名牌那种深色底。关掉只留电缆。",
            ),
        );
        let _ = r.register_setting(
            SettingSpec::choice("size", "数字大小", ["小", "中", "大"], 1).tooltip(
                "信号数字的大小。数字按名字牌那样始终面向镜头，并且离远了也不会变小，站在远处也读得出来。",
            ),
        );
        let _ = r.register_setting(
            SettingSpec::choice("range", "显示半径", ["8 格", "12 格", "16 格"], 1).tooltip(
                "以自己为中心扫描红石线的半径（上下各 8 格）。半径越大覆盖越广，读方块状态也越费一点；红石线路一般都在身边，12 格够用。",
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

    /// 每帧世界几何：把缓存的电缆与数字画出来。
    fn submit_custom_geometry(
        &self,
        host: &dyn ClientHost,
        event: &mut SubmitCustomGeometryEvent<'_>,
    ) {
        draw::draw(host, event);
    }
}
