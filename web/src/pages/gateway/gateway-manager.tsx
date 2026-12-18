import {
  Button,
  Card,
  CardBody,
  CardFooter,
  CardHeader,
  Chip,
  Divider,
  Dropdown,
  DropdownItem,
  DropdownMenu,
  DropdownTrigger,
  Input,
  Modal,
  ModalBody,
  ModalContent,
  ModalFooter,
  ModalHeader,
  Select,
  SelectItem,
  Spinner,
  Table,
  TableBody,
  TableCell,
  TableColumn,
  TableHeader,
  TableRow,
  Tooltip,
  useDisclosure,
} from '@heroui/react';
import copy from 'copy-to-clipboard';
import yaml from 'js-yaml';
import {
  Activity,
  ArrowUpDown,
  Brain,
  Building2,
  Check,
  ChevronLeft,
  ChevronRight,
  Copy,
  Crown,
  Download,
  History,
  LayoutGrid,
  Moon,
  MoreHorizontal,
  Pencil,
  Plus,
  RefreshCw,
  Search,
  Server,
  Sun,
  TableProperties,
  Terminal,
  Trash2,
  Upload,
} from 'lucide-react';
import { configureMonacoYaml } from 'monaco-yaml';
import React from 'react';
import { useTranslation } from 'react-i18next';
import { useNavigate } from 'react-router-dom';

import { ConfigEditor } from './components/ConfigEditor';
import OpenAPIImport from './components/OpenAPIImport';
import { applyBenlaiClaimHeadersOnSave } from './constants/benlaiClaims';
import { defaultConfig } from './constants/defaultConfig';

import {
  createMCPServer,
  deleteMCPServer,
  exportMCPServer,
  getMCPServers,
  getSystemStats,
  getTenant,
  type SystemStats,
  getUserAuthorizedTenants,
  syncMCPServers,
  updateMCPServer,
} from '@/services/api';
import type { Gateway, RouterConfig, ServerConfig, Tenant, ToolConfig, YAMLConfig } from '@/types/gateway';
import { normalizeLegacyConfig } from '@/utils/legacy-config';
import { FAST_MODAL_PROPS, getFastModalClassNames } from '@/utils/modal';
import { toast } from '@/utils/toast';
import { PRO_BUTTON, PRO_CARD, PRO_MODAL_CLASSNAMES, PRO_TABLE_CLASSNAMES } from '@/utils/ui';

declare global {
  interface Window {
    monaco: {
      languages: {
        yaml: {
          yamlDefaults: {
            setDiagnosticsOptions: (options: {
              enableSchemaRequest: boolean;
              schemas: Array<{ uri: string; fileMatch: string[] }>;
            }) => void;
          };
        };
      };
    };
  }
}

const RUNTIME_CONFIG = (window.RUNTIME_CONFIG || {}) as Record<string, unknown>;

const getGatewayBaseUrl = () => {
  let base = (RUNTIME_CONFIG.VITE_MCP_GATEWAY_BASE_URL as string) || '';
  base = base.replace(/\/+$/, '');
  if (base.startsWith('http')) {
    return base;
  }
  const origin = window.location.origin.replace(/\/+$/, '');
  if (base && !base.startsWith('/')) {
    base = '/' + base;
  }
  return `${origin}${base}`;
};

const getDirectGatewayBaseUrl = () => {
  const explicitBaseUrl = window.RUNTIME_CONFIG?.VITE_GATEWAY_SERVICE_BASE_URL as string;
  if (explicitBaseUrl) {
    return explicitBaseUrl.replace(/\/+$/, '');
  }

  let modifier = (window.RUNTIME_CONFIG?.VITE_DIRECT_MCP_GATEWAY_MODIFIER as string) || ':5235';
  const origin = window.location.origin.replace(/\/+$/, '');

  if (modifier.startsWith('http')) {
    return modifier.replace(/\/+$/, '');
  }

  if (!modifier.startsWith('/') && !modifier.startsWith(':')) {
    modifier = '/' + modifier;
  }

  const originWithoutPort = origin.replace(/:\d+$/, '');
  return `${originWithoutPort}${modifier}`.replace(/\/+$/, '');
};

