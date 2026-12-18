import type { ReactNode } from 'react';

export function SectionHeading({
  icon,
  tone = 'lavender',
  title,
  hint,
  badge,
  actions,
}: {
  icon: ReactNode;
  tone?: 'lavender' | 'lime' | 'peach';
  title: string;
  hint?: string;
  badge?: ReactNode;
  actions?: ReactNode;
}) {
  const toneClass =
    tone === 'lime'
      ? 'bg-lime text-lime-ink'
      : tone === 'peach'
        ? 'bg-peach text-peach-ink'
        : 'bg-lavender-soft text-lavender-ink';
  return (
    <div className="flex flex-wrap items-center justify-between gap-3 pb-1">
      <div className="flex items-start gap-2.5 min-w-0">
        <span className={`w-8 h-8 rounded-lg flex items-center justify-center shrink-0 ${toneClass}`}>
          {icon}
        </span>
        <div className="min-w-0">
          <div className="flex items-center gap-2 flex-wrap">
            <h4 className="text-sm font-semibold text-foreground">{title}</h4>
            {badge}
          </div>
          {hint && <p className="text-xs text-default-500 mt-0.5">{hint}</p>}
        </div>
      </div>
      {actions && <div className="flex items-center gap-2 flex-wrap">{actions}</div>}
    </div>
  );
}
