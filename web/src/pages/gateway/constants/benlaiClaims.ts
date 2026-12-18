import type {
  Gateway,
  MCPServerConfig,
  RouterConfig,
  ServerConfig,
  ToolConfig,
} from '@/types/gateway';

export const BENLAI_CLAIM_HEADERS: ReadonlyArray<readonly [string, string]> = [
  ['user_mobile', '{{.Request.Claims.user_mobile}}'],
  ['user_sysno', '{{.Request.Claims.user_sysno}}'],
  ['user_name', '{{.Request.Claims.user_name}}'],
  ['user_name_urlencoded', '{{urlquery .Request.Claims.user_name}}'],
  ['employee_id', '{{.Request.Claims.employee_id}}'],
  ['user_email', '{{.Request.Claims.user_email}}'],
  ['dept_code', '{{.Request.Claims.dept_code}}'],
  ['wecom_id', '{{.Request.Claims.wecom_id}}'],
] as const;

const BENLAI_CLAIM_ARG_KEYS = [
  'user_mobile',
  'user_sysno',
  'user_name',
  'employee_id',
  'user_email',
  'dept_code',
  'wecom_id',
] as const;

export function benlaiClaimArg(key: string): string {
  return `--${key}={{.Request.Claims.${key}}}`;
}

export function isBenlaiClaimArgForKey(arg: string, key: string): boolean {
  const prefix = `--${key}=`;
  if (!arg.startsWith(prefix)) return false;
  const compactRhs = arg.slice(prefix.length).replace(/\s+/g, '');
  return compactRhs === `{{.Request.Claims.${key}}}`;
}

function isBenlaiClaimTemplateValue(key: string, value: unknown): boolean {
  if (typeof value !== 'string') return false;
  const entry = BENLAI_CLAIM_HEADERS.find(([k]) => k === key);
  if (!entry) return false;
  return value.replace(/\s+/g, '') === entry[1].replace(/\s+/g, '');
}

function hasAllHeaders(headers?: Record<string, string>): boolean {
  if (!headers) return false;
  return BENLAI_CLAIM_HEADERS.every(([key]) => isBenlaiClaimTemplateValue(key, headers[key]));
}

export function hasAllBenlaiClaimArgs(args?: string[]): boolean {
  if (!Array.isArray(args)) return false;
  return BENLAI_CLAIM_ARG_KEYS.every((key) => args.some((a) => isBenlaiClaimArgForKey(a, key)));
}

export function injectBenlaiClaimArgs(args?: string[]): string[] {
  const next = Array.isArray(args) ? [...args] : [];
  for (const key of BENLAI_CLAIM_ARG_KEYS) {
    const prefix = `--${key}=`;
    const value = benlaiClaimArg(key);
    const idx = next.findIndex((a) => a.startsWith(prefix));
    if (idx >= 0) {
      next[idx] = value;
    } else {
      next.push(value);
    }
  }
  return next;
}

export function stripBenlaiClaimArgs(args?: string[]): string[] {
  if (!Array.isArray(args)) return [];
  return args.filter((a) => !BENLAI_CLAIM_ARG_KEYS.some((key) => isBenlaiClaimArgForKey(a, key)));
}

export function injectBenlaiClaimHeaders(
  headers?: Record<string, string>,
  headersOrder?: string[],
): { headers: Record<string, string>; headersOrder?: string[] } {
  const nextHeaders: Record<string, string> = { ...(headers || {}) };
  const nextOrder = Array.isArray(headersOrder) ? [...headersOrder] : undefined;
  for (const [key, template] of BENLAI_CLAIM_HEADERS) {
    nextHeaders[key] = template;
    if (nextOrder && !nextOrder.includes(key)) {
      nextOrder.push(key);
    }
  }
  return nextOrder ? { headers: nextHeaders, headersOrder: nextOrder } : { headers: nextHeaders };
}

