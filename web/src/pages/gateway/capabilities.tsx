import { Button, Card, CardBody, Chip, Code } from '@heroui/react';
import { AlertCircle, ChevronLeft } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import { useNavigate, useParams } from 'react-router-dom';

import CapabilitiesViewer from './components/CapabilitiesViewer';

import { PRO_BUTTON, PRO_CARD } from '@/utils/ui';

export default function CapabilitiesPage() {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const { tenant, serverName } = useParams<{ tenant: string; serverName: string }>();

  if (!tenant || !serverName) {
    return (
      <div className="space-y-4">
        <div
          role="alert"
          className="flex items-center gap-2.5 rounded-medium border border-danger/30 bg-danger/10 px-4 py-3 text-sm text-danger"
        >
          <AlertCircle className="w-4 h-4 shrink-0" />
          <span>{t('errors.server_error')}</span>
        </div>
        <div>
          <Button color="primary" onPress={() => navigate('/gateway')}>
            {t('common.back')}
          </Button>
        </div>
      </div>
    );
  }

  return (
    <div className="space-y-5">
      <div className="flex flex-col gap-2 sm:flex-row sm:items-center sm:justify-between">
        <div>
          <div className="flex items-center gap-2.5 flex-wrap">
            <h1 className="text-2xl font-bold tracking-tight text-foreground">
              {t('capabilities.mcp_service_capabilities')}
            </h1>
            <Chip size="sm" variant="flat" className="font-mono text-xs">
              MCP
            </Chip>
          </div>
          <div className="flex flex-wrap items-center gap-2 text-sm text-default-500 mt-1.5">
            <span>
              {t('capabilities.service_name')}: <Code size="sm">{serverName}</Code>
            </span>
            <span>·</span>
            <span>
              {t('capabilities.tenant')}: <Code size="sm">{tenant}</Code>
            </span>
            <span>·</span>
            <span>{t('capabilities.mcp_service_description')}</span>
          </div>
        </div>

        <Button
          size="sm"
          variant="flat"
          radius="full"
          className={PRO_BUTTON.secondary}
          startContent={<ChevronLeft className="w-4 h-4" />}
          onPress={() => navigate('/gateway')}
        >
          {t('common.back')}
        </Button>
      </div>

      <Card shadow="none" className={PRO_CARD}>
        <CardBody className="p-5">
          <CapabilitiesViewer tenant={tenant} serverName={serverName} />
        </CardBody>
      </Card>
    </div>
  );
}
