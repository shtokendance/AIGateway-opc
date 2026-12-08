import type { Gateway, MCPServerConfig, RouterConfig, ToolConfig } from '@/types/gateway';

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
 * Checks whether existing tools or HTTP MCP servers already contain all 7 Benlai Claim headers,
 * used to auto-reflect checked state for configs created before `benlaiClaims` flag existed.
 */
export function hasAllBenlaiClaimHeaders(config?: Gateway | null): boolean {
  if (!config) return false;
  const tools = config.tools || [];
  const httpMcpServers = (config.mcpServers || []).filter(
    (s) => s.type === 'sse' || s.type === 'streamable-http',
  );
  if (tools.length === 0 && httpMcpServers.length === 0) {
    return false;
  }
  const toolsOk = tools.length === 0 || tools.every((tool) => hasAllHeaders(tool.headers));
  const mcpOk = httpMcpServers.length === 0 || httpMcpServers.every((s) => hasAllHeaders(s.headers));
  return toolsOk && mcpOk;
}

interface EditableGatewayConfig {
  routers?: RouterConfig[];
  tools?: ToolConfig[];
  mcpServers?: MCPServerConfig[];
  [key: string]: unknown;
}

/**
 * Applies or strips Benlai Claim template headers on save/create based on `routers[].auth.benlaiClaims`:
 * - When any JWT router has `benlaiClaims: true`, injects all 7 headers into `tools[].headers`
 *   (syncing `headersOrder` when present) and HTTP `mcpServers[].headers` (`sse` / `streamable-http`).
 * - When explicitly unchecked (`benlaiClaims: false`) and no router enables it, strips auto-injected
 *   Benlai Claim template headers and removes the `benlaiClaims: false` flag from YAML.
 */
export function applyBenlaiClaimHeadersOnSave(config: EditableGatewayConfig): void {
  const routers = Array.isArray(config.routers) ? config.routers : [];
  let anyEnabled = false;
  let anyExplicitlyDisabled = false;

  for (const router of routers) {
    if (!router?.auth) continue;
    if (router.auth.mode === 'jwt') {
      if (router.auth.benlaiClaims === true) {
        anyEnabled = true;
      } else if (router.auth.benlaiClaims === false) {
        anyExplicitlyDisabled = true;
        delete router.auth.benlaiClaims;
      }
    } else if ('benlaiClaims' in router.auth) {
      delete router.auth.benlaiClaims;
    }
  }

  if (anyEnabled) {
    if (Array.isArray(config.tools)) {
      config.tools = config.tools.map((tool) => {
        const headers: Record<string, string> = { ...(tool.headers || {}) };
        const headersOrder = Array.isArray(tool.headersOrder) ? [...tool.headersOrder] : undefined;
        for (const [key, template] of BENLAI_CLAIM_HEADERS) {
          headers[key] = template;
          if (headersOrder && !headersOrder.includes(key)) {
            headersOrder.push(key);
          }
        }
        return headersOrder ? { ...tool, headers, headersOrder } : { ...tool, headers };
      });
    }

    if (Array.isArray(config.mcpServers)) {
      config.mcpServers = config.mcpServers.map((server) => {
        if (server.type !== 'sse' && server.type !== 'streamable-http') {
          return server;
        }
        const headers: Record<string, string> = { ...(server.headers || {}) };
        for (const [key, template] of BENLAI_CLAIM_HEADERS) {
          headers[key] = template;
        }
        return { ...server, headers };
      });
    }
    return;
  }

  if (anyExplicitlyDisabled) {
    if (Array.isArray(config.tools)) {
      config.tools = config.tools.map((tool) => {
        if (!tool.headers) return tool;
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
      });
    }

    if (Array.isArray(config.mcpServers)) {
      config.mcpServers = config.mcpServers.map((server) => {
        if (!server.headers || (server.type !== 'sse' && server.type !== 'streamable-http')) {
          return server;
        }
        const headers: Record<string, string> = { ...server.headers };
        for (const [key] of BENLAI_CLAIM_HEADERS) {
          if (isBenlaiClaimTemplateValue(key, headers[key])) {
            delete headers[key];
          }
        }
        return { ...server, headers };
      });
    }
  }
}
