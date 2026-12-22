import React, { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  CheckCircle2,
  Folder,
  FolderPlus,
  Globe,
  HardDrive,
  Info,
  Plus,
  RefreshCw,
  Server,
  ShieldCheck,
  Sliders,
  Star,
  Terminal,
  Trash2,
} from "lucide-react";
import { getText } from "../i18n";
import type {
  AppConfig,
  CustomCommand,
  RuntimeInfo,
  ServiceOverview,
  WebSearchRule,
} from "../types";
import { AboutPage } from "./AboutPage";
import { RustSearchIcon, RustSearchWordmark } from "./BrandLogos";

interface Props {
  dark: boolean;
  accentColor: string;
  config: AppConfig;
  initialTab?: string | null;
  autoCheckUpdate?: boolean;
  onConfigChange: (next: AppConfig) => void;
}

type NavTab = "general" | "service" | "web" | "favorites" | "about";

const FluentToggle: React.FC<{
  checked: boolean;
  onChange: (v: boolean) => void;
  accentColor: string;
}> = ({ checked, onChange, accentColor }) => (
  <button
    type="button"
    role="switch"
    aria-checked={checked}
    onClick={() => onChange(!checked)}
    style={checked ? { backgroundColor: accentColor } : undefined}
    className={`relative inline-flex h-5 w-10 shrink-0 items-center rounded-full transition-colors cursor-pointer ${
      checked ? "" : "bg-zinc-400/40 border border-zinc-400/50"
    }`}
  >
    <span
      className={`inline-block h-3.5 w-3.5 rounded-full bg-white shadow-xs transition-transform ${
        checked ? "translate-x-[22px]" : "translate-x-[3px]"
      }`}
    />
  </button>
);

