import Editor from '@monaco-editor/react';
import yaml from 'js-yaml';
import { useCallback, useEffect, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';

import { defaultConfig } from '../constants/defaultConfig';

import { MCPServersConfig } from './MCPServersConfig';
import { PromptsConfig } from './PromptsConfig';
import { RouterConfig } from './RouterConfig';
import { ServersConfig } from './ServersConfig';

import { getTenants } from '@/services/api';
import { ConfigEditorProps, Gateway, Tenant } from '@/types/gateway';

type SectionKey = 'http-servers' | 'mcp-servers' | 'routers' | 'prompts';

function inferDefaultSection(parsed: Gateway | null): SectionKey {
  const mcpCount = parsed?.mcpServers?.length || 0;
  const httpCount = parsed?.servers?.length || 0;
  if (mcpCount > 0 && httpCount === 0) {
    return 'mcp-servers';
  }
  return 'http-servers';
}

function parseGatewayYaml(config: string): Gateway | null {
  if (!config || config.trim() === '') return null;
  try {
    return yaml.load(config) as Gateway;
  } catch {
    return null;
  }
}

export function ConfigEditor({ config, onChange, isDark, editorOptions, isEditing }: ConfigEditorProps) {
  const { t } = useTranslation();
  const [isYamlMode, setIsYamlMode] = useState<boolean>(false);
  const [activeSection, setActiveSection] = useState<SectionKey>(() =>
    inferDefaultSection(parseGatewayYaml(config)),
  );
  const hasAutoSelectedSection = useRef<boolean>(Boolean(config && config.trim() !== ''));
  const [parsedConfig, setParsedConfig] = useState<Gateway | null>(() =>
    parseGatewayYaml(config) || defaultConfig,
  );
  const [tenants, setTenants] = useState<Tenant[]>([]);
  const [generalFormState, setGeneralFormState] = useState<{ name?: string; tenant?: string }>({});

  const updateConfig = useCallback((newData: Partial<Gateway>) => {
    const baseConfig = parsedConfig || defaultConfig;

    const updated: Gateway = {
      ...baseConfig,
      ...newData,
    };

    if (isYamlMode && isEditing && parsedConfig?.name?.trim()) {
      updated.name = parsedConfig.name;
    }

    try {
      const yamlString = yaml.dump(updated);
      setParsedConfig(updated);
      onChange(yamlString);
    } catch (e) {
      console.error("Failed to generate YAML:", e);
    }
  }, [parsedConfig, isYamlMode, isEditing, onChange]);

  useEffect(() => {
    const fetchTenants = async () => {
      try {
        const tenantsData = await getTenants();
        setTenants(tenantsData);
      } catch (error) {
        console.error("Failed to fetch tenants:", error);
      }
    };

    fetchTenants();
  }, []);

  useEffect(() => {
    try {
      if (!config || config.trim() === '') {
        setParsedConfig(defaultConfig);
        return;
      }

      const parsed = yaml.load(config) as Gateway;
      setParsedConfig(parsed);
      if (!hasAutoSelectedSection.current) {
        hasAutoSelectedSection.current = true;
        setActiveSection(inferDefaultSection(parsed));
      }
    } catch (e) {
      console.error("Failed to parse config:", e);
      setParsedConfig(defaultConfig);
    }
  }, [config]);

  const resolvedTenant = (() => {
    if (generalFormState.tenant !== undefined) {
      return generalFormState.tenant;
    }
    const configTenant = parsedConfig?.tenant?.replace(/^\//, '');
    const activeTenants = tenants.filter(tenant => tenant.isActive);
    if (activeTenants.length > 0) {
      const tenantExists = activeTenants.some(tenant => tenant.name === configTenant);
      if (tenantExists && configTenant) {
        return configTenant;
      }
      return activeTenants[0].name;
    }
    return 'default';
  })();

  const activeTenants = tenants.filter(tenant => tenant.isActive);
  const isNameLocked = Boolean(isEditing && parsedConfig?.name && parsedConfig.name.trim() !== '');

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: '14px', height: '100%' }}>
      <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', flexWrap: 'wrap', gap: '8px' }}>
        <div className="segmented" role="group" aria-label="Editor mode">
          <button
            type="button"
            aria-pressed={!isYamlMode}
            onClick={() => setIsYamlMode(false)}
          >
            {t('gateway.form_mode')}
          </button>
          <button
            type="button"
            aria-pressed={isYamlMode}
            onClick={() => setIsYamlMode(true)}
          >
            {t('gateway.yaml_mode')}
          </button>
        </div>
      </div>

      {isYamlMode ? (
        <div style={{ height: '58vh', border: '1px solid var(--border)', borderRadius: '8px', overflow: 'hidden' }}>
          <Editor
            height="100%"
            defaultLanguage="yaml"
            value={config}
            onChange={(value) => {
              if (value !== undefined) {
                onChange(value);
              }
            }}
            theme={isDark ? "vs-dark" : "light"}
            options={editorOptions}
          />
        </div>
      ) : (
        <div className="stack" style={{ gap: '16px' }}>
          <div className="form-grid">
            <label className="field">
              <span>{t('gateway.name')}</span>
              <input
                type="text"
                value={generalFormState.name !== undefined ? generalFormState.name : (parsedConfig?.name || '')}
                disabled={isNameLocked}
                onChange={(e) => {
                  const newName = e.target.value;
                  setGeneralFormState(prev => ({ ...prev, name: newName }));
                  updateConfig({ name: newName });
                }}
              />
              {isNameLocked && <span className="help">{t('gateway.name_locked')}</span>}
            </label>

            <label className="field">
              <span>{t('gateway.tenant')}</span>
              <select
                aria-label={t('gateway.tenant')}
                value={resolvedTenant}
                onChange={(e) => {
                  const newTenant = e.target.value;
                  setGeneralFormState(prev => ({ ...prev, tenant: newTenant }));
                  updateConfig({ tenant: newTenant });
                }}
              >
                {activeTenants.length > 0 ? (
                  activeTenants.map(tenant => (
                    <option key={tenant.name} value={tenant.name}>
                      {tenant.name}{tenant.prefix ? ` (${tenant.prefix})` : ''}
                    </option>
                  ))
                ) : (
                  <option value="default">default</option>
                )}
              </select>
            </label>
          </div>

          <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', flexWrap: 'wrap', gap: '8px', borderBottom: '1px solid var(--grid)', paddingBottom: '10px' }}>
            <div className="segmented" role="tablist" aria-label="Configuration sections">
              {(
                [
                  ['http-servers', t('gateway.http_servers')],
                  ['mcp-servers', t('gateway.mcp_servers')],
                  ['routers', t('gateway.routers')],
                  ['prompts', t('gateway.prompts')],
                ] as [SectionKey, string][]
              ).map(([key, label]) => (
                <button
                  key={key}
                  type="button"
                  role="tab"
                  aria-selected={activeSection === key}
                  style={
                    activeSection === key
                      ? { background: 'var(--accent-wash)', fontWeight: 600 }
                      : undefined
                  }
                  onClick={() => setActiveSection(key)}
                >
                  {label}
                </button>
              ))}
            </div>
          </div>

          <div>
            {activeSection === 'http-servers' && (
              <ServersConfig parsedConfig={parsedConfig || defaultConfig} updateConfig={updateConfig} />
            )}
            {activeSection === 'mcp-servers' && (
              <MCPServersConfig parsedConfig={parsedConfig || defaultConfig} updateConfig={updateConfig} />
            )}
            {activeSection === 'routers' && (
              <RouterConfig parsedConfig={parsedConfig || defaultConfig} updateConfig={updateConfig} tenants={tenants} />
            )}
            {activeSection === 'prompts' && (
              <PromptsConfig parsedConfig={parsedConfig || defaultConfig} updateConfig={updateConfig} />
            )}
          </div>
        </div>
      )}
    </div>
  );
}