export function GatewayManager() {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const { isOpen, onOpen, onOpenChange } = useDisclosure();
  const {
    isOpen: isCreateOpen,
    onOpen: onCreateOpen,
    onOpenChange: onCreateOpenChange,
  } = useDisclosure();
  const {
    isOpen: isImportOpen,
    onOpen: onImportOpen,
    onOpenChange: onImportOpenChange,
  } = useDisclosure();

  const [mcpservers, setMCPServers] = React.useState<Gateway[]>([]);
  const [currentMCPServer, setCurrentMCPServer] = React.useState<Gateway | null>(null);
  const [editorSessionId, setEditorSessionId] = React.useState(0);
  const [editConfig, setEditConfig] = React.useState('');
  const [newConfig, setNewConfig] = React.useState('');
  const [isLoading, setIsLoading] = React.useState(true);
  const [tenants, setTenants] = React.useState<Tenant[]>([]);
  const [selectedTenant, setSelectedTenant] = React.useState<string | undefined>(undefined);
  const [viewMode, setViewMode] = React.useState<string>(() => {
    return localStorage.getItem('gateway_view_mode') || 'table';
  });
  const [isDark, setIsDark] = React.useState(() => {
    return document.documentElement.classList.contains('dark');
  });
  const [isRoutingModalOpen, setIsRoutingModalOpen] = React.useState(false);
  const [isToolsModalOpen, setIsToolsModalOpen] = React.useState(false);
  const [currentModalServer, setCurrentModalServer] = React.useState<Gateway | null>(null);
  const [isDeleteModalOpen, setIsDeleteModalOpen] = React.useState(false);
  const [serverToDelete, setServerToDelete] = React.useState<Gateway | null>(null);
  const [copiedStates, setCopiedStates] = React.useState<{ [key: string]: boolean }>({});
  const [searchQuery, setSearchQuery] = React.useState('');
  const [sortBy, setSortBy] = React.useState<'name' | 'tools'>('name');
  const [sysStats, setSysStats] = React.useState<SystemStats | null>(null);
  const [statsHistory, setStatsHistory] = React.useState<Array<{ cpu: number; mem: number; net: number }>>([]);
  const [page, setPage] = React.useState(1);
  const PAGE_SIZE = 6;

  const toggleTheme = () => {
    const nextDark = !document.documentElement.classList.contains('dark');
    document.documentElement.classList.toggle('dark', nextDark);
    window.localStorage.setItem('theme', nextDark ? 'dark' : 'light');
  };


  React.useEffect(() => {
    const observer = new globalThis.MutationObserver((mutations) => {
      mutations.forEach((mutation) => {
        if (mutation.attributeName === 'class') {
          setIsDark(document.documentElement.classList.contains('dark'));
        }
      });
    });

    observer.observe(document.documentElement, {
      attributes: true,
      attributeFilter: ['class'],
    });

    return () => observer.disconnect();
  }, []);

  React.useEffect(() => {
    let active = true;
    const fetchStats = async () => {
      try {
        const data = await getSystemStats();
        if (active) {
          setSysStats(data);
          const mem = data.systemTotalMemoryBytes > 0
            ? (data.memoryBytes / data.systemTotalMemoryBytes) * 100
            : 0;
          const net = (data.rxBytesPerSec + data.txBytesPerSec) / 1024;
          setStatsHistory((prev) => [...prev.slice(-19), { cpu: data.cpuPercent, mem, net }]);
        }
      } catch {
        // Keep last known stats on transient poll errors.
      }
    };
    fetchStats();
    const timer = window.setInterval(fetchStats, 2000);
    return () => {
      active = false;
      window.clearInterval(timer);
    };
  }, []);

  React.useEffect(() => {
    const monaco = window.monaco;
    if (monaco) {
      configureMonacoYaml(monaco as unknown as Parameters<typeof configureMonacoYaml>[0], {
        enableSchemaRequest: true,
        schemas: [
          {
            uri: '',
            fileMatch: ['*.yml', '*.yaml'],
          },
        ],
      });
    }
  }, []);

  React.useEffect(() => {
    const fetchMCPServers = async () => {
      try {
        setIsLoading(true);
        const tenant = tenants.find((tn) => tn.name === selectedTenant);
        const tenantId = tenant?.id;
        const servers = await getMCPServers(tenantId);
        setMCPServers(servers);
      } catch {
        toast.error(t('errors.fetch_mcp_servers'));
      } finally {
        setIsLoading(false);
      }
    };

    fetchMCPServers();
  }, [t, selectedTenant, tenants]);

  React.useEffect(() => {
    const fetchAuthorizedTenants = async () => {
      try {
        const tenantsData = await getUserAuthorizedTenants();
        setTenants(tenantsData);
      } catch (error) {
        if (error && typeof error === 'object' && 'response' in error) {
          const axiosError = error as { response: { status: number } };
          if (axiosError.response.status === 401) {
            toast.error(t('errors.authentication_required'));
          } else {
            toast.error(t('errors.fetch_authorized_tenants'));
          }
        } else {
          toast.error(t('errors.fetch_authorized_tenants'));
        }
      }
    };

    fetchAuthorizedTenants();
  }, [t]);

  const handleEdit = (server: Gateway) => {
    const completeConfig = normalizeLegacyConfig({
      ...defaultConfig,
      ...server,
      mcpServers: server.mcpServers || [],
      tools: server.tools || [],
      servers: server.servers || [],
      routers: server.routers || [],
    });
    setCurrentMCPServer(completeConfig);
    setEditConfig(yaml.dump(completeConfig));
    setEditorSessionId((prev) => prev + 1);
    onOpen();
  };

  const handleOpenCreate = () => {
    setNewConfig('');
    setEditorSessionId((prev) => prev + 1);
    onCreateOpen();
  };

  const validateRouterPrefixes = async (config: string): Promise<boolean> => {
    try {
      const parsedConfig = yaml.load(config) as {
        tenant: string;
        routers: Array<{ prefix: string }>;
      };

      if (!parsedConfig.tenant || !parsedConfig.routers) {
        return true;
      }

      const tenant = await getTenant(parsedConfig.tenant);
      if (!tenant) {
        return true;
      }

      let tenantPrefix = tenant.prefix;
      if (!tenantPrefix.startsWith('/')) {
        tenantPrefix = '/' + tenantPrefix;
      }
      tenantPrefix = tenantPrefix.endsWith('/') ? tenantPrefix.slice(0, -1) : tenantPrefix;

      for (const router of parsedConfig.routers) {
        let routerPrefix = router.prefix;
        if (!routerPrefix.startsWith('/')) {
          routerPrefix = '/' + routerPrefix;
        }
        routerPrefix = routerPrefix.endsWith('/') ? routerPrefix.slice(0, -1) : routerPrefix;
        if (!routerPrefix.startsWith(tenantPrefix + '/')) {
          toast.error(t('errors.router_prefix_error'), { duration: 3000 });
          return false;
        }

        const remainingPath = routerPrefix.slice(tenantPrefix.length + 1);
        if (!remainingPath) {
          toast.error(t('errors.router_prefix_error'), { duration: 3000 });
          return false;
        }
      }

      return true;
    } catch {
      toast.error(t('errors.validate_router_prefix_failed'), { duration: 3000 });
      return false;
    }
  };

  const handleSave = async () => {
    try {
      const parsedConfig = normalizeLegacyConfig(yaml.load(editConfig) as YAMLConfig);

      if (parsedConfig.name && typeof parsedConfig.name === 'string' && parsedConfig.name.length > 50) {
        toast.error(t('gateway.name_length_error'));
        return;
      }

      const fieldsToCheck = ['mcpServers', 'tools', 'servers', 'routers'];
      fieldsToCheck.forEach((field) => {
        if (parsedConfig[field] === null) {
          delete parsedConfig[field];
        }
      });

      applyBenlaiClaimHeadersOnSave(
        parsedConfig as unknown as Parameters<typeof applyBenlaiClaimHeadersOnSave>[0],
      );

      const cleanedConfig = yaml.dump(parsedConfig);

      const isValidPrefix = await validateRouterPrefixes(cleanedConfig);
      if (!isValidPrefix) {
        return;
      }

      if (currentMCPServer) {
        await updateMCPServer(cleanedConfig);
        const tenant = tenants.find((tn) => tn.name === selectedTenant);
        const tenantId = tenant?.id;
        const servers = await getMCPServers(tenantId);
        setMCPServers(servers);
        toast.success(t('gateway.edit_success'));
      }
      onOpenChange();
    } catch {
      toast.error(t('gateway.edit_failed'));
    }
  };

  const handleDelete = async (server: Gateway) => {
    setServerToDelete(server);
    setIsDeleteModalOpen(true);
  };

  const confirmDelete = async () => {
    if (!serverToDelete) return;

    try {
      await deleteMCPServer(serverToDelete.tenant, serverToDelete.name);
      const tenant = tenants.find((tn) => tn.name === selectedTenant);
      const tenantId = tenant?.id;
      const servers = await getMCPServers(tenantId);
      setMCPServers(servers);
      toast.success(t('gateway.delete_success'));
    } catch {
      toast.error(t('gateway.delete_failed'));
    } finally {
      setIsDeleteModalOpen(false);
      setServerToDelete(null);
    }
  };

  const handleExport = async (server: Gateway) => {
    try {
      toast.success(t('gateway.exporting'));
      await exportMCPServer(server);
      toast.success(t('gateway.export_success'));
    } catch {
      toast.error(t('gateway.export_failed'));
    }
  };

  const handleSync = async () => {
    try {
      setIsLoading(true);
      await syncMCPServers();
      const tenant = tenants.find((tn) => tn.name === selectedTenant);
      const tenantId = tenant?.id;
      const servers = await getMCPServers(tenantId);
      setMCPServers(servers);
      toast.success(t('gateway.sync_success'));
    } catch {
      toast.error(t('gateway.sync_failed'));
    } finally {
      setIsLoading(false);
    }
  };

  const handleCopyToClipboard = (text: string) => {
    try {
      const success = copy(text);
      if (success) {
        toast.success(t('common.copied', { text }));
      } else {
        toast.error(t('common.copy_failed'));
      }
    } catch {
      toast.error(t('common.copy_failed'));
    }
  };

  const handleCreate = async () => {
    try {
      const parsedConfig = normalizeLegacyConfig(yaml.load(newConfig) as YAMLConfig);

      if (parsedConfig.name && typeof parsedConfig.name === 'string' && parsedConfig.name.length > 50) {
        toast.error(t('gateway.name_length_error'));
        return;
      }

      const fieldsToCheck = ['mcpServers', 'tools', 'servers', 'routers'];
      fieldsToCheck.forEach((field) => {
        if (parsedConfig[field] === null) {
          delete parsedConfig[field];
        }
      });

      applyBenlaiClaimHeadersOnSave(
        parsedConfig as unknown as Parameters<typeof applyBenlaiClaimHeadersOnSave>[0],
      );

      const cleanedConfig = yaml.dump(parsedConfig);

      const isValidPrefix = await validateRouterPrefixes(cleanedConfig);
      if (!isValidPrefix) {
        return;
      }

      await createMCPServer(cleanedConfig);
      const tenant = tenants.find((tn) => tn.name === selectedTenant);
      const tenantId = tenant?.id;
      const servers = await getMCPServers(tenantId);
      setMCPServers(servers);
      onCreateOpenChange();
      setNewConfig('');
      toast.success(t('gateway.add_success'));
    } catch {
      toast.error(t('gateway.add_failed'));
    }
  };

  const handleImportSuccess = async () => {
    try {
      const tenant = tenants.find((tn) => tn.name === selectedTenant);
      const tenantId = tenant?.id;
      const servers = await getMCPServers(tenantId);
      setMCPServers(servers);
      onImportOpenChange();
      toast.success(t('gateway.import_success'));
    } catch {
      toast.error(t('gateway.import_failed'));
    }
  };

  const editorOptions = {
    minimap: { enabled: false },
    fontSize: 14,
    lineNumbers: 'on',
    roundedSelection: false,
    scrollBeyondLastLine: false,
    readOnly: false,
    automaticLayout: true,
    ...(isDark
      ? {
          'editor.background': '#111827',
          'editor.foreground': '#F1F5F9',
          'editor.lineHighlightBackground': '#1E293B',
          'editor.selectionBackground': '#4F9CF940',
          'editor.inactiveSelectionBackground': '#4F9CF920',
          'editor.lineHighlightBorder': '#334155',
          'editorCursor.foreground': '#4F9CF9',
          'editorWhitespace.foreground': '#475569',
        }
      : {
          'editor.background': '#F8FAFC',
          'editor.foreground': '#0F172A',
          'editor.lineHighlightBackground': '#F1F5F9',
          'editor.selectionBackground': '#256ABF30',
          'editor.inactiveSelectionBackground': '#256ABF18',
          'editor.lineHighlightBorder': '#E2E8F0',
          'editorCursor.foreground': '#256ABF',
          'editorWhitespace.foreground': '#CBD5E1',
        }),
  };

  const handleCopyWithIcon = (text: string, key: string) => {
    handleCopyToClipboard(text);
    setCopiedStates((prev) => ({ ...prev, [key]: true }));
    window.setTimeout(() => {
      setCopiedStates((prev) => ({ ...prev, [key]: false }));
    }, 1000);
  };

  const filteredServers = React.useMemo(() => {
    const q = searchQuery.trim().toLowerCase();
    const base = !q
      ? [...(mcpservers || [])]
      : (mcpservers || []).filter((s) => {
          const nameMatch = s.name?.toLowerCase().includes(q);
          const descMatch = s.servers?.some((sc) => sc.description?.toLowerCase().includes(q));
          const mcpMatch = s.mcpServers?.some(
            (ms) =>
              ms.name?.toLowerCase().includes(q) ||
              ms.description?.toLowerCase().includes(q) ||
              ms.allowedTools?.some((toolName) => toolName.toLowerCase().includes(q)),
          );
          const routerMatch = s.routers?.some(
            (r) => r.prefix?.toLowerCase().includes(q) || r.server?.toLowerCase().includes(q),
          );
          const toolMatch = s.tools?.some((tl) => (tl as ToolConfig).name?.toLowerCase().includes(q));
          return nameMatch || descMatch || mcpMatch || routerMatch || toolMatch;
        });
    return base.sort((a, b) => {
      if (sortBy === 'tools') {
        return (b.tools?.length || 0) - (a.tools?.length || 0);
      }
      return (a.name || '').localeCompare(b.name || '');
    });
  }, [mcpservers, searchQuery, sortBy]);

  const totalServers = (mcpservers || []).length;
  const totalRouters = (mcpservers || []).reduce((acc, s) => acc + (s.routers?.length || 0), 0);
  const totalTools = (mcpservers || []).reduce((acc, s) => {
    const restTotal = (s.servers || []).length > 0 ? s.tools?.length || 0 : 0;
    const mcpWhitelistTotal = (s.mcpServers || []).reduce(
      (sum, ms) => sum + (ms.allowedTools?.length || 0),
      0,
    );
    const mcpTotal = (s.mcpServers || []).length > 0
      ? Math.max(s.tools?.length || 0, mcpWhitelistTotal)
      : 0;
    return acc + restTotal + mcpTotal;
  }, 0);

  const totalEnabledTools = (mcpservers || []).reduce((acc, s) => {
    const restTotal = s.tools?.length || 0;
    const restEnabled = (s.servers || []).reduce(
      (sum, sc) => sum + Math.min(sc.allowedTools?.length || 0, restTotal || sc.allowedTools?.length || 0),
      0,
    );
    const mcpEnabled = (s.mcpServers || []).reduce(
      (sum, ms) => sum + (ms.allowedTools?.length || 0),
      0,
    );
    return acc + restEnabled + mcpEnabled;
  }, 0);
  const httpCount = (mcpservers || []).filter((s) => (s.servers || []).length > 0).length;
  const mcpCount = Math.max(0, totalServers - httpCount);
  const enablementPct = totalTools > 0 ? Math.round((totalEnabledTools / totalTools) * 100) : 0;
  const topRoutePrefixes = (mcpservers || [])
    .flatMap((s) => (s.routers || []).map((r) => r.prefix))
    .slice(0, 3);
  const totalPages = Math.max(1, Math.ceil(filteredServers.length / PAGE_SIZE));
  const safePage = Math.min(page, totalPages);
  const pagedServers = filteredServers.slice((safePage - 1) * PAGE_SIZE, safePage * PAGE_SIZE);
  const isModalBusy = isOpen || isCreateOpen || isImportOpen;

  const tenantFilterItems = React.useMemo(
    () => [
      { key: '__all__', label: t('gateway.all_tenants') },
      ...tenants.map((tenant) => ({
        key: tenant.name,
        label: `${tenant.name} (${tenant.prefix})`,
      })),
    ],
    [t, tenants],
  );

  const renderEndpointCopyRow = (protocol: string, url: string, copyKey: string) => (
    <div className="flex items-center gap-3 rounded-xl bg-[#f7f7f9] dark:bg-zinc-900 px-3 py-2.5">
      <span className="inline-flex items-center justify-center min-w-[116px] h-6 px-2.5 rounded-full bg-lavender-soft text-lavender-ink text-xs font-medium shrink-0">
        {protocol}
      </span>
      <code className="flex-1 min-w-0 text-xs text-foreground break-all font-mono">{url}</code>
      <Tooltip content={t('common.copy')}>
        <Button
          isIconOnly
          size="sm"
          radius="full"
          variant="flat"
          className="h-8 w-8 min-w-8 bg-white dark:bg-zinc-800 border border-black/[0.05] text-default-600"
          onPress={() => handleCopyWithIcon(url, copyKey)}
          aria-label={`${t('common.copy')} ${protocol}`}
        >
          {copiedStates[copyKey] ? (
            <Check className="w-3.5 h-3.5 text-lime-ink" />
          ) : (
            <Copy className="w-3.5 h-3.5" />
          )}
        </Button>
      </Tooltip>
    </div>
  );

  return (
    <div className="flex flex-col gap-5">
      {/* Row 1: Page Header (reference medspa title + circular utility button) */}
      <div className="flex items-center justify-between gap-3 px-1">
        <div>
          <h1 className="text-[26px] leading-8 font-medium tracking-tight text-foreground">{t('gateway.title')}</h1>
          <div className="flex items-center gap-3 mt-1 text-[13px] text-default-500">
            <span>{totalServers} {t('gateway.services_count')}</span>
            <span>{totalTools} {t('gateway.tools')}</span>
            <span>{totalRouters} {t('gateway.routes')}</span>
          </div>
        </div>
        <Tooltip content={isDark ? t('common.light') : t('common.dark')}>
          <Button
            isIconOnly
            size="sm"
            radius="full"
            variant="flat"
            className="w-10 h-10 bg-white dark:bg-zinc-900 border border-black/[0.06] dark:border-white/10 text-default-700 shadow-sm"
            onPress={toggleTheme}
            aria-label={t('common.switch_theme')}
          >
            {isDark ? <Sun className="w-4 h-4" /> : <Moon className="w-4 h-4" />}
          </Button>
        </Tooltip>
      </div>

      {/* Pastel Metric Cards — reference 4-column composition backed by real gateway data */}
      <div className="grid grid-cols-1 sm:grid-cols-2 xl:grid-cols-4 gap-4">
        {/* Card 1: Lime real-time process CPU & memory card */}
        <Card shadow="none" className="pastel-card bg-lime border-0">
          <CardBody className="p-5 flex flex-col justify-between gap-3 min-h-[196px]">
            <div className="flex items-center justify-between gap-2">
              <div className="flex items-center gap-1.5 text-sm font-medium text-lime-ink">
                <Activity className="w-4 h-4" />
                <span>{t('gateway.runtime_status')}</span>
              </div>
              <span className="inline-flex items-center gap-1.5 text-xs font-medium px-2.5 py-1 rounded-full bg-white text-lime-ink shadow-sm">
                <span className={`w-1.5 h-1.5 rounded-full ${sysStats ? 'bg-lime-ink' : 'bg-default-400'}`} />
                {t('gateway.realtime')}
              </span>
            </div>
            <div className="flex items-baseline gap-1.5">
              <span className="text-[38px] leading-none font-normal tracking-tight text-[#18181b] tabular-nums">
                {sysStats ? sysStats.memoryMb.toFixed(0) : '--'}
              </span>
              <span className="text-sm text-lime-ink/80">MB {t('gateway.memory_usage')}</span>
            </div>
            <div className="mt-auto space-y-1.5">
              <div className="space-y-0.5">
                <div className="flex items-center justify-between text-xs font-medium text-[#18181b]">
                  <span>{t('gateway.cpu_usage')}</span>
                  <span className="tabular-nums">{sysStats ? `${sysStats.cpuPercent.toFixed(1)}%` : '--'}</span>
                </div>
                <Sparkline points={statsHistory.map((p) => p.cpu)} stroke="#7c5cfc" fill="#8b6ff0" minCeiling={5} />
              </div>
              <div className="space-y-0.5">
                <div className="flex items-center justify-between text-xs font-medium text-[#18181b]">
                  <span>{t('gateway.memory_usage')}</span>
                  <span className="tabular-nums">
                    {sysStats && sysStats.systemTotalMemoryBytes > 0
                      ? `${((sysStats.memoryBytes / sysStats.systemTotalMemoryBytes) * 100).toFixed(1)}%`
                      : '--'}
                  </span>
                </div>
                <Sparkline points={statsHistory.map((p) => p.mem)} stroke="#3f5a12" fill="#65a30d" minCeiling={1} />
              </div>
              <div className="space-y-0.5">
                <div className="flex items-center justify-between text-xs font-medium text-[#18181b]">
                  <span>{t('gateway.network_io')}</span>
                  <span className="flex items-center gap-2 tabular-nums text-[11px]">
                    <span className="text-lavender-ink">↓ {sysStats ? formatRate(sysStats.rxBytesPerSec) : '--'}/s</span>
                    <span className="text-lime-ink">↑ {sysStats ? formatRate(sysStats.txBytesPerSec) : '--'}/s</span>
                  </span>
                </div>
                <Sparkline points={statsHistory.map((p) => p.net)} stroke="#6d4ae0" fill="#8b6ff0" minCeiling={10} />
              </div>
            </div>
          </CardBody>
        </Card>

        {/* Card 2: White tenants card */}
        <Card shadow="none" className="pastel-card bg-white border-0">
          <CardBody className="p-5 flex flex-col justify-between gap-3 min-h-[196px]">
            <div className="flex items-center justify-between gap-2">
              <div className="flex items-center gap-2">
                <span className="w-7 h-7 rounded-full bg-[#f4f4f7] flex items-center justify-center text-default-600">
                  <Building2 className="w-3.5 h-3.5" />
                </span>
                <span className="text-sm font-medium text-foreground">{t('gateway.tenants_card')}</span>
              </div>
              <Button isIconOnly size="sm" variant="light" radius="full" className="h-7 w-7 min-w-7 text-default-400" onPress={() => navigate('/tenants')} aria-label={t('nav.tenants')}>
                <MoreHorizontal className="w-4 h-4" />
              </Button>
            </div>
            <div className="flex items-baseline gap-1.5">
              <span className="text-[36px] leading-none font-normal tracking-tight text-foreground tabular-nums">{tenants.length}</span>
              <span className="text-sm text-default-500">/ {t('nav.tenants')}</span>
            </div>
            <div className="flex flex-col gap-1.5 text-xs text-default-600">
              {tenants.slice(0, 2).map((tn) => (
                <div key={tn.id} className="flex items-center gap-1.5 truncate">
                  <Check className="w-3.5 h-3.5 text-lavender-ink shrink-0" />
                  <span className="truncate">{tn.name} ({tn.prefix})</span>
                </div>
              ))}
              {tenants.length === 0 && <span className="text-default-400">—</span>}
            </div>
            <div className="mt-auto space-y-1.5">
              <div className="flex items-center justify-between text-xs font-medium text-foreground tabular-nums">
                <span>{filteredServers.length} / {totalServers} {t('gateway.services_count')}</span>
                <span>{totalServers > 0 ? Math.round((filteredServers.length / totalServers) * 100) : 0}%</span>
              </div>
              <div className="h-1.5 rounded-full bg-[#efedf5] overflow-hidden">
                <div className="h-full rounded-full bg-lavender-strong" style={{ width: `${totalServers > 0 ? (filteredServers.length / totalServers) * 100 : 0}%` }} />
              </div>
            </div>
          </CardBody>
        </Card>

        {/* Card 3: Lavender routes card */}
        <Card shadow="none" className="pastel-card bg-lavender border-0">
          <CardBody className="p-5 flex flex-col justify-between gap-3 min-h-[196px]">
            <div className="flex items-center justify-between gap-2">
              <div className="flex items-center gap-2">
                <span className="w-7 h-7 rounded-full bg-white/70 flex items-center justify-center text-lavender-ink">
                  <Crown className="w-3.5 h-3.5" />
                </span>
                <span className="text-sm font-medium text-lavender-ink">{t('gateway.routing_config')}</span>
              </div>
              <span className="text-[11px] font-medium px-2.5 py-1 rounded-full bg-[#18181b] text-white">HTTP / MCP</span>
            </div>
            <div className="flex items-baseline gap-1.5">
              <span className="text-[36px] leading-none font-normal tracking-tight text-[#18181b] tabular-nums">{totalRouters}</span>
              <span className="text-sm text-lavender-ink/70">/ {t('gateway.routes')}</span>
            </div>
            <div className="flex flex-col gap-1.5 text-xs text-lavender-ink">
              {topRoutePrefixes.map((prefix) => (
                <div key={prefix} className="flex items-center gap-1.5 truncate">
                  <Check className="w-3.5 h-3.5 shrink-0" />
                  <span className="font-mono truncate">{prefix}</span>
                </div>
              ))}
              {topRoutePrefixes.length === 0 && <span className="opacity-60">—</span>}
            </div>
            <div className="mt-auto space-y-1.5">
              <div className="flex items-center justify-between text-xs font-medium text-[#18181b] tabular-nums">
                <span>{httpCount} HTTP REST · {mcpCount} MCP</span>
                <span>{totalServers > 0 ? Math.round((httpCount / totalServers) * 100) : 0}%</span>
              </div>
              <div className="h-1.5 rounded-full bg-white/55 overflow-hidden">
                <div className="h-full rounded-full bg-[#18181b]" style={{ width: `${totalServers > 0 ? (httpCount / totalServers) * 100 : 0}%` }} />
              </div>
            </div>
          </CardBody>
        </Card>

        {/* Card 4: Soft peach enablement card */}
        <Card shadow="none" className="pastel-card bg-[#fbe6dc] border-0 text-peach-ink">
          <CardBody className="p-5 flex flex-col justify-between gap-3 min-h-[196px]">
            <div className="flex items-center justify-between gap-2">
              <div className="flex items-center gap-2">
                <span className="w-7 h-7 rounded-full bg-white/75 flex items-center justify-center text-peach-ink">
                  <Crown className="w-3.5 h-3.5" />
                </span>
                <span className="text-sm font-medium text-peach-ink">{t('gateway.enablement_rate')}</span>
              </div>
              <Button isIconOnly size="sm" variant="light" radius="full" className="h-7 w-7 min-w-7 text-peach-ink/70 hover:text-peach-ink hover:bg-white/60" onPress={() => navigate('/config-versions')} aria-label={t('mcp.configVersions.title')}>
                <MoreHorizontal className="w-4 h-4" />
              </Button>
            </div>
            <div className="flex items-baseline gap-1.5">
              <span className="text-[36px] leading-none font-normal tracking-tight text-[#5c2a16] tabular-nums">{enablementPct}%</span>
              <span className="text-sm text-peach-ink/70 tabular-nums">{totalEnabledTools} / {totalTools}</span>
            </div>
            <div className="flex flex-col gap-1.5 text-xs text-peach-ink">
              <div className="flex items-center gap-1.5">
                <Check className="w-3.5 h-3.5 text-peach-ink shrink-0" />
                <span>{totalEnabledTools} {t('gateway.enabled_tools_count')}</span>
              </div>
              <div className="flex items-center gap-1.5">
                <Check className="w-3.5 h-3.5 text-peach-ink shrink-0" />
                <span>{Math.max(0, totalTools - totalEnabledTools)} {t('gateway.unused_tools')}</span>
              </div>
            </div>
            <div className="mt-auto space-y-1.5">
              <div className="flex items-center justify-between text-xs font-medium text-[#5c2a16] tabular-nums">
                <span>{t('gateway.tools')}</span>
                <span>{enablementPct}%</span>
              </div>
              <div className="h-1.5 rounded-full bg-white/70 overflow-hidden">
                <div className="h-full rounded-full bg-[#d97757]" style={{ width: `${enablementPct}%` }} />
              </div>
            </div>
          </CardBody>
        </Card>
      </div>


      {/* Main services table card */}
      <Card shadow="none" className={`${PRO_CARD} w-full border-0`}>
        <CardHeader className="flex flex-wrap items-center justify-between gap-3 px-5 pt-5 pb-2">
          <div className="flex items-baseline gap-2 shrink-0">
            <h2 className="text-lg font-medium tracking-tight text-foreground">
              {t('gateway.services_list')}
            </h2>
            <span className="text-sm text-default-400 tabular-nums">
              {filteredServers.length}
            </span>
            <Tooltip content={t('gateway.sync')}>
              <Button
                isIconOnly
                size="sm"
                radius="full"
                variant="light"
                className="w-8 h-8 min-w-8 ml-1 text-default-500 hover:text-foreground hover:bg-[#f4f4f7]"
                onPress={handleSync}
                isDisabled={isLoading || isModalBusy}
                aria-label={t('gateway.sync')}
              >
                <RefreshCw className={`w-4 h-4 ${isLoading ? 'animate-spin' : ''}`} />
              </Button>
            </Tooltip>
          </div>

          <div className="flex flex-wrap items-center gap-2">
            <Button
              size="sm"
              radius="full"
              className="h-9 px-4 bg-[#18181b] text-white font-medium shadow-sm"
              startContent={<Plus className="w-4 h-4" />}
              onPress={handleOpenCreate}
              isDisabled={isModalBusy}
            >
              {t('gateway.add')}
            </Button>
            <Button
              size="sm"
              radius="full"
              variant="flat"
              className="h-9 px-4 bg-[#f4f4f7] dark:bg-zinc-800 text-default-800 dark:text-zinc-100 font-medium border-0"
              startContent={<Upload className="w-4 h-4" />}
              onPress={onImportOpen}
              isDisabled={isModalBusy}
            >
              {t('gateway.import_openapi')}
            </Button>
          </div>
        </CardHeader>

        <div className="flex flex-wrap items-center justify-between gap-2 px-5 pb-3">
          <div className="flex flex-wrap items-center gap-2">
          <Select
            aria-label={t('gateway.select_tenant')}
            variant="flat"
            radius="full"
            size="sm"
            className="w-36"
            startContent={<Building2 className="w-3.5 h-3.5 text-default-500 shrink-0" />}
            disallowEmptySelection
            items={tenantFilterItems}
            selectedKeys={[selectedTenant || '__all__']}
            classNames={{
              trigger: 'h-9 min-h-9 bg-[#f4f4f7] dark:bg-zinc-900 border-0 shadow-none data-[hover=true]:bg-default-200',
              value: 'text-[13px] font-medium',
            }}
            onSelectionChange={(keys) => {
              const first = Array.from(keys)[0];
              if (first !== undefined) {
                setSelectedTenant(first === '__all__' ? undefined : String(first));
                setPage(1);
              }
            }}
          >
            {(item) => <SelectItem key={item.key}>{item.label}</SelectItem>}
          </Select>
          <Dropdown placement="bottom-end">
            <DropdownTrigger>
              <Button
                size="sm"
                radius="full"
                variant="flat"
                className="h-9 px-3.5 bg-[#f4f4f7] dark:bg-zinc-900 text-default-700 font-medium border-0"
                startContent={<ArrowUpDown className="w-3.5 h-3.5" />}
              >
                {t('common.sort')}
              </Button>
            </DropdownTrigger>
            <DropdownMenu
              aria-label={t('common.sort')}
              selectedKeys={[sortBy]}
              selectionMode="single"
              onSelectionChange={(keys) => setSortBy(String(Array.from(keys)[0]) as 'name' | 'tools')}
            >
              <DropdownItem key="name">{t('common.sort_by_name')}</DropdownItem>
              <DropdownItem key="tools">{t('common.sort_by_tools')}</DropdownItem>
            </DropdownMenu>
          </Dropdown>
          <Input
            id="gateway-search-input"
            aria-label={t('common.search')}
            variant="bordered"
            radius="full"
            size="sm"
            isClearable
            className="w-48 sm:w-64"
            placeholder={t('gateway.search_placeholder')}
            value={searchQuery}
            onValueChange={(v) => { setSearchQuery(v); setPage(1); }}
            onClear={() => { setSearchQuery(''); setPage(1); }}
            classNames={{
              inputWrapper: 'h-9 min-h-9 bg-white dark:bg-zinc-900 border-[#8e8e96] shadow-none data-[hover=true]:bg-[#ececf1] group-data-[focus=true]:border-lavender-strong',
              input: 'text-[13px]',
            }}
            startContent={<Search className="w-4 h-4 text-default-400" />}
          />
          </div>
          <div className="flex items-center gap-1" role="group" aria-label={t('gateway.view_mode')}>
            <Tooltip content={t('gateway.table_view')}>
              <Button
                isIconOnly
                size="sm"
                radius="full"
                variant="flat"
                className={`w-9 h-9 ${viewMode === 'table' ? 'bg-[#18181b] text-white' : 'bg-[#f4f4f7] dark:bg-zinc-900 text-default-600'}`}
                onPress={() => { setViewMode('table'); localStorage.setItem('gateway_view_mode', 'table'); }}
                aria-label={t('gateway.table_view')}
                aria-pressed={viewMode === 'table'}
              >
                <TableProperties className="w-4 h-4" />
              </Button>
            </Tooltip>
            <Tooltip content={t('gateway.card_view')}>
              <Button
                isIconOnly
                size="sm"
                radius="full"
                variant="flat"
                className={`w-9 h-9 ${viewMode === 'card' ? 'bg-[#18181b] text-white' : 'bg-[#f4f4f7] dark:bg-zinc-900 text-default-600'}`}
                onPress={() => { setViewMode('card'); localStorage.setItem('gateway_view_mode', 'card'); }}
                aria-label={t('gateway.card_view')}
                aria-pressed={viewMode === 'card'}
              >
                <LayoutGrid className="w-4 h-4" />
              </Button>
            </Tooltip>
          </div>
        </div>

        <CardBody className="p-0">
          {/* Content */}
          <div className={isModalBusy ? 'pointer-events-none opacity-50' : ''}>
            {isLoading ? (
              <div className="flex items-center justify-center py-16">
                <Spinner label={t('common.loading')} color="primary" />
              </div>
            ) : filteredServers.length === 0 ? (
              <div className="flex flex-col items-center justify-center gap-3 py-16 px-4 text-center">
                <div className="w-10 h-10 rounded-xl bg-default-100 flex items-center justify-center text-default-400">
                  <Server className="w-5 h-5" />
                </div>
                <p className="text-sm text-default-500">
                  {t('gateway.empty_servers')}
                </p>
                <div className="flex items-center gap-2 mt-1">
                  <Button
                    size="sm"
                    color="primary"
                    radius="lg"
                    startContent={<Plus className="w-4 h-4" />}
                    onPress={handleOpenCreate}
                  >
                    {t('gateway.add')}
                  </Button>
                  <Button
                    size="sm"
                    variant="flat"
                    radius="lg"
                    className="border border-divider"
                    startContent={<Upload className="w-4 h-4" />}
                    onPress={onImportOpen}
                  >
                    {t('gateway.import_openapi')}
                  </Button>
                </div>
              </div>
            ) : viewMode === 'card' ? (
              <div className="p-4 grid grid-cols-1 lg:grid-cols-2 xl:grid-cols-3 gap-3.5 bg-default-50/40 dark:bg-transparent">
                {filteredServers.map((server) => {
                  const sc = server.servers?.[0] as ServerConfig | undefined;
                  const ms0 = server.mcpServers?.[0];
                  const hasRestServer = (server.servers || []).length > 0;
                  const displayVersion = sc?.version || ms0?.version;
                  const displayDescription = sc?.description || ms0?.description;
                  const enabledTools = sc?.allowedTools ?? [];
                  const allTools = (server.tools || []) as ToolConfig[];
                  const mcpAllowedTools = (server.mcpServers || []).flatMap((m) => m.allowedTools || []);
                  const mcpHasWhitelist = (server.mcpServers || []).some(
                    (m) => m.allowedTools !== undefined,
                  );
                  const mcpOverrideCount = (server.mcpServers || []).reduce(
                    (acc, m) => acc + Object.keys(m.toolOverrides || {}).length,
                    0,
                  );
                  const previewTools = (hasRestServer ? enabledTools : mcpAllowedTools).slice(0, 5);
                  const extraToolsCount = Math.max(
                    0,
                    (hasRestServer ? enabledTools : mcpAllowedTools).length - previewTools.length,
                  );

                  return (
                    <Card
                      key={`${server.tenant}-${server.name}`}
                      shadow="none"
                      className="rounded-xl border border-divider bg-content1 hover:border-default-300 dark:hover:border-zinc-600 hover:shadow-sm transition-all flex flex-col"
                    >
                      <CardHeader className="flex items-start justify-between gap-2 px-5 pt-4 pb-2">
                        <div className="flex items-start gap-3 min-w-0 flex-1">
                          <div className={`w-9 h-9 rounded-xl border border-black/[0.04] flex items-center justify-center shrink-0 ${hasRestServer ? 'bg-lime text-lime-ink' : 'bg-lavender-soft text-lavender-ink'}`}>
                            {hasRestServer ? <Server className="w-4 h-4" /> : <Terminal className="w-4 h-4" />}
                          </div>
                          <div className="min-w-0 flex-1">
                            <div className="flex items-center gap-1.5 min-w-0">
                              <h3 className="text-sm font-semibold text-foreground truncate">
                                {server.name}
                              </h3>
                              <Chip
                                size="sm"
                                variant="flat"
                                className="h-5 min-w-0 px-1.5 text-[10px] font-medium bg-default-100 text-default-600 shrink-0"
                              >
                                {hasRestServer ? 'HTTP' : 'MCP'}
                              </Chip>
                            </div>
                            <div className="text-xs text-default-400 font-mono truncate mt-0.5">
                              {server.tenant || 'default'}
                              {displayVersion ? ` · ${displayVersion}` : ''}
                            </div>
                          </div>
                        </div>

                        <div className="flex items-center gap-1 shrink-0 -mr-1">
                          <Tooltip content={t('capabilities.view_capabilities')}>
                            <Button
                              isIconOnly
                              size="sm"
                              radius="full"
                              variant="flat"
                              className="h-7 w-7 min-w-7 bg-[#f4f4f7] text-default-600 hover:bg-lavender-soft hover:text-lavender-ink"
                              onPress={() =>
                                navigate(
                                  `/gateway/capabilities/${encodeURIComponent(server.tenant || 'default')}/${encodeURIComponent(server.name)}`,
                                )
                              }
                              aria-label={t('capabilities.view_capabilities')}
                              isDisabled={isModalBusy}
                            >
                              <Brain className="w-3.5 h-3.5" />
                            </Button>
                          </Tooltip>
                          <Tooltip content={t('gateway.edit')}>
                            <Button
                              isIconOnly
                              size="sm"
                              radius="full"
                              variant="flat"
                              className="h-7 w-7 min-w-7 bg-[#f4f4f7] text-default-600 hover:bg-lavender-soft hover:text-lavender-ink"
                              onPress={() => handleEdit(server)}
                              aria-label={t('gateway.edit')}
                              isDisabled={isModalBusy}
                            >
                              <Pencil className="w-3.5 h-3.5" />
                            </Button>
                          </Tooltip>
                          <Tooltip content={t('gateway.export')}>
                            <Button
                              isIconOnly
                              size="sm"
                              radius="full"
                              variant="flat"
                              className="h-7 w-7 min-w-7 bg-[#f4f4f7] text-default-600 hover:bg-lavender-soft hover:text-lavender-ink"
                              onPress={() => handleExport(server)}
                              aria-label={t('gateway.export')}
                              isDisabled={isModalBusy}
                            >
                              <Download className="w-3.5 h-3.5" />
                            </Button>
                          </Tooltip>
                          <Tooltip content={t('gateway.delete')} color="danger">
                            <Button
                              isIconOnly
                              size="sm"
                              radius="full"
                              variant="flat"
                              className="h-7 w-7 min-w-7 bg-danger-50 text-danger hover:bg-danger-100 dark:bg-danger/15"
                              onPress={() => handleDelete(server)}
                              aria-label={t('gateway.delete')}
                              isDisabled={isModalBusy}
                            >
                              <Trash2 className="w-3.5 h-3.5" />
                            </Button>
                          </Tooltip>
                        </div>
                      </CardHeader>

                      <CardBody className="px-5 py-2.5 space-y-3 flex-1">
                        <p className="text-xs text-default-500 line-clamp-1 leading-relaxed">
                          {displayDescription || t('gateway.no_description')}
                        </p>

                        {server.routers && server.routers.length > 0 && (
                          <button
                            type="button"
                            className="w-full flex items-center justify-between gap-2 px-2.5 py-1.5 rounded-lg border border-divider bg-default-50/80 dark:bg-zinc-900/60 hover:bg-default-100/80 text-left transition-colors"
                            onClick={() => {
                              setCurrentModalServer(server);
                              setIsRoutingModalOpen(true);
                            }}
                          >
                            <span className="font-mono text-xs font-medium text-foreground truncate">
                              {server.routers[0].prefix}
                            </span>
                            <span className="flex items-center gap-1 shrink-0 text-[11px] text-default-400">
                              <span>→</span>
                              <span className="font-mono truncate max-w-[110px]">
                                {server.routers[0].server}
                              </span>
                              {server.routers.length > 1 && (
                                <span className="tabular-nums">+{server.routers.length - 1}</span>
                              )}
                            </span>
                          </button>
                        )}

                        {server.mcpServers && server.mcpServers.length > 0 && (
                          <div className="flex items-center gap-1.5 min-w-0 text-[11px] text-default-500">
                            <span className="font-medium text-foreground truncate">
                              {server.mcpServers[0].name}
                            </span>
                            <Chip size="sm" variant="flat" className="h-4.5 min-w-0 px-1.5 text-[10px] shrink-0">
                              {server.mcpServers[0].type}
                            </Chip>
                            <span className="font-mono truncate">
                              {server.mcpServers[0].type === 'stdio'
                                ? server.mcpServers[0].command || ''
                                : server.mcpServers[0].url || ''}
                            </span>
                          </div>
                        )}

                        <div className="space-y-1.5">
                          <div className="flex items-center justify-between text-xs">
                            <div className="flex items-center gap-1.5">
                              <span className="text-[11px] font-medium text-default-500">
                                {t('gateway.tools')}
                              </span>
                              <span className="text-[11px] font-medium px-1.5 py-0.5 rounded-md bg-lime text-lime-ink tabular-nums">
                                {hasRestServer
                                  ? `${enabledTools.length} / ${allTools.length}`
                                  : mcpHasWhitelist
                                    ? `${mcpAllowedTools.length}`
                                    : t('gateway.expose_all_tools')}
                              </span>
                            </div>
                            <Button
                              size="sm"
                              variant="flat"
                              radius="full"
                              className="h-6 min-w-0 px-2.5 text-[11px] font-medium bg-lavender-soft text-lavender-ink hover:bg-lavender"
                              endContent={<ChevronRight className="w-3 h-3" />}
                              onPress={() => {
                                setCurrentModalServer(server);
                                setIsToolsModalOpen(true);
                              }}
                            >
                              {t('common.details')}
                            </Button>
                          </div>

                          {previewTools.length > 0 ? (
                            <div className="flex flex-wrap gap-1">
                              {previewTools.map((tool: string) => (
                                <button
                                  key={tool}
                                  type="button"
                                  className="h-5 px-1.5 rounded-md bg-default-100 text-default-600 dark:bg-zinc-800 dark:text-zinc-300 font-mono text-[11px] hover:bg-default-200 dark:hover:bg-zinc-700 transition-colors"
                                  onClick={() => handleCopyToClipboard(tool)}
                                >
                                  {tool}
                                </button>
                              ))}
                              {extraToolsCount > 0 && (
                                <button
                                  type="button"
                                  className="h-5 px-1.5 rounded-md bg-lavender-soft text-lavender-ink font-mono text-[11px] font-medium tabular-nums hover:bg-lavender transition-colors"
                                  onClick={() => {
                                    setCurrentModalServer(server);
                                    setIsToolsModalOpen(true);
                                  }}
                                >
                                  +{extraToolsCount}
                                </button>
                              )}
                            </div>
                          ) : !hasRestServer && mcpOverrideCount > 0 ? (
                            <span className="text-[11px] text-default-500">
                              {mcpOverrideCount} {t('gateway.tool_overridden')}
                            </span>
                          ) : null}
                        </div>
                      </CardBody>

                      <CardFooter className="px-4 py-2 border-t border-divider flex items-center justify-between gap-2">
                        <Button
                          size="sm"
                          variant="light"
                          className="h-7 px-1.5 text-[11px] text-default-500 hover:text-foreground"
                          startContent={<History className="w-3 h-3" />}
                          onPress={() =>
                            navigate(`/config-versions?name=${encodeURIComponent(server.name)}`)
                          }
                        >
                          {t('mcp.configVersions.title')}
                        </Button>
                        <Button
                          size="sm"
                          variant="light"
                          className="h-7 px-1.5 text-[11px] font-medium text-foreground hover:bg-default-100"
                          endContent={<ChevronRight className="w-3 h-3 text-default-400" />}
                          onPress={() => {
                            setCurrentModalServer(server);
                            setIsRoutingModalOpen(true);
                          }}
                        >
                          {t('gateway.routing')} ({server.routers?.length || 0})
                        </Button>
                      </CardFooter>
                    </Card>
                  );
                })}
              </div>
            ) : (
              <Table
                removeWrapper
                aria-label={t('gateway.table_view')}
                shadow="none"
                classNames={{
                  ...PRO_TABLE_CLASSNAMES,
                  table: 'table-fixed w-full',
                  td: `${PRO_TABLE_CLASSNAMES.td} py-4 overflow-hidden`,
                }}
              >
                <TableHeader>
                  <TableColumn width="30%">{t('gateway.name')}</TableColumn>
                  <TableColumn width="13%" className="hidden lg:table-cell">{t('common.type')}</TableColumn>
                  <TableColumn width="23%" className="px-2">{t('gateway.routing')}</TableColumn>
                  <TableColumn width="24%" className="px-2">{t('gateway.tool_enablement')}</TableColumn>
                  <TableColumn width={164} align="end" className="pl-1 whitespace-nowrap">{t('common.actions')}</TableColumn>
                </TableHeader>
                <TableBody>
                  {pagedServers.map((server) => {
                    const tableVersion =
                      server.servers?.[0]?.version || server.mcpServers?.[0]?.version;
                    const tableDescription =
                      server.servers?.[0]?.description || server.mcpServers?.[0]?.description;
                    const hasRestServer = (server.servers || []).length > 0;
                    const totalAllowedTools = (server.servers || []).reduce(
                      (sum, s) => sum + (s.allowedTools?.length || 0),
                      0,
                    );
                    const totalTools = server.tools?.length || 0;
                    const mcpAllowedCount = (server.mcpServers || []).reduce(
                      (sum, m) => sum + (m.allowedTools?.length || 0),
                      0,
                    );
                    const mcpHasWhitelist = (server.mcpServers || []).some(
                      (m) => m.allowedTools !== undefined,
                    );

                    return (
                      <TableRow key={`${server.tenant}-${server.name}`}>
                        <TableCell className="whitespace-nowrap">
                          <div className="flex items-center gap-3 min-w-0">
                            <div className={`w-9 h-9 rounded-xl border border-black/[0.04] flex items-center justify-center shrink-0 ${hasRestServer ? 'bg-lime text-lime-ink' : 'bg-lavender-soft text-lavender-ink'}`}>
                              {hasRestServer ? <Server className="w-4 h-4" /> : <Terminal className="w-4 h-4" />}
                            </div>
                            <div className="flex flex-col gap-0.5 min-w-0">
                              <span className="text-sm font-medium text-foreground truncate" title={server.name}>
                                {server.name}
                              </span>
                              <span className="text-xs text-default-500 truncate" title={tableDescription || ''}>
                                {tableDescription || `${server.tenant || 'default'} ${tableVersion || ''}`}
                              </span>
                            </div>
                          </div>
                        </TableCell>
                        <TableCell className="hidden lg:table-cell whitespace-nowrap">
                          <span className={`inline-flex items-center h-6 px-2.5 rounded-full text-xs font-medium ${hasRestServer ? 'bg-lavender-soft text-lavender-ink' : 'bg-[#18181b] text-white'}`}>
                            {hasRestServer ? 'HTTP REST' : 'MCP Proxy'}
                          </span>
                        </TableCell>
                        <TableCell className="px-2">
                          <button
                            type="button"
                            className="group flex items-center gap-2 max-w-full text-left"
                            onClick={() => {
                              setCurrentModalServer(server);
                              setIsRoutingModalOpen(true);
                            }}
                          >
                            <span className="inline-flex items-center h-7 px-2.5 rounded-lg bg-[#f7f7f9] dark:bg-zinc-900 font-mono text-xs text-foreground group-hover:bg-lavender-soft group-hover:text-lavender-ink transition-colors truncate max-w-[160px]">
                              {server.routers?.[0]?.prefix || '—'}
                              {(server.routers?.length || 0) > 1 ? ` +${(server.routers?.length || 0) - 1}` : ''}
                            </span>
                            {server.routers?.[0]?.server && (
                              <span className="hidden xl:inline truncate text-xs text-default-400">
                                {server.routers[0].server}
                              </span>
                            )}
                          </button>
                        </TableCell>
                        <TableCell className="px-2">
                          <button
                            type="button"
                            className="group flex items-center gap-3 text-left w-full"
                            onClick={() => {
                              setCurrentModalServer(server);
                              setIsToolsModalOpen(true);
                            }}
                          >
                            {(() => {
                              const enabled = hasRestServer ? totalAllowedTools : mcpHasWhitelist ? mcpAllowedCount : totalTools;
                              const total = hasRestServer ? totalTools : totalTools || enabled;
                              const pct = total > 0 ? Math.round((enabled / total) * 100) : 100;
                              const barColor = pct >= 80 ? 'bg-lime-strong' : pct >= 50 ? 'bg-lavender-strong' : 'bg-danger';
                              return (
                                <>
                                  <span className="h-1.5 flex-1 max-w-[110px] min-w-[48px] rounded-full bg-[#efedf5] dark:bg-zinc-800 overflow-hidden">
                                    <span className={`block h-full rounded-full ${barColor}`} style={{ width: `${pct}%` }} />
                                  </span>
                                  <span className="text-xs tabular-nums text-default-600 group-hover:text-foreground whitespace-nowrap">
                                    {enabled}/{total}
                                  </span>
                                  <span className="hidden sm:inline text-xs tabular-nums text-default-400 w-9 text-right">
                                    {pct}%
                                  </span>
                                </>
                              );
                            })()}
                          </button>
                        </TableCell>
                        <TableCell>
                          <div className="flex items-center justify-end gap-1.5">
                            <Tooltip content={t('capabilities.view_capabilities')}>
                              <Button
                                isIconOnly
                                size="sm"
                                radius="full"
                                variant="flat"
                                className="h-8 w-8 min-w-8 bg-default-100 text-default-600 hover:bg-default-200 dark:bg-zinc-800"
                                onPress={() =>
                                  navigate(
                                    `/gateway/capabilities/${encodeURIComponent(server.tenant || 'default')}/${encodeURIComponent(server.name)}`,
                                  )
                                }
                                aria-label={t('capabilities.view_capabilities')}
                              >
                                <Brain className="w-3.5 h-3.5" />
                              </Button>
                            </Tooltip>
                            <Tooltip content={t('gateway.edit')}>
                              <Button
                                isIconOnly
                                size="sm"
                                radius="full"
                                variant="flat"
                                className="h-8 w-8 min-w-8 bg-default-100 text-default-600 hover:bg-default-200 dark:bg-zinc-800"
                                onPress={() => handleEdit(server)}
                                aria-label={t('gateway.edit')}
                              >
                                <Pencil className="w-3.5 h-3.5" />
                              </Button>
                            </Tooltip>
                            <Tooltip content={t('gateway.delete')} color="danger">
                              <Button
                                isIconOnly
                                size="sm"
                                radius="full"
                                variant="flat"
                                className="h-8 w-8 min-w-8 bg-danger-50 text-danger hover:bg-danger-100 dark:bg-danger/15 dark:hover:bg-danger/25"
                                onPress={() => handleDelete(server)}
                                aria-label={t('gateway.delete')}
                              >
                                <Trash2 className="w-3.5 h-3.5" />
                              </Button>
                            </Tooltip>
                            <Dropdown placement="bottom-end">
                              <DropdownTrigger>
                                <Button
                                  isIconOnly
                                  size="sm"
                                  radius="full"
                                  variant="flat"
                                  className="h-8 w-8 min-w-8 bg-default-100 text-default-600 hover:bg-default-200 dark:bg-zinc-800"
                                  aria-label={t('common.more')}
                                >
                                  <MoreHorizontal className="w-3.5 h-3.5" />
                                </Button>
                              </DropdownTrigger>
                              <DropdownMenu aria-label={t('common.more')}>
                                <DropdownItem
                                  key="history"
                                  startContent={<History className="w-4 h-4" />}
                                  onPress={() =>
                                    navigate(
                                      `/config-versions?name=${encodeURIComponent(server.name)}`,
                                    )
                                  }
                                >
                                  {t('mcp.configVersions.title')}
                                </DropdownItem>
                                <DropdownItem
                                  key="export"
                                  startContent={<Download className="w-4 h-4" />}
                                  onPress={() => handleExport(server)}
                                >
                                  {t('gateway.export')}
                                </DropdownItem>
                              </DropdownMenu>
                            </Dropdown>
                          </div>
                        </TableCell>
                      </TableRow>
                    );
                  })}
                </TableBody>
              </Table>
            )}
          </div>
        </CardBody>
        {!isLoading && filteredServers.length > 0 && (
          <CardFooter className="px-5 py-3.5 border-t border-black/[0.05] flex flex-wrap items-center justify-between gap-3">
            <span className="text-xs text-default-500 tabular-nums">
              {t('gateway.showing_services', {
                from: (safePage - 1) * PAGE_SIZE + 1,
                to: Math.min(safePage * PAGE_SIZE, filteredServers.length),
                total: filteredServers.length,
              })}
            </span>
            <div className="flex items-center gap-1">
              <Button
                isIconOnly
                size="sm"
                radius="full"
                variant="light"
                className="h-8 w-8 min-w-8 text-default-500"
                isDisabled={safePage <= 1}
                onPress={() => setPage((p) => Math.max(1, p - 1))}
                aria-label={t('common.previous')}
              >
                <ChevronLeft className="w-4 h-4" />
              </Button>
              {Array.from({ length: totalPages }, (_, i) => i + 1).slice(0, 5).map((p) => (
                <Button
                  key={p}
                  isIconOnly
                  size="sm"
                  radius="full"
                  variant="light"
                  className={`h-8 w-8 min-w-8 text-xs tabular-nums ${p === safePage ? 'bg-[#18181b] text-white' : 'text-default-600'}`}
                  onPress={() => setPage(p)}
                  aria-current={p === safePage ? 'page' : undefined}
                >
                  {p}
                </Button>
              ))}
              <Button
                isIconOnly
                size="sm"
                radius="full"
                variant="light"
                className="h-8 w-8 min-w-8 text-default-500"
                isDisabled={safePage >= totalPages}
                onPress={() => setPage((p) => Math.min(totalPages, p + 1))}
                aria-label={t('common.next')}
              >
                <ChevronRight className="w-4 h-4" />
              </Button>
            </div>
          </CardFooter>
        )}
      </Card>

      {/* Edit Config Modal */}
      <Modal
        isOpen={isOpen}
        onOpenChange={onOpenChange}
        size="5xl"
        scrollBehavior="inside"
        isDismissable={false}
        {...FAST_MODAL_PROPS}
        classNames={getFastModalClassNames({ base: 'max-h-[92vh]' })}
      >
        <ModalContent>
          {(onClose) => (
            <>
              <ModalHeader className={`${PRO_MODAL_CLASSNAMES.header}`}>{t('gateway.edit_config')}</ModalHeader>
              <ModalBody className={`${PRO_MODAL_CLASSNAMES.body}`}>
                <ConfigEditor
                  key={`edit-${editorSessionId}`}
                  config={editConfig}
                  onChange={(value) => setEditConfig(value)}
                  isDark={isDark}
                  editorOptions={editorOptions}
                  isEditing={true}
                />
              </ModalBody>
              <ModalFooter className={PRO_MODAL_CLASSNAMES.footer}>
                <Button variant="flat" radius="full" className={PRO_BUTTON.secondary} onPress={onClose}>
                  {t('common.cancel')}
                </Button>
                <Button color="primary" radius="full" className={PRO_BUTTON.primary} onPress={handleSave}>
                  {t('common.save')}
                </Button>
              </ModalFooter>
            </>
          )}
        </ModalContent>
      </Modal>

      {/* Create Config Modal */}
      <Modal
        isOpen={isCreateOpen}
        onOpenChange={onCreateOpenChange}
        size="5xl"
        scrollBehavior="inside"
        isDismissable={false}
        {...FAST_MODAL_PROPS}
        classNames={getFastModalClassNames({ base: 'max-h-[92vh]' })}
      >
        <ModalContent>
          {(onClose) => (
            <>
              <ModalHeader className={`${PRO_MODAL_CLASSNAMES.header}`}>{t('gateway.add_config')}</ModalHeader>
              <ModalBody className={`${PRO_MODAL_CLASSNAMES.body}`}>
                <ConfigEditor
                  key={`create-${editorSessionId}`}
                  config={newConfig}
                  onChange={(value) => setNewConfig(value)}
                  isDark={isDark}
                  editorOptions={editorOptions}
                  isEditing={false}
                />
              </ModalBody>
              <ModalFooter className={PRO_MODAL_CLASSNAMES.footer}>
                <Button variant="flat" radius="full" className={PRO_BUTTON.secondary} onPress={onClose}>
                  {t('common.cancel')}
                </Button>
                <Button color="primary" radius="full" className={PRO_BUTTON.primary} onPress={handleCreate}>
                  {t('gateway.add')}
                </Button>
              </ModalFooter>
            </>
          )}
        </ModalContent>
      </Modal>

      {/* Import OpenAPI Modal */}
      <Modal
        isOpen={isImportOpen}
        onOpenChange={onImportOpenChange}
        size="4xl"
        scrollBehavior="inside"
        {...FAST_MODAL_PROPS}
      >
        <ModalContent>
          {() => (
            <>
              <ModalHeader className={`${PRO_MODAL_CLASSNAMES.header} flex flex-col gap-0.5`}>
                <span>{t('gateway.import_openapi')}</span>
                <span className="text-xs font-normal text-default-500">
                  {t(
                    'gateway.import_openapi_description',
                    'Import OpenAPI specification to create MCP server configuration',
                  )}
                </span>
              </ModalHeader>
              <ModalBody className={`${PRO_MODAL_CLASSNAMES.body}`}>
                <OpenAPIImport
                  onSuccess={handleImportSuccess}
                  onCancel={() => onImportOpenChange()}
                  selectedTenant={selectedTenant}
                />
              </ModalBody>
            </>
          )}
        </ModalContent>
      </Modal>

      {/* Routing & Endpoints Modal */}
      <Modal
        isOpen={isRoutingModalOpen && Boolean(currentModalServer)}
        onOpenChange={(open) => {
          if (!open) setIsRoutingModalOpen(false);
        }}
        size="3xl"
        scrollBehavior="inside"
        {...FAST_MODAL_PROPS}
      >
        <ModalContent>
          {() => (
            <>
              <ModalHeader className={`${PRO_MODAL_CLASSNAMES.header}`}>
                {currentModalServer?.name} — {t('gateway.routing_config')}
              </ModalHeader>
              <ModalBody className={`${PRO_MODAL_CLASSNAMES.body} space-y-4`}>
                {(currentModalServer?.routers || []).map((router: RouterConfig, idx: number) => (
                  <Card
                    key={`${currentModalServer?.tenant}-${currentModalServer?.name}-modal-router-${router.prefix}-${idx}`}
                    shadow="none"
                    className="rounded-2xl border border-lavender/70 bg-lavender-soft/35 dark:bg-zinc-900"
                  >
                    <CardHeader className="flex items-center gap-2 px-4 pt-4 pb-2">
                      <span className="inline-flex items-center h-7 px-3 rounded-full bg-white dark:bg-zinc-800 text-foreground font-mono text-xs font-medium shadow-sm">
                        {router.prefix}
                      </span>
                      <ChevronRight className="w-3.5 h-3.5 text-lavender-ink" />
                      <Button
                        size="sm"
                        variant="flat"
                        radius="full"
                        className="h-7 min-w-0 px-3 text-xs bg-white/80 dark:bg-zinc-800 text-lavender-ink font-mono"
                        onPress={() => handleCopyToClipboard(router.server)}
                      >
                        {router.server}
                      </Button>
                    </CardHeader>
                    <CardBody className="px-4 pb-4 pt-1 space-y-2.5">
                      <div className="text-xs font-medium text-default-600">AllInOne / Nginx</div>
                      {renderEndpointCopyRow(
                        'SSE',
                        `${getGatewayBaseUrl()}${router.prefix}/sse`,
                        `nginx-sse-${currentModalServer?.name}-${idx}`,
                      )}
                      {renderEndpointCopyRow(
                        'Streamable HTTP',
                        `${getGatewayBaseUrl()}${router.prefix}/mcp`,
                        `nginx-mcp-${currentModalServer?.name}-${idx}`,
                      )}

                      <div className="text-xs font-semibold text-default-600 pt-1">
                        {t('gateway.direct_to_mcp_gateway')}
                      </div>
                      {renderEndpointCopyRow(
                        'SSE',
                        `${getDirectGatewayBaseUrl()}${router.prefix}/sse`,
                        `direct-sse-${currentModalServer?.name}-${idx}`,
                      )}
                      {renderEndpointCopyRow(
                        'Streamable HTTP',
                        `${getDirectGatewayBaseUrl()}${router.prefix}/mcp`,
                        `direct-mcp-${currentModalServer?.name}-${idx}`,
                      )}
                    </CardBody>
                  </Card>
                ))}

                {currentModalServer?.mcpServers && currentModalServer.mcpServers.length > 0 && (
                  <Card shadow="none" className="rounded-2xl border border-black/[0.05] bg-[#f7f7f9] dark:bg-zinc-900">
                    <CardHeader className="pb-2">
                      <h3 className="text-sm font-semibold">{t('gateway.backend_config')}</h3>
                    </CardHeader>
                    <CardBody className="pt-1 space-y-3">
                      {currentModalServer.mcpServers.map((mcpServer, idx) => (
                        <div
                          key={`${currentModalServer.tenant}-${currentModalServer.name}-modal-${mcpServer.name}-${idx}`}
                          className="space-y-1.5"
                        >
                          <div className="flex items-center gap-2">
                            <span className="text-sm font-semibold">{mcpServer.name}</span>
                            <Chip size="sm" variant="flat">
                              {mcpServer.type}
                            </Chip>
                          </div>
                          {mcpServer.type === 'stdio' && (
                            <div className="rounded-medium border border-divider bg-content2/60 px-3 py-2 font-mono text-xs break-all">
                              {mcpServer.command} {mcpServer.args?.join(' ')}
                            </div>
                          )}
                          {(mcpServer.type === 'sse' || mcpServer.type === 'streamable-http') &&
                            mcpServer.url && (
                              <div className="rounded-medium border border-divider bg-content2/60 px-3 py-2 font-mono text-xs break-all">
                                {mcpServer.url}
                              </div>
                            )}
                        </div>
                      ))}
                    </CardBody>
                  </Card>
                )}
              </ModalBody>
              <ModalFooter className={PRO_MODAL_CLASSNAMES.footer}>
                <Button color="primary" radius="full" className={PRO_BUTTON.primary} onPress={() => setIsRoutingModalOpen(false)}>
                  {t('common.close')}
                </Button>
              </ModalFooter>
            </>
          )}
        </ModalContent>
      </Modal>

      {/* Tools Overview Modal */}
      <Modal
        isOpen={isToolsModalOpen && Boolean(currentModalServer)}
        onOpenChange={(open) => {
          if (!open) setIsToolsModalOpen(false);
        }}
        size="3xl"
        scrollBehavior="inside"
        {...FAST_MODAL_PROPS}
      >
        <ModalContent>
          {() => (
            <>
              <ModalHeader className={`${PRO_MODAL_CLASSNAMES.header}`}>
                {currentModalServer?.name} — {t('gateway.tools')}
              </ModalHeader>
              <ModalBody className={`${PRO_MODAL_CLASSNAMES.body} space-y-4`}>
                {currentModalServer?.servers && currentModalServer.servers.length > 0 && (
                  <>
                    <div className="space-y-2">
                      <div className="flex items-center gap-2 text-sm font-medium text-foreground">
                        {t('gateway.enabled_tools')}
                        <span className="inline-flex items-center h-5 px-2 rounded-full bg-lime text-lime-ink text-xs font-medium tabular-nums">
                          {(currentModalServer.servers[0].allowedTools ?? []).length}
                        </span>
                      </div>
                      <div className="flex flex-wrap gap-1.5">
                        {(currentModalServer.servers[0].allowedTools ?? []).map((tool: string) => (
                          <Button
                            key={tool}
                            size="sm"
                            variant="flat"
                            radius="full"
                            className="h-6 min-w-0 px-2.5 font-mono text-xs bg-lavender-soft text-lavender-ink"
                            onPress={() => handleCopyToClipboard(tool)}
                          >
                            {tool}
                          </Button>
                        ))}
                      </div>
                    </div>

                    <Divider />

                    <div className="space-y-2">
                      <div className="flex items-center gap-2 text-sm font-medium text-foreground">
                        {t('gateway.all_tools')}
                        <span className="inline-flex items-center h-5 px-2 rounded-full bg-[#f4f4f7] text-default-600 text-xs font-medium tabular-nums">
                          {(currentModalServer.tools || []).length}
                        </span>
                      </div>
                      <div className="flex flex-wrap gap-1.5">
                        {(currentModalServer.tools || []).map((tool) => {
                          const toolConfig = tool as ToolConfig;
                          return (
                            <Button
                              key={toolConfig.name}
                              size="sm"
                              variant="flat"
                              radius="full"
                              className="h-6 min-w-0 px-2.5 font-mono text-xs bg-[#f4f4f7] dark:bg-zinc-800 text-default-700 dark:text-zinc-200"
                              onPress={() => handleCopyToClipboard(toolConfig.name)}
                            >
                              {toolConfig.name}
                            </Button>
                          );
                        })}
                      </div>
                    </div>
                  </>
                )}

                {currentModalServer?.mcpServers && currentModalServer.mcpServers.length > 0 && (
                  <div className="space-y-3">
                    {currentModalServer.mcpServers.map((ms, idx) => {
                      const overrideEntries = Object.entries(ms.toolOverrides || {});
                      return (
                        <Card
                          key={`${ms.name}-${idx}`}
                          shadow="none"
                          className="rounded-2xl border border-black/[0.05] bg-[#f7f7f9] dark:bg-zinc-900"
                        >
                          <CardHeader className="flex items-center gap-2 pb-2">
                            <strong className="text-sm font-semibold">{ms.name}</strong>
                            <Chip size="sm" variant="flat">
                              {ms.type}
                            </Chip>
                            <Chip size="sm" variant="flat" color="primary">
                              {ms.allowedTools !== undefined
                                ? `${t('gateway.whitelist_only', '仅允许白名单')} (${ms.allowedTools.length})`
                                : t('gateway.expose_all_tools', '全部上游工具')}
                            </Chip>
                          </CardHeader>
                          <CardBody className="pt-1 space-y-3">
                            {ms.allowedTools !== undefined && (
                              <div className="space-y-1.5">
                                <div className="text-xs font-semibold text-default-600">
                                  {t('gateway.allowed_tools')} ({ms.allowedTools.length})
                                </div>
                                {ms.allowedTools.length > 0 ? (
                                  <div className="flex flex-wrap gap-1.5">
                                    {ms.allowedTools.map((toolName) => (
                                      <Button
                                        key={toolName}
                                        size="sm"
                                        variant="flat"
                                        radius="full"
                                        className="h-6 min-w-0 px-2.5 font-mono text-xs bg-lavender-soft text-lavender-ink"
                                        onPress={() => handleCopyToClipboard(toolName)}
                                      >
                                        {toolName}
                                      </Button>
                                    ))}
                                  </div>
                                ) : (
                                  <span className="text-xs text-default-400">—</span>
                                )}
                              </div>
                            )}

                            {overrideEntries.length > 0 && (
                              <div className="space-y-1.5">
                                <div className="text-xs font-semibold text-default-600">
                                  {t('gateway.tool_overridden', '已覆盖')} ({overrideEntries.length})
                                </div>
                                <div className="flex flex-wrap gap-1.5">
                                  {overrideEntries.map(([toolName, ov]) => {
                                    const parts = [
                                      ov.description ? 'description' : null,
                                      ov.inputSchema ? 'inputSchema' : null,
                                      ov.annotations ? 'annotations' : null,
                                      ov.meta ? '_meta' : null,
                                    ]
                                      .filter(Boolean)
                                      .join(', ');
                                    return (
                                      <Chip key={toolName} size="sm" variant="flat" color="primary">
                                        <span className="font-mono">{toolName}</span>
                                        {parts && (
                                          <span className="text-default-500 ml-1">({parts})</span>
                                        )}
                                      </Chip>
                                    );
                                  })}
                                </div>
                              </div>
                            )}
                          </CardBody>
                        </Card>
                      );
                    })}
                  </div>
                )}
              </ModalBody>
              <ModalFooter className={PRO_MODAL_CLASSNAMES.footer}>
                <Button color="primary" radius="full" className={PRO_BUTTON.primary} onPress={() => setIsToolsModalOpen(false)}>
                  {t('common.close')}
                </Button>
              </ModalFooter>
            </>
          )}
        </ModalContent>
      </Modal>

      {/* Delete Confirmation Modal */}
      <Modal
        isOpen={isDeleteModalOpen}
        onOpenChange={(open) => {
          if (!open) {
            setIsDeleteModalOpen(false);
            setServerToDelete(null);
          }
        }}
        size="sm"
        {...FAST_MODAL_PROPS}
      >
        <ModalContent>
          {() => (
            <>
              <ModalHeader className={`${PRO_MODAL_CLASSNAMES.header}`}>{t('gateway.delete')}</ModalHeader>
              <ModalBody className={`${PRO_MODAL_CLASSNAMES.body}`}>
                <p className="text-sm text-default-700">
                  {t('gateway.confirm_delete', { name: serverToDelete?.name })}
                </p>
              </ModalBody>
              <ModalFooter className={PRO_MODAL_CLASSNAMES.footer}>
                <Button
                  variant="flat"
                  radius="full"
                  className={PRO_BUTTON.secondary}
                  onPress={() => {
                    setIsDeleteModalOpen(false);
                    setServerToDelete(null);
                  }}
                >
                  {t('common.cancel')}
                </Button>
                <Button color="danger" radius="full" className={PRO_BUTTON.primary} onPress={confirmDelete}>
                  {t('common.confirm')}
                </Button>
              </ModalFooter>
            </>
          )}
        </ModalContent>
      </Modal>
    </div>
  );
}

