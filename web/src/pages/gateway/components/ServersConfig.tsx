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
import {
  AlertCircle,
  ChevronRight,
  Info,
  Pencil,
  Plus,
  Search,
  Server,
  SlidersHorizontal,
  Trash2,
  Wrench,
  X,
} from 'lucide-react';
import { useMemo, useState } from 'react';
import { useTranslation } from 'react-i18next';

import { injectBenlaiClaimHeaders, isBenlaiClaimsEnabledForServer } from '../constants/benlaiClaims';

import { SectionHeading } from '@/components/SectionHeading';
import type {
  ArgConfig,
  Gateway,
  ItemsConfig,
  PropertyConfig,
  ProxyConfig,
  RouterConfig,
  ServerConfig,
  ToolConfig,
} from '@/types/gateway';

interface ServersConfigProps {
  parsedConfig: Gateway;
  updateConfig: (newData: Partial<Gateway>) => void;
}

type AnnotationBoolKey = 'readOnlyHint' | 'destructiveHint' | 'idempotentHint' | 'openWorldHint';

const ANNOTATION_BOOL_KEYS: AnnotationBoolKey[] = [
  'readOnlyHint',
  'destructiveHint',
  'idempotentHint',
  'openWorldHint',
];

const HTTP_METHODS = ['GET', 'POST', 'PUT', 'PATCH', 'DELETE'];

function methodPillClass(method: string | undefined): string {
  switch ((method || 'GET').toUpperCase()) {
    case 'POST':
      return 'bg-lime text-lime-ink';
    case 'PUT':
    case 'PATCH':
      return 'bg-peach text-peach-ink';
    case 'DELETE':
      return 'bg-danger-50 text-danger';
    default:
      return 'bg-lavender-soft text-lavender-ink';
  }
}


