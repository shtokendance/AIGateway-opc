import {
  Button,
  Card,
  CardBody,
  Chip,
  Dropdown,
  DropdownItem,
  DropdownMenu,
  DropdownTrigger,
  Modal,
  ModalBody,
  ModalContent,
  ModalFooter,
  ModalHeader,
  Popover,
  PopoverContent,
  PopoverTrigger,
  Select,
  SelectItem,
  Tab,
  Table,
  TableBody,
  TableCell,
  TableColumn,
  TableHeader,
  TableRow,
  Tabs,
  useDisclosure
} from "@heroui/react";
import copy from 'copy-to-clipboard';
import yaml from 'js-yaml';
import {configureMonacoYaml} from 'monaco-yaml';
import React from 'react';
import {useTranslation} from 'react-i18next';
import {useNavigate} from 'react-router-dom';

import {ConfigEditor} from './components/ConfigEditor';
import OpenAPIImport from './components/OpenAPIImport';
import {applyBenlaiClaimHeadersOnSave} from './constants/benlaiClaims';
import {defaultConfig} from './constants/defaultConfig';

import LocalIcon from '@/components/LocalIcon';
import {
  createMCPServer,
  deleteMCPServer,
  exportMCPServer,
  getMCPServers,
  getTenant,
  getUserAuthorizedTenants,
  syncMCPServers,
  updateMCPServer
} from '@/services/api';
import type {Gateway, ServerConfig, RouterConfig, Tenant, YAMLConfig} from '@/types/gateway';
import {toast} from '@/utils/toast';



declare global {
  interface Window {
    monaco: {
      languages: {
        yaml: {
          yamlDefaults: {
            setDiagnosticsOptions: (options: { enableSchemaRequest: boolean; schemas: Array<{ uri: string; fileMatch: string[] }> }) => void;
          };
        };
      };
    };
  }
}

const RUNTIME_CONFIG = (window.RUNTIME_CONFIG || {}) as Record<string, unknown>;

// Helper to get the gateway base URL
const getGatewayBaseUrl = () => {
  let base = (RUNTIME_CONFIG.VITE_MCP_GATEWAY_BASE_URL as string) || '';
  
  // Remove trailing slash if present
  base = base.replace(/\/+$/, '');
  
  if (base.startsWith('http')) {
    return base;
  }
  
  // Remove trailing slash from window.location.origin just in case
  const origin = window.location.origin.replace(/\/+$/, '');
  
  // Ensure base starts with a slash if it's not empty
  if (base && !base.startsWith('/')) {
    base = '/' + base;
  }
  
  return `${origin}${base}`;
};

