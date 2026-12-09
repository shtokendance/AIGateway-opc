import React, { useEffect, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Link, useLocation, useNavigate } from 'react-router-dom';

import { ChangePasswordDialog } from '@/components/ChangePasswordDialog';
import LocalIcon from '@/components/LocalIcon';
import { getCurrentUser } from '@/services/api';
import { toast } from '@/utils/toast';

interface LayoutProps {
  children: React.ReactNode;
}

export function Layout({ children }: LayoutProps) {
  const location = useLocation();
  const navigate = useNavigate();
  const { i18n, t } = useTranslation();
  const [isDark, setIsDark] = React.useState(() => window.localStorage.getItem('theme') === 'dark');
  const [isChangePasswordOpen, setIsChangePasswordOpen] = React.useState(false);
  const [isMenuOpen, setIsMenuOpen] = useState(false);
  const [userInfo, setUserInfo] = useState<{ username: string; role: string } | null>(null);
  const footRef = useRef<HTMLDivElement>(null);

  React.useEffect(() => {
    document.documentElement.classList.toggle('dark', isDark);
  }, [isDark]);

  useEffect(() => {
    const handleClickOutside = (e: MouseEvent) => {
      if (footRef.current && !footRef.current.contains(e.target as Node)) {
        setIsMenuOpen(false);
      }
    };
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') setIsMenuOpen(false);
    };
    document.addEventListener('mousedown', handleClickOutside);
    document.addEventListener('keydown', handleKeyDown);
    return () => {
      document.removeEventListener('mousedown', handleClickOutside);
      document.removeEventListener('keydown', handleKeyDown);
    };
  }, []);

  useEffect(() => {
    const fetchUserInfo = async () => {
      try {
        const response = await getCurrentUser();
        setUserInfo(response.data);
      } catch (error) {
        toast.error(t('errors.fetch_user', { error: (error as Error).message }), {
          duration: 3000,
        });
      }
    };

    fetchUserInfo();
  }, [t]);

  const menuGroups = [
    {
      key: 'gateway-config',
      label: t('nav.groups.gateway_config', 'Gateway & Config'),
      items: [
        {
          key: 'gateway',
          label: t('nav.gateway'),
          icon: 'lucide:server',
          path: '/gateway',
        },
        {
          key: 'config-versions',
          label: t('nav.config_versions'),
          icon: 'lucide:history',
          path: '/config-versions',
        },
      ]
    },
    ...(userInfo?.role === 'admin' ? [{
      key: 'management',
      label: t('nav.groups.management', 'Management'),
      items: [
        {
          key: 'users',
          label: t('nav.users'),
          icon: 'lucide:users',
          path: '/users',
        },
        {
          key: 'tenants',
          label: t('nav.tenants'),
          icon: 'lucide:building',
          path: '/tenants',
        }
      ]
    }] : []),
  ];

  const handleLogout = () => {
    setIsMenuOpen(false);
    window.localStorage.removeItem('token');
    navigate('/login');
  };

  const toggleTheme = () => {
    const nextDark = !isDark;
    setIsDark(nextDark);
    document.documentElement.classList.toggle('dark', nextDark);
    window.localStorage.setItem('theme', nextDark ? 'dark' : 'light');
  };

  const toggleLanguage = () => {
    const nextLang = i18n.language?.startsWith('zh') ? 'en' : 'zh';
    i18n.changeLanguage(nextLang);
    window.localStorage.setItem('i18nextLng', nextLang);
  };

  const isRouteActive = (path: string) => {
    if (path === '/gateway') {
      return location.pathname === '/' || location.pathname.startsWith('/gateway');
    }
    return location.pathname.startsWith(path);
  };

  const displayName = userInfo?.username || 'User';
  const displayInitial = displayName.charAt(0).toUpperCase();

  const appTitle = window.RUNTIME_CONFIG?.title || 'OPC-AI-GATEWAY';
  const appLogo = isDark
    ? (window.RUNTIME_CONFIG?.logoDark || window.RUNTIME_CONFIG?.logo || '/logo-dark.png')
    : (window.RUNTIME_CONFIG?.logo || '/logo.png');

  return (
    <div className="shell">
      <aside className="sidebar">
        <div className="brand">
          <img src={appLogo} alt={appTitle} />
          <div>
            <div>{appTitle}</div>
            <small>tokendance</small>
          </div>
        </div>

        <nav className="nav" aria-label="Primary">
          {menuGroups.map((group) => (
            <React.Fragment key={group.key}>
              <div className="nav-section">{group.label}</div>
              {group.items.map((item) => {
                const active = isRouteActive(item.path);
                return (
                  <Link
                    key={item.path}
                    to={item.path}
                    aria-current={active ? 'page' : undefined}
                  >
                    <LocalIcon icon={item.icon} width={18} height={18} />
                    <span>{item.label}</span>
                  </Link>
                );
              })}
            </React.Fragment>
          ))}
        </nav>

        <div className="sidebar-foot" ref={footRef}>
          {isMenuOpen && (
            <div className="foot-popover" role="menu">
              <div className="popover-head">
                <strong>{displayName}</strong>
                <span className="chip accent" style={{ fontSize: '11px' }}>{userInfo?.role || 'user'}</span>
              </div>
              <button type="button" role="menuitem" onClick={toggleTheme}>
                <LocalIcon icon={isDark ? 'lucide:sun' : 'lucide:moon'} width={15} height={15} />
                <span style={{ flex: 1, textAlign: 'left' }}>{isDark ? t('common.light') : t('common.dark')}</span>
              </button>
              <button type="button" role="menuitem" onClick={toggleLanguage}>
                <LocalIcon icon="lucide:languages" width={15} height={15} />
                <span style={{ flex: 1, textAlign: 'left' }}>{i18n.language?.startsWith('zh') ? 'English' : '中文'}</span>
              </button>
              <button
                type="button"
                role="menuitem"
                onClick={() => {
                  setIsMenuOpen(false);
                  setIsChangePasswordOpen(true);
                }}
              >
                <LocalIcon icon="lucide:key" width={15} height={15} />
                <span>{t('auth.change_password')}</span>
              </button>
              <div className="menu-sep" />
              <button type="button" role="menuitem" className="danger" onClick={handleLogout}>
                <LocalIcon icon="lucide:log-out" width={15} height={15} />
                <span>{t('auth.logout')}</span>
              </button>
            </div>
          )}

          <button
            type="button"
            className="user-trigger"
            aria-haspopup="menu"
            aria-expanded={isMenuOpen}
            onClick={() => setIsMenuOpen((prev) => !prev)}
          >
            <span className="user-avatar">{displayInitial}</span>
            <span className="user-meta">
              <strong>{displayName}</strong>
              <small>{userInfo?.role || 'user'}</small>
            </span>
            <LocalIcon icon="lucide:chevrons-up-down" width={14} height={14} style={{ color: 'var(--muted)', flexShrink: 0 }} />
          </button>
        </div>
      </aside>

      <main id="main">
        {children}
      </main>

      <ChangePasswordDialog
        isOpen={isChangePasswordOpen}
        onOpenChange={() => setIsChangePasswordOpen(false)}
      />
    </div>
  );
}
