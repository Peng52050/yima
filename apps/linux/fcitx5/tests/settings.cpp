//! 配置入口向 Fcitx5 配置工具提供唯一的外部设置命令。
#include "yima.h"
#include <cassert>
#include <cstdlib>
#include <fstream>
#include <fcitx-config/rawconfig.h>

int main() {
    char program[] = "yima-settings-test";
    char disable[] = "--disable=all";
    char *arguments[] = {program, disable, nullptr};
    fcitx::Instance instance(2, arguments);
    instance.initialize();
    fcitx::YimaEngine engine(&instance.addonManager());
    fcitx::InputMethodEntry entry("yima", "yima", "zh_CN", "yima");
    const auto *config = engine.getConfigForInputMethod(entry);
    assert(config);
    fcitx::RawConfig description;
    config->dumpDescription(description);
    const auto type = description.get(config->typeName());
    assert(type && type->subItems().size() == 1);
    const auto option = type->get("Settings");
    assert(option && option->get("Type")->value() == "External");
    assert(option->get("External")->value() == "yima-settings");
    char temporary[] = "/tmp/yima-settings-XXXXXX";
    const auto *created = mkdtemp(temporary);
    assert(created);
    const std::filesystem::path directory(created);
    const auto prefix = directory / "prefix with spaces";
    const auto executable = prefix / "bin/yima-settings";
    std::filesystem::create_directories(executable.parent_path());
    std::ofstream(executable) << "#!/bin/sh\n";
    const auto library = prefix / "lib/x86_64-linux-gnu/fcitx5/yima.so";
    assert(yima::settingsCommandForLibrary(library) == "yima-settings");
    std::filesystem::permissions(executable, std::filesystem::perms::owner_exec,
                                 std::filesystem::perm_options::add);
    assert(yima::settingsCommandForLibrary(library) == "\"" + executable.string() + "\"");
    const auto quotedPrefix = directory / "prefix\"quoted";
    std::filesystem::rename(prefix, quotedPrefix);
    assert(yima::settingsCommandForLibrary(quotedPrefix / "lib/fcitx5/yima.so") ==
           "\"" + directory.string() + "/prefix\"\"\"quoted/bin/yima-settings\"");
    std::filesystem::remove_all(directory);
}
