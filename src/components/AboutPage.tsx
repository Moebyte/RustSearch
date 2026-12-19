import React, { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  CheckCircle2,
  CloudDownload,
  Download,
  ExternalLink,
  Github,
  Heart,
  RefreshCw,
  ShieldCheck,
  Sparkles,
} from "lucide-react";
import { getText } from "../i18n";
import type { AppConfig, RuntimeInfo } from "../types";
import { MoebyteBadge, RustSearchIcon, RustSearchWordmark } from "./BrandLogos";

interface GhAsset {
  name: string;
  browser_download_url: string;
}

interface UpdateResult {
  status: "idle" | "checking" | "up_to_date" | "available" | "error";
  latestVersion?: string;
  releaseUrl?: string;
  notes?: string;
  message?: string;
  assetUrl?: string;
  assetName?: string;
  checksumsUrl?: string;
}

interface Props {
  dark: boolean;
  config: AppConfig;
  runtime: RuntimeInfo | null;
  autoCheckOnMount?: boolean;
  onUpdate: (patch: Partial<AppConfig>) => Promise<void>;
}

function compareSemver(a: string, b: string): number {
  const pa = a
    .replace(/^v/i, "")
    .split(".")
    .map((n) => parseInt(n, 10) || 0);
  const pb = b
    .replace(/^v/i, "")
    .split(".")
    .map((n) => parseInt(n, 10) || 0);
  for (let i = 0; i < Math.max(pa.length, pb.length, 3); i++) {
    const va = pa[i] ?? 0;
    const vb = pb[i] ?? 0;
    if (va !== vb) return va > vb ? 1 : -1;
  }
  return 0;
}

