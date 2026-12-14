//! 逸码 addon 工厂。
#include "yima.h"
namespace fcitx {
class YimaFactory final : public AddonFactory {
public:
    AddonInstance *create(AddonManager *manager) override { return new YimaEngine(manager); }
};
}
FCITX_ADDON_FACTORY_V2(yima, fcitx::YimaFactory)