export function stripBenlaiClaimHeaders(
  headers?: Record<string, string>,
  headersOrder?: string[],
): { headers: Record<string, string>; headersOrder?: string[] } {
  const nextHeaders: Record<string, string> = { ...(headers || {}) };
  const removedKeys = new Set<string>();
  for (const [key] of BENLAI_CLAIM_HEADERS) {
    if (isBenlaiClaimTemplateValue(key, nextHeaders[key])) {
      delete nextHeaders[key];
      removedKeys.add(key);
    }
  }
  const nextOrder = Array.isArray(headersOrder)
    ? headersOrder.filter((k) => !removedKeys.has(k))
    : undefined;
  return nextOrder ? { headers: nextHeaders, headersOrder: nextOrder } : { headers: nextHeaders };
}

/**
 * Checks whether the target server of a specific router (`router.server`) already has
 * all 7 Benlai Claim templates configured on its associated tools (`servers[].allowedTools`),
 * on that HTTP/SSE MCP server (`mcpServers[].headers`), or on that STDIO MCP server (`mcpServers[].args`).
 */
export function hasAllBenlaiClaimHeadersForRouter(
  config: Gateway | null | undefined,
  routerServerName: string | undefined,
): boolean {
  if (!config || !routerServerName?.trim()) return false;
  const target = routerServerName.trim();

  const matchedServer = (config.servers || []).find((s) => s.name === target);
  if (matchedServer) {
    const allowed = new Set(matchedServer.allowedTools || []);
    const matchedTools = (config.tools || []).filter((t) => allowed.has(t.name));
    return matchedTools.length > 0 && matchedTools.every((t) => hasAllHeaders(t.headers));
  }

  const matchedMcp = (config.mcpServers || []).find((s) => s.name === target);
  if (matchedMcp) {
    if (matchedMcp.type === 'sse' || matchedMcp.type === 'streamable-http') {
      return hasAllHeaders(matchedMcp.headers);
    }
    if (!matchedMcp.type || matchedMcp.type === 'stdio') {
      return hasAllBenlaiClaimArgs(matchedMcp.args);
    }
  }

  return false;
}

export function isRouterBenlaiClaimsActive(
  config: Gateway | null | undefined,
  router: RouterConfig | null | undefined,
): boolean {
  if (!router?.auth) return false;
  if ((router.auth.mode || '').toLowerCase() !== 'jwt') return false;
  if (router.auth.benlaiClaims === true) return true;
  if (router.auth.benlaiClaims === false) return false;
  return hasAllBenlaiClaimHeadersForRouter(config, router.server);
}

export function isBenlaiClaimsEnabledForServer(
  config: Gateway | null | undefined,
  serverName: string | undefined,
): boolean {
  const target = serverName?.trim();
  if (!config || !target) return false;
  return (config.routers || []).some(
    (r) => r.server?.trim() === target && isRouterBenlaiClaimsActive(config, r),
  );
}

interface EditableGatewayConfig {
  routers?: RouterConfig[];
  servers?: ServerConfig[];
  tools?: ToolConfig[];
  mcpServers?: MCPServerConfig[];
  [key: string]: unknown;
}

/**
 * Computes updated `{ routers, tools, mcpServers }` with Benlai Claim templates synchronized
 * for immediate form preview/editing as well as final save persistence.
 */
