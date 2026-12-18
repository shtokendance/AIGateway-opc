import {
  Button,
  Card,
  CardBody,
  CardHeader,
  Checkbox,
  Chip,
  Divider,
  Input,
  Select,
  SelectItem,
  Switch,
  Tab,
  Tabs,
  Textarea,
} from '@heroui/react';
import axios from 'axios';
import {
  AlertCircle,
  AlertTriangle,
  ChevronRight,
  Globe,
  Pencil,
  Plus,
  Radio,
  RefreshCw,
  Search,
  SlidersHorizontal,
  Terminal,
  Wrench,
  Trash2,
  X,
} from 'lucide-react';
import { useEffect, useMemo, useState } from 'react';
import { useTranslation } from 'react-i18next';

import {
  injectBenlaiClaimArgs,
  injectBenlaiClaimHeaders,
  isBenlaiClaimsEnabledForServer,
  stripBenlaiClaimArgs,
  stripBenlaiClaimHeaders,
} from '../constants/benlaiClaims';

import { SectionHeading } from '@/components/SectionHeading';
import { probeMCPServer } from '@/services/api';
import type { Gateway, MCPServerConfig, ProxyConfig, ToolOverrideConfig } from '@/types/gateway';
import type { MCPServerProbeResult, Tool } from '@/types/mcp';

interface MCPServersConfigProps {
  parsedConfig: Gateway;
  updateConfig: (newData: Partial<Gateway>) => void;
}

interface ProbeState {
  loading: boolean;
  error?: string;
  result?: MCPServerProbeResult;
}

type AnnotationBoolKey = 'readOnlyHint' | 'destructiveHint' | 'idempotentHint' | 'openWorldHint';

const ANNOTATION_BOOL_KEYS: AnnotationBoolKey[] = [
  'readOnlyHint',
  'destructiveHint',
  'idempotentHint',
  'openWorldHint',
];