export const SettingsView: React.FC<Props> = ({
  dark,
  accentColor,
  config,
  initialTab,
  autoCheckUpdate = false,
  onConfigChange,
}) => {
  const t = getText(config.language);
  const zh = config.language !== "en";

  const resolveTab = (v?: string | null): NavTab => {
    if (v === "service" || v === "web" || v === "favorites" || v === "about") {
      return v;
    }
    return "general";
  };

  const [tab, setTab] = useState<NavTab>(resolveTab(initialTab));
  const [svc, setSvc] = useState<ServiceOverview | null>(null);
  const [runtime, setRuntime] = useState<RuntimeInfo | null>(null);
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const [excludeText, setExcludeText] = useState(config.excludePatterns.join("\n"));
  const [watchDirDraft, setWatchDirDraft] = useState("");

  // New Web Search rule draft
  const [newKw, setNewKw] = useState("");
  const [newWebName, setNewWebName] = useState("");
  const [newUrl, setNewUrl] = useState("");

  // New Custom Command draft
  const [cmdKw, setCmdKw] = useState("");
  const [cmdName, setCmdName] = useState("");
  const [cmdProg, setCmdProg] = useState("");
  const [cmdArgs, setCmdArgs] = useState("");

  // New Favorite draft
  const [newFavPath, setNewFavPath] = useState("");

  useEffect(() => {
    if (initialTab) setTab(resolveTab(initialTab));
  }, [initialTab]);

  const refreshService = async () => {
    try {
      const overview = await invoke<ServiceOverview>("get_service_overview");
      setSvc(overview);
    } catch {
      // ignore
    }
  };

  useEffect(() => {
    refreshService();
    invoke<RuntimeInfo>("get_runtime_info")
      .then(setRuntime)
      .catch(() => {});
    const timer = setInterval(refreshService, 2500);
    return () => clearInterval(timer);
  }, []);

  useEffect(() => {
    setExcludeText(config.excludePatterns.join("\n"));
  }, [config.excludePatterns]);

  const updateConfig = async (patch: Partial<AppConfig>) => {
    const next = { ...config, ...patch };
    try {
      const saved = await invoke<AppConfig>("save_config", { newConfig: next });
      onConfigChange(saved);
    } catch (e) {
      setNotice(`Save failed: ${String(e)}`);
    }
  };

  const handleInstallService = async () => {
    setBusy(true);
    setNotice(zh ? "正在请求 UAC 安装并启动 RustSearchService..." : "Requesting UAC to install RustSearchService...");
    try {
      await invoke("install_service");
      setTimeout(() => {
        refreshService();
        setBusy(false);
        setNotice(zh ? "服务安装指令已发送，正在建立全盘 NTFS 索引..." : "Service install triggered.");
      }, 1500);
    } catch (e) {
      setBusy(false);
      setNotice(String(e));
    }
  };

  const handleUninstallService = async () => {
    setBusy(true);
    try {
      await invoke("uninstall_service");
      setTimeout(() => {
        refreshService();
        setBusy(false);
        setNotice(zh ? "服务已卸载。" : "Service uninstalled.");
      }, 1200);
    } catch (e) {
      setBusy(false);
      setNotice(String(e));
    }
  };

  const handleReindex = async () => {
    setBusy(true);
    try {
      await invoke("trigger_reindex");
      setNotice(zh ? "已触发全盘 NTFS MFT 与自定义目录重新扫描" : "Full reindex triggered.");
      setTimeout(() => {
        refreshService();
        setBusy(false);
      }, 1000);
    } catch (e) {
      setBusy(false);
      setNotice(String(e));
    }
  };

  const handleAddWatchDir = () => {
    const p = watchDirDraft.trim().replace(/^"|"$/g, "");
    if (!p) return;
    const next = Array.from(new Set([...config.extraWatchDirs, p]));
    void updateConfig({ extraWatchDirs: next });
    setWatchDirDraft("");
    setNotice(zh ? `已添加监视目录：${p}` : `Added watch folder: ${p}`);
  };

  const handleAddWebRule = () => {
    const kw = newKw.trim().toLowerCase();
    const name = newWebName.trim() || kw;
    const url = newUrl.trim();
    if (!kw || !url.includes("{query}")) {
      setNotice(zh ? "请输入关键字以及包含 {query} 占位符的 URL 模板" : "Keyword and URL with {query} required.");
      return;
    }
    const next: WebSearchRule[] = [
      ...config.webSearches.filter((r) => r.keyword !== kw),
      { keyword: kw, name, urlTemplate: url },
    ];
    void updateConfig({ webSearches: next });
    setNewKw("");
    setNewWebName("");
    setNewUrl("");
  };

  const handleAddCustomCmd = () => {
    const kw = cmdKw.trim().toLowerCase();
    const prog = cmdProg.trim();
    if (!kw || !prog) {
      setNotice(zh ? "请输入触发关键字和程序路径" : "Keyword and program path required.");
      return;
    }
    const next: CustomCommand[] = [
      ...config.customCommands.filter((c) => c.keyword !== kw),
      {
        keyword: kw,
        name: cmdName.trim() || kw,
        program: prog,
        args: cmdArgs.trim(),
      },
    ];
    void updateConfig({ customCommands: next });
    setCmdKw("");
    setCmdName("");
    setCmdProg("");
    setCmdArgs("");
  };

  const handleAddFavorite = () => {
    const p = newFavPath.trim().replace(/^"|"$/g, "");
    if (!p) return;
    const name = p.split(/[\\/]/).filter(Boolean).pop() || p;
    const next = [
      ...config.favorites.filter((f) => f.path.toLowerCase() !== p.toLowerCase()),
      { name, path: p, isDir: true },
    ];
    void updateConfig({ favorites: next });
    setNewFavPath("");
  };

  const cardClass = dark
    ? "bg-[#252832]/80 border-white/10"
    : "bg-white/85 border-black/8 shadow-xs";

  const navItems: { id: NavTab; label: string; icon: React.ReactNode; badge?: string }[] = [
    { id: "general", label: t.nav.general, icon: <Sliders className="w-4 h-4" /> },
    {
      id: "service",
      label: t.nav.service,
      icon: <Server className="w-4 h-4" />,
      badge: svc?.pipeConnected ? t.nav.running : t.nav.stopped,
    },
    { id: "web", label: t.nav.web, icon: <Globe className="w-4 h-4" /> },
    {
      id: "favorites",
      label: t.nav.favorites,
      icon: <Star className="w-4 h-4" />,
      badge: config.favorites.length > 0 ? String(config.favorites.length) : undefined,
    },
    { id: "about", label: t.nav.about, icon: <Info className="w-4 h-4" /> },
  ];

  return (
    <div
      className={`h-full w-full flex ${
        dark
          ? "bg-[#191b22]/88 text-zinc-100"
          : "bg-[#f3f5fa]/88 text-zinc-900"
      }`}
    >
      {/* Win11 NavigationView Sidebar */}
      <aside
        className={`w-56 shrink-0 flex flex-col p-3 border-r ${
          dark ? "border-white/10 bg-black/20" : "border-black/6 bg-white/50"
        }`}
      >
        <div className="flex items-center gap-2.5 px-2.5 py-2 mb-3">
          <RustSearchIcon className="h-8 w-8 shrink-0" />
          <div className="min-w-0">
            <RustSearchWordmark className="text-base block leading-tight" />
            <span className={`text-[11px] ${dark ? "text-zinc-400" : "text-zinc-500"}`}>
              v{runtime?.version || "0.4.3"}
            </span>
          </div>
        </div>

        <nav className="space-y-1 flex-1">
          {navItems.map((item) => {
            const active = tab === item.id;
            return (
              <button
                key={item.id}
                type="button"
                onClick={() => setTab(item.id)}
                className={`relative w-full flex items-center gap-2.5 px-3 py-2.5 rounded-xl text-[13px] font-medium transition cursor-pointer ${
                  active
                    ? dark
                      ? "bg-white/10 text-white"
                      : "bg-white text-zinc-900 shadow-2xs ring-1 ring-black/6"
                    : dark
                    ? "text-zinc-400 hover:bg-white/5 hover:text-zinc-200"
                    : "text-zinc-600 hover:bg-black/4 hover:text-zinc-900"
                }`}
              >
                {active && (
                  <span
                    className="absolute left-1 top-1/2 -translate-y-1/2 w-[3px] h-4 rounded-full"
                    style={{ backgroundColor: accentColor }}
                  />
                )}
                <span className="ml-0.5">{item.icon}</span>
                <span className="flex-1 text-left truncate">{item.label}</span>
                {item.badge && (
                  <span
                    className={`px-1.5 py-0.5 rounded-md text-[10px] font-semibold ${
                      item.badge === t.nav.running
                        ? "bg-emerald-500/15 text-emerald-500"
                        : item.badge === t.nav.stopped
                        ? "bg-amber-500/15 text-amber-500"
                        : dark
                        ? "bg-white/10 text-zinc-300"
                        : "bg-black/5 text-zinc-600"
                    }`}
                  >
                    {item.badge}
                  </span>
                )}
              </button>
            );
          })}
        </nav>

        <div
          className={`mt-2 rounded-xl p-2.5 text-[11px] leading-relaxed ${
            dark ? "bg-white/5 text-zinc-400" : "bg-black/4 text-zinc-500"
          }`}
        >
          {t.nav.memNote}
        </div>
      </aside>

      {/* Content Area */}
      <main className="flex-1 overflow-y-auto p-6">
        <div className="max-w-2xl mx-auto space-y-4">
          {notice && (
            <div className="flex items-center justify-between px-3.5 py-2.5 rounded-xl text-xs bg-blue-500/15 text-blue-500 border border-blue-500/20">
              <span>{notice}</span>
              <button
                type="button"
                onClick={() => setNotice(null)}
                className="opacity-70 hover:opacity-100 cursor-pointer ml-3"
              >
                ✕
              </button>
            </div>
          )}

          {tab === "general" && (
            <>
              <h2 className="text-lg font-bold">{t.nav.general}</h2>

              <section className={`rounded-2xl border p-5 space-y-4 backdrop-blur-md ${cardClass}`}>
                <div className="flex items-center justify-between gap-4">
                  <div>
                    <div className="text-sm font-medium">
                      {zh ? "双击 Ctrl 呼出全局搜索框" : "Double-Tap Ctrl to Open Launcher"}
                    </div>
                    <div className={`text-xs mt-0.5 ${dark ? "text-zinc-400" : "text-zinc-500"}`}>
                      {zh
                        ? "原生支持搜狗/微软拼音中文、全拼、多音字与 Tab 快速预览"
                        : "Ignores Ctrl+C/V combos; supports Tab Quick Look & full IME"}
                    </div>
                  </div>
                  <FluentToggle
                    checked={config.doubleCtrlEnabled}
                    onChange={(v) => updateConfig({ doubleCtrlEnabled: v })}
                    accentColor={accentColor}
                  />
                </div>

                <div className="flex items-center justify-between gap-4">
                  <div className="text-sm font-medium">
                    {zh
                      ? `双击 Ctrl 间隔：${config.doubleCtrlMs} ms`
                      : `Double-Ctrl Window: ${config.doubleCtrlMs} ms`}
                  </div>
                  <input
                    type="range"
                    min={200}
                    max={600}
                    step={20}
                    value={config.doubleCtrlMs}
                    onChange={(e) => updateConfig({ doubleCtrlMs: Number(e.target.value) })}
                    className="w-44 accent-blue-600"
                  />
                </div>

                {/* Smart Keep-Alive Policy */}
                <div className="flex items-center justify-between gap-4">
                  <div>
                    <div className="text-sm font-medium">
                      {zh ? "搜索窗内存策略（智能休眠）" : "Search UI Memory Mode"}
                    </div>
                    <div className={`text-xs mt-0.5 ${dark ? "text-zinc-400" : "text-zinc-500"}`}>
                      {zh
                        ? "「常驻瞬开」支持后台静默预热、全天 <16ms 随按随弹；限时休眠则在超时后释放全部 WebView2 内存"
                        : "Always Warm preloads silently for <16ms instant popup all day; timed modes exit to 0 MB WebView2"}
                    </div>
                  </div>
                  <div className={`flex p-1 rounded-xl shrink-0 ${dark ? "bg-black/30" : "bg-black/5"}`}>
                    {[
                      { secs: 0, label: zh ? "立即释放" : "0s" },
                      { secs: 180, label: zh ? "3分钟" : "3m" },
                      { secs: 600, label: zh ? "10分钟" : "10m" },
                      { secs: 86400, label: zh ? "常驻瞬开" : "Always" },
                    ].map((opt) => (
                      <button
                        key={opt.secs}
                        type="button"
                        onClick={() => updateConfig({ searchKeepAliveSecs: opt.secs })}
                        style={
                          (opt.secs === 86400
                            ? config.searchKeepAliveSecs >= 86400
                            : config.searchKeepAliveSecs === opt.secs)
                            ? { backgroundColor: accentColor }
                            : undefined
                        }
                        className={`px-2.5 py-1 rounded-lg text-xs font-medium cursor-pointer transition ${
                          (opt.secs === 86400
                            ? config.searchKeepAliveSecs >= 86400
                            : config.searchKeepAliveSecs === opt.secs)
                            ? "text-white shadow-2xs"
                            : dark
                            ? "text-zinc-300 hover:text-white"
                            : "text-zinc-600 hover:text-zinc-900"
                        }`}
                      >
                        {opt.label}
                      </button>
                    ))}
                  </div>
                </div>

                <div className={`h-px ${dark ? "bg-white/8" : "bg-black/6"}`} />

                <div className="flex items-center justify-between gap-4">
                  <div>
                    <div className="text-sm font-medium">
                      {zh ? "文件对话框底部跟随浮窗" : "File Dialog Bottom Dock Bar"}
                    </div>
                    <div className={`text-xs mt-0.5 ${dark ? "text-zinc-400" : "text-zinc-500"}`}>
                      {zh
                        ? "兼容资源管理器 / Total Commander / Directory Opus，支持 Ctrl+G 瞬切与 Ctrl+F 搜全盘"
                        : "Zero-WebView2 native bar supporting Explorer, Total Commander & DOpus"}
                    </div>
                  </div>
                  <FluentToggle
                    checked={config.dialogDockEnabled}
                    onChange={(v) => updateConfig({ dialogDockEnabled: v })}
                    accentColor={accentColor}
                  />
                </div>

                <div className="flex items-center justify-between gap-4">
                  <div>
                    <div className="text-sm font-medium">
                      {zh ? "Quick Switch：点资源管理器自动跳转文件框" : "Quick Switch Auto-Follow"}
                    </div>
                    <div className={`text-xs mt-0.5 ${dark ? "text-zinc-400" : "text-zinc-500"}`}>
                      {zh
                        ? "保存/打开框激活时点击资源管理器窗口即自动跳转并切回（2 秒内再点可进子目录）"
                        : "Click any file manager window while a dialog is open to jump automatically"}
                    </div>
                  </div>
                  <FluentToggle
                    checked={config.quickSwitchAutoFollow}
                    onChange={(v) => updateConfig({ quickSwitchAutoFollow: v })}
                    accentColor={accentColor}
                  />
                </div>

                <div className="space-y-2.5">
                  <div className="flex items-center justify-between gap-4">
                    <div>
                      <div className="text-sm font-medium">
                        {zh ? "剪贴板路径自动跳转" : "Clipboard Path Auto-Jump"}
                      </div>
                      <div className={`text-xs mt-0.5 ${dark ? "text-zinc-400" : "text-zinc-500"}`}>
                        {zh
                          ? "仅在有效时长内新复制的本地路径会自动跳转；超时后不抢跳，仍保留底栏置顶卡片供手动点击"
                          : "Auto-jump only for paths copied within the active window; older paths stay clickable on the dock"}
                      </div>
                    </div>
                    <FluentToggle
                      checked={config.clipboardAutoJump}
                      onChange={(v) => updateConfig({ clipboardAutoJump: v })}
                      accentColor={accentColor}
                    />
                  </div>
                  {config.clipboardAutoJump && (
                    <div className="flex items-center justify-between gap-4 pl-3">
                      <span className={`text-xs ${dark ? "text-zinc-400" : "text-zinc-500"}`}>
                        {zh ? "自动跳转有效时长" : "Clipboard Freshness Window"}
                      </span>
                      <div className={`flex p-0.5 rounded-xl ${dark ? "bg-black/30" : "bg-black/5"}`}>
                        {[
                          { v: 30, l: zh ? "30 秒" : "30s" },
                          { v: 60, l: zh ? "1 分钟" : "1m" },
                          { v: 180, l: zh ? "3 分钟" : "3m" },
                          { v: 300, l: zh ? "5 分钟" : "5m" },
                          { v: 0, l: zh ? "不限" : "Always" },
                        ].map((opt) => (
                          <button
                            key={opt.v}
                            type="button"
                            onClick={() => updateConfig({ clipboardAutoJumpSecs: opt.v })}
                            style={
                              config.clipboardAutoJumpSecs === opt.v
                                ? { backgroundColor: accentColor }
                                : undefined
                            }
                            className={`px-2.5 py-1 rounded-lg text-[11px] font-medium cursor-pointer transition ${
                              config.clipboardAutoJumpSecs === opt.v
                                ? "text-white shadow-2xs"
                                : dark
                                ? "text-zinc-300"
                                : "text-zinc-600"
                            }`}
                          >
                            {opt.l}
                          </button>
                        ))}
                      </div>
                    </div>
                  )}
                </div>

                <div className="flex items-center justify-between gap-4">
                  <div>
                    <div className="text-sm font-medium">
                      {zh ? "文件对话框鼠标中键快捷菜单" : "Dialog Middle-Click Quick Menu"}
                    </div>
                    <div className={`text-xs mt-0.5 ${dark ? "text-zinc-400" : "text-zinc-500"}`}>
                      {zh
                        ? "在打开/保存对话框内按鼠标中键弹出快捷目录菜单"
                        : "Middle-click inside file dialogs for quick folder menu"}
                    </div>
                  </div>
                  <FluentToggle
                    checked={config.dialogMiddleClickMenu}
                    onChange={(v) => updateConfig({ dialogMiddleClickMenu: v })}
                    accentColor={accentColor}
                  />
                </div>

                <div className="flex items-center justify-between gap-4">
                  <div>
                    <div className="text-sm font-medium">
                      {zh ? "全屏游戏/视频时自动暂停双击 Ctrl" : "Pause Double-Ctrl in Fullscreen Games"}
                    </div>
                    <div className={`text-xs mt-0.5 ${dark ? "text-zinc-400" : "text-zinc-500"}`}>
                      {zh
                        ? "检测到独占全屏或无边框全屏游戏时自动免打扰，连按 Ctrl 蹲起绝不弹窗抢焦点、不卡键位"
                        : "Automatically suppress Double-Ctrl launcher during exclusive or borderless fullscreen games"}
                    </div>
                  </div>
                  <FluentToggle
                    checked={config.pauseInFullscreen}
                    onChange={(v) => updateConfig({ pauseInFullscreen: v })}
                    accentColor={accentColor}
                  />
                </div>

                <div className="flex items-center justify-between gap-4">
                  <div>
                    <div className="text-sm font-medium">
                      {zh ? "资源管理器原地「即输即搜」" : "Explorer Find-as-you-Type"}
                    </div>
                    <div className={`text-xs mt-0.5 ${dark ? "text-zinc-400" : "text-zinc-500"}`}>
                      {zh
                        ? "在资源管理器文件列表直接敲字母/数字，右下角瞬弹当前目录搜索框（重命名与地址栏自动避让）"
                        : "Start typing in Explorer file list to search current folder at bottom-right"}
                    </div>
                  </div>
                  <FluentToggle
                    checked={config.explorerTypeToSearch}
                    onChange={(v) => updateConfig({ explorerTypeToSearch: v })}
                    accentColor={accentColor}
                  />
                </div>

                <div className="flex items-center justify-between gap-4">
                  <div>
                    <div className="text-sm font-medium">
                      {zh ? "终端窗口按 Ctrl+G 自动 cd" : "Terminal Ctrl+G Auto-cd"}
                    </div>
                    <div className={`text-xs mt-0.5 ${dark ? "text-zinc-400" : "text-zinc-500"}`}>
                      {zh
                        ? "在 Windows Terminal / PowerShell / CMD 中按 Ctrl+G 跳转到当前资源管理器目录"
                        : "Press Ctrl+G in Windows Terminal / PowerShell to cd to active folder"}
                    </div>
                  </div>
                  <FluentToggle
                    checked={config.terminalCtrlG}
                    onChange={(v) => updateConfig({ terminalCtrlG: v })}
                    accentColor={accentColor}
                  />
                </div>

                <div className={`h-px ${dark ? "bg-white/8" : "bg-black/6"}`} />

                <div className="flex items-center justify-between gap-4">
                  <div className="text-sm font-medium">{zh ? "开机自启" : "Launch at Startup"}</div>
                  <FluentToggle
                    checked={config.autoStart}
                    onChange={(v) => updateConfig({ autoStart: v })}
                    accentColor={accentColor}
                  />
                </div>

                <div className="flex items-center justify-between gap-4">
                  <div className="text-sm font-medium">{zh ? "界面语言 / Language" : "Language"}</div>
                  <div className={`flex p-1 rounded-xl ${dark ? "bg-black/30" : "bg-black/5"}`}>
                    {(["zh", "en"] as const).map((l) => (
                      <button
                        key={l}
                        type="button"
                        onClick={() => updateConfig({ language: l })}
                        style={config.language === l ? { backgroundColor: accentColor } : undefined}
                        className={`px-3 py-1 rounded-lg text-xs font-medium cursor-pointer transition ${
                          config.language === l
                            ? "text-white shadow-2xs"
                            : dark
                            ? "text-zinc-300"
                            : "text-zinc-600"
                        }`}
                      >
                        {l === "zh" ? "简体中文" : "English"}
                      </button>
                    ))}
                  </div>
                </div>

                <div className="flex items-center justify-between gap-4">
                  <div className="text-sm font-medium">
                    {zh ? "主题外观 (Win11 Mica / Acrylic)" : "Theme (Win11 Mica / Acrylic)"}
                  </div>
                  <div className={`flex p-1 rounded-xl ${dark ? "bg-black/30" : "bg-black/5"}`}>
                    {(["system", "light", "dark"] as const).map((th) => (
                      <button
                        key={th}
                        type="button"
                        onClick={() => updateConfig({ theme: th })}
                        style={config.theme === th ? { backgroundColor: accentColor } : undefined}
                        className={`px-3 py-1 rounded-lg text-xs font-medium cursor-pointer transition ${
                          config.theme === th
                            ? "text-white shadow-2xs"
                            : dark
                            ? "text-zinc-300"
                            : "text-zinc-600"
                        }`}
                      >
                        {th === "system"
                          ? zh
                            ? "跟随系统"
                            : "System"
                          : th === "light"
                          ? zh
                            ? "浅色"
                            : "Light"
                          : zh
                          ? "深色"
                          : "Dark"}
                      </button>
                    ))}
                  </div>
                </div>
              </section>
            </>
          )}

          {tab === "service" && (
            <>
              <h2 className="text-lg font-bold">{t.nav.service}</h2>

              <section className={`rounded-2xl border p-5 space-y-4 backdrop-blur-md ${cardClass}`}>
                <div className="flex items-center justify-between">
                  <div>
                    <div className="text-sm font-semibold">RustSearchService (Arena + 快照加速)</div>
                    <p className={`text-xs mt-0.5 ${dark ? "text-zinc-400" : "text-zinc-500"}`}>
                      紧凑连续 Arena 内存池 + MFT 二进制快照冷启动 + USN Journal 实时增量
                    </p>
                  </div>
                  <span
                    className={`px-2.5 py-1 rounded-full text-xs font-semibold flex items-center gap-1.5 shrink-0 ${
                      svc?.pipeConnected
                        ? "bg-emerald-500/15 text-emerald-500"
                        : "bg-amber-500/15 text-amber-500"
                    }`}
                  >
                    <CheckCircle2 className="w-3.5 h-3.5" />
                    {svc?.pipeConnected
                      ? svc.indexStatus?.scanning
                        ? "扫描中"
                        : svc.indexStatus?.loadedFromSnapshot
                        ? "快照秒启"
                        : t.nav.running
                      : svc?.installed
                      ? "未运行"
                      : "未安装"}
                  </span>
                </div>

                {svc?.indexStatus && (
                  <div className="grid grid-cols-3 gap-3">
                    <div className={`rounded-xl p-3 ${dark ? "bg-white/5" : "bg-black/[0.03]"}`}>
                      <div className="text-[11px] text-zinc-400">总索引条数</div>
                      <div className="text-lg font-bold mt-0.5">
                        {svc.indexStatus.totalEntries.toLocaleString()}
                      </div>
                    </div>
                    <div className={`rounded-xl p-3 ${dark ? "bg-white/5" : "bg-black/[0.03]"}`}>
                      <div className="text-[11px] text-zinc-400">加载/扫描耗时</div>
                      <div className="text-lg font-bold mt-0.5">
                        {(svc.indexStatus.lastScanMs / 1000).toFixed(2)} s
                      </div>
                    </div>
                    <div className={`rounded-xl p-3 ${dark ? "bg-white/5" : "bg-black/[0.03]"}`}>
                      <div className="text-[11px] text-zinc-400">NTFS 卷 / 自定义</div>
                      <div className="text-lg font-bold mt-0.5">
                        {svc.indexStatus.volumes.length} 卷
                        {svc.indexStatus.extraEntries > 0
                          ? ` + ${svc.indexStatus.extraEntries}`
                          : ""}
                      </div>
                    </div>
                  </div>
                )}

                {svc?.indexStatus && svc.indexStatus.volumes.length > 0 && (
                  <div className="flex flex-wrap gap-2">
                    {svc.indexStatus.volumes.map((v) => (
                      <div
                        key={v.drive}
                        className={`flex items-center gap-1.5 px-2.5 py-1 rounded-lg text-xs ${
                          dark ? "bg-white/6 text-zinc-300" : "bg-black/5 text-zinc-700"
                        }`}
                      >
                        <HardDrive className="w-3.5 h-3.5 text-blue-500" />
                        <span className="font-semibold">{v.drive}</span>
                        <span>{v.count.toLocaleString()}</span>
                        {v.usnActive && <span className="text-emerald-500">· USN</span>}
                      </div>
                    ))}
                  </div>
                )}

                <div className="flex flex-wrap items-center gap-2.5 pt-1">
                  {!svc?.pipeConnected && (
                    <button
                      type="button"
                      disabled={busy}
                      onClick={handleInstallService}
                      className="px-3.5 py-2 rounded-xl text-xs font-semibold bg-[#2563EB] hover:bg-blue-700 text-white flex items-center gap-1.5 cursor-pointer disabled:opacity-50"
                    >
                      <ShieldCheck className="w-4 h-4" />
                      一键安装并启动服务
                    </button>
                  )}
                  {svc?.pipeConnected && (
                    <button
                      type="button"
                      disabled={busy}
                      onClick={handleReindex}
                      className="px-3.5 py-2 rounded-xl text-xs font-semibold bg-[#2563EB] hover:bg-blue-700 text-white flex items-center gap-1.5 cursor-pointer disabled:opacity-50"
                    >
                      <RefreshCw className="w-3.5 h-3.5" />
                      重新扫描全盘与监视目录
                    </button>
                  )}
                  {svc?.installed && (
                    <button
                      type="button"
                      disabled={busy}
                      onClick={handleUninstallService}
                      className="px-3.5 py-2 rounded-xl text-xs font-semibold bg-rose-500/15 text-rose-500 hover:bg-rose-500/25 flex items-center gap-1.5 cursor-pointer disabled:opacity-50"
                    >
                      <Trash2 className="w-3.5 h-3.5" />
                      卸载服务
                    </button>
                  )}
                  <button
                    type="button"
                    onClick={refreshService}
                    className={`px-3 py-2 rounded-xl text-xs font-medium cursor-pointer ${
                      dark ? "bg-white/6 hover:bg-white/12" : "bg-black/5 hover:bg-black/10"
                    }`}
                  >
                    刷新状态
                  </button>
                </div>
              </section>

              {/* Non-NTFS / WebDAV / Removable custom watch dirs */}
              <section className={`rounded-2xl border p-5 space-y-3 backdrop-blur-md ${cardClass}`}>
                <div className="flex items-center gap-2">
                  <FolderPlus className="w-4 h-4 text-blue-500" />
                  <div className="text-sm font-semibold">
                    自定义监视目录（支持 U 盘 / exFAT / WebDAV / SMB 映射盘）
                  </div>
                </div>
                <div className="flex gap-2">
                  <input
                    value={watchDirDraft}
                    onChange={(e) => setWatchDirDraft(e.target.value)}
                    placeholder="例如 Z:\ 或 \\server\share\docs"
                    className={`flex-1 rounded-xl border px-3 py-1.5 text-xs font-mono outline-none ${
                      dark ? "border-white/10 bg-black/25" : "border-zinc-200 bg-zinc-50"
                    }`}
                  />
                  <button
                    type="button"
                    onClick={handleAddWatchDir}
                    className="px-3.5 py-1.5 rounded-xl bg-[#2563EB] hover:bg-blue-700 text-white text-xs font-semibold flex items-center gap-1 cursor-pointer"
                  >
                    <Plus className="w-3.5 h-3.5" />
                    添加
                  </button>
                </div>
                {config.extraWatchDirs.length > 0 && (
                  <div className="space-y-1.5">
                    {config.extraWatchDirs.map((dir) => (
                      <div
                        key={dir}
                        className={`flex items-center justify-between px-3 py-1.5 rounded-xl text-xs font-mono ${
                          dark ? "bg-white/5" : "bg-black/[0.03]"
                        }`}
                      >
                        <span className="truncate">{dir}</span>
                        <button
                          type="button"
                          onClick={() =>
                            updateConfig({
                              extraWatchDirs: config.extraWatchDirs.filter((d) => d !== dir),
                            })
                          }
                          className="p-1 text-rose-500 hover:bg-rose-500/15 rounded-lg cursor-pointer"
                        >
                          <Trash2 className="w-3.5 h-3.5" />
                        </button>
                      </div>
                    ))}
                  </div>
                )}
              </section>

              <section className={`rounded-2xl border p-5 space-y-3 backdrop-blur-md ${cardClass}`}>
                <div className="flex items-center justify-between">
                  <div className="text-sm font-semibold">排除路径关键字（每行一个）</div>
                  <button
                    type="button"
                    onClick={() =>
                      updateConfig({
                        excludePatterns: excludeText
                          .split("\n")
                          .map((s) => s.trim())
                          .filter(Boolean),
                      })
                    }
                    className="px-3 py-1.5 rounded-lg text-xs font-semibold bg-[#2563EB] hover:bg-blue-700 text-white cursor-pointer"
                  >
                    保存排除列表
                  </button>
                </div>
                <textarea
                  rows={3}
                  value={excludeText}
                  onChange={(e) => setExcludeText(e.target.value)}
                  className={`w-full rounded-xl p-3 text-xs font-mono border outline-none ${
                    dark
                      ? "bg-black/25 border-white/10 text-zinc-200"
                      : "bg-zinc-50 border-zinc-200 text-zinc-800"
                  }`}
                />
              </section>
            </>
          )}

          {tab === "web" && (
            <>
              <h2 className="text-lg font-bold">{t.nav.web}</h2>
              <section className={`rounded-2xl border p-5 space-y-3 backdrop-blur-md ${cardClass}`}>
                <div className="text-sm font-semibold">网页搜索关键字</div>
                <div className="space-y-1.5">
                  {config.webSearches.map((rule) => (
                    <div
                      key={rule.keyword}
                      className={`flex items-center gap-3 px-3 py-2 rounded-xl text-xs ${
                        dark ? "bg-white/5" : "bg-black/[0.03]"
                      }`}
                    >
                      <span className="px-2 py-0.5 rounded-md font-mono font-bold bg-blue-500/15 text-blue-500 shrink-0">
                        {rule.keyword}
                      </span>
                      <span className="font-medium shrink-0">{rule.name}</span>
                      <span className={`flex-1 font-mono truncate ${dark ? "text-zinc-400" : "text-zinc-500"}`}>
                        {rule.urlTemplate}
                      </span>
                      <button
                        type="button"
                        onClick={() =>
                          updateConfig({
                            webSearches: config.webSearches.filter(
                              (r) => r.keyword !== rule.keyword,
                            ),
                          })
                        }
                        className="p-1 text-rose-500 hover:bg-rose-500/15 rounded-lg cursor-pointer"
                      >
                        <Trash2 className="w-3.5 h-3.5" />
                      </button>
                    </div>
                  ))}
                </div>
                <div className={`pt-3 border-t grid grid-cols-12 gap-2 ${dark ? "border-white/10" : "border-black/6"}`}>
                  <input
                    value={newKw}
                    onChange={(e) => setNewKw(e.target.value)}
                    placeholder="关键字"
                    className={`col-span-2 rounded-lg border px-2.5 py-1.5 text-xs outline-none ${dark ? "border-white/10 bg-black/25" : "border-zinc-200 bg-zinc-50"}`}
                  />
                  <input
                    value={newWebName}
                    onChange={(e) => setNewWebName(e.target.value)}
                    placeholder="名称"
                    className={`col-span-3 rounded-lg border px-2.5 py-1.5 text-xs outline-none ${dark ? "border-white/10 bg-black/25" : "border-zinc-200 bg-zinc-50"}`}
                  />
                  <input
                    value={newUrl}
                    onChange={(e) => setNewUrl(e.target.value)}
                    placeholder="https://.../?q={query}"
                    className={`col-span-5 rounded-lg border px-2.5 py-1.5 text-xs font-mono outline-none ${dark ? "border-white/10 bg-black/25" : "border-zinc-200 bg-zinc-50"}`}
                  />
                  <button
                    type="button"
                    onClick={handleAddWebRule}
                    className="col-span-2 rounded-lg bg-[#2563EB] hover:bg-blue-700 text-white text-xs font-semibold flex items-center justify-center gap-1 cursor-pointer"
                  >
                    <Plus className="w-3.5 h-3.5" />
                    添加
                  </button>
                </div>
              </section>

              {/* Custom Developer Commands */}
              <section className={`rounded-2xl border p-5 space-y-3 backdrop-blur-md ${cardClass}`}>
                <div className="flex items-center gap-2">
                  <Terminal className="w-4 h-4 text-violet-500" />
                  <div className="text-sm font-semibold">自定义快捷命令（开发者工作流）</div>
                </div>
                <p className={`text-xs ${dark ? "text-zinc-400" : "text-zinc-500"}`}>
                  例如关键字 <code className="font-mono">ssh</code> → 程序 <code className="font-mono">wt.exe</code> → 参数 <code className="font-mono">ssh {"{query}"}</code>。
                </p>
                {config.customCommands.length > 0 && (
                  <div className="space-y-1.5">
                    {config.customCommands.map((c) => (
                      <div
                        key={c.keyword}
                        className={`flex items-center gap-3 px-3 py-2 rounded-xl text-xs ${dark ? "bg-white/5" : "bg-black/[0.03]"}`}
                      >
                        <span className="px-2 py-0.5 rounded-md font-mono font-bold bg-violet-500/15 text-violet-500 shrink-0">
                          {c.keyword}
                        </span>
                        <span className="font-medium shrink-0">{c.name}</span>
                        <span className="flex-1 font-mono truncate text-zinc-400">
                          {c.program} {c.args}
                        </span>
                        <button
                          type="button"
                          onClick={() =>
                            updateConfig({
                              customCommands: config.customCommands.filter(
                                (x) => x.keyword !== c.keyword,
                              ),
                            })
                          }
                          className="p-1 text-rose-500 hover:bg-rose-500/15 rounded-lg cursor-pointer"
                        >
                          <Trash2 className="w-3.5 h-3.5" />
                        </button>
                      </div>
                    ))}
                  </div>
                )}
                <div className={`pt-2 border-t grid grid-cols-12 gap-2 ${dark ? "border-white/10" : "border-black/6"}`}>
                  <input
                    value={cmdKw}
                    onChange={(e) => setCmdKw(e.target.value)}
                    placeholder="关键字"
                    className={`col-span-2 rounded-lg border px-2 py-1.5 text-xs outline-none ${dark ? "border-white/10 bg-black/25" : "border-zinc-200 bg-zinc-50"}`}
                  />
                  <input
                    value={cmdName}
                    onChange={(e) => setCmdName(e.target.value)}
                    placeholder="名称"
                    className={`col-span-2 rounded-lg border px-2 py-1.5 text-xs outline-none ${dark ? "border-white/10 bg-black/25" : "border-zinc-200 bg-zinc-50"}`}
                  />
                  <input
                    value={cmdProg}
                    onChange={(e) => setCmdProg(e.target.value)}
                    placeholder="程序 (如 wt.exe)"
                    className={`col-span-3 rounded-lg border px-2 py-1.5 text-xs font-mono outline-none ${dark ? "border-white/10 bg-black/25" : "border-zinc-200 bg-zinc-50"}`}
                  />
                  <input
                    value={cmdArgs}
                    onChange={(e) => setCmdArgs(e.target.value)}
                    placeholder="参数 (支持 {query})"
                    className={`col-span-3 rounded-lg border px-2 py-1.5 text-xs font-mono outline-none ${dark ? "border-white/10 bg-black/25" : "border-zinc-200 bg-zinc-50"}`}
                  />
                  <button
                    type="button"
                    onClick={handleAddCustomCmd}
                    className="col-span-2 rounded-lg bg-[#2563EB] hover:bg-blue-700 text-white text-xs font-semibold flex items-center justify-center gap-1 cursor-pointer"
                  >
                    <Plus className="w-3.5 h-3.5" />
                    添加
                  </button>
                </div>
              </section>
            </>
          )}

          {tab === "favorites" && (
            <>
              <h2 className="text-lg font-bold">{t.nav.favorites}</h2>
              <section className={`rounded-2xl border p-5 space-y-3 backdrop-blur-md ${cardClass}`}>
                <div className="flex gap-2">
                  <input
                    value={newFavPath}
                    onChange={(e) => setNewFavPath(e.target.value)}
                    placeholder="输入目录或文件完整路径"
                    className={`flex-1 rounded-xl border px-3 py-2 text-xs font-mono outline-none ${
                      dark ? "border-white/10 bg-black/25" : "border-zinc-200 bg-zinc-50"
                    }`}
                  />
                  <button
                    type="button"
                    onClick={handleAddFavorite}
                    className="px-4 py-2 rounded-xl bg-[#2563EB] hover:bg-blue-700 text-white text-xs font-semibold flex items-center gap-1 cursor-pointer"
                  >
                    <Plus className="w-3.5 h-3.5" />
                    添加收藏
                  </button>
                </div>

                {config.favorites.length === 0 ? (
                  <div className="py-8 text-center text-xs text-zinc-400">
                    暂无收藏项。在双击 Ctrl 搜索结果上按 → 即可一键收藏！
                  </div>
                ) : (
                  <div className="space-y-1.5">
                    {config.favorites.map((fav) => (
                      <div
                        key={fav.path}
                        className={`flex items-center gap-3 px-3 py-2 rounded-xl text-xs ${
                          dark ? "bg-white/5" : "bg-black/[0.03]"
                        }`}
                      >
                        <Folder className="w-4 h-4 text-amber-500 shrink-0" />
                        <div className="min-w-0 flex-1">
                          <div className="font-semibold truncate">{fav.name}</div>
                          <div className={`font-mono text-[11px] truncate ${dark ? "text-zinc-400" : "text-zinc-500"}`}>
                            {fav.path}
                          </div>
                        </div>
                        <button
                          type="button"
                          onClick={() =>
                            updateConfig({
                              favorites: config.favorites.filter((f) => f.path !== fav.path),
                            })
                          }
                          className="p-1.5 text-rose-500 hover:bg-rose-500/15 rounded-lg cursor-pointer"
                        >
                          <Trash2 className="w-3.5 h-3.5" />
                        </button>
                      </div>
                    ))}
                  </div>
                )}
              </section>
            </>
          )}

          {tab === "about" && (
            <>
              <h2 className="text-lg font-bold">{t.nav.about}</h2>
              <AboutPage
                dark={dark}
                config={config}
                runtime={runtime}
                autoCheckOnMount={autoCheckUpdate}
                onUpdate={updateConfig}
              />
            </>
          )}
        </div>
      </main>
    </div>
  );
};
