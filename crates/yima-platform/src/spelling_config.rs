//! 在桌面启动、热加载和验证工具中共用的拼写规则应用入口。

use yima_core::Engine;

use crate::Config;

/// 用户规则默认关闭；格式错误时保留内置纠错，不把输入串写进日志。
pub fn apply_spelling_rules(engine: &mut Engine, config: &Config) {
    engine.set_super_abbreviation(config.general.super_abbreviation);
    if config.general.super_abbreviation && config.super_abbreviation_rules.enabled {
        engine.set_super_abbrev_profile(config.super_abbreviation_rules.effective_profile());
    } else {
        engine.set_super_abbrev_profile(yima_core::SuperAbbrevProfile::default());
    }
    engine.set_uv_equivalence(config.general.uv_equivalence);
    engine.set_tolerant_spelling(config.general.tolerant_spelling);
    if engine
        .set_tolerant_spelling_aliases(config.tolerant_spelling_rules.effective_tolerant())
        .is_err()
    {
        tracing::warn!("Custom tolerant spelling rules were rejected");
    }
    if engine
        .set_spelling_rules(config.spelling_rules.effective())
        .is_err()
    {
        tracing::warn!("Custom spelling rules were rejected; keeping the previous rules");
    }
}
