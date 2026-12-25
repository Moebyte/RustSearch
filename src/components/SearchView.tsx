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
  Loader2,
  Scissors,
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
  ShellMenuItem,
  ShellMenuResponse,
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
  keywords: string;
  hint: string;
  danger?: boolean;
  icon: React.ReactNode;
}

type UnifiedActionRow =
  | { kind: "builtin"; key: string; spec: ActionSpec }
  | {
      kind: "shell";
      key: string;
      item: ShellMenuItem;
      displayLabel: string;
    };

function matchesActionFilter(
  filter: string,
  label: string,
  extraTokens: string,
): boolean {
  const f = filter.trim().toLowerCase();
  if (!f) return true;
  const hay = `${label} ${extraTokens}`.toLowerCase();
  return f.split(/\s+/).every((tok) => {
    if (hay.includes(tok)) return true;
    // 子序列匹配（如 fzlj / wr）
    let qi = 0;
    for (let i = 0; i < hay.length && qi < tok.length; i++) {
      if (hay[i] === tok[qi]) qi++;
    }
    return qi === tok.length;
  });
}

const INPUT_BAR_H = 56;
const STATUS_STRIP_H = 30;
const ROW_H = 50;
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
  const [actionFilter, setActionFilter] = useState("");
  const [shellMenu, setShellMenu] = useState<ShellMenuResponse | null>(null);
  const [shellMenuLoading, setShellMenuLoading] = useState(false);
  const [submenuStack, setSubmenuStack] = useState<
    { label: string; items: ShellMenuItem[] }[]
  >([]);
  const [previewOpen, setPreviewOpen] = useState(false);
  const [preview, setPreview] = useState<FilePreview | null>(null);
  const [helpOpen, setHelpOpen] = useState(false);

  const inputRef = useRef<HTMLInputElement | null>(null);
  const listRef = useRef<HTMLDivElement | null>(null);
  const actionListRef = useRef<HTMLDivElement | null>(null);
  const reqIdRef = useRef(0);
  const shellReqIdRef = useRef(0);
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
      setActionFilter("");
      setSubmenuStack([]);
      setShellMenu(null);
      setShellMenuLoading(false);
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
      targetH = MAX_WIN_H;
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

  useEffect(() => {
    if (!actionMode) return;
    const el = actionListRef.current?.querySelector(
      `[data-action-row="${actionIdx}"]`,
    );
    el?.scrollIntoView({ block: "nearest" });
  }, [actionIdx, actionMode]);

  const enterActionMode = (targetItem?: SearchResultItem) => {
    const item = targetItem ?? activeItem;
    if (!item || !canShowActions(item)) return;
    setPreviewOpen(false);
    setHelpOpen(false);
    setActionMode(true);
    setActionFilter("");
    setSubmenuStack([]);
    setActionIdx(0);
    setShellMenu(null);
    setShellMenuLoading(true);
    const sid = ++shellReqIdRef.current;
    invoke<ShellMenuResponse>("get_shell_menu", { path: item.path })
      .then((res) => {
        if (sid === shellReqIdRef.current) {
          setShellMenu(res);
          setShellMenuLoading(false);
        }
      })
      .catch(() => {
        if (sid === shellReqIdRef.current) {
          setShellMenu(null);
          setShellMenuLoading(false);
        }
      });
    setTimeout(() => inputRef.current?.focus(), 10);
  };

  const exitActionMode = () => {
    shellReqIdRef.current++;
    setActionMode(false);
    setActionFilter("");
    setSubmenuStack([]);
    setShellMenu(null);
    setShellMenuLoading(false);
    invoke("release_shell_menu").catch(() => {});
    setTimeout(() => {
      const el = inputRef.current;
      if (el) {
        el.focus();
        el.setSelectionRange(el.value.length, el.value.length);
      }
    }, 10);
  };

  const buildActions = (item: SearchResultItem): ActionSpec[] => {
    const zhMode = language !== "en";
    const list: ActionSpec[] = [
      {
        id: "reveal",
        label: zhMode ? "打开所在文件夹" : "Open Containing Folder",
        keywords: "dkszwjj dk reveal explorer folder 定位 文件夹",
        hint: "Ctrl+↵",
        icon: <Folder className="w-4 h-4 text-amber-500" />,
      },
      {
        id: "open",
        label: context.dialogMode
          ? zhMode
            ? "在文件框中跳转到此项"
            : "Jump to Item in Dialog"
          : zhMode
          ? "打开"
          : "Open",
        keywords: "dk open run 启动 打开 跳转",
        hint: "↵",
        icon: <FolderOpen className="w-4 h-4 text-blue-500" />,
      },
      {
        id: "copy_file",
        label: zhMode ? "复制" : "Copy File",
        keywords: "fz copy file clipboard 粘贴 复制",
        hint: "Ctrl+C",
        icon: <ClipboardCopy className="w-4 h-4 text-indigo-500" />,
      },
      {
        id: "cut_file",
        label: zhMode ? "剪切" : "Cut File",
        keywords: "jq cut move file 移动 剪切",
        hint: "Ctrl+X",
        icon: <Scissors className="w-4 h-4 text-orange-500" />,
      },
      {
        id: "copy_path",
        label: zhMode ? "复制路径至剪贴板" : "Copy Full Path",
        keywords: "fzlj path copy clipboard 路径",
        hint: "Ctrl+Shift+C",
        icon: <Copy className="w-4 h-4 text-sky-500" />,
      },
      {
        id: "open_vscode",
        label: zhMode ? "使用 VS Code 编辑" : "Open in VS Code",
        keywords: "vscode code edit 编辑",
        hint: "Code",
        icon: <Code2 className="w-4 h-4 text-sky-500" />,
      },
    ];
    if (meta?.isExecutable) {
      list.push({
        id: "run_as_admin",
        label: zhMode ? "以管理员身份运行" : "Run as Administrator",
        keywords: "gly admin uac 管理员",
        hint: "UAC",
        icon: <Shield className="w-4 h-4 text-amber-500" />,
      });
    }
    list.push(
      {
        id: "open_terminal",
        label: zhMode ? "在此目录打开终端" : "Open Terminal Here",
        keywords: "zd terminal wt powershell cmd 终端",
        hint: "WT",
        icon: <Terminal className="w-4 h-4 text-emerald-500" />,
      },
      {
        id: "copy_name",
        label: zhMode ? "复制文件名" : "Copy File Name",
        keywords: "fzwjm name 文件名",
        hint: "Name",
        icon: <FileText className="w-4 h-4 text-zinc-400" />,
      },
      {
        id: "toggle_favorite",
        label:
          item.isFavorite || meta?.isFavorite
            ? zhMode
              ? "从收藏夹移除"
              : "Remove from Favorites"
            : zhMode
            ? "添加到收藏夹 ★"
            : "Add to Favorites ★",
        keywords: "sc fav star 收藏",
        hint: "Fav",
        icon: <Star className="w-4 h-4 text-amber-400" />,
      },
      {
        id: "properties",
        label: zhMode ? "属性" : "Properties",
        keywords: "sx prop properties 属性",
        hint: "Alt+↵",
        icon: <Info className="w-4 h-4 text-zinc-400" />,
      },
      {
        id: "recycle",
        label: zhMode ? "删除到回收站" : "Move to Recycle Bin",
        keywords: "sc del delete recycle 删除 回收站",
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
          exitActionMode();
        }
      })
      .catch(() => {});
  };

  // 构建当前动作模式可见列表（内置动作 + Windows 快捷菜单，支持拼音/英文实时筛选与子菜单扁平搜索）
  const { builtinRows, shellRows, unifiedActionRows } = React.useMemo(() => {
    if (!actionMode || !activeItem) {
      return {
        builtinRows: [] as UnifiedActionRow[],
        shellRows: [] as UnifiedActionRow[],
        unifiedActionRows: [] as UnifiedActionRow[],
      };
    }

    const filter = actionFilter.trim();

    if (submenuStack.length > 0) {
      const top = submenuStack[submenuStack.length - 1];
      const rows: UnifiedActionRow[] = [];
      for (const sm of top.items) {
        if (matchesActionFilter(filter, sm.label, sm.pinyin)) {
          rows.push({
            kind: "shell",
            key: `sub:${sm.cmdId}:${sm.label}`,
            item: sm,
            displayLabel: sm.label,
          });
        }
      }
      return { builtinRows: [], shellRows: rows, unifiedActionRows: rows };
    }

    const builtins: UnifiedActionRow[] = buildActions(activeItem)
      .filter((a) => matchesActionFilter(filter, a.label, a.keywords))
      .map((spec) => ({ kind: "builtin", key: `bi:${spec.id}`, spec }));

    const shells: UnifiedActionRow[] = [];
    for (const sm of shellMenu?.items ?? []) {
      if (matchesActionFilter(filter, sm.label, sm.pinyin)) {
        shells.push({
          kind: "shell",
          key: `sh:${sm.cmdId}:${sm.label}`,
          item: sm,
          displayLabel: sm.label,
        });
      }
      // 有筛选词时，同步扁平搜 1 级子菜单（如搜「解压」或「rar」直达 WinRAR 子项！）
      if (filter.length > 0 && sm.hasSubmenu && sm.children.length > 0) {
        for (const ch of sm.children) {
          if (
            matchesActionFilter(
              filter,
              `${sm.label} ${ch.label}`,
              `${sm.pinyin} ${ch.pinyin}`,
            )
          ) {
            shells.push({
              kind: "shell",
              key: `shc:${sm.label}:${ch.cmdId}:${ch.label}`,
              item: ch,
              displayLabel: `${sm.label} › ${ch.label}`,
            });
          }
        }
      }
    }

    return {
      builtinRows: builtins,
      shellRows: shells,
      unifiedActionRows: [...builtins, ...shells],
    };
  }, [actionMode, activeItem, actionFilter, submenuStack, shellMenu, meta, language, context.dialogMode]);

  useEffect(() => {
    if (actionIdx >= unifiedActionRows.length) {
      setActionIdx(0);
    }
  }, [unifiedActionRows.length, actionIdx]);

  const executeUnifiedRow = (row: UnifiedActionRow) => {
    if (row.kind === "builtin") {
      runAction(row.spec.id);
      return;
    }
    if (row.item.hasSubmenu && row.item.children.length > 0) {
      setSubmenuStack((prev) => [
        ...prev,
        { label: row.item.label, items: row.item.children },
      ]);
      setActionFilter("");
      setActionIdx(0);
      setTimeout(() => inputRef.current?.focus(), 10);
      return;
    }
    if (shellMenu && row.item.cmdId > 0) {
      invoke("invoke_shell_menu", {
        sessionId: shellMenu.sessionId,
        cmdId: row.item.cmdId,
      }).catch(() => {});
    }
  };

  const onKeyDown = (e: React.KeyboardEvent<HTMLInputElement>) => {
    if (e.nativeEvent.isComposing || e.keyCode === 229) {
      return;
    }

    if (actionMode && activeItem) {
      const inp = inputRef.current;
      const noTextSelection = !inp || inp.selectionStart === inp.selectionEnd;
      const keyLower = e.key.toLowerCase();

      if (e.ctrlKey && e.shiftKey && keyLower === "c") {
        e.preventDefault();
        runAction("copy_path");
        return;
      }
      if (e.ctrlKey && !e.shiftKey && !e.altKey && noTextSelection && keyLower === "c") {
        e.preventDefault();
        runAction("copy_file");
        return;
      }
      if (e.ctrlKey && !e.shiftKey && !e.altKey && noTextSelection && keyLower === "x") {
        e.preventDefault();
        runAction("cut_file");
        return;
      }
      if (e.key === "Delete" && actionFilter.length === 0) {
        e.preventDefault();
        runAction("recycle");
        return;
      }
      if (e.key === "Escape") {
        e.preventDefault();
        if (submenuStack.length > 0) {
          setSubmenuStack((s) => s.slice(0, -1));
          setActionFilter("");
          setActionIdx(0);
        } else {
          exitActionMode();
        }
        return;
      }
      if (
        (e.key === "ArrowLeft" || e.key === "Backspace") &&
        actionFilter.length === 0
      ) {
        e.preventDefault();
        if (submenuStack.length > 0) {
          setSubmenuStack((s) => s.slice(0, -1));
          setActionIdx(0);
        } else {
          exitActionMode();
        }
        return;
      }
      if (e.key === "ArrowDown") {
        e.preventDefault();
        if (unifiedActionRows.length > 0) {
          setActionIdx((i) => (i + 1) % unifiedActionRows.length);
        }
        return;
      }
      if (e.key === "ArrowUp") {
        e.preventDefault();
        if (unifiedActionRows.length > 0) {
          setActionIdx(
            (i) =>
              (i - 1 + unifiedActionRows.length) % unifiedActionRows.length,
          );
        }
        return;
      }
      if (
        e.key === "ArrowRight" &&
        inputRef.current &&
        inputRef.current.selectionStart === actionFilter.length
      ) {
        const cur = unifiedActionRows[actionIdx];
        if (
          cur &&
          cur.kind === "shell" &&
          cur.item.hasSubmenu &&
          cur.item.children.length > 0
        ) {
          e.preventDefault();
          executeUnifiedRow(cur);
        }
        return;
      }
      if (e.key === "Enter") {
        e.preventDefault();
        const cur = unifiedActionRows[actionIdx];
        if (cur) executeUnifiedRow(cur);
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
      enterActionMode();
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
      return;
    }

    if (showPanel && canShowActions(activeItem)) {
      const inp = inputRef.current;
      const noTextSelection = !inp || inp.selectionStart === inp.selectionEnd;
      const caretAtEnd = !inp || (inp.selectionStart === query.length && inp.selectionEnd === query.length);
      const keyLower = e.key.toLowerCase();

      if (e.ctrlKey && e.shiftKey && keyLower === "c") {
        e.preventDefault();
        runAction("copy_path");
        return;
      }
      if (e.ctrlKey && !e.shiftKey && !e.altKey && noTextSelection && keyLower === "c") {
        e.preventDefault();
        runAction("copy_file");
        return;
      }
      if (e.ctrlKey && !e.shiftKey && !e.altKey && noTextSelection && keyLower === "x") {
        e.preventDefault();
        runAction("cut_file");
        return;
      }
      if (e.key === "Delete" && caretAtEnd) {
        e.preventDefault();
        runAction("recycle");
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
                      ? [
                          meta.extension,
                          meta.sizeDisplay && meta.sizeDisplay !== meta.extension
                            ? meta.sizeDisplay
                            : null,
                          meta.modifiedDisplay,
                        ]
                          .filter(Boolean)
                          .join(" · ")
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

          {/* 主体：动作菜单（内置动作 + Windows 原生快捷菜单 + 子菜单） OR 结果列表 + 预览 */}
          {actionMode && activeItem ? (
            <div
              ref={actionListRef}
              className="flex-1 min-h-0 overflow-y-auto p-2 flex flex-col"
            >
              <div
                className={`flex items-center gap-2.5 px-2.5 py-1.5 mb-1.5 rounded-xl border shrink-0 ${
                  dark
                    ? "bg-white/5 border-white/10"
                    : "bg-white/85 border-black/6"
                }`}
              >
                <button
                  type="button"
                  onClick={() => {
                    if (submenuStack.length > 0) {
                      setSubmenuStack((s) => s.slice(0, -1));
                      setActionFilter("");
                      setActionIdx(0);
                    } else {
                      exitActionMode();
                    }
                  }}
                  className={`p-1 rounded-lg cursor-pointer ${
                    dark ? "hover:bg-white/10" : "hover:bg-black/5"
                  }`}
                >
                  <ArrowLeft className="w-4 h-4" />
                </button>
                {renderIcon(activeItem)}
                <div className="min-w-0 flex-1">
                  <div className="text-[13px] font-semibold truncate flex items-center gap-1.5">
                    <span className="truncate">{activeItem.name}</span>
                    {submenuStack.map((sub, i) => (
                      <React.Fragment key={i}>
                        <ChevronRight className="w-3.5 h-3.5 opacity-50 shrink-0" />
                        <span
                          className="text-xs font-medium shrink-0"
                          style={{ color: accentColor }}
                        >
                          {sub.label}
                        </span>
                      </React.Fragment>
                    ))}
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

              {unifiedActionRows.length === 0 && !shellMenuLoading ? (
                <div className="py-8 text-center text-xs text-zinc-400">
                  {t.search.noMatchingActions}
                </div>
              ) : (
                <div className="space-y-0.5">
                  {/* 1. 内置核心动作 */}
                  {builtinRows.map((row, idx) => {
                    if (row.kind !== "builtin") return null;
                    const act = row.spec;
                    const isSel = idx === actionIdx;
                    return (
                      <div
                        key={row.key}
                        data-action-row={idx}
                        onMouseEnter={() => setActionIdx(idx)}
                        onClick={() => executeUnifiedRow(row)}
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
                              backgroundColor: act.danger
                                ? "#f43f5e"
                                : accentColor,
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
                          <HighlightedName
                            text={act.label}
                            query={actionFilter}
                            accentColor={accentColor}
                          />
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

                  {/* 2. Windows 原生「快捷菜单」分组标题 */}
                  {submenuStack.length === 0 &&
                    (shellMenuLoading || shellRows.length > 0) && (
                      <div
                        className={`flex items-center gap-2 px-3 pt-2.5 pb-1 text-[11px] font-medium ${
                          dark ? "text-zinc-400" : "text-zinc-400"
                        }`}
                      >
                        <span>{t.search.shellMenuSection}</span>
                        <div
                          className={`flex-1 h-px ${
                            dark ? "bg-white/8" : "bg-black/6"
                          }`}
                        />
                        {shellMenuLoading && (
                          <span className="inline-flex items-center gap-1 text-[10.5px]">
                            <Loader2 className="w-3 h-3 animate-spin" />
                            {t.search.shellMenuLoading}
                          </span>
                        )}
                      </div>
                    )}

                  {/* 3. Windows 原生 Shell 右键菜单项（带真实图标与子菜单箭头） */}
                  {shellRows.map((row, sIdx) => {
                    if (row.kind !== "shell") return null;
                    const globalIdx = builtinRows.length + sIdx;
                    const isSel = globalIdx === actionIdx;
                    const sm = row.item;
                    return (
                      <div
                        key={row.key}
                        data-action-row={globalIdx}
                        onMouseEnter={() => setActionIdx(globalIdx)}
                        onClick={() => executeUnifiedRow(row)}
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
                            style={{ backgroundColor: accentColor }}
                          />
                        )}
                        <span className="ml-1 w-4 h-4 flex items-center justify-center shrink-0">
                          {sm.icon ? (
                            <img
                              src={sm.icon}
                              alt=""
                              className="w-4 h-4 object-contain"
                              draggable={false}
                            />
                          ) : (
                            <span className="w-1.5 h-1.5 rounded-full bg-current opacity-25" />
                          )}
                        </span>
                        <span
                          className={`flex-1 text-[13px] truncate ${
                            dark ? "text-zinc-200" : "text-zinc-800"
                          }`}
                        >
                          <HighlightedName
                            text={row.displayLabel}
                            query={actionFilter}
                            accentColor={accentColor}
                          />
                        </span>
                        {sm.hasSubmenu && (
                          <ChevronRight
                            className={`w-4 h-4 shrink-0 ${
                              dark ? "text-zinc-400" : "text-zinc-400"
                            }`}
                          />
                        )}
                      </div>
                    );
                  })}
                </div>
              )}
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
                    {(() => {
                      const parts = query.trim().toLowerCase().split(/\s+/).filter(Boolean);
                      const filterOnly =
                        parts.length > 0 &&
                        parts.every(
                          (p) =>
                            p === "f:" ||
                            p === "folder:" ||
                            p === "dir:" ||
                            p === "file:" ||
                            p === "a:" ||
                            p === "app:" ||
                            p.startsWith("dm:") ||
                            p.startsWith("size:") ||
                            p.startsWith("!"),
                        );
                      if (filterOnly) {
                        return zh
                          ? "请继续输入文件名或扩展名（例如 ext:docx 或关键词）"
                          : "Keep typing a filename or extension (e.g. ext:docx)";
                      }
                      return t.search.noMatch;
                    })()}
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
                        onContextMenu={(e) => {
                          if (canShowActions(item)) {
                            e.preventDefault();
                            setSelected(idx);
                            enterActionMode(item);
                          }
                        }}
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
                                enterActionMode(item);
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

      {/* 底部锚定的极简搜索栏（收起态 flex-1 填满视口绝对垂直居中；动作模式下切换为「动作 | 筛选动作...」栏） */}
      <div
        className={`${
          showPanel ? "h-[56px] shrink-0" : "flex-1 min-h-0"
        } flex items-center gap-2.5 px-4 ${
          showPanel
            ? dark
              ? "border-t border-white/10 bg-white/[0.03]"
              : "border-t border-black/[0.06] bg-white/90"
            : ""
        }`}
      >
        {actionMode ? (
          <button
            type="button"
            onClick={() => {
              if (submenuStack.length > 0) {
                setSubmenuStack((s) => s.slice(0, -1));
                setActionFilter("");
                setActionIdx(0);
              } else {
                exitActionMode();
              }
            }}
            className={`inline-flex items-center gap-1 pr-2.5 mr-0.5 border-r text-[14px] font-semibold cursor-pointer shrink-0 transition ${
              dark
                ? "border-white/12 text-zinc-200 hover:text-white"
                : "border-black/10 text-zinc-700 hover:text-zinc-950"
            }`}
          >
            <ArrowLeft className="w-3.5 h-3.5 opacity-70" />
            <span>
              {submenuStack.length > 0
                ? submenuStack[submenuStack.length - 1].label
                : t.search.actionBadge}
            </span>
          </button>
        ) : (
          <Search
            className="w-[18px] h-[18px] shrink-0 opacity-85"
            style={{ color: accentColor }}
          />
        )}
        <input
          ref={inputRef}
          type="text"
          value={actionMode ? actionFilter : query}
          onChange={(e) => {
            if (actionMode) {
              setActionFilter(e.target.value);
              setActionIdx(0);
            } else {
              if (helpOpen) setHelpOpen(false);
              setQuery(e.target.value);
            }
          }}
          onKeyDown={onKeyDown}
          autoFocus
          spellCheck={false}
          placeholder={
            actionMode
              ? t.search.actionFilterPlaceholder
              : context.dialogMode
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
