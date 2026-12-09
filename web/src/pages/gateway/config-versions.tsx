import dayjs from 'dayjs';
import yaml from 'js-yaml';
import { useEffect, useState, useCallback } from 'react';
import ReactDiffViewer from 'react-diff-viewer-continued';
import { useTranslation } from 'react-i18next';
import { useSearchParams } from 'react-router-dom';

import LocalIcon from '@/components/LocalIcon';
import { useTheme } from '@/hooks/useTheme';
import { getMCPConfigVersions, setActiveVersion, getMCPConfigNames, getTenants } from '@/services/api';
import type { MCPConfigVersion } from '@/types/mcp';
import { Tenant } from '@/types/user';

export function ConfigVersionsPage() {
  const { t } = useTranslation();
  const { isDark } = useTheme();
  const [searchParams, setSearchParams] = useSearchParams();
  const [versions, setVersions] = useState<MCPConfigVersion[]>([]);
  const [loading, setLoading] = useState(false);
  const [configNames, setConfigNames] = useState<string[]>([]);
  const [tenants, setTenants] = useState<Tenant[]>([]);
  const [selectedConfig, setSelectedConfig] = useState<string | undefined>(searchParams.get('name') || undefined);
  const [selectedTenant, setSelectedTenant] = useState<string | undefined>(searchParams.get('tenant') || undefined);
  const [compareModalVisible, setCompareModalVisible] = useState(false);
  const [selectedVersions, setSelectedVersions] = useState<{ old?: MCPConfigVersion; new?: MCPConfigVersion }>({});
  const [showDiffOnly, setShowDiffOnly] = useState(true);

  const fetchConfigNames = useCallback(async () => {
    try {
      const names = await getMCPConfigNames(selectedTenant);
      setConfigNames(names);
    } catch (error) {
      console.error('Failed to fetch config names:', error);
    }
  }, [selectedTenant]);

  const fetchTenants = useCallback(async () => {
    try {
      const data = await getTenants();
      setTenants(data);
    } catch (error) {
      console.error('Failed to fetch tenants:', error);
    }
  }, []);

  const fetchVersions = useCallback(async (name?: string) => {
    setLoading(true);
    try {
      const response = await getMCPConfigVersions(selectedTenant, name);
      setVersions(response.data || []);
    } catch (error) {
      console.error('Failed to fetch config versions:', error);
    } finally {
      setLoading(false);
    }
  }, [selectedTenant]);

  useEffect(() => {
    fetchTenants();
  }, [fetchTenants]);

  useEffect(() => {
    if (selectedTenant) {
      fetchConfigNames();
    } else {
      setConfigNames([]);
    }
  }, [selectedTenant, fetchConfigNames]);

  useEffect(() => {
    fetchVersions(selectedConfig);
  }, [selectedTenant, selectedConfig, fetchVersions]);

  const handleSetActive = async (name: string, version: number) => {
    try {
      await setActiveVersion(selectedTenant || 'default', name, version);
      fetchVersions(selectedConfig);
    } catch (error) {
      console.error('Failed to set config active version:', error);
    }
  };

  const handleConfigChange = (value: string) => {
    const nextVal = value || undefined;
    setSelectedConfig(nextVal);
    const params: Record<string, string> = {};
    if (nextVal) {
      params.name = nextVal;
    }
    if (selectedTenant) {
      params.tenant = selectedTenant;
    }
    setSearchParams(params);
  };

  const handleTenantChange = (value: string) => {
    const nextVal = value || undefined;
    setSelectedTenant(nextVal);
    setSelectedConfig(undefined);
    const params: Record<string, string> = {};
    if (nextVal) {
      params.tenant = nextVal;
    }
    setSearchParams(params);
  };

  const handleCompareWithPrevious = (record: MCPConfigVersion) => {
    const sameConfigVersions = versions
      .filter(v => v.name === record.name)
      .sort((a, b) => b.version - a.version);

    const currentIndex = sameConfigVersions.findIndex(v => v.version === record.version);

    if (currentIndex < sameConfigVersions.length - 1) {
      setSelectedVersions({
        old: sameConfigVersions[currentIndex + 1],
        new: record
      });
      setCompareModalVisible(true);
    }
  };

  const handleCompareWithLatest = (record: MCPConfigVersion) => {
    const latestVersion = versions.find(v => v.name === record.name && v.is_active);
    if (latestVersion && latestVersion.version !== record.version) {
      setSelectedVersions({
        old: record,
        new: latestVersion
      });
      setCompareModalVisible(true);
    }
  };

  const parseJsonString = (jsonStr: string) => {
    try {
      return JSON.parse(jsonStr);
    } catch (e) {
      console.error('Failed to parse JSON string:', e);
      return [];
    }
  };

  const getConfigContent = (version: MCPConfigVersion) => {
    const config = {
      name: version.name,
      tenant: version.tenant,
      createdAt: version.created_at,
      routers: parseJsonString(version.routers),
      servers: parseJsonString(version.servers),
      tools: parseJsonString(version.tools),
      mcp_servers: parseJsonString(version.mcp_servers)
    };
    return yaml.dump(config, {
      indent: 2,
      lineWidth: -1,
      noRefs: true,
      sortKeys: false
    });
  };

  return (
    <div>
      <div className="page-head">
        <h1>{t('mcp.configVersions.title')}</h1>
        <div className="row">
          <button type="button" className="small" onClick={() => fetchVersions(selectedConfig)}>
            <LocalIcon icon="lucide:refresh-cw" width={15} height={15} />
            {t('common.refresh', 'Refresh')}
          </button>
        </div>
      </div>

      <div className="filters">
        <label className="field">
          <span>{t('mcp.configVersions.tenant')}</span>
          <select
            aria-label={t('mcp.configVersions.select_tenant')}
            value={selectedTenant || ''}
            onChange={(e) => handleTenantChange(e.target.value)}
          >
            <option value="">{t('mcp.configVersions.select_tenant')}</option>
            {tenants.map((tenant) => (
              <option key={tenant.name} value={tenant.name}>
                {tenant.name}
              </option>
            ))}
          </select>
        </label>

        <label className="field">
          <span>{t('mcp.configVersions.name')}</span>
          <select
            aria-label={t('mcp.configVersions.select_config')}
            value={selectedConfig || ''}
            onChange={(e) => handleConfigChange(e.target.value)}
          >
            <option value="">{t('mcp.configVersions.select_config')}</option>
            {configNames.map((name) => (
              <option key={name} value={name}>
                {name}
              </option>
            ))}
          </select>
        </label>
      </div>

      {loading ? (
        <p className="placeholder">{t('common.loading')}</p>
      ) : versions.length === 0 ? (
        <div className="empty">{t('common.no_data', 'No version history')}</div>
      ) : (
        <div className="table-wrap">
          <table>
            <thead>
              <tr>
                <th>{t('mcp.configVersions.name')}</th>
                <th>{t('mcp.configVersions.tenant')}</th>
                <th className="num">{t('mcp.configVersions.version')}</th>
                <th>{t('mcp.configVersions.created_by')}</th>
                <th>{t('mcp.configVersions.created_at')}</th>
                <th>{t('mcp.configVersions.action_type')}</th>
                <th>{t('mcp.configVersions.active')}</th>
                <th className="actions">{t('mcp.configVersions.actions')}</th>
              </tr>
            </thead>
            <tbody>
              {versions.map((record) => (
                <tr key={`${record.name}-${record.version}`}>
                  <td><strong>{record.name}</strong></td>
                  <td><span className="chip">{record.tenant}</span></td>
                  <td className="num">v{record.version}</td>
                  <td>{record.created_by}</td>
                  <td className="nowrap">{dayjs(record.created_at).format('YYYY-MM-DD HH:mm:ss')}</td>
                  <td>
                    <span className="chip">
                      {t(`mcp.configVersions.action_types.${record.action_type.toLowerCase()}`)}
                    </span>
                  </td>
                  <td>
                    <span className={`status ${record.is_active ? 'good' : ''}`}>
                      {record.is_active ? t('mcp.configVersions.active') : t('mcp.configVersions.inactive')}
                    </span>
                  </td>
                  <td className="actions">
                    <div style={{ display: 'inline-flex', gap: '6px' }}>
                      {!record.is_active && (
                        <button
                          type="button"
                          className="small primary"
                          title={t('mcp.configVersions.rollback')}
                          onClick={() => handleSetActive(record.name, record.version)}
                        >
                          <LocalIcon icon="heroicons:arrow-uturn-left" width={14} height={14} />
                          {t('mcp.configVersions.rollback')}
                        </button>
                      )}
                      {!record.is_active && record.version > 1 && (
                        <button
                          type="button"
                          className="small"
                          title={t('mcp.configVersions.compare_with_previous')}
                          onClick={() => handleCompareWithPrevious(record)}
                        >
                          <LocalIcon icon="heroicons:chevron-left" width={14} height={14} />
                        </button>
                      )}
                      {!record.is_active && record.version < versions.length && (
                        <button
                          type="button"
                          className="small"
                          title={t('mcp.configVersions.compare_with_latest')}
                          onClick={() => handleCompareWithLatest(record)}
                        >
                          <LocalIcon icon="heroicons:chevron-right" width={14} height={14} />
                        </button>
                      )}
                    </div>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}

      {/* Compare Versions Dialog */}
      {compareModalVisible && (
        <div className="h5i-backdrop" onClick={() => setCompareModalVisible(false)}>
          <div className="h5i-dialog wide" onClick={(e) => e.stopPropagation()} role="dialog" aria-modal="true">
            <div className="dialog-body">
              <div className="card-head" style={{ marginBottom: 0 }}>
                <h2>{t('mcp.configVersions.compare_versions')}</h2>
                <button
                  type="button"
                  className="small"
                  onClick={() => setShowDiffOnly(!showDiffOnly)}
                  title={showDiffOnly ? t('mcp.configVersions.show_all') : t('mcp.configVersions.show_diff_only')}
                >
                  {showDiffOnly ? t('mcp.configVersions.show_all') : t('mcp.configVersions.show_diff_only')}
                </button>
              </div>

              {selectedVersions.old && selectedVersions.new && (
                <div>
                  <div style={{ display: 'flex', gap: '24px', marginBottom: '12px', fontSize: '13px', color: 'var(--ink-2)' }}>
                    <div>
                      <strong>{t('mcp.configVersions.version')} {selectedVersions.old.version}</strong>
                      {' · '}
                      {dayjs(selectedVersions.old.created_at).format('YYYY-MM-DD HH:mm:ss')}
                    </div>
                    <div>
                      <strong>{t('mcp.configVersions.version')} {selectedVersions.new.version}</strong>
                      {' · '}
                      {dayjs(selectedVersions.new.created_at).format('YYYY-MM-DD HH:mm:ss')}
                    </div>
                  </div>

                  <div className="table-wrap">
                    <ReactDiffViewer
                      oldValue={getConfigContent(selectedVersions.old)}
                      newValue={getConfigContent(selectedVersions.new)}
                      splitView={true}
                      leftTitle={`${t('mcp.configVersions.version')} ${selectedVersions.old.version}`}
                      rightTitle={`${t('mcp.configVersions.version')} ${selectedVersions.new.version}`}
                      showDiffOnly={showDiffOnly}
                      extraLinesSurroundingDiff={3}
                      useDarkTheme={isDark}
                      disableWordDiff={false}
                      hideLineNumbers={false}
                      styles={{
                        variables: {
                          dark: {
                            diffViewerBackground: '#1a1a19',
                            diffViewerColor: '#f0efec',
                            addedBackground: '#0d2a1e',
                            addedColor: '#f0efec',
                            removedBackground: '#2a0d0d',
                            removedColor: '#f0efec',
                            wordAddedBackground: '#0d2a1e',
                            wordRemovedBackground: '#2a0d0d',
                            codeFoldGutterBackground: '#242423',
                            codeFoldBackground: '#242423',
                            codeFoldContentColor: '#c3c2b7',
                            gutterBackground: '#242423',
                            gutterColor: '#9a9890',
                            addedGutterBackground: '#0d2a1e',
                            removedGutterBackground: '#2a0d0d',
                            gutterBackgroundDark: '#242423',
                            highlightBackground: '#242423',
                            highlightGutterBackground: '#242423',
                          },
                          light: {
                            diffViewerBackground: '#fcfcfb',
                            diffViewerColor: '#0b0b0b',
                            addedBackground: '#e6ffed',
                            addedColor: '#0b0b0b',
                            removedBackground: '#ffeef0',
                            removedColor: '#0b0b0b',
                            wordAddedBackground: '#acf2bd',
                            wordRemovedBackground: '#fdb8c0',
                            codeFoldGutterBackground: '#f0efec',
                            codeFoldBackground: '#f0efec',
                            codeFoldContentColor: '#52514e',
                            gutterBackground: '#f0efec',
                            gutterColor: '#6e6d68',
                            addedGutterBackground: '#e6ffed',
                            removedGutterBackground: '#ffeef0',
                            gutterBackgroundDark: '#f0efec',
                            highlightBackground: '#f0efec',
                            highlightGutterBackground: '#f0efec',
                          },
                        },
                        contentText: {
                          fontFamily: 'var(--mono)',
                          fontSize: '13px',
                          lineHeight: '1.5',
                        },
                      }}
                    />
                  </div>
                </div>
              )}

              <div className="dialog-actions">
                <button type="button" className="primary" onClick={() => setCompareModalVisible(false)}>
                  {t('common.close')}
                </button>
              </div>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
