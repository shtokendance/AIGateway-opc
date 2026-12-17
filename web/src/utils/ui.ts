/**
 * Shared reference-pastel (medspa) design tokens used across all admin pages and modals.
 */
export const PRO_CARD = 'pastel-card bg-white dark:bg-zinc-900 border-0 shadow-none';

export const PRO_TABLE_CLASSNAMES = {
  table: 'w-full',
  th: 'bg-[#f7f7f9] dark:bg-zinc-900/70 text-xs font-medium text-default-500 h-9 border-0 first:pl-4 last:pr-4 first:rounded-l-lg last:rounded-r-lg',
  td: 'py-3.5 border-b border-black/[0.05] dark:border-white/[0.06] group-last:border-b-0 first:pl-4 last:pr-4',
  tr: 'hover:bg-[#faf9fc] dark:hover:bg-zinc-900/40 transition-colors',
} as const;

export const PRO_MODAL_CLASSNAMES = {
  header: 'px-6 py-4 text-base font-semibold border-b border-black/[0.05] dark:border-white/[0.06]',
  body: 'px-6 py-5',
  footer: 'px-6 py-4 border-t border-black/[0.05] dark:border-white/[0.06]',
} as const;

export const PRO_BUTTON = {
  primary: 'h-9 px-4 rounded-full bg-[#18181b] text-white font-medium shadow-sm border-0',
  secondary:
    'h-9 px-4 rounded-full bg-[#f4f4f7] dark:bg-zinc-800 text-default-800 dark:text-zinc-100 font-medium border-0 shadow-none data-[hover=true]:bg-[#ececf1]',
  ghost: 'h-9 px-3 rounded-lg text-default-600 hover:text-foreground hover:bg-[#f4f4f7]',
  icon: 'h-8 w-8 min-w-8 rounded-full bg-[#f4f4f7] text-default-600 hover:bg-lavender-soft hover:text-lavender-ink dark:bg-zinc-800',
  iconDanger:
    'h-8 w-8 min-w-8 rounded-full bg-danger-50 text-danger hover:bg-danger-100 dark:bg-danger/15 dark:hover:bg-danger/25',
} as const;
