import React, { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  AppWindow,
  ArrowLeft,
  Calculator,
  ChevronRight,
  ClipboardCopy,
  Copy,
  FileText,
  Folder,
  FolderOpen,
  Globe,
  Info,
  Search,
  Settings,
  Shield,
  ShieldAlert,
  Star,
  Terminal,
  Trash2,
} from "lucide-react";
import type {
  FileMetaInfo,
  LaunchContext,
  SearchResponse,
  SearchResultItem,
} from "../types";

interface Props {
  dark: boolean;
  accentColor: string;
  context: LaunchContext;
}

interface ActionSpec {
  id: string;
  label: string;
  hint: string;
  danger?: boolean;
  icon: React.ReactNode;
}

const INPUT_BAR_H = 60;
const STATUS_STRIP_H = 30;
const ROW_H = 50;
const ACTION_ROW_H = 38;
const MAX_WIN_H = 470;

function formatCount(n: number): string {
  if (n >= 10_000) return `${(n / 10_000).toFixed(1)}万`;
  return n.toLocaleString();
}

export const SearchView: React.FC<Props> = ({ dark, accentColor, context }) => {
  const [query, setQuery] = useState("");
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

  const inputRef = useRef<HTMLInputElement | null>(null);
  const listRef = useRef<HTMLDivElement | null>(null);
  const reqIdRef = useRef(0);

  useEffect(() => {
    inputRef.current?.focus();
    const timer = setTimeout(() => inputRef.current?.focus(), 40);
    return () => clearTimeout(timer);
  }, []);

  useEffect(() => {
    const id = ++reqIdRef.current;
    invoke<SearchResponse>("search_query", { query, limit: 24 })
      .then((res) => {
        if (id === reqIdRef.current) {
          setResp(res);
          setSelected(0);
          setActionMode(false);
        }
      })
      .catch(() => {});
  }, [query]);

  const hasQuery = query.trim().length > 0;
  const showPanel = hasQuery || actionMode;
  const activeItem = resp.items[selected] ?? null;

  // 根据当前内容动态计算窗口高度，底边锚定在屏幕中下方，结果向上平滑展开！
  useEffect(() => {
    let targetH = INPUT_BAR_H;
    if (actionMode && activeItem) {
      const actionCount = meta?.isExecutable ? 10 : 9;
      targetH = Math.min(
        MAX_WIN_H,
        INPUT_BAR_H + 58 + actionCount * ACTION_ROW_H + 16,
      );
    } else if (hasQuery) {
      const rows = Math.max(1, Math.min(resp.items.length, 7));
      targetH = Math.min(
        MAX_WIN_H,
        INPUT_BAR_H + STATUS_STRIP_H + rows * ROW_H + 14,
      );
    }
    invoke("set_search_window_height", { heightDip: targetH }).catch(() => {});
  }, [hasQuery, actionMode, resp.items.length, activeItem?.id, meta?.isExecutable]);

  useEffect(() => {
    if (
      showPanel &&
      activeItem &&
      (activeItem.kind === "file" ||
        activeItem.kind === "dir" ||
        activeItem.kind === "app")
    ) {
      invoke<FileMetaInfo>("get_file_meta", { path: activeItem.path })
        .then(setMeta)
        .catch(() => setMeta(null));
    } else {
      setMeta(null);
    }
  }, [showPanel, activeItem?.id]);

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

  const canShowActions = (item: SearchResultItem | null): boolean =>
    Boolean(
      item && (item.kind === "file" || item.kind === "dir" || item.kind === "app"),
    );

  const openItem = (item: SearchResultItem, reveal = false) => {
    invoke("open_result_item", {
      path: item.path,
      kind: item.kind,
      isDir: item.isDir,
      revealInExplorer: reveal,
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

    if (e.key === "Escape") {
      e.preventDefault();
      invoke("close_ui").catch(() => {});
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
    if (item.kind === "cmd") {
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

  return (
    <div
      className={`h-full w-full flex flex-col justify-end border ${
        dark
          ? "bg-[#1f222a]/86 text-zinc-100 border-white/15"
          : "bg-[#f6f8fc]/88 text-zinc-900 border-black/10"
      }`}
    >
      {/* 向上展开的结果面板 / 动作面板（无输入时完全不渲染，窗口仅为 60px 搜索栏） */}
      {showPanel && (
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
                      : `NTFS ${formatCount(resp.totalIndexed)} 项 · ${resp.elapsedMs.toFixed(1)} ms`}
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
                  <span>索引服务未运行 · 点此安装</span>
                </button>
              )}
            </div>
            <div className="flex items-center gap-2.5 shrink-0 opacity-85">
              {canShowActions(activeItem) && !actionMode && <span>→ 动作</span>}
              <span>↵ {context.dialogMode ? "跳转" : "打开"}</span>
              {!context.dialogMode && !actionMode && <span>Ctrl+↵ 定位</span>}
              <span>Esc</span>
            </div>
          </div>

          {/* 结果列表或二级动作菜单 */}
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
                  ← 返回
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
            <div ref={listRef} className="flex-1 overflow-y-auto p-1.5 space-y-0.5">
              {resp.items.length === 0 ? (
                <div className="h-[48px] flex items-center justify-center text-xs text-zinc-400">
                  没有找到匹配项（支持 f: 文件夹 / ext:pdf / g 搜索 / 拼音首字母）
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
                            {item.name}
                          </span>
                          {item.isFavorite && (
                            <Star className="w-3.5 h-3.5 text-amber-400 fill-amber-400 shrink-0" />
                          )}
                          {item.kind === "app" && (
                            <span className="px-1.5 py-0.2 text-[10px] font-medium rounded bg-blue-500/15 text-blue-500 shrink-0">
                              应用
                            </span>
                          )}
                          {item.kind === "web" && (
                            <span className="px-1.5 py-0.2 text-[10px] font-medium rounded bg-sky-500/15 text-sky-500 shrink-0">
                              网页
                            </span>
                          )}
                          {item.kind === "cmd" && (
                            <span className="px-1.5 py-0.2 text-[10px] font-medium rounded bg-violet-500/15 text-violet-500 shrink-0">
                              命令
                            </span>
                          )}
                          {item.kind === "calc" && (
                            <span className="px-1.5 py-0.2 text-[10px] font-medium rounded bg-emerald-500/15 text-emerald-500 shrink-0">
                              计算器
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
                        <button
                          type="button"
                          title="打开动作菜单 (→)"
                          onClick={(e) => {
                            e.stopPropagation();
                            setActionIdx(0);
                            setActionMode(true);
                          }}
                          className={`flex items-center gap-0.5 px-2 py-1 rounded-lg text-[11px] font-medium transition cursor-pointer shrink-0 ${
                            dark
                              ? "bg-white/10 text-zinc-200 hover:bg-white/18"
                              : "bg-black/5 text-zinc-600 hover:bg-black/10"
                          }`}
                        >
                          <span>动作</span>
                          <ChevronRight className="w-3.5 h-3.5" />
                        </button>
                      )}
                    </div>
                  );
                })
              )}
            </div>
          )}
        </>
      )}

      {/* 底部锚定的紧凑搜索栏（始终固定在屏幕中下方，不会上下跳动） */}
      <div
        className={`h-[60px] shrink-0 flex items-center gap-3 px-4 ${
          showPanel
            ? dark
              ? "border-t border-white/10 bg-white/[0.04]"
              : "border-t border-black/6 bg-white/80"
            : dark
            ? "bg-white/[0.03]"
            : "bg-white/75"
        }`}
      >
        <Search className="w-5 h-5 shrink-0" style={{ color: accentColor }} />
        <input
          ref={inputRef}
          type="text"
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          onKeyDown={onKeyDown}
          autoFocus
          spellCheck={false}
          placeholder={
            context.dialogMode
              ? "搜索全盘文件或文件夹，回车跳转当前文件框..."
              : "RustSearch · 搜文件 / 应用 / 拼音 / 网页 (g bd gh) / 算式..."
          }
          className={`flex-1 bg-transparent outline-none text-[16px] font-medium ${
            dark
              ? "text-white placeholder:text-zinc-500"
              : "text-zinc-900 placeholder:text-zinc-400"
          }`}
        />

        {context.dialogMode ? (
          <span
            className="px-2 py-0.5 text-[11px] font-semibold rounded-md text-white shrink-0"
            style={{ backgroundColor: accentColor }}
          >
            文件框直达
          </span>
        ) : (
          !showPanel &&
          resp.serviceConnected &&
          resp.totalIndexed > 0 && (
            <span
              className={`px-2 py-0.5 rounded-md text-[11px] font-mono shrink-0 ${
                dark ? "bg-white/8 text-zinc-400" : "bg-black/5 text-zinc-500"
              }`}
            >
              {formatCount(resp.totalIndexed)}
            </span>
          )
        )}

        <button
          type="button"
          title="打开设置"
          onClick={() => invoke("open_settings_from_search").catch(() => {})}
          className={`p-1.5 rounded-lg transition-colors cursor-pointer shrink-0 ${
            dark
              ? "hover:bg-white/10 text-zinc-400 hover:text-zinc-100"
              : "hover:bg-black/5 text-zinc-500 hover:text-zinc-800"
          }`}
        >
          <Settings className="w-4 h-4" />
        </button>
      </div>
    </div>
  );
};
