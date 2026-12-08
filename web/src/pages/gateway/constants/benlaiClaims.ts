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
  ['employee_id', '{{.Request.Claims.employee_id}}'],
  ['user_email', '{{.Request.Claims.user_email}}'],
  ['dept_code', '{{.Request.Claims.dept_code}}'],
  ['wecom_id', '{{.Request.Claims.wecom_id}}'],
] as const;

function isBenlaiClaimTemplateValue(key: string, value: unknown): boolean {
  if (typeof value !== 'string') return false;
  const compact = value.replace(/\s+/g, '');
  return compact === `{{.Request.Claims.${key}}}`;
}

function hasAllHeaders(headers?: Record<string, string>): boolean {
  if (!headers) return false;
  return BENLAI_CLAIM_HEADERS.every(([key]) => isBenlaiClaimTemplateValue(key, headers[key]));
}

/**
 * Checks whether the target server of a specific router (`router.server`) already has
 * all 7 Benlai Claim headers configured on its associated tools (`servers[].allowedTools`)
 * or on that HTTP MCP server (`mcpServers[]`).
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

  const matchedMcp = (config.mcpServers || []).find(
    (s) => s.name === target && (s.type === 'sse' || s.type === 'streamable-http'),
  );
  if (matchedMcp) {
    return hasAllHeaders(matchedMcp.headers);
  }

  return false;
}

interface EditableGatewayConfig {
  routers?: RouterConfig[];
  servers?: ServerConfig[];
  tools?: ToolConfig[];
  mcpServers?: MCPServerConfig[];
  [key: string]: unknown;
}

/**
 * Applies or strips Benlai Claim template headers on save/create, strictly scoped to each
 * router's target `router.server`:
 * - If `router.server` points to a REST `servers[]` entry, only tools listed in that server's
 *   `allowedTools` are modified.
 * - If `router.server` points to an HTTP `mcpServers[]` entry (`sse` / `streamable-http`),
 *   only that MCP server's `headers` are modified.
 * - Unrelated servers, tools, and MCP servers in the same config remain untouched.
 */
export function applyBenlaiClaimHeadersOnSave(config: EditableGatewayConfig): void {
  const routers = Array.isArray(config.routers) ? config.routers : [];
  const servers = Array.isArray(config.servers) ? config.servers : [];

  const enabledServers = new Set<string>();
  const explicitlyDisabledServers = new Set<string>();

  for (const router of routers) {
    if (!router?.auth) continue;
    const target = router.server?.trim();
    if (router.auth.mode === 'jwt') {
      if (router.auth.benlaiClaims === true) {
        if (target) enabledServers.add(target);
      } else if (router.auth.benlaiClaims === false) {
        if (target) explicitlyDisabledServers.add(target);
        delete router.auth.benlaiClaims;
      }
    } else if ('benlaiClaims' in router.auth) {
      delete router.auth.benlaiClaims;
    }
  }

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

  if (Array.isArray(config.tools) && (enabledTools.size > 0 || disabledTools.size > 0)) {
    config.tools = config.tools.map((tool) => {
      if (enabledTools.has(tool.name)) {
        const headers: Record<string, string> = { ...(tool.headers || {}) };
        const headersOrder = Array.isArray(tool.headersOrder) ? [...tool.headersOrder] : undefined;
        for (const [key, template] of BENLAI_CLAIM_HEADERS) {
          headers[key] = template;
          if (headersOrder && !headersOrder.includes(key)) {
            headersOrder.push(key);
          }
        }
        return headersOrder ? { ...tool, headers, headersOrder } : { ...tool, headers };
      }

      if (disabledTools.has(tool.name) && tool.headers) {
        const headers: Record<string, string> = { ...tool.headers };
        const removedKeys = new Set<string>();
        for (const [key] of BENLAI_CLAIM_HEADERS) {
          if (isBenlaiClaimTemplateValue(key, headers[key])) {
            delete headers[key];
            removedKeys.add(key);
          }
        }
        const headersOrder = Array.isArray(tool.headersOrder)
          ? tool.headersOrder.filter((k) => !removedKeys.has(k))
          : undefined;
        return headersOrder ? { ...tool, headers, headersOrder } : { ...tool, headers };
      }

      return tool;
    });
  }

  if (
    Array.isArray(config.mcpServers) &&
    (enabledServers.size > 0 || disabledMcpServers.size > 0)
  ) {
    config.mcpServers = config.mcpServers.map((server) => {
      if (server.type !== 'sse' && server.type !== 'streamable-http') {
        return server;
      }

      if (enabledServers.has(server.name)) {
        const headers: Record<string, string> = { ...(server.headers || {}) };
        for (const [key, template] of BENLAI_CLAIM_HEADERS) {
          headers[key] = template;
        }
        return { ...server, headers };
      }

      if (disabledMcpServers.has(server.name) && server.headers) {
        const headers: Record<string, string> = { ...server.headers };
        for (const [key] of BENLAI_CLAIM_HEADERS) {
          if (isBenlaiClaimTemplateValue(key, headers[key])) {
            delete headers[key];
          }
        }
        return { ...server, headers };
      }

      return server;
    });
  }
}
