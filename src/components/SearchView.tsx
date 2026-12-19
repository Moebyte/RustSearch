import React, { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
  AppWindow,
  ArrowLeft,
  Calculator,
  ChevronRight,
  ClipboardCopy,
  Code2,
  Copy,
  Eye,
  FileText,
  Folder,
  FolderOpen,
  Globe,
  HelpCircle,
  Info,
  Search,
  Settings,
  Shield,
  ShieldAlert,
  Sparkles,
  Star,
  Terminal,
  Trash2,
  X,
} from "lucide-react";
import { getText, type Lang } from "../i18n";
import type {
  FileMetaInfo,
  FilePreview,
  LaunchContext,
  SearchResponse,
  SearchResultItem,
} from "../types";

interface Props {
  dark: boolean;
  accentColor: string;
  language: Lang;
  context: LaunchContext;
  onContextUpdate: (ctx: LaunchContext) => void;
}

interface ActionSpec {
  id: string;
  label: string;
  hint: string;
  danger?: boolean;
  icon: React.ReactNode;
}

const INPUT_BAR_H = 56;
const STATUS_STRIP_H = 30;
const ROW_H = 50;
const ACTION_ROW_H = 36;
const HELP_PANEL_H = 264;
const MAX_WIN_H = 480;
const NORMAL_W = 620;
const PREVIEW_W = 940;

function formatCount(n: number): string {
  if (n >= 10_000) return `${(n / 10_000).toFixed(1)}万`;
  return n.toLocaleString();
}

/// 高亮文件名中命中的关键词子串或子序列字符
const HighlightedName: React.FC<{
  text: string;
  query: string;
  accentColor: string;
}> = ({ text, query, accentColor }) => {
  const cleanTokens = query
    .trim()
    .split(/\s+/)
    .map((s) => s.toLowerCase())
    .filter(
      (s) =>
        s.length > 0 &&
        !s.startsWith("!") &&
        !s.startsWith("f:") &&
        !s.startsWith("ext:") &&
        !s.startsWith("size:") &&
        !s.startsWith("dm:") &&
        !s.startsWith("a:"),
    );

  if (cleanTokens.length === 0) return <>{text}</>;

  const lower = text.toLowerCase();
  const marks = new Array<boolean>(text.length).fill(false);

  for (const tok of cleanTokens) {
    const pos = lower.indexOf(tok);
    if (pos >= 0) {
      for (let i = pos; i < pos + tok.length && i < marks.length; i++) {
        marks[i] = true;
      }
    } else {
      // 子序列高亮
      let qi = 0;
      const positions: number[] = [];
      for (let i = 0; i < lower.length && qi < tok.length; i++) {
        if (lower[i] === tok[qi]) {
          positions.push(i);
          qi++;
        }
      }
      if (qi === tok.length) {
        for (const p of positions) marks[p] = true;
      }
    }
  }

  const chunks: { s: string; hl: boolean }[] = [];
  for (let i = 0; i < text.length; i++) {
    const hl = marks[i];
    if (chunks.length > 0 && chunks[chunks.length - 1].hl === hl) {
      chunks[chunks.length - 1].s += text[i];
    } else {
      chunks.push({ s: text[i], hl });
    }
  }

  return (
    <>
      {chunks.map((c, idx) =>
        c.hl ? (
          <span
            key={idx}
            style={{ color: accentColor }}
            className="font-bold underline decoration-current/35 underline-offset-2"
          >
            {c.s}
          </span>
        ) : (
          <React.Fragment key={idx}>{c.s}</React.Fragment>
        ),
      )}
    </>
  );
};

