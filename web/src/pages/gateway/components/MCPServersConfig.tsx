import axios from 'axios';
import { useEffect, useMemo, useState } from 'react';
import { useTranslation } from 'react-i18next';

import {
  injectBenlaiClaimArgs,
  injectBenlaiClaimHeaders,
  isBenlaiClaimsEnabledForServer,
  stripBenlaiClaimArgs,
  stripBenlaiClaimHeaders,
} from '../constants/benlaiClaims';

import LocalIcon from '@/components/LocalIcon';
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
    .map((part) => (/[\s"'\\]/.test(part) ? `"${part.replace(/\\/g, '\\\\').replace(/"/g, '\\"')}"` : part))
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

  const patchServer = (index: number, updater: (prev: MCPServerConfig) => MCPServerConfig, extra?: Partial<Gateway>) => {
    const updatedServers = mcpServers.map((s, i) => (i === index ? updater(s) : s));
    commitServers(updatedServers, extra);
  };

  const updateBasicField = (
    index: number,
    field: 'name' | 'type' | 'policy' | 'command' | 'url' | 'preinstalled' | 'description' | 'version' | 'instructions' | 'instructionsMode',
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
          return {
            ...server,
            command,
            args,
          };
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
      if (part === 'key') {
        entries[entryIndex] = [value, entries[entryIndex][1]];
      } else {
        entries[entryIndex] = [entries[entryIndex][0], value];
      }
      const nextMap: Record<string, string> = {};
      for (const [k, v] of entries) {
        nextMap[k] = v;
      }
      return { ...server, [mapField]: nextMap };
    });
  };

  const addKeyValueEntry = (index: number, mapField: 'env' | 'headers' | 'config', defaults: string[], fallbackPrefix: string) => {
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

  const removeKeyValueEntry = (index: number, mapField: 'env' | 'headers' | 'config', entryIndex: number) => {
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
    <div className="stack">
      {mcpServers.length >= 2 && (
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

      {mcpServers.length === 0 ? (
        <div className="empty">
          <p style={{ marginBottom: '10px' }}>
            {t('gateway.no_mcp_servers', '尚未配置上游代理 MCP 服务')}
          </p>
          <button type="button" className="small primary" onClick={addServer}>
            <LocalIcon icon="lucide:plus" width={15} height={15} />
            {t('gateway.add_mcp_server')}
          </button>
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

          return (
            <section
              key={index}
              className={`card service-card${isExpanded ? ' is-expanded' : ''}`}
            >
              <div className="card-head service-card-head">
                <button
                  type="button"
                  className="ghost service-card-toggle"
                  aria-expanded={isExpanded}
                  onClick={() => toggleServer(index)}
                >
                  <LocalIcon
                    icon="lucide:chevron-right"
                    width={15}
                    height={15}
                    className="service-card-chevron"
                  />
                  <LocalIcon
                    icon={
                      isStdio ? 'lucide:terminal' : server.type === 'sse' ? 'lucide:radio' : 'lucide:globe'
                    }
                    width={16}
                    height={16}
                    className="service-card-icon"
                  />
                  <h3 className="service-card-title">{server.name || `MCP Server ${index + 1}`}</h3>
                  <span className="chip">{server.type || 'stdio'}</span>
                  {server.version && <span className="chip accent">{server.version}</span>}
                  <span className="chip accent">
                    {isWhitelist
                      ? `${t('gateway.whitelist_only', '仅允许白名单')} (${server.allowedTools?.length || 0})`
                      : t('gateway.expose_all_tools', '全部上游工具')}
                  </span>
                  {!isExpanded && summaryPreview && (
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
                      {summaryPreview}
                    </span>
                  )}
                </button>
                <div style={{ display: 'flex', alignItems: 'center', gap: '6px', flexShrink: 0 }}>
                  <button
                    type="button"
                    className="small"
                    style={{ whiteSpace: 'nowrap' }}
                    onClick={() => toggleServer(index)}
                  >
                    {isExpanded ? t('capabilities.collapse', '收起') : t('capabilities.expand', '展开')}
                  </button>
                  <button
                    type="button"
                    className="small danger"
                    style={{ whiteSpace: 'nowrap' }}
                    onClick={() => removeServer(index)}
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
                      maxLength={50}
                      value={server.name || ''}
                      onChange={(e) => updateBasicField(index, 'name', e.target.value)}
                    />
                    <span className="help">
                      {t('gateway.server_name_limit', { count: server.name?.length || 0, max: 50 })}
                    </span>
                  </label>

                  <label className="field">
                    <span>{t('gateway.mcp_type')}</span>
                    <select
                      value={server.type || 'stdio'}
                      onChange={(e) => updateBasicField(index, 'type', e.target.value)}
                    >
                      <option value="stdio">stdio</option>
                      <option value="sse">sse</option>
                      <option value="streamable-http">streamable-http</option>
                    </select>
                  </label>

                  <label className="field">
                    <span>{t('gateway.service_version', '服务版本')}</span>
                    <input
                      type="text"
                      placeholder="1.0.0"
                      value={server.version || ''}
                      onChange={(e) => updateBasicField(index, 'version', e.target.value)}
                    />
                  </label>

                  <label className="field">
                    <span>{t('gateway.description')}</span>
                    <input
                      type="text"
                      value={server.description || ''}
                      onChange={(e) => updateBasicField(index, 'description', e.target.value)}
                    />
                  </label>

                  {isStdio && (
                    <>
                      <label className="field">
                        <span>{t('gateway.startup_policy')}</span>
                        <select
                          value={server.policy || 'onDemand'}
                          onChange={(e) => updateBasicField(index, 'policy', e.target.value)}
                        >
                          <option value="onDemand">{t('gateway.policy_on_demand')}</option>
                          <option value="onStart">{t('gateway.policy_on_start')}</option>
                        </select>
                      </label>
                      <div className="field" style={{ justifyContent: 'flex-end', paddingBottom: '6px' }}>
                        <label className="check">
                          <input
                            type="checkbox"
                            checked={Boolean(server.preinstalled)}
                            onChange={(e) => updateBasicField(index, 'preinstalled', e.target.checked)}
                          />
                          <span>{t('gateway.preinstalled')}</span>
                        </label>
                      </div>
                    </>
                  )}

                  <label className="field wide">
                    <span>{t('gateway.service_instructions', '使用说明 (Instructions)')}</span>
                    <textarea
                      rows={3}
                      value={server.instructions || ''}
                      placeholder={t(
                        'gateway.mcp_instructions_placeholder',
                        '留空时自动透传上游 MCP Server 的 instructions；填写后可选择覆盖或追加到上游说明末尾',
                      )}
                      onChange={(e) => updateBasicField(index, 'instructions', e.target.value)}
                    />
                  </label>

                  {(server.instructions || '').trim() !== '' && (
                    <label className="field">
                      <span>{t('gateway.instructions_mode', '说明合并模式')}</span>
                      <select
                        value={server.instructionsMode || 'replace'}
                        onChange={(e) => updateBasicField(index, 'instructionsMode', e.target.value)}
                      >
                        <option value="replace">{t('gateway.instructions_mode_replace', '覆盖上游说明（默认）')}</option>
                        <option value="append">{t('gateway.instructions_mode_append', '追加到上游说明末尾')}</option>
                      </select>
                    </label>
                  )}

                  {probe?.result?.upstreamInstructions && (
                    <div className="field wide">
                      <span style={{ fontSize: '12px', fontWeight: 500, color: 'var(--ink-2)' }}>
                        {t('gateway.upstream_instructions_preview', '探测到的上游使用说明参考')}
                      </span>
                      <div
                        style={{
                          padding: '8px 10px',
                          borderRadius: '6px',
                          background: 'var(--surface-2)',
                          border: '1px solid var(--border)',
                          fontSize: '12px',
                          whiteSpace: 'pre-wrap',
                          color: 'var(--ink-2)',
                        }}
                      >
                        {probe.result.upstreamInstructions}
                      </div>
                    </div>
                  )}
                </div>

                {/* 2. 连接与上游代理 */}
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
                  <div style={{ fontSize: '13px', fontWeight: 600 }}>
                    {isStdio
                      ? t('gateway.stdio_command_and_env', '启动命令与环境变量')
                      : t('gateway.connection_and_proxy', '连接与上游代理')}
                  </div>

                  {isStdio ? (
                    <>
                      <label className="field">
                        <span>{t('gateway.command')}</span>
                        <input
                          type="text"
                          value={commandInputs[index] ?? ''}
                          placeholder="python3 /path/to/mcp_server.py"
                          onChange={(e) =>
                            setCommandInputs((prev) => ({ ...prev, [index]: e.target.value }))
                          }
                          onBlur={() => updateBasicField(index, 'command', commandInputs[index] || '')}
                        />
                      </label>

                      <div className="stack" style={{ gap: '8px' }}>
                        <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', gap: '8px' }}>
                          <div>
                            <div style={{ fontSize: '12.5px', fontWeight: 600 }}>{t('gateway.env_variables')}</div>
                            <div style={{ fontSize: '12px', color: 'var(--muted)' }}>
                              {t('gateway.mcp_env_hint', '支持 {{ .Config.key }} 与 {{ .Request.Claims.* }}')}
                            </div>
                          </div>
                          <button
                            type="button"
                            className="small"
                            onClick={() =>
                              addKeyValueEntry(index, 'env', ['API_TOKEN', 'AUTH_TOKEN', 'OPENAI_API_KEY'], 'ENV_VAR_')
                            }
                          >
                            <LocalIcon icon="lucide:plus" width={14} height={14} />
                            {t('gateway.add_env_variable')}
                          </button>
                        </div>

                        {Object.entries(server.env || {}).map(([envKey, envVal], envIdx) => (
                          <div key={envIdx} style={{ display: 'flex', gap: '8px', alignItems: 'center' }}>
                            <input
                              type="text"
                              aria-label={t('gateway.env_key')}
                              placeholder={t('gateway.env_key')}
                              value={envKey}
                              onChange={(e) => updateKeyValueMap(index, 'env', envIdx, 'key', e.target.value)}
                              style={{ flex: 1 }}
                            />
                            <input
                              type="text"
                              aria-label={t('gateway.env_value')}
                              placeholder={t('gateway.env_value')}
                              value={String(envVal)}
                              onChange={(e) => updateKeyValueMap(index, 'env', envIdx, 'value', e.target.value)}
                              style={{ flex: 2 }}
                            />
                            <button
                              type="button"
                              className="small danger icon"
                              aria-label={t('common.delete')}
                              onClick={() => removeKeyValueEntry(index, 'env', envIdx)}
                            >
                              ×
                            </button>
                          </div>
                        ))}
                      </div>
                    </>
                  ) : (
                    <>
                      <label className="field">
                        <span>{t('gateway.url')}</span>
                        <input
                          type="text"
                          value={server.url || ''}
                          placeholder="https://mcp.example.com/mcp 或 {{ .Config.baseUrl }}/mcp"
                          onChange={(e) => updateBasicField(index, 'url', e.target.value)}
                        />
                        <span className="help">
                          {t('gateway.mcp_url_hint', '支持使用 {{ .Config.key }} 动态拼接上游地址')}
                        </span>
                      </label>

                      <div className="stack" style={{ gap: '8px' }}>
                        <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', gap: '8px' }}>
                          <div>
                            <div style={{ fontSize: '12.5px', fontWeight: 600 }}>{t('gateway.mcp_headers')}</div>
                            <div style={{ fontSize: '12px', color: 'var(--muted)' }}>
                              {t('gateway.mcp_headers_hint')}
                            </div>
                          </div>
                          <button
                            type="button"
                            className="small"
                            onClick={() =>
                              addKeyValueEntry(
                                index,
                                'headers',
                                ['Authorization', 'X-User-Id', 'X-Tenant-Id'],
                                'X-Header-',
                              )
                            }
                          >
                            <LocalIcon icon="lucide:plus" width={14} height={14} />
                            {t('gateway.add_header')}
                          </button>
                        </div>

                        {Object.entries(server.headers || {}).map(([hdrKey, hdrVal], hdrIdx) => (
                          <div key={hdrIdx} style={{ display: 'flex', gap: '8px', alignItems: 'center' }}>
                            <input
                              type="text"
                              aria-label={t('gateway.header_name_placeholder')}
                              placeholder={t('gateway.header_name_placeholder')}
                              value={hdrKey}
                              onChange={(e) => updateKeyValueMap(index, 'headers', hdrIdx, 'key', e.target.value)}
                              style={{ flex: 1 }}
                            />
                            <input
                              type="text"
                              aria-label={t('gateway.header_value_placeholder')}
                              placeholder={t('gateway.header_value_placeholder')}
                              value={String(hdrVal)}
                              onChange={(e) => updateKeyValueMap(index, 'headers', hdrIdx, 'value', e.target.value)}
                              style={{ flex: 2 }}
                            />
                            <button
                              type="button"
                              className="small danger icon"
                              aria-label={t('common.delete')}
                              onClick={() => removeKeyValueEntry(index, 'headers', hdrIdx)}
                            >
                              ×
                            </button>
                          </div>
                        ))}
                      </div>

                      <div style={{ borderTop: '1px solid var(--grid)', paddingTop: '10px', display: 'flex', flexDirection: 'column', gap: '10px' }}>
                        <label className="check">
                          <input
                            type="checkbox"
                            checked={Boolean(server.proxy)}
                            onChange={(e) => toggleProxy(index, e.target.checked)}
                          />
                          <span>{t('gateway.enable_upstream_proxy', '启用上游代理 (HTTP / SOCKS5)')}</span>
                        </label>

                        {server.proxy && (
                          <div className="form-grid">
                            <label className="field">
                              <span>{t('gateway.proxy_type')}</span>
                              <select
                                value={server.proxy.type || 'http'}
                                onChange={(e) => updateProxyField(index, 'type', e.target.value)}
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
                                value={server.proxy.host || ''}
                                onChange={(e) => updateProxyField(index, 'host', e.target.value)}
                              />
                            </label>
                            <label className="field">
                              <span>{t('gateway.proxy_port', '代理端口')}</span>
                              <input
                                type="number"
                                min={1}
                                max={65535}
                                value={server.proxy.port || ''}
                                onChange={(e) => updateProxyField(index, 'port', e.target.value)}
                              />
                            </label>
                          </div>
                        )}
                      </div>
                    </>
                  )}
                </div>

                {/* 3. 公共变量 (Config) */}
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
                        {t('gateway.mcp_config_vars_hint', '在 URL / Headers / Env 中通过 {{ .Config.key }} 引用，支持 {{ env "VAR" }}')}
                      </div>
                    </div>
                    <button
                      type="button"
                      className="small"
                      onClick={() => addKeyValueEntry(index, 'config', ['baseUrl', 'apiKey', 'region'], 'key')}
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
                        onChange={(e) => updateKeyValueMap(index, 'config', cfgIdx, 'key', e.target.value)}
                        style={{ flex: 1 }}
                      />
                      <input
                        type="text"
                        aria-label={t('gateway.config_value_placeholder', '变量值或模板')}
                        placeholder={t('gateway.config_value_placeholder', '变量值或模板')}
                        value={String(cfgVal)}
                        onChange={(e) => updateKeyValueMap(index, 'config', cfgIdx, 'value', e.target.value)}
                        style={{ flex: 2 }}
                      />
                      <button
                        type="button"
                        className="small danger icon"
                        aria-label={t('common.delete')}
                        onClick={() => removeKeyValueEntry(index, 'config', cfgIdx)}
                      >
                        ×
                      </button>
                    </div>
                  ))}
                </div>

                {/* 4. 工具治理 (Allowed Tools & Tool Overrides) */}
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
                        {t('gateway.mcp_tool_governance', '工具治理 (Allowed Tools & Tool Overrides)')}
                      </div>
                      <div style={{ fontSize: '12px', color: 'var(--muted)' }}>
                        {isWhitelist
                          ? t('gateway.whitelist_summary', {
                              count: server.allowedTools?.length || 0,
                              defaultValue: `当前为白名单模式：仅暴露已勾选的 ${server.allowedTools?.length || 0} 个工具`,
                            })
                          : t('gateway.all_tools_summary', '当前暴露上游全部工具（仍可为指定工具配置描述/Schema/Annotations/Meta 覆盖）')}
                      </div>
                    </div>

                    <div style={{ display: 'flex', alignItems: 'center', gap: '8px', flexWrap: 'wrap' }}>
                      <div className="segmented" role="group" aria-label={t('gateway.tool_exposure_mode', '工具暴露模式')}>
                        <button
                          type="button"
                          aria-pressed={!isWhitelist}
                          onClick={() => setExposureMode(index, false)}
                        >
                          {t('gateway.expose_all_tools', '全部上游工具')}
                        </button>
                        <button
                          type="button"
                          aria-pressed={isWhitelist}
                          onClick={() => setExposureMode(index, true)}
                        >
                          {t('gateway.whitelist_only', '仅允许白名单')}
                        </button>
                      </div>

                      <button
                        type="button"
                        className="small primary"
                        disabled={Boolean(probe?.loading)}
                        onClick={() => handleProbe(index)}
                      >
                        <LocalIcon icon="material-symbols:sync" width={14} height={14} />
                        {probe?.loading
                          ? t('gateway.probing_upstream', '探测中...')
                          : t('gateway.probe_upstream_tools', '探测上游工具')}
                      </button>
                    </div>
                  </div>

                  {probe?.error && (
                    <div className="alert" style={{ marginBottom: 0 }}>
                      <div>{probe.error}</div>
                    </div>
                  )}

                  {probe?.result?.warnings && probe.result.warnings.length > 0 && (
                    <div className="alert info" style={{ marginBottom: 0 }}>
                      <div>{probe.result.warnings.join(' ')}</div>
                    </div>
                  )}

                  <div style={{ display: 'flex', gap: '8px', flexWrap: 'wrap', alignItems: 'center' }}>
                    <input
                      type="search"
                      aria-label={t('gateway.search_tools_placeholder', '筛选工具名称或描述...')}
                      placeholder={t('gateway.search_tools_placeholder', '筛选工具名称或描述...')}
                      value={toolSearch[index] || ''}
                      onChange={(e) => setToolSearch((prev) => ({ ...prev, [index]: e.target.value }))}
                      style={{ flex: '1 1 200px' }}
                    />

                    {isWhitelist && (
                      <div style={{ display: 'flex', gap: '6px', flex: '1 1 220px', alignItems: 'center' }}>
                        <input
                          type="text"
                          aria-label={t('gateway.manual_tool_name_placeholder', '手动输入工具名...')}
                          placeholder={t('gateway.manual_tool_name_placeholder', '手动输入工具名...')}
                          value={manualToolInputs[index] || ''}
                          style={{ flex: 1, minWidth: 0 }}
                          onChange={(e) =>
                            setManualToolInputs((prev) => ({ ...prev, [index]: e.target.value }))
                          }
                          onKeyDown={(e) => {
                            if (e.key === 'Enter') {
                              e.preventDefault();
                              addManualTool(index);
                            }
                          }}
                        />
                        <button
                          type="button"
                          className="small"
                          style={{ flexShrink: 0, whiteSpace: 'nowrap' }}
                          onClick={() => addManualTool(index)}
                        >
                          {t('common.add')}
                        </button>
                      </div>
                    )}

                    {isWhitelist && probedTools.length > 0 && (
                      <div style={{ display: 'flex', gap: '6px' }}>
                        <button
                          type="button"
                          className="small"
                          onClick={() =>
                            patchServer(index, (srv) => ({
                              ...srv,
                              allowedTools: probedTools.map((tool) => tool.name).filter(Boolean),
                            }))
                          }
                        >
                          {t('gateway.select_all_probed', '全选探测工具')}
                        </button>
                        <button
                          type="button"
                          className="small"
                          onClick={() =>
                            patchServer(index, (srv) => ({
                              ...srv,
                              allowedTools: [],
                            }))
                          }
                        >
                          {t('common.clear')}
                        </button>
                      </div>
                    )}
                  </div>

                  {filteredToolNames.length === 0 ? (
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
                      {allToolNames.length === 0
                        ? t(
                            'gateway.no_probed_tools_hint',
                            '点击右上角「探测上游工具」拉取工具列表，或在白名单模式下手动添加工具名。',
                          )
                        : t('common.no_results')}
                    </div>
                  ) : (
                    <div className="stack" style={{ gap: '8px' }}>
                      {filteredToolNames.map((toolName) => {
                        const upstreamTool = probedMap.get(toolName);
                        const ov = server.toolOverrides?.[toolName];
                        const hasOverride = Boolean(ov);
                        const isLocalOnly = Boolean(probe?.result) && !upstreamTool;
                        const toolKey = `${index}:${toolName}`;
                        const isExpanded = expandedTool === toolKey;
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
                          <div
                            key={toolName}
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
                              {isWhitelist && (
                                <input
                                  type="checkbox"
                                  aria-label={`Allow ${toolName}`}
                                  checked={allowedSet.has(toolName)}
                                  onChange={(e) => toggleAllowedTool(index, toolName, e.target.checked)}
                                />
                              )}

                              <div style={{ flex: 1, minWidth: '180px' }}>
                                <div style={{ display: 'flex', alignItems: 'center', gap: '6px', flexWrap: 'wrap' }}>
                                  <code style={{ fontWeight: 600 }}>{toolName}</code>
                                  {hasOverride && (
                                    <span className="chip accent">
                                      {t('gateway.tool_overridden', '已覆盖')}
                                    </span>
                                  )}
                                  {isLocalOnly && (
                                    <span className="chip">
                                      {t('gateway.tool_local_only', '仅本地配置')}
                                    </span>
                                  )}
                                </div>
                                {effectiveDesc && (
                                  <div
                                    style={{ fontSize: '12px', color: 'var(--ink-2)', marginTop: '2px' }}
                                    className="line-clamp-2"
                                  >
                                    {effectiveDesc}
                                  </div>
                                )}
                              </div>

                              <button
                                type="button"
                                className={isExpanded ? 'small primary' : 'small'}
                                onClick={() => setExpandedTool(isExpanded ? null : toolKey)}
                              >
                                <LocalIcon icon="lucide:edit" width={13} height={13} />
                                {isExpanded
                                  ? t('gateway.collapse_override', '收起覆盖')
                                  : t('gateway.configure_override', '覆盖配置')}
                              </button>
                            </div>

                            {isExpanded && (
                              <div
                                style={{
                                  borderTop: '1px solid var(--grid)',
                                  paddingTop: '10px',
                                  display: 'flex',
                                  flexDirection: 'column',
                                  gap: '12px',
                                }}
                              >
                                <label className="field">
                                  <span>{t('gateway.override_description', '描述覆盖 (Description)')}</span>
                                  <textarea
                                    rows={2}
                                    value={ov?.description ?? ''}
                                    placeholder={
                                      upstreamTool?.description
                                        ? `${t('gateway.upstream_default', '上游原值')}: ${upstreamTool.description}`
                                        : t('gateway.override_description_placeholder', '留空沿用上游工具描述')
                                    }
                                    onChange={(e) =>
                                      updateToolOverride(index, toolName, (prev) => ({
                                        ...prev,
                                        description: e.target.value,
                                      }))
                                    }
                                  />
                                </label>

                                <div>
                                  <div style={{ fontSize: '12.5px', fontWeight: 600, marginBottom: '6px' }}>
                                    {t('gateway.override_annotations', 'Annotations 覆盖')}
                                  </div>
                                  <div className="form-grid">
                                    <label className="field">
                                      <span>title</span>
                                      <input
                                        type="text"
                                        placeholder={t('gateway.inherit_upstream', '沿用上游')}
                                        value={typeof ov?.annotations?.title === 'string' ? ov.annotations.title : ''}
                                        onChange={(e) => {
                                          const val = e.target.value;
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
                                    </label>

                                    {ANNOTATION_BOOL_KEYS.map((hintKey) => {
                                      const rawVal = ov?.annotations?.[hintKey];
                                      const selectVal =
                                        rawVal === true ? 'true' : rawVal === false ? 'false' : 'inherit';
                                      return (
                                        <label key={hintKey} className="field">
                                          <span>{hintKey}</span>
                                          <select
                                            value={selectVal}
                                            onChange={(e) => {
                                              const v = e.target.value;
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
                                            <option value="inherit">{t('gateway.inherit_upstream', '沿用上游')}</option>
                                            <option value="true">true</option>
                                            <option value="false">false</option>
                                          </select>
                                        </label>
                                      );
                                    })}
                                  </div>
                                </div>

                                <div className="field">
                                  <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', gap: '8px', flexWrap: 'wrap' }}>
                                    <span className="field-label">
                                      {t('gateway.override_input_schema', 'Input Schema 覆盖 (JSON)')}
                                    </span>
                                    <div style={{ display: 'flex', gap: '6px' }}>
                                      {upstreamTool?.inputSchema && (
                                        <button
                                          type="button"
                                          className="small"
                                          onClick={() => {
                                            const formatted = JSON.stringify(upstreamTool.inputSchema, null, 2);
                                            handleJsonOverrideChange(index, toolName, 'inputSchema', formatted);
                                          }}
                                        >
                                          {t('gateway.copy_upstream_schema', '从上游复制 Schema')}
                                        </button>
                                      )}
                                      {schemaText.trim() !== '' && (
                                        <button
                                          type="button"
                                          className="small"
                                          onClick={() => {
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
                                              // Validation error is already shown below textarea.
                                            }
                                          }}
                                        >
                                          {t('gateway.format_json', '格式化')}
                                        </button>
                                      )}
                                    </div>
                                  </div>
                                  <textarea
                                    rows={5}
                                    className="mono"
                                    aria-label={t('gateway.override_input_schema', 'Input Schema 覆盖 (JSON)')}
                                    placeholder={t(
                                      'gateway.override_schema_placeholder',
                                      '留空沿用上游 inputSchema；填写合法 JSON 对象则整体替换',
                                    )}
                                    value={schemaText}
                                    onChange={(e) =>
                                      handleJsonOverrideChange(index, toolName, 'inputSchema', e.target.value)
                                    }
                                  />
                                  {schemaErrors[toolKey] && (
                                    <span className="help" style={{ color: 'var(--critical-ink)' }}>
                                      {schemaErrors[toolKey]}
                                    </span>
                                  )}
                                </div>

                                <div className="field">
                                  <span className="field-label">
                                    {t('gateway.override_meta', '_meta 覆盖 (JSON)')}
                                  </span>
                                  <textarea
                                    rows={3}
                                    className="mono"
                                    aria-label={t('gateway.override_meta', '_meta 覆盖 (JSON)')}
                                    placeholder={t(
                                      'gateway.override_meta_placeholder',
                                      '留空不追加 _meta；填写 JSON 对象将合并到 tools/list 与 tools/call 返回结果的 _meta',
                                    )}
                                    value={metaText}
                                    onChange={(e) =>
                                      handleJsonOverrideChange(index, toolName, 'meta', e.target.value)
                                    }
                                  />
                                  {metaErrors[toolKey] && (
                                    <span className="help" style={{ color: 'var(--critical-ink)' }}>
                                      {metaErrors[toolKey]}
                                    </span>
                                  )}
                                </div>

                                {hasOverride && (
                                  <div style={{ display: 'flex', justifyContent: 'flex-end' }}>
                                    <button
                                      type="button"
                                      className="small danger"
                                      onClick={() => resetToolOverride(index, toolName)}
                                    >
                                      {t('gateway.reset_tool_override', '恢复上游默认')}
                                    </button>
                                  </div>
                                )}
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

      {mcpServers.length > 0 && (
        <div>
          <button type="button" className="small primary" onClick={addServer}>
            <LocalIcon icon="lucide:plus" width={15} height={15} />
            {t('gateway.add_mcp_server')}
          </button>
        </div>
      )}
    </div>
  );
}
