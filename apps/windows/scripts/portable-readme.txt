yima 输入法 Windows 便携版 (Portable)
=====================================

1. 主程序入口：直接双击根目录的 yima.exe
   - 提供统一图形控制中心，可实时查看 TSF 与服务状态
   - 一键完成：启用并注册输入法（自动提权）、打开设置 (YimaConfig.exe)、启动/重启服务 (YimaServer.exe)、停用并卸载
   - 命令行直达：yima.exe --register | --unregister | --start | --stop | --hook | --settings

2. 目录结构：
   - yima.exe        主控程序入口
   - bin\            运行时组件（YimaServer.exe、YimaConfig.exe、yima_tsf.dll）
   - data\           静态只读基础数据（generated\ 与 assets\）
   - user\           用户配置与定制目录（config.toml、schemes\、dicts\、reverse\、fonts\、themes\）
   - logs\           运行日志

3. 外观与方案定制：
   - 首次启动的具体主题、布局和模型状态见文末生成的配置小结
   - 输入方案（形码、双拼、辅码）统一放 user\schemes\，用户词库放 user\dicts\，主题放 user\themes\

解压到新目录即可直接使用：点击「启用并注册输入法」会自动清除旧路径或同路径的既有 TSF 注册信息与状态栏图标，并全新注册当前目录。不要覆盖正在运行的旧版；确认新版正常后再迁移 user 目录。
SHA-256 核对文件完整性，不能代替代码签名或实机验收。

4. 引用说明与致谢：
   - 逸码输入法（Yima）基于青简输入法（https://gitee.com/qingjian-team/qingjian）开发与优化，谨向青简输入法团队致以诚挚感谢。
