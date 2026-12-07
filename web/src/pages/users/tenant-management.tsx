import {
  Table,
  TableHeader,
  TableColumn,
  TableBody,
  TableRow,
  TableCell,
  Button,
  ModalContent,
  ModalHeader,
  ModalBody,
  ModalFooter,
  useDisclosure,
  Input,
  Switch,
  Textarea,
  Modal,
} from '@heroui/react';
import { useEffect, useState, useCallback } from 'react';
import { useTranslation } from 'react-i18next';

import LocalIcon from '@/components/LocalIcon';
import { getTenants, createTenant, updateTenant, deleteTenant } from '@/services/api';
import {Tenant, CreateTenantForm, UpdateTenantForm} from '@/types/user';
import { toast } from '@/utils/toast';

function EyeToggleIcon({ visible }: { visible: boolean }) {
  return visible ? (
    <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
      <path d="M9.88 9.88a3 3 0 1 0 4.24 4.24" />
      <path d="M10.73 5.08A10.43 10.43 0 0 1 12 5c7 0 10 7 10 7a13.16 13.16 0 0 1-1.67 2.68" />
      <path d="M6.61 6.61A13.526 13.526 0 0 0 2 12s3 7 10 7a9.74 9.74 0 0 0 5.39-1.61" />
      <line x1="2" y1="2" x2="22" y2="22" />
    </svg>
  ) : (
    <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
      <path d="M2 12s3-7 10-7 10 7 10 7-3 7-10 7-10-7-10-7Z" />
      <circle cx="12" cy="12" r="3" />
    </svg>
  );
}

