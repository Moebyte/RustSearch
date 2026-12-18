import React, { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  CheckCircle2,
  Folder,
  Globe,
  HardDrive,
  Info,
  Plus,
  RefreshCw,
  Server,
  ShieldCheck,
  Sliders,
  Star,
  Trash2,
} from "lucide-react";
import type {
  AppConfig,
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
  const resolveTab = (t?: string | null): NavTab => {
    if (t === "service" || t === "web" || t === "favorites" || t === "about") {
      return t;
    }
    return "general";
  };
  const [tab, setTab] = useState<NavTab>(resolveTab(initialTab));

  useEffect(() => {
    if (initialTab) {
      setTab(resolveTab(initialTab));
    }
  }, [initialTab]);
  const [svc, setSvc] = useState<ServiceOverview | null>(null);
  const [runtime, setRuntime] = useState<RuntimeInfo | null>(null);
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const [excludeText, setExcludeText] = useState(config.excludePatterns.join("\n"));

  // New Web Search rule draft
  const [newKw, setNewKw] = useState("");
  const [newWebName, setNewWebName] = useState("");
  const [newUrl, setNewUrl] = useState("");

  // New Favorite draft
  const [newFavPath, setNewFavPath] = useState("");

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
      setNotice(`保存设置失败: ${String(e)}`);
    }
  };

  const handleInstallService = async () => {
    setBusy(true);
    setNotice("正在请求 UAC 安装并启动 RustSearchService...");
    try {
      await invoke("install_service");
      setTimeout(() => {
        refreshService();
        setBusy(false);
        setNotice("服务安装指令已发送，正在建立全盘 NTFS 索引...");
      }, 1500);
    } catch (e) {
      setBusy(false);
      setNotice(String(e));
    }
  };

  const handleUninstallService = async () => {
    setBusy(true);
    setNotice("正在请求 UAC 卸载 RustSearchService...");
    try {
      await invoke("uninstall_service");
      setTimeout(() => {
        refreshService();
        setBusy(false);
        setNotice("服务已卸载。");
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
      setNotice("已触发全盘 NTFS MFT 重新扫描");
      setTimeout(() => {
        refreshService();
        setBusy(false);
      }, 1000);
    } catch (e) {
      setBusy(false);
      setNotice(String(e));
    }
  };

  const handleAddWebRule = () => {
    const kw = newKw.trim().toLowerCase();
    const name = newWebName.trim() || kw;
    const url = newUrl.trim();
    if (!kw || !url.includes("{query}")) {
      setNotice("请输入关键字以及包含 {query} 占位符的 URL 模板");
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
    setNotice(`已添加网页搜索关键字 "${kw}"`);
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
    { id: "general", label: "常规与快捷键", icon: <Sliders className="w-4 h-4" /> },
    {
      id: "service",
      label: "NTFS 索引服务",
      icon: <Server className="w-4 h-4" />,
      badge: svc?.pipeConnected ? "运行中" : "未启动",
    },
    { id: "web", label: "网页搜索关键字", icon: <Globe className="w-4 h-4" /> },
    {
      id: "favorites",
      label: "收藏夹",
      icon: <Star className="w-4 h-4" />,
      badge: config.favorites.length > 0 ? String(config.favorites.length) : undefined,
    },
    { id: "about", label: "关于与更新", icon: <Info className="w-4 h-4" /> },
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
          dark
            ? "border-white/10 bg-black/20"
            : "border-black/6 bg-white/50"
        }`}
      >
        <div className="flex items-center gap-2.5 px-2.5 py-2 mb-3">
          <RustSearchIcon className="h-8 w-8 shrink-0" />
          <div className="min-w-0">
            <RustSearchWordmark className="text-base block leading-tight" />
            <span className={`text-[11px] ${dark ? "text-zinc-400" : "text-zinc-500"}`}>
              v{runtime?.version || "0.1.0"}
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
                      item.badge === "运行中"
                        ? "bg-emerald-500/15 text-emerald-500"
                        : item.badge === "未启动"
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
          空闲时关闭本窗口即释放 100% WebView2 内存，托盘仅占 ~10 MB。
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
              <h2 className="text-lg font-bold">常规与快捷键</h2>

              <section className={`rounded-2xl border p-5 space-y-4 backdrop-blur-md ${cardClass}`}>
                <div className="flex items-center justify-between gap-4">
                  <div>
                    <div className="text-sm font-medium">双击 Ctrl 呼出全局搜索框</div>
                    <div className={`text-xs mt-0.5 ${dark ? "text-zinc-400" : "text-zinc-500"}`}>
                      自动过滤长按与 Ctrl+C/V 组合键，原生支持搜狗/微软拼音打中英文
                    </div>
                  </div>
                  <FluentToggle
                    checked={config.doubleCtrlEnabled}
                    onChange={(v) => updateConfig({ doubleCtrlEnabled: v })}
                    accentColor={accentColor}
                  />
                </div>

                <div className="flex items-center justify-between gap-4">
                  <div>
                    <div className="text-sm font-medium">
                      双击 Ctrl 间隔：{config.doubleCtrlMs} ms
                    </div>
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

                <div className={`h-px ${dark ? "bg-white/8" : "bg-black/6"}`} />

                <div className="flex items-center justify-between gap-4">
                  <div>
                    <div className="text-sm font-medium">文件打开/保存对话框底部跟随浮窗</div>
                    <div className={`text-xs mt-0.5 ${dark ? "text-zinc-400" : "text-zinc-500"}`}>
                      支持资源管理器标签、收藏夹、最近目录切换，以及 Ctrl+G 瞬切 / Ctrl+F 全盘直达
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
                    <div className="text-sm font-medium">Quick Switch：点资源管理器自动跳转文件框</div>
                    <div className={`text-xs mt-0.5 ${dark ? "text-zinc-400" : "text-zinc-500"}`}>
                      保存/打开框激活时，鼠标点一下任意资源管理器窗口即自动跳转并切回（2 秒内再点可自由进子目录）
                    </div>
                  </div>
                  <FluentToggle
                    checked={config.quickSwitchAutoFollow}
                    onChange={(v) => updateConfig({ quickSwitchAutoFollow: v })}
                    accentColor={accentColor}
                  />
                </div>

                <div className="flex items-center justify-between gap-4">
                  <div>
                    <div className="text-sm font-medium">剪贴板路径自动跳转</div>
                    <div className={`text-xs mt-0.5 ${dark ? "text-zinc-400" : "text-zinc-500"}`}>
                      剪贴板里正好复制了有效本地路径时，打开保存/打开对话框自动跳转到该目录，并置顶显示在浮窗与中键菜单
                    </div>
                  </div>
                  <FluentToggle
                    checked={config.clipboardAutoJump}
                    onChange={(v) => updateConfig({ clipboardAutoJump: v })}
                    accentColor={accentColor}
                  />
                </div>

                <div className="flex items-center justify-between gap-4">
                  <div>
                    <div className="text-sm font-medium">文件对话框内鼠标中键弹出快捷菜单</div>
                    <div className={`text-xs mt-0.5 ${dark ? "text-zinc-400" : "text-zinc-500"}`}>
                      在打开/保存对话框任意位置按鼠标中键，弹出当前文件夹、收藏夹与最近目录菜单一键跳转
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
                    <div className="text-sm font-medium">终端窗口按 Ctrl+G 自动 cd</div>
                    <div className={`text-xs mt-0.5 ${dark ? "text-zinc-400" : "text-zinc-500"}`}>
                      在 Windows Terminal / PowerShell / CMD 中按 Ctrl+G 自动跳转到当前资源管理器目录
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
                  <div>
                    <div className="text-sm font-medium">开机自启</div>
                    <div className={`text-xs mt-0.5 ${dark ? "text-zinc-400" : "text-zinc-500"}`}>
                      登录 Windows 自动启动轻量托盘守护进程
                    </div>
                  </div>
                  <FluentToggle
                    checked={config.autoStart}
                    onChange={(v) => updateConfig({ autoStart: v })}
                    accentColor={accentColor}
                  />
                </div>

                <div className="flex items-center justify-between gap-4">
                  <div className="text-sm font-medium">主题外观 (Win11 Mica / Acrylic)</div>
                  <div
                    className={`flex p-1 rounded-xl ${
                      dark ? "bg-black/30" : "bg-black/5"
                    }`}
                  >
                    {(["system", "light", "dark"] as const).map((t) => (
                      <button
                        key={t}
                        type="button"
                        onClick={() => updateConfig({ theme: t })}
                        style={config.theme === t ? { backgroundColor: accentColor } : undefined}
                        className={`px-3 py-1 rounded-lg text-xs font-medium cursor-pointer transition ${
                          config.theme === t
                            ? "text-white shadow-2xs"
                            : dark
                            ? "text-zinc-300 hover:text-white"
                            : "text-zinc-600 hover:text-zinc-900"
                        }`}
                      >
                        {t === "system" ? "跟随系统" : t === "light" ? "浅色" : "深色"}
                      </button>
                    ))}
                  </div>
                </div>
              </section>
            </>
          )}

          {tab === "service" && (
            <>
              <h2 className="text-lg font-bold">NTFS MFT + USN 后台索引服务</h2>

              <section className={`rounded-2xl border p-5 space-y-4 backdrop-blur-md ${cardClass}`}>
                <div className="flex items-center justify-between">
                  <div>
                    <div className="text-sm font-semibold">RustSearchService 状态</div>
                    <p className={`text-xs mt-0.5 ${dark ? "text-zinc-400" : "text-zinc-500"}`}>
                      LocalSystem 服务负责 MFT 扫描与 USN 监听，普通权限主程序通过 Named Pipe 毫秒查询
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
                        ? "正在扫描"
                        : "运行正常"
                      : svc?.installed
                      ? "已安装未运行"
                      : "未安装"}
                  </span>
                </div>

                {svc?.indexStatus && (
                  <div className="grid grid-cols-3 gap-3">
                    <div className={`rounded-xl p-3 ${dark ? "bg-white/5" : "bg-black/[0.03]"}`}>
                      <div className="text-[11px] text-zinc-400">全盘索引总数</div>
                      <div className="text-lg font-bold mt-0.5">
                        {svc.indexStatus.totalEntries.toLocaleString()}
                      </div>
                    </div>
                    <div className={`rounded-xl p-3 ${dark ? "bg-white/5" : "bg-black/[0.03]"}`}>
                      <div className="text-[11px] text-zinc-400">全量扫描耗时</div>
                      <div className="text-lg font-bold mt-0.5">
                        {(svc.indexStatus.lastScanMs / 1000).toFixed(2)} s
                      </div>
                    </div>
                    <div className={`rounded-xl p-3 ${dark ? "bg-white/5" : "bg-black/[0.03]"}`}>
                      <div className="text-[11px] text-zinc-400">NTFS 卷数</div>
                      <div className="text-lg font-bold mt-0.5">
                        {svc.indexStatus.volumes.length} 块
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
                        <span>{v.count.toLocaleString()} 项</span>
                        {v.usnActive && <span className="text-emerald-500">· USN实时</span>}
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
                      重新扫描全盘 MFT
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
                  rows={4}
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
              <h2 className="text-lg font-bold">网页搜索关键字</h2>
              <section className={`rounded-2xl border p-5 space-y-3 backdrop-blur-md ${cardClass}`}>
                <p className={`text-xs ${dark ? "text-zinc-400" : "text-zinc-500"}`}>
                  双击 Ctrl 后输入 <code className="font-mono">关键字 + 空格 + 搜索词</code>（例如{" "}
                  <code className="font-mono">g rust</code> 或{" "}
                  <code className="font-mono">bd 天气</code>）即可直达网页搜索。
                </p>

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
                      <span
                        className={`flex-1 font-mono truncate ${
                          dark ? "text-zinc-400" : "text-zinc-500"
                        }`}
                      >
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

                <div
                  className={`pt-3 border-t grid grid-cols-12 gap-2 ${
                    dark ? "border-white/10" : "border-black/6"
                  }`}
                >
                  <input
                    value={newKw}
                    onChange={(e) => setNewKw(e.target.value)}
                    placeholder="关键字 (如 npm)"
                    className={`col-span-3 rounded-lg border px-2.5 py-1.5 text-xs outline-none ${
                      dark
                        ? "border-white/10 bg-black/25"
                        : "border-zinc-200 bg-zinc-50"
                    }`}
                  />
                  <input
                    value={newWebName}
                    onChange={(e) => setNewWebName(e.target.value)}
                    placeholder="名称"
                    className={`col-span-3 rounded-lg border px-2.5 py-1.5 text-xs outline-none ${
                      dark
                        ? "border-white/10 bg-black/25"
                        : "border-zinc-200 bg-zinc-50"
                    }`}
                  />
                  <input
                    value={newUrl}
                    onChange={(e) => setNewUrl(e.target.value)}
                    placeholder="https://.../?q={query}"
                    className={`col-span-4 rounded-lg border px-2.5 py-1.5 text-xs font-mono outline-none ${
                      dark
                        ? "border-white/10 bg-black/25"
                        : "border-zinc-200 bg-zinc-50"
                    }`}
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
            </>
          )}

          {tab === "favorites" && (
            <>
              <h2 className="text-lg font-bold">收藏夹管理</h2>
              <section className={`rounded-2xl border p-5 space-y-3 backdrop-blur-md ${cardClass}`}>
                <p className={`text-xs ${dark ? "text-zinc-400" : "text-zinc-500"}`}>
                  收藏的目录和文件会显示在文件对话框底部的「★ 收藏夹」标签页，以及双击 Ctrl 的默认置顶列表中。
                </p>

                <div className="flex gap-2">
                  <input
                    value={newFavPath}
                    onChange={(e) => setNewFavPath(e.target.value)}
                    placeholder="输入目录或文件完整路径（如 E:\Antigravity-Moebyte）"
                    className={`flex-1 rounded-xl border px-3 py-2 text-xs font-mono outline-none ${
                      dark
                        ? "border-white/10 bg-black/25"
                        : "border-zinc-200 bg-zinc-50"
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
                    暂无收藏项。你也可以在双击 Ctrl 搜索结果上按 → 键一键收藏任意文件或目录！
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
                          <div
                            className={`font-mono text-[11px] truncate ${
                              dark ? "text-zinc-400" : "text-zinc-500"
                            }`}
                          >
                            {fav.path}
                          </div>
                        </div>
                        <button
                          type="button"
                          onClick={() =>
                            updateConfig({
                              favorites: config.favorites.filter(
                                (f) => f.path !== fav.path,
                              ),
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
              <h2 className="text-lg font-bold">关于与更新</h2>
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