function isPlainObject(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function formatJsonObject(obj: Record<string, unknown> | undefined): string {
  if (!obj || Object.keys(obj).length === 0) return '';
  return JSON.stringify(obj, null, 2);
}

function formatCommandLine(command?: string, args?: string[]): string {
  const parts = [command || '', ...(args || [])].filter((p) => p !== '');
  return parts
    .map((part) =>
      /[\s"'\\]/.test(part) ? `"${part.replace(/\\/g, '\\\\').replace(/"/g, '\\"')}"` : part,
    )
    .join(' ');
}

function parseCommandLine(input: string): { command: string; args: string[] } {
  const tokens: string[] = [];
  let current = '';
  let quote: '"' | "'" | null = null;
  let hasToken = false;

  for (let i = 0; i < input.length; i += 1) {
    const ch = input[i];
    if (quote) {
      if (quote === '"' && ch === '\\' && i + 1 < input.length) {
        i += 1;
        current += input[i];
      } else if (ch === quote) {
        quote = null;
      } else {
        current += ch;
      }
      hasToken = true;
    } else if (ch === '"' || ch === "'") {
      quote = ch;
      hasToken = true;
    } else if (/\s/.test(ch)) {
      if (hasToken) {
        tokens.push(current);
        current = '';
        hasToken = false;
      }
    } else {
      current += ch;
      hasToken = true;
    }
  }
  if (hasToken) {
    tokens.push(current);
  }
  return { command: tokens[0] || '', args: tokens.slice(1) };
}

function cleanupServer(server: MCPServerConfig): MCPServerConfig {
  const next: MCPServerConfig = { ...server };
  if (!next.description?.trim()) delete next.description;
  if (!next.version?.trim()) delete next.version;
  if (!next.instructions?.trim()) {
    delete next.instructions;
    delete next.instructionsMode;
  }
  if (next.config && Object.keys(next.config).length === 0) {
    delete next.config;
  }
  if (next.env && Object.keys(next.env).length === 0) {
    delete next.env;
  }
  if (next.headers && Object.keys(next.headers).length === 0) {
    delete next.headers;
  }
  if (next.toolOverrides && Object.keys(next.toolOverrides).length === 0) {
    delete next.toolOverrides;
  }
  return next;
}

function cleanupOverride(ov: ToolOverrideConfig): ToolOverrideConfig | null {
  const next: ToolOverrideConfig = {};
  if (ov.description !== undefined && ov.description !== '') {
    next.description = ov.description;
  }
  if (ov.inputSchema && Object.keys(ov.inputSchema).length > 0) {
    next.inputSchema = ov.inputSchema;
  }
  if (ov.annotations && Object.keys(ov.annotations).length > 0) {
    next.annotations = ov.annotations;
  }
  if (ov.meta && Object.keys(ov.meta).length > 0) {
    next.meta = ov.meta;
  }
  return Object.keys(next).length > 0 ? next : null;
}

export function MCPServersConfig({ parsedConfig, updateConfig }: MCPServersConfigProps) {
  const { t } = useTranslation();
  const mcpServers = useMemo(() => parsedConfig?.mcpServers || [], [parsedConfig?.mcpServers]);

  const [commandInputs, setCommandInputs] = useState<Record<number, string>>({});
  const [probeStates, setProbeStates] = useState<Record<number, ProbeState>>({});
  const [toolSearch, setToolSearch] = useState<Record<number, string>>({});
  const [manualToolInputs, setManualToolInputs] = useState<Record<number, string>>({});
  const [expandedServers, setExpandedServers] = useState<Record<number, boolean>>({});
  const [expandedTool, setExpandedTool] = useState<string | null>(null);
  const [schemaDrafts, setSchemaDrafts] = useState<Record<string, string>>({});
  const [schemaErrors, setSchemaErrors] = useState<Record<string, string>>({});
  const [metaDrafts, setMetaDrafts] = useState<Record<string, string>>({});
  const [metaErrors, setMetaErrors] = useState<Record<string, string>>({});

  const isServerExpanded = (idx: number) =>
    expandedServers[idx] ?? (mcpServers.length <= 1 || idx === 0);

  const toggleServer = (idx: number) => {
    const next = !isServerExpanded(idx);
    setExpandedServers((prev) => ({ ...prev, [idx]: next }));
  };

  const setAllExpanded = (expanded: boolean) => {
    const next: Record<number, boolean> = {};
    for (let i = 0; i < mcpServers.length; i += 1) {
      next[i] = expanded;
    }
    setExpandedServers(next);
  };

  useEffect(() => {
    const initialInputs = mcpServers.reduce<Record<number, string>>((acc, server, index) => {
      acc[index] = formatCommandLine(server.command, server.args);
      return acc;
    }, {});
    setCommandInputs(initialInputs);
  }, [mcpServers]);

  const commitServers = (updatedServers: MCPServerConfig[], extra?: Partial<Gateway>) => {
    updateConfig({
      mcpServers: updatedServers.map(cleanupServer),
      ...extra,
    });
  };

  const patchServer = (
    index: number,
    updater: (prev: MCPServerConfig) => MCPServerConfig,
    extra?: Partial<Gateway>,
  ) => {
    const updatedServers = mcpServers.map((s, i) => (i === index ? updater(s) : s));
    commitServers(updatedServers, extra);
  };

  const updateBasicField = (
    index: number,
    field:
      | 'name'
      | 'type'
      | 'policy'
      | 'command'
      | 'url'
      | 'preinstalled'
      | 'description'
      | 'version'
      | 'instructions'
      | 'instructionsMode',
    value: string | boolean,
  ) => {
    const prevServer = mcpServers[index];
    if (!prevServer) return;
    const oldName = prevServer.name;

    let extra: Partial<Gateway> | undefined;
    if (field === 'name' && oldName !== value && parsedConfig.routers) {
      extra = {
        routers: parsedConfig.routers.map((router) =>
          router.server === oldName ? { ...router, server: String(value) } : router,
        ),
      };
    }

    patchServer(
      index,
      (server) => {
        if (field === 'command') {
          const { command, args } = parseCommandLine(String(value));
          return { ...server, command, args };
        }
        if (field === 'preinstalled') {
          return { ...server, preinstalled: Boolean(value) };
        }
        if (field === 'type') {
          const nextType = String(value);
          const next: MCPServerConfig = { ...server, type: nextType };
          if (nextType === 'stdio') {
            delete next.proxy;
          }
          if (isBenlaiClaimsEnabledForServer(parsedConfig, server.name)) {
            if (nextType === 'stdio') {
              if (next.headers) {
                next.headers = stripBenlaiClaimHeaders(next.headers).headers;
              }
              next.args = injectBenlaiClaimArgs(next.args);
            } else if (nextType === 'sse' || nextType === 'streamable-http') {
              if (next.args) {
                next.args = stripBenlaiClaimArgs(next.args);
              }
              next.headers = injectBenlaiClaimHeaders(next.headers).headers;
            }
          }
          return next;
        }
        if (field === 'instructionsMode') {
          const mode = String(value) === 'append' ? 'append' : 'replace';
          return { ...server, instructionsMode: mode };
        }
        return { ...server, [field]: String(value) };
      },
      extra,
    );
  };

  const addServer = () => {
    const newServer: MCPServerConfig = {
      type: 'stdio',
      name: '',
      command: '',
      args: [],
      policy: 'onDemand',
      preinstalled: false,
    };
    setExpandedServers((prev) => ({ ...prev, [mcpServers.length]: true }));
    commitServers([...mcpServers, newServer]);
  };

  const removeServer = (index: number) => {
    setProbeStates({});
    setExpandedTool(null);
    setSchemaDrafts({});
    setSchemaErrors({});
    setMetaDrafts({});
    setMetaErrors({});
    setExpandedServers((prev) => {
      const next: Record<number, boolean> = {};
      for (const [k, v] of Object.entries(prev)) {
        const idx = Number(k);
        if (idx < index) next[idx] = v;
        else if (idx > index) next[idx - 1] = v;
      }
      return next;
    });
    commitServers(mcpServers.filter((_, i) => i !== index));
  };

  const updateKeyValueMap = (
    index: number,
    mapField: 'env' | 'headers' | 'config',
    entryIndex: number,
    part: 'key' | 'value',
    value: string,
  ) => {
    patchServer(index, (server) => {
      const entries = Object.entries(server[mapField] || {});
      if (entryIndex < 0 || entryIndex >= entries.length) return server;
      entries[entryIndex] =
        part === 'key' ? [value, entries[entryIndex][1]] : [entries[entryIndex][0], value];
      const nextMap: Record<string, string> = {};
      for (const [k, v] of entries) {
        nextMap[k] = v;
      }
      return { ...server, [mapField]: nextMap };
    });
  };

  const addKeyValueEntry = (
    index: number,
    mapField: 'env' | 'headers' | 'config',
    defaults: string[],
    fallbackPrefix: string,
  ) => {
    patchServer(index, (server) => {
      const current = { ...(server[mapField] || {}) };
      const existing = Object.keys(current);
      let newKey = defaults.find((k) => !existing.includes(k)) || '';
      if (!newKey) {
        let n = 1;
        while (existing.includes(`${fallbackPrefix}${n}`)) n += 1;
        newKey = `${fallbackPrefix}${n}`;
      }
      current[newKey] = '';
      return { ...server, [mapField]: current };
    });
  };

  const removeKeyValueEntry = (
    index: number,
    mapField: 'env' | 'headers' | 'config',
    entryIndex: number,
  ) => {
    patchServer(index, (server) => {
      const entries = Object.entries(server[mapField] || {});
      entries.splice(entryIndex, 1);
      const nextMap: Record<string, string> = {};
      for (const [k, v] of entries) {
        nextMap[k] = v;
      }
      if (Object.keys(nextMap).length === 0) {
        const clone = { ...server };
        delete clone[mapField];
        return clone;
      }
      return { ...server, [mapField]: nextMap };
    });
  };

  const toggleProxy = (index: number, enabled: boolean) => {
    patchServer(index, (server) => {
      if (enabled) {
        return {
          ...server,
          proxy: server.proxy || { type: 'http', host: '', port: 8080 },
        };
      }
      const { proxy: _removed, ...rest } = server;
      return rest;
    });
  };

  const updateProxyField = (index: number, field: keyof ProxyConfig, value: string | number) => {
    patchServer(index, (server) => {
      const current: ProxyConfig = server.proxy || { type: 'http', host: '', port: 8080 };
      const next: ProxyConfig = {
        ...current,
        [field]: field === 'port' ? Number(value) || 0 : String(value),
      };
      return { ...server, proxy: next };
    });
  };

  const handleProbe = async (index: number) => {
    const server = mcpServers[index];
    if (!server) return;
    setProbeStates((prev) => ({
      ...prev,
      [index]: { ...prev[index], loading: true, error: undefined },
    }));
    try {
      const result = await probeMCPServer(cleanupServer(server), parsedConfig.tenant || 'default');
      setProbeStates((prev) => ({
        ...prev,
        [index]: { loading: false, result },
      }));
    } catch (err) {
      let msg = t('gateway.probe_failed', '探测上游失败');
      if (axios.isAxiosError(err)) {
        const data = err.response?.data as { error?: string } | undefined;
        if (data?.error) {
          msg = data.error;
        } else if (err.message) {
          msg = err.message;
        }
      } else if (err instanceof Error && err.message) {
        msg = err.message;
      }
      setProbeStates((prev) => ({
        ...prev,
        [index]: { ...prev[index], loading: false, error: msg },
      }));
    }
  };

  const setExposureMode = (index: number, whitelistOnly: boolean) => {
    const probeTools = probeStates[index]?.result?.tools || [];
    patchServer(index, (server) => {
      if (!whitelistOnly) {
        const { allowedTools: _removed, ...rest } = server;
        return rest;
      }
      if (server.allowedTools !== undefined) return server;
      const defaultSelected = probeTools.map((tool) => tool.name).filter(Boolean);
      return { ...server, allowedTools: defaultSelected };
    });
  };

  const toggleAllowedTool = (index: number, toolName: string, checked: boolean) => {
    patchServer(index, (server) => {
      const current = server.allowedTools || [];
      const next = checked
        ? current.includes(toolName)
          ? current
          : [...current, toolName]
        : current.filter((n) => n !== toolName);
      return { ...server, allowedTools: next };
    });
  };

  const addManualTool = (index: number) => {
    const raw = (manualToolInputs[index] || '').trim();
    if (!raw) return;
    patchServer(index, (server) => {
      const current = server.allowedTools || [];
      if (current.includes(raw)) return server;
      return { ...server, allowedTools: [...current, raw] };
    });
    setManualToolInputs((prev) => ({ ...prev, [index]: '' }));
  };

  const updateToolOverride = (
    index: number,
    toolName: string,
    updater: (prev: ToolOverrideConfig) => ToolOverrideConfig,
  ) => {
    patchServer(index, (server) => {
      const all = { ...(server.toolOverrides || {}) };
      const current = all[toolName] || {};
      const next = cleanupOverride(updater(current));
      if (next) {
        all[toolName] = next;
      } else {
        delete all[toolName];
      }
      if (Object.keys(all).length === 0) {
        const { toolOverrides: _removed, ...rest } = server;
        return rest;
      }
      return { ...server, toolOverrides: all };
    });
  };

  const resetToolOverride = (index: number, toolName: string) => {
    const draftKey = `${index}:${toolName}`;
    setSchemaDrafts((prev) => {
      const next = { ...prev };
      delete next[draftKey];
      return next;
    });
    setSchemaErrors((prev) => {
      const next = { ...prev };
      delete next[draftKey];
      return next;
    });
    setMetaDrafts((prev) => {
      const next = { ...prev };
      delete next[draftKey];
      return next;
    });
    setMetaErrors((prev) => {
      const next = { ...prev };
      delete next[draftKey];
      return next;
    });
    patchServer(index, (server) => {
      const all = { ...(server.toolOverrides || {}) };
      delete all[toolName];
      if (Object.keys(all).length === 0) {
        const { toolOverrides: _removed, ...rest } = server;
        return rest;
      }
      return { ...server, toolOverrides: all };
    });
  };

  const handleJsonOverrideChange = (
    index: number,
    toolName: string,
    field: 'inputSchema' | 'meta',
    text: string,
  ) => {
    const draftKey = `${index}:${toolName}`;
    const setDrafts = field === 'inputSchema' ? setSchemaDrafts : setMetaDrafts;
    const setErrors = field === 'inputSchema' ? setSchemaErrors : setMetaErrors;

    setDrafts((prev) => ({ ...prev, [draftKey]: text }));

    if (text.trim() === '') {
      setErrors((prev) => {
        const next = { ...prev };
        delete next[draftKey];
        return next;
      });
      updateToolOverride(index, toolName, (ov) => {
        const copy = { ...ov };
        delete copy[field];
        return copy;
      });
      return;
    }

    try {
      const parsed: unknown = JSON.parse(text);
      if (!isPlainObject(parsed)) {
        setErrors((prev) => ({
          ...prev,
          [draftKey]: t('gateway.json_object_required', '必须是 JSON 对象 ({ ... })'),
        }));
        return;
      }
      setErrors((prev) => {
        const next = { ...prev };
        delete next[draftKey];
        return next;
      });
      updateToolOverride(index, toolName, (ov) => ({
        ...ov,
        [field]: parsed,
      }));
    } catch (e) {
      setErrors((prev) => ({
        ...prev,
        [draftKey]: e instanceof Error ? e.message : t('gateway.invalid_json', 'JSON 格式错误'),
      }));
    }
  };

  return (
    <div className="space-y-4">
      {mcpServers.length >= 2 && (
        <div className="flex justify-end gap-2">
          <Button size="sm" variant="flat" radius="full" className="h-8 px-3 bg-default-100 text-default-600" onPress={() => setAllExpanded(true)}>
            {t('gateway.expand_all', '全部展开')}
          </Button>
          <Button size="sm" variant="flat" radius="full" className="h-8 px-3 bg-default-100 text-default-600" onPress={() => setAllExpanded(false)}>
            {t('gateway.collapse_all', '全部收起')}
          </Button>
        </div>
      )}

      {mcpServers.length === 0 ? (
        <div className="flex flex-col items-center justify-center gap-3 p-8 rounded-xl border border-dashed border-divider bg-content2/30 text-center">
          <p className="text-sm text-default-500">
            {t('gateway.no_mcp_servers', '尚未配置上游代理 MCP 服务')}
          </p>
          <Button
            size="sm"
            color="primary"
            startContent={<Plus className="w-4 h-4" />}
            onPress={addServer}
          >
            {t('gateway.add_mcp_server')}
          </Button>
        </div>
      ) : (
        mcpServers.map((server, index) => {
          const isStdio = server.type === 'stdio' || !server.type;
          const probe = probeStates[index];
          const probedTools = probe?.result?.tools || [];
          const probedMap = new Map<string, Tool>();
          for (const pt of probedTools) {
            if (pt.name) probedMap.set(pt.name, pt);
          }
          const isWhitelist = server.allowedTools !== undefined;
          const allowedSet = new Set(server.allowedTools || []);
          const overrideKeys = Object.keys(server.toolOverrides || {});

          const allToolNames: string[] = [];
          const seenNames = new Set<string>();
          for (const pt of probedTools) {
            if (pt.name && !seenNames.has(pt.name)) {
              seenNames.add(pt.name);
              allToolNames.push(pt.name);
            }
          }
          for (const name of server.allowedTools || []) {
            if (name && !seenNames.has(name)) {
              seenNames.add(name);
              allToolNames.push(name);
            }
          }
          for (const name of overrideKeys) {
            if (name && !seenNames.has(name)) {
              seenNames.add(name);
              allToolNames.push(name);
            }
          }

          const q = (toolSearch[index] || '').trim().toLowerCase();
          const filteredToolNames = allToolNames.filter((name) => {
            if (!q) return true;
            const upDesc = probedMap.get(name)?.description || '';
            const ovDesc = server.toolOverrides?.[name]?.description || '';
            return (
              name.toLowerCase().includes(q) ||
              upDesc.toLowerCase().includes(q) ||
              ovDesc.toLowerCase().includes(q)
            );
          });

          const isExpanded = isServerExpanded(index);
          const summaryPreview =
            server.description ||
            server.url ||
            formatCommandLine(server.command, server.args);

          const TransportIcon = isStdio
            ? Terminal
            : server.type === 'sse'
              ? Radio
              : Globe;

          return (
            <Card
              key={index}
              shadow="sm"
              radius="lg"
              className={
                isExpanded
                  ? 'border border-default-300 dark:border-zinc-600 shadow-sm overflow-visible'
                  : 'border border-divider overflow-visible'
              }
            >
              <CardHeader
                className={
                  isExpanded
                    ? 'service-card-expanded-head flex items-center gap-2 flex-wrap px-4 py-3 rounded-t-large'
                    : 'flex items-center gap-2 flex-wrap px-4 py-3 rounded-xl hover:bg-content2/60 transition-colors'
                }
              >
                <button
                  type="button"
                  aria-expanded={isExpanded}
                  onClick={() => toggleServer(index)}
                  className="flex flex-1 items-center gap-2 min-w-0 text-left flex-wrap rounded-medium px-1 py-0.5 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-primary"
                >
                  <ChevronRight
                    className={`w-4 h-4 shrink-0 transition-transform duration-150 ${
                      isExpanded ? 'rotate-90 text-foreground' : 'text-default-400'
                    }`}
                  />
                  <TransportIcon
                    className={`w-4 h-4 shrink-0 transition-colors ${
                      isExpanded ? 'text-foreground' : 'text-default-500'
                    }`}
                  />
                  <h3
                    className={
                      isExpanded
                        ? 'text-[15px] font-bold text-foreground'
                        : 'text-sm font-semibold text-foreground'
                    }
                  >
                    {server.name || `MCP Server ${index + 1}`}
                  </h3>
                  <Chip size="sm" variant="flat" className="h-5 text-[11px]">
                    {server.type || 'stdio'}
                  </Chip>
                  {server.version && (
                    <Chip size="sm" variant="flat" className="h-5 text-[11px] font-mono">
                      {server.version}
                    </Chip>
                  )}
                  <Chip
                    size="sm"
                    variant="flat"
                    className="h-5 text-[11px] font-medium bg-default-100 text-default-700 dark:bg-zinc-800 dark:text-zinc-200"
                  >
                    {isWhitelist
                      ? `${t('gateway.whitelist_only', '仅允许白名单')} (${server.allowedTools?.length || 0})`
                      : t('gateway.expose_all_tools', '全部上游工具')}
                  </Chip>
                  {!isExpanded && summaryPreview && (
                    <span className="text-xs text-default-400 truncate max-w-[320px]">
                      {summaryPreview}
                    </span>
                  )}
                </button>

                <div className="flex items-center gap-1.5 shrink-0">
                  <Button size="sm" variant="flat" onPress={() => toggleServer(index)}>
                    {isExpanded ? t('capabilities.collapse', '收起') : t('capabilities.expand', '展开')}
                  </Button>
                  <Button
                    size="sm"
                    variant="light"
                    className="text-default-400 hover:text-danger hover:bg-danger-50 dark:hover:bg-danger/15"
                    startContent={<Trash2 className="w-3.5 h-3.5" />}
                    onPress={() => removeServer(index)}
                  >
                    {t('gateway.remove_server')}
                  </Button>
                </div>
              </CardHeader>

              {isExpanded && (
                <CardBody className="p-4 flex flex-col gap-5">
                  {/* 1. 基本信息与使用说明 */}
                  <div className="rounded-2xl border border-black/[0.05] bg-white dark:bg-zinc-900/60 p-4 flex flex-col gap-3">
                    <SectionHeading icon={<Terminal className="w-4 h-4" />} tone="lavender" title={t('gateway.basic_info', '基础信息')} />
                    <div className="grid grid-cols-1 md:grid-cols-2 lg:grid-cols-4 gap-3 items-start">
                      <Input
                        size="sm"
                        variant="bordered"
                        labelPlacement="outside"
                        maxLength={50}
                        label={t('gateway.server_name')}
                        placeholder={t('gateway.server_name_placeholder', '例如 demo-knowledge')}
                        description={t('gateway.server_name_limit', {
                          count: server.name?.length || 0,
                          max: 50,
                        })}
                        value={server.name || ''}
                        onValueChange={(val) => updateBasicField(index, 'name', val)}
                      />

                      <Select
                        size="sm"
                        variant="bordered"
                        labelPlacement="outside"
                        disallowEmptySelection
                        label={t('gateway.mcp_type')}
                        selectedKeys={[server.type || 'stdio']}
                        onSelectionChange={(keys) => {
                          const next = Array.from(keys)[0];
                          if (next !== undefined) {
                            updateBasicField(index, 'type', String(next));
                          }
                        }}
                      >
                        <SelectItem key="stdio">stdio</SelectItem>
                        <SelectItem key="sse">sse</SelectItem>
                        <SelectItem key="streamable-http">streamable-http</SelectItem>
                      </Select>

                      <Input
                        size="sm"
                        variant="bordered"
                        labelPlacement="outside"
                        label={t('gateway.service_version', '服务版本')}
                        placeholder="1.0.0"
                        value={server.version || ''}
                        onValueChange={(val) => updateBasicField(index, 'version', val)}
                      />

                      <Input
                        size="sm"
                        variant="bordered"
                        labelPlacement="outside"
                        label={t('gateway.description')}
                        placeholder={t('gateway.description_placeholder', '服务用途简述')}
                        value={server.description || ''}
                        onValueChange={(val) => updateBasicField(index, 'description', val)}
                      />
                    </div>

                    {isStdio && (
                      <div className="grid grid-cols-1 md:grid-cols-2 gap-3 items-end">
                        <Select
                          size="sm"
                          variant="bordered"
                          labelPlacement="outside"
                          disallowEmptySelection
                          label={t('gateway.startup_policy')}
                          selectedKeys={[server.policy || 'onDemand']}
                          onSelectionChange={(keys) => {
                            const next = Array.from(keys)[0];
                            if (next !== undefined) {
                              updateBasicField(index, 'policy', String(next));
                            }
                          }}
                        >
                          <SelectItem key="onDemand">{t('gateway.policy_on_demand')}</SelectItem>
                          <SelectItem key="onStart">{t('gateway.policy_on_start')}</SelectItem>
                        </Select>

                        <div className="pb-1.5">
                          <Switch
                            size="sm"
                            isSelected={Boolean(server.preinstalled)}
                            onValueChange={(checked) =>
                              updateBasicField(index, 'preinstalled', checked)
                            }
                          >
                            <span className="text-sm">{t('gateway.preinstalled')}</span>
                          </Switch>
                        </div>
                      </div>
                    )}

                    <div className="grid grid-cols-1 md:grid-cols-3 gap-3 items-start">
                      <Textarea
                        size="sm"
                        variant="bordered"
                        labelPlacement="outside"
                        className={
                          (server.instructions || '').trim() !== ''
                            ? 'md:col-span-2'
                            : 'md:col-span-3'
                        }
                        minRows={3}
                        label={t('gateway.service_instructions', '使用说明 (Instructions)')}
                        value={server.instructions || ''}
                        placeholder={t(
                          'gateway.mcp_instructions_placeholder',
                          '留空时自动透传上游 MCP Server 的 instructions；填写后可选择覆盖或追加到上游说明末尾',
                        )}
                        onValueChange={(val) => updateBasicField(index, 'instructions', val)}
                      />

                      {(server.instructions || '').trim() !== '' && (
                        <Select
                          size="sm"
                          variant="bordered"
                          labelPlacement="outside"
                          disallowEmptySelection
                          label={t('gateway.instructions_mode', '说明合并模式')}
                          selectedKeys={[server.instructionsMode || 'replace']}
                          onSelectionChange={(keys) => {
                            const next = Array.from(keys)[0];
                            if (next !== undefined) {
                              updateBasicField(index, 'instructionsMode', String(next));
                            }
                          }}
                        >
                          <SelectItem key="replace">
                            {t('gateway.instructions_mode_replace', '覆盖上游说明（默认）')}
                          </SelectItem>
                          <SelectItem key="append">
                            {t('gateway.instructions_mode_append', '追加到上游说明末尾')}
                          </SelectItem>
                        </Select>
                      )}
                    </div>

                    {probe?.result?.upstreamInstructions && (
                      <div className="space-y-1">
                        <div className="text-xs font-medium text-default-600">
                          {t('gateway.upstream_instructions_preview', '探测到的上游使用说明参考')}
                        </div>
                        <div className="p-3.5 rounded-xl border border-black/[0.05] bg-white dark:bg-zinc-800 text-xs text-default-600 whitespace-pre-wrap">
                          {probe.result.upstreamInstructions}
                        </div>
                      </div>
                    )}
                  </div>

                  {/* 2. 公共变量 (Config) */}
                  <div className="rounded-2xl border border-black/[0.05] bg-[#f7f7f9] dark:bg-zinc-900 p-4 flex flex-col gap-3">
                    <SectionHeading
                      icon={<SlidersHorizontal className="w-4 h-4" />}
                      tone="lime"
                      title={t('gateway.server_config_vars', '公共配置变量 (Config)')}
                      hint={t('gateway.mcp_config_vars_hint', '在 URL / Headers / Env 中通过 {{ .Config.key }} 引用，支持 {{ env "VAR" }}')}
                      actions={
                      <Button
                        size="sm"
                        variant="flat"
                        radius="full"
                        className="h-8 px-3 bg-white dark:bg-zinc-800 border border-black/[0.06] text-default-700 dark:text-zinc-200"
                        startContent={<Plus className="w-3.5 h-3.5" />}
                        onPress={() =>
                          addKeyValueEntry(index, 'config', ['baseUrl', 'apiKey', 'region'], 'key')
                        }
                      >
                        {t('gateway.add_config_var', '添加变量')}
                      </Button>
                      }
                    />

                    {Object.entries(server.config || {}).map(([cfgKey, cfgVal], cfgIdx) => (
                      <div key={cfgIdx} className="flex items-center gap-2">
                        <Input
                          size="sm"
                          variant="flat"
radius="lg"
className="flex-1"
classNames={{
  inputWrapper: 'bg-lavender-soft/70 border border-lavender/60 shadow-none',
  input: 'font-mono font-medium text-lavender-ink',
}}
                          aria-label={t('gateway.config_key_placeholder', '变量键名')}
                          placeholder={t('gateway.config_key_placeholder', '变量键名')}
                          value={cfgKey}
                          onValueChange={(val) =>
                            updateKeyValueMap(index, 'config', cfgIdx, 'key', val)
                          }
                        />
                        <Input
                          size="sm"
                          variant="bordered"
radius="lg"
className="flex-[2]"
classNames={{
  inputWrapper: 'bg-white dark:bg-zinc-800 border-[#8e8e96] shadow-none',
  input: 'font-mono text-foreground',
}}
                          aria-label={t('gateway.config_value_placeholder', '变量值或模板')}
                          placeholder={t('gateway.config_value_placeholder', '变量值或模板')}
                          value={String(cfgVal)}
                          onValueChange={(val) =>
                            updateKeyValueMap(index, 'config', cfgIdx, 'value', val)
                          }
                        />
                        <Button
                          isIconOnly
                          size="sm"
                          variant="light"
                          className="text-default-400 hover:text-danger hover:bg-danger-50 dark:hover:bg-danger/15"
                          aria-label={t('common.delete')}
                          onPress={() => removeKeyValueEntry(index, 'config', cfgIdx)}
                        >
                          <X className="w-4 h-4" />
                        </Button>
                      </div>
                    ))}
                  </div>

                  {/* 3. 连接与上游代理 */}
                  <div className="rounded-2xl border border-black/[0.05] bg-[#f7f7f9] dark:bg-zinc-900 p-4 flex flex-col gap-3">
                    <SectionHeading
                      icon={<Terminal className="w-4 h-4" />}
                      tone="lime"
                      title={isStdio
                        ? t('gateway.stdio_command_and_env', '启动命令与环境变量')
                        : t('gateway.connection_and_proxy', '连接与上游代理')}
                    />

                    {isStdio ? (
                      <>
                        <Input
                          size="sm"
                          variant="bordered"
                          labelPlacement="outside"
                          classNames={{ input: 'font-mono' }}
                          label={t('gateway.command')}
                          value={commandInputs[index] ?? ''}
                          placeholder="python3 /path/to/mcp_server.py"
                          onValueChange={(val) =>
                            setCommandInputs((prev) => ({ ...prev, [index]: val }))
                          }
                          onBlur={() =>
                            updateBasicField(index, 'command', commandInputs[index] || '')
                          }
                        />

                        <div className="flex flex-col gap-2">
                          <div className="flex items-center justify-between gap-2 flex-wrap">
                            <div>
                              <div className="text-xs font-semibold text-foreground">
                                {t('gateway.env_variables')}
                              </div>
                              <div className="text-xs text-default-500">
                                {t(
                                  'gateway.mcp_env_hint',
                                  '支持 {{ .Config.key }} 与 {{ .Request.Claims.* }}',
                                )}
                              </div>
                            </div>
                            <Button
                              size="sm"
                              variant="bordered"
                              className="bg-content1 dark:bg-content2 border-divider text-default-700 dark:text-zinc-200"
                              startContent={<Plus className="w-3.5 h-3.5" />}
                              onPress={() =>
                                addKeyValueEntry(
                                  index,
                                  'env',
                                  ['API_TOKEN', 'AUTH_TOKEN', 'OPENAI_API_KEY'],
                                  'ENV_VAR_',
                                )
                              }
                            >
                              {t('gateway.add_env_variable')}
                            </Button>
                          </div>

                          {Object.entries(server.env || {}).map(([envKey, envVal], envIdx) => (
                            <div key={envIdx} className="flex items-center gap-2">
                              <Input
                                size="sm"
                                variant="flat"
radius="lg"
className="flex-1"
classNames={{
  inputWrapper: 'bg-lavender-soft/70 border border-lavender/60 shadow-none',
  input: 'font-mono font-medium text-lavender-ink',
}}
                                aria-label={t('gateway.env_key')}
                                placeholder={t('gateway.env_key')}
                                value={envKey}
                                onValueChange={(val) =>
                                  updateKeyValueMap(index, 'env', envIdx, 'key', val)
                                }
                              />
                              <Input
                                size="sm"
                                variant="bordered"
radius="lg"
className="flex-[2]"
classNames={{
  inputWrapper: 'bg-white dark:bg-zinc-800 border-[#8e8e96] shadow-none',
  input: 'font-mono text-foreground',
}}
                                aria-label={t('gateway.env_value')}
                                placeholder={t('gateway.env_value')}
                                value={String(envVal)}
                                onValueChange={(val) =>
                                  updateKeyValueMap(index, 'env', envIdx, 'value', val)
                                }
                              />
                              <Button
                                isIconOnly
                                size="sm"
                                variant="light"
                                className="text-default-400 hover:text-danger hover:bg-danger-50 dark:hover:bg-danger/15"
                                aria-label={t('common.delete')}
                                onPress={() => removeKeyValueEntry(index, 'env', envIdx)}
                              >
                                <X className="w-4 h-4" />
                              </Button>
                            </div>
                          ))}
                        </div>
                      </>
                    ) : (
                      <>
                        <Input
                          size="sm"
                          variant="bordered"
                          labelPlacement="outside"
                          label={t('gateway.url')}
                          placeholder="https://mcp.example.com/mcp 或 {{ .Config.baseUrl }}/mcp"
                          description={t(
                            'gateway.mcp_url_hint',
                            '支持使用 {{ .Config.key }} 动态拼接上游地址',
                          )}
                          value={server.url || ''}
                          onValueChange={(val) => updateBasicField(index, 'url', val)}
                        />

                        <div className="flex flex-col gap-2">
                          <div className="flex items-center justify-between gap-2 flex-wrap">
                            <div>
                              <div className="text-xs font-semibold text-foreground">
                                {t('gateway.mcp_headers')}
                              </div>
                              <div className="text-xs text-default-500">
                                {t('gateway.mcp_headers_hint')}
                              </div>
                            </div>
                            <Button
                              size="sm"
                              variant="bordered"
                              className="bg-content1 dark:bg-content2 border-divider text-default-700 dark:text-zinc-200"
                              startContent={<Plus className="w-3.5 h-3.5" />}
                              onPress={() =>
                                addKeyValueEntry(
                                  index,
                                  'headers',
                                  ['Authorization', 'X-User-Id', 'X-Tenant-Id'],
                                  'X-Header-',
                                )
                              }
                            >
                              {t('gateway.add_header')}
                            </Button>
                          </div>

                          {Object.entries(server.headers || {}).map(([hdrKey, hdrVal], hdrIdx) => (
                            <div key={hdrIdx} className="flex items-center gap-2">
                              <Input
                                size="sm"
                                variant="flat"
radius="lg"
className="flex-1"
classNames={{
  inputWrapper: 'bg-lavender-soft/70 border border-lavender/60 shadow-none',
  input: 'font-mono font-medium text-lavender-ink',
}}
                                aria-label={t('gateway.header_name_placeholder')}
                                placeholder={t('gateway.header_name_placeholder')}
                                value={hdrKey}
                                onValueChange={(val) =>
                                  updateKeyValueMap(index, 'headers', hdrIdx, 'key', val)
                                }
                              />
                              <Input
                                size="sm"
                                variant="bordered"
radius="lg"
className="flex-[2]"
classNames={{
  inputWrapper: 'bg-white dark:bg-zinc-800 border-[#8e8e96] shadow-none',
  input: 'font-mono text-foreground',
}}
                                aria-label={t('gateway.header_value_placeholder')}
                                placeholder={t('gateway.header_value_placeholder')}
                                value={String(hdrVal)}
                                onValueChange={(val) =>
                                  updateKeyValueMap(index, 'headers', hdrIdx, 'value', val)
                                }
                              />
                              <Button
                                isIconOnly
                                size="sm"
                                variant="light"
                                className="text-default-400 hover:text-danger hover:bg-danger-50 dark:hover:bg-danger/15"
                                aria-label={t('common.delete')}
                                onPress={() => removeKeyValueEntry(index, 'headers', hdrIdx)}
                              >
                                <X className="w-4 h-4" />
                              </Button>
                            </div>
                          ))}
                        </div>

                        <div className="pt-3 border-t border-divider flex flex-col gap-3">
                          <Switch
                            size="sm"
                            isSelected={Boolean(server.proxy)}
                            onValueChange={(checked) => toggleProxy(index, checked)}
                          >
                            <span className="text-sm">
                              {t(
                                'gateway.enable_upstream_proxy',
                                '启用上游代理 (HTTP / SOCKS5)',
                              )}
                            </span>
                          </Switch>

                          {server.proxy && (
                            <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
                              <Select
                                size="sm"
                                variant="bordered"
                                labelPlacement="outside"
                                disallowEmptySelection
                                label={t('gateway.proxy_type')}
                                selectedKeys={[server.proxy.type || 'http']}
                                onSelectionChange={(keys) => {
                                  const tp = Array.from(keys)[0];
                                  if (tp !== undefined) {
                                    updateProxyField(index, 'type', String(tp));
                                  }
                                }}
                              >
                                <SelectItem key="http">http</SelectItem>
                                <SelectItem key="https">https</SelectItem>
                                <SelectItem key="socks5">socks5</SelectItem>
                                <SelectItem key="socks5h">socks5h</SelectItem>
                              </Select>
                              <Input
                                size="sm"
                                variant="bordered"
                                labelPlacement="outside"
                                label={t('gateway.proxy_host', '代理主机')}
                                placeholder="proxy.internal"
                                value={server.proxy.host || ''}
                                onValueChange={(val) => updateProxyField(index, 'host', val)}
                              />
                              <Input
                                size="sm"
                                type="number"
                                variant="bordered"
                                labelPlacement="outside"
                                label={t('gateway.proxy_port', '代理端口')}
                                placeholder="8080"
                                min={1}
                                max={65535}
                                value={server.proxy.port ? String(server.proxy.port) : ''}
                                onValueChange={(val) => updateProxyField(index, 'port', val)}
                              />
                            </div>
                          )}
                        </div>
                      </>
                    )}
                  </div>

                  {/* 4. 工具治理 (Allowed Tools & Tool Overrides) */}
                  <div className="rounded-2xl border border-black/[0.05] bg-[#f7f7f9] dark:bg-zinc-900 p-4 flex flex-col gap-3">
                    <SectionHeading
                      icon={<Wrench className="w-4 h-4" />}
                      tone="peach"
                      title={t('gateway.mcp_tool_governance', '工具治理 (Allowed Tools & Tool Overrides)')}
                      hint={isWhitelist
                        ? t('gateway.whitelist_summary', {
                            count: server.allowedTools?.length || 0,
                            defaultValue: `当前为白名单模式：仅暴露已勾选的 ${server.allowedTools?.length || 0} 个工具`,
                          })
                        : t('gateway.all_tools_summary', '当前暴露上游全部工具（仍可为指定工具配置描述/Schema/Annotations/Meta 覆盖）')}
                      actions={
                        <>
                        <Tabs
                          size="sm"
                          radius="full"
                          variant="solid"
                          aria-label={t('gateway.tool_exposure_mode', '工具暴露模式')}
                          selectedKey={isWhitelist ? 'whitelist' : 'all'}
                          classNames={{
                            tabList: 'bg-[#ebebf0] dark:bg-zinc-800 p-1 border-0',
                            cursor: 'bg-content1 dark:bg-zinc-700 shadow-sm',
                            tabContent:
                              'group-data-[selected=true]:text-foreground group-data-[selected=true]:font-semibold text-default-500',
                          }}
                          onSelectionChange={(k) =>
                            setExposureMode(index, String(k) === 'whitelist')
                          }
                        >
                          <Tab
                            key="all"
                            textValue={t('gateway.expose_all_tools', '全部上游工具')}
                            title={t('gateway.expose_all_tools', '全部上游工具')}
                          />
                          <Tab
                            key="whitelist"
                            textValue={t('gateway.whitelist_only', '仅允许白名单')}
                            title={t('gateway.whitelist_only', '仅允许白名单')}
                          />
                        </Tabs>

                        <Button
                          size="sm"
                          radius="full"
                          className="h-8 px-3.5 bg-[#18181b] text-white font-medium"
                          isLoading={Boolean(probe?.loading)}
                          startContent={
                            !probe?.loading ? <RefreshCw className="w-3.5 h-3.5" /> : undefined
                          }
                          onPress={() => handleProbe(index)}
                        >
                          {probe?.loading
                            ? t('gateway.probing_upstream', '探测中...')
                            : t('gateway.probe_upstream_tools', '探测上游工具')}
                        </Button>
                        </>
                      }
                    />

                    {probe?.error && (
                      <div className="flex items-start gap-2 rounded-medium border border-danger/30 bg-danger/10 px-3 py-2 text-xs text-danger">
                        <AlertCircle className="w-4 h-4 shrink-0 mt-0.5" />
                        <span>{probe.error}</span>
                      </div>
                    )}

                    {probe?.result?.warnings && probe.result.warnings.length > 0 && (
                      <div className="flex items-start gap-2 rounded-medium border border-warning/40 bg-warning/10 px-3 py-2 text-xs text-warning-700 dark:text-warning">
                        <AlertTriangle className="w-4 h-4 shrink-0 mt-0.5" />
                        <span>{probe.result.warnings.join(' ')}</span>
                      </div>
                    )}

                    <div className="flex items-center gap-2 flex-wrap">
                      <Input
                        size="sm"
                        variant="bordered"
                        isClearable
                        className="flex-1 min-w-[200px]"
                        aria-label={t('gateway.search_tools_placeholder', '筛选工具名称或描述...')}
                        placeholder={t('gateway.search_tools_placeholder', '筛选工具名称或描述...')}
                        value={toolSearch[index] || ''}
                        onValueChange={(val) =>
                          setToolSearch((prev) => ({ ...prev, [index]: val }))
                        }
                        onClear={() => setToolSearch((prev) => ({ ...prev, [index]: '' }))}
                        startContent={<Search className="w-3.5 h-3.5 text-default-400" />}
                      />

                      {isWhitelist && (
                        <div className="flex items-center gap-1.5 flex-1 min-w-[220px]">
                          <Input
                            size="sm"
                            variant="bordered"
                            className="flex-1"
                            aria-label={t('gateway.manual_tool_name_placeholder', '手动输入工具名...')}
                            placeholder={t(
                              'gateway.manual_tool_name_placeholder',
                              '手动输入工具名...',
                            )}
                            value={manualToolInputs[index] || ''}
                            onValueChange={(val) =>
                              setManualToolInputs((prev) => ({ ...prev, [index]: val }))
                            }
                            onKeyDown={(e) => {
                              if (e.key === 'Enter') {
                                e.preventDefault();
                                addManualTool(index);
                              }
                            }}
                          />
                          <Button
                            size="sm"
                            variant="bordered"
                            className="bg-content1 dark:bg-content2 border-divider text-default-700 dark:text-zinc-200"
                            onPress={() => addManualTool(index)}
                          >
                            {t('common.add')}
                          </Button>
                        </div>
                      )}

                      {isWhitelist && probedTools.length > 0 && (
                        <div className="flex items-center gap-1.5 shrink-0">
                          <Button
                            size="sm"
                            variant="bordered"
                            onPress={() =>
                              patchServer(index, (srv) => ({
                                ...srv,
                                allowedTools: probedTools.map((tool) => tool.name).filter(Boolean),
                              }))
                            }
                          >
                            {t('gateway.select_all_probed', '全选探测工具')}
                          </Button>
                          <Button
                            size="sm"
                            variant="bordered"
                            onPress={() =>
                              patchServer(index, (srv) => ({
                                ...srv,
                                allowedTools: [],
                              }))
                            }
                          >
                            {t('common.clear')}
                          </Button>
                        </div>
                      )}
                    </div>

                    {filteredToolNames.length === 0 ? (
                      <div className="p-4 rounded-medium border border-dashed border-divider bg-content1/50 text-center text-xs text-default-500">
                        {allToolNames.length === 0
                          ? t(
                              'gateway.no_probed_tools_hint',
                              '点击右上角「探测上游工具」拉取工具列表，或在白名单模式下手动添加工具名。',
                            )
                          : t('common.no_results')}
                      </div>
                    ) : (
                      <div className="space-y-2">
                        {filteredToolNames.map((toolName) => {
                          const upstreamTool = probedMap.get(toolName);
                          const ov = server.toolOverrides?.[toolName];
                          const hasOverride = Boolean(ov);
                          const isLocalOnly = Boolean(probe?.result) && !upstreamTool;
                          const toolKey = `${index}:${toolName}`;
                          const isToolExpanded = expandedTool === toolKey;
                          const effectiveDesc = ov?.description ?? upstreamTool?.description ?? '';

                          const schemaText =
                            schemaDrafts[toolKey] !== undefined
                              ? schemaDrafts[toolKey]
                              : formatJsonObject(ov?.inputSchema);
                          const metaText =
                            metaDrafts[toolKey] !== undefined
                              ? metaDrafts[toolKey]
                              : formatJsonObject(ov?.meta);

                          return (
                            <Card
                              key={toolName}
                              shadow="none"
                              className="border border-divider bg-content1 overflow-visible"
                            >
                              <CardBody className="p-3 flex flex-col gap-3">
                                <div className="flex items-center gap-2.5 flex-wrap">
                                  {isWhitelist && (
                                    <Checkbox
                                      size="sm"
                                      aria-label={`Allow ${toolName}`}
                                      isSelected={allowedSet.has(toolName)}
                                      onValueChange={(checked) =>
                                        toggleAllowedTool(index, toolName, checked)
                                      }
                                    />
                                  )}

                                  <div className="flex-1 min-w-[180px]">
                                    <div className="flex items-center gap-1.5 flex-wrap">
                                      <code className="text-sm font-semibold text-foreground font-mono">
                                        {toolName}
                                      </code>
                                      {hasOverride && (
                                        <Chip
                                          size="sm"
                                          variant="flat"
                                          color="primary"
                                          className="h-5 text-[11px]"
                                        >
                                          {t('gateway.tool_overridden', '已覆盖')}
                                        </Chip>
                                      )}
                                      {isLocalOnly && (
                                        <Chip
                                          size="sm"
                                          variant="flat"
                                          className="h-5 text-[11px]"
                                        >
                                          {t('gateway.tool_local_only', '仅本地配置')}
                                        </Chip>
                                      )}
                                    </div>
                                    {effectiveDesc && (
                                      <div className="text-xs text-default-500 mt-0.5 line-clamp-2">
                                        {effectiveDesc}
                                      </div>
                                    )}
                                  </div>

                                  <Button
                                    size="sm"
                                    variant={isToolExpanded ? 'solid' : 'flat'}
                                    color={isToolExpanded ? 'primary' : 'default'}
                                    startContent={<Pencil className="w-3.5 h-3.5" />}
                                    onPress={() => setExpandedTool(isToolExpanded ? null : toolKey)}
                                  >
                                    {isToolExpanded
                                      ? t('gateway.collapse_override', '收起覆盖')
                                      : t('gateway.configure_override', '覆盖配置')}
                                  </Button>
                                </div>

                                {isToolExpanded && (
                                  <>
                                    <Divider />
                                    <div className="flex flex-col gap-3">
                                      <Textarea
                                        size="sm"
                                        variant="bordered"
                                        labelPlacement="outside"
                                        minRows={2}
                                        label={t(
                                          'gateway.override_description',
                                          '描述覆盖 (Description)',
                                        )}
                                        value={ov?.description ?? ''}
                                        placeholder={
                                          upstreamTool?.description
                                            ? `${t('gateway.upstream_default', '上游原值')}: ${upstreamTool.description}`
                                            : t(
                                                'gateway.override_description_placeholder',
                                                '留空沿用上游工具描述',
                                              )
                                        }
                                        onValueChange={(val) =>
                                          updateToolOverride(index, toolName, (prev) => ({
                                            ...prev,
                                            description: val,
                                          }))
                                        }
                                      />

                                      <div className="flex flex-col gap-2">
                                        <div className="text-xs font-semibold text-foreground">
                                          {t('gateway.override_annotations', 'Annotations 覆盖')}
                                        </div>
                                        <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-3 gap-3">
                                          <Input
                                            size="sm"
                                            variant="bordered"
                                            labelPlacement="outside"
                                            label="title"
                                            placeholder={t('gateway.inherit_upstream', '沿用上游')}
                                            value={
                                              typeof ov?.annotations?.title === 'string'
                                                ? ov.annotations.title
                                                : ''
                                            }
                                            onValueChange={(val) => {
                                              updateToolOverride(index, toolName, (prev) => {
                                                const ann = { ...(prev.annotations || {}) };
                                                if (val === '') {
                                                  delete ann.title;
                                                } else {
                                                  ann.title = val;
                                                }
                                                return { ...prev, annotations: ann };
                                              });
                                            }}
                                          />

                                          {ANNOTATION_BOOL_KEYS.map((hintKey) => {
                                            const rawVal = ov?.annotations?.[hintKey];
                                            const selectVal =
                                              rawVal === true
                                                ? 'true'
                                                : rawVal === false
                                                  ? 'false'
                                                  : 'inherit';
                                            return (
                                              <Select
                                                key={hintKey}
                                                size="sm"
                                                variant="bordered"
                                                labelPlacement="outside"
                                                disallowEmptySelection
                                                label={hintKey}
                                                selectedKeys={[selectVal]}
                                                onSelectionChange={(keys) => {
                                                  const v = Array.from(keys)[0];
                                                  if (v === undefined) return;
                                                  updateToolOverride(index, toolName, (prev) => {
                                                    const ann = { ...(prev.annotations || {}) };
                                                    if (v === 'inherit') {
                                                      delete ann[hintKey];
                                                    } else {
                                                      ann[hintKey] = v === 'true';
                                                    }
                                                    return { ...prev, annotations: ann };
                                                  });
                                                }}
                                              >
                                                <SelectItem key="inherit">
                                                  {t('gateway.inherit_upstream', '沿用上游')}
                                                </SelectItem>
                                                <SelectItem key="true">true</SelectItem>
                                                <SelectItem key="false">false</SelectItem>
                                              </Select>
                                            );
                                          })}
                                        </div>
                                      </div>

                                      <div className="space-y-1.5">
                                        <div className="flex items-center justify-between gap-2 flex-wrap">
                                          <span className="text-xs font-medium text-foreground">
                                            {t(
                                              'gateway.override_input_schema',
                                              'Input Schema 覆盖 (JSON)',
                                            )}
                                          </span>
                                          <div className="flex items-center gap-1.5">
                                            {upstreamTool?.inputSchema && (
                                              <Button
                                                size="sm"
                                                variant="bordered"
                                                onPress={() => {
                                                  const formatted = JSON.stringify(
                                                    upstreamTool.inputSchema,
                                                    null,
                                                    2,
                                                  );
                                                  handleJsonOverrideChange(
                                                    index,
                                                    toolName,
                                                    'inputSchema',
                                                    formatted,
                                                  );
                                                }}
                                              >
                                                {t('gateway.copy_upstream_schema', '从上游复制 Schema')}
                                              </Button>
                                            )}
                                            {schemaText.trim() !== '' && (
                                              <Button
                                                size="sm"
                                                variant="bordered"
                                                onPress={() => {
                                                  try {
                                                    const parsed: unknown = JSON.parse(schemaText);
                                                    if (isPlainObject(parsed)) {
                                                      handleJsonOverrideChange(
                                                        index,
                                                        toolName,
                                                        'inputSchema',
                                                        JSON.stringify(parsed, null, 2),
                                                      );
                                                    }
                                                  } catch {
                                                    // Error message shown below textarea
                                                  }
                                                }}
                                              >
                                                {t('gateway.format_json', '格式化')}
                                              </Button>
                                            )}
                                          </div>
                                        </div>
                                        <Textarea
                                          size="sm"
                                          variant="bordered"
                                          minRows={5}
                                          classNames={{ input: 'font-mono text-xs' }}
                                          aria-label={t(
                                            'gateway.override_input_schema',
                                            'Input Schema 覆盖 (JSON)',
                                          )}
                                          placeholder={t(
                                            'gateway.override_schema_placeholder',
                                            '留空沿用上游 inputSchema；填写合法 JSON 对象则整体替换',
                                          )}
                                          value={schemaText}
                                          isInvalid={Boolean(schemaErrors[toolKey])}
                                          errorMessage={schemaErrors[toolKey]}
                                          onValueChange={(val) =>
                                            handleJsonOverrideChange(
                                              index,
                                              toolName,
                                              'inputSchema',
                                              val,
                                            )
                                          }
                                        />
                                      </div>

                                      <Textarea
                                        size="sm"
                                        variant="bordered"
                                        labelPlacement="outside"
                                        minRows={3}
                                        classNames={{ input: 'font-mono text-xs' }}
                                        label={t('gateway.override_meta', '_meta 覆盖 (JSON)')}
                                        placeholder={t(
                                          'gateway.override_meta_placeholder',
                                          '留空不追加 _meta；填写 JSON 对象将合并到 tools/list 与 tools/call 返回结果的 _meta',
                                        )}
                                        value={metaText}
                                        isInvalid={Boolean(metaErrors[toolKey])}
                                        errorMessage={metaErrors[toolKey]}
                                        onValueChange={(val) =>
                                          handleJsonOverrideChange(index, toolName, 'meta', val)
                                        }
                                      />

                                      {hasOverride && (
                                        <div className="flex justify-end">
                                          <Button
                                            size="sm"
                                            variant="light"
                                            className="text-default-500 hover:text-danger hover:bg-danger-50 dark:hover:bg-danger/15"
                                            onPress={() => resetToolOverride(index, toolName)}
                                          >
                                            {t('gateway.reset_tool_override', '恢复上游默认')}
                                          </Button>
                                        </div>
                                      )}
                                    </div>
                                  </>
                                )}
                              </CardBody>
                            </Card>
                          );
                        })}
                      </div>
                    )}
                  </div>
                </CardBody>
              )}
            </Card>
          );
        })
      )}

      {mcpServers.length > 0 && (
        <div>
          <Button
            size="sm"
            color="primary"
            variant="flat"
            startContent={<Plus className="w-4 h-4" />}
            onPress={addServer}
          >
            {t('gateway.add_mcp_server')}
          </Button>
        </div>
      )}
    </div>
  );
}