export function TenantManagement() {
  const { t } = useTranslation();
  const [tenants, setTenants] = useState<Tenant[]>([]);
  const [loading, setLoading] = useState(true);
  const [selectedTenant, setSelectedTenant] = useState<Tenant | null>(null);
  const [tenantToDelete, setTenantToDelete] = useState<string>('');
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

  const {
    isOpen: isCreateOpen,
    onOpen: onCreateOpen,
    onClose: onCreateClose,
  } = useDisclosure();
  const {
    isOpen: isUpdateOpen,
    onOpen: onUpdateOpen,
    onClose: onUpdateClose,
  } = useDisclosure();
  const {
    isOpen: isDeleteOpen,
    onOpen: onDeleteOpen,
    onClose: onDeleteClose,
  } = useDisclosure();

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

  const handleCreate = async () => {
    try {
      await createTenant(createForm);
      onCreateClose();
      fetchTenants();
      setCreateForm({ name: '', prefix: '', description: '', jwtSecretKey: '' });
      setShowCreateSecret(true);
    } catch {
      // Error already handled in the API function
    }
  };

  const handleUpdate = async () => {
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
      onUpdateClose();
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
    onDeleteOpen();
  };

  const handleDelete = async () => {
    try {
      await deleteTenant(tenantToDelete);
      onDeleteClose();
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
    onUpdateOpen();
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

  return (
    <div className="p-6">
      <div className="flex justify-between items-center mb-6">
        <h1 className="text-2xl font-bold">{t('tenants.title')}</h1>
        <Button
          color="primary"
          startContent={<LocalIcon icon="lucide:plus" />}
          onPress={onCreateOpen}
        >
          {t('tenants.add')}
        </Button>
      </div>

      <Table aria-label={t('tenants.title')}>
        <TableHeader>
          <TableColumn>{t('tenants.name')}</TableColumn>
          <TableColumn>{t('tenants.prefix')}</TableColumn>
          <TableColumn>{t('tenants.description')}</TableColumn>
          <TableColumn>{t('tenants.jwt_auth')}</TableColumn>
          <TableColumn>{t('tenants.status')}</TableColumn>
          <TableColumn>{t('tenants.created_at')}</TableColumn>
          <TableColumn>{t('tenants.actions')}</TableColumn>
        </TableHeader>
        <TableBody
          loadingContent={<div>{t('common.loading')}</div>}
          loadingState={loading ? 'loading' : 'idle'}
        >
          {tenants.map((tenant) => (
            <TableRow key={tenant.id}>
              <TableCell>{tenant.name}</TableCell>
              <TableCell>{tenant.prefix}</TableCell>
              <TableCell>
                <div className="max-w-md truncate">
                  {tenant.description || t('tenants.no_description')}
                </div>
              </TableCell>
              <TableCell>
                <div className="flex items-center gap-1.5">
                  <span
                    className={`px-2 py-1 rounded-full text-xs ${
                      tenant.hasJwtSecret
                        ? 'bg-primary-100 text-primary-800'
                        : 'bg-default-100 text-default-600'
                    }`}
                  >
                    {tenant.hasJwtSecret ? t('tenants.jwt_enabled') : t('tenants.jwt_disabled')}
                  </span>
                  {tenant.hasJwtSecret && tenant.jwtSecretKey && (
                    <button
                      type="button"
                      title={t('tenants.jwt_secret_copy')}
                      className="p-1 rounded hover:bg-default-100 text-default-500 hover:text-primary transition-colors"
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
              </TableCell>
              <TableCell>
                <span
                  className={`px-2 py-1 rounded-full text-xs ${
                    tenant.isActive
                      ? 'bg-success-100 text-success-800'
                      : 'bg-danger-100 text-danger-800'
                  }`}
                >
                  {tenant.isActive ? t('tenants.status_enabled') : t('tenants.status_disabled')}
                </span>
              </TableCell>
              <TableCell>
                {new Date(tenant.createdAt).toLocaleString()}
              </TableCell>
              <TableCell>
                <div className="flex items-center gap-4">
                  <div className="flex items-center gap-2">
                    <Switch
                      size="sm"
                      isSelected={tenant.isActive}
                      onValueChange={() => handleToggleStatus(tenant)}
                    />
                    <span className="text-sm text-gray-600">
                      {tenant.isActive ? t('tenants.status_enabled') : t('tenants.status_disabled')}
                    </span>
                  </div>
                  <div className="flex gap-2">
                    <Button
                      size="sm"
                      variant="light"
                      onPress={() => handleEdit(tenant)}
                    >
                      {t('tenants.edit')}
                    </Button>
                    <Button
                      size="sm"
                      color="danger"
                      variant="light"
                      onPress={() => openDeleteConfirm(tenant.name)}
                    >
                      {t('tenants.delete')}
                    </Button>
                  </div>
                </div>
              </TableCell>
            </TableRow>
          ))}
        </TableBody>
      </Table>

      {/* Create Tenant Modal */}
      <Modal isOpen={isCreateOpen} onClose={onCreateClose}>
        <ModalContent>
          <ModalHeader>{t('tenants.add')}</ModalHeader>
          <ModalBody>
            <div className="flex flex-col gap-4">
              <Input
                label={t('tenants.name')}
                placeholder={t('tenants.name_placeholder')}
                value={createForm.name}
                onChange={(e) =>
                  setCreateForm({ ...createForm, name: e.target.value })
                }
              />
              <Input
                label={t('tenants.prefix')}
                placeholder={t('tenants.prefix_placeholder')}
                value={createForm.prefix}
                onChange={(e) => {
                  let prefix = e.target.value;
                  if (prefix === '/') {
                    setCreateForm({ ...createForm, prefix });
                    return;
                  }
                  if (prefix && !prefix.startsWith('/') && prefix.trim() !== '') {
                    prefix = `/${prefix}`;
                  }
                  setCreateForm({ ...createForm, prefix });
                }}
              />
              <Textarea
                label={t('tenants.description')}
                value={createForm.description}
                onChange={(e) =>
                  setCreateForm({ ...createForm, description: e.target.value })
                }
              />
              <div className="flex flex-col gap-2">
                <div className="flex items-end gap-2">
                  <Input
                    className="flex-1"
                    type={showCreateSecret ? 'text' : 'password'}
                    label={t('tenants.jwt_secret_key')}
                    placeholder={t('tenants.jwt_secret_placeholder')}
                    value={createForm.jwtSecretKey || ''}
                    onChange={(e) =>
                      setCreateForm({ ...createForm, jwtSecretKey: e.target.value })
                    }
                    endContent={
                      <div className="flex items-center gap-1.5">
                        {createForm.jwtSecretKey && (
                          <button
                            type="button"
                            title={t('tenants.jwt_secret_copy')}
                            className="focus:outline-none text-default-400 hover:text-primary"
                            onClick={() => copySecret(createForm.jwtSecretKey || '', 'create')}
                          >
                            <LocalIcon
                              icon={copiedKey === 'create' ? 'lucide:check' : 'lucide:copy'}
                              width={16}
                              height={16}
                            />
                          </button>
                        )}
                        <button
                          type="button"
                          className="focus:outline-none text-default-400 hover:text-default-700"
                          onClick={() => setShowCreateSecret(!showCreateSecret)}
                        >
                          <EyeToggleIcon visible={showCreateSecret} />
                        </button>
                      </div>
                    }
                  />
                  <Button
                    size="md"
                    variant="flat"
                    color="primary"
                    onPress={() => {
                      setCreateForm({ ...createForm, jwtSecretKey: generateRandomSecret() });
                      setShowCreateSecret(true);
                    }}
                  >
                    {t('tenants.jwt_secret_generate')}
                  </Button>
                </div>
                <p className="text-xs text-default-500">{t('tenants.jwt_secret_hint')}</p>
              </div>
            </div>
          </ModalBody>
          <ModalFooter>
            <Button variant="light" onPress={onCreateClose}>
              {t('common.cancel')}
            </Button>
            <Button color="primary" onPress={handleCreate}>
              {t('tenants.add')}
            </Button>
          </ModalFooter>
        </ModalContent>
      </Modal>

      {/* Update Tenant Modal */}
      <Modal isOpen={isUpdateOpen} onClose={onUpdateClose}>
        <ModalContent>
          <ModalHeader>{t('tenants.edit')}</ModalHeader>
          <ModalBody>
            <div className="flex flex-col gap-4">
              <Input
                label={t('tenants.name')}
                value={updateForm.name}
                isReadOnly
              />
              <Input
                label={t('tenants.prefix')}
                placeholder={t('tenants.prefix_placeholder')}
                value={updateForm.prefix}
                onChange={(e) => {
                  let prefix = e.target.value;
                  if (prefix === '/') {
                    setUpdateForm({ ...updateForm, prefix });
                    return;
                  }
                  if (prefix && !prefix.startsWith('/') && prefix.trim() !== '') {
                    prefix = `/${prefix}`;
                  }
                  setUpdateForm({ ...updateForm, prefix });
                }}
              />
              <Textarea
                label={t('tenants.description')}
                value={updateForm.description}
                onChange={(e) =>
                  setUpdateForm({ ...updateForm, description: e.target.value })
                }
              />
              <div className="flex flex-col gap-2">
                <div className="flex items-end gap-2">
                  <Input
                    className="flex-1"
                    type={showUpdateSecret ? 'text' : 'password'}
                    label={t('tenants.jwt_secret_key')}
                    placeholder={
                      selectedTenant?.hasJwtSecret
                        ? t('tenants.jwt_secret_edit_placeholder')
                        : t('tenants.jwt_secret_placeholder')
                    }
                    isDisabled={clearUpdateSecret}
                    value={updateForm.jwtSecretKey || ''}
                    onChange={(e) =>
                      setUpdateForm({ ...updateForm, jwtSecretKey: e.target.value })
                    }
                    endContent={
                      <div className="flex items-center gap-1.5">
                        {updateForm.jwtSecretKey && !clearUpdateSecret && (
                          <button
                            type="button"
                            title={t('tenants.jwt_secret_copy')}
                            className="focus:outline-none text-default-400 hover:text-primary"
                            onClick={() => copySecret(updateForm.jwtSecretKey || '', 'update')}
                          >
                            <LocalIcon
                              icon={copiedKey === 'update' ? 'lucide:check' : 'lucide:copy'}
                              width={16}
                              height={16}
                            />
                          </button>
                        )}
                        <button
                          type="button"
                          className="focus:outline-none text-default-400 hover:text-default-700"
                          onClick={() => setShowUpdateSecret(!showUpdateSecret)}
                        >
                          <EyeToggleIcon visible={showUpdateSecret} />
                        </button>
                      </div>
                    }
                  />
                  <Button
                    size="md"
                    variant="flat"
                    color="primary"
                    isDisabled={clearUpdateSecret}
                    onPress={() => {
                      setUpdateForm({ ...updateForm, jwtSecretKey: generateRandomSecret() });
                      setShowUpdateSecret(true);
                    }}
                  >
                    {t('tenants.jwt_secret_generate')}
                  </Button>
                </div>
                {selectedTenant?.hasJwtSecret && (
                  <div className="flex items-center gap-2">
                    <Switch
                      size="sm"
                      color="danger"
                      isSelected={clearUpdateSecret}
                      onValueChange={(checked) => {
                        setClearUpdateSecret(checked);
                        if (checked) {
                          setUpdateForm({ ...updateForm, jwtSecretKey: '' });
                        }
                      }}
                    />
                    <span className="text-xs text-danger">{t('tenants.jwt_secret_clear')}</span>
                  </div>
                )}
                <p className="text-xs text-default-500">{t('tenants.jwt_secret_hint')}</p>
              </div>
              <div className="flex items-center gap-2">
                <Switch
                  isSelected={updateForm.isActive}
                  onValueChange={(selected) =>
                    setUpdateForm({ ...updateForm, isActive: selected })
                  }
                />
                <span>
                  {updateForm.isActive ? t('tenants.status_enabled') : t('tenants.status_disabled')}
                </span>
              </div>
            </div>
          </ModalBody>
          <ModalFooter>
            <Button variant="light" onPress={onUpdateClose}>
              {t('common.cancel')}
            </Button>
            <Button color="primary" onPress={handleUpdate}>
              {t('tenants.save')}
            </Button>
          </ModalFooter>
        </ModalContent>
      </Modal>

      {/* Delete Confirmation Modal */}
      <Modal isOpen={isDeleteOpen} onClose={onDeleteClose}>
        <ModalContent>
          <ModalHeader className="flex flex-col gap-1">{t('tenants.delete_title')}</ModalHeader>
          <ModalBody>
            <p>{t('tenants.confirm_delete')}</p>
            <p className="text-danger font-semibold">{tenantToDelete}</p>
          </ModalBody>
          <ModalFooter>
            <Button variant="light" onPress={onDeleteClose}>
              {t('common.cancel')}
            </Button>
            <Button color="danger" onPress={handleDelete}>
              {t('tenants.delete')}
            </Button>
          </ModalFooter>
        </ModalContent>
      </Modal>
    </div>
  );
} 