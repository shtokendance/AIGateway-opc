import {
  Avatar,
  Button,
  Chip,
  Dropdown,
  DropdownItem,
  DropdownMenu,
  DropdownSection,
  DropdownTrigger,
} from '@heroui/react';
import {
  ChevronsUpDown,
  KeyRound,
  Languages,
  LogOut,
  Moon,
  Sun,
} from 'lucide-react';
import React, { useEffect, useState } from 'react';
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
  const [userInfo, setUserInfo] = useState<{ username: string; role: string } | null>(null);

  React.useEffect(() => {
    document.documentElement.classList.toggle('dark', isDark);
  }, [isDark]);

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
      ],
    },
    ...(userInfo?.role === 'admin'
      ? [
          {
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
              },
            ],
          },
        ]
      : []),
  ];

  const handleLogout = () => {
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
    ? window.RUNTIME_CONFIG?.logoDark || window.RUNTIME_CONFIG?.logo || '/logo-dark.png'
    : window.RUNTIME_CONFIG?.logo || '/logo.png';

  const userMenuItems = (
      <DropdownMenu aria-label="User menu" variant="flat">
        <DropdownSection showDivider>
          <DropdownItem
            key="user-header"
            isReadOnly
            textValue={displayName}
            className="opacity-100 cursor-default"
          >
            <div className="flex items-center justify-between gap-2">
              <span className="text-sm font-semibold text-foreground">{displayName}</span>
              <Chip size="sm" variant="flat" className="h-5 text-[11px]">
                {userInfo?.role || 'user'}
              </Chip>
            </div>
          </DropdownItem>
        </DropdownSection>
        <DropdownSection showDivider>
          <DropdownItem
            key="theme"
            startContent={isDark ? <Sun className="w-4 h-4" /> : <Moon className="w-4 h-4" />}
            onPress={toggleTheme}
          >
            {isDark ? t('common.light') : t('common.dark')}
          </DropdownItem>
          <DropdownItem
            key="language"
            startContent={<Languages className="w-4 h-4" />}
            onPress={toggleLanguage}
          >
            {i18n.language?.startsWith('zh') ? 'English' : '中文'}
          </DropdownItem>
          <DropdownItem
            key="change-password"
            startContent={<KeyRound className="w-4 h-4" />}
            onPress={() => setIsChangePasswordOpen(true)}
          >
            {t('auth.change_password')}
          </DropdownItem>
        </DropdownSection>
        <DropdownSection>
          <DropdownItem
            key="logout"
            color="danger"
            className="text-danger"
            startContent={<LogOut className="w-4 h-4" />}
            onPress={handleLogout}
          >
            {t('auth.logout')}
          </DropdownItem>
        </DropdownSection>
      </DropdownMenu>
  );

  return (
    <div className="min-h-screen bg-canvas dark:bg-black p-2 md:p-3">
      <div className="app-shell flex flex-col md:flex-row min-h-[calc(100vh-24px)] p-2 gap-2 text-foreground">
      {/* Desktop Sidebar — reference floating white rounded panel */}
      <aside className="sidebar-panel hidden md:flex md:flex-col md:w-[248px] md:shrink-0 md:sticky md:top-3 md:h-[calc(100vh-40px)] p-4">
        <div className="flex items-center gap-2.5 px-1.5 pt-1 pb-4">
          <img src={appLogo} alt={appTitle} className="w-8 h-8 object-contain shrink-0" />
          <span className="text-[17px] font-medium tracking-tight text-foreground truncate">
            {appTitle}
          </span>
        </div>

        <Dropdown placement="bottom-start">
          <DropdownTrigger>
            <button
              type="button"
              className="w-full mb-5 flex items-center gap-2.5 rounded-2xl bg-[#f4f4f7] dark:bg-zinc-900 p-3 text-left cursor-pointer hover:bg-[#ececf1] dark:hover:bg-zinc-800 transition-colors"
              aria-label={t('common.settings')}
            >
              <div className="w-9 h-9 rounded-xl bg-lavender-soft text-lavender-ink flex items-center justify-center text-sm font-semibold shrink-0">
                {displayInitial}
              </div>
              <div className="min-w-0 flex-1 leading-tight">
                <div className="text-[13px] font-medium text-foreground truncate">{displayName}</div>
                <div className="text-xs text-default-500 truncate mt-0.5">
                  {userInfo?.role === 'admin' ? t('users.role_admin') : t('users.role_normal')}
                </div>
              </div>
              <ChevronsUpDown className="w-4 h-4 text-default-400 shrink-0" />
            </button>
          </DropdownTrigger>
          {userMenuItems}
        </Dropdown>

        <div className="px-2 pb-2 text-xs text-default-400">{t('nav.workspace')}</div>
        <nav className="flex-1 overflow-y-auto space-y-1 py-1" aria-label="Primary">
          {menuGroups.flatMap((group) => group.items).map((item) => {
            const active = isRouteActive(item.path);
            return (
              <Button
                key={item.path}
                as={Link}
                to={item.path}
                fullWidth
                radius="lg"
                variant={active ? 'flat' : 'light'}
                aria-current={active ? 'page' : undefined}
                startContent={<LocalIcon icon={item.icon} width={18} height={18} />}
                className={
                  active
                    ? 'justify-start font-medium text-sm h-10 px-3 bg-lavender-soft text-lavender-ink data-[hover=true]:bg-lavender'
                    : 'justify-start font-normal text-sm h-10 px-3 text-default-600 hover:text-foreground data-[hover=true]:bg-[#f4f4f7] dark:data-[hover=true]:bg-zinc-900'
                }
              >
                {item.label}
              </Button>
            );
          })}
        </nav>

      </aside>

      {/* Mobile Top Bar */}
      <header className="flex md:hidden sticky top-0 z-30 items-center gap-2 px-3 py-2 bg-[#fafafa]/95 dark:bg-black/95 border-b border-divider overflow-x-auto">
        <div className="flex items-center gap-2 shrink-0 pr-2 border-r border-divider">
          <img src={appLogo} alt={appTitle} className="w-7 h-7 object-contain" />
        </div>
        <nav className="flex items-center gap-1 flex-1 min-w-0 overflow-x-auto scrollbar-hide" aria-label="Primary Mobile">
          {menuGroups.flatMap((g) => g.items).map((item) => {
            const active = isRouteActive(item.path);
            return (
              <Button
                key={item.path}
                as={Link}
                to={item.path}
                size="sm"
                radius="lg"
                variant={active ? 'flat' : 'light'}
                startContent={<LocalIcon icon={item.icon} width={16} height={16} />}
                className={
                  active
                    ? 'shrink-0 bg-default-200/80 dark:bg-zinc-800 text-foreground font-semibold'
                    : 'shrink-0 text-default-500'
                }
              >
                {active ? item.label : null}
              </Button>
            );
          })}
        </nav>
        <div className="shrink-0">
          <Dropdown placement="bottom-end">
            <DropdownTrigger>
              <Button
                isIconOnly
                size="sm"
                radius="full"
                variant="light"
                aria-label={t('common.settings')}
              >
                <Avatar
                  size="sm"
                  name={displayInitial}
                  classNames={{ base: 'bg-zinc-900 text-white text-xs font-semibold' }}
                />
              </Button>
            </DropdownTrigger>
            {userMenuItems}
          </Dropdown>
        </div>
      </header>

      {/* Main Content */}
      <main id="main" className="flex-1 min-w-0 px-1 py-2 md:px-4 md:py-3">
        <div className="max-w-[1560px] mx-auto w-full">{children}</div>
      </main>

      <ChangePasswordDialog
        isOpen={isChangePasswordOpen}
        onOpenChange={() => setIsChangePasswordOpen(false)}
      />
      </div>
    </div>
  );
}
