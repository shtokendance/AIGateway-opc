import {
  Button,
  Input,
  Modal,
  ModalBody,
  ModalContent,
  ModalFooter,
  ModalHeader,
} from '@heroui/react';
import axios from 'axios';
import React, { useState } from 'react';
import { useTranslation } from 'react-i18next';

import api from '../services/api';
import { FAST_MODAL_PROPS } from '../utils/modal';
import { toast } from '../utils/toast';
import { PRO_BUTTON, PRO_MODAL_CLASSNAMES } from '../utils/ui';

interface ChangePasswordDialogProps {
  isOpen: boolean;
  onOpenChange: () => void;
}

export function ChangePasswordDialog({ isOpen, onOpenChange }: ChangePasswordDialogProps) {
  const { t } = useTranslation();
  const [oldPassword, setOldPassword] = useState('');
  const [newPassword, setNewPassword] = useState('');
  const [confirmPassword, setConfirmPassword] = useState('');
  const [loading, setLoading] = useState(false);

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (newPassword !== confirmPassword) {
      toast.error(t('auth.password_mismatch'));
      return;
    }

    setLoading(true);
    try {
      await api.post('/auth/change-password', {
        oldPassword,
        newPassword,
      });
      toast.success(t('auth.password_change_success'));
      onOpenChange();
      setOldPassword('');
      setNewPassword('');
      setConfirmPassword('');
    } catch (error) {
      if (axios.isAxiosError(error) && error.response?.data?.error) {
        toast.error(error.response.data.error);
      } else {
        toast.error(t('auth.password_change_failed'));
      }
    } finally {
      setLoading(false);
    }
  };

  return (
    <Modal
      isOpen={isOpen}
      onOpenChange={(open) => {
        if (!open) onOpenChange();
      }}
      size="md"
      {...FAST_MODAL_PROPS}
    >
      <ModalContent>
        {() => (
          <form onSubmit={handleSubmit}>
            <ModalHeader className={PRO_MODAL_CLASSNAMES.header}>
              {t('auth.change_password')}
            </ModalHeader>
            <ModalBody className={`${PRO_MODAL_CLASSNAMES.body} flex flex-col gap-4`}>
              <Input
                type="password"
                variant="bordered"
                labelPlacement="outside"
                isRequired
                label={t('auth.current_password')}
                placeholder={t('auth.current_password_placeholder')}
                value={oldPassword}
                onValueChange={setOldPassword}
              />
              <Input
                type="password"
                variant="bordered"
                labelPlacement="outside"
                isRequired
                label={t('auth.new_password')}
                placeholder={t('auth.new_password_placeholder')}
                value={newPassword}
                onValueChange={setNewPassword}
              />
              <Input
                type="password"
                variant="bordered"
                labelPlacement="outside"
                isRequired
                label={t('auth.confirm_password')}
                placeholder={t('auth.confirm_password_placeholder')}
                value={confirmPassword}
                onValueChange={setConfirmPassword}
              />
            </ModalBody>
            <ModalFooter className={PRO_MODAL_CLASSNAMES.footer}>
              <Button variant="flat" radius="full" className={PRO_BUTTON.secondary} onPress={onOpenChange}>
                {t('common.cancel')}
              </Button>
              <Button type="submit" color="primary" radius="full" className={PRO_BUTTON.primary} isLoading={loading}>
                {t('auth.confirm_change')}
              </Button>
            </ModalFooter>
          </form>
        )}
      </ModalContent>
    </Modal>
  );
}
