import axios from 'axios';
import React, { useState } from 'react';
import { useTranslation } from 'react-i18next';

import api from '../services/api';
import { toast } from '../utils/toast';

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

  if (!isOpen) return null;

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
    <div className="h5i-backdrop" onClick={onOpenChange}>
      <div className="h5i-dialog" onClick={(e) => e.stopPropagation()} role="dialog" aria-modal="true">
        <form onSubmit={handleSubmit}>
          <h2>{t('auth.change_password')}</h2>
          <div className="stack" style={{ gap: '12px' }}>
            <label className="field">
              <span>{t('auth.current_password')}</span>
              <input
                type="password"
                required
                placeholder={t('auth.current_password_placeholder')}
                value={oldPassword}
                onChange={(e) => setOldPassword(e.target.value)}
              />
            </label>
            <label className="field">
              <span>{t('auth.new_password')}</span>
              <input
                type="password"
                required
                placeholder={t('auth.new_password_placeholder')}
                value={newPassword}
                onChange={(e) => setNewPassword(e.target.value)}
              />
            </label>
            <label className="field">
              <span>{t('auth.confirm_password')}</span>
              <input
                type="password"
                required
                placeholder={t('auth.confirm_password_placeholder')}
                value={confirmPassword}
                onChange={(e) => setConfirmPassword(e.target.value)}
              />
            </label>
          </div>
          <div className="dialog-actions">
            <button type="button" onClick={onOpenChange}>
              {t('common.cancel')}
            </button>
            <button type="submit" className="primary" disabled={loading}>
              {loading ? t('common.loading') : t('auth.confirm_change')}
            </button>
          </div>
        </form>
      </div>
    </div>
  );
}
