import { Button, Chip, Input, Select, SelectItem, Tab, Tabs } from '@heroui/react';
import Editor from '@monaco-editor/react';
import yaml from 'js-yaml';
import { Code2, Download, FileSliders, MessageSquare, Route, Server, Terminal, Upload } from 'lucide-react';
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';

import { defaultConfig } from '../constants/defaultConfig';

import { MCPServersConfig } from './MCPServersConfig';
import { PromptsConfig } from './PromptsConfig';
import { RouterConfig } from './RouterConfig';
import { ServersConfig } from './ServersConfig';

import { getTenants, normalizeConfigYaml } from '@/services/api';
import { ConfigEditorProps, Gateway, Tenant } from '@/types/gateway';
import { normalizeLegacyConfig } from '@/utils/legacy-config';
import { toast } from '@/utils/toast';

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

export function ConfigEditor({
  config,
  onChange,
  isDark,
  editorOptions,
  isEditing,
}: ConfigEditorProps) {
  const { t } = useTranslation();
  const [isYamlMode, setIsYamlMode] = useState<boolean>(false);
  const [activeSection, setActiveSection] = useState<SectionKey>(() =>
    inferDefaultSection(parseGatewayYaml(config)),
  );
  const hasAutoSelectedSection = useRef<boolean>(Boolean(config && config.trim() !== ''));
  const [parsedConfig, setParsedConfig] = useState<Gateway | null>(
    () => parseGatewayYaml(config) || defaultConfig,
  );
  const [tenants, setTenants] = useState<Tenant[]>([]);
  const [generalFormState, setGeneralFormState] = useState<{ name?: string; tenant?: string }>({});
  const fileInputRef = useRef<HTMLInputElement>(null);
  const [importingYaml, setImportingYaml] = useState(false);

  const handleImportYamlFile = async (file: File) => {
    setImportingYaml(true);
    try {
      const raw = await file.text();
      const normalized = await normalizeConfigYaml(raw);
      onChange(yaml.dump(normalized, { noRefs: true, lineWidth: -1 }));
      setIsYamlMode(false);
      toast.success(t('gateway.import_yaml_success'));
    } catch {
      toast.error(t('gateway.import_yaml_failed'));
    } finally {
      setImportingYaml(false);
      if (fileInputRef.current) fileInputRef.current.value = '';
    }
  };

  const handleExportYaml = () => {
    const name = parsedConfig?.name?.trim() || 'gateway-config';
    const blob = new Blob([config], { type: 'text/yaml;charset=utf-8' });
    const url = URL.createObjectURL(blob);
    const a = document.createElement('a');
    a.href = url;
    a.download = `${name}.yaml`;
    a.click();
    URL.revokeObjectURL(url);
  };

  const updateConfig = useCallback(
    (newData: Partial<Gateway>) => {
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
        console.error('Failed to generate YAML:', e);
      }
    },
    [parsedConfig, isYamlMode, isEditing, onChange],
  );

  useEffect(() => {
    const fetchTenants = async () => {
      try {
        const tenantsData = await getTenants();
        setTenants(tenantsData);
      } catch (error) {
        console.error('Failed to fetch tenants:', error);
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

      const parsed = normalizeLegacyConfig(yaml.load(config) as Gateway);
      setParsedConfig(parsed);
      if (!hasAutoSelectedSection.current) {
        hasAutoSelectedSection.current = true;
        setActiveSection(inferDefaultSection(parsed));
      }
    } catch (e) {
      console.error('Failed to parse config:', e);
      setParsedConfig(defaultConfig);
    }
  }, [config]);

  const activeTenants = useMemo(() => tenants.filter((tenant) => tenant.isActive), [tenants]);

  const resolvedTenant = (() => {
    if (generalFormState.tenant !== undefined) {
      return generalFormState.tenant;
    }
    const configTenant = parsedConfig?.tenant?.replace(/^\//, '');
    if (activeTenants.length > 0) {
      const tenantExists = activeTenants.some((tenant) => tenant.name === configTenant);
      if (tenantExists && configTenant) {
        return configTenant;
      }
      return activeTenants[0].name;
    }
    return 'default';
  })();

  const tenantItems = useMemo(() => {
    const base =
      activeTenants.length > 0
        ? activeTenants.map((tenant) => ({
            key: tenant.name,
            label: `${tenant.name}${tenant.prefix ? ` (${tenant.prefix})` : ''}`,
          }))
        : [{ key: 'default', label: 'default' }];

    if (resolvedTenant && !base.some((item) => item.key === resolvedTenant)) {
      base.unshift({ key: resolvedTenant, label: resolvedTenant });
    }
    return base;
  }, [activeTenants, resolvedTenant]);

  const isNameLocked = Boolean(isEditing && parsedConfig?.name && parsedConfig.name.trim() !== '');

  const httpCount = parsedConfig?.servers?.length || 0;
  const mcpCount = parsedConfig?.mcpServers?.length || 0;
  const routerCount = parsedConfig?.routers?.length || 0;
  const promptCount = parsedConfig?.prompts?.length || 0;

  return (
    <div className="flex flex-col gap-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <Tabs
          size="sm"
          radius="full"
          variant="solid"
          aria-label="Editor mode"
          selectedKey={isYamlMode ? 'yaml' : 'form'}
          classNames={{
            tabList: 'bg-default-200/60 dark:bg-zinc-800 p-1 border-0',
            cursor: 'bg-content1 dark:bg-zinc-700 shadow-sm',
            tabContent:
              'group-data-[selected=true]:text-foreground group-data-[selected=true]:font-medium text-default-500',
          }}
          onSelectionChange={(key) => {
            const nextYaml = String(key) === 'yaml';
            if (!nextYaml && parsedConfig) {
              const upgraded = yaml.dump(parsedConfig, { noRefs: true, lineWidth: -1 });
              if (upgraded !== config) onChange(upgraded);
            }
            setIsYamlMode(nextYaml);
          }}
        >
          <Tab
            key="form"
            textValue={t('gateway.form_mode')}
            title={
              <div className="flex items-center gap-1.5">
                <FileSliders className="w-3.5 h-3.5" />
                <span>{t('gateway.form_mode')}</span>
              </div>
            }
          />
          <Tab
            key="yaml"
            textValue={t('gateway.yaml_mode')}
            title={
              <div className="flex items-center gap-1.5">
                <Code2 className="w-3.5 h-3.5" />
                <span>{t('gateway.yaml_mode')}</span>
              </div>
            }
          />
        </Tabs>
        <div className="flex items-center gap-2">
          <input
            ref={fileInputRef}
            type="file"
            accept=".yaml,.yml"
            className="hidden"
            onChange={(e) => {
              const file = e.target.files?.[0];
              if (file) void handleImportYamlFile(file);
            }}
          />
          <Button
            size="sm"
            radius="full"
            variant="flat"
            isLoading={importingYaml}
            className="h-8 px-3 bg-[#f4f4f7] dark:bg-zinc-800 text-default-700 dark:text-zinc-200 text-xs font-medium"
            startContent={!importingYaml ? <Upload className="w-3.5 h-3.5" /> : undefined}
            onPress={() => fileInputRef.current?.click()}
          >
            {t('gateway.import_yaml')}
          </Button>
          <Button
            size="sm"
            radius="full"
            variant="flat"
            className="h-8 px-3 bg-[#f4f4f7] dark:bg-zinc-800 text-default-700 dark:text-zinc-200 text-xs font-medium"
            startContent={<Download className="w-3.5 h-3.5" />}
            onPress={handleExportYaml}
          >
            {t('gateway.export_yaml')}
          </Button>
        </div>
      </div>

      {isYamlMode ? (
        <div className="h-[58vh] rounded-large border border-divider overflow-hidden">
          <Editor
            height="100%"
            defaultLanguage="yaml"
            value={config}
            onChange={(value) => {
              if (value !== undefined) {
                onChange(value);
              }
            }}
            theme={isDark ? 'vs-dark' : 'light'}
            options={editorOptions}
          />
        </div>
      ) : (
        <div className="flex flex-col gap-4">
          <div className="grid grid-cols-1 md:grid-cols-2 gap-4 items-start">
            <Input
              size="sm"
              variant="bordered"
              radius="lg"
              labelPlacement="outside"
              classNames={{
                inputWrapper: 'h-10 min-h-10 bg-white dark:bg-zinc-900 border-[#8e8e96] shadow-none data-[disabled=true]:bg-[#f4f4f7]',
              }}
              label={t('gateway.name')}
              placeholder={t('gateway.name_placeholder', '输入配置名称')}
              value={generalFormState.name !== undefined ? generalFormState.name : parsedConfig?.name || ''}
              isDisabled={isNameLocked}
              description={isNameLocked ? t('gateway.name_locked') : undefined}
              onValueChange={(newName) => {
                setGeneralFormState((prev) => ({ ...prev, name: newName }));
                updateConfig({ name: newName });
              }}
            />

            <Select
              size="sm"
              variant="bordered"
              radius="lg"
              labelPlacement="outside"
              classNames={{
                trigger: 'h-10 min-h-10 bg-white dark:bg-zinc-900 border-[#8e8e96] shadow-none',
              }}
              label={t('gateway.tenant')}
              aria-label={t('gateway.tenant')}
              disallowEmptySelection
              items={tenantItems}
              selectedKeys={[resolvedTenant]}
              onSelectionChange={(keys) => {
                const newTenant = Array.from(keys)[0];
                if (newTenant !== undefined) {
                  const val = String(newTenant);
                  setGeneralFormState((prev) => ({ ...prev, tenant: val }));
                  updateConfig({ tenant: val });
                }
              }}
            >
              {(item) => <SelectItem key={item.key}>{item.label}</SelectItem>}
            </Select>
          </div>

          <Tabs
            variant="underlined"
            color="primary"
            aria-label="Configuration sections"
            selectedKey={activeSection}
            onSelectionChange={(key) => setActiveSection(String(key) as SectionKey)}
            classNames={{
              tabList: 'w-full border-b border-divider gap-4 pb-0',
              cursor: 'w-full',
              tab: 'h-10 px-1',
            }}
          >
            <Tab
              key="http-servers"
              textValue={t('gateway.http_servers')}
              title={
                <div className="flex items-center gap-1.5">
                  <Server className="w-3.5 h-3.5" />
                  <span>{t('gateway.http_servers')}</span>
                  <Chip
                    size="sm"
                    variant="flat"
                    color={activeSection === 'http-servers' ? 'primary' : 'default'}
                    className="h-5 min-w-5 px-1.5 text-[11px]"
                  >
                    {httpCount}
                  </Chip>
                </div>
              }
            />
            <Tab
              key="mcp-servers"
              textValue={t('gateway.mcp_servers')}
              title={
                <div className="flex items-center gap-1.5">
                  <Terminal className="w-3.5 h-3.5" />
                  <span>{t('gateway.mcp_servers')}</span>
                  <Chip
                    size="sm"
                    variant="flat"
                    color={activeSection === 'mcp-servers' ? 'primary' : 'default'}
                    className="h-5 min-w-5 px-1.5 text-[11px]"
                  >
                    {mcpCount}
                  </Chip>
                </div>
              }
            />
            <Tab
              key="routers"
              textValue={t('gateway.routers')}
              title={
                <div className="flex items-center gap-1.5">
                  <Route className="w-3.5 h-3.5" />
                  <span>{t('gateway.routers')}</span>
                  <Chip
                    size="sm"
                    variant="flat"
                    color={activeSection === 'routers' ? 'primary' : 'default'}
                    className="h-5 min-w-5 px-1.5 text-[11px]"
                  >
                    {routerCount}
                  </Chip>
                </div>
              }
            />
            <Tab
              key="prompts"
              textValue={t('gateway.prompts')}
              title={
                <div className="flex items-center gap-1.5">
                  <MessageSquare className="w-3.5 h-3.5" />
                  <span>{t('gateway.prompts')}</span>
                  <Chip
                    size="sm"
                    variant="flat"
                    color={activeSection === 'prompts' ? 'primary' : 'default'}
                    className="h-5 min-w-5 px-1.5 text-[11px]"
                  >
                    {promptCount}
                  </Chip>
                </div>
              }
            />
          </Tabs>

          <div>
            {activeSection === 'http-servers' && (
              <ServersConfig parsedConfig={parsedConfig || defaultConfig} updateConfig={updateConfig} />
            )}
            {activeSection === 'mcp-servers' && (
              <MCPServersConfig
                parsedConfig={parsedConfig || defaultConfig}
                updateConfig={updateConfig}
              />
            )}
            {activeSection === 'routers' && (
              <RouterConfig
                parsedConfig={parsedConfig || defaultConfig}
                updateConfig={updateConfig}
                tenants={tenants}
              />
            )}
            {activeSection === 'prompts' && (
              <PromptsConfig
                parsedConfig={parsedConfig || defaultConfig}
                updateConfig={updateConfig}
              />
            )}
          </div>
        </div>
      )}
    </div>
  );
}