export function syncBenlaiClaimsInConfig(
  config: EditableGatewayConfig,
  extraDisabledServers?: Iterable<string>,
): {
  routers: RouterConfig[];
  tools: ToolConfig[];
  mcpServers: MCPServerConfig[];
} {
  const rawRouters = Array.isArray(config.routers) ? config.routers : [];
  const servers = Array.isArray(config.servers) ? config.servers : [];
  const rawTools = Array.isArray(config.tools) ? config.tools : [];
  const rawMcpServers = Array.isArray(config.mcpServers) ? config.mcpServers : [];

  const enabledServers = new Set<string>();
  const explicitlyDisabledServers = new Set<string>();
  if (extraDisabledServers) {
    for (const s of extraDisabledServers) {
      const trimmed = s?.trim();
      if (trimmed) explicitlyDisabledServers.add(trimmed);
    }
  }

  const routers = rawRouters.map((router) => {
    if (!router?.auth) return router;
    const target = router.server?.trim() || '';
    if ((router.auth.mode || '').toLowerCase() === 'jwt') {
      if (router.auth.benlaiClaims === true) {
        if (target) enabledServers.add(target);
      } else if (router.auth.benlaiClaims === false) {
        if (target) explicitlyDisabledServers.add(target);
      }
      return router;
    }
    if ('benlaiClaims' in router.auth) {
      const { benlaiClaims: _removed, ...restAuth } = router.auth;
      return { ...router, auth: restAuth };
    }
    return router;
  });

  const enabledTools = new Set<string>();
  for (const srv of servers) {
    if (enabledServers.has(srv.name)) {
      for (const toolName of srv.allowedTools || []) {
        enabledTools.add(toolName);
      }
    }
  }

  const disabledTools = new Set<string>();
  for (const srv of servers) {
    if (explicitlyDisabledServers.has(srv.name) && !enabledServers.has(srv.name)) {
      for (const toolName of srv.allowedTools || []) {
        if (!enabledTools.has(toolName)) {
          disabledTools.add(toolName);
        }
      }
    }
  }

  const disabledMcpServers = new Set<string>();
  for (const name of explicitlyDisabledServers) {
    if (!enabledServers.has(name)) {
      disabledMcpServers.add(name);
    }
  }

  const tools = rawTools.map((tool) => {
    if (enabledTools.has(tool.name)) {
      const { headers, headersOrder } = injectBenlaiClaimHeaders(tool.headers, tool.headersOrder);
      return headersOrder ? { ...tool, headers, headersOrder } : { ...tool, headers };
    }
    if (disabledTools.has(tool.name) && tool.headers) {
      const { headers, headersOrder } = stripBenlaiClaimHeaders(tool.headers, tool.headersOrder);
      return headersOrder ? { ...tool, headers, headersOrder } : { ...tool, headers };
    }
    return tool;
  });

  const mcpServers = rawMcpServers.map((server) => {
    const isStdio = !server.type || server.type === 'stdio';
    const isHttp = server.type === 'sse' || server.type === 'streamable-http';

    if (isHttp) {
      if (enabledServers.has(server.name)) {
        const { headers } = injectBenlaiClaimHeaders(server.headers);
        return { ...server, headers };
      }
      if (disabledMcpServers.has(server.name) && server.headers) {
        const { headers } = stripBenlaiClaimHeaders(server.headers);
        return { ...server, headers };
      }
      return server;
    }

    if (isStdio) {
      if (enabledServers.has(server.name)) {
        return { ...server, args: injectBenlaiClaimArgs(server.args) };
      }
      if (disabledMcpServers.has(server.name) && server.args) {
        return { ...server, args: stripBenlaiClaimArgs(server.args) };
      }
      return server;
    }

    return server;
  });

  return { routers, tools, mcpServers };
}

/**
 * Applies or strips Benlai Claim templates on save/create, normalizing `benlaiClaims` flags.
 */
export function applyBenlaiClaimHeadersOnSave(config: EditableGatewayConfig): void {
  const synced = syncBenlaiClaimsInConfig(config);
  if (Array.isArray(config.routers)) {
    config.routers = synced.routers.map((router) => {
      if (router?.auth && router.auth.benlaiClaims === false) {
        const { benlaiClaims: _removed, ...restAuth } = router.auth;
        return { ...router, auth: restAuth };
      }
      return router;
    });
  }
  if (Array.isArray(config.tools)) {
    config.tools = synced.tools;
  }
  if (Array.isArray(config.mcpServers)) {
    config.mcpServers = synced.mcpServers;
  }
}