function formatRate(bytesPerSec: number): string {
  if (bytesPerSec < 1024) return `${bytesPerSec.toFixed(0)} B`;
  if (bytesPerSec < 1024 * 1024) return `${(bytesPerSec / 1024).toFixed(1)} KB`;
  return `${(bytesPerSec / (1024 * 1024)).toFixed(2)} MB`;
}

function Sparkline({
  points,
  stroke,
  fill,
  minCeiling,
}: {
  points: number[];
  stroke: string;
  fill: string;
  minCeiling: number;
}) {
  const w = 100;
  const h = 26;
  const pad = 2;
  const data = points.length > 0 ? points : [0];
  const peak = Math.max(minCeiling, ...data) * 1.1;
  const stepX = data.length > 1 ? (w - pad * 2) / (data.length - 1) : 0;
  const coords = data.map((v, i) => {
    const x = data.length > 1 ? pad + i * stepX : w - pad;
    const y = h - pad - (Math.min(v, peak) / peak) * (h - pad * 2);
    return [x, y] as const;
  });
  const linePoints = coords.map(([x, y]) => `${x.toFixed(2)},${y.toFixed(2)}`).join(" ");
  const first = coords[0];
  const last = coords[coords.length - 1];
  const areaPoints = `${first[0].toFixed(2)},${h} ${linePoints} ${last[0].toFixed(2)},${h}`;

  return (
    <svg
      viewBox={`0 0 ${w} ${h}`}
      preserveAspectRatio="none"
      className="w-full h-6 rounded-md bg-white/40"
      aria-hidden="true"
    >
      <polygon points={areaPoints} fill={fill} fillOpacity={0.16} />
      <polyline
        points={linePoints}
        fill="none"
        stroke={stroke}
        strokeWidth={1.6}
        strokeLinejoin="round"
        strokeLinecap="round"
        vectorEffect="non-scaling-stroke"
      />
      <circle cx={last[0]} cy={last[1]} r={2.2} fill={stroke} vectorEffect="non-scaling-stroke" />
    </svg>
  );
}
