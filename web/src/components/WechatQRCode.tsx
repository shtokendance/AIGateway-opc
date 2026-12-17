import {
  ModalContent,
  ModalHeader,
  ModalBody,
  ModalFooter,
  Button,
  Modal,
} from "@heroui/react";
import { useTranslation } from 'react-i18next';

import wechatQrcode from '/wechat-qrcode.png';

import { FAST_MODAL_PROPS } from '@/utils/modal';
import { PRO_BUTTON, PRO_MODAL_CLASSNAMES } from '@/utils/ui';

interface WechatQRCodeProps {
  isOpen: boolean;
  onOpenChange: (isOpen: boolean) => void;
}

export function WechatQRCode({ isOpen, onOpenChange }: WechatQRCodeProps) {
  const { t } = useTranslation();
  
  return (
    <Modal isOpen={isOpen} onOpenChange={onOpenChange} size="sm" {...FAST_MODAL_PROPS}>
      <ModalContent>
        <ModalHeader className={PRO_MODAL_CLASSNAMES.header}>{t('common.join_wechat')}</ModalHeader>
        <ModalBody className={PRO_MODAL_CLASSNAMES.body}>
          <div className="flex flex-col items-center justify-center">
            <img
              src={wechatQrcode}
              alt="WeChat QR Code"
              className="w-64 h-64 object-contain rounded-lg border border-divider"
            />
            <p className="mt-4 text-center text-sm text-default-500">
              {t('common.scan_qrcode')}
            </p>
            <p className="mt-2 text-center text-xs text-default-400">
              {t('common.add_wechat_note')}
            </p>
          </div>
        </ModalBody>
        <ModalFooter className={PRO_MODAL_CLASSNAMES.footer}>
          <Button color="primary" radius="full" className={PRO_BUTTON.primary} onPress={() => onOpenChange(false)}>
            {t('common.close')}
          </Button>
        </ModalFooter>
      </ModalContent>
    </Modal>
  );
}
