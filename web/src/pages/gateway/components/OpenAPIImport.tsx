import {
  Button,
  Chip,
  Dropdown,
  DropdownItem,
  DropdownMenu,
  DropdownTrigger,
  Input,
  Textarea,
} from '@heroui/react';
import yaml from 'js-yaml';
import React, { useCallback, useEffect, useMemo, useState } from 'react';
import { useDropzone } from 'react-dropzone';
import { useTranslation } from 'react-i18next';

import LocalIcon from '@/components/LocalIcon';
import { getTenants, importOpenAPI, previewOpenAPI } from '@/services/api';
import type { OpenAPIPreviewResult, Tenant } from '@/types/gateway';
import { toast } from '@/utils/toast.ts';

interface OpenAPIImportProps {
  onSuccess?: () => void;
  onCancel?: () => void;
  selectedTenant?: string;
}

const MAX_SERVICE_NAME_LEN = 50;

function extractScalarString(value: unknown): string {
  if (typeof value === 'string') return value.trim();
  if (typeof value === 'number' || typeof value === 'boolean') return String(value);
  return '';
}

function sanitizeClientServiceName(raw: string): string {
  const cleaned = raw
    .trim()
    .replace(/[^0-9A-Za-z\u4e00-\u9fff\p{L}\p{N}_.-]+/gu, '-')
    .replace(/^[-_.]+|[-_.]+$/g, '');
  return Array.from(cleaned).slice(0, MAX_SERVICE_NAME_LEN).join('');
}

async function parseOpenAPILocallyFallback(file: globalThis.File): Promise<OpenAPIPreviewResult> {
  const raw = (await file.text()).replace(/^\uFEFF/, '').trim();
  if (!raw) {
    throw new Error('Empty OpenAPI document');
  }

  let doc: Record<string, unknown> | null = null;
  let rawInfo: Record<string, unknown> | null = null;
  try {
    doc = JSON.parse(raw) as Record<string, unknown>;
    rawInfo = (doc?.info as Record<string, unknown>) ?? null;
  } catch {
    doc = yaml.load(raw) as Record<string, unknown>;
    // Use FAILSAFE_SCHEMA to keep YAML scalars like `version: 1.0` verbatim as strings.
    const rawDoc = yaml.load(raw, { schema: yaml.FAILSAFE_SCHEMA }) as Record<string, unknown>;
    rawInfo = (rawDoc?.info as Record<string, unknown>) ?? null;
  }

  if (!doc || typeof doc !== 'object') {
    throw new Error('Invalid OpenAPI specification');
  }

  const info = (doc.info && typeof doc.info === 'object' ? doc.info : {}) as Record<string, unknown>;
  const title = extractScalarString(rawInfo?.title ?? info.title);
  const name = sanitizeClientServiceName(title);
  const version = extractScalarString(rawInfo?.version ?? info.version);
  const servers = Array.isArray(doc.servers) ? (doc.servers as Array<Record<string, unknown>>) : [];
  const description =
    extractScalarString(rawInfo?.description ?? info.description) ||
    extractScalarString(rawInfo?.summary ?? info.summary) ||
    extractScalarString(servers[0]?.description);
  const specVersion =
    extractScalarString(doc.openapi) || extractScalarString(doc.swagger);
  const baseUrl = extractScalarString(servers[0]?.url);

  let toolsCount = 0;
  if (doc.paths && typeof doc.paths === 'object') {
    for (const pathItem of Object.values(doc.paths as Record<string, unknown>)) {
      if (!pathItem || typeof pathItem !== 'object') continue;
      for (const method of Object.keys(pathItem as Record<string, unknown>)) {
        if (['GET', 'POST', 'PUT', 'DELETE', 'PATCH'].includes(method.toUpperCase())) {
          toolsCount += 1;
        }
      }
    }
  }

  const asciiSlug = name
    .toLowerCase()
    .replace(/[^a-z0-9_-]+/g, '-')
    .replace(/^[-_]+|[-_]+$/g, '');

  return {
    name,
    title,
    description,
    version,
    specVersion,
    baseUrl,
    toolsCount,
    suggestedPrefix: asciiSlug,
  };
}

