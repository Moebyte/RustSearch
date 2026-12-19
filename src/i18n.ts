export type Lang = "zh" | "en";

export function getText(lang: Lang) {
  if (lang === "en") {
    return {
      nav: {
        general: "General & Hotkeys",
        service: "NTFS Index Service",
        web: "Web & Commands",
        favorites: "Favorites",
        about: "About & Updates",
        running: "Running",
        stopped: "Stopped",
        memNote:
          "Idle daemon uses ~10 MB (0 WebView2). Search UI sleeps or exits automatically to free WebView2 RAM.",
      },
      search: {
        placeholder:
          "RustSearch · Files, Apps, Pinyin, Web (g/bd/gh), !exclude, dm:today, size:>10mb...",
        dialogPlaceholder:
          "Search disk files or folders — press Enter to jump file dialog...",
        scopePlaceholder:
          "Find in current folder first (with full-disk matches below)...",
        dialogBadge: "Dialog Jump",
        scopeTag: "This Folder",
        learnedTag: "Learned",
        noMatch:
          "No matches (try f: folder, ext:pdf, !exclude, dm:today, size:>10mb, or g web search)",
        svcOffline: "Index service not running · Click to install",
        previewHint: "Tab Preview",
        actionsHint: "→ Actions",
        openHint: "↵ Open",
        jumpHint: "↵ Jump",
        revealHint: "Ctrl+↵ Reveal",
        actionsTitle: "Actions",
        backList: "← Back",
        appTag: "App",
        webTag: "Web",
        cmdTag: "Cmd",
        calcTag: "Calc",
        customTag: "Custom",
      },
      about: {
        tagline:
          "Ultra-fast NTFS MFT search · Double-Ctrl launcher · Windows 11 File Dialog enhancer",
        portable: "Portable",
        installed: "Installed",
        homepage: "GitHub",
        publisherTitle: "Built by Moebyte",
        publisherSub:
          "Same zero-idle-WebView2 architecture as FlowBar & MoeFlyout · Zero telemetry",
        updateTitle: "Online Updates",
        updateDesc:
          "Matches current installer / portable ZIP, strictly verifies SHA256SUMS.txt, and supports one-click seamless upgrade",
        checkBtn: "Check for Updates",
        checking: "Checking...",
        upToDate: (v: string) => `You are on the latest version (v${v})`,
        foundNew: (v: string) => `New version available: ${v}`,
        oneClickUpdate: "One-Click Upgrade (SHA-256)",
        downloading: "Downloading & verifying SHA-256...",
        applying: "SHA-256 verified! Exiting gracefully and applying update...",
        missingSums: "Release is missing SHA256SUMS.txt; one-click install blocked for security.",
        goDownload: "Release Page",
        repoLabel: "Update Repo:",
        mirrorPlaceholder: "Optional mirror prefix (e.g. https://gh-proxy.com)",
        saveRepo: "Save",
        creditsTitle: "Credits & License",
        creditsBody:
          "Inspired by Listary and Everything. Clean-room rewrite in Rust + Win32 + Tauri v2 under the MIT license. All indexing runs 100% locally.",
        configLabel: "Config:",
      },
    };
  }

  return {
    nav: {
      general: "常规与快捷键",
      service: "NTFS 索引服务",
      web: "网页与自定义命令",
      favorites: "收藏夹",
      about: "关于与更新",
      running: "运行中",
      stopped: "未启动",
      memNote:
        "常驻守护进程仅 ~10 MB（零 WebView2）；搜索框支持智能休眠瞬开，超时自动退出释放全部内存。",
    },
    search: {
      placeholder:
        "RustSearch · 搜文件 / 应用 / 全拼 / !排除词 / dm:today / size:>10mb / 算式...",
      dialogPlaceholder: "搜索全盘文件或文件夹，回车跳转当前文件框...",
      scopePlaceholder: "优先搜当前文件夹（下方自动附带全盘结果）...",
      dialogBadge: "文件框直达",
      scopeTag: "当前目录",
      learnedTag: "记忆置顶",
      noMatch:
        "未找到匹配项（支持 f: 文件夹 / ext:pdf / !排除词 / dm:today / size:>10mb / g 谷歌）",
      svcOffline: "索引服务未运行 · 点此安装",
      previewHint: "Tab 预览",
      actionsHint: "→ 动作",
      openHint: "↵ 打开",
      jumpHint: "↵ 跳转",
      revealHint: "Ctrl+↵ 定位",
      actionsTitle: "动作",
      backList: "← 返回",
      appTag: "应用",
      webTag: "网页",
      cmdTag: "命令",
      calcTag: "计算器",
      customTag: "自定义",
    },
    about: {
      tagline:
        "极速 NTFS MFT 全盘检索 · 双击 Ctrl 启动器 · Windows 11 文件对话框增强",
      portable: "绿色便携版",
      installed: "标准安装版",
      homepage: "GitHub 主页",
      publisherTitle: "Moebyte 出品",
      publisherSub:
        "与 FlowBar、MoeFlyout 同源架构 · 零遥测 · 空闲 0 WebView2 内存",
      updateTitle: "在线更新",
      updateDesc:
        "自动匹配当前安装版 / 便携 ZIP 并严格校验 SHA256SUMS.txt，支持一键无缝升级重启",
      checkBtn: "检查更新",
      checking: "检查中...",
      upToDate: (v: string) => `当前已是最新版本 (v${v})`,
      foundNew: (v: string) => `发现新版本 ${v}`,
      oneClickUpdate: "一键自动更新 (SHA-256)",
      downloading: "正在下载并校验 SHA-256...",
      applying: "校验通过！正在优雅退出旧进程并自动应用新版…",
      missingSums: "该版本缺少 SHA256SUMS.txt，已拒绝自动安装，请前往发布页手动下载。",
      goDownload: "发布页",
      repoLabel: "更新源：",
      mirrorPlaceholder: "可选加速镜像前缀（如 https://gh-proxy.com）",
      saveRepo: "保存",
      creditsTitle: "致谢与开源协议",
      creditsBody:
        "RustSearch 灵感源自 Listary 与 Everything，完全采用 Rust + Win32 + Tauri v2 原生重写，以 MIT 协议开源。所有索引均在本地完成，不上传任何文件信息。",
      configLabel: "配置文件：",
    },
  };
}
