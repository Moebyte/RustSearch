# RustSearch

极速、超低内存的开源 Windows 10/11 全盘文件检索、启动器与文件对话框增强工具（Rust + Win32 + Tauri v2）。

## 核心特性

- **百万文件秒级索引 & 毫秒查询**：独立 `RustSearchService` Windows 服务（`0.77 MB`），直接读取 NTFS MFT + USN Journal 实时增量监听，结合 Rayon 并行与 64 位位掩码预过滤，250 万文件全盘检索仅需数毫秒。
- **空闲零 WebView2 内存**：与 FlowBar、MoeFlyout 同源架构——常驻后台的是纯 Win32 守护进程（~10 MB），仅在双击 `Ctrl` 或打开设置时按需拉起 Tauri v2 (Win11 Acrylic / Mica) 界面，关闭即释放 100% WebView2 内存。
- **完整 Listary 工作流**：
  - **双击 `Ctrl`** 呼出全局搜索（原生支持搜狗/微软拼音输入中文、英文、拼音首字母、多词路径分词如 `moebyte cargo`、过滤语法 `f:` / `ext:pdf` / `a:`）；
  - **文件打开/保存对话框底部跟随浮窗**：支持「资源管理器 / ★ 收藏夹 / 最近目录」一键切换、`Ctrl+G` 瞬切、`Ctrl+F` 搜全盘直达；
  - **终端 `Ctrl+G`**：在 Windows Terminal / PowerShell / CMD 中按 `Ctrl+G` 自动 `cd` 到当前资源管理器目录；
  - **动作菜单（按 `→` 键）**：以管理员运行、资源管理器定位、在此打开终端、复制文件对象（`CF_HDROP`，可直接 `Ctrl+V` 粘贴到微信/桌面）、复制路径/文件名、收藏夹、属性、移入回收站；
  - **网页搜索关键字 & 系统命令 & 内联计算器**：`g`/`bd`/`bi`/`gh`/`zh`/`bl`/`tr` 网页直搜、`wt`/`lock`/`taskmgr`/`recycle`/`ip` 命令、`=128*3.14` 算式即算即复制。
- **在线更新**：内置 GitHub Releases 检查更新与便携/安装双模式支持。

## 快速构建

```powershell
npm install
.\scripts\build-release.ps1
```

## 开源协议

MIT License © Moebyte
