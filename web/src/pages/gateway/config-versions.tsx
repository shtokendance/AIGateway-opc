import {
  Button,
  Card,
  CardHeader,
  Chip,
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
} from '@heroui/react';
import dayjs from 'dayjs';
import yaml from 'js-yaml';
import { ArrowLeftRight, ChevronLeft, ChevronRight, RefreshCw, RotateCcw, Trash2 } from 'lucide-react';
import { useCallback, useEffect, useMemo, useState } from 'react';
import ReactDiffViewer from 'react-diff-viewer-continued';
import { useTranslation } from 'react-i18next';
import { useSearchParams } from 'react-router-dom';

import { useTheme } from '@/hooks/useTheme';
import {
  clearConfigHistory,
  getMCPConfigNames,
  getMCPConfigVersions,
  getTenants,
  setActiveVersion,
} from '@/services/api';
import type { MCPConfigVersion } from '@/types/mcp';
import { Tenant } from '@/types/user';
import { FAST_MODAL_PROPS, getFastModalClassNames } from '@/utils/modal';
import { toast } from '@/utils/toast';
import { PRO_BUTTON, PRO_CARD, PRO_MODAL_CLASSNAMES, PRO_TABLE_CLASSNAMES } from '@/utils/ui';

export function ConfigVersionsPage() {
  const { t } = useTranslation();
  const { isDark } = useTheme();
  const [searchParams, setSearchParams] = useSearchParams();
  const [versions, setVersions] = useState<MCPConfigVersion[]>([]);
  const [loading, setLoading] = useState(false);
  const [configNames, setConfigNames] = useState<string[]>([]);
  const [tenants, setTenants] = useState<Tenant[]>([]);
  const [selectedConfig, setSelectedConfig] = useState<string | undefined>(
    searchParams.get('name') || undefined,
  );
  const [selectedTenant, setSelectedTenant] = useState<string | undefined>(
    searchParams.get('tenant') || undefined,
  );
  const [compareModalVisible, setCompareModalVisible] = useState(false);
  const [selectedVersions, setSelectedVersions] = useState<{
    old?: MCPConfigVersion;
    new?: MCPConfigVersion;
  }>({});
  const [showDiffOnly, setShowDiffOnly] = useState(true);
  const [clearTarget, setClearTarget] = useState<{
    tenant: string;
    name: string;
    version: number;
    historyCount: number;
  } | null>(null);
  const [clearing, setClearing] = useState(false);

  const handleConfirmClearHistory = async () => {
    if (!clearTarget) return;
    setClearing(true);
    try {
      await clearConfigHistory(clearTarget.tenant, clearTarget.name);
      toast.success(t('mcp.configVersions.clear_history_success'));
      setClearTarget(null);
      fetchVersions(selectedConfig);
    } catch {
      toast.error(t('mcp.configVersions.clear_history_failed'));
    } finally {
      setClearing(false);
    }
  };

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

  const fetchVersions = useCallback(
    async (name?: string) => {
      setLoading(true);
      try {
        const response = await getMCPConfigVersions(selectedTenant, name);
        setVersions(response.data || []);
      } catch (error) {
        console.error('Failed to fetch config versions:', error);
      } finally {
        setLoading(false);
      }
    },
    [selectedTenant],
  );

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
      .filter((v) => v.name === record.name)
      .sort((a, b) => b.version - a.version);

    const currentIndex = sameConfigVersions.findIndex((v) => v.version === record.version);

    if (currentIndex < sameConfigVersions.length - 1) {
      setSelectedVersions({
        old: sameConfigVersions[currentIndex + 1],
        new: record,
      });
      setCompareModalVisible(true);
    }
  };

  const handleCompareWithLatest = (record: MCPConfigVersion) => {
    const latestVersion = versions.find((v) => v.name === record.name && v.is_active);
    if (latestVersion && latestVersion.version !== record.version) {
      setSelectedVersions({
        old: record,
        new: latestVersion,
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
      mcp_servers: parseJsonString(version.mcp_servers),
    };
    return yaml.dump(config, {
      indent: 2,
      lineWidth: -1,
      noRefs: true,
      sortKeys: false,
    });
  };

  const tenantItems = useMemo(
    () => [
      { key: '__all__', label: t('mcp.configVersions.select_tenant') },
      ...tenants.map((tn) => ({ key: tn.name, label: tn.name })),
    ],
    [t, tenants],
  );

  const configItems = useMemo(() => {
    const base = [
      { key: '__all__', label: t('mcp.configVersions.select_config') },
      ...configNames.map((n) => ({ key: n, label: n })),
    ];
    if (selectedConfig && !base.some((i) => i.key === selectedConfig)) {
      base.push({ key: selectedConfig, label: selectedConfig });
    }
    return base;
  }, [t, configNames, selectedConfig]);

  const groupedRows = useMemo(() => {
    const groups = new Map<string, MCPConfigVersion[]>();
    for (const v of versions) {
      const key = `${v.tenant}:${v.name}`;
      const list = groups.get(key);
      if (list) list.push(v);
      else groups.set(key, [v]);
    }
    const rows: Array<{ record: MCPConfigVersion; isHistory: boolean; isGroupStart: boolean }> = [];
    for (const group of groups.values()) {
      const sorted = [...group].sort(
        (a, b) => Number(b.is_active) - Number(a.is_active) || b.version - a.version,
      );
      sorted.forEach((record, idx) => {
        rows.push({ record, isHistory: !record.is_active, isGroupStart: idx === 0 });
      });
    }
    return rows;
  }, [versions]);

  return (
    <div className="flex flex-col gap-4">
      {/* Page Header */}
      <div className="flex flex-wrap items-center justify-between gap-3 px-1">
        <div>
          <h1 className="text-[26px] leading-8 font-medium tracking-tight text-foreground">
            {t('mcp.configVersions.title')}
          </h1>
          <p className="text-[13px] text-default-500 mt-1">
            {t('mcp.configVersions.subtitle')}
          </p>
        </div>
        <Button
          isIconOnly
          size="sm"
          variant="flat"
          radius="full"
          className="w-10 h-10 bg-white dark:bg-zinc-900 border border-black/[0.06] dark:border-white/10 text-default-700 shadow-sm"
          aria-label={t('common.refresh')}
          onPress={() => fetchVersions(selectedConfig)}
        >
          <RefreshCw className="w-4 h-4" />
        </Button>
      </div>

      {/* Unified Filter & Table Card */}
      <Card shadow="none" className={PRO_CARD}>
        <CardHeader className="flex flex-wrap items-center justify-between gap-3 px-5 pt-5 pb-4">
          <div className="flex items-baseline gap-2 shrink-0">
            <h2 className="text-lg font-medium tracking-tight text-foreground">
              {t('mcp.configVersions.title')}
            </h2>
            <span className="text-sm text-default-400 tabular-nums">
              {versions.length}
            </span>
          </div>
          <div className="flex flex-wrap items-center gap-2">
            <Select
              size="sm"
              variant="flat"
              radius="full"
              disallowEmptySelection
              className="w-36"
              aria-label={t('mcp.configVersions.select_tenant')}
              items={tenantItems}
              selectedKeys={[selectedTenant || '__all__']}
              classNames={{
                trigger: 'h-9 min-h-9 bg-[#f4f4f7] dark:bg-zinc-900 border-0 shadow-none data-[hover=true]:bg-[#ececf1]',
                value: 'text-[13px] font-medium',
              }}
              onSelectionChange={(keys) => {
                const first = Array.from(keys)[0];
                if (first !== undefined) {
                  handleTenantChange(first === '__all__' ? '' : String(first));
                }
              }}
            >
              {(item) => <SelectItem key={item.key}>{item.label}</SelectItem>}
            </Select>

            <Select
              size="sm"
              variant="flat"
              radius="full"
              disallowEmptySelection
              className="w-44"
              aria-label={t('mcp.configVersions.select_config')}
              items={configItems}
              selectedKeys={[selectedConfig || '__all__']}
              classNames={{
                trigger: 'h-9 min-h-9 bg-[#f4f4f7] dark:bg-zinc-900 border-0 shadow-none data-[hover=true]:bg-[#ececf1]',
                value: 'text-[13px] font-medium',
              }}
              onSelectionChange={(keys) => {
                const first = Array.from(keys)[0];
                if (first !== undefined) {
                  handleConfigChange(first === '__all__' ? '' : String(first));
                }
              }}
            >
              {(item) => <SelectItem key={item.key}>{item.label}</SelectItem>}
            </Select>
          </div>
        </CardHeader>

        {loading ? (
          <div className="flex items-center justify-center py-16">
            <Spinner label={t('common.loading')} color="primary" />
          </div>
        ) : versions.length === 0 ? (
          <div className="p-16 text-center text-sm text-default-500">
            {t('common.no_data')}
          </div>
        ) : (
        <div className="overflow-x-auto">
        <Table
          removeWrapper
          aria-label={t('mcp.configVersions.title')}
          shadow="none"
          classNames={{
            ...PRO_TABLE_CLASSNAMES,
            table: 'table-fixed w-full min-w-[960px]',
            td: `${PRO_TABLE_CLASSNAMES.td} py-2.5`,
          }}
        >
          <TableHeader>
            <TableColumn width="24%">{t('mcp.configVersions.name')}</TableColumn>
            <TableColumn width={76} className="hidden lg:table-cell">{t('mcp.configVersions.tenant')}</TableColumn>
            <TableColumn width={46} align="end">{t('mcp.configVersions.version')}</TableColumn>
            <TableColumn width={72} className="hidden lg:table-cell">{t('mcp.configVersions.created_by')}</TableColumn>
            <TableColumn width={132} className="hidden lg:table-cell">{t('mcp.configVersions.created_at')}</TableColumn>
            <TableColumn width={76} className="hidden xl:table-cell">{t('mcp.configVersions.action_type')}</TableColumn>
            <TableColumn width={104} className="whitespace-nowrap">{t('mcp.configVersions.active')}</TableColumn>
            <TableColumn width={276} align="end">{t('mcp.configVersions.actions')}</TableColumn>
          </TableHeader>
          <TableBody>
            {groupedRows.map(({ record, isHistory, isGroupStart }) => (
              <TableRow
                key={`${record.tenant}-${record.name}-${record.version}`}
                className={record.is_active ? 'bg-lime/25 dark:bg-lime/5' : isGroupStart ? 'border-t border-black/[0.08]' : ''}
              >
                <TableCell className={isHistory ? 'pl-9 relative' : 'pl-4'}>
                  {isHistory && (
                    <span aria-hidden="true" className="absolute left-[21px] top-0 bottom-0 w-px bg-default-300 dark:bg-zinc-700" />
                  )}
                  <div className="flex items-center gap-2 min-w-0">
                    <span className={`block truncate text-[13px] ${record.is_active ? 'font-semibold text-foreground' : 'font-normal text-default-500'}`} title={record.name}>
                      {record.name}
                    </span>
                    {record.is_active && (
                      <span className="inline-flex items-center h-5 px-1.5 rounded-md bg-[#18181b] text-white text-[10px] font-medium shrink-0">
                        {t('mcp.configVersions.current_badge')}
                      </span>
                    )}
                  </div>
                </TableCell>
                <TableCell>
                  <Chip size="sm" variant="flat" className="h-5 max-w-full px-1.5 font-mono text-[11px]">
                    <span className="truncate">{record.tenant}</span>
                  </Chip>
                </TableCell>
                <TableCell>
                  <span className={`font-mono text-xs tabular-nums ${isHistory ? 'text-default-400' : 'font-medium text-foreground'}`}>v{record.version}</span>
                </TableCell>
                <TableCell className="truncate text-xs text-default-600">{record.created_by}</TableCell>
                <TableCell className="whitespace-nowrap text-xs text-default-500 tabular-nums">
                  {dayjs(record.created_at).format('YYYY-MM-DD HH:mm:ss')}
                </TableCell>
                <TableCell>
                  <Chip size="sm" variant="flat">
                    {t(`mcp.configVersions.action_types.${record.action_type.toLowerCase()}`)}
                  </Chip>
                </TableCell>
                <TableCell>
                  <span className={`inline-flex items-center gap-1.5 h-6 px-2.5 rounded-full text-xs font-medium whitespace-nowrap ${record.is_active ? 'bg-lime text-lime-ink' : 'bg-[#f4f4f7] text-default-500'}`}>
                    <span className={`w-1.5 h-1.5 rounded-full ${record.is_active ? 'bg-lime-ink' : 'bg-default-400'}`} />
                    {record.is_active
                      ? t('mcp.configVersions.active')
                      : t('mcp.configVersions.inactive')}
                  </span>
                </TableCell>
                <TableCell>
                  <div className="inline-flex items-center justify-end gap-1.5 whitespace-nowrap">
                    {record.is_active &&
                      groupedRows.some(
                        (r) =>
                          r.isHistory &&
                          r.record.tenant === record.tenant &&
                          r.record.name === record.name,
                      ) && (
                        <Button
                          size="sm"
                          radius="full"
                          variant="flat"
                          className="h-7 px-2.5 text-xs font-medium bg-danger-50 text-danger hover:bg-danger-100"
                          startContent={<Trash2 className="w-3 h-3" />}
                          aria-label={t('mcp.configVersions.clear_history_title')}
                          onPress={() =>
                            setClearTarget({
                              tenant: record.tenant,
                              name: record.name,
                              version: record.version,
                              historyCount: groupedRows.filter(
                                (r) =>
                                  r.isHistory &&
                                  r.record.tenant === record.tenant &&
                                  r.record.name === record.name,
                              ).length,
                            })
                          }
                        >
                          {t('mcp.configVersions.clear_history')}
                        </Button>
                      )}
                    {!record.is_active && (
                      <>
                        <Button
                          size="sm"
                          radius="full"
                          variant="flat"
                          className="h-7 px-2.5 text-xs font-medium bg-lavender-soft text-lavender-ink"
                          startContent={<RotateCcw className="w-3 h-3" />}
                          aria-label={t('mcp.configVersions.rollback')}
                          onPress={() => handleSetActive(record.name, record.version)}
                        >
                          {t('mcp.configVersions.rollback_short')}
                        </Button>
                        <Button
                          size="sm"
                          radius="full"
                          variant="flat"
                          isDisabled={record.version <= 1}
                          className="h-7 px-2.5 text-xs font-medium bg-[#f4f4f7] dark:bg-zinc-800 text-default-700 dark:text-zinc-200"
                          startContent={<ChevronLeft className="w-3 h-3" />}
                          aria-label={t('mcp.configVersions.compare_with_previous')}
                          onPress={() => handleCompareWithPrevious(record)}
                        >
                          {t('mcp.configVersions.prev_short')}
                        </Button>
                        <Button
                          size="sm"
                          radius="full"
                          variant="flat"
                          isDisabled={record.version >= versions.length}
                          className="h-7 px-2.5 text-xs font-medium bg-[#f4f4f7] dark:bg-zinc-800 text-default-700 dark:text-zinc-200"
                          endContent={<ChevronRight className="w-3 h-3" />}
                          aria-label={t('mcp.configVersions.compare_with_latest')}
                          onPress={() => handleCompareWithLatest(record)}
                        >
                          {t('mcp.configVersions.latest_short')}
                        </Button>
                      </>
                    )}
                  </div>
                </TableCell>
              </TableRow>
            ))}
          </TableBody>
        </Table>
        </div>
        )}
      </Card>

      {/* Clear History Confirmation Modal */}
      <Modal
        isOpen={Boolean(clearTarget)}
        onOpenChange={(open) => {
          if (!open && !clearing) setClearTarget(null);
        }}
        size="sm"
        {...FAST_MODAL_PROPS}
      >
        <ModalContent>
          {() => (
            <>
              <ModalHeader className={PRO_MODAL_CLASSNAMES.header}>
                {t('mcp.configVersions.clear_history_title')}
              </ModalHeader>
              <ModalBody className={PRO_MODAL_CLASSNAMES.body}>
                <p className="text-sm text-default-700 leading-relaxed">
                  {clearTarget &&
                    t('mcp.configVersions.clear_history_confirm', {
                      name: clearTarget.name,
                      count: clearTarget.historyCount,
                      version: clearTarget.version,
                    })}
                </p>
              </ModalBody>
              <ModalFooter className={PRO_MODAL_CLASSNAMES.footer}>
                <Button
                  variant="flat"
                  radius="full"
                  className={PRO_BUTTON.secondary}
                  isDisabled={clearing}
                  onPress={() => setClearTarget(null)}
                >
                  {t('common.cancel')}
                </Button>
                <Button
                  color="danger"
                  radius="full"
                  className="h-9 px-4 rounded-full font-medium shadow-sm"
                  isLoading={clearing}
                  startContent={!clearing ? <Trash2 className="w-3.5 h-3.5" /> : undefined}
                  onPress={handleConfirmClearHistory}
                >
                  {t('mcp.configVersions.clear_history')}
                </Button>
              </ModalFooter>
            </>
          )}
        </ModalContent>
      </Modal>

      {/* Compare Versions Modal */}
      <Modal
        isOpen={compareModalVisible}
        onOpenChange={setCompareModalVisible}
        size="5xl"
        scrollBehavior="inside"
        {...FAST_MODAL_PROPS}
        classNames={getFastModalClassNames({ base: 'max-h-[92vh]' })}
      >
        <ModalContent>
          {(onClose) => (
            <>
              <ModalHeader className={`${PRO_MODAL_CLASSNAMES.header} flex items-center justify-between gap-3 pr-10`}>
                <span>{t('mcp.configVersions.compare_versions')}</span>
                <Button
                  size="sm"
                  variant="bordered"
                  startContent={<ArrowLeftRight className="w-3.5 h-3.5" />}
                  onPress={() => setShowDiffOnly((prev) => !prev)}
                >
                  {showDiffOnly
                    ? t('mcp.configVersions.show_all')
                    : t('mcp.configVersions.show_diff_only')}
                </Button>
              </ModalHeader>
              <ModalBody className={PRO_MODAL_CLASSNAMES.body}>
                {selectedVersions.old && selectedVersions.new && (
                  <div className="space-y-3">
                    <div className="flex flex-wrap gap-6 text-xs text-default-500">
                      <div>
                        <strong className="text-foreground">
                          {t('mcp.configVersions.version')} {selectedVersions.old.version}
                        </strong>
                        {' · '}
                        {dayjs(selectedVersions.old.created_at).format('YYYY-MM-DD HH:mm:ss')}
                      </div>
                      <div>
                        <strong className="text-foreground">
                          {t('mcp.configVersions.version')} {selectedVersions.new.version}
                        </strong>
                        {' · '}
                        {dayjs(selectedVersions.new.created_at).format('YYYY-MM-DD HH:mm:ss')}
                      </div>
                    </div>

                    <div className="rounded-large border border-divider overflow-x-auto bg-content1">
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
                              diffViewerBackground: '#111827',
                              diffViewerColor: '#f1f5f9',
                              addedBackground: '#052e16',
                              addedColor: '#f1f5f9',
                              removedBackground: '#3f1515',
                              removedColor: '#f1f5f9',
                              wordAddedBackground: '#14532d',
                              wordRemovedBackground: '#7f1d1d',
                              codeFoldGutterBackground: '#1e293b',
                              codeFoldBackground: '#1e293b',
                              codeFoldContentColor: '#cbd5e1',
                              gutterBackground: '#1e293b',
                              gutterColor: '#94a3b8',
                              addedGutterBackground: '#052e16',
                              removedGutterBackground: '#3f1515',
                              gutterBackgroundDark: '#1e293b',
                              highlightBackground: '#1e293b',
                              highlightGutterBackground: '#1e293b',
                            },
                            light: {
                              diffViewerBackground: '#ffffff',
                              diffViewerColor: '#0f172a',
                              addedBackground: '#ecfdf5',
                              addedColor: '#0f172a',
                              removedBackground: '#fef2f2',
                              removedColor: '#0f172a',
                              wordAddedBackground: '#bbf7d0',
                              wordRemovedBackground: '#fecaca',
                              codeFoldGutterBackground: '#f1f5f9',
                              codeFoldBackground: '#f1f5f9',
                              codeFoldContentColor: '#475569',
                              gutterBackground: '#f8fafc',
                              gutterColor: '#64748b',
                              addedGutterBackground: '#ecfdf5',
                              removedGutterBackground: '#fef2f2',
                              gutterBackgroundDark: '#f1f5f9',
                              highlightBackground: '#f1f5f9',
                              highlightGutterBackground: '#f1f5f9',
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
              </ModalBody>
              <ModalFooter className={PRO_MODAL_CLASSNAMES.footer}>
                <Button color="primary" radius="full" className={PRO_BUTTON.primary} onPress={onClose}>
                  {t('common.close')}
                </Button>
              </ModalFooter>
            </>
          )}
        </ModalContent>
      </Modal>
    </div>
  );
}