function isPlainObject(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function formatJsonObject(obj: Record<string, unknown> | undefined): string {
  if (!obj || Object.keys(obj).length === 0) return '';
  return JSON.stringify(obj, null, 2);
}

function cleanupServer(server: ServerConfig): ServerConfig {
  const next: ServerConfig = { ...server };
  if (!next.version?.trim()) delete next.version;
  if (!next.instructions?.trim()) delete next.instructions;
  if (next.config && Object.keys(next.config).length === 0) delete next.config;
  return next;
}

function cleanupTool(tool: ToolConfig): ToolConfig {
  const { headersOrder: _dropOrder, ...rest } = tool;
  const next: ToolConfig = { ...rest };
  if (!next.description?.trim()) delete next.description;
  if (next.headers && Object.keys(next.headers).length === 0) delete next.headers;
  if (next.inputSchema && Object.keys(next.inputSchema).length === 0) delete next.inputSchema;
  if (next.annotations && Object.keys(next.annotations).length === 0) delete next.annotations;
  if (next.meta && Object.keys(next.meta).length === 0) delete next.meta;
  return next;
}

interface PropertiesEditorProps {
  properties: Record<string, PropertyConfig> | undefined;
  onChange: (nextProperties: Record<string, PropertyConfig>) => void;
}

function PropertiesEditor({ properties, onChange }: PropertiesEditorProps) {
  const { t } = useTranslation();
  const entries = Object.entries(properties || {});

  const addProperty = () => {
    const existing = properties || {};
    let idx = entries.length + 1;
    while (Object.prototype.hasOwnProperty.call(existing, `property${idx}`)) {
      idx += 1;
    }
    onChange({
      ...existing,
      [`property${idx}`]: { type: 'string', description: '' },
    });
  };

  const updatePropertyEntry = (
    propIndex: number,
    updater: (key: string, val: PropertyConfig) => [string, PropertyConfig],
  ) => {
    const rebuilt: Record<string, PropertyConfig> = {};
    entries.forEach(([k, v], i) => {
      const [nk, nv] = i === propIndex ? updater(k, v) : [k, v];
      rebuilt[nk] = nv;
    });
    onChange(rebuilt);
  };

  const removePropertyEntry = (propIndex: number) => {
    const rebuilt: Record<string, PropertyConfig> = {};
    entries.forEach(([k, v], i) => {
      if (i !== propIndex) rebuilt[k] = v;
    });
    onChange(rebuilt);
  };

  return (
    <div className="flex flex-col gap-2.5">
      <div className="flex items-center justify-between gap-2">
        <span className="text-xs font-semibold text-foreground">
          {t('gateway.object_properties')}
        </span>
        <Button
          size="sm"
          variant="bordered"
          className="bg-content1 dark:bg-content2 border-divider text-default-700 dark:text-zinc-200"
          startContent={<Plus className="w-3.5 h-3.5" />}
          onPress={addProperty}
        >
          {t('gateway.add_property')}
        </Button>
      </div>

      {entries.map(([propName, propConfig], propIndex) => (
        <div
          key={propIndex}
          className="p-3 rounded-medium border border-divider bg-content1 flex flex-col gap-2.5"
        >
          <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
            <Input
              size="sm"
              variant="bordered"
              labelPlacement="outside"
              label={t('gateway.property_name')}
              placeholder={t('gateway.property_name_placeholder', '例如 query')}
              value={propName}
              onValueChange={(val) => updatePropertyEntry(propIndex, (_old, v) => [val, v])}
            />
            <Select
              size="sm"
              variant="bordered"
              labelPlacement="outside"
              disallowEmptySelection
              label={t('gateway.property_type')}
              selectedKeys={[propConfig?.type || 'string']}
              onSelectionChange={(keys) => {
                const nextType = Array.from(keys)[0];
                if (nextType !== undefined) {
                  updatePropertyEntry(propIndex, (k, val) => [
                    k,
                    { ...val, type: String(nextType) },
                  ]);
                }
              }}
            >
              <SelectItem key="string">{t('gateway.type_string')}</SelectItem>
              <SelectItem key="number">{t('gateway.type_number')}</SelectItem>
              <SelectItem key="boolean">{t('gateway.type_boolean')}</SelectItem>
            </Select>
          </div>
          <div className="flex items-end gap-2">
            <Input
              size="sm"
              variant="bordered"
              labelPlacement="outside"
              label={t('gateway.property_description')}
              placeholder={t('gateway.property_description_placeholder', '字段说明')}
              className="flex-1"
              value={propConfig?.description || ''}
              onValueChange={(val) =>
                updatePropertyEntry(propIndex, (k, v) => [k, { ...v, description: val }])
              }
            />
            <Button
              isIconOnly
              size="sm"
              variant="light"
              className="text-default-400 hover:text-danger hover:bg-danger-50 dark:hover:bg-danger/15"
              aria-label={t('common.delete')}
              onPress={() => removePropertyEntry(propIndex)}
            >
              <X className="w-4 h-4" />
            </Button>
          </div>
        </div>
      ))}
    </div>
  );
}

export function ServersConfig({ parsedConfig, updateConfig }: ServersConfigProps) {
  const { t } = useTranslation();
  const servers = useMemo(() => parsedConfig?.servers || [], [parsedConfig?.servers]);
  const tools = useMemo(() => parsedConfig?.tools || [], [parsedConfig?.tools]);

  const [toolSearch, setToolSearch] = useState<Record<number, string>>({});
  const [toolFilter, setToolFilter] = useState<Record<number, 'all' | 'enabled'>>({});
  const [expandedServers, setExpandedServers] = useState<Record<number, boolean>>({});
  const [expandedTool, setExpandedTool] = useState<string | null>(null);
  const [advancedOpen, setAdvancedOpen] = useState<Record<string, boolean>>({});
  const [metaDrafts, setMetaDrafts] = useState<Record<number, string>>({});
  const [metaErrors, setMetaErrors] = useState<Record<number, string>>({});

  const isServerExpanded = (idx: number) =>
    expandedServers[idx] ?? (servers.length <= 1 || idx === 0);

  const toggleServer = (idx: number) => {
    const next = !isServerExpanded(idx);
    setExpandedServers((prev) => ({ ...prev, [idx]: next }));
  };

  const setAllExpanded = (expanded: boolean) => {
    const next: Record<number, boolean> = {};
    for (let i = 0; i < servers.length; i += 1) {
      next[i] = expanded;
    }
    setExpandedServers(next);
  };

  const toolNamesSet = useMemo(() => {
    const s = new Set<string>();
    for (const tool of tools) {
      if (tool.name) s.add(tool.name);
    }
    return s;
  }, [tools]);

  const duplicateNamesSet = useMemo(() => {
    const counts = new Map<string, number>();
    for (const tool of tools) {
      if (!tool.name) continue;
      counts.set(tool.name, (counts.get(tool.name) || 0) + 1);
    }
    const dups = new Set<string>();
    for (const [name, cnt] of counts) {
      if (cnt > 1) dups.add(name);
    }
    return dups;
  }, [tools]);

  const sharedCountMap = useMemo(() => {
    const counts = new Map<string, number>();
    for (const srv of servers) {
      const seen = new Set(srv.allowedTools || []);
      for (const name of seen) {
        counts.set(name, (counts.get(name) || 0) + 1);
      }
    }
    return counts;
  }, [servers]);

  const commitServers = (nextServers: ServerConfig[], extra?: Partial<Gateway>) => {
    updateConfig({
      servers: nextServers.map(cleanupServer),
      ...extra,
    });
  };

  const commitTools = (nextTools: ToolConfig[], extra?: Partial<Gateway>) => {
    updateConfig({
      tools: nextTools.map(cleanupTool),
      ...extra,
    });
  };

  const commitBoth = (nextTools: ToolConfig[], nextServers: ServerConfig[]) => {
    updateConfig({
      tools: nextTools.map(cleanupTool),
      servers: nextServers.map(cleanupServer),
    });
  };

  const updateServerField = (
    serverIndex: number,
    field: 'name' | 'description' | 'version' | 'instructions',
    value: string,
  ) => {
    const target = servers[serverIndex];
    if (!target) return;
    const oldName = target.name;
    const nextServers = servers.map((s, i) =>
      i === serverIndex ? { ...s, [field]: value } : s,
    );

    if (field === 'name' && oldName !== value && parsedConfig.routers) {
      const updatedRouters = parsedConfig.routers.map((router: RouterConfig) =>
        router.server === oldName ? { ...router, server: value } : router,
      );
      commitServers(nextServers, { routers: updatedRouters });
    } else {
      commitServers(nextServers);
    }
  };

  const addConfigVar = (serverIndex: number) => {
    const server = servers[serverIndex];
    if (!server) return;
    const cfg = { ...(server.config || {}) };
    let idx = 1;
    while (Object.prototype.hasOwnProperty.call(cfg, `key${idx}`)) {
      idx += 1;
    }
    cfg[`key${idx}`] = '';
    commitServers(servers.map((s, i) => (i === serverIndex ? { ...s, config: cfg } : s)));
  };

  const updateConfigVar = (
    serverIndex: number,
    entryIndex: number,
    field: 'key' | 'value',
    value: string,
  ) => {
    const server = servers[serverIndex];
    if (!server) return;
    const entries = Object.entries(server.config || {});
    if (entryIndex < 0 || entryIndex >= entries.length) return;
    entries[entryIndex] =
      field === 'key' ? [value, entries[entryIndex][1]] : [entries[entryIndex][0], value];
    const nextCfg: Record<string, string> = {};
    for (const [k, v] of entries) {
      nextCfg[k] = v;
    }
    commitServers(servers.map((s, i) => (i === serverIndex ? { ...s, config: nextCfg } : s)));
  };

  const removeConfigVar = (serverIndex: number, entryIndex: number) => {
    const server = servers[serverIndex];
    if (!server) return;
    const entries = Object.entries(server.config || {});
    entries.splice(entryIndex, 1);
    const nextCfg: Record<string, string> = {};
    for (const [k, v] of entries) {
      nextCfg[k] = v;
    }
    commitServers(servers.map((s, i) => (i === serverIndex ? { ...s, config: nextCfg } : s)));
  };

  const addServer = (attachExistingTools = false) => {
    let defaultName = servers.length === 0 ? parsedConfig.name || '' : '';
    if (defaultName && servers.some((s) => s.name === defaultName)) {
      defaultName = '';
    }
    const attached = attachExistingTools ? tools.map((tl) => tl.name).filter(Boolean) : [];
    const newServer: ServerConfig = {
      name: defaultName,
      description: '',
      allowedTools: attached,
    };
    setExpandedServers((prev) => ({ ...prev, [servers.length]: true }));
    commitServers([...servers, newServer]);
  };

  const removeServer = (serverIndex: number) => {
    setExpandedTool(null);
    setExpandedServers((prev) => {
      const next: Record<number, boolean> = {};
      for (const [k, v] of Object.entries(prev)) {
        const idx = Number(k);
        if (idx < serverIndex) next[idx] = v;
        else if (idx > serverIndex) next[idx - 1] = v;
      }
      return next;
    });
    commitServers(servers.filter((_, i) => i !== serverIndex));
  };

  const toggleAllowedTool = (serverIndex: number, toolName: string, checked: boolean) => {
    if (!toolName) return;
    const targetServer = servers[serverIndex];
    const nextServers = servers.map((srv, i) => {
      if (i !== serverIndex) return srv;
      const current = srv.allowedTools || [];
      const nextAllowed = checked
        ? current.includes(toolName)
          ? current
          : [...current, toolName]
        : current.filter((n) => n !== toolName);
      return { ...srv, allowedTools: nextAllowed };
    });
    if (
      checked &&
      targetServer &&
      isBenlaiClaimsEnabledForServer(parsedConfig, targetServer.name)
    ) {
      const nextTools = tools.map((tl) =>
        tl.name === toolName
          ? { ...tl, headers: injectBenlaiClaimHeaders(tl.headers).headers }
          : tl,
      );
      commitBoth(nextTools, nextServers);
      return;
    }
    commitServers(nextServers);
  };

  const setServerAllowedTools = (serverIndex: number, nextAllowed: string[]) => {
    const targetServer = servers[serverIndex];
    const nextServers = servers.map((srv, i) =>
      i === serverIndex ? { ...srv, allowedTools: nextAllowed } : srv,
    );
    if (
      nextAllowed.length > 0 &&
      targetServer &&
      isBenlaiClaimsEnabledForServer(parsedConfig, targetServer.name)
    ) {
      const allowedSet = new Set(nextAllowed);
      const nextTools = tools.map((tl) =>
        allowedSet.has(tl.name)
          ? { ...tl, headers: injectBenlaiClaimHeaders(tl.headers).headers }
          : tl,
      );
      commitBoth(nextTools, nextServers);
      return;
    }
    commitServers(nextServers);
  };

  const addToolToServer = (serverIndex: number) => {
    let n = tools.length + 1;
    while (toolNamesSet.has(`tool_${n}`)) {
      n += 1;
    }
    const newName = `tool_${n}`;
    const targetServer = servers[serverIndex];
    const baseHeaders: Record<string, string> = { 'Content-Type': 'application/json' };
    const headers =
      targetServer && isBenlaiClaimsEnabledForServer(parsedConfig, targetServer.name)
        ? injectBenlaiClaimHeaders(baseHeaders).headers
        : baseHeaders;
    const newTool: ToolConfig = {
      name: newName,
      description: '',
      method: 'GET',
      endpoint: '',
      headers,
      args: [],
      requestBody: '',
      responseBody: '{{.Response.Body}}',
    };
    const nextTools = [...tools, newTool];
    const nextServers = servers.map((srv, i) => {
      if (i !== serverIndex) return srv;
      const current = srv.allowedTools || [];
      return {
        ...srv,
        allowedTools: current.includes(newName) ? current : [...current, newName],
      };
    });

    commitBoth(nextTools, nextServers);
    setToolFilter((prev) => ({ ...prev, [serverIndex]: 'all' }));
    setToolSearch((prev) => ({ ...prev, [serverIndex]: '' }));
    setExpandedTool(`${serverIndex}:${nextTools.length - 1}`);
  };

  const patchTool = (toolIndex: number, updater: (prev: ToolConfig) => ToolConfig) => {
    const nextTools = tools.map((tl, i) => (i === toolIndex ? updater(tl) : tl));
    commitTools(nextTools);
  };

  const renameTool = (toolIndex: number, newName: string) => {
    const target = tools[toolIndex];
    if (!target) return;
    const oldName = target.name || '';
    const nextTools = tools.map((tl, i) => (i === toolIndex ? { ...tl, name: newName } : tl));

    const oldNameSharedElsewhere = tools.some(
      (tl, i) => i !== toolIndex && (tl.name || '') === oldName,
    );

    if (oldName !== newName && !oldNameSharedElsewhere) {
      const nextServers = servers.map((srv) => {
        const current = srv.allowedTools || [];
        if (!current.includes(oldName)) return srv;
        const mapped = current.map((n) => (n === oldName ? newName : n));
        const deduped: string[] = [];
        for (const item of mapped) {
          if (!deduped.includes(item)) deduped.push(item);
        }
        return { ...srv, allowedTools: deduped };
      });
      commitBoth(nextTools, nextServers);
    } else {
      commitTools(nextTools);
    }
  };

  const deleteTool = (toolIndex: number) => {
    const targetName = tools[toolIndex]?.name || '';
    const nextTools = tools.filter((_, i) => i !== toolIndex);
    const stillExists = targetName !== '' && nextTools.some((tl) => tl.name === targetName);

    setExpandedTool(null);
    setMetaDrafts({});
    setMetaErrors({});
    setAdvancedOpen({});

    if (targetName && !stillExists) {
      const nextServers = servers.map((srv) => ({
        ...srv,
        allowedTools: (srv.allowedTools || []).filter((n) => n !== targetName),
      }));
      commitBoth(nextTools, nextServers);
    } else {
      commitTools(nextTools);
    }
  };

  const addToolHeader = (toolIndex: number) => {
    patchTool(toolIndex, (tool) => {
      const headers = { ...(tool.headers || {}) };
      const existing = Object.keys(headers);
      const common = ['Content-Type', 'Authorization', 'Accept', 'X-API-Key'];
      let newKey = common.find((k) => !existing.includes(k)) || '';
      if (!newKey) {
        let count = 1;
        while (existing.includes(`X-Header-${count}`)) count += 1;
        newKey = `X-Header-${count}`;
      }
      headers[newKey] = '';
      return { ...tool, headers };
    });
  };

  const updateToolHeader = (
    toolIndex: number,
    entryIndex: number,
    part: 'key' | 'value',
    value: string,
  ) => {
    patchTool(toolIndex, (tool) => {
      const entries = Object.entries(tool.headers || {});
      if (entryIndex < 0 || entryIndex >= entries.length) return tool;
      entries[entryIndex] =
        part === 'key' ? [value, entries[entryIndex][1]] : [entries[entryIndex][0], value];
      const nextHeaders: Record<string, string> = {};
      for (const [k, v] of entries) {
        nextHeaders[k] = v;
      }
      return { ...tool, headers: nextHeaders };
    });
  };

  const removeToolHeader = (toolIndex: number, entryIndex: number) => {
    patchTool(toolIndex, (tool) => {
      const entries = Object.entries(tool.headers || {});
      entries.splice(entryIndex, 1);
      const nextHeaders: Record<string, string> = {};
      for (const [k, v] of entries) {
        nextHeaders[k] = v;
      }
      return { ...tool, headers: nextHeaders };
    });
  };

  const addToolArg = (toolIndex: number) => {
    patchTool(toolIndex, (tool) => ({
      ...tool,
      args: [
        ...(tool.args || []),
        {
          name: '',
          position: 'body',
          required: false,
          type: 'string',
          description: '',
          default: '',
        },
      ],
    }));
  };

  const updateToolArg = (
    toolIndex: number,
    argIndex: number,
    updater: (prev: ArgConfig) => ArgConfig,
  ) => {
    patchTool(toolIndex, (tool) => ({
      ...tool,
      args: (tool.args || []).map((a, i) => (i === argIndex ? updater(a) : a)),
    }));
  };

  const removeToolArg = (toolIndex: number, argIndex: number) => {
    patchTool(toolIndex, (tool) => ({
      ...tool,
      args: (tool.args || []).filter((_, i) => i !== argIndex),
    }));
  };

  const toggleToolProxy = (toolIndex: number, enabled: boolean) => {
    patchTool(toolIndex, (tool) => {
      if (enabled) {
        return {
          ...tool,
          proxy: tool.proxy || { type: 'http', host: '', port: 8080 },
        };
      }
      const { proxy: _removed, ...rest } = tool;
      return rest;
    });
  };

  const updateToolProxyField = (
    toolIndex: number,
    field: keyof ProxyConfig,
    value: string,
  ) => {
    patchTool(toolIndex, (tool) => {
      const current: ProxyConfig = tool.proxy || { type: 'http', host: '', port: 8080 };
      return {
        ...tool,
        proxy: {
          ...current,
          [field]: field === 'port' ? Number(value) || 0 : value,
        },
      };
    });
  };

  const handleMetaChange = (toolIndex: number, text: string) => {
    setMetaDrafts((prev) => ({ ...prev, [toolIndex]: text }));
    if (text.trim() === '') {
      setMetaErrors((prev) => {
        const next = { ...prev };
        delete next[toolIndex];
        return next;
      });
      patchTool(toolIndex, (tool) => {
        const { meta: _removed, ...rest } = tool;
        return rest;
      });
      return;
    }

    try {
      const parsed: unknown = JSON.parse(text);
      if (!isPlainObject(parsed)) {
        setMetaErrors((prev) => ({
          ...prev,
          [toolIndex]: t('gateway.json_object_required', '必须是 JSON 对象 ({ ... })'),
        }));
        return;
      }
      setMetaErrors((prev) => {
        const next = { ...prev };
        delete next[toolIndex];
        return next;
      });
      patchTool(toolIndex, (tool) => ({ ...tool, meta: parsed }));
    } catch (e) {
      setMetaErrors((prev) => ({
        ...prev,
        [toolIndex]: e instanceof Error ? e.message : t('gateway.invalid_json', 'JSON 格式错误'),
      }));
    }
  };

  return (
    <div className="space-y-4">
      {servers.length === 0 && tools.length > 0 && (
        <Card shadow="none" className="border border-warning/40 bg-warning/10">
          <CardBody className="flex flex-row items-center justify-between gap-3 flex-wrap p-3.5">
            <div className="flex items-center gap-2 text-sm text-foreground">
              <Info className="w-4 h-4 text-warning shrink-0" />
              <span>
                {t('gateway.unattached_tools_notice', {
                  count: tools.length,
                  defaultValue: `检测到 ${tools.length} 个尚未绑定到 HTTP 服务的工具定义，可创建服务并一键关联。`,
                })}
              </span>
            </div>
            <Button
              size="sm"
              color="primary"
              startContent={<Plus className="w-3.5 h-3.5" />}
              onPress={() => addServer(true)}
            >
              {t('gateway.create_server_with_tools', '创建 HTTP 服务并关联')}
            </Button>
          </CardBody>
        </Card>
      )}

      {servers.length >= 2 && (
        <div className="flex justify-end gap-2">
          <Button size="sm" variant="flat" radius="full" className="h-8 px-3 bg-default-100 text-default-600" onPress={() => setAllExpanded(true)}>
            {t('gateway.expand_all', '全部展开')}
          </Button>
          <Button size="sm" variant="flat" radius="full" className="h-8 px-3 bg-default-100 text-default-600" onPress={() => setAllExpanded(false)}>
            {t('gateway.collapse_all', '全部收起')}
          </Button>
        </div>
      )}

      {servers.length === 0 ? (
        <div className="flex flex-col items-center justify-center gap-3 p-8 rounded-xl border border-dashed border-divider bg-content2/30 text-center">
          <p className="text-sm text-default-500">
            {t('gateway.no_http_servers', '尚未配置 HTTP 服务')}
          </p>
          <Button
            size="sm"
            color="primary"
            startContent={<Plus className="w-4 h-4" />}
            onPress={() => addServer(false)}
          >
            {t('gateway.add_server')}
          </Button>
        </div>
      ) : (
        servers.map((server, serverIndex) => {
          const allowedSet = new Set(server.allowedTools || []);
          const unresolvedAllowed = (server.allowedTools || []).filter(
            (n) => n && !toolNamesSet.has(n),
          );
          const enabledDefinedCount = tools.filter(
            (tl) => tl.name && allowedSet.has(tl.name),
          ).length;

          const q = (toolSearch[serverIndex] || '').trim().toLowerCase();
          const filterMode = toolFilter[serverIndex] || 'all';
          const visibleTools = tools
            .map((tool, toolIndex) => ({ tool, toolIndex }))
            .filter(({ tool }) => {
              if (filterMode === 'enabled' && (!tool.name || !allowedSet.has(tool.name))) {
                return false;
              }
              if (!q) return true;
              return (
                (tool.name || '').toLowerCase().includes(q) ||
                (tool.method || '').toLowerCase().includes(q) ||
                (tool.endpoint || '').toLowerCase().includes(q) ||
                (tool.description || '').toLowerCase().includes(q)
              );
            });

          const isExpanded = isServerExpanded(serverIndex);

          return (
            <Card
              key={serverIndex}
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
                  onClick={() => toggleServer(serverIndex)}
                  className="flex flex-1 items-center gap-2 min-w-0 text-left flex-wrap rounded-medium px-1 py-0.5 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-primary"
                >
                  <ChevronRight
                    className={`w-4 h-4 shrink-0 transition-transform duration-150 ${
                      isExpanded ? 'rotate-90 text-foreground' : 'text-default-400'
                    }`}
                  />
                  <Server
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
                    {server.name || `Server ${serverIndex + 1}`}
                  </h3>
                  {server.version && (
                    <Chip size="sm" variant="flat" className="h-5 text-[11px] font-mono">
                      {server.version}
                    </Chip>
                  )}
                  <Chip
                    size="sm"
                    variant="flat"
                    className="h-5 text-[11px] font-medium bg-success-50 text-success-600 dark:bg-success/15 dark:text-success"
                  >
                    {t('gateway.enabled_count_ratio', {
                      enabled: enabledDefinedCount,
                      total: tools.length,
                      defaultValue: `已启用 ${enabledDefinedCount} / ${tools.length}`,
                    })}
                  </Chip>
                  {!isExpanded && server.description && (
                    <span className="text-xs text-default-400 truncate max-w-[320px]">
                      {server.description}
                    </span>
                  )}
                </button>

                <div className="flex items-center gap-1.5 shrink-0">
                  <Button size="sm" variant="flat" onPress={() => toggleServer(serverIndex)}>
                    {isExpanded ? t('capabilities.collapse', '收起') : t('capabilities.expand', '展开')}
                  </Button>
                  <Button
                    size="sm"
                    variant="light"
                    className="text-default-400 hover:text-danger hover:bg-danger-50 dark:hover:bg-danger/15"
                    startContent={<Trash2 className="w-3.5 h-3.5" />}
                    onPress={() => removeServer(serverIndex)}
                  >
                    {t('gateway.remove_server')}
                  </Button>
                </div>
              </CardHeader>

              {isExpanded && (
                <CardBody className="p-4 flex flex-col gap-5">
                  {/* 1. 基本信息与使用说明 */}
                  <div className="rounded-2xl border border-black/[0.05] bg-white dark:bg-zinc-900/60 p-4 flex flex-col gap-3">
                    <SectionHeading
                      icon={<Server className="w-4 h-4" />}
                      tone="lavender"
                      title={t('gateway.basic_info', '基础信息')}
                    />
                    <div className="grid grid-cols-1 md:grid-cols-3 gap-3">
                      <Input
                        size="sm"
                        variant="bordered"
                        labelPlacement="outside"
                        label={t('gateway.server_name')}
                        placeholder={t('gateway.server_name_placeholder', '例如 notes-service')}
                        value={server.name || ''}
                        onValueChange={(val) => updateServerField(serverIndex, 'name', val)}
                      />
                      <Input
                        size="sm"
                        variant="bordered"
                        labelPlacement="outside"
                        label={t('gateway.service_version', '服务版本')}
                        placeholder="1.0.0"
                        value={server.version || ''}
                        onValueChange={(val) => updateServerField(serverIndex, 'version', val)}
                      />
                      <Input
                        size="sm"
                        variant="bordered"
                        labelPlacement="outside"
                        label={t('gateway.description')}
                        placeholder={t('gateway.description_placeholder', '服务用途简述')}
                        value={server.description || ''}
                        onValueChange={(val) => updateServerField(serverIndex, 'description', val)}
                      />
                    </div>
                    <Textarea
                      size="sm"
                      variant="bordered"
                      labelPlacement="outside"
                      minRows={3}
                      label={t('gateway.service_instructions', '使用说明 (Instructions)')}
                      value={server.instructions || ''}
                      placeholder={t(
                        'gateway.service_instructions_placeholder',
                        '供模型在 initialize / server/discover 时读取的服务级使用说明...',
                      )}
                      onValueChange={(val) => updateServerField(serverIndex, 'instructions', val)}
                    />
                  </div>

                  {/* 2. 公共配置变量 (Config) */}
                  <div className="rounded-2xl border border-black/[0.05] bg-[#f7f7f9] dark:bg-zinc-900 p-4 flex flex-col gap-3">
                    <SectionHeading
                      icon={<SlidersHorizontal className="w-4 h-4" />}
                      tone="lime"
                      title={t('gateway.server_config_vars', '公共配置变量 (Config)')}
                      hint={t(
                        'gateway.server_config_vars_hint',
                        '在工具或端点模板中通过 {{ .Config.key }} 引用，支持 {{ env "VAR" }}',
                      )}
                      actions={
                        <Button
                          size="sm"
                          variant="flat"
                          radius="full"
                          className="h-8 px-3 bg-white dark:bg-zinc-800 border border-black/[0.06] text-default-700 dark:text-zinc-200"
                          startContent={<Plus className="w-3.5 h-3.5" />}
                          onPress={() => addConfigVar(serverIndex)}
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
                            updateConfigVar(serverIndex, cfgIdx, 'key', val)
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
                            updateConfigVar(serverIndex, cfgIdx, 'value', val)
                          }
                        />
                        <Button
                          isIconOnly
                          size="sm"
                          variant="light"
                          className="text-default-400 hover:text-danger hover:bg-danger-50 dark:hover:bg-danger/15"
                          aria-label={t('common.delete')}
                          onPress={() => removeConfigVar(serverIndex, cfgIdx)}
                        >
                          <X className="w-4 h-4" />
                        </Button>
                      </div>
                    ))}
                  </div>

                  {/* 3. 工具配置 (HTTP Tools) */}
                  <div className="rounded-2xl border border-black/[0.05] bg-[#f7f7f9] dark:bg-zinc-900 p-4 flex flex-col gap-3">
                    <SectionHeading
                      icon={<Wrench className="w-4 h-4" />}
                      tone="peach"
                      title={t('gateway.http_tools_config', '工具配置 (HTTP Tools)')}
                      hint={t(
                        'gateway.http_tools_summary',
                        `已勾选并暴露 ${enabledDefinedCount} / ${tools.length} 个工具（取消勾选仅对当前服务隐藏，不删除工具定义）`,
                        { enabled: enabledDefinedCount, total: tools.length },
                      )}
                      badge={
                        <span className="inline-flex items-center h-5 px-2 rounded-full bg-lime text-lime-ink text-[11px] font-medium tabular-nums">
                          {enabledDefinedCount} / {tools.length}
                        </span>
                      }
                      actions={
                        <>
                        <Tabs
                          size="sm"
                          radius="full"
                          variant="solid"
                          aria-label={t('gateway.http_tools_config', '工具配置 (HTTP Tools)')}
                          selectedKey={filterMode}
                          classNames={{
                            tabList: 'bg-[#ebebf0] dark:bg-zinc-800 p-1 border-0',
                            cursor: 'bg-content1 dark:bg-zinc-700 shadow-sm',
                            tabContent:
                              'group-data-[selected=true]:text-foreground group-data-[selected=true]:font-semibold text-default-500',
                          }}
                          onSelectionChange={(k) =>
                            setToolFilter((prev) => ({
                              ...prev,
                              [serverIndex]: String(k) === 'enabled' ? 'enabled' : 'all',
                            }))
                          }
                        >
                          <Tab
                            key="all"
                            textValue={t('gateway.filter_all', '全部')}
                            title={t('gateway.filter_all', '全部')}
                          />
                          <Tab
                            key="enabled"
                            textValue={t('gateway.filter_enabled', '仅已启用')}
                            title={t('gateway.filter_enabled', '仅已启用')}
                          />
                        </Tabs>

                        <Button
                          size="sm"
                          radius="full"
                          className="h-8 px-3.5 bg-[#18181b] text-white font-medium"
                          startContent={<Plus className="w-3.5 h-3.5" />}
                          onPress={() => addToolToServer(serverIndex)}
                        >
                          {t('gateway.add_tool')}
                        </Button>
                        </>
                      }
                    />

                    {unresolvedAllowed.length > 0 && (
                      <div className="rounded-medium border border-danger/30 bg-danger/10 p-3 space-y-2">
                        <div className="flex items-center gap-1.5 text-xs font-semibold text-danger">
                          <AlertCircle className="w-4 h-4 shrink-0" />
                          <span>
                            {t(
                              'gateway.undefined_tool_ref',
                              '以下 allowedTools 引用在当前配置中未找到对应工具定义：',
                            )}
                          </span>
                        </div>
                        <div className="flex flex-wrap gap-1.5">
                          {unresolvedAllowed.map((missingName) => (
                            <Chip
                              key={missingName}
                              size="sm"
                              variant="flat"
                              color="danger"
                              onClose={() =>
                                setServerAllowedTools(
                                  serverIndex,
                                  (server.allowedTools || []).filter((n) => n !== missingName),
                                )
                              }
                            >
                              <span className="font-mono">{missingName}</span>
                            </Chip>
                          ))}
                        </div>
                      </div>
                    )}

                    {tools.length > 0 && (
                      <div className="flex items-center gap-2 flex-wrap">
                        <Input
                          size="sm"
                          variant="bordered"
                          isClearable
                          className="flex-1 min-w-[220px]"
                          aria-label={t('gateway.search_tools_placeholder', '筛选工具名称或描述...')}
                          placeholder={t('gateway.search_tools_placeholder', '筛选工具名称或描述...')}
                          value={toolSearch[serverIndex] || ''}
                          onValueChange={(val) =>
                            setToolSearch((prev) => ({ ...prev, [serverIndex]: val }))
                          }
                          onClear={() =>
                            setToolSearch((prev) => ({ ...prev, [serverIndex]: '' }))
                          }
                          startContent={<Search className="w-3.5 h-3.5 text-default-400" />}
                        />
                        <div className="flex items-center gap-1.5 shrink-0">
                          <Button
                            size="sm"
                            variant="bordered"
                            onPress={() =>
                              setServerAllowedTools(serverIndex, Array.from(toolNamesSet))
                            }
                          >
                            {t('gateway.select_all', '全选')}
                          </Button>
                          <Button
                            size="sm"
                            variant="bordered"
                            onPress={() => setServerAllowedTools(serverIndex, [])}
                          >
                            {t('common.clear')}
                          </Button>
                        </div>
                      </div>
                    )}

                    {visibleTools.length === 0 ? (
                      <div className="p-4 rounded-medium border border-dashed border-divider bg-content1/50 text-center text-xs text-default-500">
                        {tools.length === 0
                          ? t(
                              'gateway.no_http_tools_hint',
                              '点击右上角「添加工具」新建并自动启用 HTTP 接口工具，或通过 OpenAPI 导入生成。',
                            )
                          : t('common.no_results')}
                      </div>
                    ) : (
                      <div className="space-y-2">
                        {visibleTools.map(({ tool, toolIndex }) => {
                          const rowKey = `${serverIndex}:${toolIndex}`;
                          const isToolExpanded = expandedTool === rowKey;
                          const isAllowed = Boolean(tool.name && allowedSet.has(tool.name));
                          const sharedCount = tool.name ? sharedCountMap.get(tool.name) || 0 : 0;
                          const isDuplicateName = Boolean(
                            tool.name && duplicateNamesSet.has(tool.name),
                          );

                          const hasAdvancedData = Boolean(
                            tool.proxy ||
                              (tool.annotations && Object.keys(tool.annotations).length > 0) ||
                              (tool.meta && Object.keys(tool.meta).length > 0),
                          );
                          const isAdvancedOpen = advancedOpen[rowKey] ?? hasAdvancedData;

                          const metaText =
                            metaDrafts[toolIndex] !== undefined
                              ? metaDrafts[toolIndex]
                              : formatJsonObject(tool.meta);

                          return (
                            <Card
                              key={`${toolIndex}-${rowKey}`}
                              shadow="none"
                              className="border border-divider bg-content1 overflow-visible"
                            >
                              <CardBody className="p-3 flex flex-col gap-3">
                                <div className="flex items-center gap-2.5 flex-wrap">
                                  <Checkbox
                                    size="sm"
                                    isDisabled={!tool.name?.trim()}
                                    aria-label={`Allow ${tool.name || `tool ${toolIndex + 1}`}`}
                                    isSelected={isAllowed}
                                    onValueChange={(checked) =>
                                      toggleAllowedTool(serverIndex, tool.name, checked)
                                    }
                                  />

                                  <div className="flex-1 min-w-[200px]">
                                    <div className="flex items-center gap-1.5 flex-wrap">
                                      <span className={`inline-flex items-center h-5 px-2 rounded-md text-[11px] font-semibold font-mono ${methodPillClass(tool.method)}`}>
                                        {tool.method || 'GET'}
                                      </span>
                                      <code className="text-sm font-semibold text-foreground font-mono">
                                        {tool.name || `Tool ${toolIndex + 1}`}
                                      </code>
                                      {sharedCount >= 2 && (
                                        <Chip
                                          size="sm"
                                          variant="flat"
                                          color="primary"
                                          className="h-5 text-[11px]"
                                        >
                                          {t('gateway.shared_by_servers', {
                                            count: sharedCount,
                                            defaultValue: `被 ${sharedCount} 个服务共享`,
                                          })}
                                        </Chip>
                                      )}
                                      {isDuplicateName && (
                                        <Chip
                                          size="sm"
                                          variant="flat"
                                          color="danger"
                                          className="h-5 text-[11px]"
                                        >
                                          {t('gateway.duplicate_tool_name', '工具名重复')}
                                        </Chip>
                                      )}
                                    </div>
                                    {tool.endpoint && (
                                      <code className="inline-block max-w-full text-[11px] font-mono text-lavender-ink bg-lavender-soft/60 px-1.5 py-0.5 rounded mt-1 break-all">
                                        {tool.endpoint}
                                      </code>
                                    )}
                                    {tool.description && (
                                      <p className="text-xs font-sans text-foreground/80 mt-1 line-clamp-2 leading-relaxed">
                                        {tool.description}
                                      </p>
                                    )}
                                  </div>

                                  <Button
                                    size="sm"
                                    variant={isToolExpanded ? 'solid' : 'flat'}
                                    color={isToolExpanded ? 'primary' : 'default'}
                                    startContent={<Pencil className="w-3.5 h-3.5" />}
                                    onPress={() => setExpandedTool(isToolExpanded ? null : rowKey)}
                                  >
                                    {isToolExpanded
                                      ? t('gateway.collapse_tool', '收起')
                                      : t('gateway.edit_tool', '编辑工具')}
                                  </Button>
                                </div>

                                {isToolExpanded && (
                                  <>
                                    <Divider />
                                    <div className="flex flex-col gap-4">
                                      {/* 工具基础与端点 */}
                                      <div className="grid grid-cols-1 md:grid-cols-2 gap-3">
                                        <Input
                                          size="sm"
                                          variant="bordered"
                                          labelPlacement="outside"
                                          label={t('gateway.tool_name')}
                                          placeholder={t('gateway.tool_name_placeholder', '例如 list_notes')}
                                          value={tool.name || ''}
                                          isInvalid={isDuplicateName}
                                          errorMessage={
                                            isDuplicateName
                                              ? t('gateway.duplicate_tool_name', '工具名重复')
                                              : undefined
                                          }
                                          onValueChange={(val) => renameTool(toolIndex, val)}
                                        />

                                        <Select
                                          size="sm"
                                          variant="bordered"
                                          labelPlacement="outside"
                                          disallowEmptySelection
                                          label={t('gateway.method')}
                                          selectedKeys={[tool.method || 'GET']}
                                          onSelectionChange={(keys) => {
                                            const m = Array.from(keys)[0];
                                            if (m !== undefined) {
                                              patchTool(toolIndex, (tl) => ({
                                                ...tl,
                                                method: String(m),
                                              }));
                                            }
                                          }}
                                        >
                                          {HTTP_METHODS.map((m) => (
                                            <SelectItem key={m}>{m}</SelectItem>
                                          ))}
                                        </Select>

                                        <Input
                                          size="sm"
                                          variant="bordered"
                                          labelPlacement="outside"
                                          className="md:col-span-2"
                                          label={t('gateway.endpoint')}
                                          placeholder="{{ .Config.baseUrl }}/users/{{ .Args.id }}"
                                          value={tool.endpoint || ''}
                                          onValueChange={(val) =>
                                            patchTool(toolIndex, (tl) => ({
                                              ...tl,
                                              endpoint: val,
                                            }))
                                          }
                                        />

                                        <Textarea
                                          size="sm"
                                          variant="bordered"
                                          labelPlacement="outside"
                                          className="md:col-span-2"
                                          minRows={2}
                                          label={t('gateway.description')}
                                          value={tool.description || ''}
                                          onValueChange={(val) =>
                                            patchTool(toolIndex, (tl) => ({
                                              ...tl,
                                              description: val,
                                            }))
                                          }
                                        />
                                      </div>

                                      {/* Headers */}
                                      <div className="rounded-medium border border-divider bg-default-100/60 dark:bg-zinc-800/50 p-3 flex flex-col gap-2.5">
                                        <div className="flex items-center justify-between gap-2">
                                          <span className="text-xs font-semibold text-foreground">
                                            {t('gateway.mcp_headers', '请求头 (Headers)')}
                                          </span>
                                          <Button
                                            size="sm"
                                            variant="bordered"
                                            className="bg-content1 dark:bg-content2 border-divider text-default-700 dark:text-zinc-200"
                                            startContent={<Plus className="w-3.5 h-3.5" />}
                                            onPress={() => addToolHeader(toolIndex)}
                                          >
                                            {t('gateway.add_header')}
                                          </Button>
                                        </div>

                                        {Object.entries(tool.headers || {}).map(
                                          ([hdrKey, hdrVal], hdrIdx) => (
                                            <div key={hdrIdx} className="flex items-center gap-2">
                                              <Input
                                                size="sm"
                                                variant="bordered"
                                                className="flex-1"
                                                aria-label={t('gateway.header_name_placeholder')}
                                                placeholder={t('gateway.header_name_placeholder')}
                                                value={hdrKey}
                                                onValueChange={(val) =>
                                                  updateToolHeader(toolIndex, hdrIdx, 'key', val)
                                                }
                                              />
                                              <Input
                                                size="sm"
                                                variant="bordered"
                                                className="flex-[2]"
                                                aria-label={t('gateway.header_value_placeholder')}
                                                placeholder={t('gateway.header_value_placeholder')}
                                                value={String(hdrVal)}
                                                onValueChange={(val) =>
                                                  updateToolHeader(toolIndex, hdrIdx, 'value', val)
                                                }
                                              />
                                              <Button
                                                isIconOnly
                                                size="sm"
                                                variant="light"
                                                className="text-default-400 hover:text-danger hover:bg-danger-50 dark:hover:bg-danger/15"
                                                aria-label={t('common.delete')}
                                                onPress={() => removeToolHeader(toolIndex, hdrIdx)}
                                              >
                                                <X className="w-4 h-4" />
                                              </Button>
                                            </div>
                                          ),
                                        )}
                                      </div>

                                      {/* 参数配置 (Args) */}
                                      <div className="rounded-medium border border-divider bg-default-100/60 dark:bg-zinc-800/50 p-3 flex flex-col gap-2.5">
                                        <div className="flex items-center justify-between gap-2">
                                          <span className="text-xs font-semibold text-foreground">
                                            {t('gateway.arguments_config')}
                                          </span>
                                          <Button
                                            size="sm"
                                            variant="bordered"
                                            className="bg-content1 dark:bg-content2 border-divider text-default-700 dark:text-zinc-200"
                                            startContent={<Plus className="w-3.5 h-3.5" />}
                                            onPress={() => addToolArg(toolIndex)}
                                          >
                                            {t('gateway.add_argument')}
                                          </Button>
                                        </div>

                                        {(tool.args || []).map((arg: ArgConfig, argIndex: number) => (
                                          <Card
                                            key={argIndex}
                                            shadow="none"
                                            className="border border-divider bg-content1 overflow-visible"
                                          >
                                            <CardBody className="p-3 flex flex-col gap-3">
                                              <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-3 items-end">
                                                <Input
                                                  size="sm"
                                                  variant="bordered"
                                                  labelPlacement="outside"
                                                  label={t('gateway.argument_name')}
                                                  placeholder={t('gateway.argument_name_placeholder', '参数名')}
                                                  value={arg.name || ''}
                                                  onValueChange={(val) =>
                                                    updateToolArg(toolIndex, argIndex, (a) => ({
                                                      ...a,
                                                      name: val,
                                                    }))
                                                  }
                                                />

                                                <Select
                                                  size="sm"
                                                  variant="bordered"
                                                  labelPlacement="outside"
                                                  disallowEmptySelection
                                                  label={t('gateway.argument_position')}
                                                  selectedKeys={[arg.position || 'body']}
                                                  onSelectionChange={(keys) => {
                                                    const pos = Array.from(keys)[0];
                                                    if (pos !== undefined) {
                                                      updateToolArg(toolIndex, argIndex, (a) => ({
                                                        ...a,
                                                        position: String(pos),
                                                      }));
                                                    }
                                                  }}
                                                >
                                                  <SelectItem key="body">
                                                    {t('gateway.position_body')}
                                                  </SelectItem>
                                                  <SelectItem key="query">
                                                    {t('gateway.position_query')}
                                                  </SelectItem>
                                                  <SelectItem key="path">
                                                    {t('gateway.position_path')}
                                                  </SelectItem>
                                                  <SelectItem key="header">
                                                    {t('gateway.position_header', '请求头')}
                                                  </SelectItem>
                                                  <SelectItem key="form-data">
                                                    {t('gateway.type_form_data')}
                                                  </SelectItem>
                                                </Select>

                                                <Select
                                                  size="sm"
                                                  variant="bordered"
                                                  labelPlacement="outside"
                                                  disallowEmptySelection
                                                  label={t('gateway.argument_type')}
                                                  selectedKeys={[arg.type || 'string']}
                                                  onSelectionChange={(keys) => {
                                                    const tp = Array.from(keys)[0];
                                                    if (tp !== undefined) {
                                                      updateToolArg(toolIndex, argIndex, (a) => ({
                                                        ...a,
                                                        type: String(tp),
                                                      }));
                                                    }
                                                  }}
                                                >
                                                  <SelectItem key="string">
                                                    {t('gateway.type_string')}
                                                  </SelectItem>
                                                  <SelectItem key="number">
                                                    {t('gateway.type_number')}
                                                  </SelectItem>
                                                  <SelectItem key="boolean">
                                                    {t('gateway.type_boolean')}
                                                  </SelectItem>
                                                  <SelectItem key="array">
                                                    {t('gateway.type_array')}
                                                  </SelectItem>
                                                  <SelectItem key="object">
                                                    {t('gateway.type_object')}
                                                  </SelectItem>
                                                </Select>

                                                <div className="pb-1">
                                                  <Checkbox
                                                    size="sm"
                                                    isSelected={Boolean(arg.required)}
                                                    onValueChange={(checked) =>
                                                      updateToolArg(toolIndex, argIndex, (a) => ({
                                                        ...a,
                                                        required: checked,
                                                      }))
                                                    }
                                                  >
                                                    <span className="text-sm">
                                                      {t('gateway.argument_required')}
                                                    </span>
                                                  </Checkbox>
                                                </div>

                                                <Input
                                                  size="sm"
                                                  variant="bordered"
                                                  labelPlacement="outside"
                                                  className="sm:col-span-2"
                                                  label={t('gateway.argument_description')}
                                                  placeholder={t('gateway.argument_description_placeholder', '参数说明')}
                                                  value={arg.description || ''}
                                                  onValueChange={(val) =>
                                                    updateToolArg(toolIndex, argIndex, (a) => ({
                                                      ...a,
                                                      description: val,
                                                    }))
                                                  }
                                                />

                                                <Input
                                                  size="sm"
                                                  variant="bordered"
                                                  labelPlacement="outside"
                                                  className="sm:col-span-2"
                                                  label={t('gateway.argument_default')}
                                                  placeholder={t('gateway.argument_default_placeholder', '默认值')}
                                                  value={arg.default || ''}
                                                  onValueChange={(val) =>
                                                    updateToolArg(toolIndex, argIndex, (a) => ({
                                                      ...a,
                                                      default: val,
                                                    }))
                                                  }
                                                />
                                              </div>

                                              {(arg.type === 'array' || arg.type === 'object') && (
                                                <div className="rounded-medium border border-divider bg-default-100/60 dark:bg-zinc-800/50 p-3 flex flex-col gap-2.5">
                                                  <div className="text-xs font-semibold text-foreground">
                                                    {arg.type === 'array'
                                                      ? t('gateway.array_items_config')
                                                      : t('gateway.object_properties_config')}
                                                  </div>

                                                  {arg.type === 'array' && (
                                                    <Select
                                                      size="sm"
                                                      variant="bordered"
                                                      labelPlacement="outside"
                                                      disallowEmptySelection
                                                      label={t('gateway.array_item_type')}
                                                      selectedKeys={[arg.items?.type || 'string']}
                                                      onSelectionChange={(keys) => {
                                                        const itemType = Array.from(keys)[0];
                                                        if (itemType !== undefined) {
                                                          updateToolArg(
                                                            toolIndex,
                                                            argIndex,
                                                            (a) => ({
                                                              ...a,
                                                              items: {
                                                                ...(a.items || { type: 'string' }),
                                                                type: String(itemType),
                                                              },
                                                            }),
                                                          );
                                                        }
                                                      }}
                                                    >
                                                      <SelectItem key="string">
                                                        {t('gateway.type_string')}
                                                      </SelectItem>
                                                      <SelectItem key="number">
                                                        {t('gateway.type_number')}
                                                      </SelectItem>
                                                      <SelectItem key="boolean">
                                                        {t('gateway.type_boolean')}
                                                      </SelectItem>
                                                      <SelectItem key="object">
                                                        {t('gateway.type_object')}
                                                      </SelectItem>
                                                    </Select>
                                                  )}

                                                  {(arg.type === 'object' ||
                                                    (arg.type === 'array' &&
                                                      arg.items?.type === 'object')) && (
                                                    <PropertiesEditor
                                                      properties={arg.items?.properties}
                                                      onChange={(nextProps) =>
                                                        updateToolArg(
                                                          toolIndex,
                                                          argIndex,
                                                          (a) => {
                                                            const items: ItemsConfig = {
                                                              type:
                                                                arg.type === 'array'
                                                                  ? 'object'
                                                                  : a.items?.type || 'object',
                                                              ...(a.items || {}),
                                                              properties: nextProps,
                                                            };
                                                            return { ...a, items };
                                                          },
                                                        )
                                                      }
                                                    />
                                                  )}
                                                </div>
                                              )}

                                              <div className="flex justify-end">
                                                <Button
                                                  size="sm"
                                                  variant="light"
                                                  className="text-default-400 hover:text-danger hover:bg-danger-50 dark:hover:bg-danger/15"
                                                  startContent={<Trash2 className="w-3.5 h-3.5" />}
                                                  onPress={() => removeToolArg(toolIndex, argIndex)}
                                                >
                                                  {t('gateway.remove_argument')}
                                                </Button>
                                              </div>
                                            </CardBody>
                                          </Card>
                                        ))}
                                      </div>

                                      {/* Request Body / Response Body */}
                                      <div className="grid grid-cols-1 md:grid-cols-2 gap-3">
                                        <Textarea
                                          size="sm"
                                          variant="bordered"
                                          labelPlacement="outside"
                                          minRows={4}
                                          classNames={{ input: 'font-mono text-xs' }}
                                          label={t('gateway.request_body')}
                                          placeholder={t('gateway.request_body_placeholder')}
                                          value={tool.requestBody || ''}
                                          onValueChange={(val) =>
                                            patchTool(toolIndex, (tl) => ({
                                              ...tl,
                                              requestBody: val,
                                            }))
                                          }
                                        />

                                        <Textarea
                                          size="sm"
                                          variant="bordered"
                                          labelPlacement="outside"
                                          minRows={4}
                                          classNames={{ input: 'font-mono text-xs' }}
                                          label={t('gateway.response_body')}
                                          placeholder={t('gateway.response_body_placeholder')}
                                          value={tool.responseBody || ''}
                                          onValueChange={(val) =>
                                            patchTool(toolIndex, (tl) => ({
                                              ...tl,
                                              responseBody: val,
                                            }))
                                          }
                                        />
                                      </div>

                                      {/* 可折叠高级设置 */}
                                      <div className="rounded-medium border border-divider bg-default-100/60 dark:bg-zinc-800/50 p-3 flex flex-col gap-3">
                                        <div className="flex items-center justify-between gap-2">
                                          <span className="text-xs font-semibold text-foreground">
                                            {t(
                                              'gateway.advanced_tool_settings',
                                              '高级设置（代理 / Annotations / _meta）',
                                            )}
                                          </span>
                                          <Button
                                            size="sm"
                                            variant="flat"
                                            startContent={<Wrench className="w-3.5 h-3.5" />}
                                            onPress={() =>
                                              setAdvancedOpen((prev) => ({
                                                ...prev,
                                                [rowKey]: !isAdvancedOpen,
                                              }))
                                            }
                                          >
                                            {isAdvancedOpen
                                              ? t('capabilities.collapse', '收起')
                                              : t('capabilities.expand', '展开')}
                                          </Button>
                                        </div>

                                        {isAdvancedOpen && (
                                          <div className="pt-3 border-t border-divider flex flex-col gap-4">
                                            <div className="flex flex-col gap-3">
                                              <Switch
                                                size="sm"
                                                isSelected={Boolean(tool.proxy)}
                                                onValueChange={(checked) =>
                                                  toggleToolProxy(toolIndex, checked)
                                                }
                                              >
                                                <span className="text-sm">
                                                  {t(
                                                    'gateway.enable_tool_proxy',
                                                    '启用单工具上游代理 (HTTP / SOCKS5)',
                                                  )}
                                                </span>
                                              </Switch>

                                              {tool.proxy && (
                                                <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
                                                  <Select
                                                    size="sm"
                                                    variant="bordered"
                                                    labelPlacement="outside"
                                                    disallowEmptySelection
                                                    label={t('gateway.proxy_type')}
                                                    selectedKeys={[tool.proxy.type || 'http']}
                                                    onSelectionChange={(keys) => {
                                                      const tp = Array.from(keys)[0];
                                                      if (tp !== undefined) {
                                                        updateToolProxyField(
                                                          toolIndex,
                                                          'type',
                                                          String(tp),
                                                        );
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
                                                    value={tool.proxy.host || ''}
                                                    onValueChange={(val) =>
                                                      updateToolProxyField(toolIndex, 'host', val)
                                                    }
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
                                                    value={
                                                      tool.proxy.port ? String(tool.proxy.port) : ''
                                                    }
                                                    onValueChange={(val) =>
                                                      updateToolProxyField(toolIndex, 'port', val)
                                                    }
                                                  />
                                                </div>
                                              )}
                                            </div>

                                            <div className="flex flex-col gap-2">
                                              <div className="text-xs font-semibold text-foreground">
                                                Annotations
                                              </div>
                                              <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-3 gap-3">
                                                <Input
                                                  size="sm"
                                                  variant="bordered"
                                                  labelPlacement="outside"
                                                  label="title"
                                                  placeholder={t('gateway.annotation_title_placeholder', '可读标题')}
                                                  value={
                                                    typeof tool.annotations?.title === 'string'
                                                      ? tool.annotations.title
                                                      : ''
                                                  }
                                                  onValueChange={(val) => {
                                                    patchTool(toolIndex, (tl) => {
                                                      const ann = { ...(tl.annotations || {}) };
                                                      if (val === '') {
                                                        delete ann.title;
                                                      } else {
                                                        ann.title = val;
                                                      }
                                                      return { ...tl, annotations: ann };
                                                    });
                                                  }}
                                                />

                                                {ANNOTATION_BOOL_KEYS.map((hintKey) => {
                                                  const rawVal = tool.annotations?.[hintKey];
                                                  const selectVal =
                                                    rawVal === true
                                                      ? 'true'
                                                      : rawVal === false
                                                        ? 'false'
                                                        : 'unset';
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
                                                        patchTool(toolIndex, (tl) => {
                                                          const ann = {
                                                            ...(tl.annotations || {}),
                                                          };
                                                          if (v === 'unset') {
                                                            delete ann[hintKey];
                                                          } else {
                                                            ann[hintKey] = v === 'true';
                                                          }
                                                          return { ...tl, annotations: ann };
                                                        });
                                                      }}
                                                    >
                                                      <SelectItem key="unset">
                                                        {t('gateway.annotation_default', '未设置')}
                                                      </SelectItem>
                                                      <SelectItem key="true">true</SelectItem>
                                                      <SelectItem key="false">false</SelectItem>
                                                    </Select>
                                                  );
                                                })}
                                              </div>
                                            </div>

                                            <Textarea
                                              size="sm"
                                              variant="bordered"
                                              labelPlacement="outside"
                                              minRows={3}
                                              classNames={{ input: 'font-mono text-xs' }}
                                              label="_meta (JSON)"
                                              placeholder='{"category": "user"}'
                                              value={metaText}
                                              isInvalid={Boolean(metaErrors[toolIndex])}
                                              errorMessage={metaErrors[toolIndex]}
                                              onValueChange={(val) =>
                                                handleMetaChange(toolIndex, val)
                                              }
                                            />
                                          </div>
                                        )}
                                      </div>

                                      <div className="flex items-center justify-between gap-2 flex-wrap">
                                        {sharedCount >= 2 ? (
                                          <span className="text-xs text-default-500">
                                            {t('gateway.shared_delete_warning', {
                                              count: sharedCount,
                                              defaultValue: `删除将同步移除 ${sharedCount} 个服务的引用。`,
                                            })}
                                          </span>
                                        ) : (
                                          <span />
                                        )}
                                        <Button
                                          size="sm"
                                          variant="light"
                                          className="text-default-400 hover:text-danger hover:bg-danger-50 dark:hover:bg-danger/15"
                                          startContent={<Trash2 className="w-3.5 h-3.5" />}
                                          onPress={() => deleteTool(toolIndex)}
                                        >
                                          {t('gateway.remove_tool')}
                                        </Button>
                                      </div>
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

      {servers.length > 0 && (
        <div>
          <Button
            size="sm"
            color="primary"
            variant="flat"
            startContent={<Plus className="w-4 h-4" />}
            onPress={() => addServer(false)}
          >
            {t('gateway.add_server')}
          </Button>
        </div>
      )}
    </div>
  );
}
