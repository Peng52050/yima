# YimaServer 内存对照

字形缓存由候选窗和状态条共用。此前同一个绘制实例会保留所有访问过的字形位图、描边路径；换字、换字号或跨 DPI 后会继续增加。现在位图与描边分别保留最多 2 MiB / 2048 条和 1 MiB / 1024 条（不含索引及字体映射），超限逐条回收，大于预算的单个字形照常绘制但不留缓存。大候选窗关闭后释放超过 2 MiB 的复用 DIB，窗口可见时仍复用同一块缓冲。基础词库继续零拷贝映射，未改查词或排序。

## 开发回放

```sh
cargo test --locked -p bamboo-slip --lib text::glyph_cache
cargo test --locked -p bamboo-slip --lib compare_warm_glyph_payload -- --ignored --nocapture
```

后一条在本机可绘制字体上，用同一组字号、字形及亚像素位置对比有界缓存和原始无界 Swash 缓存；逐一核对像素、位置和路径，报告留下的堆负载字节数。这个值不含缓存索引、字体或词库的文件映射，也不是 Windows 整进程工作集。

## Windows 实机

1. 同一机器、账号、输入模式、词库、缩放、模板和显示主题各跑旧版、新版至少三轮，交错运行，也单独记录默认最小包（未启用模型）和用户常用配置。使用隔离测试用户或虚拟机；每轮启动新服务，不要两个版本共用配置或学习文件。跑固定合成文本，不录入真实文字。
2. 启动后空闲 30 秒采样；分别重复普通短句和较长的候选序列、不同字号和跨屏 DPI（100%、150%、200%）。使用可见候选窗及带描边的主题。如需复测大 DIB，增大字体和候选区域并核实窗口物理宽×高 > 524288 像素。每段采样，关闭候选窗后再空闲 30 秒采样；重复 5 轮，观察私有提交是否继续增长。记录不可复现的大窗/DPI 档，不把它记成通过。
3. 每轮固定 PID，分别报告空闲、运行峰值、隐藏后私有字节和工作集，不要混用二者；模型、词库文件映射仍可能计入工作集。核对候选、状态栏、描边、阴影和动画正常，尤其隐藏后重新弹出的第一帧和连续输入延迟。

```powershell
$serverPid = (Get-Process -Name YimaServer -ErrorAction Stop).Id
1..180 | ForEach-Object {
  $p = Get-Process -Id $serverPid -ErrorAction Stop
  [pscustomobject]@{
    Time = Get-Date -Format o
    PID = $p.Id
    PrivateBytes = $p.PrivateMemorySize64
    WorkingSetBytes = $p.WorkingSet64
    PeakWorkingSetBytes = $p.PeakWorkingSet64
  }
  Start-Sleep -Seconds 1
} | Export-Csv -NoTypeInformation 'yima-memory-replay.csv'
```
