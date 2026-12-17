import { useMemo, useState } from 'react';
import { useTranslation } from 'react-i18next';

import { injectBenlaiClaimHeaders, isBenlaiClaimsEnabledForServer } from '../constants/benlaiClaims';

import LocalIcon from '@/components/LocalIcon';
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
    <div className="stack" style={{ gap: '8px' }}>
      <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', gap: '8px' }}>
        <span style={{ fontSize: '12px', fontWeight: 600 }}>{t('gateway.object_properties')}</span>
        <button
          type="button"
          className="small"
          style={{ flexShrink: 0, whiteSpace: 'nowrap' }}
          onClick={addProperty}
        >
          <LocalIcon icon="lucide:plus" width={13} height={13} />
          {t('gateway.add_property')}
        </button>
      </div>

      {entries.map(([propName, propConfig], propIndex) => (
        <div
          key={propIndex}
          style={{
            padding: '8px 10px',
            borderRadius: '6px',
            border: '1px solid var(--border)',
            background: 'var(--surface)',
            display: 'flex',
            flexDirection: 'column',
            gap: '8px',
          }}
        >
          <div className="form-grid">
            <label className="field">
              <span>{t('gateway.property_name')}</span>
              <input
                type="text"
                value={propName}
                onChange={(e) =>
                  updatePropertyEntry(propIndex, (_old, val) => [e.target.value, val])
                }
              />
            </label>
            <label className="field">
              <span>{t('gateway.property_type')}</span>
              <select
                value={propConfig?.type || 'string'}
                onChange={(e) =>
                  updatePropertyEntry(propIndex, (k, val) => [
                    k,
                    { ...val, type: e.target.value },
                  ])
                }
              >
                <option value="string">{t('gateway.type_string')}</option>
                <option value="number">{t('gateway.type_number')}</option>
                <option value="boolean">{t('gateway.type_boolean')}</option>
              </select>
            </label>
            <div className="field wide" style={{ flexDirection: 'row', alignItems: 'flex-end', gap: '8px' }}>
              <label className="field" style={{ flex: 1 }}>
                <span>{t('gateway.property_description')}</span>
                <input
                  type="text"
                  value={propConfig?.description || ''}
                  onChange={(e) =>
                    updatePropertyEntry(propIndex, (k, val) => [
                      k,
                      { ...val, description: e.target.value },
                    ])
                  }
                />
              </label>
              <button
                type="button"
                className="small danger icon"
                aria-label={t('common.delete')}
                onClick={() => removePropertyEntry(propIndex)}
              >
                ×
              </button>
            </div>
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
    commitServers(
      servers.map((s, i) => (i === serverIndex ? { ...s, config: cfg } : s)),
    );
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
    commitServers(
      servers.map((s, i) => (i === serverIndex ? { ...s, config: nextCfg } : s)),
    );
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
    commitServers(
      servers.map((s, i) => (i === serverIndex ? { ...s, config: nextCfg } : s)),
    );
  };

  const addServer = (attachExistingTools = false) => {
    let defaultName = servers.length === 0 ? parsedConfig.name || '' : '';
    if (defaultName && servers.some((s) => s.name === defaultName)) {
      defaultName = '';
    }
    const attached = attachExistingTools
      ? tools.map((tl) => tl.name).filter(Boolean)
      : [];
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
    const nextTools = tools.map((tl, i) =>
      i === toolIndex ? { ...tl, name: newName } : tl,
    );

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
    const stillExists =
      targetName !== '' && nextTools.some((tl) => tl.name === targetName);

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
    <div className="stack">
      {servers.length === 0 && tools.length > 0 && (
        <div className="alert info" style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', gap: '12px', flexWrap: 'wrap', marginBottom: 0 }}>
          <span>
            {t('gateway.unattached_tools_notice', {
              count: tools.length,
              defaultValue: `检测到 ${tools.length} 个尚未绑定到 HTTP 服务的工具定义，可创建服务并一键关联。`,
            })}
          </span>
          <button
            type="button"
            className="small primary"
            style={{ flexShrink: 0, whiteSpace: 'nowrap' }}
            onClick={() => addServer(true)}
          >
            <LocalIcon icon="lucide:plus" width={14} height={14} />
            {t('gateway.create_server_with_tools', '创建 HTTP 服务并关联')}
          </button>
        </div>
      )}

      {servers.length >= 2 && (
        <div style={{ display: 'flex', justifyContent: 'flex-end', gap: '8px' }}>
          <button
            type="button"
            className="small"
            style={{ whiteSpace: 'nowrap' }}
            onClick={() => setAllExpanded(true)}
          >
            {t('gateway.expand_all', '全部展开')}
          </button>
          <button
            type="button"
            className="small"
            style={{ whiteSpace: 'nowrap' }}
            onClick={() => setAllExpanded(false)}
          >
            {t('gateway.collapse_all', '全部收起')}
          </button>
        </div>
      )}

      {servers.length === 0 ? (
        <div className="empty">
          <p style={{ marginBottom: '10px' }}>
            {t('gateway.no_http_servers', '尚未配置 HTTP 服务')}
          </p>
          <button
            type="button"
            className="small primary"
            style={{ whiteSpace: 'nowrap' }}
            onClick={() => addServer(false)}
          >
            <LocalIcon icon="lucide:plus" width={15} height={15} />
            {t('gateway.add_server')}
          </button>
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
            <section
              key={serverIndex}
              className={`card service-card${isExpanded ? ' is-expanded' : ''}`}
            >
              <div className="card-head service-card-head">
                <button
                  type="button"
                  className="ghost service-card-toggle"
                  aria-expanded={isExpanded}
                  onClick={() => toggleServer(serverIndex)}
                >
                  <LocalIcon
                    icon="lucide:chevron-right"
                    width={15}
                    height={15}
                    className="service-card-chevron"
                  />
                  <LocalIcon
                    icon="lucide:server"
                    width={16}
                    height={16}
                    className="service-card-icon"
                  />
                  <h3 className="service-card-title">{server.name || `Server ${serverIndex + 1}`}</h3>
                  {server.version && <span className="chip">{server.version}</span>}
                  <span className="chip accent">
                    {t('gateway.enabled_count_ratio', {
                      enabled: enabledDefinedCount,
                      total: tools.length,
                      defaultValue: `已启用 ${enabledDefinedCount} / ${tools.length}`,
                    })}
                  </span>
                  {!isExpanded && server.description && (
                    <span
                      style={{
                        fontSize: '12px',
                        color: 'var(--muted)',
                        overflow: 'hidden',
                        textOverflow: 'ellipsis',
                        whiteSpace: 'nowrap',
                        maxWidth: '320px',
                      }}
                    >
                      {server.description}
                    </span>
                  )}
                </button>
                <div style={{ display: 'flex', alignItems: 'center', gap: '6px', flexShrink: 0 }}>
                  <button
                    type="button"
                    className="small"
                    style={{ whiteSpace: 'nowrap' }}
                    onClick={() => toggleServer(serverIndex)}
                  >
                    {isExpanded ? t('capabilities.collapse', '收起') : t('capabilities.expand', '展开')}
                  </button>
                  <button
                    type="button"
                    className="small danger"
                    style={{ whiteSpace: 'nowrap' }}
                    onClick={() => removeServer(serverIndex)}
                  >
                    <LocalIcon icon="lucide:trash-2" width={14} height={14} />
                    {t('gateway.remove_server')}
                  </button>
                </div>
              </div>

              {isExpanded && (
              <div className="stack service-card-body" style={{ gap: '16px' }}>
                {/* 1. 基本信息与使用说明 */}
                <div className="form-grid">
                  <label className="field">
                    <span>{t('gateway.server_name')}</span>
                    <input
                      type="text"
                      value={server.name || ''}
                      onChange={(e) => updateServerField(serverIndex, 'name', e.target.value)}
                    />
                  </label>
                  <label className="field">
                    <span>{t('gateway.service_version', '服务版本')}</span>
                    <input
                      type="text"
                      placeholder="1.0.0"
                      value={server.version || ''}
                      onChange={(e) => updateServerField(serverIndex, 'version', e.target.value)}
                    />
                  </label>
                  <label className="field">
                    <span>{t('gateway.description')}</span>
                    <input
                      type="text"
                      value={server.description || ''}
                      onChange={(e) => updateServerField(serverIndex, 'description', e.target.value)}
                    />
                  </label>
                  <label className="field wide">
                    <span>{t('gateway.service_instructions', '使用说明 (Instructions)')}</span>
                    <textarea
                      rows={3}
                      value={server.instructions || ''}
                      placeholder={t(
                        'gateway.service_instructions_placeholder',
                        '供模型在 initialize / server/discover 时读取的服务级使用说明...',
                      )}
                      onChange={(e) =>
                        updateServerField(serverIndex, 'instructions', e.target.value)
                      }
                    />
                  </label>
                </div>

                {/* 2. 公共配置变量 (Config) */}
                <div
                  style={{
                    padding: '12px',
                    borderRadius: '8px',
                    background: 'var(--surface-2)',
                    border: '1px solid var(--border)',
                    display: 'flex',
                    flexDirection: 'column',
                    gap: '10px',
                  }}
                >
                  <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', gap: '8px' }}>
                    <div>
                      <div style={{ fontSize: '13px', fontWeight: 600 }}>
                        {t('gateway.server_config_vars', '公共配置变量 (Config)')}
                      </div>
                      <div style={{ fontSize: '12px', color: 'var(--muted)' }}>
                        {t(
                          'gateway.server_config_vars_hint',
                          '在工具或端点模板中通过 {{ .Config.key }} 引用，支持 {{ env "VAR" }}',
                        )}
                      </div>
                    </div>
                    <button
                      type="button"
                      className="small"
                      style={{ flexShrink: 0, whiteSpace: 'nowrap' }}
                      onClick={() => addConfigVar(serverIndex)}
                    >
                      <LocalIcon icon="lucide:plus" width={14} height={14} />
                      {t('gateway.add_config_var', '添加变量')}
                    </button>
                  </div>

                  {Object.entries(server.config || {}).map(([cfgKey, cfgVal], cfgIdx) => (
                    <div key={cfgIdx} style={{ display: 'flex', gap: '8px', alignItems: 'center' }}>
                      <input
                        type="text"
                        aria-label={t('gateway.config_key_placeholder', '变量键名')}
                        placeholder={t('gateway.config_key_placeholder', '变量键名')}
                        value={cfgKey}
                        onChange={(e) => updateConfigVar(serverIndex, cfgIdx, 'key', e.target.value)}
                        style={{ flex: 1, minWidth: 0 }}
                      />
                      <input
                        type="text"
                        aria-label={t('gateway.config_value_placeholder', '变量值或模板')}
                        placeholder={t('gateway.config_value_placeholder', '变量值或模板')}
                        value={String(cfgVal)}
                        onChange={(e) =>
                          updateConfigVar(serverIndex, cfgIdx, 'value', e.target.value)
                        }
                        style={{ flex: 2, minWidth: 0 }}
                      />
                      <button
                        type="button"
                        className="small danger icon"
                        aria-label={t('common.delete')}
                        onClick={() => removeConfigVar(serverIndex, cfgIdx)}
                      >
                        ×
                      </button>
                    </div>
                  ))}
                </div>

                {/* 3. 工具配置 (HTTP Tools) */}
                <div
                  style={{
                    padding: '12px',
                    borderRadius: '8px',
                    background: 'var(--surface-2)',
                    border: '1px solid var(--border)',
                    display: 'flex',
                    flexDirection: 'column',
                    gap: '12px',
                  }}
                >
                  <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', flexWrap: 'wrap', gap: '8px' }}>
                    <div>
                      <div style={{ fontSize: '13px', fontWeight: 600 }}>
                        {t('gateway.http_tools_config', '工具配置 (HTTP Tools)')}
                      </div>
                      <div style={{ fontSize: '12px', color: 'var(--muted)' }}>
                        {t('gateway.http_tools_summary', {
                          enabled: enabledDefinedCount,
                          total: tools.length,
                          defaultValue: `已勾选并暴露 ${enabledDefinedCount} / ${tools.length} 个工具（取消勾选仅对当前服务隐藏，不删除工具定义）`,
                        })}
                      </div>
                    </div>

                    <div style={{ display: 'flex', alignItems: 'center', gap: '8px', flexWrap: 'wrap' }}>
                      <div className="segmented" role="group" aria-label={t('gateway.http_tools_config', '工具配置 (HTTP Tools)')}>
                        <button
                          type="button"
                          aria-pressed={filterMode === 'all'}
                          onClick={() =>
                            setToolFilter((prev) => ({ ...prev, [serverIndex]: 'all' }))
                          }
                        >
                          {t('gateway.filter_all', '全部')}
                        </button>
                        <button
                          type="button"
                          aria-pressed={filterMode === 'enabled'}
                          onClick={() =>
                            setToolFilter((prev) => ({ ...prev, [serverIndex]: 'enabled' }))
                          }
                        >
                          {t('gateway.filter_enabled', '仅已启用')}
                        </button>
                      </div>

                      <button
                        type="button"
                        className="small primary"
                        style={{ flexShrink: 0, whiteSpace: 'nowrap' }}
                        onClick={() => addToolToServer(serverIndex)}
                      >
                        <LocalIcon icon="lucide:plus" width={14} height={14} />
                        {t('gateway.add_tool')}
                      </button>
                    </div>
                  </div>

                  {unresolvedAllowed.length > 0 && (
                    <div className="alert" style={{ marginBottom: 0, display: 'flex', flexDirection: 'column', gap: '6px' }}>
                      <div style={{ fontSize: '12px', fontWeight: 600 }}>
                        {t('gateway.undefined_tool_ref', '以下 allowedTools 引用在当前配置中未找到对应工具定义：')}
                      </div>
                      <div className="chips">
                        {unresolvedAllowed.map((missingName) => (
                          <span key={missingName} className="chip">
                            <code>{missingName}</code>
                            <button
                              type="button"
                              className="ghost"
                              style={{ minHeight: '16px', padding: '0 2px', fontSize: '12px', lineHeight: 1 }}
                              aria-label={`Remove ${missingName}`}
                              onClick={() =>
                                setServerAllowedTools(
                                  serverIndex,
                                  (server.allowedTools || []).filter((n) => n !== missingName),
                                )
                              }
                            >
                              ×
                            </button>
                          </span>
                        ))}
                      </div>
                    </div>
                  )}

                  {tools.length > 0 && (
                    <div style={{ display: 'flex', gap: '8px', flexWrap: 'wrap', alignItems: 'center' }}>
                      <input
                        type="search"
                        aria-label={t('gateway.search_tools_placeholder', '筛选工具名称或描述...')}
                        placeholder={t('gateway.search_tools_placeholder', '筛选工具名称或描述...')}
                        value={toolSearch[serverIndex] || ''}
                        onChange={(e) =>
                          setToolSearch((prev) => ({ ...prev, [serverIndex]: e.target.value }))
                        }
                        style={{ flex: '1 1 220px', minWidth: 0 }}
                      />
                      <div style={{ display: 'flex', gap: '6px', flexShrink: 0 }}>
                        <button
                          type="button"
                          className="small"
                          style={{ whiteSpace: 'nowrap' }}
                          onClick={() =>
                            setServerAllowedTools(
                              serverIndex,
                              Array.from(toolNamesSet),
                            )
                          }
                        >
                          {t('gateway.select_all', '全选')}
                        </button>
                        <button
                          type="button"
                          className="small"
                          style={{ whiteSpace: 'nowrap' }}
                          onClick={() => setServerAllowedTools(serverIndex, [])}
                        >
                          {t('common.clear')}
                        </button>
                      </div>
                    </div>
                  )}

                  {visibleTools.length === 0 ? (
                    <div
                      style={{
                        padding: '14px',
                        borderRadius: '6px',
                        border: '1px dashed var(--border)',
                        textAlign: 'center',
                        fontSize: '12.5px',
                        color: 'var(--muted)',
                      }}
                    >
                      {tools.length === 0
                        ? t(
                            'gateway.no_http_tools_hint',
                            '点击右上角「添加工具」新建并自动启用 HTTP 接口工具，或通过 OpenAPI 导入生成。',
                          )
                        : t('common.no_results')}
                    </div>
                  ) : (
                    <div className="stack" style={{ gap: '8px' }}>
                      {visibleTools.map(({ tool, toolIndex }) => {
                        const rowKey = `${serverIndex}:${toolIndex}`;
                        const isExpanded = expandedTool === rowKey;
                        const isAllowed = Boolean(tool.name && allowedSet.has(tool.name));
                        const sharedCount = tool.name ? sharedCountMap.get(tool.name) || 0 : 0;
                        const isDuplicateName = Boolean(tool.name && duplicateNamesSet.has(tool.name));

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
                          <div
                            key={`${toolIndex}-${rowKey}`}
                            style={{
                              background: 'var(--surface)',
                              border: '1px solid var(--border)',
                              borderRadius: '8px',
                              padding: '10px 12px',
                              display: 'flex',
                              flexDirection: 'column',
                              gap: '10px',
                            }}
                          >
                            <div style={{ display: 'flex', alignItems: 'center', gap: '10px', flexWrap: 'wrap' }}>
                              <input
                                type="checkbox"
                                disabled={!tool.name?.trim()}
                                title={!tool.name?.trim() ? t('gateway.tool_name') : undefined}
                                aria-label={`Allow ${tool.name || `tool ${toolIndex + 1}`}`}
                                checked={isAllowed}
                                onChange={(e) =>
                                  toggleAllowedTool(serverIndex, tool.name, e.target.checked)
                                }
                              />

                              <div style={{ flex: 1, minWidth: '200px' }}>
                                <div style={{ display: 'flex', alignItems: 'center', gap: '6px', flexWrap: 'wrap' }}>
                                  <span className="chip">{tool.method || 'GET'}</span>
                                  <code style={{ fontWeight: 600 }}>
                                    {tool.name || `Tool ${toolIndex + 1}`}
                                  </code>
                                  {sharedCount >= 2 && (
                                    <span className="chip accent">
                                      {t('gateway.shared_by_servers', {
                                        count: sharedCount,
                                        defaultValue: `被 ${sharedCount} 个服务共享`,
                                      })}
                                    </span>
                                  )}
                                  {isDuplicateName && (
                                    <span className="chip" style={{ color: 'var(--critical-ink)' }}>
                                      {t('gateway.duplicate_tool_name', '工具名重复')}
                                    </span>
                                  )}
                                </div>
                                {(tool.endpoint || tool.description) && (
                                  <div
                                    style={{ fontSize: '12px', color: 'var(--ink-2)', marginTop: '3px', wordBreak: 'break-all' }}
                                    className="line-clamp-2"
                                  >
                                    {tool.endpoint && <code>{tool.endpoint}</code>}
                                    {tool.endpoint && tool.description && ' · '}
                                    {tool.description}
                                  </div>
                                )}
                              </div>

                              <button
                                type="button"
                                className={isExpanded ? 'small primary' : 'small'}
                                style={{ flexShrink: 0, whiteSpace: 'nowrap' }}
                                onClick={() => setExpandedTool(isExpanded ? null : rowKey)}
                              >
                                <LocalIcon icon="lucide:edit" width={13} height={13} />
                                {isExpanded
                                  ? t('gateway.collapse_tool', '收起')
                                  : t('gateway.edit_tool', '编辑工具')}
                              </button>
                            </div>

                            {isExpanded && (
                              <div
                                style={{
                                  borderTop: '1px solid var(--grid)',
                                  paddingTop: '12px',
                                  display: 'flex',
                                  flexDirection: 'column',
                                  gap: '14px',
                                }}
                              >
                                {/* 工具基础与端点 */}
                                <div className="form-grid">
                                  <label className="field">
                                    <span>{t('gateway.tool_name')}</span>
                                    <input
                                      type="text"
                                      value={tool.name || ''}
                                      onChange={(e) => renameTool(toolIndex, e.target.value)}
                                    />
                                    {isDuplicateName && (
                                      <span className="help" style={{ color: 'var(--critical-ink)' }}>
                                        {t('gateway.duplicate_tool_name', '工具名重复')}
                                      </span>
                                    )}
                                  </label>

                                  <label className="field">
                                    <span>{t('gateway.method')}</span>
                                    <select
                                      value={tool.method || 'GET'}
                                      onChange={(e) =>
                                        patchTool(toolIndex, (tl) => ({
                                          ...tl,
                                          method: e.target.value,
                                        }))
                                      }
                                    >
                                      {HTTP_METHODS.map((m) => (
                                        <option key={m} value={m}>
                                          {m}
                                        </option>
                                      ))}
                                    </select>
                                  </label>

                                  <label className="field wide">
                                    <span>{t('gateway.endpoint')}</span>
                                    <input
                                      type="text"
                                      placeholder="{{ .Config.baseUrl }}/users/{{ .Args.id }}"
                                      value={tool.endpoint || ''}
                                      onChange={(e) =>
                                        patchTool(toolIndex, (tl) => ({
                                          ...tl,
                                          endpoint: e.target.value,
                                        }))
                                      }
                                    />
                                  </label>

                                  <label className="field wide">
                                    <span>{t('gateway.description')}</span>
                                    <textarea
                                      rows={2}
                                      value={tool.description || ''}
                                      onChange={(e) =>
                                        patchTool(toolIndex, (tl) => ({
                                          ...tl,
                                          description: e.target.value,
                                        }))
                                      }
                                    />
                                  </label>
                                </div>

                                {/* Headers */}
                                <div
                                  style={{
                                    padding: '10px',
                                    borderRadius: '6px',
                                    background: 'var(--surface-2)',
                                    border: '1px solid var(--border)',
                                    display: 'flex',
                                    flexDirection: 'column',
                                    gap: '8px',
                                  }}
                                >
                                  <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', gap: '8px' }}>
                                    <span style={{ fontSize: '12.5px', fontWeight: 600 }}>
                                      {t('gateway.mcp_headers', '请求头 (Headers)')}
                                    </span>
                                    <button
                                      type="button"
                                      className="small"
                                      style={{ flexShrink: 0, whiteSpace: 'nowrap' }}
                                      onClick={() => addToolHeader(toolIndex)}
                                    >
                                      <LocalIcon icon="lucide:plus" width={13} height={13} />
                                      {t('gateway.add_header')}
                                    </button>
                                  </div>

                                  {Object.entries(tool.headers || {}).map(([hdrKey, hdrVal], hdrIdx) => (
                                    <div key={hdrIdx} style={{ display: 'flex', gap: '8px', alignItems: 'center' }}>
                                      <input
                                        type="text"
                                        aria-label={t('gateway.header_name_placeholder')}
                                        placeholder={t('gateway.header_name_placeholder')}
                                        value={hdrKey}
                                        onChange={(e) =>
                                          updateToolHeader(toolIndex, hdrIdx, 'key', e.target.value)
                                        }
                                        style={{ flex: 1, minWidth: 0 }}
                                      />
                                      <input
                                        type="text"
                                        aria-label={t('gateway.header_value_placeholder')}
                                        placeholder={t('gateway.header_value_placeholder')}
                                        value={String(hdrVal)}
                                        onChange={(e) =>
                                          updateToolHeader(toolIndex, hdrIdx, 'value', e.target.value)
                                        }
                                        style={{ flex: 2, minWidth: 0 }}
                                      />
                                      <button
                                        type="button"
                                        className="small danger icon"
                                        aria-label={t('common.delete')}
                                        onClick={() => removeToolHeader(toolIndex, hdrIdx)}
                                      >
                                        ×
                                      </button>
                                    </div>
                                  ))}
                                </div>

                                {/* 参数配置 (Args) */}
                                <div
                                  style={{
                                    padding: '10px',
                                    borderRadius: '6px',
                                    background: 'var(--surface-2)',
                                    border: '1px solid var(--border)',
                                    display: 'flex',
                                    flexDirection: 'column',
                                    gap: '10px',
                                  }}
                                >
                                  <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', gap: '8px' }}>
                                    <span style={{ fontSize: '12.5px', fontWeight: 600 }}>
                                      {t('gateway.arguments_config')}
                                    </span>
                                    <button
                                      type="button"
                                      className="small"
                                      style={{ flexShrink: 0, whiteSpace: 'nowrap' }}
                                      onClick={() => addToolArg(toolIndex)}
                                    >
                                      <LocalIcon icon="lucide:plus" width={13} height={13} />
                                      {t('gateway.add_argument')}
                                    </button>
                                  </div>

                                  {(tool.args || []).map((arg: ArgConfig, argIndex: number) => (
                                    <div
                                      key={argIndex}
                                      style={{
                                        padding: '10px',
                                        borderRadius: '6px',
                                        background: 'var(--surface)',
                                        border: '1px solid var(--border)',
                                        display: 'flex',
                                        flexDirection: 'column',
                                        gap: '10px',
                                      }}
                                    >
                                      <div className="form-grid">
                                        <label className="field">
                                          <span>{t('gateway.argument_name')}</span>
                                          <input
                                            type="text"
                                            value={arg.name || ''}
                                            onChange={(e) =>
                                              updateToolArg(toolIndex, argIndex, (a) => ({
                                                ...a,
                                                name: e.target.value,
                                              }))
                                            }
                                          />
                                        </label>

                                        <label className="field">
                                          <span>{t('gateway.argument_position')}</span>
                                          <select
                                            value={arg.position || 'body'}
                                            onChange={(e) =>
                                              updateToolArg(toolIndex, argIndex, (a) => ({
                                                ...a,
                                                position: e.target.value,
                                              }))
                                            }
                                          >
                                            <option value="body">{t('gateway.position_body')}</option>
                                            <option value="query">{t('gateway.position_query')}</option>
                                            <option value="path">{t('gateway.position_path')}</option>
                                            <option value="header">{t('gateway.position_header', '请求头')}</option>
                                            <option value="form-data">{t('gateway.type_form_data')}</option>
                                          </select>
                                        </label>

                                        <label className="field">
                                          <span>{t('gateway.argument_type')}</span>
                                          <select
                                            value={arg.type || 'string'}
                                            onChange={(e) =>
                                              updateToolArg(toolIndex, argIndex, (a) => ({
                                                ...a,
                                                type: e.target.value,
                                              }))
                                            }
                                          >
                                            <option value="string">{t('gateway.type_string')}</option>
                                            <option value="number">{t('gateway.type_number')}</option>
                                            <option value="boolean">{t('gateway.type_boolean')}</option>
                                            <option value="array">{t('gateway.type_array')}</option>
                                            <option value="object">{t('gateway.type_object')}</option>
                                          </select>
                                        </label>

                                        <div className="field" style={{ justifyContent: 'flex-end', paddingBottom: '6px' }}>
                                          <label className="check">
                                            <input
                                              type="checkbox"
                                              checked={Boolean(arg.required)}
                                              onChange={(e) =>
                                                updateToolArg(toolIndex, argIndex, (a) => ({
                                                  ...a,
                                                  required: e.target.checked,
                                                }))
                                              }
                                            />
                                            <span>{t('gateway.argument_required')}</span>
                                          </label>
                                        </div>

                                        <label className="field">
                                          <span>{t('gateway.argument_description')}</span>
                                          <input
                                            type="text"
                                            value={arg.description || ''}
                                            onChange={(e) =>
                                              updateToolArg(toolIndex, argIndex, (a) => ({
                                                ...a,
                                                description: e.target.value,
                                              }))
                                            }
                                          />
                                        </label>

                                        <label className="field">
                                          <span>{t('gateway.argument_default')}</span>
                                          <input
                                            type="text"
                                            value={arg.default || ''}
                                            onChange={(e) =>
                                              updateToolArg(toolIndex, argIndex, (a) => ({
                                                ...a,
                                                default: e.target.value,
                                              }))
                                            }
                                          />
                                        </label>
                                      </div>

                                      {(arg.type === 'array' || arg.type === 'object') && (
                                        <div
                                          style={{
                                            padding: '10px',
                                            borderRadius: '6px',
                                            background: 'var(--surface-2)',
                                            border: '1px solid var(--border)',
                                            display: 'flex',
                                            flexDirection: 'column',
                                            gap: '10px',
                                          }}
                                        >
                                          <div style={{ fontSize: '12px', fontWeight: 600 }}>
                                            {arg.type === 'array'
                                              ? t('gateway.array_items_config')
                                              : t('gateway.object_properties_config')}
                                          </div>

                                          {arg.type === 'array' && (
                                            <label className="field">
                                              <span>{t('gateway.array_item_type')}</span>
                                              <select
                                                value={arg.items?.type || 'string'}
                                                onChange={(e) =>
                                                  updateToolArg(toolIndex, argIndex, (a) => ({
                                                    ...a,
                                                    items: {
                                                      ...(a.items || { type: 'string' }),
                                                      type: e.target.value,
                                                    },
                                                  }))
                                                }
                                              >
                                                <option value="string">{t('gateway.type_string')}</option>
                                                <option value="number">{t('gateway.type_number')}</option>
                                                <option value="boolean">{t('gateway.type_boolean')}</option>
                                                <option value="object">{t('gateway.type_object')}</option>
                                              </select>
                                            </label>
                                          )}

                                          {(arg.type === 'object' ||
                                            (arg.type === 'array' && arg.items?.type === 'object')) && (
                                            <PropertiesEditor
                                              properties={arg.items?.properties}
                                              onChange={(nextProps) =>
                                                updateToolArg(toolIndex, argIndex, (a) => {
                                                  const items: ItemsConfig = {
                                                    type: arg.type === 'array' ? 'object' : a.items?.type || 'object',
                                                    ...(a.items || {}),
                                                    properties: nextProps,
                                                  };
                                                  return { ...a, items };
                                                })
                                              }
                                            />
                                          )}
                                        </div>
                                      )}

                                      <div style={{ display: 'flex', justifyContent: 'flex-end' }}>
                                        <button
                                          type="button"
                                          className="small danger"
                                          style={{ whiteSpace: 'nowrap' }}
                                          onClick={() => removeToolArg(toolIndex, argIndex)}
                                        >
                                          <LocalIcon icon="lucide:trash-2" width={13} height={13} />
                                          {t('gateway.remove_argument')}
                                        </button>
                                      </div>
                                    </div>
                                  ))}
                                </div>

                                {/* Request Body / Response Body */}
                                <div className="form-grid">
                                  <label className="field">
                                    <span>{t('gateway.request_body')}</span>
                                    <textarea
                                      rows={4}
                                      className="mono"
                                      placeholder={t('gateway.request_body_placeholder')}
                                      value={tool.requestBody || ''}
                                      onChange={(e) =>
                                        patchTool(toolIndex, (tl) => ({
                                          ...tl,
                                          requestBody: e.target.value,
                                        }))
                                      }
                                    />
                                  </label>

                                  <label className="field">
                                    <span>{t('gateway.response_body')}</span>
                                    <textarea
                                      rows={4}
                                      className="mono"
                                      placeholder={t('gateway.response_body_placeholder')}
                                      value={tool.responseBody || ''}
                                      onChange={(e) =>
                                        patchTool(toolIndex, (tl) => ({
                                          ...tl,
                                          responseBody: e.target.value,
                                        }))
                                      }
                                    />
                                  </label>
                                </div>

                                {/* 可折叠高级设置：代理 / Annotations / _meta */}
                                <div
                                  style={{
                                    padding: '10px',
                                    borderRadius: '6px',
                                    background: 'var(--surface-2)',
                                    border: '1px solid var(--border)',
                                    display: 'flex',
                                    flexDirection: 'column',
                                    gap: '10px',
                                  }}
                                >
                                  <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', gap: '8px' }}>
                                    <span style={{ fontSize: '12.5px', fontWeight: 600 }}>
                                      {t('gateway.advanced_tool_settings', '高级设置（代理 / Annotations / _meta）')}
                                    </span>
                                    <button
                                      type="button"
                                      className="small"
                                      style={{ flexShrink: 0, whiteSpace: 'nowrap' }}
                                      onClick={() =>
                                        setAdvancedOpen((prev) => ({
                                          ...prev,
                                          [rowKey]: !isAdvancedOpen,
                                        }))
                                      }
                                    >
                                      <LocalIcon icon="lucide:wrench" width={13} height={13} />
                                      {isAdvancedOpen ? t('capabilities.collapse', '收起') : t('capabilities.expand', '展开')}
                                    </button>
                                  </div>

                                  {isAdvancedOpen && (
                                    <div className="stack" style={{ gap: '12px', paddingTop: '6px', borderTop: '1px solid var(--grid)' }}>
                                      {/* 单工具代理 */}
                                      <div style={{ display: 'flex', flexDirection: 'column', gap: '8px' }}>
                                        <label className="check">
                                          <input
                                            type="checkbox"
                                            checked={Boolean(tool.proxy)}
                                            onChange={(e) => toggleToolProxy(toolIndex, e.target.checked)}
                                          />
                                          <span>{t('gateway.enable_tool_proxy', '启用单工具上游代理 (HTTP / SOCKS5)')}</span>
                                        </label>

                                        {tool.proxy && (
                                          <div className="form-grid">
                                            <label className="field">
                                              <span>{t('gateway.proxy_type')}</span>
                                              <select
                                                value={tool.proxy.type || 'http'}
                                                onChange={(e) =>
                                                  updateToolProxyField(toolIndex, 'type', e.target.value)
                                                }
                                              >
                                                <option value="http">http</option>
                                                <option value="https">https</option>
                                                <option value="socks5">socks5</option>
                                                <option value="socks5h">socks5h</option>
                                              </select>
                                            </label>
                                            <label className="field">
                                              <span>{t('gateway.proxy_host', '代理主机')}</span>
                                              <input
                                                type="text"
                                                placeholder="proxy.internal"
                                                value={tool.proxy.host || ''}
                                                onChange={(e) =>
                                                  updateToolProxyField(toolIndex, 'host', e.target.value)
                                                }
                                              />
                                            </label>
                                            <label className="field">
                                              <span>{t('gateway.proxy_port', '代理端口')}</span>
                                              <input
                                                type="number"
                                                min={1}
                                                max={65535}
                                                value={tool.proxy.port || ''}
                                                onChange={(e) =>
                                                  updateToolProxyField(toolIndex, 'port', e.target.value)
                                                }
                                              />
                                            </label>
                                          </div>
                                        )}
                                      </div>

                                      {/* Annotations */}
                                      <div>
                                        <div style={{ fontSize: '12.5px', fontWeight: 600, marginBottom: '6px' }}>
                                          Annotations
                                        </div>
                                        <div className="form-grid">
                                          <label className="field">
                                            <span>title</span>
                                            <input
                                              type="text"
                                              value={
                                                typeof tool.annotations?.title === 'string'
                                                  ? tool.annotations.title
                                                  : ''
                                              }
                                              onChange={(e) => {
                                                const val = e.target.value;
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
                                          </label>

                                          {ANNOTATION_BOOL_KEYS.map((hintKey) => {
                                            const rawVal = tool.annotations?.[hintKey];
                                            const selectVal =
                                              rawVal === true
                                                ? 'true'
                                                : rawVal === false
                                                  ? 'false'
                                                  : 'unset';
                                            return (
                                              <label key={hintKey} className="field">
                                                <span>{hintKey}</span>
                                                <select
                                                  value={selectVal}
                                                  onChange={(e) => {
                                                    const v = e.target.value;
                                                    patchTool(toolIndex, (tl) => {
                                                      const ann = { ...(tl.annotations || {}) };
                                                      if (v === 'unset') {
                                                        delete ann[hintKey];
                                                      } else {
                                                        ann[hintKey] = v === 'true';
                                                      }
                                                      return { ...tl, annotations: ann };
                                                    });
                                                  }}
                                                >
                                                  <option value="unset">
                                                    {t('gateway.annotation_default', '未设置')}
                                                  </option>
                                                  <option value="true">true</option>
                                                  <option value="false">false</option>
                                                </select>
                                              </label>
                                            );
                                          })}
                                        </div>
                                      </div>

                                      {/* _meta */}
                                      <label className="field">
                                        <span>_meta (JSON)</span>
                                        <textarea
                                          rows={3}
                                          className="mono"
                                          placeholder='{"category": "user"}'
                                          value={metaText}
                                          onChange={(e) => handleMetaChange(toolIndex, e.target.value)}
                                        />
                                        {metaErrors[toolIndex] && (
                                          <span className="help" style={{ color: 'var(--critical-ink)' }}>
                                            {metaErrors[toolIndex]}
                                          </span>
                                        )}
                                      </label>
                                    </div>
                                  )}
                                </div>

                                <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', gap: '8px', flexWrap: 'wrap' }}>
                                  {sharedCount >= 2 ? (
                                    <span style={{ fontSize: '12px', color: 'var(--muted)' }}>
                                      {t('gateway.shared_delete_warning', {
                                        count: sharedCount,
                                        defaultValue: `删除将同步移除 ${sharedCount} 个服务的引用。`,
                                      })}
                                    </span>
                                  ) : (
                                    <span />
                                  )}
                                  <button
                                    type="button"
                                    className="small danger"
                                    style={{ flexShrink: 0, whiteSpace: 'nowrap' }}
                                    onClick={() => deleteTool(toolIndex)}
                                  >
                                    <LocalIcon icon="lucide:trash-2" width={13} height={13} />
                                    {t('gateway.remove_tool')}
                                  </button>
                                </div>
                              </div>
                            )}
                          </div>
                        );
                      })}
                    </div>
                  )}
                </div>
              </div>
              )}
            </section>
          );
        })
      )}

      {servers.length > 0 && (
        <div>
          <button
            type="button"
            className="small primary"
            style={{ whiteSpace: 'nowrap' }}
            onClick={() => addServer(false)}
          >
            <LocalIcon icon="lucide:plus" width={15} height={15} />
            {t('gateway.add_server')}
          </button>
        </div>
      )}
    </div>
  );
}
