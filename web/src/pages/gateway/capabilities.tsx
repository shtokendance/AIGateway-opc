import { useTranslation } from 'react-i18next';
import { useParams, useNavigate } from 'react-router-dom';

import LocalIcon from '../../components/LocalIcon';

import CapabilitiesViewer from './components/CapabilitiesViewer';

export default function CapabilitiesPage() {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const { tenant, serverName } = useParams<{ tenant: string; serverName: string }>();

  if (!tenant || !serverName) {
    return (
      <div className="stack">
        <div className="alert">
          <div>{t('errors.server_error')}</div>
        </div>
        <div>
          <button type="button" className="primary" onClick={() => navigate('/gateway')}>
            {t('common.back')}
          </button>
        </div>
      </div>
    );
  }

  return (
    <div className="stack">
      <div className="page-head">
        <h1>{t('capabilities.mcp_service_capabilities')}</h1>
        <div className="row">
          <span className="chip accent">MCP</span>
          <button type="button" className="small" onClick={() => navigate('/gateway')}>
            <LocalIcon icon="lucide:chevron-left" width={15} height={15} />
            {t('common.back')}
          </button>
        </div>
        <div className="sub">
          {t('capabilities.service_name')}: <code>{serverName}</code>
          {' · '}
          {t('capabilities.tenant')}: <code>{tenant}</code>
          {' · '}
          {t('capabilities.mcp_service_description')}
        </div>
      </div>

      <section className="card">
        <CapabilitiesViewer tenant={tenant} serverName={serverName} />
      </section>
    </div>
  );
}
