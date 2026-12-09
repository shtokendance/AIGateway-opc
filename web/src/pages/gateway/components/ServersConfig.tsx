import { useTranslation } from 'react-i18next';

import LocalIcon from '@/components/LocalIcon';
import { Gateway, RouterConfig, ServerConfig } from '@/types/gateway';

interface ServersConfigProps {
  parsedConfig: Gateway;
  updateConfig: (newData: Partial<Gateway>) => void;
}

export function ServersConfig({
  parsedConfig,
  updateConfig
}: ServersConfigProps) {
  const { t } = useTranslation();
  const servers = parsedConfig?.servers || [{ name: "", description: "", allowedTools: [] }];

  const updateServer = (index: number, field: 'name' | 'description' | 'version', value: string) => {
    const updatedServers = [...servers];
    const oldName = updatedServers[index].name;
    updatedServers[index] = {
      ...updatedServers[index],
      [field]: value
    };

    if (field === 'name' && oldName !== value && parsedConfig.routers) {
      const updatedRouters = parsedConfig.routers.map((router: RouterConfig) => {
        if (router.server === oldName) {
          return { ...router, server: value };
        }
        return router;
      });
      updateConfig({ servers: updatedServers, routers: updatedRouters });
    } else {
      updateConfig({ servers: updatedServers });
    }
  };

  const addServer = () => {
    const newServer: ServerConfig = {
      name: "",
      description: "",
      allowedTools: []
    };
    updateConfig({
      servers: [...servers, newServer]
    });
  };

  const removeServer = (index: number) => {
    const updatedServers = servers.filter((_: ServerConfig, i: number) => i !== index);
    updateConfig({
      servers: updatedServers
    });
  };

  const addAllowedTool = (serverIndex: number, rawName: string) => {
    const toolName = rawName.trim();
    if (!toolName) return;
    const server = servers[serverIndex];
    if (!server) return;
    if ((server.allowedTools || []).includes(toolName)) return;

    const updatedServer: ServerConfig = {
      ...server,
      allowedTools: [...(server.allowedTools || []), toolName]
    };
    updateConfig({
      servers: servers.map((s: ServerConfig, i: number) =>
        i === serverIndex ? updatedServer : s
      )
    });
  };

  const removeAllowedTool = (serverIndex: number, toolIndex: number) => {
    const server = servers[serverIndex];
    if (!server) return;
    const updated = [...(server.allowedTools || [])];
    updated.splice(toolIndex, 1);
    updateConfig({
      servers: servers.map((s: ServerConfig, i: number) =>
        i === serverIndex ? { ...s, allowedTools: updated } : s
      )
    });
  };

  return (
    <div className="stack">
      {servers.map((server: ServerConfig, index: number) => {
        const availableTools = (parsedConfig?.tools || [])
          .filter((tool: { name?: string }) => tool.name && !(server.allowedTools || []).includes(tool.name));

        return (
          <section key={index} className="card">
            <div className="card-head">
              <div style={{ display: 'flex', alignItems: 'center', gap: '8px', marginRight: 'auto' }}>
                <LocalIcon icon="lucide:server" width={16} height={16} />
                <h3 style={{ margin: 0 }}>{server.name || `Server ${index + 1}`}</h3>
                {server.version && <span className="chip">{server.version}</span>}
              </div>
              <button
                type="button"
                className="small danger"
                onClick={() => removeServer(index)}
              >
                <LocalIcon icon="lucide:trash-2" width={14} height={14} />
                {t('gateway.remove_server')}
              </button>
            </div>

            <div className="stack" style={{ gap: '14px' }}>
              <div className="form-grid">
                <label className="field">
                  <span>{t('gateway.server_name')}</span>
                  <input
                    type="text"
                    value={server.name || ""}
                    onChange={(e) => updateServer(index, 'name', e.target.value)}
                  />
                </label>
                <label className="field">
                  <span>{t('gateway.service_version', 'Version')}</span>
                  <input
                    type="text"
                    value={server.version || ""}
                    onChange={(e) => updateServer(index, 'version', e.target.value)}
                  />
                </label>
                <label className="field">
                  <span>{t('gateway.description')}</span>
                  <input
                    type="text"
                    value={server.description || ""}
                    onChange={(e) => updateServer(index, 'description', e.target.value)}
                  />
                </label>
              </div>

              <div
                style={{
                  padding: '12px',
                  borderRadius: '8px',
                  background: 'var(--surface-2)',
                  border: '1px solid var(--border)',
                  display: 'flex',
                  flexDirection: 'column',
                  gap: '10px',
                }}
              >
                <div style={{ fontSize: '13px', fontWeight: 600 }}>
                  {t('gateway.allowed_tools')} ({(server.allowedTools || []).length})
                </div>

                {(server.allowedTools || []).length > 0 && (
                  <div className="chips">
                    {(server.allowedTools || []).map((tool: string, toolIndex: number) => (
                      <span key={`${tool}-${toolIndex}`} className="chip good">
                        <span>{tool}</span>
                        <button
                          type="button"
                          className="ghost"
                          style={{ minHeight: '16px', padding: '0 2px', fontSize: '12px', lineHeight: 1 }}
                          aria-label={`Remove ${tool}`}
                          onClick={() => removeAllowedTool(index, toolIndex)}
                        >
                          ×
                        </button>
                      </span>
                    ))}
                  </div>
                )}

                <div style={{ display: 'flex', flexDirection: 'column', gap: '8px', paddingTop: '8px', borderTop: '1px solid var(--grid)' }}>
                  <div style={{ fontSize: '12px', fontWeight: 500, color: 'var(--ink-2)' }}>
                    {t('gateway.add_tool')}
                  </div>

                  {/* Quick-pick from defined tools */}
                  {availableTools.length > 0 && (
                    <div className="chips">
                      {availableTools.map((tool: { name?: string }) => (
                        <button
                          key={tool.name}
                          type="button"
                          className="chip accent clickable"
                          onClick={() => addAllowedTool(index, tool.name || '')}
                        >
                          + {tool.name || t('common.name')}
                        </button>
                      ))}
                    </div>
                  )}

                  {(parsedConfig?.tools || []).length > 0 && availableTools.length === 0 && (
                    <span style={{ fontSize: '12px', color: 'var(--muted)' }}>
                      {t('gateway.tools_already_all_added')}
                    </span>
                  )}
                  {(parsedConfig?.tools || []).length === 0 && (
                    <span style={{ fontSize: '12px', color: 'var(--muted)' }}>
                      {t('gateway.tools_none_available')}
                    </span>
                  )}
                </div>
              </div>
            </div>
          </section>
        );
      })}

      <div>
        <button type="button" className="small primary" onClick={addServer}>
          <LocalIcon icon="lucide:plus" width={15} height={15} />
          {t('gateway.add_server')}
        </button>
      </div>
    </div>
  );
}