const OpenAPIImport: React.FC<OpenAPIImportProps> = ({
  onSuccess,
  onCancel,
  selectedTenant: inheritedTenant,
}) => {
  const { t } = useTranslation();
  const [tenants, setTenants] = useState<Tenant[]>([]);
  const [selectedTenant, setSelectedTenant] = useState<string>('');
  const [prefix, setPrefix] = useState('');
  const [loadingTenants, setLoadingTenants] = useState(false);

  const [selectedFile, setSelectedFile] = useState<globalThis.File | null>(null);
  const [preview, setPreview] = useState<OpenAPIPreviewResult | null>(null);
  const [serviceName, setServiceName] = useState('');
  const [serviceVersion, setServiceVersion] = useState('');
  const [serviceDescription, setServiceDescription] = useState('');
  const [nameTouched, setNameTouched] = useState(false);
  const [isParsing, setIsParsing] = useState(false);
  const [isImporting, setIsImporting] = useState(false);

  useEffect(() => {
    if (tenants.length === 0) {
      setLoadingTenants(true);
      getTenants()
        .then((data) => {
          setTenants(data);
          if (inheritedTenant) {
            const tenant = data.find((item: Tenant) => item.name === inheritedTenant);
            if (tenant) {
              setSelectedTenant(tenant.name);
            }
          } else if (data.length > 0) {
            setSelectedTenant(data[0].name);
          }
        })
        .catch(() => toast.error(t('errors.fetch_tenants')))
        .finally(() => setLoadingTenants(false));
    }
  }, [tenants.length, inheritedTenant, t]);

  const validateServiceName = useCallback(
    (value: string): string => {
      const trimmed = value.trim();
      if (!trimmed) {
        return t('gateway.service_name_required', 'Service name is required');
      }
      if (trimmed.includes('/') || trimmed.includes('\\') || trimmed.includes('..')) {
        return t('gateway.service_name_invalid_chars', 'Service name cannot contain /, \\ or ..');
      }
      if (Array.from(trimmed).length > MAX_SERVICE_NAME_LEN) {
        return t('gateway.service_name_too_long', 'Service name cannot exceed 50 characters');
      }
      return '';
    },
    [t],
  );

  const nameError = useMemo(() => {
    if (!preview && !nameTouched) return '';
    return validateServiceName(serviceName);
  }, [preview, nameTouched, serviceName, validateServiceName]);

  const onDrop = useCallback(
    async (acceptedFiles: globalThis.File[]) => {
      if (acceptedFiles.length === 0) {
        toast.error(t('errors.invalid_openapi_file'), { duration: 3000 });
        return;
      }

      const file = acceptedFiles[0];
      if (!/\.(json|ya?ml)$/i.test(file.name)) {
        toast.error(t('errors.invalid_openapi_file'), { duration: 3000 });
        return;
      }

      setIsParsing(true);
      try {
        let parsed: OpenAPIPreviewResult;
        try {
          parsed = await previewOpenAPI(file);
        } catch (err) {
          const status = (err as { response?: { status?: number } })?.response?.status;
          if (status === 404) {
            parsed = await parseOpenAPILocallyFallback(file);
          } else {
            throw err;
          }
        }
        setSelectedFile(file);
        setPreview(parsed);
        setServiceName(parsed.name || parsed.title || '');
        setServiceVersion(parsed.version || '');
        setServiceDescription(parsed.description || '');
        setNameTouched(false);
      } catch (err) {
        const backendErr = (err as { response?: { data?: { error?: string } } })?.response?.data?.error;
        toast.error(backendErr || t('errors.invalid_openapi_file'), { duration: 4000 });
      } finally {
        setIsParsing(false);
      }
    },
    [t],
  );

  const { getRootProps, getInputProps, isDragActive, open } = useDropzone({
    onDrop,
    accept: {
      'application/json': ['.json'],
      'application/yaml': ['.yaml', '.yml'],
      'application/x-yaml': ['.yaml', '.yml'],
      'text/yaml': ['.yaml', '.yml'],
      'text/x-yaml': ['.yaml', '.yml'],
      'text/plain': ['.yaml', '.yml', '.json'],
    },
    multiple: false,
    disabled: isParsing || isImporting,
  });

  const handleResetFile = () => {
    setSelectedFile(null);
    setPreview(null);
    setServiceName('');
    setServiceVersion('');
    setServiceDescription('');
    setNameTouched(false);
  };

  const handleConfirmImport = async () => {
    setNameTouched(true);
    const errMsg = validateServiceName(serviceName);
    if (errMsg) {
      toast.error(errMsg, { duration: 3000 });
      return;
    }
    if (!selectedFile) {
      toast.error(t('errors.invalid_openapi_file'), { duration: 3000 });
      return;
    }

    const tenantObj = tenants.find((item: Tenant) => item.name === selectedTenant);
    if (!tenantObj) {
      toast.error(t('errors.select_tenant_required', 'Please select a tenant'), {
        duration: 3000,
      });
      return;
    }

    setIsImporting(true);
    try {
      await importOpenAPI(selectedFile, tenantObj.name, prefix.trim(), {
        name: serviceName.trim(),
        description: serviceDescription.trim(),
        version: serviceVersion.trim(),
      });
      toast.success(t('errors.import_openapi_success'), { duration: 3000 });
      handleResetFile();
      onSuccess?.();
    } catch (err) {
      const backendErr = (err as { response?: { data?: { error?: string } } })?.response?.data?.error;
      toast.error(backendErr || t('errors.import_openapi_failed'), { duration: 4000 });
    } finally {
      setIsImporting(false);
    }
  };

  const selectedTenantPrefix = useMemo(() => {
    const found = tenants.find((item) => item.name === selectedTenant)?.prefix;
    return found ? `${found.replace(/\/+$/, '')}/` : '/';
  }, [tenants, selectedTenant]);

  const canSubmit =
    Boolean(selectedFile) &&
    Boolean(preview) &&
    Boolean(selectedTenant) &&
    !isParsing &&
    !isImporting &&
    validateServiceName(serviceName) === '';

  return (
    <div className="w-full space-y-6">
      {/* Hidden dropzone input stays mounted so "Change File" works cleanly */}
      <input {...getInputProps()} style={{ display: 'none' }} />

      {/* Tenant & Prefix Configuration */}
      <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
        <div className="space-y-2">
          <div className="flex items-center gap-2">
            <LocalIcon icon="lucide:building" className="text-base text-default-500" />
            <label className="text-sm font-medium">{t('gateway.tenant', 'Tenant')}</label>
          </div>
          <Dropdown isDisabled={loadingTenants || tenants.length === 0 || isImporting} className="w-full">
            <DropdownTrigger>
              <Button variant="flat" radius="lg" className="w-full justify-start h-11 bg-[#f4f4f7] dark:bg-zinc-900 border border-black/[0.05]" size="lg">
                {loadingTenants ? (
                  <div className="flex items-center gap-2">
                    <div className="w-4 h-4 border-2 border-lavender-strong border-t-transparent rounded-full animate-spin" />
                    {t('common.loading', 'Loading...')}
                  </div>
                ) : selectedTenant ? (
                  <div className="flex items-center gap-2">
                    <LocalIcon icon="lucide:check-circle" className="text-lime-ink" />
                    {tenants.find((item) => item.name === selectedTenant)?.name}
                  </div>
                ) : (
                  <div className="flex items-center gap-2">
                    <LocalIcon icon="lucide:building" className="text-default-400" />
                    {t('gateway.select_tenant', 'Select Tenant')}
                  </div>
                )}
              </Button>
            </DropdownTrigger>
            <DropdownMenu
              aria-label="Tenant List"
              selectionMode="single"
              selectedKeys={selectedTenant ? [selectedTenant] : []}
              onAction={(key) => setSelectedTenant(key as string)}
            >
              {tenants.map((tenant) => (
                <DropdownItem key={tenant.name}>
                  <div className="flex items-center gap-2">
                    <LocalIcon icon="lucide:building" className="text-lavender-ink" />
                    <span>{tenant.name}</span>
                    <span className="text-xs text-default-400">({tenant.prefix})</span>
                  </div>
                </DropdownItem>
              ))}
            </DropdownMenu>
          </Dropdown>
        </div>

        <div className="space-y-2">
          <div className="flex items-center gap-2">
            <LocalIcon icon="lucide:tag" className="text-base text-default-500" />
            <label className="text-sm font-medium">{t('gateway.prefix', 'Prefix')}</label>
          </div>
          <Input
            value={prefix}
            onChange={(e) => setPrefix(e.target.value)}
            isDisabled={isImporting}
            variant="bordered"
            radius="lg"
            classNames={{ inputWrapper: 'h-11 bg-white dark:bg-zinc-900 border-[#8e8e96] shadow-none' }}
            placeholder={
              preview?.suggestedPrefix || t('gateway.prefix_placeholder', 'Enter prefix (optional)')
            }
            size="lg"
            startContent={
              <div className="pointer-events-none flex items-center">
                <span className="text-default-400 text-small">{selectedTenantPrefix}</span>
              </div>
            }
          />
        </div>
      </div>

      {/* File Upload OR Parsed Preview & Edit Section */}
      {!preview ? (
        <div className="space-y-4">
          <div className="flex items-center gap-2">
            <LocalIcon icon="lucide:upload-cloud" className="text-lg text-default-600" />
            <h3 className="text-base font-semibold">
              {t('gateway.upload_openapi_file', 'Upload OpenAPI File')}
            </h3>
          </div>

          <div
            {...getRootProps()}
            className={`relative flex flex-col items-center justify-center p-8 border-2 border-dashed rounded-2xl cursor-pointer transition-all duration-200 ${
              isDragActive
                ? 'bg-lavender-soft border-lavender-strong'
                : 'bg-lavender-soft/25 border-lavender-strong/40 hover:border-lavender-strong hover:bg-lavender-soft/50'
            }`}
          >
            <div
              className={`p-3.5 rounded-full mb-4 transition-colors ${
                isDragActive ? 'bg-white text-lavender-ink shadow-sm' : 'bg-lavender-soft text-lavender-ink'
              }`}
            >
              {isParsing ? (
                <div className="w-8 h-8 border-3 border-lavender-strong border-t-transparent rounded-full animate-spin" />
              ) : (
                <LocalIcon
                  icon={isDragActive ? 'lucide:download' : 'lucide:upload-cloud'}
                  className={`text-3xl transition-colors ${
                    isDragActive ? 'text-lavender-ink' : 'text-lavender-ink/70'
                  }`}
                />
              )}
            </div>

            {isParsing ? (
              <p className="text-base font-medium text-lavender-ink">
                {t('gateway.parsing_openapi', 'Parsing OpenAPI file...')}
              </p>
            ) : isDragActive ? (
              <div className="text-center">
                <p className="text-lg font-medium text-lavender-ink mb-2">
                  {t('gateway.drop_file_here', 'Drop the file here')}
                </p>
                <p className="text-sm text-default-500">
                  {t('gateway.release_to_upload', 'Release to upload')}
                </p>
              </div>
            ) : (
              <div className="text-center">
                <p className="text-lg font-medium mb-2">
                  {t('gateway.drag_drop_openapi', 'Drag and drop your OpenAPI specification')}
                </p>
                <p className="text-sm text-default-500 mb-4">
                  {t('gateway.or_click_to_browse', 'or click to browse files')}
                </p>
                <Button
                  color="primary"
                  radius="full"
                  className="h-9 px-4 font-medium shadow-sm shadow-black/10"
                  onPress={() => open()}
                  onClick={(e) => e.stopPropagation()}
                >
                  <LocalIcon icon="lucide:folder-open" className="mr-2" />
                  {t('gateway.select_file', 'Select File')}
                </Button>
              </div>
            )}

            <div className="mt-6 flex flex-wrap gap-2 justify-center">
              <div className="flex items-center gap-1 px-2.5 py-0.5 bg-default-100 text-default-600 rounded-full text-xs font-mono">
                JSON
              </div>
              <div className="flex items-center gap-1 px-2.5 py-0.5 bg-default-100 text-default-600 rounded-full text-xs font-mono">
                YAML
              </div>
              <div className="flex items-center gap-1 px-2.5 py-0.5 bg-default-100 text-default-600 rounded-full text-xs font-mono">
                YML
              </div>
            </div>
          </div>
        </div>
      ) : (
        <div className="space-y-4 rounded-xl border border-divider bg-content1 p-5">
          {/* File summary header */}
          <div className="flex flex-wrap items-center justify-between gap-3 pb-3 border-b border-divider">
            <div className="flex items-center gap-2 min-w-0">
              <LocalIcon icon="lucide:check-circle" className="text-xl text-success shrink-0" />
              <div className="min-w-0">
                <h3 className="text-base font-semibold truncate">
                  {t('gateway.openapi_preview_title', 'Parsed Service Info')}
                </h3>
                <p className="text-xs text-default-500 truncate">{selectedFile?.name}</p>
              </div>
            </div>
            <div className="flex flex-wrap items-center gap-2">
              {preview.specVersion && (
                <Chip size="sm" variant="flat" color="primary">
                  {t('gateway.openapi_spec_version', 'Spec Version')}: {preview.specVersion}
                </Chip>
              )}
              <Chip size="sm" variant="flat" color="success">
                {t('gateway.detected_tools', 'Tools')}: {preview.toolsCount}
              </Chip>
              <Button
                size="sm"
                variant="flat"
                isDisabled={isParsing || isImporting}
                startContent={<LocalIcon icon="lucide:folder-open" className="text-sm" />}
                onPress={() => open()}
              >
                {t('gateway.reselect_file', 'Change File')}
              </Button>
            </div>
          </div>

          {/* Editable service name (required) + version */}
          <div className="grid grid-cols-1 md:grid-cols-3 gap-4">
            <div className="md:col-span-2">
              <Input
                isRequired
                label={t('gateway.service_name', 'Service Name')}
                labelPlacement="outside"
                placeholder={t('gateway.service_name_placeholder', 'Enter service name (required)')}
                value={serviceName}
                onValueChange={(val) => {
                  setServiceName(val);
                  if (!nameTouched) setNameTouched(true);
                }}
                onBlur={() => setNameTouched(true)}
                isInvalid={nameError !== ''}
                errorMessage={nameError}
                isDisabled={isImporting}
                variant="bordered"
              />
            </div>

            <div>
              <Input
                label={t('gateway.service_version', 'Version')}
                labelPlacement="outside"
                placeholder={t('gateway.service_version_placeholder', 'Not specified in spec')}
                value={serviceVersion}
                onValueChange={setServiceVersion}
                isDisabled={isImporting}
                variant="bordered"
              />
            </div>
          </div>

          {/* Editable description */}
          <Textarea
            label={t('gateway.service_description', 'Description')}
            labelPlacement="outside"
            placeholder={t('gateway.service_description_placeholder', 'Not specified in spec')}
            value={serviceDescription}
            onValueChange={setServiceDescription}
            minRows={2}
            maxRows={4}
            isDisabled={isImporting}
            variant="bordered"
          />

          {/* Upstream base URL summary */}
          {preview.baseUrl && (
            <div className="flex items-center gap-2 text-xs text-default-500 bg-content2/60 px-3 py-2 rounded-lg">
              <LocalIcon icon="lucide:globe" className="text-sm shrink-0 text-default-500" />
              <span className="font-medium shrink-0">
                {t('gateway.base_url', 'Upstream URL')}:
              </span>
              <code className="truncate">{preview.baseUrl}</code>
            </div>
          )}
        </div>
      )}

      {/* Footer Actions */}
      <div className="flex justify-end gap-2 pt-2 border-t border-divider">
        {onCancel && (
          <Button variant="flat" radius="full" className="h-9 px-4 rounded-full bg-default-200/60 text-default-700 font-medium border-0" isDisabled={isImporting} onPress={onCancel}>
            {t('common.cancel')}
          </Button>
        )}
        <Button
          color="primary"
          radius="full"
          className="h-9 px-4 rounded-full font-medium shadow-sm shadow-black/10"
          isDisabled={!canSubmit}
          isLoading={isImporting}
          startContent={!isImporting ? <LocalIcon icon="lucide:check" /> : undefined}
          onPress={handleConfirmImport}
        >
          {isImporting
            ? t('gateway.importing', 'Importing...')
            : t('gateway.confirm_import', 'Confirm Import')}
        </Button>
      </div>
    </div>
  );
};

export default OpenAPIImport;
