import { Input, Select, SelectItem, Button, Switch, Checkbox, Chip, Accordion, AccordionItem } from "@heroui/react";
import { Globe, Route, ShieldCheck } from 'lucide-react';
import { useState } from "react";
import { useTranslation } from 'react-i18next';


import {
  BENLAI_CLAIM_HEADERS,
  hasAllBenlaiClaimHeadersForRouter,
  isRouterBenlaiClaimsActive,
  syncBenlaiClaimsInConfig,
} from '../constants/benlaiClaims';

import LocalIcon from '@/components/LocalIcon';
import { SectionHeading } from '@/components/SectionHeading';
import { Gateway, CORSConfig, RouterConfig as RouterConfigType, Tenant } from '@/types/gateway';

interface RouterConfigProps {
  parsedConfig: Gateway;
  updateConfig: (newData: Partial<Gateway>) => void;
  tenants: Tenant[];
}

export function RouterConfig({
  parsedConfig,
  updateConfig,
  tenants,
}: RouterConfigProps) {
  const { t } = useTranslation();
  const selectedTenant = tenants.find(t => t.name === parsedConfig?.tenant);
  const routers = parsedConfig?.routers || [{ server: "", prefix: "/" }];

  // Add state for input values
  const [originInput, setOriginInput] = useState("");
  const [headerInput, setHeaderInput] = useState("");
  const [exposeHeaderInput, setExposeHeaderInput] = useState("");

  const applyRoutersChange = (
    nextRouters: RouterConfigType[],
    extraDisabledServers?: string[],
  ) => {
    const synced = syncBenlaiClaimsInConfig(
      {
        ...parsedConfig,
        routers: nextRouters,
      },
      extraDisabledServers,
    );
    updateConfig({
      routers: synced.routers,
      ...(Array.isArray(parsedConfig?.tools) || synced.tools.length > 0
        ? { tools: synced.tools }
        : {}),
      ...(Array.isArray(parsedConfig?.mcpServers) || synced.mcpServers.length > 0
        ? { mcpServers: synced.mcpServers }
        : {}),
    });
  };

  const updateRouter = (index: number, field: string, value: string) => {
    const prevServer = routers[index]?.server;
    const updatedRouters = routers.map((r, i) =>
      i === index ? { ...r, [field]: value } : r,
    );
    if (
      field === 'server' &&
      prevServer &&
      prevServer !== value &&
      isRouterBenlaiClaimsActive(parsedConfig, routers[index])
    ) {
      applyRoutersChange(updatedRouters, [prevServer]);
      return;
    }
    updateConfig({ routers: updatedRouters });
  };

  const renderCorsConfig = (router: { cors?: CORSConfig }, index: number) => {
    const corsConfig = router.cors;
    if (!corsConfig) return null;

    const updateCors = (updates: Partial<CORSConfig>) => {
      const updatedCors = { ...corsConfig, ...updates };
      const updatedRouters = routers.map((r, i) =>
        i === index ? { ...r, cors: updatedCors } : r
      );
      updateConfig({ routers: updatedRouters });
    };

    const addCorsItem = (field: keyof CORSConfig, value: string) => {
      if (!value?.trim()) return;
      const currentValues = corsConfig[field] as string[] || [];
      if (!currentValues.includes(value.trim())) {
        updateCors({
          [field]: [...currentValues, value.trim()]
        });
      }
    };

    const removeCorsItem = (field: keyof CORSConfig, itemIndex: number) => {
      const currentValues = corsConfig[field] as string[] || [];
      updateCors({
        [field]: currentValues.filter((_, i) => i !== itemIndex)
      });
    };

    return (
      <div className="space-y-4">
        <div>
          <div className="flex justify-between items-center mb-3">
            <h4 className="text-md font-medium">{t('gateway.allow_origins')}</h4>
            <Button
              size="sm"
              color="primary"
          radius="full"
          className="h-9 px-4 font-medium shadow-sm shadow-black/10"
              startContent={<LocalIcon icon="lucide:plus" />}
              onPress={() => {
                addCorsItem('allowOrigins', originInput);
                setOriginInput('');
              }}
            >
              {t('gateway.add_origin')}
            </Button>
          </div>
          <div className="flex flex-wrap gap-1 mb-2">
            {(corsConfig.allowOrigins || []).map((origin: string, originIndex: number) => (
              <Chip
                key={originIndex}
                onClose={() => removeCorsItem('allowOrigins', originIndex)}
                variant="flat"
              >
                {origin}
              </Chip>
            ))}
          </div>
          <Input
            size="sm"
            variant="bordered"
            placeholder={t('gateway.origin_placeholder')}
            value={originInput}
            onChange={(e) => setOriginInput(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === 'Enter') {
                addCorsItem('allowOrigins', originInput);
                setOriginInput('');
              }
            }}
          />
        </div>

        <div>
          <div className="flex justify-between items-center mb-3">
            <h4 className="text-md font-medium">{t('gateway.allow_methods')}</h4>
          </div>
          <div className="flex flex-wrap gap-1 mb-2">
            {(corsConfig.allowMethods || []).map((method: string, methodIndex: number) => (
              <Chip
                key={methodIndex}
                onClose={() => removeCorsItem('allowMethods', methodIndex)}
                variant="flat"
              >
                {method}
              </Chip>
            ))}
          </div>
          <Select
            size="sm"
            variant="bordered"
            id={`method-select-${index}`}
            placeholder={t('gateway.http_method')}
            aria-label={t('gateway.http_method')}
            onChange={(e) => addCorsItem('allowMethods', e.target.value)}
          >
            {['GET', 'POST', 'PUT', 'DELETE', 'OPTIONS', 'HEAD', 'PATCH'].map(method => (
              <SelectItem key={method} textValue={method}>{method}</SelectItem>
            ))}
          </Select>
        </div>

        <div>
          <div className="flex justify-between items-center mb-3">
            <h4 className="text-md font-medium">{t('gateway.allow_headers')}</h4>
            <Button
              size="sm"
              color="primary"
          radius="full"
          className="h-9 px-4 font-medium shadow-sm shadow-black/10"
              startContent={<LocalIcon icon="lucide:plus" />}
              onPress={() => {
                addCorsItem('allowHeaders', headerInput);
                setHeaderInput('');
              }}
            >
              {t('gateway.add_header')}
            </Button>
          </div>
          <div className="flex flex-wrap gap-1 mb-2">
            {(corsConfig.allowHeaders || []).map((header: string, headerIndex: number) => (
              <Chip
                key={headerIndex}
                onClose={() => removeCorsItem('allowHeaders', headerIndex)}
                variant="flat"
              >
                {header}
              </Chip>
            ))}
          </div>
          <Input
            size="sm"
            variant="bordered"
            placeholder={t('gateway.header_placeholder')}
            value={headerInput}
            onChange={(e) => setHeaderInput(e.target.value)}
            list={`common-headers-${index}`}
            onKeyDown={(e) => {
              if (e.key === 'Enter') {
                addCorsItem('allowHeaders', headerInput);
                setHeaderInput('');
              }
            }}
          />
          <datalist id={`common-headers-${index}`}>
            <option value="Content-Type" />
            <option value="Authorization" />
            <option value="X-Requested-With" />
            <option value="Accept" />
            <option value="Origin" />
            <option value="Mcp-Session-Id" />
            <option value="mcp-protocol-version" />
          </datalist>
        </div>

        <div>
          <div className="flex justify-between items-center mb-3">
            <h4 className="text-md font-medium">{t('gateway.expose_headers')}</h4>
            <Button
              size="sm"
              color="primary"
          radius="full"
          className="h-9 px-4 font-medium shadow-sm shadow-black/10"
              startContent={<LocalIcon icon="lucide:plus" />}
              onPress={() => {
                addCorsItem('exposeHeaders', exposeHeaderInput);
                setExposeHeaderInput('');
              }}
            >
              {t('gateway.add_expose_header')}
            </Button>
          </div>
          <div className="flex flex-wrap gap-1 mb-2">
            {(corsConfig.exposeHeaders || []).map((header: string, headerIndex: number) => (
              <Chip
                key={headerIndex}
                onClose={() => removeCorsItem('exposeHeaders', headerIndex)}
                variant="flat"
              >
                {header}
              </Chip>
            ))}
          </div>
          <Input
            size="sm"
            variant="bordered"
            placeholder={t('gateway.expose_header_placeholder')}
            value={exposeHeaderInput}
            onChange={(e) => setExposeHeaderInput(e.target.value)}
            list={`common-expose-headers-${index}`}
            onKeyDown={(e) => {
              if (e.key === 'Enter') {
                addCorsItem('exposeHeaders', exposeHeaderInput);
                setExposeHeaderInput('');
              }
            }}
          />
          <datalist id={`common-expose-headers-${index}`}>
            <option value="Content-Length" />
            <option value="Mcp-Session-Id" />
            <option value="mcp-protocol-version" />			
            <option value="X-Rate-Limit" />
          </datalist>
        </div>

        <div className="flex items-center gap-2">
          <Switch
            size="sm"
            isSelected={Boolean(corsConfig.allowCredentials)}
            onValueChange={(isSelected) => updateCors({ allowCredentials: isSelected })}
          />
          <span className="text-sm font-medium">{t('gateway.credentials')}</span>
        </div>
      </div>
    );
  };

  return (
    <div className="space-y-4">
      <Accordion variant="splitted">
        {routers.map((router, index) => (
          <AccordionItem
            key={index}
            title={router.prefix || `Router ${index + 1}`}
            subtitle={router.server}
            classNames={{
              base: 'rounded-2xl border border-black/[0.05] shadow-none bg-white dark:bg-zinc-900',
            }}
            startContent={
              <span className="w-8 h-8 rounded-lg bg-lavender-soft text-lavender-ink flex items-center justify-center shrink-0">
                <Route className="w-4 h-4" />
              </span>
            }
          >
            <div className="flex flex-col gap-4 pb-2">
              <div className="rounded-2xl border border-black/[0.05] bg-white dark:bg-zinc-900/60 p-4 flex flex-col gap-3">
                <SectionHeading icon={<Route className="w-4 h-4" />} tone="lavender" title={t('gateway.routing_config', '路由配置')} />
              <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
                <Input
                  size="sm"
                  variant="bordered"
                  labelPlacement="outside"
                  label={t('gateway.prefix')}
                  placeholder="/example"
                  value={(router.prefix || "").replace(selectedTenant?.prefix || "", "")}
                  startContent={
                    <div className="pointer-events-none flex items-center">
                      <span className="text-default-400 text-small">{selectedTenant?.prefix}</span>
                    </div>
                  }
                  onChange={(e) => {
                    const pathPart = e.target.value.trim();
                    const fullPrefix = `${selectedTenant?.prefix}${pathPart}`;
                    updateRouter(index, 'prefix', fullPrefix);
                  }}
                />
                <Select
                  size="sm"
                  variant="bordered"
                  labelPlacement="outside"
                  label={t('gateway.server')}
                  selectedKeys={router.server ? [router.server] : []}
                  aria-label={t('gateway.server')}
                  items={[
                    ...(parsedConfig?.servers || []).map((server) => ({ name: server.name })),
                    ...(parsedConfig?.mcpServers || []).map((server) => ({ name: server.name })),
                  ]}
                  onChange={(e) => updateRouter(index, 'server', e.target.value)}
                >
                  {(server) => (
                    <SelectItem key={server.name} textValue={server.name}>
                      {server.name}
                    </SelectItem>
                  )}
                </Select>
                <Input
                  size="sm"
                  variant="bordered"
                  labelPlacement="outside"
                  label={t('gateway.sse_prefix')}
                  value={(router.ssePrefix || "")}
                  onChange={(e) => {
                    const pathPart = e.target.value.trim();
                    updateRouter(index, 'ssePrefix', pathPart);
                  }}
                  placeholder={t('gateway.sse_prefix_placeholder')}
                />
              </div>
              </div>

              {/* CORS配置部分 */}
              <div className="bg-[#f7f7f9] dark:bg-zinc-800/60 p-4 rounded-2xl border border-black/[0.05] flex flex-col gap-3">
                <SectionHeading
                  icon={<Globe className="w-4 h-4" />}
                  tone="lime"
                  title={t('gateway.enable_cors', '启用跨域 (CORS)')}
                  actions={
                  <Switch
                    size="sm"
                    isSelected={Boolean(router.cors)}
                    onValueChange={(isSelected) => {
                      if (isSelected) {
                        updateConfig({
                          routers: routers.map((r, i) =>
                            i === index ? {
                              ...r,
                              cors: {
                                allowOrigins: ['*'],
                                allowMethods: ['GET', 'POST', 'PUT', 'OPTIONS'],
                                allowHeaders: ['Content-Type', 'Authorization', 'Mcp-Session-Id', 'mcp-protocol-version' ],
                                exposeHeaders: ['Mcp-Session-Id' ,'mcp-protocol-version'],
                                allowCredentials: true
                              }
                            } : r
                          )
                        });
                      } else {
                        const updatedRouters = [...routers];
                        const { cors: _, ...restRouter } = updatedRouters[index];
                        updatedRouters[index] = restRouter;
                        updateConfig({ routers: updatedRouters });
                      }
                    }}
                  />
                  }
                />

                {router.cors && renderCorsConfig(router, index)}
              </div>

              {/* 认证开关部分 */}
              <div className="bg-[#f7f7f9] dark:bg-zinc-800/60 p-4 rounded-2xl border border-black/[0.05] flex flex-col gap-3">
                <SectionHeading
                  icon={<ShieldCheck className="w-4 h-4" />}
                  tone="peach"
                  title={t('gateway.enable_auth', '启用认证')}
                  actions={
                  <Switch
                    size="sm"
                    isSelected={Boolean(router.auth)}
                    onValueChange={(isSelected) => {
                      const updatedRouters = [...routers];
                      const wasBenlaiActive = isRouterBenlaiClaimsActive(parsedConfig, router);
                      if (isSelected) {
                        updatedRouters[index] = {
                          ...updatedRouters[index],
                          auth: { mode: 'oauth2' }
                        };
                        updateConfig({ routers: updatedRouters });
                      } else {
                        const { auth: _auth, ...rest } = updatedRouters[index];
                        updatedRouters[index] = rest;
                        applyRoutersChange(
                          updatedRouters,
                          wasBenlaiActive && router.server ? [router.server] : undefined,
                        );
                      }
                    }}
                  />
                  }
                />

                {router.auth && (
                  <div className="pl-2 flex flex-col gap-3">
                    <Select
                      size="sm"
                      variant="bordered"
                      labelPlacement="outside"
                      disallowEmptySelection
                      label={t('gateway.auth_mode')}
                      selectedKeys={[router.auth.mode || 'oauth2']}
                      aria-label={t('gateway.auth_mode')}
                      onChange={(e) => {
                        const mode = e.target.value;
                        if (!mode) return;
                        const updatedRouters = [...routers];
                        const wasBenlaiActive = isRouterBenlaiClaimsActive(parsedConfig, router);
                        const prevBenlai = router.auth?.benlaiClaims;
                        updatedRouters[index] = {
                          ...updatedRouters[index],
                          auth:
                            mode === 'jwt' && prevBenlai !== undefined
                              ? { mode, benlaiClaims: prevBenlai }
                              : { mode },
                        };
                        if (mode !== 'jwt' && wasBenlaiActive && router.server) {
                          applyRoutersChange(updatedRouters, [router.server]);
                        } else {
                          updateConfig({ routers: updatedRouters });
                        }
                      }}
                    >
                      <SelectItem key="oauth2" textValue="OAuth2">OAuth2</SelectItem>
                      <SelectItem key="jwt" textValue={t('gateway.auth_mode_jwt')}>
                        {t('gateway.auth_mode_jwt')}
                      </SelectItem>
                      <SelectItem key="none" textValue={t('gateway.auth_mode_none')}>
                        {t('gateway.auth_mode_none')}
                      </SelectItem>
                    </Select>

                    {(router.auth.mode || 'oauth2') === 'jwt' && (
                      <div className="rounded-xl border border-black/[0.05] bg-white dark:bg-zinc-800 p-3.5 space-y-2">
                        <Checkbox
                          size="sm"
                          isSelected={
                            router.auth.benlaiClaims === true ||
                            (router.auth.benlaiClaims === undefined &&
                              hasAllBenlaiClaimHeadersForRouter(parsedConfig, router.server))
                          }
                          onValueChange={(checked) => {
                            const updatedRouters = [...routers];
                            updatedRouters[index] = {
                              ...updatedRouters[index],
                              auth: {
                                ...updatedRouters[index].auth,
                                mode: 'jwt',
                                benlaiClaims: checked,
                              },
                            };
                            applyRoutersChange(
                              updatedRouters,
                              !checked && router.server ? [router.server] : undefined,
                            );
                          }}
                        >
                          <span className="text-sm font-medium">
                            {t('gateway.benlai_claims', '本来生活 Claim')}
                          </span>
                        </Checkbox>
                        <p className="text-xs text-default-500 pl-6">
                          {t(
                            'gateway.benlai_claims_hint',
                            '勾选后立即注入对应服务：HTTP 工具 / HTTP·SSE MCP 写入 Headers，Stdio MCP 自动追加命令行参数 --key={{.Request.Claims.key}}',
                          )}
                        </p>
                        <div className="flex flex-wrap gap-1 pl-6">
                          {BENLAI_CLAIM_HEADERS.map(([key]) => (
                            <Chip key={key} size="sm" variant="flat" className="h-5 text-xs font-mono">
                              {key}
                            </Chip>
                          ))}
                        </div>
                      </div>
                    )}
                  </div>
                )}
              </div>

              <div className="flex justify-end">
                <Button
                  variant="light"
                  size="sm"
                  className="text-default-500 hover:text-danger hover:bg-danger-50 dark:hover:bg-danger/15"
                  startContent={<LocalIcon icon="lucide:trash-2" />}
                  onPress={() => {
                    const targetRouter = routers[index];
                    const wasBenlaiActive = isRouterBenlaiClaimsActive(parsedConfig, targetRouter);
                    const updatedRouters = routers.filter((_, i) => i !== index);
                    if (wasBenlaiActive && targetRouter?.server) {
                      applyRoutersChange(updatedRouters, [targetRouter.server]);
                    } else {
                      updateConfig({ routers: updatedRouters });
                    }
                  }}
                >
                  {t('gateway.remove_router', '删除路由')}
                </Button>
              </div>
            </div>
          </AccordionItem>
        ))}
      </Accordion>

      <div className="flex justify-center">
        <Button
          color="primary"
          radius="full"
          className="h-9 px-4 font-medium shadow-sm shadow-black/10"
          startContent={<LocalIcon icon="lucide:plus" />}
          onPress={() => {
            const updatedRouters = [...routers];
            const serverName = parsedConfig?.servers?.[0]?.name || parsedConfig?.mcpServers?.[0]?.name || "";

            updatedRouters.push({
              server: serverName,
              prefix: selectedTenant?.prefix + '/' + Math.random().toString(36).substring(2, 6)
            });
            updateConfig({ routers: updatedRouters });
          }}
        >
          {t('gateway.add_router')}
        </Button>
      </div>
    </div>
  );
}
