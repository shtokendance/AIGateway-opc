import { useEffect, useState, useCallback } from 'react';
import { useTranslation } from 'react-i18next';

import LocalIcon from '@/components/LocalIcon';
import { getTenants, createTenant, updateTenant, deleteTenant } from '@/services/api';
import { Tenant, CreateTenantForm, UpdateTenantForm } from '@/types/user';
import { toast } from '@/utils/toast';

export function TenantManagement() {
  const { t } = useTranslation();
  const [tenants, setTenants] = useState<Tenant[]>([]);
  const [loading, setLoading] = useState(true);
  const [selectedTenant, setSelectedTenant] = useState<Tenant | null>(null);
  const [tenantToDelete, setTenantToDelete] = useState<string>('');
  const [isCreateOpen, setIsCreateOpen] = useState(false);
  const [isUpdateOpen, setIsUpdateOpen] = useState(false);
  const [isDeleteOpen, setIsDeleteOpen] = useState(false);

  const [createForm, setCreateForm] = useState<CreateTenantForm>({
    name: '',
    prefix: '',
    description: '',
    jwtSecretKey: '',
  });
  const [updateForm, setUpdateForm] = useState<UpdateTenantForm>({
    name: '',
  });
  const [showCreateSecret, setShowCreateSecret] = useState(true);
  const [showUpdateSecret, setShowUpdateSecret] = useState(true);
  const [clearUpdateSecret, setClearUpdateSecret] = useState(false);
  const [copiedKey, setCopiedKey] = useState<string | null>(null);

  const copySecret = async (value: string, keyId: string) => {
    if (!value) return;
    try {
      if (navigator.clipboard && window.isSecureContext) {
        await navigator.clipboard.writeText(value);
      } else {
        const ta = document.createElement('textarea');
        ta.value = value;
        ta.style.position = 'fixed';
        ta.style.opacity = '0';
        document.body.appendChild(ta);
        ta.focus();
        ta.select();
        document.execCommand('copy');
        document.body.removeChild(ta);
      }
      setCopiedKey(keyId);
      toast.success(t('tenants.jwt_secret_copied'));
      setTimeout(() => {
        setCopiedKey((curr) => (curr === keyId ? null : curr));
      }, 1500);
    } catch {
      // ignore clipboard errors
    }
  };

  const generateRandomSecret = () => {
    const bytes = new Uint8Array(32);
    window.crypto.getRandomValues(bytes);
    let binary = '';
    bytes.forEach((b) => {
      binary += String.fromCharCode(b);
    });
    return btoa(binary).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
  };

  const fetchTenants = useCallback(async () => {
    try {
      const data = await getTenants();
      setTenants(data);
    } catch {
      // Error already handled in the API function
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    fetchTenants();
  }, [fetchTenants]);

  const handleCreate = async (e: React.FormEvent) => {
    e.preventDefault();
    try {
      await createTenant(createForm);
      setIsCreateOpen(false);
      fetchTenants();
      setCreateForm({ name: '', prefix: '', description: '', jwtSecretKey: '' });
      setShowCreateSecret(true);
    } catch {
      // Error already handled in the API function
    }
  };

  const handleUpdate = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!selectedTenant) return;
    try {
      const payload: UpdateTenantForm = {
        name: updateForm.name,
        prefix: updateForm.prefix,
        description: updateForm.description,
        isActive: updateForm.isActive,
      };
      const originalSecret = (selectedTenant.jwtSecretKey || '').trim();
      const currentSecret = (updateForm.jwtSecretKey || '').trim();
      if (clearUpdateSecret) {
        payload.jwtSecretKey = '';
      } else if (currentSecret !== originalSecret) {
        if (currentSecret === '' && originalSecret !== '') {
          payload.jwtSecretKey = '';
        } else if (currentSecret !== '') {
          payload.jwtSecretKey = currentSecret;
        }
      }
      await updateTenant(payload);
      setIsUpdateOpen(false);
      fetchTenants();
      setSelectedTenant(null);
      setUpdateForm({ name: '' });
      setShowUpdateSecret(true);
      setClearUpdateSecret(false);
    } catch {
      // Error already handled in the API function
    }
  };

  const openDeleteConfirm = (name: string) => {
    setTenantToDelete(name);
    setIsDeleteOpen(true);
  };

  const handleDelete = async () => {
    try {
      await deleteTenant(tenantToDelete);
      setIsDeleteOpen(false);
      fetchTenants();
    } catch {
      // Error already handled in the API function
    }
  };

  const handleEdit = (tenant: Tenant) => {
    setSelectedTenant(tenant);
    setUpdateForm({
      name: tenant.name,
      prefix: tenant.prefix,
      description: tenant.description,
      isActive: tenant.isActive,
      jwtSecretKey: tenant.jwtSecretKey || '',
    });
    setShowUpdateSecret(true);
    setClearUpdateSecret(false);
    setIsUpdateOpen(true);
  };

  const handleToggleStatus = async (tenant: Tenant) => {
    try {
      await updateTenant({
        name: tenant.name,
        isActive: !tenant.isActive,
      });
      fetchTenants();
    } catch {
      // Error already handled in the API function
    }
  };

  const formatPrefix = (val: string) => {
    if (val === '/') return val;
    if (val && !val.startsWith('/') && val.trim() !== '') {
      return `/${val}`;
    }
    return val;
  };

  return (
    <div>
      <div className="page-head">
        <h1>{t('tenants.title')}</h1>
        <div className="row">
          <button type="button" className="small" onClick={fetchTenants}>
            <LocalIcon icon="lucide:refresh-cw" width={15} height={15} />
            {t('common.refresh', 'Refresh')}
          </button>
          <button type="button" className="primary" onClick={() => setIsCreateOpen(true)}>
            <LocalIcon icon="lucide:plus" width={16} height={16} />
            {t('tenants.add')}
          </button>
        </div>
      </div>

      {loading ? (
        <p className="placeholder">{t('common.loading')}</p>
      ) : tenants.length === 0 ? (
        <div className="empty">{t('common.no_data', 'No tenants')}</div>
      ) : (
        <div className="table-wrap">
          <table>
            <thead>
              <tr>
                <th>{t('tenants.name')}</th>
                <th>{t('tenants.prefix')}</th>
                <th>{t('tenants.description')}</th>
                <th>{t('tenants.jwt_auth')}</th>
                <th>{t('tenants.status')}</th>
                <th>{t('tenants.created_at')}</th>
                <th className="actions">{t('tenants.actions')}</th>
              </tr>
            </thead>
            <tbody>
              {tenants.map((tenant) => (
                <tr key={tenant.id}>
                  <td><strong>{tenant.name}</strong></td>
                  <td><code>{tenant.prefix}</code></td>
                  <td>{tenant.description || <span style={{ color: 'var(--muted)' }}>{t('tenants.no_description')}</span>}</td>
                  <td>
                    <div style={{ display: 'inline-flex', alignItems: 'center', gap: '6px' }}>
                      <span className={`status ${tenant.hasJwtSecret ? 'good' : ''}`}>
                        {tenant.hasJwtSecret ? t('tenants.jwt_enabled') : t('tenants.jwt_disabled')}
                      </span>
                      {tenant.hasJwtSecret && tenant.jwtSecretKey && (
                        <button
                          type="button"
                          className="small ghost icon"
                          title={t('tenants.jwt_secret_copy')}
                          onClick={() => copySecret(tenant.jwtSecretKey || '', `row-${tenant.id}`)}
                        >
                          <LocalIcon
                            icon={copiedKey === `row-${tenant.id}` ? 'lucide:check' : 'lucide:copy'}
                            width={14}
                            height={14}
                          />
                        </button>
                      )}
                    </div>
                  </td>
                  <td>
                    <span className={`status ${tenant.isActive ? 'good' : 'critical'}`}>
                      {tenant.isActive ? t('tenants.status_enabled') : t('tenants.status_disabled')}
                    </span>
                  </td>
                  <td className="nowrap">{new Date(tenant.createdAt).toLocaleString()}</td>
                  <td className="actions">
                    <div style={{ display: 'inline-flex', gap: '6px' }}>
                      <button type="button" className="small" onClick={() => handleToggleStatus(tenant)}>
                        {tenant.isActive ? t('tenants.status_disabled') : t('tenants.status_enabled')}
                      </button>
                      <button type="button" className="small" onClick={() => handleEdit(tenant)}>
                        {t('tenants.edit')}
                      </button>
                      <button type="button" className="small danger" onClick={() => openDeleteConfirm(tenant.name)}>
                        {t('tenants.delete')}
                      </button>
                    </div>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}

      {/* Create Tenant Dialog */}
      {isCreateOpen && (
        <div className="h5i-backdrop" onClick={() => setIsCreateOpen(false)}>
          <div className="h5i-dialog" onClick={(e) => e.stopPropagation()} role="dialog" aria-modal="true">
            <form onSubmit={handleCreate}>
              <h2>{t('tenants.add')}</h2>
              <div className="form-grid">
                <label className="field">
                  <span>{t('tenants.name')}</span>
                  <input
                    type="text"
                    required
                    placeholder={t('tenants.name_placeholder')}
                    value={createForm.name}
                    onChange={(e) => setCreateForm({ ...createForm, name: e.target.value })}
                  />
                </label>
                <label className="field">
                  <span>{t('tenants.prefix')}</span>
                  <input
                    type="text"
                    required
                    placeholder={t('tenants.prefix_placeholder')}
                    value={createForm.prefix}
                    onChange={(e) => setCreateForm({ ...createForm, prefix: formatPrefix(e.target.value) })}
                  />
                </label>
                <label className="field wide">
                  <span>{t('tenants.description')}</span>
                  <textarea
                    value={createForm.description}
                    onChange={(e) => setCreateForm({ ...createForm, description: e.target.value })}
                  />
                </label>
                <div className="field wide">
                  <span>{t('tenants.jwt_secret_key')}</span>
                  <div style={{ display: 'flex', gap: '8px', alignItems: 'center' }}>
                    <input
                      type={showCreateSecret ? 'text' : 'password'}
                      placeholder={t('tenants.jwt_secret_placeholder')}
                      value={createForm.jwtSecretKey || ''}
                      onChange={(e) => setCreateForm({ ...createForm, jwtSecretKey: e.target.value })}
                    />
                    {createForm.jwtSecretKey && (
                      <button
                        type="button"
                        className="small icon"
                        title={t('tenants.jwt_secret_copy')}
                        onClick={() => copySecret(createForm.jwtSecretKey || '', 'create')}
                      >
                        <LocalIcon icon={copiedKey === 'create' ? 'lucide:check' : 'lucide:copy'} width={15} height={15} />
                      </button>
                    )}
                    <button
                      type="button"
                      className="small icon"
                      onClick={() => setShowCreateSecret(!showCreateSecret)}
                    >
                      <LocalIcon icon={showCreateSecret ? 'lucide:eye-off' : 'lucide:eye'} width={15} height={15} />
                    </button>
                    <button
                      type="button"
                      className="small"
                      onClick={() => {
                        setCreateForm({ ...createForm, jwtSecretKey: generateRandomSecret() });
                        setShowCreateSecret(true);
                      }}
                    >
                      {t('tenants.jwt_secret_generate')}
                    </button>
                  </div>
                  <span className="help">{t('tenants.jwt_secret_hint')}</span>
                </div>
              </div>
              <div className="dialog-actions">
                <button type="button" onClick={() => setIsCreateOpen(false)}>
                  {t('common.cancel')}
                </button>
                <button type="submit" className="primary">
                  {t('tenants.add')}
                </button>
              </div>
            </form>
          </div>
        </div>
      )}

      {/* Update Tenant Dialog */}
      {isUpdateOpen && (
        <div className="h5i-backdrop" onClick={() => setIsUpdateOpen(false)}>
          <div className="h5i-dialog" onClick={(e) => e.stopPropagation()} role="dialog" aria-modal="true">
            <form onSubmit={handleUpdate}>
              <h2>{t('tenants.edit')}</h2>
              <div className="form-grid">
                <label className="field">
                  <span>{t('tenants.name')}</span>
                  <input type="text" value={updateForm.name} readOnly />
                </label>
                <label className="field">
                  <span>{t('tenants.prefix')}</span>
                  <input
                    type="text"
                    placeholder={t('tenants.prefix_placeholder')}
                    value={updateForm.prefix || ''}
                    onChange={(e) => setUpdateForm({ ...updateForm, prefix: formatPrefix(e.target.value) })}
                  />
                </label>
                <label className="field wide">
                  <span>{t('tenants.description')}</span>
                  <textarea
                    value={updateForm.description || ''}
                    onChange={(e) => setUpdateForm({ ...updateForm, description: e.target.value })}
                  />
                </label>
                <div className="field wide">
                  <span>{t('tenants.jwt_secret_key')}</span>
                  <div style={{ display: 'flex', gap: '8px', alignItems: 'center' }}>
                    <input
                      type={showUpdateSecret ? 'text' : 'password'}
                      disabled={clearUpdateSecret}
                      placeholder={
                        selectedTenant?.hasJwtSecret
                          ? t('tenants.jwt_secret_edit_placeholder')
                          : t('tenants.jwt_secret_placeholder')
                      }
                      value={updateForm.jwtSecretKey || ''}
                      onChange={(e) => setUpdateForm({ ...updateForm, jwtSecretKey: e.target.value })}
                    />
                    {updateForm.jwtSecretKey && !clearUpdateSecret && (
                      <button
                        type="button"
                        className="small icon"
                        title={t('tenants.jwt_secret_copy')}
                        onClick={() => copySecret(updateForm.jwtSecretKey || '', 'update')}
                      >
                        <LocalIcon icon={copiedKey === 'update' ? 'lucide:check' : 'lucide:copy'} width={15} height={15} />
                      </button>
                    )}
                    <button
                      type="button"
                      className="small icon"
                      onClick={() => setShowUpdateSecret(!showUpdateSecret)}
                    >
                      <LocalIcon icon={showUpdateSecret ? 'lucide:eye-off' : 'lucide:eye'} width={15} height={15} />
                    </button>
                    <button
                      type="button"
                      className="small"
                      disabled={clearUpdateSecret}
                      onClick={() => {
                        setUpdateForm({ ...updateForm, jwtSecretKey: generateRandomSecret() });
                        setShowUpdateSecret(true);
                      }}
                    >
                      {t('tenants.jwt_secret_generate')}
                    </button>
                  </div>
                  {selectedTenant?.hasJwtSecret && (
                    <label className="check" style={{ marginTop: '4px', color: 'var(--critical-ink)' }}>
                      <input
                        type="checkbox"
                        checked={clearUpdateSecret}
                        onChange={(e) => {
                          setClearUpdateSecret(e.target.checked);
                          if (e.target.checked) {
                            setUpdateForm({ ...updateForm, jwtSecretKey: '' });
                          }
                        }}
                      />
                      <span>{t('tenants.jwt_secret_clear')}</span>
                    </label>
                  )}
                  <span className="help">{t('tenants.jwt_secret_hint')}</span>
                </div>
                <div className="field wide">
                  <label className="check">
                    <input
                      type="checkbox"
                      checked={Boolean(updateForm.isActive)}
                      onChange={(e) => setUpdateForm({ ...updateForm, isActive: e.target.checked })}
                    />
                    <span>{updateForm.isActive ? t('tenants.status_enabled') : t('tenants.status_disabled')}</span>
                  </label>
                </div>
              </div>
              <div className="dialog-actions">
                <button type="button" onClick={() => setIsUpdateOpen(false)}>
                  {t('common.cancel')}
                </button>
                <button type="submit" className="primary">
                  {t('tenants.save')}
                </button>
              </div>
            </form>
          </div>
        </div>
      )}

      {/* Delete Confirmation Dialog */}
      {isDeleteOpen && (
        <div className="h5i-backdrop" onClick={() => setIsDeleteOpen(false)}>
          <div className="h5i-dialog" onClick={(e) => e.stopPropagation()} role="dialog" aria-modal="true">
            <div className="dialog-body">
              <h2>{t('tenants.delete_title')}</h2>
              <p>{t('tenants.confirm_delete')}</p>
              <p><strong style={{ color: 'var(--critical-ink)' }}>{tenantToDelete}</strong></p>
              <div className="dialog-actions">
                <button type="button" onClick={() => setIsDeleteOpen(false)}>
                  {t('common.cancel')}
                </button>
                <button type="button" className="danger solid" onClick={handleDelete}>
                  {t('tenants.delete')}
                </button>
              </div>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