export const SearchView: React.FC<Props> = ({
  dark,
  accentColor,
  language,
  context,
  onContextUpdate,
}) => {
  const t = getText(language);
  const [query, setQuery] = useState(context.initialQuery || "");
  const [activeScope, setActiveScope] = useState<string | null>(
    context.scopeDir || null,
  );
  const [resp, setResp] = useState<SearchResponse>({
    items: [],
    elapsedMs: 0,
    serviceConnected: true,
    totalIndexed: 0,
  });
  const [selected, setSelected] = useState(0);
  const [meta, setMeta] = useState<FileMetaInfo | null>(null);
  const [actionMode, setActionMode] = useState(false);
  const [actionIdx, setActionIdx] = useState(0);
  const [previewOpen, setPreviewOpen] = useState(false);
  const [preview, setPreview] = useState<FilePreview | null>(null);
  const [helpOpen, setHelpOpen] = useState(false);

  const inputRef = useRef<HTMLInputElement | null>(null);
  const listRef = useRef<HTMLDivElement | null>(null);
  const reqIdRef = useRef(0);
  const initSyncedRef = useRef(false);

  // 冷启动异步拉取 LaunchContext 后，补同步 initialQuery 与 scopeDir（用于资源管理器原地即输即搜）
  useEffect(() => {
    if (!initSyncedRef.current && (context.initialQuery || context.scopeDir)) {
      initSyncedRef.current = true;
      if (context.scopeDir) setActiveScope(context.scopeDir);
      if (context.initialQuery) {
        setQuery(context.initialQuery);
        setTimeout(() => {
          const el = inputRef.current;
          if (el) {
            el.focus();
            el.setSelectionRange(el.value.length, el.value.length);
          }
        }, 20);
      }
    }
  }, [context.initialQuery, context.scopeDir]);

  // 监听智能休眠唤醒事件：<16ms 重置输入框、同步作用域/首字母并聚焦！
  useEffect(() => {
    const unlistenPromise = listen<LaunchContext>("rustsearch://wake", (ev) => {
      onContextUpdate(ev.payload);
      const nextQ = ev.payload.initialQuery || "";
      setActiveScope(ev.payload.scopeDir || null);
      setQuery(nextQ);
      setActionMode(false);
      setPreviewOpen(false);
      setPreview(null);
      setHelpOpen(false);
      setSelected(0);
      setTimeout(() => {
        const el = inputRef.current;
        if (el) {
          el.focus();
          el.setSelectionRange(nextQ.length, nextQ.length);
        }
      }, 10);
    });
    return () => {
      unlistenPromise.then((fn) => fn()).catch(() => {});
    };
  }, [onContextUpdate]);

  useEffect(() => {
    inputRef.current?.focus();
    const timer = setTimeout(() => {
      const el = inputRef.current;
      if (el) {
        el.focus();
        el.setSelectionRange(el.value.length, el.value.length);
      }
    }, 40);
    return () => clearTimeout(timer);
  }, []);

  useEffect(() => {
    const id = ++reqIdRef.current;
    invoke<SearchResponse>("search_query", {
      query,
      limit: 24,
      scopeDir: activeScope,
    })
      .then((res) => {
        if (id === reqIdRef.current) {
          setResp(res);
          setSelected(0);
          setActionMode(false);
        }
      })
      .catch(() => {});
  }, [query, activeScope]);

  const hasQuery = query.trim().length > 0;
  const showPanel = hasQuery || actionMode || helpOpen;
  const activeItem = resp.items[selected] ?? null;

  const canShowActions = (item: SearchResultItem | null): boolean =>
    Boolean(
      item && (item.kind === "file" || item.kind === "dir" || item.kind === "app"),
    );

  // 动态调整窗口宽高：底边锚定，向上展开列表/帮助卡片；按 Tab 开启预览时平滑扩展宽度
  useEffect(() => {
    let targetH = INPUT_BAR_H;
    let targetW = NORMAL_W;

    if (helpOpen && !hasQuery) {
      targetH = INPUT_BAR_H + HELP_PANEL_H;
    } else if (actionMode && activeItem) {
      const actionCount = meta?.isExecutable ? 11 : 10;
      targetH = Math.min(
        MAX_WIN_H,
        INPUT_BAR_H + 56 + actionCount * ACTION_ROW_H + 16,
      );
    } else if (hasQuery) {
      const rows = Math.max(1, Math.min(resp.items.length, 7));
      targetH = Math.min(
        MAX_WIN_H,
        INPUT_BAR_H + STATUS_STRIP_H + rows * ROW_H + 14,
      );
      if (previewOpen && canShowActions(activeItem)) {
        targetW = PREVIEW_W;
        targetH = Math.max(targetH, 420);
      }
    }
    invoke("set_search_window_size", {
      widthDip: targetW,
      heightDip: targetH,
    }).catch(() => {});
  }, [
    hasQuery,
    actionMode,
    helpOpen,
    previewOpen,
    resp.items.length,
    activeItem?.id,
    meta?.isExecutable,
  ]);

  useEffect(() => {
    if (showPanel && canShowActions(activeItem) && activeItem) {
      invoke<FileMetaInfo>("get_file_meta", { path: activeItem.path })
        .then(setMeta)
        .catch(() => setMeta(null));
    } else {
      setMeta(null);
    }
  }, [showPanel, activeItem?.id]);

  // 实时加载 Quick Look 预览内容
  useEffect(() => {
    if (previewOpen && showPanel && !actionMode && canShowActions(activeItem) && activeItem) {
      invoke<FilePreview>("get_file_preview", { path: activeItem.path })
        .then(setPreview)
        .catch(() => setPreview(null));
    } else {
      setPreview(null);
    }
  }, [previewOpen, showPanel, actionMode, activeItem?.id]);

  useEffect(() => {
    const el = listRef.current?.querySelector(`[data-row="${selected}"]`);
    el?.scrollIntoView({ block: "nearest" });
  }, [selected]);

  const buildActions = (item: SearchResultItem): ActionSpec[] => {
    const list: ActionSpec[] = [
      {
        id: "open",
        label: context.dialogMode ? "在文件框中跳转到此项" : "打开",
        hint: "Enter",
        icon: <FolderOpen className="w-4 h-4 text-blue-500" />,
      },
      {
        id: "open_vscode",
        label: "用 VS Code 打开",
        hint: "Code",
        icon: <Code2 className="w-4 h-4 text-sky-500" />,
      },
    ];
    if (meta?.isExecutable) {
      list.push({
        id: "run_as_admin",
        label: "以管理员身份运行",
        hint: "UAC",
        icon: <Shield className="w-4 h-4 text-amber-500" />,
      });
    }
    list.push(
      {
        id: "reveal",
        label: "在资源管理器中定位",
        hint: "Ctrl+Enter",
        icon: <Folder className="w-4 h-4 text-amber-500" />,
      },
      {
        id: "open_terminal",
        label: "在此目录打开终端 (Windows Terminal)",
        hint: "WT",
        icon: <Terminal className="w-4 h-4 text-emerald-500" />,
      },
      {
        id: "copy_file",
        label: "复制文件到剪贴板（可直接 Ctrl+V 粘贴到微信/桌面）",
        hint: "CF_HDROP",
        icon: <ClipboardCopy className="w-4 h-4 text-indigo-500" />,
      },
      {
        id: "copy_path",
        label: "复制完整路径",
        hint: "Path",
        icon: <Copy className="w-4 h-4 text-sky-500" />,
      },
      {
        id: "copy_name",
        label: "复制文件名",
        hint: "Name",
        icon: <FileText className="w-4 h-4 text-zinc-400" />,
      },
      {
        id: "toggle_favorite",
        label:
          item.isFavorite || meta?.isFavorite ? "从收藏夹移除" : "添加到收藏夹 ★",
        hint: "Fav",
        icon: <Star className="w-4 h-4 text-amber-400" />,
      },
      {
        id: "properties",
        label: "打开 Windows 属性对话框",
        hint: "Alt+Enter",
        icon: <Info className="w-4 h-4 text-zinc-400" />,
      },
      {
        id: "recycle",
        label: "删除到回收站",
        hint: "Del",
        danger: true,
        icon: <Trash2 className="w-4 h-4 text-rose-500" />,
      },
    );
    return list;
  };

  const openItem = (item: SearchResultItem, reveal = false) => {
    const trimmedQ = query.trim();
    invoke("open_result_item", {
      path: item.path,
      kind: item.kind,
      isDir: item.isDir,
      revealInExplorer: reveal,
      query: trimmedQ.length > 0 ? trimmedQ : null,
    }).catch(() => {});
  };

  const runAction = (actionId: string) => {
    if (!activeItem) return;
    if (actionId === "open" && context.dialogMode) {
      openItem(activeItem, false);
      return;
    }
    const closeAfter = actionId !== "toggle_favorite";
    invoke<{ isFavorite?: boolean }>("execute_item_action", {
      action: actionId,
      path: activeItem.path,
      isDir: activeItem.isDir,
      closeAfter,
    })
      .then((res) => {
        if (actionId === "toggle_favorite" && typeof res?.isFavorite === "boolean") {
          setResp((prev) => ({
            ...prev,
            items: prev.items.map((it) =>
              it.id === activeItem.id ? { ...it, isFavorite: res.isFavorite! } : it,
            ),
          }));
          setMeta((m) => (m ? { ...m, isFavorite: res.isFavorite! } : m));
          setActionMode(false);
        }
      })
      .catch(() => {});
  };

  const onKeyDown = (e: React.KeyboardEvent<HTMLInputElement>) => {
    if (e.nativeEvent.isComposing || e.keyCode === 229) {
      return;
    }

    if (actionMode && activeItem) {
      const actions = buildActions(activeItem);
      if (e.key === "Escape" || e.key === "ArrowLeft") {
        e.preventDefault();
        setActionMode(false);
        return;
      }
      if (e.key === "ArrowDown") {
        e.preventDefault();
        setActionIdx((i) => (i + 1) % actions.length);
        return;
      }
      if (e.key === "ArrowUp") {
        e.preventDefault();
        setActionIdx((i) => (i - 1 + actions.length) % actions.length);
        return;
      }
      if (e.key === "Enter") {
        e.preventDefault();
        const act = actions[actionIdx];
        if (act) runAction(act.id);
        return;
      }
      return;
    }

    if (e.key === "Backspace" && query.length === 0 && activeScope) {
      e.preventDefault();
      setActiveScope(null);
      return;
    }

    if (e.key === "F1") {
      e.preventDefault();
      if (!hasQuery) {
        setHelpOpen((v) => !v);
      }
      return;
    }

    if (e.key === "Escape") {
      e.preventDefault();
      if (helpOpen) {
        setHelpOpen(false);
      } else if (previewOpen) {
        setPreviewOpen(false);
      } else {
        invoke("close_ui").catch(() => {});
      }
      return;
    }

    if (e.key === "Tab" && showPanel && canShowActions(activeItem)) {
      e.preventDefault();
      setPreviewOpen((v) => !v);
      return;
    }

    if (e.key === "ArrowDown") {
      e.preventDefault();
      if (showPanel && resp.items.length > 0) {
        setSelected((s) => (s + 1) % resp.items.length);
      }
      return;
    }

    if (e.key === "ArrowUp") {
      e.preventDefault();
      if (showPanel && resp.items.length > 0) {
        setSelected((s) => (s - 1 + resp.items.length) % resp.items.length);
      }
      return;
    }

    if (
      e.key === "ArrowRight" &&
      showPanel &&
      canShowActions(activeItem) &&
      inputRef.current &&
      inputRef.current.selectionStart === query.length
    ) {
      e.preventDefault();
      setPreviewOpen(false);
      setActionIdx(0);
      setActionMode(true);
      return;
    }

    if (e.key === "Enter") {
      e.preventDefault();
      if (!showPanel || !activeItem) return;
      if (e.altKey && canShowActions(activeItem)) {
        runAction("properties");
      } else {
        openItem(activeItem, e.ctrlKey);
      }
    }
  };

  const renderIcon = (item: SearchResultItem) => {
    if (item.icon) {
      return (
        <img
          src={item.icon}
          alt=""
          className="w-7 h-7 object-contain shrink-0 drop-shadow-2xs"
          draggable={false}
        />
      );
    }
    if (item.kind === "calc") {
      return (
        <div className="w-7 h-7 rounded-lg flex items-center justify-center bg-emerald-500/15 text-emerald-500 shrink-0">
          <Calculator className="w-4 h-4" />
        </div>
      );
    }
    if (item.kind === "web") {
      return (
        <div className="w-7 h-7 rounded-lg flex items-center justify-center bg-sky-500/15 text-sky-500 shrink-0">
          <Globe className="w-4 h-4" />
        </div>
      );
    }
    if (item.kind === "cmd" || item.kind === "custom") {
      return (
        <div className="w-7 h-7 rounded-lg flex items-center justify-center bg-violet-500/15 text-violet-500 shrink-0">
          <Terminal className="w-4 h-4" />
        </div>
      );
    }
    if (item.kind === "app") {
      return (
        <div className="w-7 h-7 rounded-lg flex items-center justify-center bg-blue-500/15 text-blue-500 shrink-0">
          <AppWindow className="w-4 h-4" />
        </div>
      );
    }
    if (item.isDir) {
      return (
        <div className="w-7 h-7 rounded-lg flex items-center justify-center bg-amber-500/15 text-amber-500 shrink-0">
          <Folder className="w-4 h-4 fill-amber-400/30" />
        </div>
      );
    }
    return (
      <div className="w-7 h-7 rounded-lg flex items-center justify-center bg-slate-500/15 text-slate-400 shrink-0">
        <FileText className="w-4 h-4" />
      </div>
    );
  };

  const actions = activeItem ? buildActions(activeItem) : [];
  const zh = language !== "en";

  const quickTips: { syntax: string; label: string; fill?: string }[] = zh
    ? [
        { syntax: "f: ", label: "仅搜文件夹", fill: "f: " },
        { syntax: "ext:pdf ", label: "按扩展名过滤", fill: "ext:pdf " },
        { syntax: "!排除词", label: "排除指定路径/词", fill: "!node_modules " },
        { syntax: "dm:today", label: "今天/7天内修改", fill: "dm:today " },
        { syntax: "size:>10mb", label: "按文件体积筛选", fill: "size:>10mb " },
        { syntax: "g / bd / gh", label: "网页直搜（谷歌/百度/GH）", fill: "g " },
        { syntax: "= 算式", label: "内联计算器（回车复制）", fill: "= (128+64)*3" },
        { syntax: "a: ", label: "仅搜开始菜单应用", fill: "a: " },
      ]
    : [
        { syntax: "f: ", label: "Folders only", fill: "f: " },
        { syntax: "ext:pdf ", label: "Filter by extension", fill: "ext:pdf " },
        { syntax: "!exclude", label: "Exclude keyword/path", fill: "!node_modules " },
        { syntax: "dm:today", label: "Modified today / 7d", fill: "dm:today " },
        { syntax: "size:>10mb", label: "Filter by file size", fill: "size:>10mb " },
        { syntax: "g / bd / gh", label: "Web search shortcuts", fill: "g " },
        { syntax: "= expr", label: "Inline calculator", fill: "= (128+64)*3" },
        { syntax: "a: ", label: "Start Menu apps only", fill: "a: " },
      ];

  const shortcutTips: { key: string; desc: string }[] = zh
    ? [
        { key: "双击 Ctrl", desc: "随时呼出全局搜索" },
        { key: "资源管理器直敲", desc: "原地即输即搜当前目录" },
        { key: "Tab", desc: "Quick Look 快速预览" },
        { key: "→", desc: "打开文件动作菜单" },
        { key: "Ctrl + ↵", desc: "在资源管理器定位" },
        { key: "文件框 Ctrl+G", desc: "瞬切至资源管理器目录" },
      ]
    : [
        { key: "Double Ctrl", desc: "Open global search" },
        { key: "Type in Explorer", desc: "Find-as-you-type in folder" },
        { key: "Tab", desc: "Quick Look preview" },
        { key: "→", desc: "Open file actions menu" },
        { key: "Ctrl + ↵", desc: "Reveal in Explorer" },
        { key: "Dialog Ctrl+G", desc: "Jump to active folder" },
      ];

  return (
    <div
      className={`h-full w-full flex flex-col justify-end overflow-hidden ${
        dark
          ? "bg-[#1c1f26]/86 text-zinc-100"
          : "bg-white/84 text-zinc-900"
      }`}
    >
      {/* 按需展开的新手帮助卡片（点击 ? 或按 F1 切换，开始输入自动收起） */}
      {helpOpen && !hasQuery && !actionMode && (
        <div
          className={`flex-1 min-h-0 flex flex-col justify-between px-4 py-3 overflow-hidden ${
            dark ? "bg-white/[0.02]" : "bg-slate-50/60"
          }`}
        >
          <div className="flex items-center justify-between">
            <div className="flex items-center gap-2">
              <HelpCircle className="w-3.5 h-3.5" style={{ color: accentColor }} />
              <span className="text-xs font-semibold tracking-wide">
                {t.search.helpTitle}
              </span>
              {resp.serviceConnected && resp.totalIndexed > 0 && (
                <span
                  className={`text-[10.5px] font-mono px-1.5 py-0.5 rounded-md ${
                    dark ? "bg-white/8 text-zinc-400" : "bg-black/5 text-zinc-500"
                  }`}
                >
                  NTFS {formatCount(resp.totalIndexed)}
                </span>
              )}
            </div>
            <button
              type="button"
              onClick={() => setHelpOpen(false)}
              className={`p-1 rounded-md transition cursor-pointer ${
                dark ? "text-zinc-400 hover:bg-white/10" : "text-zinc-400 hover:bg-black/5"
              }`}
            >
              <X className="w-3.5 h-3.5" />
            </button>
          </div>

          <div className="grid grid-cols-2 gap-1.5 my-2">
            {quickTips.map((tip) => (
              <button
                key={tip.syntax}
                type="button"
                onClick={() => {
                  if (tip.fill) {
                    setHelpOpen(false);
                    setQuery(tip.fill);
                    setTimeout(() => {
                      const el = inputRef.current;
                      if (el) {
                        el.focus();
                        el.setSelectionRange(el.value.length, el.value.length);
                      }
                    }, 10);
                  }
                }}
                className={`flex items-center justify-between gap-2 px-2.5 py-1.5 rounded-lg text-left transition cursor-pointer ${
                  dark
                    ? "bg-white/[0.04] hover:bg-white/[0.09] text-zinc-200"
                    : "bg-white/85 hover:bg-white text-zinc-700 shadow-2xs ring-1 ring-black/[0.04]"
                }`}
              >
                <code
                  className="text-[11px] font-mono font-semibold shrink-0"
                  style={{ color: accentColor }}
                >
                  {tip.syntax.trim()}
                </code>
                <span
                  className={`text-[11px] truncate ${
                    dark ? "text-zinc-400" : "text-zinc-500"
                  }`}
                >
                  {tip.label}
                </span>
              </button>
            ))}
          </div>

          <div
            className={`grid grid-cols-3 gap-x-3 gap-y-1 pt-2 border-t text-[10.5px] ${
              dark
                ? "border-white/8 text-zinc-400"
                : "border-black/6 text-zinc-500"
            }`}
          >
            {shortcutTips.map((sc) => (
              <div key={sc.key} className="flex items-center gap-1.5 truncate">
                <span
                  className={`px-1.5 py-0.2 rounded font-mono text-[10px] shrink-0 ${
                    dark ? "bg-white/10 text-zinc-200" : "bg-black/6 text-zinc-700"
                  }`}
                >
                  {sc.key}
                </span>
                <span className="truncate">{sc.desc}</span>
              </div>
            ))}
          </div>
        </div>
      )}

      {(hasQuery || actionMode) && (
        <>
          {/* 顶部轻状态栏 */}
          <div
            className={`h-[30px] shrink-0 flex items-center justify-between px-3.5 text-[11px] border-b ${
              dark
                ? "border-white/8 bg-black/20 text-zinc-400"
                : "border-black/6 bg-white/55 text-zinc-500"
            }`}
          >
            <div className="flex items-center gap-2 min-w-0">
              {resp.serviceConnected ? (
                <>
                  <span className="w-1.5 h-1.5 rounded-full bg-emerald-500 shrink-0" />
                  <span className="truncate">
                    {meta && meta.exists
                      ? `${meta.extension} · ${meta.sizeDisplay} · ${meta.modifiedDisplay}`
                      : `NTFS ${formatCount(resp.totalIndexed)} · ${resp.elapsedMs.toFixed(1)} ms`}
                  </span>
                </>
              ) : (
                <button
                  type="button"
                  onClick={() =>
                    invoke("open_settings_from_search").catch(() => {})
                  }
                  className="flex items-center gap-1 text-amber-500 hover:underline cursor-pointer"
                >
                  <ShieldAlert className="w-3 h-3 shrink-0" />
                  <span>{t.search.svcOffline}</span>
                </button>
              )}
            </div>
            <div className="flex items-center gap-2.5 shrink-0 opacity-85">
              {canShowActions(activeItem) && !actionMode && (
                <>
                  <span>{t.search.previewHint}</span>
                  <span>{t.search.actionsHint}</span>
                </>
              )}
              <span>
                {context.dialogMode ? t.search.jumpHint : t.search.openHint}
              </span>
              {!context.dialogMode && !actionMode && (
                <span>{t.search.revealHint}</span>
              )}
              <span>Esc</span>
            </div>
          </div>

          {/* 主体：动作菜单 OR (左侧结果列表 + 右侧 Quick Look 预览) */}
          {actionMode && activeItem ? (
            <div className="flex-1 overflow-y-auto p-2 flex flex-col">
              <div
                className={`flex items-center gap-2.5 px-2.5 py-1.5 mb-1.5 rounded-xl border ${
                  dark
                    ? "bg-white/5 border-white/10"
                    : "bg-white/85 border-black/6"
                }`}
              >
                <button
                  type="button"
                  onClick={() => setActionMode(false)}
                  className={`p-1 rounded-lg cursor-pointer ${
                    dark ? "hover:bg-white/10" : "hover:bg-black/5"
                  }`}
                >
                  <ArrowLeft className="w-4 h-4" />
                </button>
                {renderIcon(activeItem)}
                <div className="min-w-0 flex-1">
                  <div className="text-[13px] font-semibold truncate">
                    {activeItem.name}
                  </div>
                  <div
                    className={`text-[11px] truncate ${
                      dark ? "text-zinc-400" : "text-zinc-500"
                    }`}
                  >
                    {activeItem.path}
                  </div>
                </div>
                <span
                  className={`text-[11px] shrink-0 ${
                    dark ? "text-zinc-400" : "text-zinc-500"
                  }`}
                >
                  {t.search.backList}
                </span>
              </div>

              <div className="space-y-0.5">
                {actions.map((act, idx) => {
                  const isSel = idx === actionIdx;
                  return (
                    <div
                      key={act.id}
                      onMouseEnter={() => setActionIdx(idx)}
                      onClick={() => runAction(act.id)}
                      className={`relative flex items-center gap-3 px-3 py-1.5 rounded-xl cursor-pointer transition-colors ${
                        isSel
                          ? dark
                            ? "bg-white/12"
                            : "bg-white shadow-2xs ring-1 ring-black/6"
                          : dark
                          ? "hover:bg-white/6"
                          : "hover:bg-white/60"
                      }`}
                    >
                      {isSel && (
                        <span
                          className="absolute left-1 top-1/2 -translate-y-1/2 w-[3px] h-4 rounded-full"
                          style={{
                            backgroundColor: act.danger ? "#f43f5e" : accentColor,
                          }}
                        />
                      )}
                      <span className="ml-1 shrink-0">{act.icon}</span>
                      <span
                        className={`flex-1 text-[13px] font-medium truncate ${
                          act.danger
                            ? "text-rose-500"
                            : dark
                            ? "text-zinc-100"
                            : "text-zinc-800"
                        }`}
                      >
                        {act.label}
                      </span>
                      <span
                        className={`px-1.5 py-0.5 rounded text-[10px] font-mono ${
                          dark
                            ? "bg-white/8 text-zinc-400"
                            : "bg-black/5 text-zinc-500"
                        }`}
                      >
                        {act.hint}
                      </span>
                    </div>
                  );
                })}
              </div>
            </div>
          ) : (
            <div className="flex-1 min-h-0 flex">
              {/* 左侧结果列表 */}
              <div
                ref={listRef}
                className="flex-1 min-w-0 overflow-y-auto p-1.5 space-y-0.5"
              >
                {resp.items.length === 0 ? (
                  <div className="h-[48px] flex items-center justify-center text-xs text-zinc-400 px-3 text-center">
                    {t.search.noMatch}
                  </div>
                ) : (
                  resp.items.map((item, idx) => {
                    const isSel = idx === selected;
                    return (
                      <div
                        key={item.id}
                        data-row={idx}
                        onMouseEnter={() => setSelected(idx)}
                        onClick={() => openItem(item, false)}
                        className={`relative group flex items-center gap-3 pl-3.5 pr-2.5 py-1.5 rounded-xl cursor-pointer transition-colors ${
                          isSel
                            ? dark
                              ? "bg-white/11 ring-1 ring-white/12"
                              : "bg-white/95 shadow-2xs ring-1 ring-black/6"
                            : dark
                            ? "hover:bg-white/5"
                            : "hover:bg-white/55"
                        }`}
                      >
                        {isSel && (
                          <span
                            className="absolute left-1 top-1/2 -translate-y-1/2 w-[3px] h-5 rounded-full"
                            style={{ backgroundColor: accentColor }}
                          />
                        )}

                        {renderIcon(item)}

                        <div className="min-w-0 flex-1">
                          <div className="flex items-center gap-1.5">
                            <span
                              className={`text-[13.5px] font-semibold truncate ${
                                dark ? "text-zinc-100" : "text-zinc-900"
                              }`}
                            >
                              <HighlightedName
                                text={item.name}
                                query={query}
                                accentColor={accentColor}
                              />
                            </span>
                            {item.isFavorite && (
                              <Star className="w-3.5 h-3.5 text-amber-400 fill-amber-400 shrink-0" />
                            )}
                            {item.inScope && (
                              <span className="px-1.5 py-0.2 text-[10px] font-semibold rounded bg-teal-500/15 text-teal-600 dark:text-teal-300 shrink-0">
                                {t.search.scopeTag}
                              </span>
                            )}
                            {item.learned && (
                              <span className="inline-flex items-center gap-0.5 px-1.5 py-0.2 text-[10px] font-semibold rounded bg-amber-500/15 text-amber-600 dark:text-amber-300 shrink-0">
                                <Sparkles className="w-2.5 h-2.5" />
                                {t.search.learnedTag}
                              </span>
                            )}
                            {item.kind === "app" && (
                              <span className="px-1.5 py-0.2 text-[10px] font-medium rounded bg-blue-500/15 text-blue-500 shrink-0">
                                {t.search.appTag}
                              </span>
                            )}
                            {item.kind === "web" && (
                              <span className="px-1.5 py-0.2 text-[10px] font-medium rounded bg-sky-500/15 text-sky-500 shrink-0">
                                {t.search.webTag}
                              </span>
                            )}
                            {item.kind === "cmd" && (
                              <span className="px-1.5 py-0.2 text-[10px] font-medium rounded bg-violet-500/15 text-violet-500 shrink-0">
                                {t.search.cmdTag}
                              </span>
                            )}
                            {item.kind === "custom" && (
                              <span className="px-1.5 py-0.2 text-[10px] font-medium rounded bg-fuchsia-500/15 text-fuchsia-500 shrink-0">
                                {t.search.customTag}
                              </span>
                            )}
                            {item.kind === "calc" && (
                              <span className="px-1.5 py-0.2 text-[10px] font-medium rounded bg-emerald-500/15 text-emerald-500 shrink-0">
                                {t.search.calcTag}
                              </span>
                            )}
                          </div>
                          <div
                            className={`text-[11px] truncate ${
                              dark ? "text-zinc-400" : "text-zinc-500"
                            }`}
                          >
                            {item.subtitle}
                          </div>
                        </div>

                        {isSel && canShowActions(item) && (
                          <div className="flex items-center gap-1 shrink-0">
                            <button
                              type="button"
                              title="Quick Look 预览 (Tab)"
                              onClick={(e) => {
                                e.stopPropagation();
                                setPreviewOpen((v) => !v);
                              }}
                              className={`p-1.5 rounded-lg transition cursor-pointer ${
                                previewOpen
                                  ? "bg-blue-500/20 text-blue-500"
                                  : dark
                                  ? "bg-white/8 text-zinc-300 hover:bg-white/15"
                                  : "bg-black/5 text-zinc-600 hover:bg-black/10"
                              }`}
                            >
                              <Eye className="w-3.5 h-3.5" />
                            </button>
                            <button
                              type="button"
                              title="打开动作菜单 (→)"
                              onClick={(e) => {
                                e.stopPropagation();
                                setPreviewOpen(false);
                                setActionIdx(0);
                                setActionMode(true);
                              }}
                              className={`flex items-center gap-0.5 px-2 py-1 rounded-lg text-[11px] font-medium transition cursor-pointer ${
                                dark
                                  ? "bg-white/10 text-zinc-200 hover:bg-white/18"
                                  : "bg-black/5 text-zinc-600 hover:bg-black/10"
                              }`}
                            >
                              <span>{t.search.actionsTitle}</span>
                              <ChevronRight className="w-3.5 h-3.5" />
                            </button>
                          </div>
                        )}
                      </div>
                    );
                  })
                )}
              </div>

              {/* 右侧 Quick Look 快速预览面板 (Tab 切换) */}
              {previewOpen && canShowActions(activeItem) && (
                <div
                  className={`w-[340px] shrink-0 border-l flex flex-col overflow-hidden ${
                    dark
                      ? "border-white/10 bg-black/25"
                      : "border-black/8 bg-white/75"
                  }`}
                >
                  <div
                    className={`px-3 py-2 border-b ${
                      dark ? "border-white/8" : "border-black/6"
                    }`}
                  >
                    <div className="text-xs font-semibold truncate">
                      {preview?.title || activeItem?.name}
                    </div>
                    <div
                      className={`text-[10.5px] truncate mt-0.5 ${
                        dark ? "text-zinc-400" : "text-zinc-500"
                      }`}
                    >
                      {preview?.subtitle || "加载预览中..."}
                    </div>
                  </div>
                  <div className="flex-1 overflow-auto p-3">
                    {preview?.kind === "image" && preview.dataUrl && (
                      <div className="h-full flex items-center justify-center">
                        <img
                          src={preview.dataUrl}
                          alt={preview.title}
                          className="max-h-full max-w-full rounded-lg object-contain shadow-xs"
                        />
                      </div>
                    )}
                    {preview?.kind === "text" && preview.text !== null && (
                      <pre
                        className={`text-[11px] leading-relaxed font-mono whitespace-pre-wrap break-all ${
                          dark ? "text-zinc-200" : "text-zinc-800"
                        }`}
                      >
                        {preview.text}
                        {preview.truncated ? "\n\n... (已截断，仅预览前 16 KB)" : ""}
                      </pre>
                    )}
                    {preview?.kind === "dir" && (
                      <div className="space-y-1">
                        {preview.dirEntries.length === 0 ? (
                          <div className="text-xs text-zinc-400">空文件夹</div>
                        ) : (
                          preview.dirEntries.map((ent) => (
                            <div
                              key={ent.name}
                              className="flex items-center gap-2 text-xs py-0.5 truncate"
                            >
                              {ent.isDir ? (
                                <Folder className="w-3.5 h-3.5 text-amber-500 shrink-0" />
                              ) : (
                                <FileText className="w-3.5 h-3.5 text-zinc-400 shrink-0" />
                              )}
                              <span className="truncate">{ent.name}</span>
                            </div>
                          ))
                        )}
                      </div>
                    )}
                    {preview?.kind === "unsupported" && (
                      <div className="h-full flex flex-col items-center justify-center text-center text-xs text-zinc-400 gap-2">
                        <FileText className="w-8 h-8 opacity-40" />
                        <span>{preview.subtitle}</span>
                      </div>
                    )}
                  </div>
                </div>
              )}
            </div>
          )}
        </>
      )}

      {/* 底部锚定的极简搜索栏 */}
      <div
        className={`h-[56px] shrink-0 flex items-center gap-2.5 px-4 ${
          showPanel
            ? dark
              ? "border-t border-white/10 bg-white/[0.03]"
              : "border-t border-black/[0.06] bg-white/90"
            : ""
        }`}
      >
        <Search
          className="w-[18px] h-[18px] shrink-0 opacity-85"
          style={{ color: accentColor }}
        />
        <input
          ref={inputRef}
          type="text"
          value={query}
          onChange={(e) => {
            if (helpOpen) setHelpOpen(false);
            setQuery(e.target.value);
          }}
          onKeyDown={onKeyDown}
          autoFocus
          spellCheck={false}
          placeholder={
            context.dialogMode
              ? t.search.dialogPlaceholder
              : activeScope
              ? t.search.scopePlaceholder
              : t.search.placeholder
          }
          className={`flex-1 min-w-0 bg-transparent outline-none text-[15.5px] font-normal tracking-[-0.01em] ${
            dark
              ? "text-white placeholder:text-zinc-500"
              : "text-zinc-900 placeholder:text-zinc-400"
          }`}
        />

        {activeScope && !context.dialogMode && (
          <span
            title={activeScope}
            className={`inline-flex items-center gap-1 max-w-[160px] px-2 py-0.5 text-[11px] font-medium rounded-md shrink-0 ${
              dark
                ? "bg-teal-500/18 text-teal-300 border border-teal-400/25"
                : "bg-teal-500/10 text-teal-700 border border-teal-500/20"
            }`}
          >
            <Folder className="w-3 h-3 shrink-0" />
            <span className="truncate">
              {activeScope.split(/[\\/]/).filter(Boolean).pop() || activeScope}
            </span>
            <button
              type="button"
              onClick={() => {
                setActiveScope(null);
                inputRef.current?.focus();
              }}
              className="opacity-70 hover:opacity-100 cursor-pointer"
              title="切换全盘搜索"
            >
              <X className="w-3 h-3" />
            </button>
          </span>
        )}

        {context.dialogMode && (
          <span
            className="px-2 py-0.5 text-[11px] font-semibold rounded-md text-white shrink-0"
            style={{ backgroundColor: accentColor }}
          >
            {t.search.dialogBadge}
          </span>
        )}

        {!hasQuery && !actionMode && (
          <button
            type="button"
            title={t.search.helpTooltip}
            onClick={() => {
              setHelpOpen((v) => !v);
              inputRef.current?.focus();
            }}
            className={`p-1.5 rounded-lg transition-colors cursor-pointer shrink-0 ${
              helpOpen
                ? dark
                  ? "bg-white/14 text-white"
                  : "bg-black/8 text-zinc-900"
                : dark
                ? "text-zinc-500 hover:bg-white/10 hover:text-zinc-200"
                : "text-zinc-400 hover:bg-black/5 hover:text-zinc-700"
            }`}
          >
            <HelpCircle className="w-4 h-4" />
          </button>
        )}

        <button
          type="button"
          title={t.search.settingsTooltip}
          onClick={() => invoke("open_settings_from_search").catch(() => {})}
          className={`p-1.5 rounded-lg transition-colors cursor-pointer shrink-0 ${
            dark
              ? "text-zinc-500 hover:bg-white/10 hover:text-zinc-200"
              : "text-zinc-400 hover:bg-black/5 hover:text-zinc-700"
          }`}
        >
          <Settings className="w-4 h-4" />
        </button>
      </div>
    </div>
  );
};