export const AboutPage: React.FC<Props> = ({
  dark,
  config,
  runtime,
  autoCheckOnMount = false,
  onUpdate,
}) => {
  const t = getText(config.language);
  const [repoDraft, setRepoDraft] = useState(
    config.updateRepo || "Moebyte/RustSearch",
  );
  const [mirrorDraft, setMirrorDraft] = useState(config.updateMirror || "");
  const [updateState, setUpdateState] = useState<UpdateResult>({
    status: "idle",
  });
  const [installing, setInstalling] = useState(false);
  const [installMsg, setInstallMsg] = useState<string | null>(null);
  const [installError, setInstallError] = useState(false);
  const autoCheckedRef = React.useRef(false);

  useEffect(() => {
    setRepoDraft(config.updateRepo || "Moebyte/RustSearch");
  }, [config.updateRepo]);

  useEffect(() => {
    setMirrorDraft(config.updateMirror || "");
  }, [config.updateMirror]);

  useEffect(() => {
    if (autoCheckOnMount && !autoCheckedRef.current) {
      autoCheckedRef.current = true;
      void handleCheckUpdate();
    }
  }, [autoCheckOnMount]);

  const currentVersion = runtime?.version || "0.3.1";
  const repoSlug = (config.updateRepo || "Moebyte/RustSearch").trim();

  const openUrl = (url: string) => {
    invoke("open_external_url", { url }).catch(console.error);
  };

  const handleSaveRepo = () => {
    const cleaned = repoDraft
      .trim()
      .replace(/^https?:\/\/github\.com\//i, "")
      .replace(/\/+$/, "");
    void onUpdate({
      updateRepo: cleaned || "Moebyte/RustSearch",
      updateMirror: mirrorDraft.trim(),
    });
  };

  const handleCheckUpdate = async () => {
    const targetRepo = (repoDraft.trim() || repoSlug)
      .replace(/^https?:\/\/github\.com\//i, "")
      .replace(/\/+$/, "");
    if (!targetRepo.includes("/")) {
      setUpdateState({
        status: "error",
        message: "仓库格式应为 owner/repo（例如 Moebyte/RustSearch）",
      });
      return;
    }

    setUpdateState({ status: "checking" });
    setInstallMsg(null);
    const controller = new AbortController();
    const timer = setTimeout(() => controller.abort(), 8000);

    try {
      const resp = await fetch(
        `https://api.github.com/repos/${targetRepo}/releases/latest`,
        {
          headers: { Accept: "application/vnd.github+json" },
          signal: controller.signal,
        },
      );
      clearTimeout(timer);

      if (resp.status === 404) {
        setUpdateState({
          status: "error",
          message: `尚未在 GitHub (${targetRepo}) 检测到已发布的 Release`,
        });
        return;
      }
      if (!resp.ok) {
        setUpdateState({
          status: "error",
          message: `检查更新失败（HTTP ${resp.status}）`,
        });
        return;
      }

      const data = (await resp.json()) as {
        tag_name?: string;
        html_url?: string;
        body?: string;
        assets?: GhAsset[];
      };
      const latest = (data.tag_name || "").trim();
      if (!latest) {
        setUpdateState({ status: "error", message: "未解析到有效版本号" });
        return;
      }

      if (compareSemver(latest, currentVersion) > 0) {
        const assets = data.assets || [];
        const isPortable = Boolean(runtime?.isPortable);
        const preferred = isPortable
          ? assets.find((a) => a.name.toLowerCase().endsWith("_portable.zip"))
          : assets.find((a) => a.name.toLowerCase().endsWith("-setup.exe")) ||
            assets.find((a) => a.name.toLowerCase().endsWith("_portable.zip"));
        const checksums = assets.find((a) => a.name === "SHA256SUMS.txt");

        setUpdateState({
          status: "available",
          latestVersion: latest,
          releaseUrl:
            data.html_url || `https://github.com/${targetRepo}/releases/latest`,
          notes: (data.body || "").slice(0, 360),
          assetUrl: preferred?.browser_download_url,
          assetName: preferred?.name,
          checksumsUrl: checksums?.browser_download_url,
        });
      } else {
        setUpdateState({
          status: "up_to_date",
          latestVersion: latest,
          message: t.about.upToDate(currentVersion),
        });
      }
    } catch {
      clearTimeout(timer);
      setUpdateState({
        status: "error",
        message: "连接 GitHub 超时或网络不可达，请检查网络或代理设置",
      });
    }
  };

  const handleOneClickUpdate = async () => {
    if (!updateState.assetUrl || !updateState.assetName) return;
    if (!updateState.checksumsUrl) {
      setInstallError(true);
      setInstallMsg(t.about.missingSums);
      return;
    }
    setInstalling(true);
    setInstallError(false);
    setInstallMsg(t.about.downloading);
    try {
      await invoke("download_and_install_update", {
        request: {
          assetName: updateState.assetName,
          assetUrl: updateState.assetUrl,
          checksumsUrl: updateState.checksumsUrl,
          mirrorPrefix: mirrorDraft.trim(),
          isPortable: Boolean(runtime?.isPortable),
        },
      });
      setInstallError(false);
      setInstallMsg(t.about.applying);
    } catch (e) {
      setInstallError(true);
      setInstallMsg(`${String(e)}`);
      setInstalling(false);
    }
  };

  const cardClass = dark
    ? "border-white/10 bg-[#252832]/80"
    : "border-black/8 bg-white/85 shadow-xs";

  return (
    <div className="space-y-4">
      <div className={`rounded-2xl border p-5 backdrop-blur-md ${cardClass}`}>
        <div className="flex flex-wrap items-center justify-between gap-4">
          <div className="flex items-center gap-4">
            <RustSearchIcon className="h-14 w-14 shrink-0 drop-shadow-sm" />
            <div>
              <div className="flex items-center gap-2.5">
                <RustSearchWordmark className="text-2xl" />
                <span className="rounded-full bg-[#2563EB]/15 px-2.5 py-0.5 font-mono text-xs font-semibold text-[#2563EB] dark:text-blue-300">
                  v{currentVersion}
                </span>
                {runtime && (
                  <span
                    className={`rounded-full border px-2.5 py-0.5 text-[11px] ${
                      dark
                        ? "border-white/10 bg-white/5 text-zinc-300"
                        : "border-zinc-200 bg-zinc-50 text-zinc-600"
                    }`}
                  >
                    {runtime.isPortable ? t.about.portable : t.about.installed}
                  </span>
                )}
              </div>
              <p className={`mt-1 text-xs ${dark ? "text-zinc-400" : "text-zinc-500"}`}>
                {t.about.tagline}
              </p>
            </div>
          </div>

          <button
            type="button"
            onClick={() => openUrl(`https://github.com/${repoSlug}`)}
            className={`inline-flex items-center gap-1.5 rounded-xl border px-3.5 py-2 text-xs font-medium transition cursor-pointer ${
              dark
                ? "border-white/10 bg-white/5 text-zinc-200 hover:bg-white/10"
                : "border-zinc-200 bg-zinc-50 text-zinc-700 hover:bg-zinc-100"
            }`}
          >
            <Github className="h-4 w-4" />
            <span>{t.about.homepage}</span>
            <ExternalLink className="h-3 w-3 opacity-60" />
          </button>
        </div>

        <div
          className={`mt-5 flex flex-wrap items-center justify-between gap-4 rounded-xl border px-4 py-3.5 ${
            dark
              ? "border-blue-500/20 bg-gradient-to-r from-blue-950/40 via-slate-900/30 to-transparent"
              : "border-blue-500/15 bg-gradient-to-r from-blue-50/80 via-cyan-50/40 to-transparent"
          }`}
        >
          <div className="flex items-center gap-3.5">
            <MoebyteBadge />
            <div className={`h-6 w-px ${dark ? "bg-white/10" : "bg-zinc-200"}`} />
            <div>
              <div className="text-xs font-semibold">{t.about.publisherTitle}</div>
              <div className={`text-[11px] ${dark ? "text-zinc-400" : "text-zinc-500"}`}>
                {t.about.publisherSub}
              </div>
            </div>
          </div>
          <span
            className={`inline-flex items-center gap-1.5 rounded-lg px-2.5 py-1 text-[11px] font-medium ring-1 ring-blue-500/20 ${
              dark ? "bg-slate-900/90 text-blue-300" : "bg-white/90 text-[#2563EB]"
            }`}
          >
            <ShieldCheck className="h-3.5 w-3.5" />
            Rust + Win32 + Tauri v2
          </span>
        </div>
      </div>

      {/* Online Update + One-click SHA-256 Download */}
      <div className={`space-y-4 rounded-2xl border p-5 backdrop-blur-md ${cardClass}`}>
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div>
            <div className="flex items-center gap-2 text-sm font-semibold">
              <CloudDownload className="h-4 w-4 text-[#2563EB] dark:text-blue-400" />
              <span>{t.about.updateTitle}</span>
            </div>
            <p className={`mt-0.5 text-xs ${dark ? "text-zinc-400" : "text-zinc-500"}`}>
              {t.about.updateDesc}
            </p>
          </div>
          <button
            type="button"
            onClick={handleCheckUpdate}
            disabled={updateState.status === "checking" || installing}
            className="inline-flex items-center gap-1.5 rounded-xl bg-[#2563EB] px-4 py-2 text-xs font-semibold text-white shadow-xs transition hover:bg-blue-700 disabled:opacity-60 cursor-pointer"
          >
            <RefreshCw
              className={`h-3.5 w-3.5 ${updateState.status === "checking" ? "animate-spin" : ""}`}
            />
            <span>
              {updateState.status === "checking" ? t.about.checking : t.about.checkBtn}
            </span>
          </button>
        </div>

        {updateState.status === "up_to_date" && (
          <div className="flex items-center gap-2 rounded-xl border border-emerald-500/30 bg-emerald-500/10 px-3.5 py-2.5 text-xs text-emerald-600 dark:text-emerald-300">
            <CheckCircle2 className="h-4 w-4 shrink-0" />
            <span>{updateState.message}</span>
          </div>
        )}

        {updateState.status === "available" && (
          <div className="space-y-2.5 rounded-xl border border-blue-500/30 bg-blue-500/10 p-3.5">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex items-center gap-2 text-xs font-semibold text-[#2563EB] dark:text-blue-300">
                <Sparkles className="h-4 w-4" />
                <span>{t.about.foundNew(updateState.latestVersion || "")}</span>
              </div>
              <div className="flex items-center gap-2">
                {updateState.assetUrl && (
                  <button
                    type="button"
                    disabled={installing}
                    onClick={handleOneClickUpdate}
                    className="inline-flex items-center gap-1.5 rounded-lg bg-emerald-600 px-3 py-1.5 text-xs font-semibold text-white hover:bg-emerald-500 disabled:opacity-60 cursor-pointer"
                  >
                    <Download className="h-3.5 w-3.5" />
                    <span>
                      {installing ? t.about.downloading : t.about.oneClickUpdate}
                    </span>
                  </button>
                )}
                {updateState.releaseUrl && (
                  <button
                    type="button"
                    onClick={() => openUrl(updateState.releaseUrl!)}
                    className="inline-flex items-center gap-1 rounded-lg bg-[#2563EB] px-3 py-1.5 text-xs font-medium text-white hover:bg-blue-700 cursor-pointer"
                  >
                    <span>{t.about.goDownload}</span>
                    <ExternalLink className="h-3 w-3" />
                  </button>
                )}
              </div>
            </div>
            {installMsg && (
              <div
                className={`rounded-lg px-2.5 py-1.5 text-[11px] font-medium ${
                  installError
                    ? "bg-rose-500/15 text-rose-600 dark:text-rose-300"
                    : "bg-black/10 text-[#2563EB] dark:text-blue-200"
                }`}
              >
                {installMsg}
              </div>
            )}
            {updateState.notes && (
              <p
                className={`whitespace-pre-wrap text-[11px] leading-relaxed ${
                  dark ? "text-zinc-300" : "text-zinc-600"
                }`}
              >
                {updateState.notes}
              </p>
            )}
          </div>
        )}

        {updateState.status === "error" && (
          <div className="rounded-xl border border-amber-500/30 bg-amber-500/10 px-3.5 py-2.5 text-xs text-amber-700 dark:text-amber-300">
            {updateState.message}
          </div>
        )}

        <div
          className={`flex flex-wrap items-center gap-2 border-t pt-3 ${
            dark ? "border-white/10" : "border-zinc-100"
          }`}
        >
          <span className={`text-xs ${dark ? "text-zinc-400" : "text-zinc-500"}`}>
            {t.about.repoLabel}
          </span>
          <input
            type="text"
            value={repoDraft}
            onChange={(e) => setRepoDraft(e.target.value)}
            placeholder="Moebyte/RustSearch"
            className={`w-48 rounded-lg border px-2.5 py-1.5 font-mono text-xs outline-none focus:border-[#2563EB] ${
              dark
                ? "border-white/10 bg-black/25 text-zinc-200"
                : "border-zinc-200 bg-zinc-50 text-zinc-800"
            }`}
          />
          <input
            type="text"
            value={mirrorDraft}
            onChange={(e) => setMirrorDraft(e.target.value)}
            placeholder={t.about.mirrorPlaceholder}
            className={`min-w-[200px] flex-1 rounded-lg border px-2.5 py-1.5 font-mono text-xs outline-none focus:border-[#2563EB] ${
              dark
                ? "border-white/10 bg-black/25 text-zinc-200"
                : "border-zinc-200 bg-zinc-50 text-zinc-800"
            }`}
          />
          <button
            type="button"
            onClick={handleSaveRepo}
            className={`rounded-lg border px-3 py-1.5 text-xs font-medium cursor-pointer ${
              dark
                ? "border-white/10 bg-white/5 text-zinc-200 hover:bg-white/10"
                : "border-zinc-200 bg-white text-zinc-700 hover:bg-zinc-50"
            }`}
          >
            {t.about.saveRepo}
          </button>
        </div>
      </div>

      <div className={`rounded-2xl border p-5 backdrop-blur-md ${cardClass}`}>
        <div className="flex items-center gap-2 text-sm font-semibold">
          <Heart className="h-4 w-4 text-rose-500" />
          <span>{t.about.creditsTitle}</span>
        </div>
        <p className={`mt-2 text-xs leading-relaxed ${dark ? "text-zinc-400" : "text-zinc-600"}`}>
          {t.about.creditsBody}
        </p>
        {runtime && (
          <p className={`mt-2 font-mono text-[11px] truncate ${dark ? "text-zinc-500" : "text-zinc-400"}`}>
            {t.about.configLabel} {runtime.configPath}
          </p>
        )}
      </div>
    </div>
  );
};
