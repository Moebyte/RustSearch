import React from "react";

/**
 * RustSearch vector icon — matching Moebyte / FlowBar / MoeFlyout's #2563EB / #FFFFFF / #A5F3FC visual system.
 */
export const RustSearchIcon: React.FC<{ className?: string }> = ({
  className = "h-8 w-8",
}) => (
  <svg
    viewBox="0 0 128 128"
    fill="none"
    className={className}
    aria-label="RustSearch Icon"
  >
    <rect x="4" y="4" width="120" height="120" rx="32" fill="#2563EB" />
    <circle
      cx="56"
      cy="56"
      r="24"
      stroke="#FFFFFF"
      strokeWidth="12"
    />
    <path
      d="M74 74 L97 97"
      stroke="#FFFFFF"
      strokeWidth="12"
      strokeLinecap="round"
    />
    <circle cx="56" cy="56" r="8" fill="#A5F3FC" />
  </svg>
);

export const RustSearchWordmark: React.FC<{ className?: string }> = ({
  className = "text-base",
}) => (
  <span className={`font-extrabold tracking-tight ${className}`}>
    <span className="text-[#172B4D] dark:text-slate-100">Rust</span>
    <span className="text-[#2563EB] dark:text-blue-400">Search</span>
  </span>
);

export const MoebyteBadge: React.FC<{ compact?: boolean }> = ({
  compact = false,
}) => (
  <div className="inline-flex items-center gap-2">
    <svg
      viewBox="0 0 128 128"
      fill="none"
      className={compact ? "h-5 w-5" : "h-9 w-9"}
      aria-label="Moebyte Brand Icon"
    >
      <rect x="4" y="4" width="120" height="120" rx="32" fill="#2563EB" />
      <path
        d="M64 72 L86 44 C90 39 98 42 98 49 V88"
        stroke="#A5F3FC"
        strokeWidth="18"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
      <path
        d="M30 88 V49 C30 42 38 39 42 44 L66 74"
        stroke="#FFFFFF"
        strokeWidth="18"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
    </svg>
    <span
      className={`font-extrabold tracking-tight ${compact ? "text-xs" : "text-lg"}`}
    >
      <span className="text-[#172B4D] dark:text-slate-100">Moe</span>
      <span className="text-[#2563EB] dark:text-blue-400">byte</span>
    </span>
  </div>
);
