#!/bin/sh
# 卸载逸码：删掉输入法本体（系统级 /Library 与用户级 ~/Library 两处都看），加 --purge 连学习数据、配置、日志一起删。
# 这个脚本会打进 .app 的 Resources 里，装了 pkg 的用户直接运行它。
set -u
purge=0
[ "${1:-}" = "--purge" ] && purge=1

pkill -x yima-macos 2>/dev/null || true
pkill -x yima-settings 2>/dev/null || true
pkill -x yima-clipboard 2>/dev/null || true

if [ -d "/Library/Input Methods/Yima.app" ]; then
    echo "删除 /Library/Input Methods/Yima.app（需要管理员密码）"
    sudo rm -rf "/Library/Input Methods/Yima.app"
    sudo pkgutil --forget app.yima.inputmethod >/dev/null 2>&1 || true
fi
if [ -d "$HOME/Library/Input Methods/Yima.app" ]; then
    echo "删除 ~/Library/Input Methods/Yima.app"
    rm -rf "$HOME/Library/Input Methods/Yima.app"
fi

if [ "$purge" = 1 ]; then
    rm -rf "$HOME/Library/Application Support/Yima" "$HOME/Library/Logs/Yima"
    echo "学习数据、配置与日志已删除"
else
    echo "保留了 ~/Library/Application Support/Yima（学习数据、配置）与 ~/Library/Logs/Yima；要一起删请加 --purge"
fi
echo "已卸载。输入法列表里的「逸码」条目会在注销再登录后消失。"