// Helper to get direct gateway base URL using modifier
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
  const {isOpen, onOpen, onOpenChange} = useDisclosure();
  const {isOpen: isCreateOpen, onOpen: onCreateOpen, onOpenChange: onCreateOpenChange} = useDisclosure();
  const {isOpen: isImportOpen, onOpen: onImportOpen, onOpenChange: onImportOpenChange} = useDisclosure();
  const [mcpservers, setMCPServers] = React.useState<Gateway[]>([]);
  const [currentMCPServer, setCurrentMCPServer] = React.useState<Gateway | null>(null);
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

  // Listen for theme changes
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
      attributeFilter: ['class']
    });

    return () => observer.disconnect();
  }, []);

  // Configure Monaco YAML
  React.useEffect(() => {
    const monaco = window.monaco;
    if (monaco) {
      configureMonacoYaml(monaco, {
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

  // Get MCP servers list
  React.useEffect(() => {
    const fetchMCPServers = async () => {
      try {
        setIsLoading(true);
        // Use the selected tenant for filtering if available
        const tenant = tenants.find(t => t.name === selectedTenant);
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

  // 延迟这个 useEffect，放到 fetchAllCapabilitiesStats 定义之后

  // Get user's authorized tenants
  React.useEffect(() => {
    const fetchAuthorizedTenants = async () => {
      try {
        const tenantsData = await getUserAuthorizedTenants();
        setTenants(tenantsData);
      } catch (error) {
        // Check if it's an authentication error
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
    // Ensure all necessary fields exist with default values
    const completeConfig = {
      ...defaultConfig,
      ...server,
      mcpServers: server.mcpServers || [],
      tools: server.tools || [],
      servers: server.servers || [],
      routers: server.routers || []
    };
    setCurrentMCPServer(completeConfig);
    setEditConfig(yaml.dump(completeConfig));
    onOpen();
  };

  // Validate if router prefixes start with tenant prefix
  const validateRouterPrefixes = async (config: string): Promise<boolean> => {
    try {
      const parsedConfig = yaml.load(config) as { tenant: string, routers: Array<{ prefix: string }> };

      if (!parsedConfig.tenant || !parsedConfig.routers) {
        return true; // Skip validation if tenant or routers are missing
      }

      // Get tenant information
      const tenant = await getTenant(parsedConfig.tenant);
      if (!tenant) {
        return true; // Skip validation if tenant not found
      }

      // Normalize tenant prefix
      let tenantPrefix = tenant.prefix;
      if (!tenantPrefix.startsWith('/')) {
        tenantPrefix = '/' + tenantPrefix;
      }
      tenantPrefix = tenantPrefix.endsWith('/') ? tenantPrefix.slice(0, -1) : tenantPrefix;

      // Check if all router prefixes start with the tenant prefix
      for (const router of parsedConfig.routers) {
        // Normalize router prefix
        let routerPrefix = router.prefix;
        if (!routerPrefix.startsWith('/')) {
          routerPrefix = '/' + routerPrefix;
        }
        routerPrefix = routerPrefix.endsWith('/') ? routerPrefix.slice(0, -1) : routerPrefix;
        // Router prefix must start with tenant prefix followed by a slash and not be empty
        if (!routerPrefix.startsWith(tenantPrefix + '/')) {
          toast.error(t('errors.router_prefix_error'), {
            duration: 3000,
          });
          return false;
        }

        // Check if there is content after tenant prefix
        const remainingPath = routerPrefix.slice(tenantPrefix.length + 1);
        if (!remainingPath) {
          toast.error(t('errors.router_prefix_error'), {
            duration: 3000,
          });
          return false;
        }
      }

      return true;
    } catch {
      toast.error(t('errors.validate_router_prefix_failed'), {
        duration: 3000,
      });
      return false;
    }
  };

  const handleSave = async () => {
    try {
      // Parse YAML to check format and handle null values
      const parsedConfig = yaml.load(editConfig) as YAMLConfig;

      // Validate name length
      if (parsedConfig.name && typeof parsedConfig.name === 'string' && parsedConfig.name.length > 50) {
        toast.error(t('gateway.name_length_error'));
        return;
      }

      // Remove null fields from the config
      const fieldsToCheck = ['mcpServers', 'tools', 'servers', 'routers'];
      fieldsToCheck.forEach(field => {
        if (parsedConfig[field] === null) {
          delete parsedConfig[field];
        }
      });

      // Inject or strip Benlai Claim headers according to router JWT auth checkbox
      applyBenlaiClaimHeadersOnSave(parsedConfig);

      // Convert back to YAML string
      const cleanedConfig = yaml.dump(parsedConfig);

      // Validate router prefix
      const isValidPrefix = await validateRouterPrefixes(cleanedConfig);
      if (!isValidPrefix) {
        return;
      }

      if (currentMCPServer) {
        await updateMCPServer(cleanedConfig);
        const tenant = tenants.find(t => t.name === selectedTenant);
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
      const tenant = tenants.find(t => t.name === selectedTenant);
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
      const tenant = tenants.find(t => t.name === selectedTenant);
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
      // Parse YAML to check format and handle null values
      const parsedConfig = yaml.load(newConfig) as YAMLConfig;

      // Validate name length
      if (parsedConfig.name && typeof parsedConfig.name === 'string' && parsedConfig.name.length > 50) {
        toast.error(t('gateway.name_length_error'));
        return;
      }

      // Remove null fields from the config
      const fieldsToCheck = ['mcpServers', 'tools', 'servers', 'routers'];
      fieldsToCheck.forEach(field => {
        if (parsedConfig[field] === null) {
          delete parsedConfig[field];
        }
      });

      // Inject or strip Benlai Claim headers according to router JWT auth checkbox
      applyBenlaiClaimHeadersOnSave(parsedConfig);

      // Convert back to YAML string
      const cleanedConfig = yaml.dump(parsedConfig);

      // Validate router prefix
      const isValidPrefix = await validateRouterPrefixes(cleanedConfig);
      if (!isValidPrefix) {
        return;
      }

      // If YAML is valid, proceed with creation
      await createMCPServer(cleanedConfig);
      const tenant = tenants.find(t => t.name === selectedTenant);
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
      const tenant = tenants.find(t => t.name === selectedTenant);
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
    ...(isDark ? {
      'editor.background': '#1E2228',
      'editor.foreground': '#E5E7EB',
      'editor.lineHighlightBackground': '#23272E',
      'editor.selectionBackground': '#4C6BCF40',
      'editor.inactiveSelectionBackground': '#4C6BCF20',
      'editor.lineHighlightBorder': '#2D3238',
      'editorCursor.foreground': '#4C6BCF',
      'editorWhitespace.foreground': '#4B5563',
    } : {
      'editor.background': '#F8F9FA',
      'editor.foreground': '#0B0F1A',
      'editor.lineHighlightBackground': '#F1F3F5',
      'editor.selectionBackground': '#4C6BCF40',
      'editor.inactiveSelectionBackground': '#4C6BCF20',
      'editor.lineHighlightBorder': '#E5E7EB',
      'editorCursor.foreground': '#4C6BCF',
      'editorWhitespace.foreground': '#A6B6E8',
    })
  };

  const handleTenantSelectionChange = (tenantName: string) => {
    setSelectedTenant(tenantName);
  };

  const handleCopyWithIcon = (text: string, key: string) => {
    handleCopyToClipboard(text);
    setCopiedStates(prev => ({ ...prev, [key]: true }));
    window.setTimeout(() => {
      setCopiedStates(prev => ({ ...prev, [key]: false }));
    }, 1000);
  };



  const filteredServers = React.useMemo(() => {
    const q = searchQuery.trim().toLowerCase();
    if (!q) return mcpservers || [];
    return (mcpservers || []).filter((s) => {
      const nameMatch = s.name?.toLowerCase().includes(q);
      const descMatch = s.servers?.some((sc) => sc.description?.toLowerCase().includes(q));
      const mcpMatch = s.mcpServers?.some(
        (ms) =>
          ms.name?.toLowerCase().includes(q) ||
          ms.description?.toLowerCase().includes(q) ||
          ms.allowedTools?.some((toolName) => toolName.toLowerCase().includes(q)),
      );
      const routerMatch = s.routers?.some((r) => r.prefix?.toLowerCase().includes(q) || r.server?.toLowerCase().includes(q));
      const toolMatch = s.tools?.some((tl) => (tl as import('@/types/gateway').ToolConfig).name?.toLowerCase().includes(q));
      return nameMatch || descMatch || mcpMatch || routerMatch || toolMatch;
    });
  }, [mcpservers, searchQuery]);

  const totalServers = (mcpservers || []).length;
  const totalRouters = (mcpservers || []).reduce((acc, s) => acc + (s.routers?.length || 0), 0);
  const totalTools = (mcpservers || []).reduce((acc, s) => acc + (s.tools?.length || 0), 0);

  const totalEnabledTools = (mcpservers || []).reduce(
    (acc, s) =>
      acc +
      (s.servers || []).reduce((sum, sc) => sum + (sc.allowedTools?.length || 0), 0) +
      (s.mcpServers || []).reduce((sum, ms) => sum + (ms.allowedTools?.length || 0), 0),
    0
  );
  const currentTenantObj = tenants.find((tn) => tn.name === selectedTenant);

  return (
    <div>
      <div className="page-head">
        <h1>{t('gateway.title')}</h1>
        <div className="row">
          <button
            type="button"
            className="small"
            onClick={handleSync}
            disabled={isLoading || isOpen || isCreateOpen || isImportOpen}
            aria-label={t('gateway.sync')}
          >
            <LocalIcon icon="material-symbols:sync" width={15} height={15} />
            {t('gateway.sync')}
          </button>
          <button
            type="button"
            className="small"
            onClick={onImportOpen}
            disabled={isOpen || isCreateOpen || isImportOpen}
            aria-label={t('gateway.import_openapi')}
          >
            <LocalIcon icon="material-symbols:upload" width={15} height={15} />
            {t('gateway.import_openapi')}
          </button>
          <button
            type="button"
            className="primary"
            onClick={onCreateOpen}
            disabled={isOpen || isCreateOpen || isImportOpen}
            aria-label={t('gateway.add')}
          >
            <LocalIcon icon="material-symbols:add" width={16} height={16} />
            {t('gateway.add')}
          </button>
        </div>
        <p className="sub">
          {t('gateway.subtitle', '管理租户下的 MCP 服务配置、路由前缀、后端连接与暴露工具。')}
        </p>
      </div>

      <div className="tiles">
        <div className="tile">
          <div className="label">{t('gateway.tenant_name')}</div>
          <div className="value">{selectedTenant || t('common.all', '全部')}</div>
          <div className="note">
            {currentTenantObj ? currentTenantObj.prefix : `${tenants.length} ${t('nav.tenants')}`}
          </div>
        </div>
        <div className="tile">
          <div className="label">{t('gateway.services_count', 'MCP 服务')}</div>
          <div className="value">{totalServers}</div>
          <div className="note">{t('gateway.filtered_count', '当前筛选结果')}: {filteredServers.length}</div>
        </div>
        <div className="tile">
          <div className="label">{t('gateway.routing_config')}</div>
          <div className="value">{totalRouters}</div>
          <div className="note">{t('gateway.routes', '路由端点')}</div>
        </div>
        <div className="tile">
          <div className="label">{t('gateway.tools')}</div>
          <div className="value">{totalTools}</div>
          <div className="note">{totalEnabledTools} {t('gateway.enabled')}</div>
        </div>
      </div>

      <section className="card">
        <div className="card-head">
          <h2>{t('gateway.services_list', '服务与路由列表')}</h2>
          <div className="segmented" role="group" aria-label={t('gateway.view_mode')}>
            <button
              type="button"
              aria-pressed={viewMode === 'card'}
              disabled={isOpen || isCreateOpen || isImportOpen}
              onClick={() => {
                setViewMode('card');
                localStorage.setItem('gateway_view_mode', 'card');
              }}
            >
              <LocalIcon icon="material-symbols:grid-view" width={15} height={15} />
              {t('gateway.card_view')}
            </button>
            <button
              type="button"
              aria-pressed={viewMode === 'table'}
              disabled={isOpen || isCreateOpen || isImportOpen}
              onClick={() => {
                setViewMode('table');
                localStorage.setItem('gateway_view_mode', 'table');
              }}
            >
              <LocalIcon icon="material-symbols:table-rows" width={15} height={15} />
              {t('gateway.table_view')}
            </button>
          </div>
        </div>

        <div className="filters">
          <label className="field" style={{ width: '240px' }}>
            <span>{t('gateway.select_tenant')}</span>
            <select
              aria-label={t('gateway.select_tenant')}
              value={selectedTenant || ''}
              onChange={(e) => setSelectedTenant(e.target.value || undefined)}
            >
              <option value="">{t('common.all', '全部租户')}</option>
              {tenants.map((tenant) => (
                <option key={tenant.name} value={tenant.name}>
                  {tenant.name} ({tenant.prefix})
                </option>
              ))}
            </select>
          </label>

          <label className="field search">
            <span>{t('common.search', '搜索')}</span>
            <input
              type="search"
              placeholder={t('gateway.search_placeholder', '按服务名、路由前缀或工具名筛选...')}
              value={searchQuery}
              onChange={(e) => setSearchQuery(e.target.value)}
            />
          </label>
        </div>

        <div className={isOpen || isCreateOpen || isImportOpen ? 'pointer-events-none opacity-50' : ''}>
          {isLoading ? (
            <p className="placeholder">{t('common.loading')}</p>
          ) : filteredServers.length === 0 ? (
            <div className="empty">
              <p style={{ marginBottom: '10px' }}>{t('gateway.empty_servers', '当前租户下暂无 MCP 服务配置')}</p>
              <div style={{ display: 'inline-flex', gap: '8px' }}>
                <button type="button" className="small primary" onClick={onCreateOpen}>
                  + {t('gateway.add')}
                </button>
                <button type="button" className="small" onClick={onImportOpen}>
                  {t('gateway.import_openapi')}
                </button>
              </div>
            </div>
          ) : viewMode === 'card' ? (
          <div className="grid cards">
            {filteredServers.map((server) => {
              const sc = server.servers?.[0] as ServerConfig | undefined;
              const ms0 = server.mcpServers?.[0];
              const hasRestServer = (server.servers || []).length > 0;
              const displayVersion = sc?.version || ms0?.version;
              const displayDescription = sc?.description || ms0?.description;
              const enabledTools = sc?.allowedTools ?? [];
              const allTools = (server.tools || []) as import('@/types/gateway').ToolConfig[];
              const mcpAllowedTools = (server.mcpServers || []).flatMap((m) => m.allowedTools || []);
              const mcpHasWhitelist = (server.mcpServers || []).some((m) => m.allowedTools !== undefined);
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
                <section
                  key={`${server.tenant}-${server.name}`}
                  className="card interactive"
                  style={{ display: 'flex', flexDirection: 'column', gap: '12px' }}
                >
                  <div className="card-head" style={{ marginBottom: 0 }}>
                    <div style={{ marginRight: 'auto', minWidth: 0 }}>
                      <div style={{ display: 'flex', alignItems: 'center', gap: '6px', flexWrap: 'wrap' }}>
                        <h2 style={{ marginRight: 0 }}>{server.name}</h2>
                        {displayVersion && <span className="chip">{displayVersion}</span>}
                        {server.tenant && (
                          <button
                            type="button"
                            className="chip accent clickable"
                            onClick={() => handleCopyToClipboard(server.tenant || '')}
                            title={`${t('common.copy')} ${server.tenant}`}
                          >
                            {server.tenant}
                          </button>
                        )}
                      </div>
                    </div>
                    <div style={{ display: 'flex', gap: '4px' }}>
                      <button
                        type="button"
                        className="small icon"
                        onClick={() => navigate(`/gateway/capabilities/${encodeURIComponent(server.tenant || 'default')}/${encodeURIComponent(server.name)}`)}
                        aria-label={t('capabilities.view_capabilities')}
                        title={t('capabilities.view_capabilities')}
                        disabled={isOpen || isCreateOpen || isImportOpen}
                      >
                        <LocalIcon icon="lucide:brain" width={14} height={14} />
                      </button>
                      <button
                        type="button"
                        className="small icon"
                        onClick={() => handleEdit(server)}
                        aria-label={t('gateway.edit')}
                        title={t('gateway.edit')}
                        disabled={isOpen || isCreateOpen || isImportOpen}
                      >
                        <LocalIcon icon="lucide:edit" width={14} height={14} />
                      </button>
                      <button
                        type="button"
                        className="small icon"
                        onClick={() => handleExport(server)}
                        aria-label={t('gateway.export')}
                        title={t('gateway.export')}
                        disabled={isOpen || isCreateOpen || isImportOpen}
                      >
                        <LocalIcon icon="lucide:download" width={14} height={14} />
                      </button>
                      <button
                        type="button"
                        className="small danger icon"
                        onClick={() => handleDelete(server)}
                        aria-label={t('gateway.delete')}
                        title={t('gateway.delete')}
                        disabled={isOpen || isCreateOpen || isImportOpen}
                      >
                        <LocalIcon icon="lucide:trash-2" width={14} height={14} />
                      </button>
                    </div>
                  </div>

                  {displayDescription ? (
                    <p style={{ color: 'var(--ink-2)', fontSize: '13px' }} className="line-clamp-2">
                      {displayDescription}
                    </p>
                  ) : (
                    <p style={{ color: 'var(--muted)', fontSize: '13px' }}>
                      {t('gateway.no_description')}
                    </p>
                  )}

                  {server.routers && server.routers.length > 0 && (
                    <div style={{ display: 'flex', flexDirection: 'column', gap: '6px' }}>
                      <div style={{ fontSize: '12px', fontWeight: 600, color: 'var(--ink-2)' }}>
                        {t('gateway.routing_config')}
                      </div>
                      <div style={{ display: 'flex', flexDirection: 'column', gap: '6px' }}>
                        {server.routers.map((router: RouterConfig, idx: number) => (
                          <div
                            key={`${server.tenant}-${server.name}-router-${router.prefix}-${idx}`}
                            style={{ display: 'flex', alignItems: 'center', gap: '6px', flexWrap: 'wrap' }}
                          >
                            <button
                              type="button"
                              className="chip accent clickable"
                              onClick={() => {
                                setCurrentModalServer(server);
                                setIsRoutingModalOpen(true);
                              }}
                              title={t('gateway.routing_config')}
                            >
                              <code>{router.prefix}</code>
                            </button>
                            <span style={{ color: 'var(--muted)', fontSize: '12px' }}>→</span>
                            <button
                              type="button"
                              className="chip clickable"
                              onClick={() => handleCopyToClipboard(router.server)}
                              title={`${t('common.copy')} ${router.server}`}
                            >
                              {router.server}
                            </button>
                          </div>
                        ))}
                      </div>
                    </div>
                  )}

                  {server.mcpServers && server.mcpServers.length > 0 && (
                    <div style={{ display: 'flex', flexDirection: 'column', gap: '6px' }}>
                      <div style={{ fontSize: '12px', fontWeight: 600, color: 'var(--ink-2)' }}>
                        {t('gateway.mcp_config')}
                      </div>
                      <div style={{ display: 'flex', flexDirection: 'column', gap: '4px' }}>
                        {server.mcpServers.map((mcpServer, idx) => (
                          <div
                            key={`${server.tenant}-${server.name}-mcp-${mcpServer.name}-${idx}`}
                            style={{
                              display: 'flex',
                              alignItems: 'center',
                              gap: '6px',
                              padding: '4px 8px',
                              borderRadius: '6px',
                              background: 'var(--surface-2)',
                              border: '1px solid var(--border)',
                              fontSize: '12px',
                            }}
                          >
                            <strong>{mcpServer.name}</strong>
                            <span className="chip">{mcpServer.type}</span>
                            <span
                              className="mono truncate"
                              style={{ color: 'var(--muted)', flex: 1 }}
                            >
                              {mcpServer.type === 'stdio'
                                ? `${mcpServer.command || ''} ${(mcpServer.args || []).join(' ')}`
                                : mcpServer.url || ''}
                            </span>
                          </div>
                        ))}
                      </div>
                    </div>
                  )}

                  <div style={{ display: 'flex', flexDirection: 'column', gap: '6px' }}>
                    <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', fontSize: '12px' }}>
                      <span style={{ fontWeight: 600, color: 'var(--ink-2)' }}>
                        {hasRestServer
                          ? `${t('gateway.tools')} (${enabledTools.length} / ${allTools.length})`
                          : mcpHasWhitelist
                            ? `${t('gateway.tools')} (${mcpAllowedTools.length})`
                            : `${t('gateway.tools')} (${t('gateway.expose_all_tools', '全部上游工具')})`}
                      </span>
                      <button
                        type="button"
                        className="small ghost"
                        style={{ minHeight: '22px', padding: '0 6px', fontSize: '12px', color: 'var(--accent)' }}
                        onClick={() => {
                          setCurrentModalServer(server);
                          setIsToolsModalOpen(true);
                        }}
                      >
                        {t('common.details', 'Details')} →
                      </button>
                    </div>
                    {previewTools.length > 0 ? (
                      <div className="chips">
                        {previewTools.map((tool: string) => (
                          <button
                            key={tool}
                            type="button"
                            className="chip good clickable"
                            onClick={() => handleCopyToClipboard(tool)}
                            title={`${t('common.copy')} ${tool}`}
                          >
                            {tool}
                          </button>
                        ))}
                        {extraToolsCount > 0 && (
                          <button
                            type="button"
                            className="chip clickable"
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
                      <div className="chips">
                        <span className="chip accent">
                          {mcpOverrideCount} {t('gateway.tool_overridden', '已覆盖')}
                        </span>
                      </div>
                    ) : (
                      <span style={{ color: 'var(--muted)', fontSize: '12px' }}>—</span>
                    )}
                  </div>

                  <div
                    style={{
                      marginTop: 'auto',
                      paddingTop: '10px',
                      borderTop: '1px solid var(--grid)',
                      display: 'flex',
                      justifyContent: 'space-between',
                      alignItems: 'center',
                      fontSize: '12px',
                    }}
                  >
                    <button
                      type="button"
                      className="small ghost"
                      style={{ minHeight: '24px', padding: '0 6px', fontSize: '12px' }}
                      onClick={() => navigate(`/config-versions?name=${encodeURIComponent(server.name)}`)}
                    >
                      <LocalIcon icon="lucide:history" width={13} height={13} />
                      {t('mcp.configVersions.title')}
                    </button>
                    <button
                      type="button"
                      className="small ghost"
                      style={{ minHeight: '24px', padding: '0 6px', fontSize: '12px', color: 'var(--accent)' }}
                      onClick={() => {
                        setCurrentModalServer(server);
                        setIsRoutingModalOpen(true);
                      }}
                    >
                      {t('gateway.routing')} ({server.routers?.length || 0}) →
                    </button>
                  </div>
                </section>
              );
            })}
          </div>
        ) : (
          <div className="table-wrap">
            <table aria-label={t('gateway.table_view')}>
              <thead>
                <tr>
                  <th>{t('gateway.name')}</th>
                  <th>{t('gateway.description')}</th>
                  <th>{t('gateway.routing')}</th>
                  <th>{t('gateway.tools')}</th>
                  <th className="actions">{t('common.actions')}</th>
                </tr>
              </thead>
              <tbody>
                {filteredServers.map((server) => {
                  const tableVersion = server.servers?.[0]?.version || server.mcpServers?.[0]?.version;
                  const tableDescription = server.servers?.[0]?.description || server.mcpServers?.[0]?.description;
                  const hasRestServer = (server.servers || []).length > 0;
                  const totalAllowedTools = (server.servers || []).reduce((sum, s) => sum + (s.allowedTools?.length || 0), 0);
                  const totalTools = server.tools?.length || 0;
                  const mcpAllowedCount = (server.mcpServers || []).reduce((sum, m) => sum + (m.allowedTools?.length || 0), 0);
                  const mcpHasWhitelist = (server.mcpServers || []).some((m) => m.allowedTools !== undefined);

                  return (
                  <tr key={`${server.tenant}-${server.name}`}>
                    <td>
                      <div style={{ display: 'flex', alignItems: 'center', gap: '6px' }}>
                        <strong>{server.name}</strong>
                        {tableVersion && (
                          <span className="chip">{tableVersion}</span>
                        )}
                      </div>
                      {server.tenant && <span className="sub">{server.tenant}</span>}
                    </td>
                    <td>
                      {tableDescription ? (
                        <div className="line-clamp-2">
                          {tableDescription}
                        </div>
                      ) : (
                        <span style={{ color: 'var(--muted)' }}>{t('gateway.no_description')}</span>
                      )}
                    </td>
                    <td>
                      <button
                        type="button"
                        className="small"
                        onClick={() => {
                          setCurrentModalServer(server);
                          setIsRoutingModalOpen(true);
                        }}
                      >
                        {`${server.routers?.length || 0} ${t('gateway.routes')}`}
                        <LocalIcon icon="lucide:external-link" width={13} height={13} />
                      </button>
                    </td>
                    <td>
                      <button
                        type="button"
                        className="small"
                        onClick={() => {
                          setCurrentModalServer(server);
                          setIsToolsModalOpen(true);
                        }}
                      >
                        {hasRestServer
                          ? `${totalAllowedTools} ${t('gateway.enabled')} / ${totalTools} ${t('gateway.total')}`
                          : mcpHasWhitelist
                            ? `${mcpAllowedCount} ${t('gateway.enabled')}`
                            : t('gateway.expose_all_tools', '全部上游工具')}
                        <LocalIcon icon="lucide:external-link" width={13} height={13} />
                      </button>
                    </td>
                    <td className="actions">
                      <div style={{ display: 'inline-flex', gap: '6px' }}>
                        <button
                          type="button"
                          className="small"
                          onClick={() => navigate(`/config-versions?name=${server.name}`)}
                        >
                          <LocalIcon icon="lucide:history" width={14} height={14} />
                          {t('mcp.configVersions.title')}
                        </button>
                        <button
                          type="button"
                          className="small icon"
                          onClick={() => navigate(`/gateway/capabilities/${encodeURIComponent(server.tenant || 'default')}/${encodeURIComponent(server.name)}`)}
                          aria-label={t('capabilities.view_capabilities')}
                          title={t('capabilities.view_capabilities')}
                        >
                          <LocalIcon icon="lucide:brain" width={14} height={14} />
                        </button>
                        <button
                          type="button"
                          className="small icon"
                          onClick={() => handleEdit(server)}
                          aria-label={t('gateway.edit')}
                          title={t('gateway.edit')}
                        >
                          <LocalIcon icon="lucide:edit" width={14} height={14} />
                        </button>
                        <button
                          type="button"
                          className="small danger icon"
                          onClick={() => handleDelete(server)}
                          aria-label={t('gateway.delete')}
                          title={t('gateway.delete')}
                        >
                          <LocalIcon icon="lucide:trash-2" width={14} height={14} />
                        </button>
                      </div>
                    </td>
                  </tr>
                );
                })}
              </tbody>
            </table>
          </div>
        )}
        </div>
      </section>

      {/* Edit Config Dialog */}
      {isOpen && (
        <div className="h5i-backdrop" onClick={onOpenChange}>
          <div className="h5i-dialog wide" onClick={(e) => e.stopPropagation()} role="dialog" aria-modal="true">
            <div className="dialog-body">
              <div className="dialog-head">
                <h2>{t('gateway.edit_config')}</h2>
                <button type="button" className="small ghost icon" aria-label={t('common.close')} onClick={onOpenChange}>
                  ×
                </button>
              </div>
              <ConfigEditor
                config={editConfig}
                onChange={(value) => setEditConfig(value)}
                isDark={isDark}
                editorOptions={editorOptions}
                isEditing={true}
              />
              <div className="dialog-actions">
                <button type="button" onClick={onOpenChange}>
                  {t('common.cancel')}
                </button>
                <button type="button" className="primary" onClick={handleSave}>
                  {t('common.save')}
                </button>
              </div>
            </div>
          </div>
        </div>
      )}

      {/* Create Config Dialog */}
      {isCreateOpen && (
        <div className="h5i-backdrop" onClick={onCreateOpenChange}>
          <div className="h5i-dialog wide" onClick={(e) => e.stopPropagation()} role="dialog" aria-modal="true">
            <div className="dialog-body">
              <div className="dialog-head">
                <h2>{t('gateway.add_config')}</h2>
                <button type="button" className="small ghost icon" aria-label={t('common.close')} onClick={onCreateOpenChange}>
                  ×
                </button>
              </div>
              <ConfigEditor
                config={newConfig}
                onChange={(value) => setNewConfig(value)}
                isDark={isDark}
                editorOptions={editorOptions}
                isEditing={false}
              />
              <div className="dialog-actions">
                <button type="button" onClick={onCreateOpenChange}>
                  {t('common.cancel')}
                </button>
                <button type="button" className="primary" onClick={handleCreate}>
                  {t('gateway.add')}
                </button>
              </div>
            </div>
          </div>
        </div>
      )}

      {/* Import OpenAPI Dialog */}
      {isImportOpen && (
        <div className="h5i-backdrop" onClick={onImportOpenChange}>
          <div className="h5i-dialog wide" onClick={(e) => e.stopPropagation()} role="dialog" aria-modal="true">
            <div className="dialog-body">
              <div className="dialog-head">
                <div>
                  <h2>{t('gateway.import_openapi')}</h2>
                  <p style={{ color: 'var(--ink-2)', fontSize: '13px', marginTop: '2px' }}>
                    {t('gateway.import_openapi_description', 'Import OpenAPI specification to create MCP server configuration')}
                  </p>
                </div>
                <button type="button" className="small ghost icon" aria-label={t('common.close')} onClick={onImportOpenChange}>
                  ×
                </button>
              </div>
              <OpenAPIImport
                onSuccess={handleImportSuccess}
                onCancel={() => onImportOpenChange()}
                selectedTenant={selectedTenant}
              />
            </div>
          </div>
        </div>
      )}

      {/* Routing & Endpoints Dialog */}
      {isRoutingModalOpen && currentModalServer && (
        <div className="h5i-backdrop" onClick={() => setIsRoutingModalOpen(false)}>
          <div className="h5i-dialog wide" onClick={(e) => e.stopPropagation()} role="dialog" aria-modal="true">
            <div className="dialog-body">
              <div className="dialog-head">
                <h2>{currentModalServer.name} — {t('gateway.routing_config')}</h2>
                <button type="button" className="small ghost icon" aria-label={t('common.close')} onClick={() => setIsRoutingModalOpen(false)}>
                  ×
                </button>
              </div>

              <div className="stack">
                {(currentModalServer.routers || []).map((router: RouterConfig, idx: number) => (
                  <section key={`${currentModalServer.tenant}-${currentModalServer.name}-modal-router-${router.prefix}-${idx}`} className="card">
                    <div className="card-head">
                      <div style={{ display: 'flex', alignItems: 'center', gap: '8px', marginRight: 'auto' }}>
                        <span className="chip accent"><code>{router.prefix}</code></span>
                        <span style={{ color: 'var(--muted)' }}>→</span>
                        <button
                          type="button"
                          className="chip clickable"
                          onClick={() => handleCopyToClipboard(router.server)}
                        >
                          {router.server}
                        </button>
                      </div>
                    </div>

                    <div className="stack" style={{ gap: '8px' }}>
                      <div style={{ fontSize: '12px', fontWeight: 600, color: 'var(--ink-2)' }}>AllInOne / Nginx</div>
                      <div className="secret">
                        <span style={{ fontSize: '12px', color: 'var(--muted)', minWidth: '115px' }}>SSE</span>
                        <code>{`${getGatewayBaseUrl()}${router.prefix}/sse`}</code>
                        <button
                          type="button"
                          className="small icon"
                          onClick={() => handleCopyWithIcon(`${getGatewayBaseUrl()}${router.prefix}/sse`, `nginx-sse-${currentModalServer.name}-${idx}`)}
                        >
                          <LocalIcon icon={copiedStates[`nginx-sse-${currentModalServer.name}-${idx}`] ? 'lucide:check' : 'lucide:copy'} width={14} height={14} />
                        </button>
                      </div>
                      <div className="secret">
                        <span style={{ fontSize: '12px', color: 'var(--muted)', minWidth: '115px' }}>Streamable HTTP</span>
                        <code>{`${getGatewayBaseUrl()}${router.prefix}/mcp`}</code>
                        <button
                          type="button"
                          className="small icon"
                          onClick={() => handleCopyWithIcon(`${getGatewayBaseUrl()}${router.prefix}/mcp`, `nginx-mcp-${currentModalServer.name}-${idx}`)}
                        >
                          <LocalIcon icon={copiedStates[`nginx-mcp-${currentModalServer.name}-${idx}`] ? 'lucide:check' : 'lucide:copy'} width={14} height={14} />
                        </button>
                      </div>

                      <div style={{ fontSize: '12px', fontWeight: 600, color: 'var(--ink-2)', marginTop: '4px' }}>
                        {t('gateway.direct_to_mcp_gateway')}
                      </div>
                      <div className="secret">
                        <span style={{ fontSize: '12px', color: 'var(--muted)', minWidth: '115px' }}>SSE</span>
                        <code>{`${getDirectGatewayBaseUrl()}${router.prefix}/sse`}</code>
                        <button
                          type="button"
                          className="small icon"
                          onClick={() => handleCopyWithIcon(`${getDirectGatewayBaseUrl()}${router.prefix}/sse`, `direct-sse-${currentModalServer.name}-${idx}`)}
                        >
                          <LocalIcon icon={copiedStates[`direct-sse-${currentModalServer.name}-${idx}`] ? 'lucide:check' : 'lucide:copy'} width={14} height={14} />
                        </button>
                      </div>
                      <div className="secret">
                        <span style={{ fontSize: '12px', color: 'var(--muted)', minWidth: '115px' }}>Streamable HTTP</span>
                        <code>{`${getDirectGatewayBaseUrl()}${router.prefix}/mcp`}</code>
                        <button
                          type="button"
                          className="small icon"
                          onClick={() => handleCopyWithIcon(`${getDirectGatewayBaseUrl()}${router.prefix}/mcp`, `direct-mcp-${currentModalServer.name}-${idx}`)}
                        >
                          <LocalIcon icon={copiedStates[`direct-mcp-${currentModalServer.name}-${idx}`] ? 'lucide:check' : 'lucide:copy'} width={14} height={14} />
                        </button>
                      </div>
                    </div>
                  </section>
                ))}

                {currentModalServer.mcpServers && currentModalServer.mcpServers.length > 0 && (
                  <section className="card">
                    <div className="card-head">
                      <h2>{t('gateway.backend_config')}</h2>
                    </div>
                    <div className="stack" style={{ gap: '8px' }}>
                      {currentModalServer.mcpServers.map((mcpServer, idx) => (
                        <div key={`${currentModalServer.tenant}-${currentModalServer.name}-modal-${mcpServer.name}-${idx}`} style={{ fontSize: '13px' }}>
                          <div style={{ display: 'flex', alignItems: 'center', gap: '8px', marginBottom: '4px' }}>
                            <strong>{mcpServer.name}</strong>
                            <span className="chip">{mcpServer.type}</span>
                          </div>
                          {mcpServer.type === 'stdio' && (
                            <div className="secret">
                              <code>{mcpServer.command} {mcpServer.args?.join(' ')}</code>
                            </div>
                          )}
                          {(mcpServer.type === 'sse' || mcpServer.type === 'streamable-http') && mcpServer.url && (
                            <div className="secret">
                              <code>{mcpServer.url}</code>
                            </div>
                          )}
                        </div>
                      ))}
                    </div>
                  </section>
                )}
              </div>

              <div className="dialog-actions">
                <button type="button" className="primary" onClick={() => setIsRoutingModalOpen(false)}>
                  {t('common.close')}
                </button>
              </div>
            </div>
          </div>
        </div>
      )}

      {/* Tools Dialog */}
      {isToolsModalOpen && currentModalServer && (
        <div className="h5i-backdrop" onClick={() => setIsToolsModalOpen(false)}>
          <div className="h5i-dialog wide" onClick={(e) => e.stopPropagation()} role="dialog" aria-modal="true">
            <div className="dialog-body">
              <div className="dialog-head">
                <h2>{currentModalServer.name} — {t('gateway.tools')}</h2>
                <button type="button" className="small ghost icon" aria-label={t('common.close')} onClick={() => setIsToolsModalOpen(false)}>
                  ×
                </button>
              </div>

              <div className="stack">
                {currentModalServer.servers && currentModalServer.servers.length > 0 && (
                  <>
                    <div>
                      <div style={{ fontSize: '13px', fontWeight: 600, marginBottom: '8px' }}>
                        {t('gateway.enabled_tools')} ({(currentModalServer.servers[0].allowedTools ?? []).length})
                      </div>
                      <div className="chips">
                        {(currentModalServer.servers[0].allowedTools ?? []).map((tool: string) => (
                          <button
                            key={tool}
                            type="button"
                            className="chip good clickable"
                            onClick={() => handleCopyToClipboard(tool)}
                            title={`${t('common.copy')} ${tool}`}
                          >
                            {tool}
                          </button>
                        ))}
                      </div>
                    </div>

                    <div style={{ paddingTop: '12px', borderTop: '1px solid var(--grid)' }}>
                      <div style={{ fontSize: '13px', fontWeight: 600, marginBottom: '8px' }}>
                        {t('gateway.all_tools')} ({(currentModalServer.tools || []).length})
                      </div>
                      <div className="chips">
                        {(currentModalServer.tools || []).map((tool) => {
                          const toolConfig = tool as import('@/types/gateway').ToolConfig;
                          return (
                            <button
                              key={toolConfig.name}
                              type="button"
                              className="chip clickable"
                              onClick={() => handleCopyToClipboard(toolConfig.name)}
                              title={`${t('common.copy')} ${toolConfig.name}`}
                            >
                              {toolConfig.name}
                            </button>
                          );
                        })}
                      </div>
                    </div>
                  </>
                )}

                {currentModalServer.mcpServers && currentModalServer.mcpServers.length > 0 && (
                  <div className="stack" style={{ gap: '10px' }}>
                    {currentModalServer.mcpServers.map((ms, idx) => {
                      const overrideEntries = Object.entries(ms.toolOverrides || {});
                      return (
                        <section key={`${ms.name}-${idx}`} className="card">
                          <div className="card-head" style={{ marginBottom: '8px' }}>
                            <strong>{ms.name}</strong>
                            <span className="chip">{ms.type}</span>
                            <span className="chip accent">
                              {ms.allowedTools !== undefined
                                ? `${t('gateway.whitelist_only', '仅允许白名单')} (${ms.allowedTools.length})`
                                : t('gateway.expose_all_tools', '全部上游工具')}
                            </span>
                          </div>

                          {ms.allowedTools !== undefined && (
                            <div style={{ marginBottom: overrideEntries.length > 0 ? '10px' : 0 }}>
                              <div style={{ fontSize: '12px', fontWeight: 600, color: 'var(--ink-2)', marginBottom: '6px' }}>
                                {t('gateway.allowed_tools')} ({ms.allowedTools.length})
                              </div>
                              {ms.allowedTools.length > 0 ? (
                                <div className="chips">
                                  {ms.allowedTools.map((toolName) => (
                                    <button
                                      key={toolName}
                                      type="button"
                                      className="chip good clickable"
                                      onClick={() => handleCopyToClipboard(toolName)}
                                    >
                                      {toolName}
                                    </button>
                                  ))}
                                </div>
                              ) : (
                                <span style={{ fontSize: '12px', color: 'var(--muted)' }}>—</span>
                              )}
                            </div>
                          )}

                          {overrideEntries.length > 0 && (
                            <div>
                              <div style={{ fontSize: '12px', fontWeight: 600, color: 'var(--ink-2)', marginBottom: '6px' }}>
                                {t('gateway.tool_overridden', '已覆盖')} ({overrideEntries.length})
                              </div>
                              <div className="chips">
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
                                    <span key={toolName} className="chip accent">
                                      <code>{toolName}</code>
                                      {parts && <span style={{ color: 'var(--muted)' }}>({parts})</span>}
                                    </span>
                                  );
                                })}
                              </div>
                            </div>
                          )}
                        </section>
                      );
                    })}
                  </div>
                )}
              </div>

              <div className="dialog-actions">
                <button type="button" className="primary" onClick={() => setIsToolsModalOpen(false)}>
                  {t('common.close')}
                </button>
              </div>
            </div>
          </div>
        </div>
      )}

      {/* Delete Confirmation Dialog */}
      {isDeleteModalOpen && (
        <div
          className="h5i-backdrop"
          onClick={() => {
            setIsDeleteModalOpen(false);
            setServerToDelete(null);
          }}
        >
          <div className="h5i-dialog" onClick={(e) => e.stopPropagation()} role="dialog" aria-modal="true">
            <div className="dialog-body">
              <div className="dialog-head">
                <h2>{t('gateway.delete')}</h2>
                <button
                  type="button"
                  className="small ghost icon"
                  aria-label={t('common.close')}
                  onClick={() => {
                    setIsDeleteModalOpen(false);
                    setServerToDelete(null);
                  }}
                >
                  ×
                </button>
              </div>
              <p>{t('gateway.confirm_delete', { name: serverToDelete?.name })}</p>
              <div className="dialog-actions">
                <button
                  type="button"
                  onClick={() => {
                    setIsDeleteModalOpen(false);
                    setServerToDelete(null);
                  }}
                >
                  {t('common.cancel')}
                </button>
                <button type="button" className="danger solid" onClick={confirmDelete}>
                  {t('common.confirm')}
                </button>
              </div>
            </div>
          </div>
        </div>
      )}

    </div>
  );
}
