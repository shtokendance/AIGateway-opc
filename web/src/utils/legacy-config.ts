/**
 * Recursively maps legacy Go Unla snake_case YAML keys to the new camelCase schema.
 * Unknown keys and template strings are preserved verbatim.
 */
const LEGACY_KEY_MAP: Record<string, string> = {
  mcp_servers: 'mcpServers',
  allowed_tools: 'allowedTools',
  request_body: 'requestBody',
  response_body: 'responseBody',
  input_schema: 'inputSchema',
  sse_prefix: 'ssePrefix',
  instructions_mode: 'instructionsMode',
  tool_overrides: 'toolOverrides',
  prompt_response: 'promptResponse',
  benlai_claims: 'benlaiClaims',
  allow_origins: 'allowOrigins',
  allow_methods: 'allowMethods',
  allow_headers: 'allowHeaders',
  expose_headers: 'exposeHeaders',
  allow_credentials: 'allowCredentials',
  enum_values: 'enum',
};

export function normalizeLegacyConfig<T = unknown>(value: T): T {
  if (Array.isArray(value)) {
    return value.map((item) => normalizeLegacyConfig(item)) as unknown as T;
  }
  if (value && typeof value === 'object') {
    const out: Record<string, unknown> = {};
    for (const [key, val] of Object.entries(value as Record<string, unknown>)) {
      const nextKey = LEGACY_KEY_MAP[key] ?? key;
      // Prefer an explicit camelCase key if both spellings are present.
      if (key in LEGACY_KEY_MAP && nextKey in (value as Record<string, unknown>)) continue;
      out[nextKey] = normalizeLegacyConfig(val);
    }
    return out as unknown as T;
  }
  return value;
}
