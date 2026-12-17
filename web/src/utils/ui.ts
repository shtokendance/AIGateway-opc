/**
 * Shared HeroUI Pro Dashboard design tokens (classes) used across all pages and modals.
 */
export const PRO_CARD = 'dashboard-card rounded-xl shadow-none';

export const PRO_TABLE_CLASSNAMES = {
  table: 'w-full',
  th: 'bg-transparent text-xs font-medium text-default-500 h-10 border-b border-divider first:pl-5 last:pr-4',
  td: 'py-3.5 border-b border-divider group-last:border-b-0 first:pl-5 last:pr-4',
  tr: 'hover:bg-default-50/60 dark:hover:bg-zinc-900/20 transition-colors',
} as const;

export const PRO_MODAL_CLASSNAMES = {
  header: 'border-b border-divider px-6 py-4 text-base font-semibold',
  body: 'px-6 py-5',
  footer: 'border-t border-divider px-6 py-4',
} as const;

export const PRO_BUTTON = {
  primary: 'h-9 px-4 rounded-full font-medium shadow-sm shadow-primary/20',
  secondary:
    'h-9 px-4 rounded-full bg-[#ebebeb] dark:bg-zinc-800 text-default-700 dark:text-zinc-200 font-medium border-0 shadow-none data-[hover=true]:bg-[#e2e2e2]',
  ghost: 'h-9 px-3 rounded-lg text-default-600 hover:text-foreground hover:bg-default-100',
  icon: 'h-8 w-8 min-w-8 rounded-full bg-default-100 text-default-600 hover:bg-default-200 dark:bg-zinc-800 dark:hover:bg-zinc-700',
  iconDanger:
    'h-8 w-8 min-w-8 rounded-full bg-danger-50 text-danger hover:bg-danger-100 dark:bg-danger/15 dark:hover:bg-danger/25',
} as const;
